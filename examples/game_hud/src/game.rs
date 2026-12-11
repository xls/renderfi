//! The game: a top-down arena shooter. Its own state and rules; the HUD
//! (hud.rs), the scene (scene.rs) and the sound (audio.rs) only show them.
//!
//! The player moves with WASD or the arrows, aims with the mouse and fires
//! with the left button (hold it for auto-fire). Enemies come in waves from
//! the edges of the arena and chase the player. Kills give experience;
//! each new level unlocks the next weapon (1 to 9 and 0, or the mouse
//! wheel, take one in hand). Killed enemies drop pickups. Q turns the crush shield on
//! and off, E is the pulse and Space the dash, R reloads, M mutes, Tab or
//! I opens the inventory, Escape pauses. Everything is deterministic: the
//! same seed and the same input give the same game.

use crate::tune::{Knob, Tune};
use rf_platform::Key;
use std::ops::{Add, AddAssign, Mul, Sub};

/// The arena in world units (one unit is one logical pixel at zoom 1).
pub const ARENA: V = V { x: 2200.0, y: 1500.0 };
pub const PLAYER_R: f32 = 16.0;
const SPEED: f32 = 290.0;
/// Seconds without damage before the shield charges again, and how fast.
const SHIELD_WAIT: f64 = 2.5;
const SHIELD_RATE: f64 = 30.0;
/// Seconds a kill keeps the combo going.
pub const COMBO_TIME: f32 = 2.6;
const COMBO_MAX: u32 = 8;
/// Seconds between two waves.
const WAVE_BREAK: f32 = 3.0;
/// The most ammo in the reserve, what a wave and an ammo pickup add.
const RESERVE_MAX: u32 = 400;
const WAVE_AMMO: u32 = 40;
const PICKUP_AMMO: u32 = 40;
/// The most enemies at once (a carrier stops making drones at this many).
const ENEMIES_MAX: usize = 64;

/// The abilities: Q the crush shield, E pulse, Space dash. Seconds each
/// takes to charge again, counted from the moment it is used. The crush
/// shield has no cooldown: it runs on its own meter.
pub const COOLDOWNS: [f64; 3] = [0.0, 8.0, 2.5];
/// The crush shield ("overdrive"): a ring around the ship that grinds the
/// enemies that touch it. It runs on a meter of 0 to 100: Q starts it
/// when the meter has `METER_START` or more, and it drains while it is
/// on, faster for each enemy it grinds. The meter fills slowly by itself
/// and with each kill.
pub const METER_MAX: f32 = 100.0;
pub const METER_START: f32 = 30.0;
const METER_FILL: f32 = 2.5;
const METER_KILL: f32 = 4.0;
#[cfg(test)]
const METER_DRAIN: f32 = crate::tune::CRUSH_DRAIN;
const METER_DRAIN_EACH: f32 = 2.0;
/// The ring's reach in world units, its damage per bite and the time
/// between bites (a little more damage at each level), how hard it pushes,
/// and how much faster the ship moves while it is on.
pub const CRUSH_RADIUS: f32 = 74.0;
const CRUSH_EVERY: f32 = 0.2;
const CRUSH_SPEED: f32 = 1.2;
/// The pulse: its reach, its damage and how hard it pushes.
pub const PULSE_RADIUS: f32 = 240.0;
const PULSE_DAMAGE: f32 = 45.0;
const PULSE_PUSH: f32 = 800.0;
/// The dash: how long and how fast. The player cannot be hit while dashing.
const DASH_TIME: f32 = 0.16;
const DASH_SPEED: f32 = 1150.0;
/// The beam's width in world units, and how long it shows after a pulse.
pub const BEAM_WIDTH: f32 = 26.0;
pub const BEAM_SHOW: f64 = 0.12;
/// How far the arc caster's arc jumps from one enemy to the next.
const ARC_JUMP: f32 = 210.0;

/// The entries of the pause menu and of the game over screen (their ids in
/// hud.rfml are `menu-...` and `over-...`).
pub const PAUSE_MENU: [&str; 5] = ["resume", "restart", "effects", "music", "quit"];
/// The volumes' step in the pause menu, in percent.
pub const VOLUME_STEP: u8 = 10;
pub const OVER_MENU: [&str; 2] = ["restart", "quit"];
/// Slots and columns of the inventory grid (hud.css lays out 6 by 4).
pub const SLOTS: usize = 24;
const COLUMNS: usize = 6;

/// A point or a direction in the world.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct V {
    pub x: f32,
    pub y: f32,
}

pub const fn v(x: f32, y: f32) -> V {
    V { x, y }
}

impl V {
    pub fn length(self) -> f32 {
        self.x.hypot(self.y)
    }
    /// The same direction with length 1 (zero stays zero).
    pub fn norm(self) -> V {
        let l = self.length();
        if l > 1e-6 { self * (1.0 / l) } else { V::default() }
    }
    pub fn angle(a: f32) -> V {
        v(a.cos(), a.sin())
    }
    /// Turned a quarter, to the right on the screen.
    pub fn side(self) -> V {
        v(-self.y, self.x)
    }
}
impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        v(self.x + o.x, self.y + o.y)
    }
}
impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        v(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        v(self.x * k, self.y * k)
    }
}
impl AddAssign for V {
    fn add_assign(&mut self, o: V) {
        *self = *self + o;
    }
}

/// The distance from `p` to the segment from `a` to `b`.
fn to_segment(p: V, a: V, b: V) -> f32 {
    let ab = b - a;
    let t = (((p.x - a.x) * ab.x + (p.y - a.y) * ab.y) / (ab.x * ab.x + ab.y * ab.y).max(1e-6)).clamp(0.0, 1.0);
    (a + ab * t - p).length()
}

/// Where a ray from `p` in the direction `d` (length 1) leaves the arena.
pub fn to_wall(p: V, d: V) -> V {
    let axis = |p: f32, d: f32, size: f32| if d > 1e-6 { (size - p) / d } else if d < -1e-6 { -p / d } else { f32::MAX };
    let t = axis(p.x, d.x, ARENA.x).min(axis(p.y, d.y, ARENA.y)).max(0.0);
    p + d * t
}

/// The sounds the game asks for. The game only counts them (`Game::sfx`);
/// audio.rs makes and plays them, so the game itself has no sound code.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sfx {
    Carbine,
    Scatter,
    Ricochet,
    Lmg,
    Rail,
    Beam,
    Swarm,
    Arc,
    Bounce,
    Hit,
    Crit,
    Kill,
    BigKill,
    Explode,
    Reload,
    Loaded,
    Dry,
    Hurt,
    ShieldOn,
    ShieldOff,
    Crush,
    Pulse,
    Dash,
    LevelUp,
    Unlock,
    Pickup,
    Wave,
    EnemyShot,
    Charge,
    Switch,
    Rocket,
    RocketBlast,
    MineDrop,
    MineBeep,
    MineBlast,
    CoreBlast,
    Chain,
    Fuse,
    Zap,
    Link,
}

impl Sfx {
    pub const COUNT: usize = 40;
    #[cfg_attr(not(feature = "sound"), allow(dead_code))]
    pub const ALL: [Sfx; Sfx::COUNT] = [
        Sfx::Carbine,
        Sfx::Scatter,
        Sfx::Ricochet,
        Sfx::Lmg,
        Sfx::Rail,
        Sfx::Beam,
        Sfx::Swarm,
        Sfx::Arc,
        Sfx::Bounce,
        Sfx::Hit,
        Sfx::Crit,
        Sfx::Kill,
        Sfx::BigKill,
        Sfx::Explode,
        Sfx::Reload,
        Sfx::Loaded,
        Sfx::Dry,
        Sfx::Hurt,
        Sfx::ShieldOn,
        Sfx::ShieldOff,
        Sfx::Crush,
        Sfx::Pulse,
        Sfx::Dash,
        Sfx::LevelUp,
        Sfx::Unlock,
        Sfx::Pickup,
        Sfx::Wave,
        Sfx::EnemyShot,
        Sfx::Charge,
        Sfx::Switch,
        Sfx::Rocket,
        Sfx::RocketBlast,
        Sfx::MineDrop,
        Sfx::MineBeep,
        Sfx::MineBlast,
        Sfx::CoreBlast,
        Sfx::Chain,
        Sfx::Fuse,
        Sfx::Zap,
        Sfx::Link,
    ];
}

/// How a weapon fires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fire {
    /// Bullets that fly (`pellets` of them a shot).
    Shot,
    /// A wide beam to the wall: each pulse hurts every enemy in it.
    Beam,
    /// An arc that hits the enemy in front, then jumps to the nearest
    /// ones (`pierce` enemies in all).
    Arc,
    /// A mine dropped where the ship is: it lures the enemies near it and
    /// bursts when one touches it, or after its fuse.
    Mine,
}

/// How a bullet looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Slug,
    Pellet,
    Disc,
    Tracer,
    Rail,
    Missile,
    /// A slow rocket with a smoke trail: fast enemies dodge it.
    Rocket,
    /// Enemy shots: a slow orb, and a sniper's fast bolt.
    Orb,
    Bolt,
}

/// A weapon and its numbers. The game plays with a copy of these in its
/// `Tune`, which the tuning panel can change.
#[derive(Clone, Copy, PartialEq)]
pub struct Weapon {
    pub name: &'static str,
    pub code: &'static str,
    /// Its rarity colour in the inventory, and its line in the tooltip.
    pub rarity: &'static str,
    pub text: &'static str,
    /// The player level that unlocks it.
    pub level: u32,
    /// Shots per second, damage per bullet (or per beam pulse, or of the
    /// first arc), bullets per shot.
    pub(crate) rate: f32,
    pub(crate) damage: f32,
    pub(crate) pellets: u32,
    /// Random spread of each bullet in radians (the arc: its cone), its
    /// speed, and a mine's fuse in seconds (`life`; a bullet lives by its
    /// `range`).
    pub(crate) spread: f32,
    pub(crate) speed: f32,
    pub(crate) life: f32,
    /// Enemies a bullet goes through before it stops (the arc: enemies it
    /// jumps to).
    pub(crate) pierce: u32,
    /// Times a bullet bounces off the arena's walls.
    pub(crate) bounces: u32,
    /// How fast a bullet turns to the nearest enemy, radians a second.
    pub(crate) homing: f32,
    /// A bullet that bursts on a hit hurts all enemies this near.
    pub(crate) splash: f32,
    pub mag: u32,
    pub reload: f32,
    /// Reserve ammo one round takes.
    pub cost: u32,
    pub fire: Fire,
    pub look: Look,
    pub sound: Sfx,
    /// What kind of damage it does (against shields, armor and health).
    pub dmg: Dmg,
    /// How far it reaches: a bullet goes no farther, a beam stops there,
    /// an arc strikes no farther (mines: not used).
    pub(crate) range: f32,
    /// Damage over distance: full up to `falloff_start`, then down in a
    /// straight line to `falloff_min` times at `range`. Weapons that
    /// burst (rockets, missiles, mines) lose nothing over their flight:
    /// their start is their range.
    pub(crate) falloff_start: f32,
    pub(crate) falloff_min: f32,
    /// A burst's damage at the edge of its radius, times its damage at
    /// the middle (1: the same everywhere).
    pub(crate) blast_min: f32,
}

/// The part of a weapon's damage left at `dist`: 1 up to `start`, then a
/// straight line down to `min` at `range`.
pub fn falloff(dist: f32, start: f32, range: f32, min: f32) -> f32 {
    if dist <= start || range <= start {
        return 1.0;
    }
    let k = ((dist - start) / (range - start)).clamp(0.0, 1.0);
    1.0 + (min - 1.0) * k
}

/// Kinds of damage. Each layer of an enemy takes each kind differently:
///
/// | kind | shield | armor | health |
/// |---|---|---|---|
/// | kinetic (the starter guns) | 1.0 | 0.7, less `ARMOR_BLOCK` a hit | 1.0 |
/// | armor-piercing (LMG, rail) | 0.8 | 1.3 | 1.0 |
/// | energy (beam, arc, crush shield) | 0.6 | 1.6 | 1.0 |
/// | blast (rockets, mines, missiles, pulse) | 1.8 | 0.6, less `ARMOR_BLOCK` a hit | 1.0 |
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dmg {
    Kinetic,
    Pierce,
    Energy,
    Blast,
}

impl Dmg {
    /// What a point of damage does to a shield and to armor, and how much
    /// armor takes off each hit first.
    fn factors(self) -> (f32, f32, f32) {
        match self {
            Dmg::Kinetic => (1.0, 0.7, ARMOR_BLOCK),
            Dmg::Pierce => (0.8, 1.3, 0.0),
            Dmg::Energy => (0.6, 1.6, 0.0),
            Dmg::Blast => (1.8, 0.6, ARMOR_BLOCK),
        }
    }
    /// Its name in the HUD (a class of the weapon card too).
    pub fn name(self) -> &'static str {
        match self {
            Dmg::Kinetic => "kinetic",
            Dmg::Pierce => "piercing",
            Dmg::Energy => "energy",
            Dmg::Blast => "blast",
        }
    }
}

/// Armor takes this much off each kinetic or blast hit before the rest.
pub const ARMOR_BLOCK: f32 = 4.0;
/// Seconds without a hit before an enemy's shield comes back, and the part
/// of it that comes back each second.
pub use crate::tune::SHIELD_DELAY;
#[cfg(test)]
use crate::tune::SHIELD_REGEN;

/// The layers of an enemy: shield first, then armor, then health.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Layers {
    pub shield: f32,
    pub shield_max: f32,
    pub armor: f32,
    pub armor_max: f32,
    pub hp: f32,
    pub max_hp: f32,
    /// Seconds since the shield was last hit.
    pub calm: f32,
}

/// Which layer a hit landed on first (for the colour of its number).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layer {
    Shield,
    Armor,
    Health,
}

impl Layers {
    pub fn new(hp: f32, shield: f32, armor: f32) -> Layers {
        Layers { shield, shield_max: shield, armor, armor_max: armor, hp, max_hp: hp, calm: SHIELD_DELAY }
    }

    /// A hit of `raw` damage of kind `ty`: the shield takes it first, what
    /// is left goes to the armor, then to health. Each layer turns raw
    /// damage into its own loss with the kind's factor; what breaks
    /// through a layer goes on as raw damage. Gives the loss of all layers
    /// and the first layer hit.
    pub fn hit(&mut self, raw: f32, ty: Dmg) -> (f32, Layer) {
        let (to_shield, to_armor, block) = ty.factors();
        let (mut raw, mut dealt) = (raw, 0.0);
        let mut first = None;
        if self.shield > 0.0 {
            first = Some(Layer::Shield);
            self.calm = 0.0;
            let loss = raw * to_shield;
            if loss <= self.shield {
                (self.shield, dealt, raw) = (self.shield - loss, loss, 0.0);
            } else {
                raw -= self.shield / to_shield;
                (dealt, self.shield) = (self.shield, 0.0);
            }
        }
        if raw > 0.0 && self.armor > 0.0 {
            first.get_or_insert(Layer::Armor);
            let loss = (raw - block).max(0.0) * to_armor;
            if loss <= self.armor {
                (self.armor, dealt, raw) = (self.armor - loss, dealt + loss, 0.0);
            } else {
                raw = (loss - self.armor) / to_armor;
                (dealt, self.armor) = (dealt + self.armor, 0.0);
            }
        }
        if raw > 0.0 {
            self.hp -= raw;
            dealt += raw;
        }
        (dealt, first.unwrap_or(Layer::Health))
    }

    /// Time passes: after `delay` seconds without a hit the shield comes
    /// back, `rate` of it a second.
    pub fn regen(&mut self, f: f32, delay: f32, rate: f32) {
        self.calm += f;
        if self.calm >= delay && self.shield < self.shield_max {
            self.shield = (self.shield + self.shield_max * rate * f).min(self.shield_max);
        }
    }
}

pub const WEAPONS: [Weapon; 10] = [
    Weapon { name: "VX-9 Carbine", code: "VX9", rarity: "rare", text: "Automatic. 9 rounds a second, 30 in a magazine.", level: 1, rate: 9.0, damage: 14.0, pellets: 1, spread: 0.045, speed: 1150.0, life: 0.9, pierce: 1, bounces: 0, homing: 0.0, splash: 0.0, mag: 30, reload: 1.3, cost: 1, fire: Fire::Shot, look: Look::Slug, sound: Sfx::Carbine, dmg: Dmg::Kinetic , range: 900.0, falloff_start: 450.0, falloff_min: 0.6, blast_min: 1.0 },
    Weapon { name: "Breach scattergun", code: "SG", rarity: "epic", text: "Seven pellets a shot. Deadly up close, 8 shells.", level: 2, rate: 1.7, damage: 12.0, pellets: 7, spread: 0.30, speed: 950.0, life: 0.38, pierce: 1, bounces: 0, homing: 0.0, splash: 0.0, mag: 8, reload: 1.6, cost: 2, fire: Fire::Shot, look: Look::Pellet, sound: Sfx::Scatter, dmg: Dmg::Kinetic , range: 360.0, falloff_start: 120.0, falloff_min: 0.25, blast_min: 1.0 },
    Weapon { name: "Ricochet launcher", code: "RC", rarity: "rare", text: "Heavy discs that bounce off the walls five times and fly far; they go through two enemies.", level: 3, rate: 3.2, damage: 26.0, pellets: 1, spread: 0.03, speed: 820.0, life: 2.4, pierce: 2, bounces: 5, homing: 0.0, splash: 0.0, mag: 12, reload: 1.5, cost: 2, fire: Fire::Shot, look: Look::Disc, sound: Sfx::Ricochet, dmg: Dmg::Kinetic , range: 6000.0, falloff_start: 6000.0, falloff_min: 1.0, blast_min: 1.0 },
    Weapon { name: "Talon rockets", code: "RK", rarity: "rare", text: "Slow rockets that fly straight and burst wide and hard. Quick enemies can dodge them.", level: 4, rate: 1.6, damage: 80.0, pellets: 1, spread: 0.0, speed: 390.0, life: 3.0, pierce: 1, bounces: 0, homing: 0.0, splash: 130.0, mag: 6, reload: 1.8, cost: 3, fire: Fire::Shot, look: Look::Rocket, sound: Sfx::Rocket, dmg: Dmg::Blast , range: 1100.0, falloff_start: 1100.0, falloff_min: 1.0, blast_min: 0.35 },
    Weapon { name: "Hammer LMG", code: "LMG", rarity: "epic", text: "100 rounds at 13 a second. The reload is long: almost 4 seconds.", level: 5, rate: 13.0, damage: 11.0, pellets: 1, spread: 0.10, speed: 1250.0, life: 0.8, pierce: 1, bounces: 0, homing: 0.0, splash: 0.0, mag: 100, reload: 3.8, cost: 1, fire: Fire::Shot, look: Look::Tracer, sound: Sfx::Lmg, dmg: Dmg::Pierce , range: 1000.0, falloff_start: 650.0, falloff_min: 0.75, blast_min: 1.0 },
    Weapon { name: "Lure mines", code: "MN", rarity: "epic", text: "Drops a mine that pulls the enemies near it in, then bursts. 5 a load.", level: 6, rate: 1.5, damage: 110.0, pellets: 1, spread: 0.0, speed: 0.0, life: 7.0, pierce: 0, bounces: 0, homing: 0.0, splash: 140.0, mag: 5, reload: 3.0, cost: 6, fire: Fire::Mine, look: Look::Rail, sound: Sfx::MineDrop, dmg: Dmg::Blast , range: 0.0, falloff_start: 0.0, falloff_min: 1.0, blast_min: 0.4 },
    Weapon { name: "Lance rail rifle", code: "RL", rarity: "legendary", text: "Slow and heavy: one slug kills almost anything and goes through 5 enemies and their armor.", level: 7, rate: 1.0, damage: 750.0, pellets: 1, spread: 0.0, speed: 2300.0, life: 0.8, pierce: 5, bounces: 0, homing: 0.0, splash: 0.0, mag: 5, reload: 2.0, cost: 6, fire: Fire::Shot, look: Look::Rail, sound: Sfx::Rail, dmg: Dmg::Pierce , range: 1800.0, falloff_start: 1800.0, falloff_min: 1.0, blast_min: 1.0 },
    Weapon { name: "Sunder beam", code: "SB", rarity: "legendary", text: "A wide beam to the wall. It burns every enemy in its way. 4 seconds a charge.", level: 8, rate: 10.0, damage: 16.0, pellets: 1, spread: 0.0, speed: 0.0, life: 0.0, pierce: 0, bounces: 0, homing: 0.0, splash: 0.0, mag: 40, reload: 2.6, cost: 1, fire: Fire::Beam, look: Look::Rail, sound: Sfx::Beam, dmg: Dmg::Energy , range: 1400.0, falloff_start: 700.0, falloff_min: 0.6, blast_min: 1.0 },
    Weapon { name: "Swarm pod", code: "SW", rarity: "epic", text: "Three missiles a shot that find their target and burst.", level: 9, rate: 1.8, damage: 22.0, pellets: 3, spread: 0.9, speed: 560.0, life: 2.5, pierce: 1, bounces: 0, homing: 5.0, splash: 75.0, mag: 8, reload: 2.0, cost: 3, fire: Fire::Shot, look: Look::Missile, sound: Sfx::Swarm, dmg: Dmg::Blast , range: 1300.0, falloff_start: 1300.0, falloff_min: 1.0, blast_min: 0.5 },
    Weapon { name: "Arc caster", code: "AC", rarity: "legendary", text: "Lightning that jumps from the enemy in front to four more.", level: 10, rate: 3.5, damage: 26.0, pellets: 1, spread: 0.5, speed: 520.0, life: 0.0, pierce: 5, bounces: 0, homing: 0.0, splash: 0.0, mag: 20, reload: 1.8, cost: 2, fire: Fire::Arc, look: Look::Rail, sound: Sfx::Arc, dmg: Dmg::Energy , range: 380.0, falloff_start: 200.0, falloff_min: 0.7, blast_min: 1.0 },
];

