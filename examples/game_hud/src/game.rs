//! The game: a top-down arena shooter. Its own state and rules; the HUD
//! (hud.rs) and the scene (scene.rs) only show them.
//!
//! The player moves with WASD or the arrows, aims with the mouse and fires
//! with the left button (hold it for auto-fire). Enemies come in waves from
//! the edges of the arena and chase the player. Killed enemies drop
//! pickups. Q, E and Space are abilities with cooldowns, R reloads, Tab or
//! I opens the inventory, Escape pauses. Everything is deterministic: the
//! same seed and the same input give the same game.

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
const RESERVE_MAX: u32 = 360;

/// The abilities: Q overdrive, E pulse, Space dash. Seconds each takes to
/// charge again, counted from the moment it is used.
pub const COOLDOWNS: [f64; 3] = [15.0, 8.0, 2.5];
/// Seconds overdrive lasts, and what it multiplies.
pub const OVERDRIVE: f32 = 5.0;
const OVERDRIVE_SPEED: f32 = 1.35;
const OVERDRIVE_RATE: f32 = 1.8;
const OVERDRIVE_DAMAGE: f32 = 1.5;
/// The pulse: its reach, its damage and how hard it pushes.
pub const PULSE_RADIUS: f32 = 240.0;
const PULSE_DAMAGE: f32 = 45.0;
const PULSE_PUSH: f32 = 800.0;
/// The dash: how long and how fast. The player cannot be hit while dashing.
const DASH_TIME: f32 = 0.16;
const DASH_SPEED: f32 = 1150.0;

/// The entries of the pause menu and of the game over screen (their ids in
/// hud.rfml are `menu-...` and `over-...`).
pub const PAUSE_MENU: [&str; 3] = ["resume", "restart", "quit"];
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

/// A weapon and its numbers.
pub struct Weapon {
    pub name: &'static str,
    pub code: &'static str,
    /// Shots per second, damage per bullet, bullets per shot.
    rate: f32,
    damage: f32,
    pellets: u32,
    /// Random spread of each bullet in radians, its speed and its life.
    spread: f32,
    speed: f32,
    life: f32,
    /// Enemies a bullet goes through before it stops.
    pierce: u32,
    pub mag: u32,
    reload: f32,
}

pub const WEAPONS: [Weapon; 3] = [
    Weapon { name: "VX-9 Carbine", code: "VX9", rate: 9.0, damage: 14.0, pellets: 1, spread: 0.045, speed: 1150.0, life: 0.9, pierce: 1, mag: 30, reload: 1.3 },
    Weapon { name: "Breach scattergun", code: "SG", rate: 1.7, damage: 12.0, pellets: 7, spread: 0.30, speed: 950.0, life: 0.38, pierce: 1, mag: 8, reload: 1.6 },
    Weapon { name: "Lance rail rifle", code: "RL", rate: 1.6, damage: 75.0, pellets: 1, spread: 0.0, speed: 2300.0, life: 0.8, pierce: 5, mag: 6, reload: 1.9 },
];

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
            Item::ChargeCell => ("CC", "Charge cell", "epic", "Makes every ability ready at once."),
            Item::Weapon(0) => ("VX9", WEAPONS[0].name, "rare", "Automatic. 9 rounds a second, 30 in a magazine."),
            Item::Weapon(1) => ("SG", WEAPONS[1].name, "epic", "Seven pellets a shot. Deadly up close, 8 shells."),
            Item::Weapon(_) => ("RL", WEAPONS[2].name, "legendary", "Slow and strong. Each shot goes through 5 enemies."),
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
}

impl Kind {
    /// Name, health, speed, radius, damage on contact, score.
    pub fn stats(self) -> (&'static str, f32, f32, f32, f32, u32) {
        match self {
            Kind::Drone => ("Drone", 26.0, 215.0, 13.0, 10.0, 50),
            Kind::Raider => ("Raider", 62.0, 145.0, 19.0, 18.0, 100),
            Kind::Spitter => ("Spitter", 48.0, 120.0, 17.0, 10.0, 120),
            Kind::Brute => ("Brute", 340.0, 82.0, 34.0, 35.0, 400),
        }
    }
    pub fn radius(self) -> f32 {
        self.stats().3
    }
}

