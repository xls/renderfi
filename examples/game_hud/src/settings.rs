//! The player's settings across runs: the tuning panel's numbers, the
//! volumes, mute and music, in one JSON file.
//!
//! The file holds the sound settings and only the numbers that differ from
//! the defaults, so it reads (and diffs) as a list of changes, and a later
//! version of the game with new defaults still gives the player's own
//! changes. Objects: `sound`, `weapons` (by weapon name), `enemies` (by
//! kind), `crush_shield`, `enemy_shields`, `game`. Unknown keys are left
//! alone; a value that does not fit falls back to the default, with a
//! warning in the log.
//!
//! Where: `--tuning FILE`, else the settings folder of the system
//! (`$XDG_CONFIG_HOME/renderfi/game-hud/tuning.json`, or
//! `~/.config/...`, on Linux; `~/Library/Application Support/...` on
//! macOS; `%APPDATA%\...` on Windows), and the page's `localStorage` on
//! the web.

use crate::game::{Game, WEAPONS};
use crate::tune::{Field, Knob, Target, Tune};
use rf_util::Json;
use std::path::PathBuf;

/// Where the settings are kept.
pub enum Store {
    File(PathBuf),
    /// The page's `localStorage` (the web).
    Web,
    /// Nowhere (tests, pictures): the values live while the program runs.
    None,
}

/// The key of the settings in a page's `localStorage`.
#[cfg(target_arch = "wasm32")]
const WEB_KEY: &str = "renderfi.game-hud.tuning";

impl Store {
    /// `--tuning FILE`, else the system's place.
    pub fn find(arg: Option<PathBuf>) -> Store {
        if let Some(p) = arg {
            return Store::File(p);
        }
        if cfg!(target_arch = "wasm32") {
            return Store::Web;
        }
        match rf_util::paths::config_dir("renderfi") {
            Some(dir) => Store::File(dir.join("game-hud").join("tuning.json")),
            None => Store::None,
        }
    }

    /// The saved text, when there is one.
    pub fn load(&self) -> Option<String> {
        match self {
            Store::File(p) => std::fs::read_to_string(p).ok(),
            #[cfg(target_arch = "wasm32")]
            Store::Web => rf_platform::web::storage_get(WEB_KEY),
            _ => None,
        }
    }

    /// Keep `text`.
    pub fn save(&self, text: &str) -> Result<(), String> {
        match self {
            Store::File(p) => {
                if let Some(dir) = p.parent() {
                    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
                }
                std::fs::write(p, text).map_err(|e| format!("{}: {e}", p.display()))
            }
            #[cfg(target_arch = "wasm32")]
            Store::Web => {
                if rf_platform::web::storage_set(WEB_KEY, text) { Ok(()) } else { Err("the page's storage is full or missing".into()) }
            }
            _ => Ok(()),
        }
    }

    /// Where, for the panel: the path with `~` for the home folder.
    pub fn describe(&self) -> String {
        match self {
            Store::File(p) => {
                let home = std::env::var_os("HOME").map(PathBuf::from);
                match home.and_then(|h| p.strip_prefix(&h).ok().map(|r| PathBuf::from("~").join(r))) {
                    Some(short) => short.display().to_string(),
                    None => p.display().to_string(),
                }
            }
            Store::Web => "this browser's storage".into(),
            Store::None => "nowhere (kept while the game runs)".into(),
        }
    }
}