/// The experience to reach each level from 2 to 10 (one new weapon each);
/// after that each level takes `XP_AFTER` more.
const XP_LEVELS: [u32; 9] = [40, 110, 200, 320, 470, 650, 860, 1100, 1380];
const XP_AFTER: u32 = 450;

/// The weapon of a number key: 1 to 9 are the first nine, 0 the tenth.
pub fn weapon_key(c: char) -> usize {
    (c as usize + 10 - '1' as usize) % 10
}

/// The key of weapon `w` (the other way round).
pub fn key_of(w: usize) -> char {
    char::from(b'0' + ((w + 1) % 10) as u8)
}

/// The experience the player needs for level `level + 1`.
pub fn xp_for(level: u32) -> u32 {
    let i = level.max(1) as usize - 1;
    XP_LEVELS.get(i).copied().unwrap_or(XP_LEVELS[XP_LEVELS.len() - 1] + (i + 1 - XP_LEVELS.len()) as u32 * XP_AFTER)
}

/// The things the inventory holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Item {
    Medkit,
    ShieldCell,
    ChargeCell,
    Weapon(usize),
}

impl Item {
    /// Short code, name, rarity and what it does.
    pub fn info(self) -> (&'static str, &'static str, &'static str, &'static str) {
        match self {
            Item::Medkit => ("MK", "Medkit", "common", "Restores 50 health. Use it from the inventory."),
            Item::ShieldCell => ("SC", "Shield cell", "uncommon", "Fills the shield at once."),
            Item::ChargeCell => ("CC", "Charge cell", "epic", "Makes every ability ready and fills the overdrive meter."),
            Item::Weapon(w) => (WEAPONS[w].code, WEAPONS[w].name, WEAPONS[w].rarity, WEAPONS[w].text),
        }
    }
}

/// What a killed enemy can drop.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Loot {
    Ammo,
    Item(Item),
}

/// The kinds of enemies.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Small, fast and weak.
    Drone,
    /// The common fighter.
    Raider,
    /// Keeps away and fires slow shots.
    Spitter,
    /// Big, slow and very strong.
    Brute,
    /// Splits into three mites when it dies.
    Splitter,
    /// Tiny and fast; comes out of a splitter.
    Mite,
    /// Keeps far away, aims a while (a red line shows where), then fires a
    /// fast bolt.
    Sniper,
    /// Stops, winds up, then rams in a straight line.
    Charger,
    /// Huge and slow, with a shield and armor; launches drones.
    Carrier,
    /// A quick drone in a strong shield: blasts break it.
    Wisp,
    /// A slow tank in thick armor: energy and armor-piercing rounds open it.
    Bulwark,
    /// Shielded; with its shield gone and its health low it lights its
    /// fuse and charges, and bursts on contact or when killed.
    Zealot,
    /// A slow, glowing sack that only bursts: shoot it or touch it. A bomb
    /// to use in a crowd.
    Bloater,
    /// Comes in groups of 2 to 4, tied by energy tethers that hurt the
    /// ship, under one shield the group shares. The group spreads out to
    /// fence the player in.
    Linker,
}

impl Kind {
    /// Every kind, in the order of the enum (`kind as usize`).
    pub const ALL: [Kind; 14] = [
        Kind::Drone,
        Kind::Raider,
        Kind::Spitter,
        Kind::Brute,
        Kind::Splitter,
        Kind::Mite,
        Kind::Sniper,
        Kind::Charger,
        Kind::Carrier,
        Kind::Wisp,
        Kind::Bulwark,
        Kind::Zealot,
        Kind::Bloater,
        Kind::Linker,
    ];
    /// Name, health, speed, radius, damage on contact, score. A kill gives
    /// a tenth of the score as experience.
    pub fn stats(self) -> (&'static str, f32, f32, f32, f32, u32) {
        match self {
            Kind::Drone => ("Drone", 26.0, 215.0, 13.0, 10.0, 50),
            Kind::Raider => ("Raider", 62.0, 145.0, 19.0, 18.0, 100),
            Kind::Spitter => ("Spitter", 48.0, 120.0, 17.0, 10.0, 120),
            Kind::Brute => ("Brute", 340.0, 82.0, 34.0, 35.0, 400),
            Kind::Splitter => ("Splitter", 95.0, 118.0, 23.0, 16.0, 150),
            Kind::Mite => ("Mite", 14.0, 255.0, 9.0, 6.0, 20),
            Kind::Sniper => ("Sniper", 55.0, 105.0, 16.0, 8.0, 180),
            Kind::Charger => ("Charger", 120.0, 130.0, 21.0, 26.0, 200),
            Kind::Carrier => ("Carrier", 420.0, 52.0, 42.0, 30.0, 600),
            Kind::Wisp => ("Wisp", 22.0, 225.0, 14.0, 10.0, 90),
            Kind::Bulwark => ("Bulwark", 160.0, 70.0, 30.0, 30.0, 350),
            Kind::Zealot => ("Zealot", 60.0, 150.0, 17.0, 14.0, 160),
            Kind::Linker => ("Linker", 50.0, 125.0, 15.0, 10.0, 140),
            Kind::Bloater => ("Bloater", 30.0, 38.0, 24.0, 0.0, 80),
        }
    }
    /// Its shield and its armor (health is in `stats`). The first kinds
    /// have none, so the starter gun does well in the first waves; the
    /// later kinds mix them, so another weapon pays.
    pub fn layers(self) -> (f32, f32) {
        match self {
            Kind::Splitter => (40.0, 0.0),
            Kind::Sniper => (60.0, 0.0),
            Kind::Charger => (0.0, 110.0),
            Kind::Carrier => (180.0, 240.0),
            Kind::Wisp => (70.0, 0.0),
            Kind::Bulwark => (0.0, 320.0),
            Kind::Zealot => (40.0, 0.0),
            // light plating; its shield is the group's (`Group`)
            Kind::Linker => (0.0, 30.0),
            _ => (0.0, 0.0),
        }
    }
    /// An energy core that bursts when it dies: its damage and reach. The
    /// burst hurts enemies and the player alike, so one can set off the
    /// next: a chain.
    pub fn core(self) -> Option<(f32, f32)> {
        match self {
            Kind::Wisp => Some((40.0, 110.0)),
            Kind::Carrier => Some((90.0, 190.0)),
            Kind::Zealot => Some((45.0, 120.0)),
            Kind::Bloater => Some((70.0, 160.0)),
            _ => None,
        }
    }
    pub fn radius(self) -> f32 {
        self.stats().3
    }
    /// A big enemy: a big dot on the minimap.
    pub fn big(self) -> bool {
        matches!(self, Kind::Brute | Kind::Carrier | Kind::Bulwark)
    }
    /// Quick or clever: it sidesteps a rocket that comes at it.
    pub fn dodges(self) -> bool {
        matches!(self, Kind::Drone | Kind::Mite | Kind::Sniper | Kind::Spitter)
    }
}

/// The states of a sniper and a charger (`Enemy::state`).
pub const AIMING: u8 = 1;
pub const WINDING: u8 = 1;
pub const RAMMING: u8 = 2;
/// A zealot whose fuse burns: it charges and bursts on contact.
pub const FUSED: u8 = 3;

pub struct Enemy {
    pub kind: Kind,
    pub pos: V,
    pub vel: V,
    /// Shield, armor and health.
    pub life: Layers,
    /// Seconds the white hit flash, the shield's ripple and the armor's
    /// sparks still show.
    pub flash: f32,
    pub ripple: f32,
    /// Seconds until it can fire or act again, and until it can hurt by
    /// contact again.
    wait: f32,
    bite: f32,
    /// What a sniper or a charger does now (0: moves), for how many more
    /// seconds, and the way it aims or rams.
    pub state: u8,
    pub timer: f32,
    pub dir: V,
    /// Seconds the crush shield has ground it, for its sparks.
    pub ground: f32,
    /// The tethered group it belongs to (0: none) and its place in it.
    pub group: u32,
    slot: usize,
    pub id: u32,
}

impl Enemy {
    /// It took damage on some layer.
    pub fn hurt(&self) -> bool {
        let l = &self.life;
        l.hp < l.max_hp || l.armor < l.armor_max || l.shield < l.shield_max
    }
}

pub struct Bullet {
    pub pos: V,
    pub vel: V,
    pub life: f32,
    damage: f32,
    pierce: u32,
    bounces: u32,
    homing: f32,
    splash: f32,
    dmg: Dmg,
    pub look: Look,
    /// How far it flew, how far it may fly, and its falloff (start, the
    /// part left at the end) and its burst's edge.
    dist: f32,
    range: f32,
    fall: (f32, f32),
    blast_min: f32,
    /// True for enemy shots.
    pub foe: bool,
    /// The last enemy it hit, so it hits each enemy once.
    last: u32,
}

/// A spark or a bit of a wreck: it flies, slows down and fades.
pub struct Particle {
    pub pos: V,
    pub vel: V,
    pub life: f32,
    pub max: f32,
    pub size: f32,
    pub color: u32,
}

/// A ring that grows and fades: a death, a pulse.
pub struct Ring {
    pub pos: V,
    pub age: f32,
    pub life: f32,
    pub radius: f32,
    pub color: u32,
}

/// One jump of the arc caster's lightning, while it shows.
pub struct Arc {
    pub from: V,
    pub to: V,
    pub age: f32,
    /// A number for the scene's zigzag, so each arc has its own.
    pub seed: u32,
}
pub const ARC_LIFE: f32 = 0.14;

/// A core burst that waits a moment before it goes off, so a chain plays
/// out one burst after another (a queue, not a recursion in one tick).
pub struct Blast {
    pub pos: V,
    pub delay: f32,
    /// The whole wait, for the warning ring.
    pub wait: f32,
    pub radius: f32,
    damage: f32,
    /// Its place in its chain: 1 for the first burst.
    pub chain: u32,
}
/// Seconds between a core's death and its burst, the first and the next
/// in a chain.
const BLAST_DELAY: f32 = 0.1;
const CHAIN_DELAY: f32 = 0.16;
/// Seconds the chain counter waits for the next burst.
pub const CHAIN_TIME: f32 = 1.2;
/// The part of a burst's damage that the crush shield lets through.
const CRUSH_BLAST: f32 = 0.5;

/// A tethered group: the members in their places (0: dead), a tether
/// between each two neighbours, and one shield for all. A dead member
/// breaks its tethers, and the pool shrinks to the share of those left.
pub struct Group {
    pub id: u32,
    pub members: [u32; 4],
    /// The shared shield, its most, the most for each member, and the
    /// seconds since it was last hit.
    pub pool: f32,
    pub pool_max: f32,
    share: f32,
    calm: f32,
    /// The middle of the group, for its fence.
    center: V,
}

impl Group {
    pub fn alive(&self) -> usize {
        self.members.iter().filter(|&&m| m != 0).count()
    }
    /// The tethers: two neighbours that both live.
    pub fn links(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.members.windows(2).filter(|w| w[0] != 0 && w[1] != 0).map(|w| (w[0], w[1]))
    }
}

/// The longest a tether can be (longer, it does not hold), the distance
/// at which the group fences the player, a group's shield for each
/// member, what a tether does to the ship and how often, and how fast the
/// crush shield drains the pool where it cuts a tether.
pub const TETHER_MAX: f32 = 330.0;
const FENCE: f32 = 230.0;
const POOL_SHARE: f32 = 45.0;
const TETHER_ZAP: f32 = 14.0;
const ZAP_EVERY: f32 = 0.5;
const CUT_DRAIN: f32 = 60.0;

/// A lure mine on the floor.
pub struct Mine {
    pub pos: V,
    /// Seconds to its burst; it arms (can be set off) after `MINE_ARM`.
    pub fuse: f32,
    pub age: f32,
    /// Seconds to its next beep.
    beep: f32,
    damage: f32,
    radius: f32,
    /// The burst's damage at its edge, times the middle's.
    edge: f32,
}
/// A mine's lure reach, the time it takes to arm, and the most on the
/// floor at once.
pub const MINE_LURE: f32 = 330.0;
const MINE_ARM: f32 = 0.4;
const MINES_MAX: usize = 6;
/// How many seconds ahead a quick enemy sees a rocket, and how fast it
/// steps aside (times its own speed).
const DODGE_SEE: f32 = 0.9;
const DODGE_SPEED: f32 = 1.7;

pub struct Pickup {
    pub pos: V,
    pub loot: Loot,
    pub life: f32,
}

/// A damage number to show: where in the world, how much, critical, and
/// on which layer.
pub struct Hit {
    pub pos: V,
    pub amount: u32,
    pub crit: bool,
    /// The layer it landed on first: the number takes its colour.
    pub layer: Layer,
}