pub struct Enemy {
    pub kind: Kind,
    pub pos: V,
    pub vel: V,
    pub hp: f32,
    pub max_hp: f32,
    /// Seconds the white hit flash still shows.
    pub flash: f32,
    /// Seconds until it can hurt or fire again.
    wait: f32,
    id: u32,
}

pub struct Bullet {
    pub pos: V,
    pub vel: V,
    pub life: f32,
    damage: f32,
    pierce: u32,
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

pub struct Pickup {
    pub pos: V,
    pub loot: Loot,
    pub life: f32,
}

/// A damage number to show: where in the world, how much, critical.
pub struct Hit {
    pub pos: V,
    pub amount: u32,
    pub crit: bool,
}

/// A line of the kill feed: a kill, a pickup or a wave.
pub enum Note {
    Kill { victim: &'static str, weapon: &'static str, score: u32, crit: bool },
    Picked(&'static str),
    Ammo(u32),
    Wave(u32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Play,
    Paused,
    Inventory,
    Over,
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

    pub weapon: usize,
    /// The weapons the player has, and the rounds in each magazine.
    pub owned: [bool; 3],
    pub clips: [u32; 3],
    pub reserve: u32,
    fire_wait: f32,
    /// Seconds until the reload ends (0: not reloading), and its length.
    pub reload_left: f32,
    pub reload_time: f32,
    pub last_shot: f64,

    /// Seconds since each ability was used.
    pub since_used: [f64; 3],
    /// When an ability key was pressed while it was charging.
    pub denied: [f64; 3],
    pub overdrive_left: f32,

    pub enemies: Vec<Enemy>,
    pub bullets: Vec<Bullet>,
    pub particles: Vec<Particle>,
    pub rings: Vec<Ring>,
    pub pickups: Vec<Pickup>,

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
    /// When a bullet last hit, and whether that hit was critical.
    pub last_hit: f64,
    pub last_crit: bool,
    next_id: u32,
    /// A tiny random number generator (no crates).
    seed: u64,
}

impl Game {
    pub fn new(seed: u64) -> Game {
        Game {
            time: 0.0,
            mode: Mode::Play,
            view: (1280.0, 720.0),
            mouse: (640.0, 260.0),
            held: 0,
            firing: false,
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
            weapon: 0,
            owned: [true, false, false],
            clips: [WEAPONS[0].mag, 0, 0],
            reserve: 120,
            fire_wait: 0.0,
            reload_left: 0.0,
            reload_time: 1.0,
            last_shot: -10.0,
            since_used: COOLDOWNS,
            denied: [-10.0; 3],
            overdrive_left: 0.0,
            enemies: Vec::new(),
            bullets: Vec::new(),
            particles: Vec::new(),
            rings: Vec::new(),
            pickups: Vec::new(),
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
            hits: Vec::new(),
            notes: Vec::new(),
            last_hit: -10.0,
            last_crit: false,
            next_id: 1,
            seed: seed | 1,
        }
    }

    fn random(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    /// A new game: the best score, the window and the pointer stay.
    pub fn restart(&mut self) {
        let mut game = Game::new(self.seed.wrapping_mul(0x9E37_79B9_7F4A_7C15));
        (game.best, game.view, game.mouse) = (self.best, self.view, self.mouse);
        game.camera = game.pos;
        *self = game;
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

    pub fn playing(&self) -> bool {
        self.mode == Mode::Play
    }
    pub fn overdrive(&self) -> bool {
        self.overdrive_left > 0.0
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
        self.move_bullets(f);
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
        self.overdrive_left = (self.overdrive_left - f).max(0.0);
        self.combo_left -= f;
        if self.combo_left <= 0.0 {
            (self.combo, self.combo_left) = (1, 0.0);
        }
        if self.reload_left > 0.0 {
            self.reload_left -= f;
            if self.reload_left <= 0.0 {
                let w = self.weapon;
                let n = (WEAPONS[w].mag - self.clips[w]).min(self.reserve);
                (self.clips[w], self.reserve, self.reload_left) = (self.clips[w] + n, self.reserve - n, 0.0);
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
                self.to_spawn = 4 + self.wave * 3;
                self.spawn_wait = 0.3;
                self.reserve = (self.reserve + 30).min(RESERVE_MAX);
                self.notes.push(Note::Wave(self.wave));
            }
            return;
        }
        if self.to_spawn > 0 {
            self.spawn_wait -= f;
            if self.spawn_wait <= 0.0 {
                self.spawn_wait = (1.0 - self.wave as f32 * 0.06).max(0.28);
                self.to_spawn -= 1;
                let kind = self.pick_kind();
                let pos = self.edge_point();
                self.spawn(kind, pos);
            }
        } else if self.enemies.is_empty() && self.wave > 0 {
            self.wave_break = WAVE_BREAK;
        }
    }

    /// The kind of the next enemy: more and stronger kinds in later waves.
    fn pick_kind(&mut self) -> Kind {
        let w = self.wave;
        // one brute in each third wave, as the last but one enemy
        if w.is_multiple_of(3) && self.to_spawn == 1 {
            return Kind::Brute;
        }
        let r = self.random();
        match w {
            1 => if r < 0.6 { Kind::Drone } else { Kind::Raider },
            2 => if r < 0.45 { Kind::Drone } else if r < 0.85 { Kind::Raider } else { Kind::Spitter },
            _ => if r < 0.35 { Kind::Drone } else if r < 0.7 { Kind::Raider } else if r < 0.93 { Kind::Spitter } else { Kind::Brute },
        }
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

    /// Put an enemy of `kind` at `pos`.
    pub fn spawn(&mut self, kind: Kind, pos: V) {
        let (_, hp, ..) = kind.stats();
        let hp = hp * (1.0 + self.wave.saturating_sub(1) as f32 * 0.08);
        let id = self.next_id;
        self.next_id += 1;
        self.enemies.push(Enemy { kind, pos, vel: V::default(), hp, max_hp: hp, flash: 0.0, wait: 1.0, id });
        self.rings.push(Ring { pos, age: 0.0, life: 0.4, radius: kind.radius() * 2.5, color: 0xFFFF5A52 });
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
            let speed = SPEED * if self.overdrive() { OVERDRIVE_SPEED } else { 1.0 };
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
        let mut shots = Vec::new();
        let mut hurt = 0.0;
        let player = self.pos;
        let safe = self.dashing();
        for e in &mut self.enemies {
            let (_, _, speed, r, contact, _) = e.kind.stats();
            let to = player - e.pos;
            let dist = to.length();
            let dir = to.norm();
            // spitters keep their distance and circle; the rest chase
            let want = if e.kind == Kind::Spitter {
                let side = v(-dir.y, dir.x);
                if dist > 380.0 { dir } else if dist < 260.0 { dir * -1.0 } else { side * 0.8 }
            } else {
                dir
            };
            e.vel = e.vel + (want * speed * wave_speed - e.vel) * (f * 4.0).min(1.0);
            e.pos += e.vel * f;
            e.flash = (e.flash - f).max(0.0);
            e.wait -= f;
            if e.wait <= 0.0 {
                if e.kind == Kind::Spitter && dist < 620.0 {
                    shots.push((e.pos, dir));
                    e.wait = 1.7;
                } else if dist < r + PLAYER_R && !safe {
                    hurt += contact;
                    e.wait = 0.8;
                    e.vel = dir * -260.0;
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
        for (pos, dir) in shots {
            self.bullets.push(Bullet { pos: pos + dir * 20.0, vel: dir * 380.0, life: 2.5, damage: 12.0, pierce: 1, foe: true, last: 0 });
        }
        if hurt > 0.0 {
            self.damage(hurt as f64);
        }
    }

    fn move_bullets(&mut self, f: f32) {
        let mut i = 0;
        while i < self.bullets.len() {
            let (from, foe) = (self.bullets[i].pos, self.bullets[i].foe);
            let b = &mut self.bullets[i];
            b.pos += b.vel * f;
            b.life -= f;
            let to = b.pos;
            let mut gone = b.life <= 0.0 || to.x < 0.0 || to.y < 0.0 || to.x > ARENA.x || to.y > ARENA.y;
            if foe {
                if !gone && to_segment(self.pos, from, to) < PLAYER_R + 4.0 && !self.dashing() {
                    let damage = self.bullets[i].damage;
                    self.damage(damage as f64);
                    gone = true;
                }
            } else if !gone {
                // the nearest enemy along the bullet's path this step
                let last = self.bullets[i].last;
                let hit = self.enemies.iter().position(|e| e.id != last && to_segment(e.pos, from, to) < e.kind.radius() + 4.0);
                if let Some(k) = hit {
                    let (damage, id) = (self.bullets[i].damage, self.enemies[k].id);
                    let crit = self.random() < 0.15;
                    let b = &mut self.bullets[i];
                    b.last = id;
                    b.pierce -= 1;
                    gone = b.pierce == 0;
                    let push = b.vel.norm() * 60.0;
                    self.enemies[k].vel += push;
                    self.hurt_enemy(k, damage * if crit { 2.0 } else { 1.0 }, crit);
                }
            }
            if gone {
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

    /// Fire while the button is held, as fast as the weapon allows.
    fn fire(&mut self, f: f32) {
        self.fire_wait -= f;
        if !self.firing || self.fire_wait > 0.0 || self.reload_left > 0.0 {
            self.fire_wait = self.fire_wait.max(0.0);
            return;
        }
        let w = &WEAPONS[self.weapon];
        if self.clips[self.weapon] == 0 {
            self.reload();
            return;
        }
        self.clips[self.weapon] -= 1;
        let boost = self.overdrive();
        self.fire_wait += 1.0 / (w.rate * if boost { OVERDRIVE_RATE } else { 1.0 });
        let damage = w.damage * if boost { OVERDRIVE_DAMAGE } else { 1.0 };
        let muzzle = self.pos + V::angle(self.aim) * (PLAYER_R + 10.0);
        for _ in 0..w.pellets {
            let a = self.aim + (self.random() - 0.5) * w.spread;
            let speed = w.speed * (0.9 + self.random() * 0.2);
            self.bullets.push(Bullet { pos: muzzle, vel: V::angle(a) * speed, life: w.life, damage, pierce: w.pierce, foe: false, last: 0 });
        }
        self.particle(muzzle, V::angle(self.aim) * 120.0, 0.08, 10.0, 0xFFFFE08A);
        self.last_shot = self.time;
        if self.clips[self.weapon] == 0 {
            self.reload();
        }
    }

    /// Start a reload, when there is something to load.
    pub fn reload(&mut self) {
        let w = &WEAPONS[self.weapon];
        if self.reload_left <= 0.0 && self.clips[self.weapon] < w.mag && self.reserve > 0 {
            (self.reload_left, self.reload_time) = (w.reload, w.reload);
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

    // ---- hits, kills and loot -----------------------------------------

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
        if self.health <= 0.0 {
            let p = self.pos;
            self.burst(p, 40, 500.0, 0xFF5CE1E6);
            self.best = self.best.max(self.score);
            (self.mode, self.menu, self.firing) = (Mode::Over, 0, false);
        }
    }

    fn hurt_enemy(&mut self, k: usize, damage: f32, crit: bool) {
        let e = &mut self.enemies[k];
        e.hp -= damage;
        e.flash = 0.07;
        let pos = e.pos;
        self.hits.push(Hit { pos, amount: damage.round() as u32, crit });
        (self.last_hit, self.last_crit) = (self.time, crit);
        self.burst(pos, 3, 220.0, if crit { 0xFFFFC54D } else { 0xFFFFE9C0 });
        if self.enemies[k].hp <= 0.0 {
            self.kill(k, crit);
        }
    }

    fn kill(&mut self, k: usize, crit: bool) {
        let e = self.enemies.swap_remove(k);
        let (victim, .., base) = e.kind.stats();
        if self.combo_left > 0.0 {
            self.combo = (self.combo + 1).min(COMBO_MAX);
        }
        self.combo_left = COMBO_TIME;
        let score = base * self.combo;
        self.score += score;
        self.kills += 1;
        self.notes.push(Note::Kill { victim, weapon: WEAPONS[self.weapon].code, score, crit });
        let r = e.kind.radius();
        self.burst(e.pos, 10 + r as usize / 2, 300.0 + r * 6.0, 0xFFFF7A52);
        self.burst(e.pos, 6, 160.0, 0xFFFFD9A0);
        self.rings.push(Ring { pos: e.pos, age: 0.0, life: 0.45, radius: r * 3.0, color: 0xFFFFB070 });
        self.drop_loot(e.kind, e.pos);
    }

    fn drop_loot(&mut self, kind: Kind, pos: V) {
        let loot = if kind == Kind::Brute {
            // a brute carries the next weapon, else a medkit
            Some(match self.owned.iter().position(|o| !o) {
                Some(w) => Loot::Item(Item::Weapon(w)),
                None => Loot::Item(Item::Medkit),
            })
        } else {
            let low = self.reserve + self.clips[self.weapon] < 40;
            let r = self.random();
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
        };
        if let Some(loot) = loot {
            self.pickups.push(Pickup { pos, loot, life: 16.0 });
        }
    }

    /// The player took a pickup: ammo goes to the reserve, the rest into
    /// the inventory.
    pub fn collect(&mut self, loot: Loot) {
        match loot {
            Loot::Ammo => {
                let n = 30.min(RESERVE_MAX - self.reserve.min(RESERVE_MAX));
                self.reserve += n;
                self.notes.push(Note::Ammo(n));
            }
            Loot::Item(Item::Weapon(w)) if self.owned[w] => self.collect(Loot::Ammo),
            Loot::Item(item) => {
                if let Item::Weapon(w) = item {
                    (self.owned[w], self.clips[w]) = (true, WEAPONS[w].mag);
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
            Item::Medkit if self.health < 100.0 => {
                self.health = (self.health + 50.0).min(100.0);
                true
            }
            Item::ShieldCell if self.shield < 100.0 => {
                self.shield = 100.0;
                true
            }
            Item::ChargeCell if self.since_used.iter().zip(COOLDOWNS).any(|(t, c)| *t < c) => {
                self.since_used = COOLDOWNS;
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
        if self.owned[w] && self.weapon != w {
            (self.weapon, self.reload_left, self.fire_wait) = (w, 0.0, 0.2);
            if self.clips[w] == 0 {
                self.reload();
            }
        }
    }

    // ---- abilities ------------------------------------------------------

    /// Q overdrive, E pulse, Space dash. While one charges, the key does
    /// nothing but a short "denied" flash on the HUD.
    pub fn use_ability(&mut self, i: usize) {
        if !self.playing() {
            return;
        }
        if self.since_used[i] < COOLDOWNS[i] {
            self.denied[i] = self.time;
            return;
        }
        self.since_used[i] = 0.0;
        let p = self.pos;
        match i {
            0 => {
                self.overdrive_left = OVERDRIVE;
                self.rings.push(Ring { pos: p, age: 0.0, life: 0.5, radius: 120.0, color: 0xFFFFC54D });
            }
            1 => {
                self.rings.push(Ring { pos: p, age: 0.0, life: 0.45, radius: PULSE_RADIUS, color: 0xFF5CE1E6 });
                self.burst(p, 24, 700.0, 0xFF8EF0F3);
                self.bullets.retain(|b| !b.foe || (b.pos - p).length() > PULSE_RADIUS);
                let mut k = self.enemies.len();
                while k > 0 {
                    k -= 1;
                    let d = self.enemies[k].pos - p;
                    if d.length() < PULSE_RADIUS + self.enemies[k].kind.radius() {
                        self.enemies[k].vel = d.norm() * PULSE_PUSH;
                        self.hurt_enemy(k, PULSE_DAMAGE, false);
                    }
                }
            }
            _ => {
                let dir = self.move_dir();
                self.dash_dir = if dir.length() > 0.0 { dir } else { V::angle(self.aim) };
                self.dash_left = DASH_TIME;
            }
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
    /// menus): Escape, Tab, I, Enter and the ability keys act once per
    /// press. Else a held Escape would pause and resume many times a
    /// second, and the game would look as if it did not take the key.
    pub fn key(&mut self, key: &Key, repeat: bool) -> bool {
        let toggles = matches!(key, Key::Escape | Key::Tab | Key::Enter | Key::Space | Key::Char('i' | 'q' | 'e' | 'r' | '1' | '2' | '3'));
        if repeat && toggles {
            return true;
        }
        if self.playing() || matches!(key, Key::Char(_)) {
            self.hold(key, true);
        }
        match self.mode {
            Mode::Paused | Mode::Over => {
                let n = self.menu_entries().len();
                match key {
                    Key::Escape if self.mode == Mode::Paused => self.mode = Mode::Play,
                    Key::Up | Key::Char('w') => self.menu = (self.menu + n - 1) % n,
                    Key::Down | Key::Char('s') | Key::Tab => self.menu = (self.menu + 1) % n,
                    Key::Enter | Key::Space => return self.menu_action(self.menu_entries()[self.menu.min(n - 1)]),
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
                Key::Char(c @ '1'..='3') => self.equip(*c as usize - '1' as usize),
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

    /// An entry of the pause menu or the game over screen was chosen.
    /// False: quit.
    pub fn menu_action(&mut self, name: &str) -> bool {
        match name {
            "resume" if self.mode == Mode::Paused => self.mode = Mode::Play,
            "restart" => self.restart(),
            "quit" => return false,
            _ => {}
        }
        true
    }

    // ---- a player for pictures and tests ---------------------------------

    /// Play by itself for one step: aim at the nearest enemy and fire,
    /// keep away from enemies that come close, use the abilities when
    /// they help. For `--shots` and the tests.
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
        let to = target - self.pos;
        let lead = target + vel * (to.length() / 1100.0);
        let s = self.to_screen(lead);
        self.mouse = (s.x, s.y);
        self.firing = to.length() < 700.0;
        let close = self.enemies.iter().filter(|e| (e.pos - self.pos).length() < 170.0).count();
        if close >= 3 {
            self.use_ability(1);
        }
        if self.enemies.len() >= 7 {
            self.use_ability(0);
        }
        // back away from close enemies, else circle around the middle
        if to.length() < 220.0 {
            self.steer(to * -1.0, 0.0);
            if to.length() < 70.0 {
                self.use_ability(2);
            }
        } else {
            let mid = ARENA * 0.5 - self.pos;
            self.steer(v(-to.y, to.x) + mid * 0.6, 0.0);
        }
    }

    /// The next wave is wave `n`, and it comes soon (for pictures of later
    /// waves).
    #[cfg(any(test, all(feature = "shots", not(target_arch = "wasm32"))))]
    pub fn skip_to_wave(&mut self, n: u32) {
        (self.wave, self.wave_break, self.to_spawn) = (n - 1, 0.5, 0);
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
        assert!(game.notes.iter().any(|n| matches!(n, Note::Kill { victim: "Raider", .. })));
        assert!(!game.hits.is_empty(), "damage numbers");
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
        // away from the enemy the shield charges again; health does not
        game.enemies.clear();
        let health = game.health;
        run(&mut game, SHIELD_WAIT + 1.0);
        assert!(game.shield > 10.0);
        assert_eq!(game.health, health);
    }

    #[test]
    fn overdrive_has_a_cooldown() {
        let mut game = quiet();
        game.key(&Key::Char('q'), false);
        assert!(game.overdrive());
        assert_eq!(game.cooldown_left(0), COOLDOWNS[0]);
        run(&mut game, 1.0);
        // a second press while charging does nothing but the denied flash
        game.key(&Key::Char('q'), false);
        assert_eq!(game.denied[0], game.time);
        assert!((game.cooldown_left(0) - (COOLDOWNS[0] - 1.0)).abs() < 1e-6);
        run(&mut game, OVERDRIVE as f64);
        assert!(!game.overdrive());
        run(&mut game, COOLDOWNS[0]);
        assert_eq!(game.cooldown_left(0), 0.0);
    }

    #[test]
    fn overdrive_fires_faster() {
        let shots = |boost: bool| {
            let mut game = quiet();
            game.reserve = 0;
            if boost {
                game.use_ability(0);
            }
            game.button(true);
            run(&mut game, 1.0);
            WEAPONS[0].mag - game.clips[0]
        };
        assert!(shots(true) > shots(false) * 3 / 2, "{} {}", shots(true), shots(false));
    }

    #[test]
    fn pulse_pushes_and_dash_moves() {
        let mut game = quiet();
        let at = game.pos + v(100.0, 0.0);
        game.spawn(Kind::Brute, at);
        game.key(&Key::Char('e'), false);
        run(&mut game, 0.1);
        assert!(game.enemies[0].hp < game.enemies[0].max_hp);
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