/// The place of a knob in the file: its object, its sub-object (a weapon's
/// or an enemy's name) and its key.
fn place(k: &Knob) -> (&'static str, Option<&'static str>, &'static str) {
    match k.target {
        Target::Weapon(w, f) => {
            let arc = WEAPONS[w].fire == crate::game::Fire::Arc;
            let key = match f {
                Field::Damage => "damage",
                Field::Type => "damage_type",
                Field::Rate => "fire_rate",
                Field::Ammo => "ammo",
                Field::Reload => "reload_seconds",
                Field::Speed => "speed",
                Field::Range => "range",
                Field::FalloffStart => "falloff_start",
                Field::FalloffMin => "falloff_min",
                Field::BlastMin => "blast_falloff_min",
                Field::Blast => "blast_radius",
                Field::Bounces => "bounces",
                Field::Pierce if arc => "jumps",
                Field::Pierce => "pierce",
                Field::Spread if arc => "cone",
                Field::Spread => "spread",
            };
            ("weapons", Some(WEAPONS[w].name), key)
        }
        Target::CrushDrain => ("crush_shield", None, "drain_per_second"),
        Target::CrushDps => ("crush_shield", None, "damage_per_second"),
        Target::CrushPush => ("crush_shield", None, "push"),
        Target::Kind(k, layer) => ("enemies", Some(crate::game::Kind::ALL[k].stats().0), ["health", "shield", "armor"][layer.min(2)]),
        Target::ShieldDelay => ("enemy_shields", None, "regen_delay_seconds"),
        Target::ShieldRegen => ("enemy_shields", None, "regen_per_second"),
        Target::SpawnScale => ("game", None, "spawn_rate"),
        Target::MaxHealth => ("game", None, "player_health"),
        Target::RangeRing => ("game", None, "range_ring"),
    }
}

const TYPES: [&str; 4] = ["kinetic", "piercing", "energy", "blast"];

/// The settings as pretty JSON: the sound, and the numbers that differ
/// from the defaults.
pub fn to_json(game: &Game) -> String {
    let defaults = Tune::default();
    let mut root = Json::obj([
        ("version", Json::from(1)),
        ("sound", Json::obj([("effects", Json::from(game.sfx_volume as i64)), ("music", Json::from(game.music_volume as i64)), ("muted", Json::from(game.muted)), ("music_on", Json::from(game.music))])),
    ]);
    for k in &game.knobs {
        let v = game.tune.get(k.target);
        if v == defaults.get(k.target) {
            continue;
        }
        let value = match k.target {
            Target::Weapon(_, Field::Type) => Json::from(TYPES[(v as usize).min(3)]),
            _ if v.fract() == 0.0 => Json::from(v as i64),
            // a short decimal, as the panel shows it
            _ => Json::from((v as f64 * 1000.0).round() / 1000.0),
        };
        let (section, sub, key) = place(k);
        if root.get(section).is_null() {
            root.set(section, Json::obj(Vec::<(String, Json)>::new()));
        }
        let Json::Obj(pairs) = &mut root else { continue };
        let Some((_, sec)) = pairs.iter_mut().find(|(n, _)| n == section) else { continue };
        match sub {
            Some(name) => {
                if sec.get(name).is_null() {
                    sec.set(name, Json::obj(Vec::<(String, Json)>::new()));
                }
                if let Json::Obj(subs) = sec
                    && let Some((_, obj)) = subs.iter_mut().find(|(n, _)| n == name)
                {
                    obj.set(key, value);
                }
            }
            None => {
                sec.set(key, value);
            }
        }
    }
    let mut text = root.pretty();
    text.push('\n');
    text
}

