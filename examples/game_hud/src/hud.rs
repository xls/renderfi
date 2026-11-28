//! The HUD: the `Ui`, the nodes the game writes to, and the copy of the
//! game's state into them. Only values that changed are set, so a HUD that
//! does not change costs no style or layout work. Values that change all
//! the time (bars, dots, the crosshair) are rounded first, so small moves
//! that would not show do not count as changes.

use crate::game::{ARENA, COMBO_TIME, COOLDOWNS, Game, Item, Kind, Mode, Note, OVER_MENU, OVERDRIVE, PAUSE_MENU, SLOTS, WEAPONS};
use crate::{Error, dial};
use renderfi::{NodeId, Ui};

const MARKUP: &str = include_str!("hud.rfml");
const STYLE: &str = include_str!("hud.css");

/// Seconds a damage number stays (its CSS animation is a little shorter).
const DAMAGE_LIFE: f64 = 1.05;
/// Seconds a wave banner stays.
const BANNER_LIFE: f64 = 2.3;
/// Seconds a kill feed entry stays, and the length of its exit animation.
const FEED_LIFE: f64 = 4.0;
const FEED_EXIT: f64 = 0.35;
const FEED_MAX: usize = 5;
/// At most this many damage numbers at once (the oldest go first).
const DAMAGE_MAX: usize = 24;
/// Dots on the minimap: one for each enemy, up to this many.
const DOTS: usize = 48;
/// The most rounds in any magazine: one pip each.
const PIPS: usize = 30;
/// Health below this shows the warning look.
const LOW_HEALTH: u32 = 30;
/// Seconds the "denied" shake of an ability lasts, and the key help shows.
const DENIED: f64 = 0.3;
const HELP: f64 = 10.0;

/// What the HUD shows now, to change only what changed.
#[derive(Default, PartialEq, Clone)]
struct Shown {
    health: u32,
    shield: u32,
    weapon: usize,
    clip: u32,
    reserve: u32,
    /// Reload progress in percent; `None` when not reloading.
    reload: Option<u32>,
    /// Dial progress in steps of 1/400, tenths of seconds left, the part
    /// of the ability's effect left (1/100), denied.
    dials: [(u32, u32, u32, bool); 3],
    /// Compass heading in tenths of a degree.
    heading: i32,
    /// The player and the enemies on the minimap, in tenths of a percent.
    player: (i32, i32),
    dots: Vec<(i32, i32, bool)>,
    wave: u32,
    wave_break: bool,
    enemies_left: usize,
    score: u32,
    best: u32,
    combo: (u32, u32),
    help: bool,
    mode: Option<Mode>,
    menu: usize,
    slot: usize,
    items: u32,
    /// The crosshair: where, spread after a shot, the hit marker, a
    /// critical hit.
    aim: (i32, i32),
    firing: bool,
    hit: bool,
    crit: bool,
}

/// True when the part of the state that `part` picks changed.
fn changed<T: PartialEq>(old: &Option<Shown>, new: &Shown, part: impl Fn(&Shown) -> T) -> bool {
    old.as_ref().is_none_or(|o| part(o) != part(new))
}

/// One inventory slot: its box, its code and its count.
struct Slot {
    node: NodeId,
    code: NodeId,
    count: NodeId,
}

