//! Every number the tuning panel can change, in one struct the game reads
//! each tick (`Game::tune`). Its defaults come from the game's own tables
//! (`WEAPONS`, `Kind::stats`, the constants), so the panel and the game
//! have one source. P opens the panel (an easter egg); "Print to log"
//! writes the numbers to stderr as text, to send back.

use crate::game::{Dmg, Fire, Kind, WEAPONS, Weapon};

/// The defaults of the knobs that are not in a table.
pub const CRUSH_DRAIN: f32 = 11.0;
pub const CRUSH_DPS: f32 = 75.0;
pub const CRUSH_PUSH: f32 = 60.0;
pub const SHIELD_DELAY: f32 = 2.0;
pub const SHIELD_REGEN: f32 = 0.3;
pub const MAX_HEALTH: f32 = 100.0;

/// The numbers.
#[derive(Clone, PartialEq)]
pub struct Tune {
    pub arms: [Weapon; WEAPONS.len()],
    /// The crush shield: the meter it drains a second, its damage a
    /// second, how hard it pushes.
    pub crush_drain: f32,
    pub crush_dps: f32,
    pub crush_push: f32,
    /// Each kind's health, shield and armor (before the waves' growth).
    pub kinds: [(f32, f32, f32); Kind::ALL.len()],
    /// Seconds before an enemy shield comes back, and the part of it that
    /// comes back each second.
    pub shield_delay: f32,
    pub shield_regen: f32,
    /// More than 1: enemies come faster.
    pub spawn_scale: f32,
    pub max_health: f32,
    /// Show the range ring of the weapon in hand.
    pub range_ring: bool,
}

impl Default for Tune {
    fn default() -> Tune {
        Tune {
            arms: WEAPONS,
            crush_drain: CRUSH_DRAIN,
            crush_dps: CRUSH_DPS,
            crush_push: CRUSH_PUSH,
            kinds: std::array::from_fn(|k| {
                let kind = Kind::ALL[k];
                let (shield, armor) = kind.layers();
                (kind.stats().1, shield, armor)
            }),
            shield_delay: SHIELD_DELAY,
            shield_regen: SHIELD_REGEN,
            spawn_scale: 1.0,
            max_health: MAX_HEALTH,
            range_ring: false,
        }
    }
}

/// One number of a weapon.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Field {
    Damage,
    Type,
    Rate,
    Ammo,
    Reload,
    Speed,
    Blast,
    Bounces,
    Pierce,
    Spread,
    Range,
    FalloffStart,
    FalloffMin,
    BlastMin,
}

/// What a knob changes.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Target {
    Weapon(usize, Field),
    CrushDrain,
    CrushDps,
    CrushPush,
    /// A kind's health (0), shield (1) or armor (2).
    Kind(usize, usize),
    ShieldDelay,
    ShieldRegen,
    SpawnScale,
    MaxHealth,
    /// A faint ring at the weapon's range around the ship (0 or 1).
    RangeRing,
}

/// One row of the panel: its group, its name, what it changes, its step
/// and its range.
#[derive(Clone, Debug)]
pub struct Knob {
    pub group: String,
    pub label: &'static str,
    pub target: Target,
    pub step: f32,
    pub min: f32,
    pub max: f32,
}

const TYPES: [Dmg; 4] = [Dmg::Kinetic, Dmg::Pierce, Dmg::Energy, Dmg::Blast];