/// Take the settings of `text` into `game`. Gives a warning for each value
/// that does not fit (it keeps its default) or for a file that is no JSON.
pub fn apply(game: &mut Game, text: &str) -> Vec<String> {
    let mut warnings = Vec::new();
    let root = match Json::parse(text) {
        Ok(j) => j,
        Err(e) => return vec![format!("the settings are not JSON ({e}): the defaults stay")],
    };
    let sound = root.get("sound");
    let percent = |v: &Json, name: &str, warnings: &mut Vec<String>| match v.as_f64() {
        Some(n) if (0.0..=100.0).contains(&n) => Some(n.round() as u8),
        None if v.is_null() => None,
        _ => {
            warnings.push(format!("sound.{name}: {v} is not 0 to 100: the default stays"));
            None
        }
    };
    if let Some(v) = percent(sound.get("effects"), "effects", &mut warnings) {
        game.sfx_volume = v;
    }
    if let Some(v) = percent(sound.get("music"), "music", &mut warnings) {
        game.music_volume = v;
    }
    for (key, slot) in [("muted", &mut game.muted), ("music_on", &mut game.music)] {
        match sound.get(key) {
            Json::Null => {}
            v => match v.as_bool() {
                Some(b) => *slot = b,
                None => warnings.push(format!("sound.{key}: {v} is not true or false: the default stays")),
            },
        }
    }
    let mut tune = Tune::default();
    for k in &game.knobs {
        let (section, sub, key) = place(k);
        let mut v = root.get(section);
        if let Some(name) = sub {
            v = v.get(name);
        }
        let v = v.get(key);
        if v.is_null() {
            continue;
        }
        let name = match sub {
            Some(s) => format!("{section}.{s}.{key}"),
            None => format!("{section}.{key}"),
        };
        let value = match k.target {
            Target::Weapon(_, Field::Type) => v.as_str().and_then(|s| TYPES.iter().position(|t| *t == s)).map(|i| i as f32),
            _ => v.as_f64().map(|n| n as f32).filter(|n| n.is_finite() && (k.min..=k.max).contains(n)),
        };
        match value {
            Some(n) => tune.set(k, n),
            None => warnings.push(format!("{name}: {v} does not fit (from {} to {}): the default stays", k.min, k.max)),
        }
    }
    game.tune = tune;
    game.tune_version += 1;
    // a game that has not started begins with the (tuned) full health
    game.health = if game.time == 0.0 { game.max_health() } else { game.health.min(game.max_health()) };
    warnings
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_go_round_unchanged() {
        let mut game = Game::new(1);
        let knobs = game.knobs.clone();
        for (i, k) in knobs.iter().enumerate().filter(|(i, _)| i % 7 == 0) {
            game.tune.nudge(k, if i % 2 == 0 { 3 } else { -2 });
        }
        (game.sfx_volume, game.music_volume, game.muted, game.music) = (30, 90, true, false);
        let text = to_json(&game);
        let mut back = Game::new(2);
        assert!(apply(&mut back, &text).is_empty(), "no warnings");
        for k in &knobs {
            assert!((back.tune.get(k.target) - game.tune.get(k.target)).abs() < 1e-3, "{} / {}", k.group, k.label);
        }
        assert_eq!((back.sfx_volume, back.music_volume, back.muted, back.music), (30, 90, true, false));
        assert_eq!(to_json(&back), text, "the same file again");
        // the range and falloff keys go round too
        let mut game = Game::new(4);
        let knobs = game.knobs.clone();
        for k in knobs.iter().filter(|k| matches!(k.target, Target::Weapon(0, Field::Range | Field::FalloffStart | Field::FalloffMin) | Target::Weapon(3, Field::BlastMin))) {
            game.tune.nudge(k, -2);
        }
        let text = to_json(&game);
        for key in ["\"range\": 880", "\"falloff_start\": 430", "\"falloff_min\": 0.5", "\"blast_falloff_min\": 0.25"] {
            assert!(text.contains(key), "{key} in {text}");
        }
        let mut back = Game::new(5);
        assert!(apply(&mut back, &text).is_empty());
        assert_eq!((back.tune.arms[0].range, back.tune.arms[0].falloff_start, back.tune.arms[3].blast_min), (880.0, 430.0, 0.25));
        // the defaults write only the sound
        let plain = to_json(&Game::new(3));
        assert!(!plain.contains("weapons") && plain.contains("\"effects\": 80"), "{plain}");
    }

    #[test]
    fn a_bad_value_keeps_the_default_and_an_unknown_key_is_left_alone() {
        let mut game = Game::new(1);
        let text = r#"{
          "weapons": {
            "VX-9 Carbine": { "damage": "lots", "ammo": -5, "fire_rate": 12, "colour": "red" },
            "Lance rail rifle": { "damage_type": "plasma" },
            "No such gun": { "damage": 1 }
          },
          "sound": { "effects": 250, "music": 40 },
          "future": { "anything": [1, 2] }
        }"#;
        let warnings = apply(&mut game, text);
        assert_eq!(warnings.len(), 4, "{warnings:?}");
        assert_eq!(game.tune.arms[0].damage, WEAPONS[0].damage, "a word is no damage");
        assert_eq!(game.tune.arms[0].mag, WEAPONS[0].mag, "-5 is out of range");
        assert_eq!(game.tune.arms[0].rate, 12.0, "the good value is taken");
        assert_eq!(game.tune.arms[6].dmg, WEAPONS[6].dmg);
        assert_eq!((game.sfx_volume, game.music_volume), (80, 40));
        assert!(apply(&mut Game::new(1), "not json").len() == 1);
    }
}
