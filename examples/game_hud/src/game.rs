//! The game's own state and rules. The HUD only shows them.

use rf_platform::Key;

/// Seconds each ability takes to charge: Q, E, R.
pub const COOLDOWNS: [f64; 3] = [2.0, 5.0, 12.0];
/// Rounds in a full magazine, and the seconds a reload takes.
pub const MAG: u32 = 30;
const RELOAD: f64 = 1.4;
/// The entries of the pause menu (their ids in hud.rfml are `menu-...`).
pub const MENU: [&str; 4] = ["resume", "inventory", "restart", "quit"];
/// Slots and columns of the inventory grid (hud.css lays out 6 by 4).
pub const SLOTS: usize = 24;
const COLUMNS: usize = 6;
/// Seconds without damage before the shield charges again.
const SHIELD_WAIT: f64 = 2.5;

/// One inventory slot. An empty slot has an empty name.
pub struct Item {
    pub code: &'static str,
    pub name: &'static str,
    pub rarity: &'static str,
    pub count: u32,
    pub text: &'static str,
}

const fn item(code: &'static str, name: &'static str, rarity: &'static str, count: u32, text: &'static str) -> Item {
    Item { code, name, rarity, count, text }
}
const EMPTY: Item = item("", "", "common", 0, "");

/// The items, slot by slot; the slots after them are empty.
const ITEMS: [Item; 11] = [
    item("MK", "Medkit", "common", 3, "Restores 50 health over 3 seconds."),
    item("SC", "Shield cell", "uncommon", 5, "Charges the shield by 25 at once."),
    item("AP", "Armor-piercing rounds", "rare", 60, "Ignore half of the target's armor."),
    item("FG", "Frag grenade", "common", 2, "Explodes 2 seconds after it lands."),
    item("EMP", "EMP charge", "epic", 1, "Turns off drones and jammers in 12 m for 6 seconds."),
    item("HX", "Hex key", "rare", 1, "Opens the service doors of the relay tower."),
    item("ST", "Stim", "uncommon", 2, "Faster movement for 8 seconds."),
    item("DC", "Data core", "legendary", 1, "Recovered from the crash site. Bring it to the relay."),
    EMPTY,
    item("SP", "Scrap", "common", 14, "Parts for repairs and upgrades."),
    item("OPT", "Thermal scope", "epic", 1, "Shows warm targets through smoke."),
];

/// The item in slot `i`.
pub fn item_at(i: usize) -> &'static Item {
    ITEMS.get(i).unwrap_or(&EMPTY)
}

const VICTIMS: [&str; 5] = ["Scav drone", "Raider", "Sentry", "Raider captain", "Hound"];

/// A damage number to show: where (0..1 of the screen), how much, critical.
pub struct Hit {
    pub x: f32,
    pub y: f32,
    pub amount: u32,
    pub crit: bool,
}

/// A kill for the kill feed.
pub struct Kill {
    pub victim: &'static str,
    pub crit: bool,
    pub score: u32,
}

pub struct Game {
    pub time: f64,
    pub health: f64,
    pub shield: f64,
    since_damage: f64,
    pub clip: u32,
    pub reserve: u32,
    /// Seconds until the reload ends; 0 when not reloading.
    pub reload_left: f64,
    /// Seconds since each ability was used.
    pub since_used: [f64; 3],
    /// The player on the minimap, -1..1, and the way they look in degrees.
    pub player: (f64, f64),
    pub heading: f64,
    /// Metres to the relay tower, and jammers turned off (of 3).
    pub distance: f64,
    pub jammers: u32,
    kill_count: u32,
    /// When the last shot was fired, and whether it was critical.
    pub last_shot: f64,
    pub last_crit: bool,
    pub paused: bool,
    pub inventory: bool,
    /// The focused pause menu entry and the selected inventory slot.
    pub menu: usize,
    pub slot: usize,
    /// Damage numbers and kills since the HUD last looked.
    pub hits: Vec<Hit>,
    pub kills: Vec<Kill>,
    /// The demo plays by itself: it fires and takes damage at random.
    pub demo: bool,
    /// A tiny random number generator (no crates).
    seed: u64,
}

impl Game {
    pub fn new() -> Game {
        Game {
            time: 0.0,
            health: 100.0,
            shield: 100.0,
            since_damage: 10.0,
            clip: MAG,
            reserve: 120,
            reload_left: 0.0,
            since_used: COOLDOWNS,
            player: (0.0, 0.0),
            heading: 0.0,
            distance: 420.0,
            jammers: 0,
            kill_count: 0,
            last_shot: -1.0,
            last_crit: false,
            paused: false,
            inventory: false,
            menu: 0,
            slot: 0,
            hits: Vec::new(),
            kills: Vec::new(),
            demo: true,
            seed: 0x9E37_79B9_7F4A_7C15,
        }
    }

    fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }

    /// The world stands still while a menu is open.
    fn frozen(&self) -> bool {
        self.paused || self.inventory
    }

    /// One fixed step of `dt` seconds.
    pub fn tick(&mut self, dt: f64) {
        if self.frozen() {
            return;
        }
        self.time += dt;
        // the player walks a slow loop and looks the way they walk
        let (x0, y0) = self.player;
        self.player = ((self.time * 0.21).cos() * 0.55, (self.time * 0.29).sin() * 0.55);
        let (dx, dy) = (self.player.0 - x0, self.player.1 - y0);
        if dx != 0.0 || dy != 0.0 {
            self.heading = dx.atan2(-dy).to_degrees().rem_euclid(360.0);
        }
        self.distance = (self.distance - dt * 1.5).max(12.0);
        for t in &mut self.since_used {
            *t += dt;
        }
        if self.reload_left > 0.0 {
            self.reload_left -= dt;
            if self.reload_left <= 0.0 {
                let n = (MAG - self.clip).min(self.reserve);
                (self.clip, self.reserve, self.reload_left) = (self.clip + n, self.reserve - n, 0.0);
            }
        }
        // the shield charges after a pause in damage, health heals slowly
        self.since_damage += dt;
        if self.since_damage > SHIELD_WAIT {
            self.shield = (self.shield + dt * 20.0).min(100.0);
        }
        self.health = (self.health + dt * 1.5).min(100.0);
        if self.demo {
            if self.random() < dt * 0.7 {
                let amount = 8.0 + self.random() * 22.0;
                self.damage(amount);
            }
            if self.random() < dt * 2.0 {
                self.fire();
            }
            if self.reserve == 0 {
                self.reserve = 120;
            }
        }
    }

    /// The shield takes damage first, then health.
    pub fn damage(&mut self, amount: f64) {
        let to_shield = amount.min(self.shield);
        self.shield -= to_shield;
        self.health = (self.health - (amount - to_shield)).max(1.0);
        self.since_damage = 0.0;
    }

    pub fn fire(&mut self) {
        let crit = self.random() < 0.2;
        self.shoot(crit);
    }

    /// One shot: a damage number near the crosshair, and sometimes a kill.
    pub fn shoot(&mut self, crit: bool) {
        if self.frozen() || self.reload_left > 0.0 {
            return;
        }
        if self.clip == 0 {
            self.reload();
            return;
        }
        self.clip -= 1;
        let (x, y) = (0.5 + (self.random() - 0.5) * 0.22, 0.45 + (self.random() - 0.5) * 0.14);
        let amount = (14.0 + self.random() * 22.0) as u32 * if crit { 3 } else { 1 };
        self.hits.push(Hit { x: x as f32, y: y as f32, amount, crit });
        (self.last_shot, self.last_crit) = (self.time, crit);
        if self.random() < if crit { 0.5 } else { 0.12 } {
            self.kill(crit);
        }
        if self.clip == 0 {
            self.reload();
        }
    }

    pub fn kill(&mut self, crit: bool) {
        let victim = VICTIMS[(self.random() * VICTIMS.len() as f64) as usize % VICTIMS.len()];
        self.kills.push(Kill { victim, crit, score: if crit { 150 } else { 100 } });
        self.kill_count += 1;
        self.jammers = (self.kill_count / 3).min(3);
    }

    fn reload(&mut self) {
        if self.reload_left <= 0.0 && self.clip < MAG && self.reserve > 0 {
            self.reload_left = RELOAD;
        }
    }

    fn use_ability(&mut self, i: usize) {
        if !self.frozen() && self.since_used[i] >= COOLDOWNS[i] {
            self.since_used[i] = 0.0;
        }
    }

    /// A key went down (`repeat`: the system repeats a held key). False:
    /// quit. A held key repeats only where that helps (moving in the
    /// menus, firing): Escape, Tab, I and Enter open, close or choose once
    /// per press. Else a held Escape would pause and resume many times a
    /// second, and the game would look as if it did not take the key.
    pub fn key(&mut self, key: &Key, repeat: bool) -> bool {
        let toggles = matches!(key, Key::Escape | Key::Tab | Key::Enter | Key::Char('i' | 'q' | 'e' | 'r')) || (self.paused && *key == Key::Space);
        if repeat && toggles {
            return true;
        }
        if self.paused {
            match key {
                Key::Escape => self.paused = false,
                Key::Up => self.menu = (self.menu + MENU.len() - 1) % MENU.len(),
                Key::Down | Key::Tab => self.menu = (self.menu + 1) % MENU.len(),
                Key::Enter | Key::Space => return self.menu_action(MENU[self.menu]),
                _ => {}
            }
        } else if self.inventory {
            let (n, c) = (SLOTS, COLUMNS);
            match key {
                Key::Escape | Key::Tab | Key::Char('i') => self.inventory = false,
                Key::Left => self.slot = (self.slot + n - 1) % n,
                Key::Right => self.slot = (self.slot + 1) % n,
                Key::Up => self.slot = (self.slot + n - c) % n,
                Key::Down => self.slot = (self.slot + c) % n,
                _ => {}
            }
        } else {
            match key {
                Key::Escape => (self.paused, self.menu) = (true, 0),
                Key::Tab | Key::Char('i') => self.inventory = true,
                Key::Char('q') => self.use_ability(0),
                Key::Char('e') => self.use_ability(1),
                Key::Char('r') => self.use_ability(2),
                Key::Space => self.fire(),
                _ => {}
            }
        }
        true
    }

    /// An entry of the pause menu was chosen. False: quit.
    pub fn menu_action(&mut self, name: &str) -> bool {
        match name {
            "resume" => self.paused = false,
            "inventory" => (self.paused, self.inventory) = (false, true),
            "restart" => *self = Game { demo: self.demo, ..Game::new() },
            "quit" => return false,
            _ => {}
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_key_toggles_once() {
        let mut game = Game::new();
        assert!(game.key(&Key::Escape, false));
        for _ in 0..7 {
            game.key(&Key::Escape, true);
        }
        assert!(game.paused);
        // moving in the menu repeats
        for _ in 0..3 {
            game.key(&Key::Down, true);
        }
        assert_eq!(game.menu, 3);
        game.key(&Key::Escape, false);
        game.key(&Key::Tab, false);
        game.key(&Key::Tab, true);
        assert!(!game.paused && game.inventory);
    }
}