pub struct Hud {
    pub ui: Ui,
    root: NodeId,
    health_text: NodeId,
    health_fill: NodeId,
    health_chip: NodeId,
    shield_fill: NodeId,
    shield_chip: NodeId,
    vitals: NodeId,
    vignette: NodeId,
    ammo: NodeId,
    weapon: NodeId,
    clip: NodeId,
    reserve: NodeId,
    reload_fill: NodeId,
    pips: Vec<NodeId>,
    abilities: [NodeId; 3],
    pub dials: [NodeId; 3],
    compass: NodeId,
    heading: NodeId,
    player: NodeId,
    dots: Vec<NodeId>,
    coords: NodeId,
    wave_title: NodeId,
    pub score: NodeId,
    combo: NodeId,
    combo_text: NodeId,
    combo_fill: NodeId,
    enemies_left: NodeId,
    best: NodeId,
    help: NodeId,
    banners: NodeId,
    crosshair: NodeId,
    feed: NodeId,
    damage_layer: NodeId,
    pause: NodeId,
    menu: Vec<NodeId>,
    over: NodeId,
    over_menu: Vec<NodeId>,
    over_values: [NodeId; 3],
    inventory: NodeId,
    inv_meta: NodeId,
    slots: Vec<Slot>,
    tooltip: NodeId,
    tip: [NodeId; 4],
    /// The tooltip's place, to move it only when it changed.
    tip_at: (i32, i32),
    /// Damage numbers and wave banners on screen, and when they go.
    transient: Vec<(NodeId, f64)>,
    /// Kill feed entries: the node and when its exit animation starts.
    entries: Vec<(NodeId, f64)>,
    shown: Option<Shown>,
    pub viewport: (f32, f32),
}

impl Hud {
    pub fn new() -> Result<Hud, Error> {
        let mut ui = Ui::new();
        dial::register(&mut ui)?;
        ui.create_target("scene", 1, 1);
        ui.set_stylesheet("hud", STYLE).map_err(|e| format!("hud.css: {e:?}"))?;
        let root = ui.load_markup(MARKUP).map_err(|e| format!("hud.rfml: {e:?}"))?;
        ui.set_root(root)?;
        let find = |ui: &Ui, id: &str| ui.find(id).ok_or_else(|| format!("no #{id} in hud.rfml"));
        // the parts that repeat are made here
        for bar in ["health-ticks", "shield-ticks"] {
            let ticks = find(&ui, bar)?;
            for _ in 0..9 {
                child(&mut ui, ticks, "box", "tick")?;
            }
        }
        let pips_box = find(&ui, "ammo-pips")?;
        let pips = (0..PIPS).map(|_| child(&mut ui, pips_box, "box", "pip-ammo")).collect::<Result<Vec<_>, _>>()?;
        let dots_box = find(&ui, "map-dots")?;
        let dots = (0..DOTS).map(|_| child(&mut ui, dots_box, "box", "map-enemy off")).collect::<Result<Vec<_>, _>>()?;
        let marks = find(&ui, "compass-marks")?;
        compass_marks(&mut ui, marks)?;
        let slots_box = find(&ui, "slots")?;
        let slots = (0..SLOTS).map(|_| slot(&mut ui, slots_box)).collect::<Result<Vec<_>, _>>()?;
        let ids = |ui: &Ui, prefix: &str, names: &[&str]| names.iter().map(|id| find(ui, &format!("{prefix}-{id}"))).collect::<Result<Vec<_>, _>>();
        Ok(Hud {
            root,
            health_text: find(&ui, "health-text")?,
            health_fill: find(&ui, "health-fill")?,
            health_chip: find(&ui, "health-chip")?,
            shield_fill: find(&ui, "shield-fill")?,
            shield_chip: find(&ui, "shield-chip")?,
            vitals: find(&ui, "vitals")?,
            vignette: find(&ui, "vignette")?,
            ammo: find(&ui, "ammo")?,
            weapon: find(&ui, "weapon-name")?,
            clip: find(&ui, "ammo-clip")?,
            reserve: find(&ui, "ammo-reserve")?,
            reload_fill: find(&ui, "reload-fill")?,
            pips,
            abilities: [find(&ui, "ability-q")?, find(&ui, "ability-e")?, find(&ui, "ability-space")?],
            dials: [find(&ui, "dial-q")?, find(&ui, "dial-e")?, find(&ui, "dial-space")?],
            compass: marks,
            heading: find(&ui, "compass-heading")?,
            player: find(&ui, "map-player")?,
            dots,
            coords: find(&ui, "map-coords")?,
            wave_title: find(&ui, "wave-title")?,
            score: find(&ui, "score")?,
            combo: find(&ui, "combo")?,
            combo_text: find(&ui, "combo-text")?,
            combo_fill: find(&ui, "combo-fill")?,
            enemies_left: find(&ui, "enemies-left")?,
            best: find(&ui, "best")?,
            help: find(&ui, "help")?,
            banners: find(&ui, "banner-layer")?,
            crosshair: find(&ui, "crosshair")?,
            feed: find(&ui, "feed")?,
            damage_layer: find(&ui, "damage-layer")?,
            pause: find(&ui, "pause")?,
            menu: ids(&ui, "menu", &PAUSE_MENU)?,
            over: find(&ui, "over")?,
            over_menu: ids(&ui, "over", &OVER_MENU)?,
            over_values: [find(&ui, "over-score")?, find(&ui, "over-wave")?, find(&ui, "over-best")?],
            inventory: find(&ui, "inventory")?,
            inv_meta: find(&ui, "inv-meta")?,
            slots,
            tooltip: find(&ui, "tooltip")?,
            tip: [find(&ui, "tip-name")?, find(&ui, "tip-rarity")?, find(&ui, "tip-text")?, find(&ui, "tip-use")?],
            tip_at: (i32::MIN, 0),
            transient: Vec::new(),
            entries: Vec::new(),
            shown: None,
            viewport: (0.0, 0.0),
            ui,
        })
    }