impl Tune {
    /// Every knob, in the panel's order: the weapons (the numbers that
    /// apply to each), the crush shield, the enemies' layers, the game.
    pub fn knobs() -> Vec<Knob> {
        use Field::*;
        let mut out = Vec::new();
        let mut add = |group: &str, label, target, step, min, max| out.push(Knob { group: group.to_string(), label, target, step, min, max });
        for (w, weapon) in WEAPONS.iter().enumerate() {
            // a weapon that bursts loses nothing over its flight: its
            // burst has its own falloff instead
            let fields: &[Field] = match weapon.fire {
                Fire::Shot if weapon.splash > 0.0 => &[Damage, Type, Rate, Ammo, Reload, Speed, Range, Blast, BlastMin, Bounces, Pierce, Spread],
                Fire::Shot => &[Damage, Type, Rate, Ammo, Reload, Speed, Range, FalloffStart, FalloffMin, Bounces, Pierce, Spread],
                Fire::Beam => &[Damage, Type, Rate, Ammo, Reload, Range, FalloffStart, FalloffMin],
                Fire::Arc => &[Damage, Type, Rate, Ammo, Reload, Range, FalloffStart, FalloffMin, Pierce, Spread],
                Fire::Mine => &[Damage, Type, Rate, Ammo, Reload, Blast, BlastMin],
            };
            for &f in fields {
                let (label, step, min, max) = match (f, weapon.fire) {
                    (Damage, _) => ("Damage", 1.0, 0.0, 5000.0),
                    (Type, _) => ("Damage type", 1.0, 0.0, 3.0),
                    (Rate, _) => ("Fire rate /s", 0.1, 0.1, 60.0),
                    (Ammo, _) => ("Ammo", 1.0, 1.0, 999.0),
                    (Reload, _) => ("Reload s", 0.1, 0.0, 20.0),
                    (Speed, _) => ("Speed", 10.0, 50.0, 5000.0),
                    (Range, _) => ("Range", 10.0, 20.0, 20000.0),
                    (FalloffStart, _) => ("Falloff start", 10.0, 0.0, 20000.0),
                    (FalloffMin, _) => ("Damage at range x", 0.05, 0.0, 1.0),
                    (BlastMin, _) => ("Blast edge damage x", 0.05, 0.0, 1.0),
                    (Blast, _) => ("Blast radius", 5.0, 0.0, 600.0),
                    (Bounces, _) => ("Bounces", 1.0, 0.0, 20.0),
                    (Pierce, Fire::Arc) => ("Jumps", 1.0, 1.0, 8.0),
                    (Pierce, _) => ("Pierce", 1.0, 1.0, 50.0),
                    (Spread, Fire::Arc) => ("Cone rad", 0.05, 0.0, 3.1),
                    (Spread, _) => ("Spread rad", 0.01, 0.0, 3.1),
                };
                add(weapon.name, label, Target::Weapon(w, f), step, min, max);
            }
        }
        add("Crush shield", "Drain /s", Target::CrushDrain, 0.5, 0.0, 100.0);
        add("Crush shield", "Damage /s", Target::CrushDps, 5.0, 0.0, 2000.0);
        add("Crush shield", "Push", Target::CrushPush, 10.0, 0.0, 1000.0);
        for (k, kind) in Kind::ALL.iter().enumerate() {
            let name = kind.stats().0;
            add(name, "Health", Target::Kind(k, 0), 5.0, 1.0, 5000.0);
            add(name, "Shield", Target::Kind(k, 1), 5.0, 0.0, 5000.0);
            add(name, "Armor", Target::Kind(k, 2), 5.0, 0.0, 5000.0);
        }
        add("Enemy shields", "Regen delay s", Target::ShieldDelay, 0.1, 0.0, 20.0);
        add("Enemy shields", "Regen /s (part)", Target::ShieldRegen, 0.05, 0.0, 5.0);
        add("Game", "Spawn rate x", Target::SpawnScale, 0.1, 0.1, 10.0);
        add("Game", "Player health", Target::MaxHealth, 10.0, 10.0, 10000.0);
        add("Game", "Range ring (0 off, 1 on)", Target::RangeRing, 1.0, 0.0, 1.0);
        out
    }

    /// The value of `t`.
    pub fn get(&self, t: Target) -> f32 {
        match t {
            Target::Weapon(w, f) => {
                let a = &self.arms[w];
                match f {
                    Field::Damage => a.damage,
                    Field::Type => TYPES.iter().position(|&d| d == a.dmg).unwrap_or(0) as f32,
                    Field::Rate => a.rate,
                    Field::Ammo => a.mag as f32,
                    Field::Reload => a.reload,
                    Field::Speed => a.speed,
                    Field::Blast => a.splash,
                    Field::Bounces => a.bounces as f32,
                    Field::Pierce => a.pierce as f32,
                    Field::Spread => a.spread,
                    Field::Range => a.range,
                    Field::FalloffStart => a.falloff_start,
                    Field::FalloffMin => a.falloff_min,
                    Field::BlastMin => a.blast_min,
                }
            }
            Target::CrushDrain => self.crush_drain,
            Target::CrushDps => self.crush_dps,
            Target::CrushPush => self.crush_push,
            Target::Kind(k, 0) => self.kinds[k].0,
            Target::Kind(k, 1) => self.kinds[k].1,
            Target::Kind(k, _) => self.kinds[k].2,
            Target::ShieldDelay => self.shield_delay,
            Target::ShieldRegen => self.shield_regen,
            Target::SpawnScale => self.spawn_scale,
            Target::MaxHealth => self.max_health,
            Target::RangeRing => self.range_ring as u8 as f32,
        }
    }

