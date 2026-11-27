//! The HUD: the `Ui`, the nodes the game writes to, and the copy of the
//! game's state into them. Only values that changed are set, so a HUD that
//! does not change costs no style or layout work.

use crate::game::{COOLDOWNS, Game, MAG, MENU, SLOTS, item_at};
use crate::{Error, dial};
use renderfi::{NodeId, Ui};

const MARKUP: &str = include_str!("hud.rfml");
const STYLE: &str = include_str!("hud.css");

/// Seconds a damage number stays (its CSS animation is a little shorter).
const DAMAGE_LIFE: f64 = 1.05;
/// Seconds a kill feed entry stays, and the length of its exit animation.
const FEED_LIFE: f64 = 4.0;
const FEED_EXIT: f64 = 0.35;
const FEED_MAX: usize = 5;
/// Health below this shows the warning look.
const LOW_HEALTH: u32 = 30;
/// Ammo at or below this shows the warning look.
const LOW_AMMO: u32 = 8;

/// What the HUD shows now, to change only what changed.
#[derive(Default, PartialEq, Clone)]
struct Shown {
    health: u32,
    shield: u32,
    clip: u32,
    reserve: u32,
    reloading: bool,
    /// Dial progress in steps of 1/400, and the tenths of seconds left.
    dials: [(u32, u32); 3],
    /// Compass heading in tenths of a degree.
    heading: i32,
    /// The player on the minimap, in tenths of a percent.
    player: (i32, i32),
    distance: u32,
    jammers: u32,
    paused: bool,
    inventory: bool,
    menu: usize,
    slot: usize,
    /// The crosshair: spread after a shot, the hit marker, a critical hit.
    firing: bool,
    hit: bool,
    crit: bool,
}