/// A line of the kill feed (a kill, a pickup), a wave banner, or the
/// notice of a new level (with the weapon it unlocks).
pub enum Note {
    Kill { victim: &'static str, weapon: &'static str, score: u32, crit: bool },
    Picked(&'static str),
    Ammo(u32),
    Wave(u32),
    Level { level: u32, weapon: Option<usize> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Play,
    Paused,
    Inventory,
    Over,
    /// The title screen, before the first game (Enter, Space or a click
    /// starts); the world stands still.
    Title,
    /// The tuning panel (P) is open; the world stands still.
    Tuning,
}

/// The held movement keys, as bits.
const UP: u8 = 1;
const DOWN: u8 = 2;
const LEFT: u8 = 4;
const RIGHT: u8 = 8;

pub struct Game {
    /// Seconds of play; the clock stops while a menu is open.
    pub time: f64,
    pub mode: Mode,
    /// The window in logical pixels, and the pointer in it.
    pub view: (f32, f32),
    pub mouse: (f32, f32),
    held: u8,
    /// The left button is down.
    pub firing: bool,
    /// The wheel's motion that did not change the weapon yet.
    wheel: f32,
    /// The sound is off (M, or the HUD's sound button).
    pub muted: bool,
    /// The music plays (N turns it off and on).
    pub music: bool,
    /// The volumes of the effects and of the music, 0 to 100 percent
    /// (the pause menu). Mute (M) is apart from them.
    pub sfx_volume: u8,
    pub music_volume: u8,
    /// The numbers the game plays with, the tuning panel's knobs, the one
    /// selected, and a count that goes up at each change (for the HUD).
    pub tune: Tune,
    pub knobs: Vec<Knob>,
    pub knob: usize,
    pub tune_version: u32,
    /// The settings should be written now (Save, Reset to defaults).
    pub save_now: bool,

    pub pos: V,
    vel: V,
    /// Where the player aims, in radians (0 is east, y goes down).
    pub aim: f32,
    pub health: f64,
    pub shield: f64,
    since_damage: f64,
    /// When damage was last taken, for the red flash.
    pub hurt_at: f64,
    dash_left: f32,
    dash_dir: V,
    /// The camera's middle in the world, and its shake.
    pub camera: V,
    shake: f32,
    pub shake_offset: V,

    pub level: u32,
    /// Experience in all; the next level needs `xp_for(level)`.
    pub xp: u32,
    pub weapon: usize,
    /// The weapons the player has, and the rounds in each magazine.
    pub owned: [bool; WEAPONS.len()],
    pub clips: [u32; WEAPONS.len()],
    pub reserve: u32,
    fire_wait: f32,
    /// Seconds until the reload ends (0: not reloading), and its length.
    pub reload_left: f32,
    pub reload_time: f32,
    pub last_shot: f64,
    /// The beam's last pulse and where it ended.
    pub beam_at: f64,
    pub beam_end: V,

    /// Seconds since each ability was used.
    pub since_used: [f64; 3],
    /// When an ability key was pressed while it was charging.
    pub denied: [f64; 3],
    /// The crush shield's meter, whether it is on, the time to its next
    /// bite, and how many enemies it grinds now.
    pub meter: f32,
    pub crushing: bool,
    crush_wait: f32,
    pub crushed: u32,
    /// When the crush shield started (for its opening flash).
    pub crush_at: f64,

    pub enemies: Vec<Enemy>,
    pub bullets: Vec<Bullet>,
    pub particles: Vec<Particle>,
    pub rings: Vec<Ring>,
    pub arcs: Vec<Arc>,
    pub mines: Vec<Mine>,
    pub blasts: Vec<Blast>,
    pub groups: Vec<Group>,
    next_group: u32,
    zap_wait: f32,
    /// The longest chain of bursts now, and its time left; while a burst
    /// goes off, its place in the chain.
    pub chain: u32,
    pub chain_left: f32,
    cascade: u32,
    pub pickups: Vec<Pickup>,
    /// Work lists of one tick, kept so that a tick does not allocate.
    shots: Vec<(V, V, bool)>,
    spawns: Vec<(Kind, V)>,
    pops: Vec<u32>,

    pub score: u32,
    /// The best score of this run of the program (kept over restarts).
    pub best: u32,
    pub kills: u32,
    pub combo: u32,
    pub combo_left: f32,
    pub wave: u32,
    to_spawn: u32,
    spawn_wait: f32,
    /// Seconds to the next wave, 0 during a wave.
    pub wave_break: f32,

    /// The inventory: items and their counts, slot by slot.
    pub items: Vec<(Item, u32)>,
    /// Goes up when the inventory changed, so the HUD redraws its slots.
    pub items_version: u32,
    /// The focused menu entry and the selected inventory slot.
    pub menu: usize,
    pub slot: usize,

    /// Damage numbers and feed lines since the HUD last looked.
    pub hits: Vec<Hit>,
    pub notes: Vec<Note>,
    /// Sounds asked for since the sound last looked: a count for each.
    pub sfx: [u16; Sfx::COUNT],
    /// When a bullet last hit, and whether that hit was critical.
    pub last_hit: f64,
    pub last_crit: bool,
    next_id: u32,
    /// A tiny random number generator (no crates).
    seed: u64,
    /// Tests of exact damage turn critical hits off.
    no_crits: bool,
}

impl Game {
    pub fn new(seed: u64) -> Game {
        let mut clips = [0; WEAPONS.len()];
        clips[0] = WEAPONS[0].mag;
        Game {
            time: 0.0,
            mode: Mode::Play,
            view: (1280.0, 720.0),
            mouse: (640.0, 260.0),
            held: 0,
            firing: false,
            wheel: 0.0,
            muted: false,
            music: true,
            sfx_volume: 80,
            music_volume: 60,
            tune: Tune::default(),
            knobs: Tune::knobs(),
            knob: 0,
            tune_version: 0,
            save_now: false,
            pos: ARENA * 0.5,
            vel: V::default(),
            aim: -std::f32::consts::FRAC_PI_2,
            health: 100.0,
            shield: 100.0,
            since_damage: 10.0,
            hurt_at: -10.0,
            dash_left: 0.0,
            dash_dir: V::default(),
            camera: ARENA * 0.5,
            shake: 0.0,
            shake_offset: V::default(),
            level: 1,
            xp: 0,
            weapon: 0,
            owned: std::array::from_fn(|w| w == 0),
            clips,
            reserve: 150,
            fire_wait: 0.0,
            reload_left: 0.0,
            reload_time: 1.0,
            last_shot: -10.0,
            beam_at: -10.0,
            beam_end: V::default(),
            since_used: COOLDOWNS,
            denied: [-10.0; 3],
            meter: 50.0,
            crushing: false,
            crush_wait: 0.0,
            crushed: 0,
            crush_at: -10.0,
            enemies: Vec::with_capacity(ENEMIES_MAX),
            bullets: Vec::with_capacity(256),
            particles: Vec::with_capacity(600),
            rings: Vec::with_capacity(32),
            arcs: Vec::with_capacity(16),
            mines: Vec::with_capacity(MINES_MAX),
            blasts: Vec::with_capacity(16),
            groups: Vec::with_capacity(8),
            next_group: 1,
            zap_wait: 0.0,
            chain: 0,
            chain_left: 0.0,
            cascade: 0,
            pickups: Vec::new(),
            shots: Vec::with_capacity(16),
            spawns: Vec::with_capacity(16),
            pops: Vec::with_capacity(8),
            score: 0,
            best: 0,
            kills: 0,
            combo: 1,
            combo_left: 0.0,
            wave: 0,
            to_spawn: 0,
            spawn_wait: 0.0,
            wave_break: 1.5,
            items: vec![(Item::Weapon(0), 1), (Item::Medkit, 1)],
            items_version: 0,
            menu: 0,
            slot: 0,
            hits: Vec::with_capacity(64),
            notes: Vec::with_capacity(16),
            sfx: [0; Sfx::COUNT],
            last_hit: -10.0,
            last_crit: false,
            next_id: 1,
            seed: seed | 1,
            no_crits: false,
        }
    }

    /// No critical hits from here on (for tests of exact damage).
    #[cfg(test)]
    fn random_off(&mut self) {
        self.no_crits = true;
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A new game: the best score, the sound setting, the window and the
    /// pointer stay.
    pub fn restart(&mut self) {
        let mut game = Game::new(self.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        (game.best, game.view, game.mouse, game.muted, game.music) = (self.best, self.view, self.mouse, self.muted, self.music);
        (game.sfx_volume, game.music_volume) = (self.sfx_volume, self.music_volume);
        // the tuning stays over a restart
        (game.health, game.tune, game.knobs) = (self.tune.max_health as f64, std::mem::take(&mut self.tune), std::mem::take(&mut self.knobs));
        game.tune_version = self.tune_version + 1;
        game.camera = game.pos;
        *self = game;
    }

    /// Ask for a sound.
    fn cue(&mut self, s: Sfx) {
        let n = &mut self.sfx[s as usize];
        *n = n.saturating_add(1);
    }

    // ---- the view -----------------------------------------------------

    /// Screen pixels per world unit: about 860 world units fit the height
    /// of any window.
    pub fn zoom(&self) -> f32 {
        (self.view.1 / 860.0).clamp(0.4, 3.0)
    }
    /// A point of the world on the screen, in logical pixels.
    pub fn to_screen(&self, p: V) -> V {
        let z = self.zoom();
        (p - self.camera - self.shake_offset) * z + v(self.view.0, self.view.1) * 0.5
    }
    pub fn to_world(&self, x: f32, y: f32) -> V {
        (v(x, y) - v(self.view.0, self.view.1) * 0.5) * (1.0 / self.zoom()) + self.camera + self.shake_offset
    }

    /// Where the camera looks: at the player, but not past the arena's
    /// edges (an arena smaller than the window stays in the middle).
    fn camera_goal(&self) -> V {
        let z = self.zoom();
        let axis = |p: f32, size: f32, view: f32| {
            let half = view / z / 2.0 - 60.0;
            if size <= half * 2.0 { size / 2.0 } else { p.clamp(half, size - half) }
        };
        v(axis(self.pos.x, ARENA.x, self.view.0), axis(self.pos.y, ARENA.y, self.view.1))
    }

    /// The way the player aims, in compass degrees (0 is up, the north).
    pub fn heading(&self) -> f64 {
        ((self.aim as f64).to_degrees() + 90.0).rem_euclid(360.0)
    }

    /// The most health the player can have (the tuning can change it).
    pub fn max_health(&self) -> f64 {
        self.tune.max_health as f64
    }

    pub fn playing(&self) -> bool {
        self.mode == Mode::Play
    }
    pub fn dashing(&self) -> bool {
        self.dash_left > 0.0
    }
    /// Seconds an ability still needs, 0 when ready.
    pub fn cooldown_left(&self, i: usize) -> f64 {
        (COOLDOWNS[i] - self.since_used[i]).max(0.0)
    }
    /// Enemies of this wave that have not come yet.
    pub fn left_to_spawn(&self) -> u32 {
        self.to_spawn
    }
    /// The entries of the menu that shows now.
    pub fn menu_entries(&self) -> &'static [&'static str] {
        if self.mode == Mode::Over { &OVER_MENU } else { &PAUSE_MENU }
    }
    /// Where shots leave the ship.
    pub fn muzzle(&self) -> V {
        self.pos + V::angle(self.aim) * (PLAYER_R + 10.0)
    }
    /// The beam shows (it pulsed a moment ago).
    pub fn beaming(&self) -> bool {
        self.time - self.beam_at < BEAM_SHOW
    }
    /// The reserve in rounds of the weapon in hand.
    pub fn reserve_rounds(&self) -> u32 {
        self.reserve / self.tune.arms[self.weapon].cost
    }

    // ---- one step of the world ----------------------------------------

    /// One fixed step of `dt` seconds. The world stands still while a
    /// menu is open.
    pub fn tick(&mut self, dt: f64) {
        if !self.playing() {
            return;
        }
        self.time += dt;
        let f = dt as f32;
        self.timers(dt);
        self.waves(f);
        self.move_player(f);
        self.move_enemies(f);
        self.tethers(f);
        self.crush(f);
        self.move_bullets(f);
        self.move_mines(f);
        self.bursts(f);
        self.fire(f);
        self.move_pickups(f);
        self.effects(f);
        // the camera follows softly, and shakes after a hit
        let goal = self.camera_goal();
        self.camera = self.camera + (goal - self.camera) * (f * 8.0).min(1.0);
        self.shake = (self.shake - f * 30.0).max(0.0);
        self.shake_offset = if self.shake > 0.0 { v(self.random() - 0.5, self.random() - 0.5) * self.shake } else { V::default() };
    }

    fn timers(&mut self, dt: f64) {
        let f = dt as f32;
        for t in &mut self.since_used {
            *t += dt;
        }
        if !self.crushing {
            self.meter = (self.meter + METER_FILL * f).min(METER_MAX);
        }
        self.chain_left -= f;
        if self.chain_left <= 0.0 {
            (self.chain, self.chain_left) = (0, 0.0);
        }
        self.combo_left -= f;
        if self.combo_left <= 0.0 {
            (self.combo, self.combo_left) = (1, 0.0);
        }
        if self.reload_left > 0.0 {
            self.reload_left -= f;
            if self.reload_left <= 0.0 {
                let (w, cost) = (self.weapon, self.tune.arms[self.weapon].cost);
                let n = self.tune.arms[w].mag.saturating_sub(self.clips[w]).min(self.reserve / cost);
                (self.clips[w], self.reserve, self.reload_left) = (self.clips[w] + n, self.reserve - n * cost, 0.0);
                self.cue(Sfx::Loaded);
            }
        }
        // the shield charges after a pause in damage
        self.since_damage += dt;
        if self.since_damage > SHIELD_WAIT {
            self.shield = (self.shield + dt * SHIELD_RATE).min(100.0);
        }
    }

    /// Waves: enemies come one by one from the edges; when all are dead a
    /// short break, then the next, bigger wave.
    fn waves(&mut self, f: f32) {
        if self.wave_break > 0.0 {
            self.wave_break -= f;
            if self.wave_break <= 0.0 {
                self.wave_break = 0.0;
                self.wave += 1;
                self.to_spawn = 4 + self.wave * 3 + self.wave.saturating_sub(5) * 2;
                self.spawn_wait = 0.3;
                self.reserve = (self.reserve + WAVE_AMMO).min(RESERVE_MAX);
                self.notes.push(Note::Wave(self.wave));
                self.cue(Sfx::Wave);
            }
            return;
        }
        if self.to_spawn > 0 {
            self.spawn_wait -= f;
            if self.spawn_wait <= 0.0 {
                self.spawn_wait = (1.0 - self.wave as f32 * 0.06).max(0.28) / self.tune.spawn_scale.max(0.1);
                self.to_spawn -= 1;
                let kind = self.pick_kind();
                let pos = self.edge_point();
                if kind == Kind::Linker {
                    // a group of 2 to 4 counts for as many enemies
                    let n = (2 + (self.random() * 3.0) as u32).min(self.to_spawn + 1);
                    self.to_spawn -= n - 1;
                    self.spawn_group(n as usize, pos);
                } else {
                    self.spawn(kind, pos);
                }
            }
        } else if self.enemies.is_empty() && self.wave > 0 {
            self.wave_break = WAVE_BREAK;
        }
    }

    /// The kind of the next enemy: more and stronger kinds in later waves.
    /// Wave 1 and 2 are easy (drones, raiders, a few spitters, none with a
    /// shield or armor); splitters come from wave 3, snipers, wisps and a
    /// rare bloater from 4, chargers, zealots and bulwarks from 5,
    /// carriers and tethered groups of linkers from 6.
    fn pick_kind(&mut self) -> Kind {
        let w = self.wave;
        // one brute in each third wave, as the last but one enemy; one
        // carrier in each even wave from the sixth, just before it
        if w.is_multiple_of(3) && self.to_spawn == 1 {
            return Kind::Brute;
        }
        if w >= 6 && w.is_multiple_of(2) && self.to_spawn == 2 {
            return Kind::Carrier;
        }
        let r = self.random();
        let table: &[(f32, Kind)] = match w {
            1 => &[(0.6, Kind::Drone), (1.0, Kind::Raider)],
            2 => &[(0.45, Kind::Drone), (0.85, Kind::Raider), (1.0, Kind::Spitter)],
            3 => &[(0.3, Kind::Drone), (0.65, Kind::Raider), (0.85, Kind::Spitter), (1.0, Kind::Splitter)],
            4 => &[(0.2, Kind::Drone), (0.45, Kind::Raider), (0.58, Kind::Spitter), (0.73, Kind::Splitter), (0.86, Kind::Sniper), (0.96, Kind::Wisp), (1.0, Kind::Bloater)],
            5 => &[(0.13, Kind::Drone), (0.29, Kind::Raider), (0.38, Kind::Spitter), (0.49, Kind::Splitter), (0.59, Kind::Sniper), (0.7, Kind::Charger), (0.79, Kind::Wisp), (0.86, Kind::Zealot), (0.92, Kind::Bulwark), (0.96, Kind::Bloater), (1.0, Kind::Brute)],
            _ => &[(0.12, Kind::Drone), (0.26, Kind::Raider), (0.34, Kind::Spitter), (0.44, Kind::Splitter), (0.53, Kind::Sniper), (0.63, Kind::Charger), (0.71, Kind::Wisp), (0.78, Kind::Zealot), (0.84, Kind::Bulwark), (0.87, Kind::Bloater), (0.96, Kind::Linker), (1.0, Kind::Brute)],
        };
        table.iter().find(|(p, _)| r < *p).map_or(Kind::Raider, |&(_, k)| k)
    }

    /// A point on the arena's edge, away from the player.
    fn edge_point(&mut self) -> V {
        for _ in 0..8 {
            let t = self.random() * 2.0 * (ARENA.x + ARENA.y);
            let p = if t < ARENA.x {
                v(t, 30.0)
            } else if t < 2.0 * ARENA.x {
                v(t - ARENA.x, ARENA.y - 30.0)
            } else if t < 2.0 * ARENA.x + ARENA.y {
                v(30.0, t - 2.0 * ARENA.x)
            } else {
                v(ARENA.x - 30.0, t - 2.0 * ARENA.x - ARENA.y)
            };
            if (p - self.pos).length() > 500.0 {
                return p;
            }
        }
        v(30.0, 30.0)
    }

    /// How much stronger the enemies of this wave are than those of the
    /// first: slowly at first, then faster.
    pub fn toughness(&self) -> f32 {
        let w = self.wave.saturating_sub(1) as f32;
        1.0 + w * 0.09 + w * w * 0.012
    }

    /// Put an enemy of `kind` at `pos`.
    pub fn spawn(&mut self, kind: Kind, pos: V) {
        let (hp, shield, armor) = self.tune.kinds[kind as usize];
        let k = self.toughness();
        let life = Layers::new(hp * k, shield * k, armor * k);
        let id = self.next_id;
        self.next_id += 1;
        let wait = match kind {
            Kind::Sniper => 2.0,
            Kind::Carrier => 3.0,
            _ => 1.0,
        };
        self.enemies.push(Enemy { kind, pos, vel: V::default(), life, flash: 0.0, ripple: 0.0, wait, bite: 0.5, state: 0, timer: 0.0, dir: V::default(), ground: 0.0, group: 0, slot: 0, id });
        self.rings.push(Ring { pos, age: 0.0, life: 0.4, radius: kind.radius() * 2.5, color: 0xFFFF5A52 });
    }

    /// A tethered group of `n` linkers (2 to 4) in a row at `at`.
    pub fn spawn_group(&mut self, n: usize, at: V) {
        let id = self.next_group;
        self.next_group += 1;
        let n = n.clamp(2, 4);
        let side = (ARENA * 0.5 - at).norm().side();
        let mut members = [0; 4];
        for (i, m) in members.iter_mut().enumerate().take(n) {
            let p = at + side * ((i as f32 - (n as f32 - 1.0) / 2.0) * 90.0);
            let p = v(p.x.clamp(20.0, ARENA.x - 20.0), p.y.clamp(20.0, ARENA.y - 20.0));
            self.spawn(Kind::Linker, p);
            if let Some(e) = self.enemies.last_mut() {
                (e.group, e.slot) = (id, i);
                *m = e.id;
            }
        }
        // the tethers form: one short crackle, no loop
        self.cue(Sfx::Link);
        let share = POOL_SHARE * self.toughness();
        let pool = share * n as f32;
        self.groups.push(Group { id, members, pool, pool_max: pool, share, calm: SHIELD_DELAY, center: at });
    }

    /// Where a member of a group is.
    fn member(&self, id: u32) -> Option<V> {
        self.enemies.iter().find(|e| e.id == id).map(|e| e.pos)
    }

    /// The tethers: each group's pool charges after a pause in hits, and
    /// each member shows it; a tether no longer than `TETHER_MAX` that
    /// crosses the ship zaps it. The crush shield cuts through a tether
    /// instead: no zap, and the group's pool drains fast.
    fn tethers(&mut self, f: f32) {
        self.zap_wait -= f;
        let mut zap = None;
        for gi in 0..self.groups.len() {
            let g = &mut self.groups[gi];
            g.calm += f;
            if g.calm >= self.tune.shield_delay {
                g.pool = (g.pool + g.pool_max * self.tune.shield_regen * f).min(g.pool_max);
            }
            let (id, pool, pool_max) = (g.id, g.pool, g.pool_max);
            let (mut sum, mut n) = (V::default(), 0.0);
            for e in self.enemies.iter_mut().filter(|e| e.group == id) {
                (e.life.shield, e.life.shield_max) = (pool, pool_max);
                sum += e.pos;
                n += 1.0;
            }
            if n > 0.0 {
                self.groups[gi].center = sum * (1.0 / n);
            }
            let mut cut = false;
            for (a, b) in self.groups[gi].links() {
                let (Some(a), Some(b)) = (self.member(a), self.member(b)) else { continue };
                if (b - a).length() > TETHER_MAX {
                    continue;
                }
                let d = to_segment(self.pos, a, b);
                if self.crushing && d < CRUSH_RADIUS {
                    cut = true;
                } else if d < PLAYER_R + 4.0 && zap.is_none() {
                    zap = Some(self.pos);
                }
            }
            if cut {
                let g = &mut self.groups[gi];
                (g.pool, g.calm) = ((g.pool - CUT_DRAIN * f).max(0.0), 0.0);
            }
        }
        if let Some(p) = zap
            && self.zap_wait <= 0.0
            && !self.dashing()
        {
            self.zap_wait = ZAP_EVERY;
            self.burst(p, 10, 380.0, 0xFF7CFFD4);
            self.cue(Sfx::Zap);
            let hits_harder = 1.0 + self.wave.saturating_sub(1) as f32 * 0.07;
            self.damage((TETHER_ZAP * hits_harder) as f64);
        }
    }

    /// Some tether holds now.
    #[cfg(test)]
    pub fn tethered(&self) -> bool {
        self.groups.iter().any(|g| g.links().next().is_some())
    }

    /// The way the held keys move the player (length 1, or zero).
    fn move_dir(&self) -> V {
        let axis = |plus: u8, minus: u8| (self.held & plus != 0) as i32 as f32 - (self.held & minus != 0) as i32 as f32;
        v(axis(RIGHT, LEFT), axis(DOWN, UP)).norm()
    }

    fn move_player(&mut self, f: f32) {
        let dir = self.move_dir();
        if self.dash_left > 0.0 {
            self.dash_left -= f;
            self.vel = self.dash_dir * DASH_SPEED;
            let p = self.pos;
            self.particle(p, V::default(), 0.25, 9.0, 0x905CE1E6);
        } else {
            let speed = SPEED * if self.crushing { CRUSH_SPEED } else { 1.0 };
            self.vel = self.vel + (dir * speed - self.vel) * (f * 14.0).min(1.0);
        }
        self.pos += self.vel * f;
        self.pos = v(self.pos.x.clamp(PLAYER_R, ARENA.x - PLAYER_R), self.pos.y.clamp(PLAYER_R, ARENA.y - PLAYER_R));
        let target = self.to_world(self.mouse.0, self.mouse.1) - self.pos;
        if target.length() > 1.0 {
            self.aim = target.y.atan2(target.x);
        }
    }

    fn move_enemies(&mut self, f: f32) {
        let wave_speed = 1.0 + self.wave.saturating_sub(1) as f32 * 0.04;
        let mut shots = std::mem::take(&mut self.shots);
        let mut spawns = std::mem::take(&mut self.spawns);
        let mut hurt = 0.0;
        let mut rams = 0;
        let player = self.pos;
        // nothing hurts by contact during a dash or in the crush shield
        let safe = self.dashing() || self.crushing;
        let time = self.time as f32;
        let room = self.enemies.len() < ENEMIES_MAX;
        // later waves hit harder too
        let hits_harder = 1.0 + self.wave.saturating_sub(1) as f32 * 0.07;
        let self_crushing = self.crushing;
        let (mut fuses, mut beeps) = (0, 0);
        let mut pops = std::mem::take(&mut self.pops);
        let (bullets, mines, groups) = (&self.bullets, &self.mines, &self.groups);
        let (delay, rate) = (self.tune.shield_delay, self.tune.shield_regen);
        for e in &mut self.enemies {
            let (_, _, speed, r, contact, _) = e.kind.stats();
            let to = player - e.pos;
            let dist = to.length();
            let dir = to.norm();
            e.flash = (e.flash - f).max(0.0);
            e.ripple = (e.ripple - f).max(0.0);
            // a linker's shield is its group's, which charges by itself
            if e.group == 0 {
                e.life.regen(f, delay, rate);
            }
            e.ground = (e.ground - f).max(0.0);
            e.wait -= f;
            e.bite -= f;
            // where it wants to go, and how fast it turns to it
            let (want, turn) = match e.kind {
                // spitters and snipers keep their distance and circle
                Kind::Spitter => (if dist > 380.0 { dir } else if dist < 260.0 { dir * -1.0 } else { dir.side() * 0.8 }, 4.0),
                Kind::Sniper if e.state == AIMING => (V::default(), 6.0),
                Kind::Sniper => (if dist > 720.0 { dir } else if dist < 540.0 { dir * -1.0 } else { dir.side() * 0.7 }, 4.0),
                Kind::Charger if e.state == WINDING => (V::default(), 10.0),
                Kind::Charger if e.state == RAMMING => (e.dir * 5.8, 30.0),
                Kind::Zealot if e.state == FUSED => (dir * 2.3, 8.0),
                // a linker goes to its place on an arc around the player,
                // across the player's way, on the group's side
                Kind::Linker => match groups.iter().find(|g| g.id == e.group) {
                    Some(g) => {
                        let n = g.members.iter().rposition(|&m| m != 0).map_or(1, |i| i + 1) as f32;
                        let step = 2.0 * (TETHER_MAX * 0.75 / (2.0 * FENCE)).min(1.0).asin();
                        let side = g.center - player;
                        let a = side.y.atan2(side.x) + (e.slot as f32 - (n - 1.0) / 2.0) * step;
                        let to_place = player + V::angle(a) * FENCE - e.pos;
                        (to_place.norm() * (to_place.length() / 80.0).min(1.0), 4.0)
                    }
                    None => (dir, 4.0),
                },
                // a bloater only drifts
                Kind::Bloater => ((dir + dir.side() * (time * 0.7 + e.id as f32).sin()).norm(), 1.0),
                // mites zigzag as they come
                Kind::Mite => ((dir + dir.side() * (time * 7.0 + e.id as f32).sin() * 0.8).norm(), 6.0),
                _ => (dir, 4.0),
            };
            // a mine near pulls it in; a rocket that comes at a quick
            // enemy makes it step aside
            let lure = mines.iter().map(|m| m.pos - e.pos).filter(|d| d.length() < MINE_LURE).min_by(|a, b| a.length().total_cmp(&b.length()));
            let (want, turn) = match lure {
                Some(to_mine) if e.state == 0 => (to_mine.norm(), 6.0),
                _ => (want, turn),
            };
            let (want, turn) = match e.kind.dodges().then(|| dodge(bullets, e.pos, r)).flatten() {
                Some(away) => (away * DODGE_SPEED, 14.0),
                None => (want, turn),
            };
            e.vel = e.vel + (want * speed * wave_speed - e.vel) * (f * turn).min(1.0);
            e.pos += e.vel * f;
            match e.kind {
                Kind::Spitter if e.wait <= 0.0 && dist < 620.0 => {
                    shots.push((e.pos, dir, false));
                    e.wait = 1.7;
                }
                Kind::Sniper => {
                    if e.state == AIMING {
                        e.timer -= f;
                        // it follows the player, then holds its aim for
                        // the last moment: a dodge then works
                        if e.timer > 0.3 {
                            e.dir = dir;
                        }
                        if e.timer <= 0.0 {
                            shots.push((e.pos, e.dir, true));
                            (e.state, e.wait) = (0, 3.2);
                        }
                    } else if e.wait <= 0.0 && dist < 950.0 {
                        (e.state, e.timer, e.dir) = (AIMING, 0.9, dir);
                    }
                }
                Kind::Charger => match e.state {
                    WINDING => {
                        e.timer -= f;
                        if e.timer > 0.15 {
                            e.dir = dir;
                        }
                        if e.timer <= 0.0 {
                            (e.state, e.timer) = (RAMMING, 0.45);
                            rams += 1;
                        }
                    }
                    RAMMING => {
                        e.timer -= f;
                        if e.timer <= 0.0 {
                            (e.state, e.wait) = (0, 1.4);
                        }
                    }
                    _ if e.wait <= 0.0 && dist < 430.0 => (e.state, e.timer, e.dir) = (WINDING, 0.55, dir),
                    _ => {}
                },
                Kind::Zealot if e.state == 0 && e.life.shield <= 0.0 && e.life.hp < e.life.max_hp * 0.5 => {
                    // its shield is gone and it is hurt: the fuse burns
                    (e.state, e.timer) = (FUSED, 0.0);
                    fuses += 1;
                }
                Kind::Zealot if e.state == FUSED => {
                    e.timer -= f;
                    if e.timer <= 0.0 {
                        e.timer = 0.3;
                        beeps += 1;
                    }
                }
                Kind::Carrier if e.wait <= 0.0 => {
                    e.wait = 4.5;
                    if room {
                        let side = dir.side() * (r * 1.4);
                        spawns.push((Kind::Drone, e.pos + side));
                        spawns.push((Kind::Drone, e.pos - side));
                    }
                }
                _ => {}
            }
            // a lit zealot or a bloater that touches the ship (or its crush
            // shield) bursts
            let bomb = e.state == FUSED || e.kind == Kind::Bloater;
            let reach = r + if self_crushing { CRUSH_RADIUS + 4.0 } else { PLAYER_R };
            if bomb && dist < reach {
                pops.push(e.id);
                continue;
            }
            if dist < r + PLAYER_R && e.bite <= 0.0 && !safe {
                hurt += contact * hits_harder;
                e.bite = 0.8;
                e.vel = dir * -260.0;
                if e.state == RAMMING {
                    (e.state, e.wait) = (0, 1.4);
                }
            }
        }
        // enemies push each other apart, and stay in the arena
        let n = self.enemies.len();
        for i in 0..n {
            for j in i + 1..n {
                let (a, b) = self.enemies.split_at_mut(j);
                let (a, b) = (&mut a[i], &mut b[0]);
                let d = b.pos - a.pos;
                let min = a.kind.radius() + b.kind.radius();
                let l = d.length();
                if l < min && l > 1e-3 {
                    let push = d * ((min - l) / l * 0.5);
                    a.pos = a.pos - push;
                    b.pos += push;
                }
            }
        }
        for e in &mut self.enemies {
            let r = e.kind.radius();
            e.pos = v(e.pos.x.clamp(r, ARENA.x - r), e.pos.y.clamp(r, ARENA.y - r));
        }
        for &(pos, dir, bolt) in &shots {
            let (speed, damage, look) = if bolt { (950.0, 18.0 * hits_harder, Look::Bolt) } else { (380.0, 12.0 * hits_harder, Look::Orb) };
            self.bullets.push(Bullet { pos: pos + dir * 20.0, vel: dir * speed, life: 2.5, damage, pierce: 1, bounces: 0, homing: 0.0, splash: 0.0, dmg: Dmg::Kinetic, look, dist: 0.0, range: f32::MAX, fall: (f32::MAX, 1.0), blast_min: 1.0, foe: true, last: 0 });
        }
        if !shots.is_empty() {
            self.cue(Sfx::EnemyShot);
        }
        for &(kind, pos) in &spawns {
            self.spawn(kind, pos);
        }
        shots.clear();
        spawns.clear();
        (self.shots, self.spawns) = (shots, spawns);
        for _ in 0..rams {
            self.cue(Sfx::Charge);
        }
        if fuses > 0 {
            self.cue(Sfx::Fuse);
        }
        if beeps > 0 {
            self.cue(Sfx::MineBeep);
        }
        for &id in &pops {
            if let Some(k) = self.enemies.iter().position(|e| e.id == id) {
                self.kill(k, false);
            }
        }
        pops.clear();
        self.pops = pops;
        if hurt > 0.0 {
            self.damage(hurt as f64);
        }
    }

    /// The crush shield: enemies that touch the ring are pushed back to
    /// it and bitten each `CRUSH_EVERY` seconds. It drains the meter, more
    /// for each enemy it grinds, and goes off when the meter is empty.
    fn crush(&mut self, f: f32) {
        if !self.crushing {
            return;
        }
        self.crush_wait -= f;
        let bite = self.crush_wait <= 0.0;
        if bite {
            self.crush_wait += CRUSH_EVERY;
        }
        let damage = self.tune.crush_dps * CRUSH_EVERY * (1.0 + self.level as f32 * 0.06);
        let push = self.tune.crush_push;
        let mut touching = 0;
        let mut k = self.enemies.len();
        while k > 0 {
            k -= 1;
            let e = &mut self.enemies[k];
            let reach = CRUSH_RADIUS + e.kind.radius();
            let d = e.pos - self.pos;
            let l = d.length();
            // a little past the ring still counts: a pushed enemy bounces off
            // it and comes back, and it must not slip between two bites
            if l >= reach + 10.0 {
                continue;
            }
            touching += 1;
            let out = if l > 1e-3 { d * (1.0 / l) } else { V::angle(self.aim) };
            if l < reach {
                (e.pos, e.vel) = (self.pos + out * reach, out * push);
            }
            e.ground = 0.3;
            if e.state == RAMMING {
                (e.state, e.wait) = (0, 1.4);
            }
            if bite {
                let at = self.pos + out * CRUSH_RADIUS;
                self.burst(at, 4, 260.0, 0xFFFFC54D);
                self.hurt_enemy(k, damage, false, Dmg::Energy);
            }
        }
        self.crushed = touching;
        if bite && touching > 0 {
            self.cue(Sfx::Crush);
        }
        self.meter -= (self.tune.crush_drain + METER_DRAIN_EACH * touching.min(6) as f32) * f;
        if self.meter <= 0.0 {
            self.meter = 0.0;
            self.stop_crush();
        }
    }

    fn stop_crush(&mut self) {
        if self.crushing {
            (self.crushing, self.crushed) = (false, 0);
            self.cue(Sfx::ShieldOff);
        }
    }

    fn move_bullets(&mut self, f: f32) {
        let mut i = 0;
        while i < self.bullets.len() {
            let (from, foe, homing) = (self.bullets[i].pos, self.bullets[i].foe, self.bullets[i].homing);
            if homing > 0.0 {
                self.home(i, homing * f);
            }
            if self.bullets[i].look == Look::Rocket && self.particles.len() < 560 {
                // a smoke trail: grey puffs that stay and fade
                let (p, side) = (self.bullets[i].pos, self.bullets[i].vel.norm().side());
                let jitter = (self.random() - 0.5) * 6.0;
                self.particle(p + side * jitter, side * (jitter * 4.0), 0.7, 9.0, 0x70A0A8B0);
            }
            let b = &mut self.bullets[i];
            b.pos += b.vel * f;
            b.life -= f;
            // a bullet goes no farther than its range
            b.dist += b.vel.length() * f;
            let mut gone = b.life <= 0.0 || b.dist >= b.range;
            let to = b.pos;
            if to.x < 0.0 || to.y < 0.0 || to.x > ARENA.x || to.y > ARENA.y {
                if b.bounces > 0 {
                    // off the wall like a ball: the side it crossed
                    // mirrors it; it may hit the last enemy again
                    b.bounces -= 1;
                    b.last = 0;
                    if to.x < 0.0 || to.x > ARENA.x {
                        b.vel.x = -b.vel.x;
                        b.pos.x = if to.x < 0.0 { -to.x } else { 2.0 * ARENA.x - to.x };
                    }
                    if to.y < 0.0 || to.y > ARENA.y {
                        b.vel.y = -b.vel.y;
                        b.pos.y = if to.y < 0.0 { -to.y } else { 2.0 * ARENA.y - to.y };
                    }
                    let p = b.pos;
                    self.burst(p, 4, 200.0, 0xFF8EF0F3);
                    self.cue(Sfx::Bounce);
                } else {
                    gone = true;
                }
            }
            let to = self.bullets[i].pos;
            if gone {
            } else if foe {
                if self.crushing && (to - self.pos).length() < CRUSH_RADIUS {
                    // the crush shield stops enemy shots
                    self.burst(to, 5, 200.0, 0xFFFFC54D);
                    gone = true;
                } else if to_segment(self.pos, from, to) < PLAYER_R + 4.0 && !self.dashing() {
                    let damage = self.bullets[i].damage;
                    self.damage(damage as f64);
                    gone = true;
                }
            } else {
                // the first enemy along the bullet's path this step
                let last = self.bullets[i].last;
                let hit = self.enemies.iter().position(|e| e.id != last && to_segment(e.pos, from, to) < e.kind.radius() + 4.0);
                if let Some(k) = hit {
                    let b = &self.bullets[i];
                    let near = falloff(b.dist, b.fall.0, b.range, b.fall.1);
                    let (damage, splash, ty, id, edge) = (b.damage * near, b.splash, b.dmg, self.enemies[k].id, b.blast_min);
                    let crit = self.random() < 0.15 && !self.no_crits;
                    let b = &mut self.bullets[i];
                    b.last = id;
                    b.pierce -= 1;
                    gone = b.pierce == 0;
                    let push = b.vel.norm() * 60.0;
                    self.enemies[k].vel += push;
                    if self.bullets[i].look == Look::Rail {
                        let at = self.enemies[k].pos;
                        self.burst(at, 12, 480.0, 0xFFE8F4FF);
                        self.rings.push(Ring { pos: at, age: 0.0, life: 0.25, radius: 70.0, color: 0xFF8CC8FF });
                    }
                    self.hurt_enemy(k, damage * if crit { 2.0 } else { 1.0 }, crit, ty);
                    if splash > 0.0 {
                        let rocket = self.bullets[i].look == Look::Rocket;
                        self.burst_damage(to, splash, damage * if rocket { 0.7 } else { 0.5 }, edge, id, if rocket { Sfx::RocketBlast } else { Sfx::Explode });
                    }
                }
            }
            if gone {
                if self.bullets[i].look == Look::Rocket && self.bullets[i].pierce > 0 {
                    // a rocket that hits nothing bursts at the wall or at
                    // the end of its flight
                    let b = &self.bullets[i];
                    let (p, splash, damage, edge) = (b.pos, b.splash, b.damage, b.blast_min);
                    self.burst_damage(p, splash, damage * 0.7, edge, 0, Sfx::RocketBlast);
                }
                if !foe && self.bullets[i].life > 0.0 {
                    let p = self.bullets[i].pos;
                    self.particle(p, V::default(), 0.15, 5.0, 0xFFFFF2B0);
                }
                self.bullets.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    /// Turn bullet `i` by at most `turn` radians to the nearest enemy.
    fn home(&mut self, i: usize, turn: f32) {
        let b = &self.bullets[i];
        let near = self.enemies.iter().filter(|e| e.id != b.last).map(|e| (e.pos - b.pos).length_sq_key(e.pos)).fold(None, |best: Option<(f32, V)>, c| if best.is_none_or(|b| c.0 < b.0) { Some(c) } else { best });
        let Some((d2, target)) = near else { return };
        if d2 > 700.0 * 700.0 {
            return;
        }
        let speed = b.vel.length();
        let (now, want) = (b.vel.y.atan2(b.vel.x), (target.y - b.pos.y).atan2(target.x - b.pos.x));
        let mut d = want - now;
        while d > std::f32::consts::PI {
            d -= std::f32::consts::TAU;
        }
        while d < -std::f32::consts::PI {
            d += std::f32::consts::TAU;
        }
        self.bullets[i].vel = V::angle(now + d.clamp(-turn, turn)) * speed;
    }

    /// A burst (a missile, a rocket, a mine): `damage` to every other
    /// enemy near, less toward the edge (`edge` times at the radius).
    fn burst_damage(&mut self, at: V, radius: f32, damage: f32, edge: f32, except: u32, sound: Sfx) {
        self.rings.push(Ring { pos: at, age: 0.0, life: 0.3, radius, color: 0xFFFFB070 });
        self.burst(at, 10 + radius as usize / 10, 320.0 + radius, 0xFFFFB070);
        if sound == Sfx::RocketBlast {
            // a rocket's payoff: a second, wider ring, a hot core, more
            // fire and a shake
            self.rings.push(Ring { pos: at, age: 0.0, life: 0.5, radius: radius * 1.25, color: 0xFFFF6A3C });
            self.rings.push(Ring { pos: at, age: 0.0, life: 0.18, radius: radius * 0.45, color: 0xFFFFF4D0 });
            self.burst(at, 18, 520.0, 0xFFFF6A3C);
            self.burst(at, 8, 180.0, 0xFFFFF4D0);
            self.shake = (self.shake + 9.0).min(18.0);
        }
        self.cue(sound);
        let mut k = self.enemies.len();
        while k > 0 {
            k -= 1;
            let e = &self.enemies[k];
            let d = (e.pos - at).length();
            if e.id != except && d < radius + e.kind.radius() {
                let part = falloff((d - e.kind.radius()).max(0.0), 0.0, radius, edge);
                self.hurt_enemy(k, damage * part, false, Dmg::Blast);
            }
        }
    }

    /// Fire while the button is held, as fast as the weapon allows.
    fn fire(&mut self, f: f32) {
        self.fire_wait -= f;
        if !self.firing || self.fire_wait > 0.0 || self.reload_left > 0.0 {
            self.fire_wait = self.fire_wait.max(0.0);
            return;
        }
        let w = self.tune.arms[self.weapon];
        if self.clips[self.weapon] == 0 {
            self.reload();
            if self.reload_left <= 0.0 {
                // nothing to load: a dry click now and then
                self.cue(Sfx::Dry);
                self.fire_wait = 0.4;
            }
            return;
        }
        self.clips[self.weapon] -= 1;
        self.fire_wait += 1.0 / w.rate;
        let muzzle = self.muzzle();
        match w.fire {
            Fire::Shot => {
                for _ in 0..w.pellets {
                    let a = self.aim + (self.random() - 0.5) * w.spread;
                    let speed = w.speed * (0.9 + self.random() * 0.2);
                    // a bullet lives by its range (with its bounces); the time is
                    // only a guard, well past range / speed
                    self.bullets.push(Bullet { pos: muzzle, vel: V::angle(a) * speed, life: w.range / w.speed.max(1.0) * 1.5 + 0.5, damage: w.damage, pierce: w.pierce, bounces: w.bounces, homing: w.homing, splash: w.splash, dmg: w.dmg, look: w.look, dist: 0.0, range: w.range, fall: (w.falloff_start, w.falloff_min), blast_min: w.blast_min, foe: false, last: 0 });
                }
                self.particle(muzzle, V::angle(self.aim) * 120.0, 0.08, 10.0, 0xFFFFE08A);
                if w.look == Look::Rail {
                    // a heavy slug: a flash at the muzzle, a kick back
                    // and a small shake of the screen
                    self.rings.push(Ring { pos: muzzle, age: 0.0, life: 0.2, radius: 60.0, color: 0xFFB8DCFF });
                    self.burst(muzzle, 10, 420.0, 0xFFE8F4FF);
                    self.vel += V::angle(self.aim) * -260.0;
                    self.shake = (self.shake + 6.0).min(18.0);
                }
            }
            Fire::Beam => self.beam(muzzle, &w),
            Fire::Arc => self.arc(muzzle, &w),
            Fire::Mine => {
                if self.mines.len() >= MINES_MAX {
                    self.mines.remove(0);
                }
                self.mines.push(Mine { pos: self.pos, fuse: w.life, age: 0.0, beep: 0.5, damage: w.damage, radius: w.splash, edge: w.blast_min });
                self.rings.push(Ring { pos: self.pos, age: 0.0, life: 0.35, radius: 40.0, color: 0xFFFF5A52 });
            }
        }
        self.cue(w.sound);
        self.last_shot = self.time;
        if self.clips[self.weapon] == 0 {
            self.reload();
        }
    }

    /// One pulse of the beam: every enemy it touches, to the wall or to
    /// its range, weaker farther out.
    fn beam(&mut self, from: V, w: &Weapon) {
        let aim = V::angle(self.aim);
        let wall = to_wall(from, aim);
        let end = if (wall - from).length() > w.range { from + aim * w.range } else { wall };
        (self.beam_at, self.beam_end) = (self.time, end);
        let mut k = self.enemies.len();
        while k > 0 {
            k -= 1;
            let e = &self.enemies[k];
            if to_segment(e.pos, from, end) < e.kind.radius() + BEAM_WIDTH / 2.0 {
                let near = falloff((e.pos - from).length(), w.falloff_start, w.range, w.falloff_min);
                let crit = self.random() < 0.1;
                self.hurt_enemy(k, w.damage * near * if crit { 2.0 } else { 1.0 }, crit, Dmg::Energy);
            }
        }
    }

    /// The arc caster: the nearest enemy in front (within its cone of the
    /// aim and its range; weaker past its falloff start), then jumps to
    /// the nearest enemy not hit yet, `pierce` enemies in all, each hit a
    /// little weaker.
    fn arc(&mut self, from: V, w: &Weapon) {
        let (reach, cone, jumps) = (w.range, w.spread, w.pierce);
        let mut damage = w.damage;
        let aim = V::angle(self.aim);
        let mut hit = [0u32; 8];
        let mut at = from;
        let mut seed = self.random().to_bits();
        for jump in 0..jumps.min(8) as usize {
            let next = self
                .enemies
                .iter()
                .filter(|e| !hit[..jump].contains(&e.id))
                .filter(|e| {
                    let d = e.pos - at;
                    let l = d.length();
                    if jump == 0 { l < reach && (d.x * aim.x + d.y * aim.y) / l.max(1e-3) > cone.cos() } else { l < ARC_JUMP }
                })
                .map(|e| ((e.pos - at).length(), e.id, e.pos))
                .min_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, id, pos)) = next else {
                if jump == 0 {
                    // nothing in front: a short spark into the air
                    self.arcs.push(Arc { from, to: from + aim * 150.0, age: 0.0, seed });
                }
                break;
            };
            seed = seed.wrapping_mul(747_796_405).wrapping_add(2_891_336_453);
            if jump == 0 {
                damage *= falloff((pos - from).length(), w.falloff_start, w.range, w.falloff_min);
            }
            self.arcs.push(Arc { from: at, to: pos, age: 0.0, seed });
            hit[jump] = id;
            at = pos;
            if let Some(k) = self.enemies.iter().position(|e| e.id == id) {
                let crit = self.random() < 0.15;
                let d = damage * 0.85f32.powi(jump as i32) * if crit { 2.0 } else { 1.0 };
                self.hurt_enemy(k, d, crit, Dmg::Energy);
            }
        }
    }

    /// Core bursts whose time came. A burst that kills a core queues the
    /// next one with a delay, so one tick never runs a whole chain: each
    /// burst goes off in its own turn, in order.
    fn bursts(&mut self, f: f32) {
        for b in &mut self.blasts {
            b.delay -= f;
        }
        let mut i = 0;
        while i < self.blasts.len() {
            if self.blasts[i].delay > 0.0 {
                i += 1;
                continue;
            }
            let b = self.blasts.swap_remove(i);
            self.core_burst(&b);
        }
    }

    /// One core burst: blast damage to every enemy near (which may queue
    /// more bursts), damage to the player by distance (the crush shield
    /// takes half, a dash dodges it), a push, a shake, a deep sound, and
    /// the chain counter with its score bonus.
    fn core_burst(&mut self, b: &Blast) {
        self.cascade = b.chain;
        if b.chain > self.chain {
            self.chain = b.chain;
        }
        self.chain_left = CHAIN_TIME;
        if b.chain >= 2 {
            self.score += 40 * b.chain;
            self.cue(Sfx::Chain);
        }
        self.rings.push(Ring { pos: b.pos, age: 0.0, life: 0.45, radius: b.radius, color: 0xFFFF6CF0 });
        self.burst(b.pos, 18, 300.0 + b.radius * 2.0, 0xFFFF9AF4);
        self.burst(b.pos, 8, 200.0, 0xFFFFF0FF);
        self.cue(Sfx::CoreBlast);
        self.shake = (self.shake + 7.0).min(18.0);
        let mut k = self.enemies.len();
        while k > 0 {
            k -= 1;
            let d = self.enemies[k].pos - b.pos;
            if d.length() < b.radius + self.enemies[k].kind.radius() {
                self.enemies[k].vel += d.norm() * 380.0;
                self.hurt_enemy(k, b.damage, false, Dmg::Blast);
            }
        }
        let d = self.pos - b.pos;
        let l = d.length();
        if l < b.radius + PLAYER_R && !self.dashing() && self.mode == Mode::Play {
            let near = 1.0 - 0.5 * (l / b.radius).min(1.0);
            let part = if self.crushing { CRUSH_BLAST } else { 1.0 };
            self.vel += d.norm() * 420.0;
            self.damage((b.damage * near * part) as f64);
        }
        self.cascade = 0;
    }

    /// Mines: they beep, faster as the fuse runs out, and burst when an
    /// enemy touches one (once armed) or when the fuse ends.
    fn move_mines(&mut self, f: f32) {
        let mut i = 0;
        while i < self.mines.len() {
            let m = &mut self.mines[i];
            (m.fuse, m.age, m.beep) = (m.fuse - f, m.age + f, m.beep - f);
            let beep = m.beep <= 0.0;
            if beep {
                m.beep = if m.fuse < 2.0 { 0.25 } else { 0.8 };
            }
            let (pos, armed) = (m.pos, m.age >= MINE_ARM);
            let touched = armed && self.enemies.iter().any(|e| (e.pos - pos).length() < e.kind.radius() + 14.0);
            if touched || m.fuse <= 0.0 {
                let m = self.mines.swap_remove(i);
                self.burst_damage(m.pos, m.radius, m.damage, m.edge, 0, Sfx::MineBlast);
                self.shake = (self.shake + 6.0).min(18.0);
            } else {
                if beep {
                    self.cue(Sfx::MineBeep);
                }
                i += 1;
            }
        }
    }

    /// Start a reload, when there is something to load.
    pub fn reload(&mut self) {
        let w = &self.tune.arms[self.weapon];
        if self.reload_left <= 0.0 && self.clips[self.weapon] < w.mag && self.reserve >= w.cost {
            (self.reload_left, self.reload_time) = (w.reload, w.reload);
            self.cue(Sfx::Reload);
        }
    }

    fn move_pickups(&mut self, f: f32) {
        let mut i = 0;
        while i < self.pickups.len() {
            let p = &mut self.pickups[i];
            p.life -= f;
            let to = self.pos - p.pos;
            let d = to.length();
            // close pickups fly to the player
            if d < 150.0 {
                p.pos += to.norm() * (420.0 * f).min(d);
            }
            if d < PLAYER_R + 16.0 {
                let loot = self.pickups.swap_remove(i).loot;
                self.collect(loot);
            } else if self.pickups[i].life <= 0.0 {
                self.pickups.swap_remove(i);
            } else {
                i += 1;
            }
        }
    }

    fn effects(&mut self, f: f32) {
        for p in &mut self.particles {
            p.pos += p.vel * f;
            p.vel = p.vel * (1.0 - (f * 5.0).min(1.0));
            p.life -= f;
        }
        self.particles.retain(|p| p.life > 0.0);
        for r in &mut self.rings {
            r.age += f;
        }
        self.rings.retain(|r| r.age < r.life);
        for a in &mut self.arcs {
            a.age += f;
        }
        self.arcs.retain(|a| a.age < ARC_LIFE);
    }

    fn particle(&mut self, pos: V, vel: V, life: f32, size: f32, color: u32) {
        if self.particles.len() < 600 {
            self.particles.push(Particle { pos, vel, life, max: life, size, color });
        }
    }

    /// Sparks flying out from `pos`.
    fn burst(&mut self, pos: V, n: usize, speed: f32, color: u32) {
        for _ in 0..n {
            let a = self.random() * std::f32::consts::TAU;
            let s = speed * (0.3 + self.random() * 0.7);
            let life = 0.3 + self.random() * 0.4;
            let size = 2.0 + self.random() * 4.0;
            self.particle(pos, V::angle(a) * s, life, size, color);
        }
    }

    // ---- hits, kills, levels and loot ---------------------------------

    /// The shield takes damage first, then health. At no health the game
    /// is over.
    pub fn damage(&mut self, amount: f64) {
        if self.mode == Mode::Over {
            return;
        }
        let to_shield = amount.min(self.shield);
        self.shield -= to_shield;
        self.health = (self.health - (amount - to_shield)).max(0.0);
        self.since_damage = 0.0;
        self.hurt_at = self.time;
        self.shake = (self.shake + amount as f32 * 0.6).min(18.0);
        self.cue(Sfx::Hurt);
        if self.health <= 0.0 {
            let p = self.pos;
            self.burst(p, 40, 500.0, 0xFF5CE1E6);
            self.best = self.best.max(self.score);
            (self.mode, self.menu, self.firing) = (Mode::Over, 0, false);
            self.stop_crush();
        }
    }

    /// A hit of `damage` of kind `ty` on enemy `k`, through its layers.
    /// Each layer shows its own hit: a shield ripples blue, armor throws
    /// grey chips, health flashes white.
    fn hurt_enemy(&mut self, k: usize, damage: f32, crit: bool, ty: Dmg) {
        // a linker's shield is its group's pool: the hit drains the pool
        let g = match self.enemies[k].group {
            0 => None,
            id => self.groups.iter().position(|g| g.id == id),
        };
        let e = &mut self.enemies[k];
        if let Some(g) = g {
            (e.life.shield, e.life.shield_max) = (self.groups[g].pool, self.groups[g].pool_max);
        }
        let (dealt, layer) = e.life.hit(damage, ty);
        if let Some(g) = g {
            self.groups[g].pool = e.life.shield;
            if layer == Layer::Shield {
                self.groups[g].calm = 0.0;
            }
        }
        let e = &mut self.enemies[k];
        let pos = e.pos;
        let (spark, n) = match layer {
            Layer::Shield => {
                e.ripple = 0.18;
                (0xFF6CB4FF, 3)
            }
            Layer::Armor => (0xFFE0B860, 3),
            Layer::Health => {
                e.flash = 0.07;
                (if crit { 0xFFFFC54D } else { 0xFFFFE9C0 }, 3)
            }
        };
        self.hits.push(Hit { pos, amount: dealt.round() as u32, crit, layer });
        (self.last_hit, self.last_crit) = (self.time, crit);
        self.burst(pos, n, 220.0, spark);
        self.cue(if crit { Sfx::Crit } else { Sfx::Hit });
        if self.enemies[k].life.hp <= 0.0 {
            self.kill(k, crit);
        }
    }

    fn kill(&mut self, k: usize, crit: bool) {
        let e = self.enemies.swap_remove(k);
        if let Some(g) = self.groups.iter_mut().find(|g| g.id == e.group) {
            // its tethers break; the pool shrinks to the share of the rest
            g.members[e.slot] = 0;
            g.pool_max = g.share * g.alive() as f32;
            g.pool = g.pool.min(g.pool_max);
        }
        self.groups.retain(|g| g.alive() > 0);
        let (victim, .., base) = e.kind.stats();
        if self.combo_left > 0.0 {
            self.combo = (self.combo + 1).min(COMBO_MAX);
        }
        self.combo_left = COMBO_TIME;
        let score = base * self.combo;
        self.score += score;
        self.kills += 1;
        self.meter = (self.meter + METER_KILL).min(METER_MAX);
        let how = if self.cascade > 1 {
            "Chain"
        } else if self.cascade == 1 {
            "Burst"
        } else if self.crushing && e.ground > 0.0 {
            "Crush"
        } else {
            WEAPONS[self.weapon].code
        };
        self.notes.push(Note::Kill { victim, weapon: how, score, crit });
        let r = e.kind.radius();
        self.burst(e.pos, 10 + r as usize / 2, 300.0 + r * 6.0, 0xFFFF7A52);
        self.burst(e.pos, 6, 160.0, 0xFFFFD9A0);
        self.rings.push(Ring { pos: e.pos, age: 0.0, life: 0.45, radius: r * 3.0, color: 0xFFFFB070 });
        self.cue(if e.kind.big() { Sfx::BigKill } else { Sfx::Kill });
        if e.kind == Kind::Splitter {
            // three mites fly out
            for i in 0..3 {
                let out = V::angle(i as f32 * std::f32::consts::TAU / 3.0 + self.random());
                self.spawn(Kind::Mite, e.pos + out * 14.0);
                if let Some(m) = self.enemies.last_mut() {
                    (m.vel, m.wait, m.bite) = (out * 320.0, 0.0, 0.4);
                }
            }
        }
        if let Some((damage, radius)) = e.kind.core() {
            // the core bursts a moment later; in a chain, the next link
            let (delay, chain) = if self.cascade > 0 { (CHAIN_DELAY, self.cascade + 1) } else { (BLAST_DELAY, 1) };
            self.blasts.push(Blast { pos: e.pos, delay, wait: delay, radius, damage: damage * self.toughness().sqrt(), chain });
        }
        self.drop_loot(e.kind, e.pos);
        self.gain(base / 10);
    }

    /// Experience: at enough a new level, which fills the shield, gives
    /// some health and meter, and may unlock a weapon.
    pub fn gain(&mut self, xp: u32) {
        self.xp += xp;
        while self.xp >= xp_for(self.level) {
            self.level += 1;
            self.shield = 100.0;
            self.health = (self.health + 5.0).min(self.max_health());
            self.meter = (self.meter + 20.0).min(METER_MAX);
            let weapon = WEAPONS.iter().position(|w| w.level == self.level);
            if let Some(w) = weapon {
                (self.owned[w], self.clips[w]) = (true, self.tune.arms[w].mag);
                self.give(Item::Weapon(w));
                self.cue(Sfx::Unlock);
            } else {
                self.cue(Sfx::LevelUp);
            }
            self.notes.push(Note::Level { level: self.level, weapon });
            self.rings.push(Ring { pos: self.pos, age: 0.0, life: 0.7, radius: 200.0, color: 0xFF5CE1E6 });
        }
    }

    fn drop_loot(&mut self, kind: Kind, pos: V) {
        let r = self.random();
        let loot = match kind {
            // big enemies always carry something
            Kind::Brute => Some(Loot::Item(if r < 0.65 { Item::Medkit } else { Item::ChargeCell })),
            Kind::Carrier => Some(Loot::Item(if r < 0.5 { Item::ShieldCell } else { Item::ChargeCell })),
            Kind::Mite => (r < 0.04).then_some(Loot::Ammo),
            _ => {
                let low = self.reserve + self.clips[self.weapon] * self.tune.arms[self.weapon].cost < 50;
                if r < if low { 0.3 } else { 0.1 } {
                    Some(Loot::Ammo)
                } else if (0.30..0.36).contains(&r) {
                    Some(Loot::Item(Item::Medkit))
                } else if (0.36..0.40).contains(&r) {
                    Some(Loot::Item(Item::ShieldCell))
                } else if (0.40..0.425).contains(&r) {
                    Some(Loot::Item(Item::ChargeCell))
                } else {
                    None
                }
            }
        };
        if let Some(loot) = loot {
            self.pickups.push(Pickup { pos, loot, life: 16.0 });
        }
    }

    /// The player took a pickup: ammo goes to the reserve, the rest into
    /// the inventory.
    pub fn collect(&mut self, loot: Loot) {
        self.cue(Sfx::Pickup);
        match loot {
            Loot::Ammo => {
                let n = PICKUP_AMMO.min(RESERVE_MAX - self.reserve.min(RESERVE_MAX));
                self.reserve += n;
                self.notes.push(Note::Ammo(n));
            }
            Loot::Item(Item::Weapon(w)) if self.owned[w] => self.collect(Loot::Ammo),
            Loot::Item(item) => {
                if let Item::Weapon(w) = item {
                    (self.owned[w], self.clips[w]) = (true, self.tune.arms[w].mag);
                }
                self.notes.push(Note::Picked(item.info().1));
                self.give(item);
            }
        }
    }

    /// Put `item` into the inventory, on its stack when there is one.
    pub fn give(&mut self, item: Item) {
        if let Some(stack) = self.items.iter_mut().find(|s| s.0 == item) {
            stack.1 += 1;
        } else if self.items.len() < SLOTS {
            self.items.push((item, 1));
        }
        self.items_version += 1;
    }

    /// Use or equip the item in slot `i`. False: it can not be used now.
    pub fn use_slot(&mut self, i: usize) -> bool {
        let Some(&(item, _)) = self.items.get(i) else { return false };
        let used = match item {
            Item::Medkit if self.health < self.max_health() => {
                self.health = (self.health + 50.0).min(self.max_health());
                true
            }
            Item::ShieldCell if self.shield < 100.0 => {
                self.shield = 100.0;
                true
            }
            Item::ChargeCell if self.meter < METER_MAX || self.since_used.iter().zip(COOLDOWNS).any(|(t, c)| *t < c) => {
                self.since_used = COOLDOWNS;
                self.meter = METER_MAX;
                true
            }
            Item::Weapon(w) => {
                self.equip(w);
                // a weapon stays in the inventory
                self.items_version += 1;
                return true;
            }
            _ => false,
        };
        if used {
            self.items[i].1 -= 1;
            if self.items[i].1 == 0 {
                self.items.remove(i);
            }
            self.items_version += 1;
        }
        used
    }

    /// Take weapon `w` in hand, when the player has it.
    pub fn equip(&mut self, w: usize) {
        if w < WEAPONS.len() && self.owned[w] && self.weapon != w {
            (self.weapon, self.reload_left, self.fire_wait) = (w, 0.0, 0.2);
            self.cue(Sfx::Switch);
            if self.clips[w] == 0 {
                self.reload();
            }
        }
    }

    /// The effects' (or the music's) volume one step up or down.
    pub fn volume(&mut self, music: bool, up: bool) {
        let v = if music { &mut self.music_volume } else { &mut self.sfx_volume };
        *v = if up { (*v + VOLUME_STEP).min(100) } else { v.saturating_sub(VOLUME_STEP) };
    }

    /// Knob `i` of the tuning panel set to `v` (a number field changed).
    #[cfg_attr(not(feature = "tuning"), allow(dead_code))]
    pub fn set_knob(&mut self, i: usize, v: f32) {
        if let Some(k) = self.knobs.get(i) {
            self.tune.set(k, v);
            self.knob = i;
            self.tune_version += 1;
            for (w, c) in self.clips.iter_mut().enumerate() {
                *c = (*c).min(self.tune.arms[w].mag);
            }
            self.health = self.health.min(self.max_health());
        }
    }

    /// Knob `i` of the tuning panel one step up (1) or down (-1). It works
    /// at once: the game reads its numbers each tick.
    pub fn nudge(&mut self, i: usize, dir: i32) {
        if let Some(k) = self.knobs.get(i) {
            self.tune.nudge(k, dir);
            self.knob = i;
            self.tune_version += 1;
            // a smaller magazine holds no more than it can
            for (w, c) in self.clips.iter_mut().enumerate() {
                *c = (*c).min(self.tune.arms[w].mag);
            }
            self.health = self.health.min(self.max_health());
        }
    }

    /// The next weapon the player has, up (`step` 1) or down (-1) the
    /// list, round the end.
    pub fn cycle(&mut self, step: i32) {
        let n = WEAPONS.len() as i32;
        let mut w = self.weapon as i32;
        for _ in 0..n {
            w = (w + step).rem_euclid(n);
            if self.owned[w as usize] {
                break;
            }
        }
        self.equip(w as usize);
    }

    /// The mouse wheel (logical pixels, positive towards the user): one
    /// weapon for each notch, or for each 60 pixels of a touchpad.
    pub fn wheel(&mut self, dy: f32, notch: bool) {
        if !self.playing() {
            return;
        }
        if notch {
            self.wheel = 0.0;
            if dy != 0.0 {
                self.cycle(if dy > 0.0 { 1 } else { -1 });
            }
            return;
        }
        self.wheel += dy;
        while self.wheel.abs() >= 60.0 {
            let step = if self.wheel > 0.0 { 1 } else { -1 };
            self.wheel -= 60.0 * step as f32;
            self.cycle(step);
        }
    }

    // ---- abilities ------------------------------------------------------

    /// Q the crush shield (on and off), E pulse, Space dash. While one
    /// charges, the key does nothing but a short "denied" flash on the HUD.
    pub fn use_ability(&mut self, i: usize) {
        if !self.playing() {
            return;
        }
        let p = self.pos;
        if i == 0 {
            if self.crushing {
                self.stop_crush();
            } else if self.meter < METER_START {
                self.denied[0] = self.time;
            } else {
                (self.crushing, self.crush_wait, self.crush_at) = (true, 0.0, self.time);
                self.rings.push(Ring { pos: p, age: 0.0, life: 0.5, radius: CRUSH_RADIUS * 2.2, color: 0xFFFFC54D });
                self.burst(p, 20, 500.0, 0xFFFFC54D);
                self.cue(Sfx::ShieldOn);
            }
            return;
        }
        if self.since_used[i] < COOLDOWNS[i] {
            self.denied[i] = self.time;
            return;
        }
        self.since_used[i] = 0.0;
        if i == 1 {
            self.rings.push(Ring { pos: p, age: 0.0, life: 0.45, radius: PULSE_RADIUS, color: 0xFF5CE1E6 });
            self.burst(p, 24, 700.0, 0xFF8EF0F3);
            self.cue(Sfx::Pulse);
            self.bullets.retain(|b| !b.foe || (b.pos - p).length() > PULSE_RADIUS);
            let mut k = self.enemies.len();
            while k > 0 {
                k -= 1;
                let d = self.enemies[k].pos - p;
                if d.length() < PULSE_RADIUS + self.enemies[k].kind.radius() {
                    self.enemies[k].vel = d.norm() * PULSE_PUSH;
                    self.hurt_enemy(k, PULSE_DAMAGE, false, Dmg::Blast);
                }
            }
        } else {
            let dir = self.move_dir();
            self.dash_dir = if dir.length() > 0.0 { dir } else { V::angle(self.aim) };
            self.dash_left = DASH_TIME;
            self.cue(Sfx::Dash);
        }
    }

    // ---- input ----------------------------------------------------------

    fn hold(&mut self, key: &Key, down: bool) {
        let bit = match key {
            Key::Char('w') | Key::Up => UP,
            Key::Char('s') | Key::Down => DOWN,
            Key::Char('a') | Key::Left => LEFT,
            Key::Char('d') | Key::Right => RIGHT,
            _ => return,
        };
        if down { self.held |= bit } else { self.held &= !bit }
    }

    /// A key went down (`repeat`: the system repeats a held key). False:
    /// quit. A held key repeats only where that helps (moving in the
    /// menus): Escape, Tab, I, Enter, M, the weapon keys and the ability
    /// keys act once per press. Else a held Escape would pause and resume
    /// many times a second, and the game would look as if it did not take
    /// the key.
    pub fn key(&mut self, key: &Key, repeat: bool) -> bool {
        let toggles = matches!(key, Key::Escape | Key::Tab | Key::Enter | Key::Space | Key::Char('i' | 'q' | 'e' | 'r' | 'm' | 'n' | 'p' | '0'..='9'));
        if repeat && toggles {
            return true;
        }
        if self.playing() || matches!(key, Key::Char(_)) {
            self.hold(key, true);
        }
        if *key == Key::Char('m') {
            self.muted = !self.muted;
            return true;
        }
        if *key == Key::Char('n') {
            self.music = !self.music;
            return true;
        }
        // P: the hidden tuning panel, from play or from itself
        if *key == Key::Char('p') && cfg!(feature = "tuning") && matches!(self.mode, Mode::Play | Mode::Tuning) {
            (self.mode, self.firing) = (if self.mode == Mode::Play { Mode::Tuning } else { Mode::Play }, false);
            return true;
        }
        match self.mode {
            Mode::Title => {
                if matches!(key, Key::Enter | Key::Space) {
                    self.mode = Mode::Play;
                }
            }
            Mode::Paused | Mode::Over => {
                let n = self.menu_entries().len();
                match key {
                    Key::Escape if self.mode == Mode::Paused => self.mode = Mode::Play,
                    Key::Up | Key::Char('w') => self.menu = (self.menu + n - 1) % n,
                    Key::Down | Key::Char('s') | Key::Tab => self.menu = (self.menu + 1) % n,
                    Key::Left | Key::Right if self.mode == Mode::Paused => {
                        let up = *key == Key::Right;
                        match self.menu_entries()[self.menu.min(n - 1)] {
                            "effects" => self.volume(false, up),
                            "music" => self.volume(true, up),
                            _ => {}
                        }
                    }
                    Key::Enter | Key::Space => return self.menu_action(self.menu_entries()[self.menu.min(n - 1)]),
                    _ => {}
                }
            }
            Mode::Tuning => {
                let n = self.knobs.len();
                match key {
                    Key::Escape => self.mode = Mode::Play,
                    Key::Up => self.knob = (self.knob + n - 1) % n,
                    Key::Down => self.knob = (self.knob + 1) % n,
                    Key::Left => self.nudge(self.knob, -1),
                    Key::Right => self.nudge(self.knob, 1),
                    _ => {}
                }
            }
            Mode::Inventory => {
                let (n, c) = (SLOTS, COLUMNS);
                match key {
                    Key::Escape | Key::Tab | Key::Char('i') => self.mode = Mode::Play,
                    Key::Left => self.slot = (self.slot + n - 1) % n,
                    Key::Right => self.slot = (self.slot + 1) % n,
                    Key::Up => self.slot = (self.slot + n - c) % n,
                    Key::Down => self.slot = (self.slot + c) % n,
                    Key::Enter | Key::Space => _ = self.use_slot(self.slot),
                    _ => {}
                }
            }
            Mode::Play => match key {
                Key::Escape => (self.mode, self.menu, self.firing) = (Mode::Paused, 0, false),
                Key::Tab | Key::Char('i') => (self.mode, self.firing) = (Mode::Inventory, false),
                Key::Char('q') => self.use_ability(0),
                Key::Char('e') => self.use_ability(1),
                Key::Space => self.use_ability(2),
                Key::Char('r') => self.reload(),
                Key::Char(c @ '0'..='9') => self.equip(weapon_key(*c)),
                _ => {}
            },
        }
        true
    }

    /// A key went up.
    pub fn key_up(&mut self, key: &Key) {
        self.hold(key, false);
    }

    /// The left mouse button. It only fires during play.
    pub fn button(&mut self, pressed: bool) {
        self.firing = pressed && self.playing();
    }

    /// The window lost the keyboard: let go of every key, and pause.
    pub fn focus_lost(&mut self) {
        (self.held, self.firing) = (0, false);
        if self.playing() {
            (self.mode, self.menu) = (Mode::Paused, 0);
        }
    }

    /// An entry of the pause menu or the game over screen, or the HUD's
    /// sound button, was chosen. False: quit.
    pub fn menu_action(&mut self, name: &str) -> bool {
        match name {
            "resume" if self.mode == Mode::Paused => self.mode = Mode::Play,
            "restart" => self.restart(),
            "mute" => self.muted = !self.muted,
            "effects-down" | "effects-up" => self.volume(false, name.ends_with("up")),
            "music-down" | "music-up" => self.volume(true, name.ends_with("up")),
            // the defaults again; the file is written at once, so it
            // holds no changes any more
            "tune-reset" => {
                self.tune = Tune::default();
                self.tune_version += 1;
                self.save_now = true;
            }
            "tune-save" => self.save_now = true,
            "tune-print" => {
                eprint!("{}", self.tune.text(&self.knobs));
                self.notes.push(Note::Picked("tuning (printed to the log)"));
            }
            "tune-close" => self.mode = Mode::Play,
            "start" if self.mode == Mode::Title => self.mode = Mode::Play,
            "quit" => return false,
            _ => {}
        }
        true
    }

    // ---- a player for pictures and tests ---------------------------------

    /// Play by itself for one step: aim at the nearest enemy and fire,
    /// keep away from enemies that come close, use the abilities when
    /// they help, and take the newest weapon in hand. For `--shots`, the
    /// demo and the tests.
    #[cfg(any(test, feature = "shots"))]
    pub fn autopilot(&mut self) {
        if !self.playing() {
            return;
        }
        let nearest = self.enemies.iter().min_by(|a, b| (a.pos - self.pos).length().total_cmp(&(b.pos - self.pos).length())).map(|e| (e.pos, e.vel));
        self.held = 0;
        let Some((target, vel)) = nearest else {
            // nothing to fight: walk to the middle and pick things up
            self.firing = false;
            let to = self.pickups.first().map_or(ARENA * 0.5, |p| p.pos) - self.pos;
            self.steer(to, 40.0);
            return;
        };
        if let Some(w) = (0..WEAPONS.len()).rev().find(|&w| self.owned[w])
            && w != self.weapon
            && self.reload_left <= 0.0
        {
            self.equip(w);
        }
        let to = target - self.pos;
        let lead = target + vel * (to.length() / 1100.0);
        let s = self.to_screen(lead);
        self.mouse = (s.x, s.y);
        self.firing = to.length() < 700.0;
        let close = self.enemies.iter().filter(|e| (e.pos - self.pos).length() < 170.0).count();
        if close >= 3 {
            self.use_ability(1);
        }
        let near = self.enemies.iter().filter(|e| (e.pos - self.pos).length() < 260.0).count();
        if !self.crushing && near >= 3 && self.meter >= 50.0 {
            self.use_ability(0);
        }
        // back away from close enemies, else circle around the middle;
        // in the crush shield, go at them
        if self.crushing {
            self.steer(to, 0.0);
        } else if to.length() < 220.0 {
            self.steer(to * -1.0, 0.0);
            if to.length() < 70.0 {
                self.use_ability(2);
            }
        } else {
            let mid = ARENA * 0.5 - self.pos;
            self.steer(to.side() + mid * 0.6, 0.0);
        }
    }

    /// The next wave is wave `n`, and it comes soon (for pictures of later
    /// waves).
    #[cfg(any(test, all(feature = "shots", not(target_arch = "wasm32"))))]
    pub fn skip_to_wave(&mut self, n: u32) {
        (self.wave, self.wave_break, self.to_spawn) = (n - 1, 0.5, 0);
    }

    /// Reach level `n` at once, with its weapons (for pictures and tests).
    #[cfg(any(test, all(feature = "shots", not(target_arch = "wasm32"))))]
    pub fn skip_to_level(&mut self, n: u32) {
        while self.level < n {
            let need = xp_for(self.level) - self.xp;
            self.gain(need);
        }
    }

    #[cfg(any(test, feature = "shots"))]
    fn steer(&mut self, to: V, dead: f32) {
        let pairs = [(to.x > dead, RIGHT), (to.x < -dead, LEFT), (to.y > dead, DOWN), (to.y < -dead, UP)];
        for (on, bit) in pairs {
            if on && to.length() > dead {
                self.held |= bit;
            }
        }
    }
}

/// The way to step aside from the nearest player rocket that will pass
/// within reach of an enemy at `pos` (radius `r`) in the next moment.
fn dodge(bullets: &[Bullet], pos: V, r: f32) -> Option<V> {
    let mut best: Option<(f32, V)> = None;
    for b in bullets.iter().filter(|b| b.look == Look::Rocket && !b.foe) {
        let rel = pos - b.pos;
        let speed2 = b.vel.x * b.vel.x + b.vel.y * b.vel.y;
        let t = (rel.x * b.vel.x + rel.y * b.vel.y) / speed2.max(1e-3);
        if !(0.0..DODGE_SEE).contains(&t) {
            continue;
        }
        let miss = rel - b.vel * t;
        if miss.length() < r + 40.0 && best.is_none_or(|(bt, _)| t < bt) {
            // away from the line; straight on the line, to its right
            let away = if miss.length() > 1.0 { miss.norm() } else { b.vel.norm().side() };
            best = Some((t, away));
        }
    }
    best.map(|b| b.1)
}

trait SqKey {
    /// The squared distance as a key for a search, with the point.
    fn length_sq_key(self, p: V) -> (f32, V);
}
impl SqKey for V {
    fn length_sq_key(self, p: V) -> (f32, V) {
        (self.x * self.x + self.y * self.y, p)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 1.0 / 60.0;

    fn run(game: &mut Game, seconds: f64) {
        for _ in 0..(seconds / DT).round() as usize {
            game.tick(DT);
        }
    }

    /// A game with no waves coming, so a test sets up its own enemies.
    fn quiet() -> Game {
        let mut game = Game::new(7);
        game.wave_break = 1e9;
        game
    }

    /// Aim the pointer at a point of the world.
    fn aim_at(game: &mut Game, p: V) {
        let s = game.to_screen(p);
        game.mouse = (s.x, s.y);
    }

    /// A game at `level` with weapon `w` in hand and much ammo.
    fn armed(level: u32, w: usize) -> Game {
        let mut game = quiet();
        game.skip_to_level(level);
        game.reserve = RESERVE_MAX;
        game.key(&Key::Char(key_of(w)), false);
        assert_eq!(game.weapon, w);
        game.fire_wait = 0.0;
        game
    }

    #[test]
    fn a_shield_takes_damage_before_armor_and_health() {
        let mut l = Layers::new(100.0, 30.0, 50.0);
        assert_eq!(l.hit(20.0, Dmg::Kinetic), (20.0, Layer::Shield));
        assert_eq!((l.shield, l.armor, l.hp), (10.0, 50.0, 100.0));
        // 10 breaks the shield, the other 10 meet the armor (less 4 a hit,
        // times 0.7)
        let (dealt, first) = l.hit(20.0, Dmg::Kinetic);
        assert_eq!(first, Layer::Shield);
        assert!((l.armor - (50.0 - 6.0 * 0.7)).abs() < 1e-4 && l.shield == 0.0, "{l:?}");
        assert!((dealt - (10.0 + 6.0 * 0.7)).abs() < 1e-4);
        assert_eq!(l.hp, 100.0, "health untouched while armor holds");
        // through all the armor into health
        let (_, first) = l.hit(200.0, Dmg::Pierce);
        assert_eq!(first, Layer::Armor);
        assert_eq!(l.armor, 0.0);
        assert!(l.hp < 100.0);
    }

    #[test]
    fn armor_cuts_kinetic_hits_but_not_armor_piercing_ones() {
        let armor_loss = |ty: Dmg| {
            let mut l = Layers::new(100.0, 0.0, 500.0);
            l.hit(14.0, ty);
            500.0 - l.armor
        };
        assert!(armor_loss(Dmg::Kinetic) < 14.0 * 0.75, "kinetic {}", armor_loss(Dmg::Kinetic));
        assert!(armor_loss(Dmg::Pierce) >= 14.0, "piercing {}", armor_loss(Dmg::Pierce));
        assert!(armor_loss(Dmg::Energy) > armor_loss(Dmg::Pierce), "energy melts plating");
        // a small kinetic hit does nothing to thick plating
        let mut l = Layers::new(100.0, 0.0, 50.0);
        assert_eq!(l.hit(ARMOR_BLOCK, Dmg::Kinetic).0, 0.0);
        // with no armor, every kind does its full damage to health
        for ty in [Dmg::Kinetic, Dmg::Pierce, Dmg::Energy, Dmg::Blast] {
            let mut l = Layers::new(100.0, 0.0, 0.0);
            assert_eq!(l.hit(10.0, ty), (10.0, Layer::Health));
        }
    }

    #[test]
    fn blasts_break_shields_faster_than_energy() {
        let hits = |ty: Dmg| {
            let mut l = Layers::new(50.0, 100.0, 0.0);
            (1..).find(|_| {
                l.hit(10.0, ty);
                l.shield <= 0.0
            })
        };
        assert!(hits(Dmg::Blast) < hits(Dmg::Kinetic) && hits(Dmg::Kinetic) < hits(Dmg::Energy), "{:?} {:?} {:?}", hits(Dmg::Blast), hits(Dmg::Kinetic), hits(Dmg::Energy));
    }

    #[test]
    fn a_shield_comes_back_after_its_delay() {
        let mut l = Layers::new(50.0, 60.0, 0.0);
        l.hit(40.0, Dmg::Kinetic);
        assert_eq!(l.shield, 20.0);
        for _ in 0..(SHIELD_DELAY * 60.0) as usize - 6 {
            l.regen(1.0 / 60.0, SHIELD_DELAY, SHIELD_REGEN);
        }
        assert_eq!(l.shield, 20.0, "not before the delay");
        for _ in 0..240 {
            l.regen(1.0 / 60.0, SHIELD_DELAY, SHIELD_REGEN);
        }
        assert_eq!(l.shield, 60.0, "then it fills again");
        // armor does not come back
        let mut l = Layers::new(50.0, 0.0, 60.0);
        l.hit(30.0, Dmg::Pierce);
        let armor = l.armor;
        for _ in 0..600 {
            l.regen(1.0 / 60.0, SHIELD_DELAY, SHIELD_REGEN);
        }
        assert_eq!(l.armor, armor);
    }

    #[test]
    fn hits_show_the_layer_they_land_on() {
        let mut game = quiet();
        game.spawn(Kind::Carrier, game.pos + v(300.0, 0.0));
        game.hurt_enemy(0, 10.0, false, Dmg::Blast);
        assert_eq!(game.hits.last().map(|h| h.layer), Some(Layer::Shield));
        assert!(game.enemies[0].ripple > 0.0);
        (game.enemies[0].life.shield, game.enemies[0].life.calm) = (0.0, 0.0);
        game.hurt_enemy(0, 30.0, false, Dmg::Energy);
        assert_eq!(game.hits.last().map(|h| (h.layer, h.amount)), Some((Layer::Armor, 48)));
    }

    #[test]
    fn damage_falls_off_over_distance() {
        // the carbine: full to 450, 0.6 times at 900, nothing past it
        let w = &WEAPONS[0];
        assert_eq!(falloff(w.falloff_start, w.falloff_start, w.range, w.falloff_min), 1.0);
        assert!((falloff(w.range, w.falloff_start, w.range, w.falloff_min) - w.falloff_min).abs() < 1e-6);
        assert!((falloff(675.0, 450.0, 900.0, 0.6) - 0.8).abs() < 1e-6, "half way, a straight line");
        let shot = |at: f32| {
            let mut game = quiet();
            let p = game.pos + v(-at, 0.0);
            game.pos = v(ARENA.x - 40.0, ARENA.y / 2.0);
            let target = game.pos + v(-at, 0.0);
            let _ = p;
            game.spawn(Kind::Brute, target);
            aim_at(&mut game, target);
            game.random_off();
            game.button(true);
            game.tick(DT);
            game.button(false);
            run(&mut game, 1.2);
            game.hits.first().map(|h| h.amount)
        };
        // the muzzle is 26 in front of the ship, the brute 34 wide: the
        // slug meets it about 60 before its middle
        assert_eq!(shot(300.0), Some(14), "full damage near");
        let far = shot(w.range + 20.0).expect("a hit at the end of the range");
        assert!((8..=10).contains(&far), "about 0.6 times at the range: {far}");
        assert_eq!(shot(w.range + 200.0), None, "past the range the slug is gone");
        // the rail rifle loses nothing over its range
        assert_eq!(falloff(1700.0, WEAPONS[6].falloff_start, WEAPONS[6].range, WEAPONS[6].falloff_min), 1.0);
    }

    #[test]
    fn a_burst_is_weaker_at_its_edge() {
        let mut game = quiet();
        let at = game.pos + v(0.0, -400.0);
        game.spawn(Kind::Brute, at);
        game.spawn(Kind::Brute, at + v(150.0, 0.0));
        game.burst_damage(at, 140.0, 100.0, 0.4, 0, Sfx::Explode);
        let near = game.enemies.iter().find(|e| (e.pos - at).length() < 1.0).map(|e| e.life.max_hp - e.life.hp).unwrap();
        let edge = game.enemies.iter().find(|e| (e.pos - at).length() > 100.0).map(|e| e.life.max_hp - e.life.hp).unwrap();
        assert!((near - 100.0).abs() < 1e-3, "full at the middle: {near}");
        assert!(edge < 60.0 && edge > 40.0, "toward the edge, less: {edge}");
        // a rocket's burst does not lose over the rocket's flight
        let r = &WEAPONS[3];
        assert_eq!(falloff(r.range * 0.9, r.falloff_start, r.range, r.falloff_min), 1.0);
    }

    #[test]
    fn a_held_key_toggles_once() {
        let mut game = quiet();
        assert!(game.key(&Key::Escape, false));
        for _ in 0..7 {
            game.key(&Key::Escape, true);
        }
        assert_eq!(game.mode, Mode::Paused);
        // moving in the menu repeats
        for _ in 0..2 {
            game.key(&Key::Down, true);
        }
        assert_eq!(game.menu, 2);
        game.key(&Key::Escape, false);
        game.key(&Key::Tab, false);
        game.key(&Key::Tab, true);
        assert_eq!(game.mode, Mode::Inventory);
    }

    #[test]
    fn keys_move_the_player() {
        let mut game = quiet();
        let start = game.pos;
        game.key(&Key::Char('d'), false);
        run(&mut game, 0.5);
        assert!(game.pos.x > start.x + 100.0, "moved right: {:?}", game.pos);
        game.key_up(&Key::Char('d'));
        game.key(&Key::Up, false);
        run(&mut game, 0.5);
        game.key_up(&Key::Up);
        assert!(game.pos.y < start.y - 100.0);
        let here = game.pos;
        run(&mut game, 0.5);
        assert!((game.pos - here).length() < 20.0, "stops when the keys are up");
    }

    #[test]
    fn shooting_kills_an_enemy_and_scores() {
        let mut game = quiet();
        let at = game.pos + v(250.0, 0.0);
        game.spawn(Kind::Raider, at);
        aim_at(&mut game, at);
        game.button(true);
        let clip = game.clips[0];
        run(&mut game, 0.1);
        assert!(game.clips[0] < clip, "a held button fires");
        assert!(game.sfx[Sfx::Carbine as usize] > 0, "a shot asks for its sound");
        let mut t = 0.0;
        while !game.enemies.is_empty() && t < 3.0 {
            let target = game.enemies[0].pos;
            aim_at(&mut game, target);
            run(&mut game, 0.05);
            t += 0.05;
        }
        assert!(game.enemies.is_empty(), "the raider died");
        assert_eq!(game.kills, 1);
        assert_eq!(game.score, 100);
        assert_eq!(game.xp, 10);
        assert!(game.notes.iter().any(|n| matches!(n, Note::Kill { victim: "Raider", .. })));
        assert!(!game.hits.is_empty(), "damage numbers");
        assert!(game.sfx[Sfx::Kill as usize] == 1 && game.sfx[Sfx::Hit as usize] + game.sfx[Sfx::Crit as usize] > 0);
    }

    #[test]
    fn contact_takes_the_shield_then_health() {
        let mut game = quiet();
        let at = game.pos + v(20.0, 0.0);
        game.spawn(Kind::Brute, at);
        run(&mut game, 1.2);
        assert!(game.shield < 100.0, "shield {}", game.shield);
        let mut t = 0.0;
        while game.health >= 100.0 && t < 10.0 {
            run(&mut game, 0.1);
            t += 0.1;
        }
        assert!(game.health < 100.0 && game.shield < 1.0);
        assert!(game.sfx[Sfx::Hurt as usize] > 0);
        // away from the enemy the shield charges again; health does not
        game.enemies.clear();
        let health = game.health;
        run(&mut game, SHIELD_WAIT + 1.0);
        assert!(game.shield > 10.0);
        assert_eq!(game.health, health);
    }

    #[test]
    fn levels_unlock_the_weapons_in_order() {
        let mut game = quiet();
        assert!(game.owned[0] && game.owned[1..].iter().all(|o| !o));
        game.gain(xp_for(1) - 1);
        assert_eq!(game.level, 1);
        game.gain(1);
        assert_eq!(game.level, 2);
        assert!(game.owned[1] && !game.owned[2]);
        assert_eq!(game.clips[1], WEAPONS[1].mag, "a new weapon comes loaded");
        assert!(matches!(game.notes.last(), Some(Note::Level { level: 2, weapon: Some(1) })));
        assert_eq!(game.sfx[Sfx::Unlock as usize], 1);
        assert!(game.items.contains(&(Item::Weapon(1), 1)), "and goes to the inventory");
        game.skip_to_level(10);
        assert!(game.owned.iter().all(|o| *o));
        for (i, w) in WEAPONS.iter().enumerate() {
            assert_eq!(w.level, i as u32 + 1, "{}", w.name);
        }
        // past the last weapon, levels still come, with no weapon
        game.skip_to_level(11);
        assert!(matches!(game.notes.last(), Some(Note::Level { level: 11, weapon: None })));
        assert!(xp_for(11) > xp_for(10) && xp_for(10) > xp_for(9));
    }

    #[test]
    fn keys_and_the_wheel_change_the_weapon() {
        let mut game = quiet();
        game.key(&Key::Char('4'), false);
        assert_eq!(game.weapon, 0, "a locked weapon cannot be taken");
        game.skip_to_level(4);
        game.key(&Key::Char('4'), false);
        assert_eq!(game.weapon, 3);
        // the wheel: one notch, one weapon, round the end
        game.wheel(1.0, true);
        assert_eq!(game.weapon, 0);
        game.wheel(-1.0, true);
        assert_eq!(game.weapon, 3);
        game.wheel(-1.0, true);
        assert_eq!(game.weapon, 2);
        // a touchpad: 60 pixels a weapon
        game.wheel(30.0, false);
        assert_eq!(game.weapon, 2);
        game.wheel(35.0, false);
        assert_eq!(game.weapon, 3);
        assert!(game.sfx[Sfx::Switch as usize] >= 4);
    }

    #[test]
    fn the_lmg_has_a_hundred_rounds_and_a_long_reload() {
        let mut game = armed(5, 4);
        assert_eq!(game.clips[4], 100);
        game.button(true);
        run(&mut game, 1.0);
        let fired = 100 - game.clips[4];
        assert!((12..=14).contains(&fired), "13 a second: {fired}");
        run(&mut game, 7.0);
        assert!(game.reload_left > 0.0, "empty after about 8 seconds, then a reload");
        game.button(false);
        assert!(game.reload_time > 3.5);
        let left = game.reload_left as f64;
        run(&mut game, left + 0.05);
        assert_eq!(game.clips[4], 100);
        assert!(game.sfx[Sfx::Reload as usize] > 0 && game.sfx[Sfx::Loaded as usize] > 0);
    }

    #[test]
    fn ricochet_discs_bounce_off_the_walls() {
        let mut game = armed(3, 2);
        // stand near the left wall and fire into it
        game.pos = v(120.0, ARENA.y / 2.0);
        game.camera = game.pos;
        aim_at(&mut game, v(0.0, ARENA.y / 2.0));
        game.button(true);
        game.tick(DT);
        game.button(false);
        assert_eq!(game.bullets.len(), 1);
        run(&mut game, 0.3);
        let b = &game.bullets[0];
        assert!(b.vel.x > 0.0, "it came back: {:?}", b.vel);
        assert_eq!(b.bounces, WEAPONS[2].bounces - 1);
        assert!(game.sfx[Sfx::Bounce as usize] > 0);
        // a disc that bounced can hit an enemy behind the player
        let at = v(400.0, ARENA.y / 2.0);
        game.spawn(Kind::Raider, at);
        run(&mut game, 0.6);
        assert!(game.enemies.is_empty() || game.enemies[0].hurt());
    }

    #[test]
    fn the_beam_goes_through_every_enemy() {
        let mut game = armed(8, 7);
        let p = game.pos;
        for i in 0..5 {
            game.spawn(Kind::Brute, p + v(150.0 + i as f32 * 120.0, (i % 2) as f32 * 14.0));
        }
        aim_at(&mut game, p + v(400.0, 0.0));
        game.button(true);
        run(&mut game, 0.35);
        assert!(game.beaming());
        assert!(game.enemies.iter().all(|e| e.hurt()), "each enemy in the line was hit");
        assert!((game.beam_end.x - ARENA.x).abs() < 1.0, "the beam ends at the wall: {:?}", game.beam_end);
        // it stops at its cells: 40 cells, 10 a second
        run(&mut game, 4.0);
        assert!(game.reload_left > 0.0);
    }

    #[test]
    fn swarm_missiles_find_their_target() {
        let mut game = armed(9, 8);
        let at = game.pos + v(0.0, -320.0);
        game.spawn(Kind::Brute, at);
        // aim away: the missiles turn back
        let east = game.pos + v(300.0, 0.0);
        aim_at(&mut game, east);
        game.button(true);
        game.tick(DT);
        game.button(false);
        assert_eq!(game.bullets.len(), 3);
        run(&mut game, 1.5);
        assert!(game.enemies[0].life.hp < game.enemies[0].life.max_hp - 40.0, "hp {}", game.enemies[0].life.hp);
        assert!(game.sfx[Sfx::Explode as usize] > 0);
    }

    #[test]
    fn the_arc_jumps_from_enemy_to_enemy() {
        let mut game = armed(10, 9);
        let p = game.pos;
        for i in 0..4 {
            game.spawn(Kind::Brute, p + v(200.0 + i as f32 * 150.0, 0.0));
        }
        game.spawn(Kind::Brute, p + v(-400.0, 0.0));
        aim_at(&mut game, p + v(200.0, 0.0));
        game.button(true);
        game.tick(DT);
        game.button(false);
        let hurt = game.enemies.iter().filter(|e| e.hurt()).count();
        assert_eq!(hurt, 4, "the four in a row, not the one behind");
        assert_eq!(game.arcs.len(), 4);
    }

    #[test]
    fn the_crush_shield_grinds_enemies_and_keeps_them_off() {
        let mut game = quiet();
        game.meter = METER_MAX;
        let at = game.pos + v(40.0, 0.0);
        game.spawn(Kind::Raider, at);
        game.key(&Key::Char('q'), false);
        assert!(game.crushing);
        assert_eq!(game.sfx[Sfx::ShieldOn as usize], 1);
        let mut t = 0.0;
        while !game.enemies.is_empty() && t < 3.0 {
            run(&mut game, 0.1);
            t += 0.1;
            for e in &game.enemies {
                assert!((e.pos - game.pos).length() >= CRUSH_RADIUS + e.kind.radius() - 6.0, "kept out of the ring");
            }
        }
        assert!(game.enemies.is_empty(), "the ring ground the raider to death");
        assert!(t > 0.5, "slowly: {t}");
        assert_eq!((game.health, game.kills), (100.0, 1), "no contact damage");
        assert!(matches!(game.notes.last(), Some(Note::Kill { weapon: "Crush", .. })));
        assert!(game.sfx[Sfx::Crush as usize] > 0);
        // a brute grinds slower and drains the meter faster; enemy shots
        // stop at the ring
        game.spawn(Kind::Brute, game.pos + v(30.0, 0.0));
        let meter = game.meter;
        run(&mut game, 1.0);
        assert!(game.meter < meter - METER_DRAIN, "{meter} to {}", game.meter);
        assert!(game.enemies[0].hurt(), "{:?} {:?} crushing {} {:?}", game.enemies[0].kind, game.enemies[0].life, game.crushing, (game.enemies[0].pos - game.pos).length());
        assert_eq!(game.health, 100.0);
        // the meter runs out: the shield goes off
        run(&mut game, 12.0);
        assert!(!game.crushing);
        assert_eq!(game.sfx[Sfx::ShieldOff as usize], 1);
    }

    #[test]
    fn the_crush_shield_needs_its_meter_and_turns_off() {
        let mut game = quiet();
        game.meter = METER_START - 1.0;
        game.key(&Key::Char('q'), false);
        assert!(!game.crushing);
        assert_eq!(game.denied[0], game.time);
        game.meter = 80.0;
        game.key(&Key::Char('q'), false);
        assert!(game.crushing);
        run(&mut game, 1.0);
        assert!((game.meter - (80.0 - METER_DRAIN)).abs() < 0.5, "{}", game.meter);
        game.key(&Key::Char('q'), false);
        assert!(!game.crushing, "Q again turns it off");
        let m = game.meter;
        run(&mut game, 2.0);
        assert!(game.meter > m + 4.0, "the meter fills again");
    }

    #[test]
    fn the_crush_shield_stops_enemy_shots() {
        let mut game = quiet();
        game.meter = METER_MAX;
        game.key(&Key::Char('q'), false);
        let p = game.pos;
        game.bullets.push(Bullet { pos: p + v(200.0, 0.0), vel: v(-380.0, 0.0), life: 2.0, damage: 12.0, pierce: 1, bounces: 0, homing: 0.0, splash: 0.0, dmg: Dmg::Kinetic, look: Look::Orb, dist: 0.0, range: f32::MAX, fall: (f32::MAX, 1.0), blast_min: 1.0, foe: true, last: 0 });
        run(&mut game, 1.0);
        assert!(game.bullets.is_empty());
        assert_eq!(game.shield, 100.0);
    }

    #[test]
    fn a_splitter_splits_into_mites() {
        let mut game = quiet();
        game.spawn(Kind::Splitter, game.pos + v(300.0, 0.0));
        game.hurt_enemy(0, 1000.0, false, Dmg::Kinetic);
        assert_eq!(game.enemies.len(), 3);
        assert!(game.enemies.iter().all(|e| e.kind == Kind::Mite));
    }

    #[test]
    fn a_charger_winds_up_then_rams() {
        let mut game = quiet();
        game.spawn(Kind::Charger, game.pos + v(380.0, 0.0));
        game.enemies[0].wait = 0.0;
        game.tick(DT);
        assert_eq!(game.enemies[0].state, WINDING);
        run(&mut game, 0.6);
        assert_eq!(game.enemies[0].state, RAMMING);
        assert!(game.enemies[0].vel.length() > 500.0, "fast: {:?}", game.enemies[0].vel);
        assert_eq!(game.sfx[Sfx::Charge as usize], 1);
        run(&mut game, 0.5);
        assert!(game.shield < 100.0, "it hit the player");
    }

    #[test]
    fn a_sniper_aims_then_fires_a_bolt() {
        let mut game = quiet();
        game.spawn(Kind::Sniper, game.pos + v(620.0, 0.0));
        game.enemies[0].wait = 0.0;
        game.tick(DT);
        assert_eq!(game.enemies[0].state, AIMING);
        assert!(game.bullets.is_empty(), "no shot while it aims");
        run(&mut game, 1.0);
        assert!(game.bullets.iter().any(|b| b.foe && b.look == Look::Bolt));
    }

    #[test]
    fn a_mine_pulls_enemies_in_and_bursts() {
        let mut game = armed(6, 5);
        game.button(true);
        game.tick(DT);
        game.button(false);
        assert_eq!(game.mines.len(), 1);
        assert_eq!(game.sfx[Sfx::MineDrop as usize], 1);
        let mine = game.mines[0].pos;
        // the player walks off to the north; one raider is in the lure,
        // one is outside it
        game.pos = mine + v(0.0, -600.0);
        let (inside, outside) = (mine + v(250.0, 0.0), mine + v(-420.0, 0.0));
        game.spawn(Kind::Raider, inside);
        game.spawn(Kind::Raider, outside);
        run(&mut game, 0.5);
        let (a, b) = (game.enemies[0].pos, game.enemies[1].pos);
        assert!(a.x < inside.x - 40.0 && a.y > mine.y - 30.0, "pulled to the mine: {a:?}");
        assert!(b.y < mine.y - 30.0, "the one outside follows the player: {b:?}");
        run(&mut game, 2.0);
        assert!(game.mines.is_empty(), "it burst when the raider came");
        assert_eq!(game.sfx[Sfx::MineBlast as usize], 1);
        assert!(game.kills >= 1);
        assert!(game.sfx[Sfx::MineBeep as usize] >= 1);
    }

    #[test]
    fn a_quick_enemy_dodges_a_rocket_and_a_slow_one_does_not() {
        let hit = |kind: Kind| {
            let mut game = armed(4, 3);
            let at = game.pos + v(450.0, 0.0);
            game.spawn(kind, at);
            aim_at(&mut game, at);
            game.button(true);
            game.tick(DT);
            game.button(false);
            assert_eq!(game.bullets.len(), 1);
            assert_eq!(game.sfx[Sfx::Rocket as usize], 1);
            let mut smoke = 0;
            for _ in 0..60 {
                game.tick(DT);
                smoke = smoke.max(game.particles.iter().filter(|p| p.color == 0x70A0A8B0).count());
            }
            assert!(smoke > 10, "a smoke trail: {smoke}");
            game.enemies.first().is_none_or(|e| e.hurt())
        };
        assert!(Kind::Drone.dodges() && !Kind::Raider.dodges());
        assert!(!hit(Kind::Drone), "the drone stepped aside");
        assert!(hit(Kind::Raider), "the raider took the rocket");
    }

    #[test]
    fn a_core_burst_hurts_enemies_and_the_player() {
        let mut game = quiet();
        let p = game.pos;
        game.spawn(Kind::Wisp, p + v(70.0, 0.0));
        game.spawn(Kind::Raider, p + v(140.0, 0.0));
        game.hurt_enemy(0, 1000.0, false, Dmg::Blast);
        assert_eq!(game.blasts.len(), 1, "the core waits a moment");
        assert_eq!(game.shield, 100.0);
        run(&mut game, 0.2);
        assert!(game.blasts.is_empty());
        assert!(game.enemies[0].hurt(), "the raider took the burst");
        assert!(game.shield < 100.0, "and the player too");
        assert!(game.sfx[Sfx::CoreBlast as usize] == 1);
    }

    #[test]
    fn the_crush_shield_takes_half_of_a_burst() {
        let hit = |crush: bool| {
            let mut game = quiet();
            game.meter = METER_MAX;
            if crush {
                game.key(&Key::Char('q'), false);
            }
            game.blasts.push(Blast { pos: game.pos + v(30.0, 0.0), delay: 0.0, wait: 0.1, radius: 100.0, damage: 40.0, chain: 1 });
            game.tick(DT);
            100.0 - game.shield
        };
        assert!((hit(true) - hit(false) / 2.0).abs() < 0.5, "{} {}", hit(true), hit(false));
    }

    #[test]
    fn a_chain_of_three_goes_off_in_order_over_several_ticks() {
        let mut game = quiet();
        // three bloaters in a row, far from the player
        let start = game.pos + v(-700.0, -400.0);
        for i in 0..3 {
            game.spawn(Kind::Bloater, start + v(i as f32 * 120.0, 0.0));
        }
        let first = game.enemies[0].id;
        game.hurt_enemy(0, 100.0, false, Dmg::Kinetic);
        assert!(game.enemies.iter().all(|e| e.id != first));
        let (mut seen, mut ticks, mut last_left) = (Vec::new(), 0, game.enemies.len());
        while ticks < 120 && (!game.enemies.is_empty() || !game.blasts.is_empty()) {
            game.tick(DT);
            ticks += 1;
            assert!(game.enemies.len() + 1 >= last_left, "at most one link a tick");
            last_left = game.enemies.len();
            if game.chain > seen.last().copied().unwrap_or(0) {
                seen.push(game.chain);
            }
        }
        assert_eq!(seen, [1, 2, 3], "the links in order");
        assert!(ticks > 15, "with a delay between them: {ticks} ticks");
        assert!(game.sfx[Sfx::Chain as usize] == 2 && game.score > 3 * 80);
        assert_eq!(game.kills, 3);
    }

    #[test]
    fn a_zealot_lights_its_fuse_when_it_is_weak() {
        let mut game = quiet();
        game.spawn(Kind::Zealot, game.pos + v(600.0, 0.0));
        game.tick(DT);
        assert_eq!(game.enemies[0].state, 0);
        // its shield gone, but still more than half its health: no fuse
        (game.enemies[0].life.shield, game.enemies[0].life.calm) = (0.0, 0.0);
        game.enemies[0].life.hp = game.enemies[0].life.max_hp * 0.6;
        game.tick(DT);
        assert_eq!(game.enemies[0].state, 0);
        game.enemies[0].life.hp = game.enemies[0].life.max_hp * 0.4;
        game.tick(DT);
        assert_eq!(game.enemies[0].state, FUSED);
        assert_eq!(game.sfx[Sfx::Fuse as usize], 1);
        run(&mut game, 0.5);
        assert!(game.enemies[0].vel.length() > 250.0, "it charges: {:?}", game.enemies[0].vel);
        // it bursts when it reaches the ship
        run(&mut game, 2.0);
        assert!(game.enemies.is_empty());
        assert!(game.shield < 100.0);
    }

    #[test]
    fn a_hit_on_any_linker_drains_the_shared_shield() {
        let mut game = quiet();
        game.spawn_group(3, game.pos + v(0.0, -500.0));
        let full = game.groups[0].pool;
        // the tethers form with one short crackle, and no sound goes on while they hold
        run(&mut game, 1.0);
        assert_eq!(game.sfx[Sfx::Link as usize], 1);
        assert_eq!(full, POOL_SHARE * 3.0);
        game.hurt_enemy(2, 30.0, false, Dmg::Kinetic);
        assert_eq!(game.groups[0].pool, full - 30.0);
        game.hurt_enemy(0, 30.0, false, Dmg::Blast);
        assert!((game.groups[0].pool - (full - 30.0 - 54.0)).abs() < 1e-3, "blast breaks it faster");
        game.tick(DT);
        assert!(game.enemies.iter().all(|e| e.life.shield == game.groups[0].pool), "every member shows the pool");
        assert!(game.enemies.iter().all(|e| e.life.hp == e.life.max_hp), "health untouched while the pool holds");
        // it charges again, for all
        run(&mut game, SHIELD_DELAY as f64 + 5.0);
        assert_eq!(game.groups[0].pool, full);
    }

    #[test]
    fn a_tether_through_the_ship_zaps_it() {
        let mut game = quiet();
        game.spawn_group(2, game.pos);
        // the two stand on both sides of the ship
        let p = game.pos;
        (game.enemies[0].pos, game.enemies[1].pos) = (p + v(-120.0, 0.0), p + v(120.0, 0.0));
        game.tick(DT);
        assert!(game.shield < 100.0, "zapped");
        assert_eq!(game.sfx[Sfx::Zap as usize], 1);
        let shield = game.shield;
        game.tick(DT);
        assert_eq!(game.shield, shield, "not again at once");
        // the crush shield cuts the tether instead: no zap, the pool drains
        let mut game = quiet();
        game.meter = METER_MAX;
        game.key(&Key::Char('q'), false);
        game.spawn_group(2, game.pos);
        (game.enemies[0].pos, game.enemies[1].pos) = (p + v(-150.0, 30.0), p + v(150.0, 30.0));
        let pool = game.groups[0].pool;
        game.tick(DT);
        assert_eq!(game.sfx[Sfx::Zap as usize], 0);
        assert!(game.groups[0].pool < pool);
        assert!(game.tethered());
    }

    #[test]
    fn killing_a_linker_breaks_its_tethers() {
        let mut game = quiet();
        game.spawn_group(3, game.pos + v(0.0, -500.0));
        assert_eq!(game.groups[0].links().count(), 2);
        let middle = game.enemies.iter().position(|e| e.slot == 1).unwrap();
        game.hurt_enemy(middle, 1000.0, false, Dmg::Pierce);
        assert_eq!(game.groups[0].links().count(), 0, "the middle one held both");
        assert_eq!(game.groups[0].pool_max, POOL_SHARE * 2.0, "the pool shrinks to the share of two");
        assert!(!game.tethered());
        for k in (0..game.enemies.len()).rev() {
            game.hurt_enemy(k, 1000.0, false, Dmg::Pierce);
        }
        assert!(game.groups.is_empty());
    }

    #[test]
    fn a_group_fences_the_player_in() {
        let mut game = quiet();
        game.spawn_group(4, game.pos + v(600.0, 0.0));
        run(&mut game, 4.0);
        let p = game.pos;
        for e in &game.enemies {
            let d = (e.pos - p).length();
            assert!((FENCE - 60.0..FENCE + 60.0).contains(&d), "on the fence: {d}");
        }
        assert_eq!(game.groups[0].links().filter(|&(a, b)| (game.member(a).unwrap() - game.member(b).unwrap()).length() <= TETHER_MAX).count(), 3, "every tether holds");
    }

    #[test]
    fn a_carrier_launches_drones() {
        let mut game = quiet();
        game.spawn(Kind::Carrier, game.pos + v(600.0, 0.0));
        run(&mut game, 3.2);
        assert_eq!(game.enemies.iter().filter(|e| e.kind == Kind::Drone).count(), 2);
    }

    #[test]
    fn new_kinds_come_in_later_waves() {
        let kinds = |wave: u32| {
            let mut game = quiet();
            game.wave = wave;
            let mut seen = Vec::new();
            for i in 0..200 {
                game.to_spawn = 3 + i % 7;
                let k = game.pick_kind();
                if !seen.contains(&k) {
                    seen.push(k);
                }
            }
            seen
        };
        assert!(!kinds(2).iter().any(|k| matches!(k, Kind::Splitter | Kind::Sniper | Kind::Charger | Kind::Carrier)), "the first waves are easy");
        assert!(kinds(3).contains(&Kind::Splitter));
        assert!(kinds(4).contains(&Kind::Sniper) && kinds(4).contains(&Kind::Wisp));
        assert!(kinds(5).contains(&Kind::Charger) && kinds(5).contains(&Kind::Bulwark) && kinds(5).contains(&Kind::Zealot));
        assert!(kinds(2).iter().all(|k| k.layers() == (0.0, 0.0)), "no layers in the first waves");
        assert!(!kinds(5).contains(&Kind::Linker) && kinds(6).contains(&Kind::Linker), "tethers come after the layers");
        let mut game = quiet();
        (game.wave, game.to_spawn) = (6, 2);
        assert_eq!(game.pick_kind(), Kind::Carrier);
    }

    #[test]
    fn pulse_pushes_and_dash_moves() {
        let mut game = quiet();
        let at = game.pos + v(100.0, 0.0);
        game.spawn(Kind::Brute, at);
        game.key(&Key::Char('e'), false);
        run(&mut game, 0.1);
        assert!(game.enemies[0].hurt());
        assert!(game.enemies[0].pos.x > at.x + 20.0, "pushed away");
        let start = game.pos;
        game.key(&Key::Char('a'), false);
        game.key(&Key::Space, false);
        run(&mut game, DASH_TIME as f64);
        assert!(start.x - game.pos.x > 150.0, "dashed left");
    }

    #[test]
    fn reload_fills_the_magazine() {
        let mut game = quiet();
        game.button(true);
        run(&mut game, 0.5);
        game.button(false);
        let (clip, reserve) = (game.clips[0], game.reserve);
        assert!(clip < WEAPONS[0].mag);
        game.key(&Key::Char('r'), false);
        assert!(game.reload_left > 0.0);
        run(&mut game, WEAPONS[0].reload as f64 + 0.05);
        assert_eq!(game.clips[0], WEAPONS[0].mag);
        assert_eq!(game.reserve, reserve - (WEAPONS[0].mag - clip));
    }

    #[test]
    fn a_dear_round_takes_more_of_the_reserve() {
        let mut game = armed(7, 6);
        game.reserve = 10;
        game.clips[6] = 0;
        game.reload();
        run(&mut game, WEAPONS[6].reload as f64 + 0.05);
        assert_eq!((game.clips[6], game.reserve), (1, 4), "one rail slug of 6");
        assert_eq!(game.reserve_rounds(), 0);
    }

    #[test]
    fn pickups_go_to_the_inventory() {
        let mut game = quiet();
        let p = game.pos + v(60.0, 0.0);
        game.pickups.push(Pickup { pos: p, loot: Loot::Item(Item::ShieldCell), life: 10.0 });
        game.pickups.push(Pickup { pos: p, loot: Loot::Item(Item::Weapon(1)), life: 10.0 });
        run(&mut game, 0.5);
        assert!(game.pickups.is_empty());
        assert_eq!(game.items, vec![(Item::Weapon(0), 1), (Item::Medkit, 1), (Item::ShieldCell, 1), (Item::Weapon(1), 1)]);
        // a full shield: the cell stays; after damage it fills the shield
        assert!(!game.use_slot(2));
        game.damage(60.0);
        assert!(game.use_slot(2));
        assert_eq!(game.shield, 100.0);
        assert_eq!(game.items.len(), 3);
        // the scattergun from the inventory: seven pellets a shot
        game.key(&Key::Tab, false);
        for _ in 0..2 {
            game.key(&Key::Right, false);
        }
        game.key(&Key::Enter, false);
        assert_eq!(game.weapon, 1);
        game.key(&Key::Tab, false);
        game.button(true);
        run(&mut game, 0.25);
        assert_eq!(game.bullets.len(), 7);
    }

    /// P opens the tuning panel: the world waits, a knob changes a number
    /// the game uses at once, reset brings the defaults back, and a
    /// restart keeps the tuning.
    #[test]
    fn the_tuning_panel_changes_the_game_live() {
        let mut game = quiet();
        game.key(&Key::Char('p'), false);
        assert_eq!(game.mode, Mode::Tuning);
        run(&mut game, 1.0);
        assert_eq!(game.time, 0.0, "the world waits");
        // the first knob is the carbine's damage
        assert_eq!(game.knobs[0].target, crate::tune::Target::Weapon(0, crate::tune::Field::Damage));
        for _ in 0..6 {
            game.key(&Key::Right, false);
        }
        assert_eq!(game.tune.arms[0].damage, WEAPONS[0].damage + 6.0);
        game.key(&Key::Char('p'), false);
        assert_eq!(game.mode, Mode::Play);
        let at = game.pos + v(200.0, 0.0);
        game.spawn(Kind::Raider, at);
        aim_at(&mut game, at);
        game.button(true);
        run(&mut game, 0.15);
        assert!(game.hits.iter().any(|h| h.amount == 20 || h.amount == 40), "the new damage hits");
        // the player's health: a knob far down the list
        let i = game.knobs.iter().position(|k| k.target == crate::tune::Target::MaxHealth).unwrap();
        game.nudge(i, 1);
        assert_eq!(game.max_health(), 110.0);
        game.restart();
        assert_eq!((game.tune.arms[0].damage, game.health), (WEAPONS[0].damage + 6.0, 110.0), "a restart keeps the tuning");
        assert!(game.menu_action("tune-reset"));
        assert!(game.tune == Tune::default());
    }

    /// The pause menu sets the volumes with the arrows; a restart keeps
    /// them, and mute stays apart.
    #[test]
    fn the_pause_menu_sets_the_volumes() {
        let mut game = quiet();
        game.key(&Key::Escape, false);
        for _ in 0..2 {
            game.key(&Key::Down, false);
        }
        assert_eq!(game.menu_entries()[game.menu], "effects");
        game.key(&Key::Left, false);
        game.key(&Key::Left, false);
        assert_eq!(game.sfx_volume, 60);
        game.key(&Key::Down, false);
        for _ in 0..8 {
            game.key(&Key::Right, false);
        }
        assert_eq!(game.music_volume, 100, "no more than 100");
        for _ in 0..12 {
            game.menu_action("effects-down");
        }
        assert_eq!(game.sfx_volume, 0, "no less than 0");
        game.key(&Key::Enter, false);
        assert_eq!(game.mode, Mode::Paused, "Enter on a volume does nothing");
        game.key(&Key::Char('m'), false);
        game.restart();
        assert_eq!((game.sfx_volume, game.music_volume, game.muted), (0, 100, true));
    }

    #[test]
    fn the_title_screen_starts_the_game() {
        let mut game = Game::new(7);
        game.mode = Mode::Title;
        run(&mut game, 1.0);
        assert_eq!(game.time, 0.0, "the world waits");
        game.button(true);
        assert!(!game.firing, "a click on the title does not fire");
        game.key(&Key::Char('n'), false);
        assert!(!game.music);
        game.key(&Key::Enter, false);
        assert_eq!(game.mode, Mode::Play);
        let mut game = Game::new(7);
        game.mode = Mode::Title;
        assert!(game.menu_action("start"));
        assert_eq!(game.mode, Mode::Play);
    }

    #[test]
    fn m_mutes_and_a_restart_keeps_it() {
        let mut game = quiet();
        game.key(&Key::Char('m'), false);
        game.key(&Key::Char('m'), true);
        assert!(game.muted);
        game.restart();
        assert!(game.muted);
        assert!(game.menu_action("mute"));
        assert!(!game.muted);
    }

    #[test]
    fn the_pause_menu_works() {
        let mut game = quiet();
        game.score = 500;
        game.key(&Key::Escape, false);
        run(&mut game, 1.0);
        assert_eq!(game.time, 0.0, "paused: the clock stands still");
        assert!(game.key(&Key::Enter, false), "resume");
        assert_eq!(game.mode, Mode::Play);
        game.key(&Key::Escape, false);
        game.key(&Key::Down, false);
        game.key(&Key::Enter, false);
        assert_eq!((game.mode, game.score), (Mode::Play, 0), "restart");
        game.key(&Key::Escape, false);
        game.key(&Key::Up, false);
        assert!(!game.key(&Key::Enter, false), "quit");
    }

    #[test]
    fn game_over_and_restart() {
        let mut game = quiet();
        game.score = 1200;
        game.damage(250.0);
        assert_eq!(game.mode, Mode::Over);
        assert_eq!(game.best, 1200);
        run(&mut game, 1.0);
        assert_eq!(game.time, 0.0);
        game.key(&Key::Escape, false);
        assert_eq!(game.mode, Mode::Over, "Escape does not leave the game over screen");
        game.key(&Key::Enter, false);
        assert_eq!((game.mode, game.score, game.best, game.health), (Mode::Play, 0, 1200, 100.0));
    }

    #[test]
    fn waves_come_and_the_autopilot_plays() {
        let mut game = Game::new(42);
        let mut waves = 0;
        for _ in 0..60 * 40 {
            game.autopilot();
            game.tick(DT);
            if game.mode != Mode::Play {
                break;
            }
            waves = waves.max(game.wave);
        }
        assert!(waves >= 2, "wave {waves}");
        assert!(game.kills >= 7 && game.score > 0, "kills {} score {}", game.kills, game.score);
        assert!(game.level >= 2, "level {}", game.level);
    }

    /// The first minute is easy: the autopilot, which plays worse than a
    /// person, lives through it with most of its health, and reaches a new
    /// weapon. Later the game gets hard: it does not live through five
    /// minutes with every seed.
    #[test]
    fn the_first_minute_is_easy_then_it_gets_hard() {
        let mut deaths = 0;
        for seed in [1, 3, 5, 7, 9, 11] {
            let mut game = Game::new(seed);
            for _ in 0..60 * 60 {
                game.autopilot();
                game.tick(DT);
            }
            assert_eq!(game.mode, Mode::Play, "seed {seed}: died in the first minute");
            assert!(game.health > 50.0, "seed {seed}: health {} after a minute", game.health);
            assert!(game.level >= 3, "seed {seed}: level {} after a minute", game.level);
            for _ in 0..60 * 240 {
                game.autopilot();
                game.tick(DT);
                if game.mode == Mode::Over {
                    deaths += 1;
                    break;
                }
            }
        }
        assert!(deaths >= 1, "nobody died in five minutes: too easy");
    }

    /// Which sounds a fight with shielded enemies asks for, while the
    /// crush shield stays off (its meter is kept empty): the cues a second.
    /// `cargo test --release -p game-hud -- --ignored --nocapture cue_trace`
    #[test]
    #[ignore]
    fn cue_trace() {
        let mut game = Game::new(5);
        game.skip_to_level(6);
        game.skip_to_wave(7);
        // a crowd of the shielded kinds, and chargers, around the player
        let p = game.pos;
        for i in 0..12 {
            let kind = [Kind::Zealot, Kind::Wisp, Kind::Charger, Kind::Sniper][i % 4];
            game.spawn(kind, p + V::angle(i as f32 * 0.52) * (350.0 + (i % 3) as f32 * 120.0));
        }
        game.spawn_group(3, p + v(0.0, -450.0));
        let mut counts = [0u32; Sfx::COUNT];
        let mut crushing = 0;
        let seconds = 20;
        for _ in 0..60 * seconds {
            game.meter = 0.0;
            game.autopilot();
            game.tick(DT);
            crushing += game.crushing as u32;
            for (c, n) in counts.iter_mut().zip(game.sfx.iter_mut()) {
                *c += *n as u32;
                *n = 0;
            }
            if game.mode != Mode::Play {
                break;
            }
        }
        let shielded = game.enemies.iter().filter(|e| e.life.shield_max > 0.0).count();
        eprintln!("wave {}, {} enemies ({shielded} shielded), ticks with the crush shield on: {crushing}", game.wave, game.enemies.len());
        let mut rows: Vec<_> = Sfx::ALL.iter().zip(counts).filter(|r| r.1 > 0).collect();
        rows.sort_by_key(|r| std::cmp::Reverse(r.1));
        for (s, n) in rows {
            eprintln!("{s:?}: {n} cues, {:.1} a second", n as f32 / seconds as f32);
        }
    }

    #[test]
    fn the_same_seed_plays_the_same_game() {
        let play = || {
            let mut game = Game::new(3);
            for _ in 0..60 * 12 {
                game.autopilot();
                game.tick(DT);
            }
            (game.score, game.kills, game.pos, game.health)
        };
        assert_eq!(play(), play());
    }
}