    /// Set `t` to `v` (the knob keeps it in its range).
    pub fn set(&mut self, k: &Knob, v: f32) {
        let v = v.clamp(k.min, k.max);
        match k.target {
            Target::Weapon(w, f) => {
                let a = &mut self.arms[w];
                match f {
                    Field::Damage => a.damage = v,
                    Field::Type => a.dmg = TYPES[(v.round() as usize).min(3)],
                    Field::Rate => a.rate = v,
                    Field::Ammo => a.mag = v.round() as u32,
                    Field::Reload => a.reload = v,
                    Field::Speed => a.speed = v,
                    Field::Blast => a.splash = v,
                    Field::Bounces => a.bounces = v.round() as u32,
                    Field::Pierce => a.pierce = v.round() as u32,
                    Field::Spread => a.spread = v,
                    Field::Range => a.range = v,
                    Field::FalloffStart => a.falloff_start = v,
                    Field::FalloffMin => a.falloff_min = v,
                    Field::BlastMin => a.blast_min = v,
                }
            }
            Target::CrushDrain => self.crush_drain = v,
            Target::CrushDps => self.crush_dps = v,
            Target::CrushPush => self.crush_push = v,
            Target::Kind(i, 0) => self.kinds[i].0 = v,
            Target::Kind(i, 1) => self.kinds[i].1 = v,
            Target::Kind(i, _) => self.kinds[i].2 = v,
            Target::ShieldDelay => self.shield_delay = v,
            Target::ShieldRegen => self.shield_regen = v,
            Target::SpawnScale => self.spawn_scale = v,
            Target::MaxHealth => self.max_health = v,
            Target::RangeRing => self.range_ring = v >= 0.5,
        }
    }

    /// One step of knob `k` up (`dir` 1) or down (-1). A damage type
    /// goes round the four kinds.
    pub fn nudge(&mut self, k: &Knob, dir: i32) {
        let v = self.get(k.target);
        let next = if matches!(k.target, Target::Weapon(_, Field::Type)) { (v + dir as f32).rem_euclid(4.0) } else { v + k.step * dir as f32 };
        self.set(k, next);
    }

    /// The value of `t` as the panel shows it.
    pub fn show(&self, t: Target) -> String {
        let v = self.get(t);
        match t {
            Target::Weapon(_, Field::Type) => TYPES[v as usize].name().to_string(),
            _ if v.fract() == 0.0 => format!("{v:.0}"),
            _ => format!("{v:.2}"),
        }
    }

    /// Every knob as a line of text, the changed ones marked, for the log.
    pub fn text(&self, knobs: &[Knob]) -> String {
        let defaults = Tune::default();
        let mut out = String::from("game-hud tuning (* = changed):\n");
        for k in knobs {
            let mark = if defaults.get(k.target) != self.get(k.target) { "*" } else { " " };
            out += &format!("{mark} {} / {} = {}\n", k.group, k.label, self.show(k.target));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_knob_reads_back_what_it_set() {
        let knobs = Tune::knobs();
        assert!(knobs.len() > 80, "{} knobs", knobs.len());
        let mut t = Tune::default();
        for k in &knobs {
            let v = t.get(k.target);
            t.nudge(k, 1);
            let up = t.get(k.target);
            assert!(up != v || v >= k.max || matches!(k.target, Target::Weapon(_, Field::Type)), "{} / {}", k.group, k.label);
            t.nudge(k, -1);
            assert!((t.get(k.target) - v).abs() < 1e-3 || v < k.min || v >= k.max, "{} / {} back", k.group, k.label);
            t.set(k, v);
        }
        assert!(t == Tune::default() || knobs.iter().all(|k| (t.get(k.target) - Tune::default().get(k.target)).abs() < 1e-3));
        let mut t = Tune::default();
        let damage = &knobs[0];
        t.set(damage, 99.0);
        assert!(t.text(&knobs).contains("* VX-9 Carbine / Damage = 99"));
    }
}