    /// Less motion: the stylesheet turns off its animations and transitions.
    pub fn set_reduced_motion(&mut self, on: bool) -> Result<(), Error> {
        Ok(self.ui.set_class(self.root, "calm", on)?)
    }

    /// The menu entry (of the pause menu or the game over screen) or
    /// inventory slot of a node the pointer is on.
    pub fn menu_index(&self, node: NodeId) -> Option<usize> {
        self.menu.iter().chain(&self.over_menu).position(|&n| n == node).map(|i| if i >= self.menu.len() { i - self.menu.len() } else { i })
    }
    pub fn slot_index(&self, node: NodeId) -> Option<usize> {
        self.slots.iter().position(|s| s.node == node)
    }

    /// The code shown in inventory slot `i`.
    #[cfg(test)]
    pub fn slot_code(&self, i: usize) -> String {
        self.ui.get(self.slots[i].code, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }

    /// Copy the game's state into the HUD.
    pub fn update(&mut self, game: &mut Game) -> Result<(), Error> {
        let now = self.ui.now();
        let w = &WEAPONS[game.weapon];
        let map = |p: crate::game::V| ((p.x / ARENA.x * 1000.0) as i32, (p.y / ARENA.y * 1000.0) as i32);
        let s = Shown {
            health: game.health.ceil() as u32,
            shield: game.shield.ceil() as u32,
            weapon: game.weapon,
            clip: game.clips[game.weapon],
            reserve: game.reserve,
            reload: (game.reload_left > 0.0).then(|| ((1.0 - game.reload_left / game.reload_time) * 50.0) as u32 * 2),
            dials: std::array::from_fn(|i| {
                let left = game.cooldown_left(i);
                let active = if i == 0 { (game.overdrive_left / OVERDRIVE * 100.0).ceil() as u32 } else { 0 };
                (((1.0 - left / COOLDOWNS[i]) * 400.0) as u32, (left * 10.0).ceil() as u32, active, game.time - game.denied[i] < DENIED)
            }),
            heading: (game.heading() * 10.0) as i32,
            player: map(game.pos),
            // ten steps per percent would move the dots each frame: two are enough
            dots: game.enemies.iter().take(DOTS).map(|e| (map(e.pos).0 / 5 * 5, map(e.pos).1 / 5 * 5, e.kind == Kind::Brute)).collect(),
            wave: game.wave,
            wave_break: game.wave_break > 0.0,
            enemies_left: game.enemies.len() + game.left_to_spawn() as usize,
            score: game.score,
            best: game.best.max(game.score),
            combo: (game.combo, if game.combo > 1 { (game.combo_left / COMBO_TIME * 50.0) as u32 * 2 } else { 0 }),
            help: game.time < HELP && game.wave <= 1 && game.mode == Mode::Play,
            mode: Some(game.mode),
            menu: game.menu,
            slot: game.slot,
            items: game.items_version,
            aim: (game.mouse.0.round() as i32, game.mouse.1.round() as i32),
            firing: game.time - game.last_shot < 0.06,
            hit: game.time - game.last_hit < 0.14,
            crit: game.last_crit,
        };
        let old = self.shown.take();
        let ui = &mut self.ui;
        if changed(&old, &s, |s| s.health) {
            ui.set_style(self.health_fill, &format!("width: {}%", s.health))?;
            ui.set_style(self.health_chip, &format!("width: {}%", s.health))?;
            ui.set(self.health_text, "text", s.health.to_string())?;
            ui.set_class(self.vitals, "low", s.health < LOW_HEALTH)?;
            ui.set_class(self.vignette, "on", s.health < LOW_HEALTH)?;
        }
        if changed(&old, &s, |s| s.shield) {
            ui.set_style(self.shield_fill, &format!("width: {}%", s.shield))?;
            ui.set_style(self.shield_chip, &format!("width: {}%", s.shield))?;
        }
        if changed(&old, &s, |s| (s.weapon, s.clip, s.reserve, s.reload.is_some())) {
            ui.set(self.weapon, "text", w.name)?;
            ui.set(self.clip, "text", s.clip.to_string())?;
            ui.set(self.reserve, "text", s.reserve.to_string())?;
            for (i, &pip) in self.pips.iter().enumerate() {
                ui.set_class(pip, "spent", i as u32 >= s.clip)?;
                ui.set_class(pip, "gone", i as u32 >= w.mag)?;
            }
            ui.set_class(self.ammo, "low", s.clip <= w.mag / 4)?;
            ui.set_class(self.ammo, "reloading", s.reload.is_some())?;
            ui.set_class(self.ammo, "empty", s.clip == 0 && s.reserve == 0)?;
        }
        if changed(&old, &s, |s| s.reload) {
            ui.set_style(self.reload_fill, &format!("width: {}%", s.reload.unwrap_or(0)))?;
        }
        for (i, &(progress, tenths, active, denied)) in s.dials.iter().enumerate() {
            if changed(&old, &s, |s| s.dials[i]) {
                ui.set(self.dials[i], "progress", progress as f64 / 400.0)?;
                ui.set(self.dials[i], "seconds", tenths as f64 / 10.0)?;
                ui.set(self.dials[i], "active", active as f64 / 100.0)?;
                ui.set_class(self.abilities[i], "ready", progress >= 400)?;
                ui.set_class(self.abilities[i], "active", active > 0)?;
                ui.set_class(self.abilities[i], "denied", denied)?;
            }
        }
        if changed(&old, &s, |s| s.heading) {
            // 48 marks over 720 degrees from -180: the heading's mark goes
            // under the needle
            let h = s.heading as f64 / 10.0;
            ui.set_style(self.compass, &format!("transform: translateX({:.3}%)", -(h + 180.0) / 720.0 * 100.0))?;
            ui.set(self.heading, "text", format!("{:03}", (h.round() as i32).rem_euclid(360)))?;
        }
        if changed(&old, &s, |s| s.player) {
            let (x, y) = (s.player.0 as f64 / 10.0, s.player.1 as f64 / 10.0);
            ui.set_style(self.player, &format!("left: {x:.1}%; top: {y:.1}%"))?;
            ui.set(self.coords, "text", format!("X {:03}  Y {:03}", (x * 10.0) as i32, (y * 10.0) as i32))?;
        }
        let old_dots = old.as_ref().map_or(&[][..], |o| &o.dots[..]);
        for (i, &dot) in self.dots.iter().enumerate() {
            let (was, now) = (old_dots.get(i), s.dots.get(i));
            if old.is_some() && was == now {
                continue;
            }
            ui.set_class(dot, "off", now.is_none())?;
            if let Some(&(x, y, big)) = now {
                ui.set_style(dot, &format!("left: {:.1}%; top: {:.1}%", x as f64 / 10.0, y as f64 / 10.0))?;
                ui.set_class(dot, "big", big)?;
            }
        }
        if changed(&old, &s, |s| (s.wave, s.wave_break)) {
            let title = match (s.wave, s.wave_break) {
                (0, _) => "Get ready".to_string(),
                (n, true) => format!("Wave {n} cleared"),
                (n, false) => format!("Wave {n}"),
            };
            ui.set(self.wave_title, "text", title)?;
        }
        if changed(&old, &s, |s| (s.score, s.best, s.enemies_left)) {
            ui.set(self.score, "text", s.score.to_string())?;
            ui.set(self.best, "text", s.best.to_string())?;
            ui.set(self.enemies_left, "text", s.enemies_left.to_string())?;
        }
        if changed(&old, &s, |s| s.combo) {
            ui.set(self.combo_text, "text", format!("x{}", s.combo.0))?;
            ui.set_class(self.combo, "on", s.combo.0 > 1)?;
            ui.set_style(self.combo_fill, &format!("width: {}%", s.combo.1))?;
        }
        if changed(&old, &s, |s| s.help) {
            ui.set_class(self.help, "gone", !s.help)?;
        }
        if changed(&old, &s, |s| (s.aim, s.firing, s.hit, s.crit)) {
            ui.set_style(self.crosshair, &format!("left: {}; top: {}", s.aim.0, s.aim.1))?;
            ui.set_class(self.crosshair, "firing", s.firing)?;
            ui.set_class(self.crosshair, "hit", s.hit)?;
            ui.set_class(self.crosshair, "crit", s.crit)?;
        }
        if changed(&old, &s, |s| (s.mode, s.menu)) {
            let (paused, over) = (s.mode == Some(Mode::Paused), s.mode == Some(Mode::Over));
            ui.set_class(self.pause, "hidden", !paused)?;
            ui.set_class(self.over, "hidden", !over)?;
            for (i, &item) in self.menu.iter().enumerate() {
                ui.set_class(item, "focused", paused && i == s.menu)?;
            }
            for (i, &item) in self.over_menu.iter().enumerate() {
                ui.set_class(item, "focused", over && i == s.menu)?;
            }
            if over {
                for (n, value) in self.over_values.iter().zip([game.score, game.wave, game.best]) {
                    ui.set(*n, "text", value.to_string())?;
                }
                ui.set_class(self.over, "new", game.score > 0 && game.score >= game.best)?;
            }
        }
        let inventory = s.mode == Some(Mode::Inventory);
        if changed(&old, &s, |s| (s.mode, s.slot, s.items, s.weapon)) {
            ui.set_class(self.inventory, "hidden", !inventory)?;
            // (a `:has()` rule would restyle the whole HUD at each new damage number)
            ui.set_class(self.root, "menu-open", matches!(s.mode, Some(Mode::Paused | Mode::Inventory | Mode::Over)))?;
            if inventory {
                self.slots(game)?;
            }
        }
        if inventory {
            self.place_tooltip(s.slot)?;
        }
        self.shown = Some(s);
        self.add_damage(game, now)?;
        self.add_notes(game, now)?;
        self.expire(now)
    }

    /// The slots of the inventory, its title and the tooltip of the
    /// selected slot.
    fn slots(&mut self, game: &Game) -> Result<(), Error> {
        let ui = &mut self.ui;
        for (i, slot) in self.slots.iter().enumerate() {
            let stack = game.items.get(i);
            let mut class = String::from("slot");
            if let Some(&(item, _)) = stack {
                class += " item-slot ";
                class += item.info().2;
                if item == Item::Weapon(game.weapon) {
                    class += " equipped";
                }
            }
            if i == game.slot {
                class += " selected";
            }
            ui.set(slot.node, "class", class)?;
            ui.set(slot.code, "text", stack.map_or("", |s| s.0.info().0))?;
            ui.set(slot.count, "text", stack.filter(|s| s.1 > 1).map_or(String::new(), |s| s.1.to_string()))?;
        }
        ui.set(self.inv_meta, "text", format!("In hand: {}", WEAPONS[game.weapon].name))?;
        let item = game.items.get(game.slot).map(|s| s.0);
        ui.set_class(self.tooltip, "empty", item.is_none())?;
        if let Some(item) = item {
            let (_, name, rarity, text) = item.info();
            for r in RARITIES {
                ui.set_class(self.tooltip, r, r == rarity)?;
            }
            let using = match item {
                Item::Weapon(w) if w == game.weapon => "In hand",
                Item::Weapon(_) => "Enter or click: take in hand",
                _ => "Enter or click: use",
            };
            for (n, value) in self.tip.iter().zip([name, rarity, text, using]) {
                ui.set(*n, "text", value)?;
            }
        }
        Ok(())
    }

    /// Put the tooltip beside the selected slot: on its right, or on its
    /// left when there is no room. It follows the slot while the
    /// inventory opens.
    fn place_tooltip(&mut self, slot: usize) -> Result<(), Error> {
        let (Some(r), Some(tip)) = (self.ui.screen_rect(self.slots[slot].node), self.ui.screen_rect(self.tooltip)) else {
            return Ok(());
        };
        let gap = r.width * 0.15;
        let x = if r.x + r.width + gap + tip.width < self.viewport.0 { r.x + r.width + gap } else { r.x - gap - tip.width };
        let at = (x.round() as i32, r.y.round() as i32);
        if at != self.tip_at {
            self.tip_at = at;
            self.ui.set_style(self.tooltip, &format!("left: {}; top: {}", at.0, at.1))?;
        }
        Ok(())
    }

    /// New damage numbers: a box at the hit with a dark copy of the number
    /// under the number itself. Too many at once: the oldest go.
    fn add_damage(&mut self, game: &mut Game, now: f64) -> Result<(), Error> {
        for hit in std::mem::take(&mut game.hits) {
            let p = game_screen(game, hit.pos);
            let n = child(&mut self.ui, self.damage_layer, "box", if hit.crit { "damage crit" } else { "damage" })?;
            self.ui.set_style(n, &format!("left: {}; top: {}", p.0.round(), p.1.round()))?;
            for class in ["shade", "value"] {
                text(&mut self.ui, n, class, &hit.amount.to_string())?;
            }
            self.transient.push((n, now + DAMAGE_LIFE));
        }
        let numbers = self.transient.len();
        if numbers > DAMAGE_MAX {
            for e in &mut self.transient[..numbers - DAMAGE_MAX] {
                e.1 = e.1.min(now);
            }
        }
        Ok(())
    }

    /// New lines of the kill feed (kills and pickups, at the bottom of the
    /// feed), and a banner when a wave starts.
    fn add_notes(&mut self, game: &mut Game, now: f64) -> Result<(), Error> {
        for note in game.notes.drain(..) {
            let (class, how, whom, score) = match note {
                Note::Wave(n) => {
                    let b = child(&mut self.ui, self.banners, "box", "banner")?;
                    text(&mut self.ui, b, "banner-eyebrow", if n == 1 { "Here they come" } else { "Incoming" })?;
                    text(&mut self.ui, b, "banner-title", &format!("Wave {n}"))?;
                    self.transient.push((b, now + BANNER_LIFE));
                    continue;
                }
                Note::Kill { victim, weapon, score, crit } => (if crit { "feed-entry crit" } else { "feed-entry" }, if crit { "Crit" } else { weapon }, victim.to_string(), format!("+{score}")),
                Note::Picked(name) => ("feed-entry loot", "Picked up", name.to_string(), String::new()),
                Note::Ammo(n) => ("feed-entry loot", "Picked up", format!("{n} rounds"), String::new()),
            };
            let n = child(&mut self.ui, self.feed, "box", class)?;
            text(&mut self.ui, n, "feed-who", "You")?;
            text(&mut self.ui, n, "feed-how", how)?;
            text(&mut self.ui, n, "feed-whom", &whom)?;
            if !score.is_empty() {
                text(&mut self.ui, n, "feed-score", &score)?;
            }
            self.entries.push((n, now + FEED_LIFE));
            // too many: the oldest that is not leaving yet leaves now
            if self.entries.iter().filter(|e| e.1 > now).count() > FEED_MAX
                && let Some(e) = self.entries.iter_mut().find(|e| e.1 > now)
            {
                e.1 = now;
            }
        }
        Ok(())
    }

    /// Damage numbers, banners and feed entries whose time is over go.
    fn expire(&mut self, now: f64) -> Result<(), Error> {
        for &(n, end) in &self.transient {
            if end <= now {
                self.ui.destroy(n)?;
            }
        }
        self.transient.retain(|&(_, end)| end > now);
        for &(n, exit) in &self.entries {
            if exit + FEED_EXIT <= now {
                self.ui.destroy(n)?;
            } else if exit <= now {
                self.ui.set_class(n, "out", true)?;
            }
        }
        self.entries.retain(|&(_, exit)| exit + FEED_EXIT > now);
        Ok(())
    }
}

/// A point of the world on the screen.
fn game_screen(game: &Game, p: crate::game::V) -> (f32, f32) {
    let s = game.to_screen(p);
    (s.x, s.y)
}

const RARITIES: [&str; 5] = ["common", "uncommon", "rare", "epic", "legendary"];

/// A new node of type `ty` with the classes `class`.
fn child(ui: &mut Ui, parent: NodeId, ty: &str, class: &str) -> Result<NodeId, Error> {
    let n = ui.add(Some(parent), ty, "")?;
    ui.set(n, "class", class.to_string())?;
    Ok(n)
}

/// A text node with a class and its text.
fn text(ui: &mut Ui, parent: NodeId, class: &str, s: &str) -> Result<NodeId, Error> {
    let n = child(ui, parent, "text", class)?;
    ui.set(n, "text", s.to_string())?;
    Ok(n)
}

/// The compass marks: one each 15 degrees from -180 to 525, so any
/// heading has 180 degrees of marks on both sides.
fn compass_marks(ui: &mut Ui, row: NodeId) -> Result<(), Error> {
    const NAMES: [&str; 8] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
    for i in 0..48 {
        let deg = (i * 15 - 180i32).rem_euclid(360);
        let (class, label) = match deg % 45 {
            0 if deg % 90 == 0 => (if deg == 0 { "mark cardinal north" } else { "mark cardinal" }, NAMES[deg as usize / 45].to_string()),
            0 => ("mark half", NAMES[deg as usize / 45].to_string()),
            _ => ("mark", deg.to_string()),
        };
        let mark = child(ui, row, "box", class)?;
        text(ui, mark, "mark-label", &label)?;
    }
    Ok(())
}

/// One inventory slot: its short code and its count (the game fills them).
fn slot(ui: &mut Ui, parent: NodeId) -> Result<Slot, Error> {
    let node = child(ui, parent, "box", "slot")?;
    ui.set(node, "on-click", "slot")?;
    ui.set(node, "on-hover", "slot")?;
    Ok(Slot { node, code: text(ui, node, "slot-code", "")?, count: text(ui, node, "slot-count", "")? })
}