/// True when the part of the state that `part` picks changed.
fn changed<T: PartialEq>(old: &Option<Shown>, new: &Shown, part: impl Fn(&Shown) -> T) -> bool {
    old.as_ref().is_none_or(|o| part(o) != part(new))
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
    clip: NodeId,
    reserve: NodeId,
    pips: Vec<NodeId>,
    abilities: [NodeId; 3],
    dials: [NodeId; 3],
    compass: NodeId,
    heading: NodeId,
    player: NodeId,
    coords: NodeId,
    distance: NodeId,
    jammers: NodeId,
    jammers_count: NodeId,
    crosshair: NodeId,
    feed: NodeId,
    damage_layer: NodeId,
    pause: NodeId,
    menu: Vec<NodeId>,
    inventory: NodeId,
    slots: Vec<NodeId>,
    tooltip: NodeId,
    tip: [NodeId; 3],
    /// The tooltip's place, to move it only when it changed.
    tip_at: (i32, i32),
    /// Damage numbers on screen and when they go.
    damage: Vec<(NodeId, f64)>,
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
        let pips = (0..MAG).map(|_| child(&mut ui, pips_box, "box", "pip-ammo")).collect::<Result<Vec<_>, _>>()?;
        let marks = find(&ui, "compass-marks")?;
        compass_marks(&mut ui, marks)?;
        let slots_box = find(&ui, "slots")?;
        let slots = (0..SLOTS).map(|i| slot(&mut ui, slots_box, i)).collect::<Result<Vec<_>, _>>()?;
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
            clip: find(&ui, "ammo-clip")?,
            reserve: find(&ui, "ammo-reserve")?,
            pips,
            abilities: [find(&ui, "ability-q")?, find(&ui, "ability-e")?, find(&ui, "ability-r")?],
            dials: [find(&ui, "dial-q")?, find(&ui, "dial-e")?, find(&ui, "dial-r")?],
            compass: marks,
            heading: find(&ui, "compass-heading")?,
            player: find(&ui, "map-player")?,
            coords: find(&ui, "map-coords")?,
            distance: find(&ui, "goal-distance")?,
            jammers: find(&ui, "goal-jammers")?,
            jammers_count: find(&ui, "goal-jammers-count")?,
            crosshair: find(&ui, "crosshair")?,
            feed: find(&ui, "feed")?,
            damage_layer: find(&ui, "damage-layer")?,
            pause: find(&ui, "pause")?,
            menu: MENU.iter().map(|id| find(&ui, &format!("menu-{id}"))).collect::<Result<_, _>>()?,
            inventory: find(&ui, "inventory")?,
            slots,
            tooltip: find(&ui, "tooltip")?,
            tip: [find(&ui, "tip-name")?, find(&ui, "tip-rarity")?, find(&ui, "tip-text")?],
            tip_at: (i32::MIN, 0),
            damage: Vec::new(),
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

    /// The menu entry or inventory slot of a node the pointer is on.
    pub fn menu_index(&self, node: NodeId) -> Option<usize> {
        self.menu.iter().position(|&n| n == node)
    }
    pub fn slot_index(&self, node: NodeId) -> Option<usize> {
        self.slots.iter().position(|&n| n == node)
    }

    /// Copy the game's state into the HUD.
    pub fn update(&mut self, game: &mut Game) -> Result<(), Error> {
        let now = self.ui.now();
        let since_shot = game.time - game.last_shot;
        let s = Shown {
            health: game.health.ceil() as u32,
            shield: game.shield.ceil() as u32,
            clip: game.clip,
            reserve: game.reserve,
            reloading: game.reload_left > 0.0,
            dials: std::array::from_fn(|i| {
                let left = (COOLDOWNS[i] - game.since_used[i]).max(0.0);
                (((1.0 - left / COOLDOWNS[i]) * 400.0) as u32, (left * 10.0).ceil() as u32)
            }),
            heading: (game.heading * 10.0) as i32,
            player: ((game.player.0 * 1000.0) as i32, (game.player.1 * 1000.0) as i32),
            distance: game.distance.round() as u32,
            jammers: game.jammers,
            paused: game.paused,
            inventory: game.inventory,
            menu: game.menu,
            slot: game.slot,
            firing: since_shot < 0.06,
            hit: since_shot < 0.14,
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
        if changed(&old, &s, |s| (s.clip, s.reserve, s.reloading)) {
            ui.set(self.clip, "text", s.clip.to_string())?;
            ui.set(self.reserve, "text", s.reserve.to_string())?;
            for (i, &pip) in self.pips.iter().enumerate() {
                ui.set_class(pip, "spent", i as u32 >= s.clip)?;
            }
            ui.set_class(self.ammo, "low", s.clip <= LOW_AMMO)?;
            ui.set_class(self.ammo, "reloading", s.reloading)?;
        }
        for (i, &(progress, tenths)) in s.dials.iter().enumerate() {
            if changed(&old, &s, |s| s.dials[i]) {
                ui.set(self.dials[i], "progress", progress as f64 / 400.0)?;
                ui.set(self.dials[i], "seconds", tenths as f64 / 10.0)?;
                ui.set_class(self.abilities[i], "ready", progress >= 400)?;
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
            let (x, y) = (50.0 + s.player.0 as f64 / 25.0, 50.0 + s.player.1 as f64 / 25.0);
            ui.set_style(self.player, &format!("left: {x:.1}%; top: {y:.1}%"))?;
            ui.set(self.coords, "text", format!("X {:03}  Y {:03}", (x * 10.0) as i32, (y * 10.0) as i32))?;
        }
        if changed(&old, &s, |s| (s.distance, s.jammers)) {
            ui.set(self.distance, "text", format!("{} m", s.distance))?;
            ui.set(self.jammers_count, "text", format!("{} / 3", s.jammers))?;
            ui.set_class(self.jammers, "progress", s.jammers > 0)?;
            ui.set_class(self.jammers, "done", s.jammers >= 3)?;
        }
        if changed(&old, &s, |s| (s.firing, s.hit, s.crit)) {
            ui.set_class(self.crosshair, "firing", s.firing)?;
            ui.set_class(self.crosshair, "hit", s.hit)?;
            ui.set_class(self.crosshair, "crit", s.crit)?;
        }
        if changed(&old, &s, |s| (s.paused, s.menu)) {
            ui.set_class(self.pause, "hidden", !s.paused)?;
            for (i, &item) in self.menu.iter().enumerate() {
                ui.set_class(item, "focused", i == s.menu)?;
            }
        }
        if changed(&old, &s, |s| (s.inventory, s.slot)) {
            ui.set_class(self.inventory, "hidden", !s.inventory)?;
            for (i, &n) in self.slots.iter().enumerate() {
                ui.set_class(n, "selected", i == s.slot)?;
            }
            let item = item_at(s.slot);
            ui.set_class(self.tooltip, "empty", item.name.is_empty())?;
            for rarity in RARITIES {
                ui.set_class(self.tooltip, rarity, rarity == item.rarity)?;
            }
            ui.set(self.tip[0], "text", item.name)?;
            ui.set(self.tip[1], "text", item.rarity)?;
            ui.set(self.tip[2], "text", item.text)?;
        }
        if s.inventory {
            self.place_tooltip(s.slot)?;
        }
        self.shown = Some(s);
        self.add_damage(game, now)?;
        self.add_kills(game, now)?;
        self.expire(now)
    }

    /// Put the tooltip beside the selected slot: on its right, or on its
    /// left when there is no room. It follows the slot while the
    /// inventory opens.
    fn place_tooltip(&mut self, slot: usize) -> Result<(), Error> {
        let (Some(r), Some(tip)) = (self.ui.screen_rect(self.slots[slot]), self.ui.screen_rect(self.tooltip)) else {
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
    /// under the number itself.
    fn add_damage(&mut self, game: &mut Game, now: f64) -> Result<(), Error> {
        let (w, h) = self.viewport;
        for hit in game.hits.drain(..) {
            let n = child(&mut self.ui, self.damage_layer, "box", if hit.crit { "damage crit" } else { "damage" })?;
            self.ui.set_style(n, &format!("left: {}; top: {}", hit.x * w, hit.y * h))?;
            for class in ["shade", "value"] {
                text(&mut self.ui, n, class, &hit.amount.to_string())?;
            }
            self.damage.push((n, now + DAMAGE_LIFE));
        }
        Ok(())
    }

    /// New kill feed entries, at the bottom of the feed.
    fn add_kills(&mut self, game: &mut Game, now: f64) -> Result<(), Error> {
        for kill in game.kills.drain(..) {
            let n = child(&mut self.ui, self.feed, "box", if kill.crit { "feed-entry crit" } else { "feed-entry" })?;
            text(&mut self.ui, n, "feed-who", "You")?;
            text(&mut self.ui, n, "feed-how", if kill.crit { "Headshot" } else { "VX-9" })?;
            text(&mut self.ui, n, "feed-whom", kill.victim)?;
            text(&mut self.ui, n, "feed-score", &format!("+{}", kill.score))?;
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

    /// Damage numbers and feed entries whose time is over go.
    fn expire(&mut self, now: f64) -> Result<(), Error> {
        for &(n, end) in &self.damage {
            if end <= now {
                self.ui.destroy(n)?;
            }
        }
        self.damage.retain(|&(_, end)| end > now);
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

/// One inventory slot: its short code, its count and its rarity.
fn slot(ui: &mut Ui, parent: NodeId, i: usize) -> Result<NodeId, Error> {
    let item = item_at(i);
    let class = if item.name.is_empty() { "slot".to_string() } else { format!("slot item-slot {}", item.rarity) };
    let n = child(ui, parent, "box", &class)?;
    ui.set(n, "on-click", "slot")?;
    ui.set(n, "on-hover", "slot")?;
    if !item.name.is_empty() {
        text(ui, n, "slot-code", item.code)?;
        if item.count > 1 {
            text(ui, n, "slot-count", &item.count.to_string())?;
        }
    }
    Ok(n)
}
