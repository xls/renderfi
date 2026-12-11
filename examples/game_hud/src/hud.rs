//! The HUD: the `Ui`, the nodes the game writes to, and the copy of the
//! game's state into them. Only values that changed are set, so a HUD that
//! does not change costs no style or layout work. Values that change all
//! the time (bars, map marks, the crosshair) are rounded first, so small
//! moves that would not show do not count as changes.

use crate::game::{ARENA, COMBO_TIME, COOLDOWNS, Game, Item, Layer, Loot, METER_MAX, METER_START, Mode, Note, OVER_MENU, PAUSE_MENU, SLOTS, V, WEAPONS, key_of, xp_for};
use crate::{Error, dial};
use renderfi::{NodeId, Ui};

const MARKUP: &str = include_str!("hud.rfml");
const STYLE: &str = include_str!("hud.css");

/// Seconds a damage number stays (its CSS animation is a little shorter).
const DAMAGE_LIFE: f64 = 1.05;
/// Seconds a wave banner and a level notice stay.
const BANNER_LIFE: f64 = 2.3;
const NOTICE_LIFE: f64 = 3.3;
/// Seconds a new weapon's card stays lit.
const FRESH: f64 = 1.5;
/// Seconds a kill feed entry stays, and the length of its exit animation.
const FEED_LIFE: f64 = 4.0;
const FEED_EXIT: f64 = 0.35;
const FEED_MAX: usize = 5;
/// At most this many damage numbers at once (the oldest go first).
const DAMAGE_MAX: usize = 24;
/// Marks on the minimap: enemies, pickups and mines, up to this many each.
const DOTS: usize = 48;
const PICKUP_MARKS: usize = 16;
const MINE_MARKS: usize = 6;
/// Health below this shows the warning look.
const LOW_HEALTH: u32 = 30;
/// Seconds the "denied" shake of an ability lasts, and the key help shows.
const DENIED: f64 = 0.3;
const HELP: f64 = 10.0;

/// What one weapon card shows: whether the player has it, the rounds in
/// its magazine, and for the weapon in hand the reserve and the bar.
#[derive(Default, PartialEq, Clone, Copy)]
struct CardShown {
    owned: bool,
    active: bool,
    fresh: bool,
    clip: u32,
    reserve: u32,
    /// The bar in percent (the magazine, or the reload while reloading).
    bar: u32,
    reloading: bool,
}

/// What the HUD shows now, to change only what changed.
#[derive(Default, PartialEq, Clone)]
struct Shown {
    health: u32,
    /// Health in percent of the most (the tuning can change the most).
    health_pct: u32,
    shield: u32,
    cards: [CardShown; WEAPONS.len()],
    /// Dial progress in steps of 1/400, tenths of seconds left (or the
    /// meter), the part of the ability's effect left (1/100), denied,
    /// ready.
    dials: [(u32, u32, u32, bool, bool); 3],
    /// Compass heading in tenths of a degree.
    heading: i32,
    /// The player on the minimap, in tenths of a percent.
    player: (i32, i32),
    wave: u32,
    wave_break: bool,
    level: u32,
    /// The way to the next level in steps of 2 percent.
    xp: u32,
    enemies_left: usize,
    score: u32,
    best: u32,
    combo: (u32, u32),
    /// The chain of core bursts (0: none).
    chain: u32,
    help: bool,
    muted: bool,
    volumes: (u8, u8),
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

/// One weapon card: its box and the texts and bar in it.
struct Card {
    node: NodeId,
    count: NodeId,
    reserve: NodeId,
    fill: NodeId,
    state: NodeId,
}

/// A pool of marks on the minimap: the nodes, made once, and what each
/// shows (its place in steps of half a percent and its kind; kind 0 is
/// hidden). A frame changes only the marks whose place or kind changed.
struct Marks {
    nodes: Vec<NodeId>,
    shown: Vec<(i32, i32, u8)>,
}

impl Marks {
    fn new(ui: &mut Ui, parent: NodeId, n: usize, class: &str) -> Result<Marks, Error> {
        let nodes = (0..n).map(|_| child(ui, parent, "box", class)).collect::<Result<Vec<_>, _>>()?;
        Ok(Marks { nodes, shown: vec![(0, 0, u8::MAX); n] })
    }

    /// Show mark `i` at `p` (in the world) with kind `kind` (0: hidden);
    /// `classes` gives the classes of each kind.
    fn set(&mut self, ui: &mut Ui, i: usize, p: V, kind: u8, classes: &[&'static str]) -> Result<(), Error> {
        // ten steps per percent would move the marks each frame: two are enough
        let at = if kind == 0 { (0, 0) } else { ((p.x / ARENA.x * 200.0) as i32, (p.y / ARENA.y * 200.0) as i32) };
        let now = (at.0, at.1, kind);
        if self.shown[i] == now {
            return Ok(());
        }
        let was = self.shown[i];
        self.shown[i] = now;
        let n = self.nodes[i];
        if was.2 != kind {
            ui.set(n, "class", classes[kind as usize])?;
        }
        if kind != 0 && (was.0, was.1) != at {
            ui.set_style(n, &format!("left: {:.1}%; top: {:.1}%", at.0 as f64 / 2.0, at.1 as f64 / 2.0))?;
        }
        Ok(())
    }
}

const ENEMY_MARKS: [&str; 3] = ["map-enemy off", "map-enemy", "map-enemy big"];
const PICKUP_KINDS: [&str; 6] = ["map-mark off", "map-mark ammo", "map-mark medkit", "map-mark cell", "map-mark charge", "map-mark gun"];
const MINE_KINDS: [&str; 2] = ["map-mark off", "map-mark mine"];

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
    cards: Vec<Card>,
    /// When each weapon was unlocked, for the light on its card.
    unlocked_at: [f64; WEAPONS.len()],
    abilities: [NodeId; 3],
    pub dials: [NodeId; 3],
    compass: NodeId,
    heading: NodeId,
    player: NodeId,
    enemy_marks: Marks,
    pickup_marks: Marks,
    mine_marks: Marks,
    coords: NodeId,
    wave_title: NodeId,
    level: NodeId,
    xp_fill: NodeId,
    pub score: NodeId,
    combo: NodeId,
    combo_text: NodeId,
    combo_fill: NodeId,
    enemies_left: NodeId,
    best: NodeId,
    help: NodeId,
    chain: NodeId,
    chain_count: NodeId,
    /// The chain's number changed last frame: pop it now.
    bump: bool,
    pub sound: NodeId,
    /// The fill and the percent of the effects' and the music's volume.
    volume_nodes: [(NodeId, NodeId); 2],
    sound_text: NodeId,
    banners: NodeId,
    notices: NodeId,
    crosshair: NodeId,
    feed: NodeId,
    damage_layer: NodeId,
    pause: NodeId,
    title: NodeId,
    menu: Vec<NodeId>,
    over: NodeId,
    over_menu: Vec<NodeId>,
    over_values: [NodeId; 3],
    inventory: NodeId,
    /// The tuning panel, its rows (the row, its minus and plus buttons,
    /// its value), the values shown, and the knob and tuning shown.
    tuning: NodeId,
    rows: Vec<TuneRow>,
    /// The widgets: the tuning panel's number fields (feature `tuning`).
    #[cfg(feature = "tuning")]
    widgets: rf_widgets::Widgets,
    row_values: Vec<String>,
    tune_shown: (usize, u32),
    inv_meta: NodeId,
    slots: Vec<Slot>,
    tooltip: NodeId,
    tip: [NodeId; 4],
    /// The tooltip's place, to move it only when it changed.
    tip_at: (i32, i32),
    /// Damage numbers, wave banners and notices on screen, and when they go.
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
        // the tuning panel's number fields: rf-widgets' basic group only
        #[cfg(feature = "tuning")]
        rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo { style: true, dock: false, code_editor: false, data_grid: false })?;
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
        let cards_box = find(&ui, "cards")?;
        let cards = (0..WEAPONS.len()).map(|w| card(&mut ui, cards_box, w)).collect::<Result<Vec<_>, _>>()?;
        let pickup_marks = { let box_ = find(&ui, "map-pickups")?; Marks::new(&mut ui, box_, PICKUP_MARKS, PICKUP_KINDS[0])? };
        let mine_marks = { let box_ = find(&ui, "map-mines")?; Marks::new(&mut ui, box_, MINE_MARKS, MINE_KINDS[0])? };
        let enemy_marks = { let box_ = find(&ui, "map-dots")?; Marks::new(&mut ui, box_, DOTS, ENEMY_MARKS[0])? };
        let marks = find(&ui, "compass-marks")?;
        compass_marks(&mut ui, marks)?;
        let tune_box = find(&ui, "tune-list")?;
        let rows = tune_list(&mut ui, tune_box)?;
        #[cfg(feature = "tuning")]
        let widgets = rf_widgets::Widgets::new(&mut ui)?;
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
            cards,
            unlocked_at: [-10.0; WEAPONS.len()],
            abilities: [find(&ui, "ability-q")?, find(&ui, "ability-e")?, find(&ui, "ability-space")?],
            dials: [find(&ui, "dial-q")?, find(&ui, "dial-e")?, find(&ui, "dial-space")?],
            compass: marks,
            heading: find(&ui, "compass-heading")?,
            player: find(&ui, "map-player")?,
            enemy_marks,
            pickup_marks,
            mine_marks,
            coords: find(&ui, "map-coords")?,
            wave_title: find(&ui, "wave-title")?,
            level: find(&ui, "level")?,
            xp_fill: find(&ui, "xp-fill")?,
            score: find(&ui, "score")?,
            combo: find(&ui, "combo")?,
            combo_text: find(&ui, "combo-text")?,
            combo_fill: find(&ui, "combo-fill")?,
            enemies_left: find(&ui, "enemies-left")?,
            best: find(&ui, "best")?,
            help: find(&ui, "help")?,
            chain: find(&ui, "chain")?,
            chain_count: find(&ui, "chain-count")?,
            bump: false,
            sound: find(&ui, "sound")?,
            volume_nodes: [(find(&ui, "effects-fill")?, find(&ui, "effects-value")?), (find(&ui, "music-fill")?, find(&ui, "music-value")?)],
            sound_text: find(&ui, "sound-text")?,
            banners: find(&ui, "banner-layer")?,
            notices: find(&ui, "notice-layer")?,
            crosshair: find(&ui, "crosshair")?,
            feed: find(&ui, "feed")?,
            damage_layer: find(&ui, "damage-layer")?,
            pause: find(&ui, "pause")?,
            menu: ids(&ui, "menu", &PAUSE_MENU)?,
            over: find(&ui, "over")?,
            title: find(&ui, "title")?,
            over_menu: ids(&ui, "over", &OVER_MENU)?,
            over_values: [find(&ui, "over-score")?, find(&ui, "over-wave")?, find(&ui, "over-best")?],
            inventory: find(&ui, "inventory")?,
            tuning: find(&ui, "tuning")?,
            rows,
            #[cfg(feature = "tuning")]
            widgets,
            row_values: Vec::new(),
            tune_shown: (usize::MAX, u32::MAX),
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
    /// An input event: through the widgets first (the tuning panel's
    /// number fields), then the HUD's own nodes.
    pub fn input(&mut self, input: renderfi::Input) -> Vec<renderfi::Action> {
        #[cfg(feature = "tuning")]
        return self.widgets.input(&mut self.ui, input);
        #[cfg(not(feature = "tuning"))]
        self.ui.input(input)
    }

    /// The knob of a node of the tuning panel (a number field or a damage
    /// type's button).
    pub fn knob_of(&self, node: NodeId) -> Option<usize> {
        self.rows.iter().position(|r| r.input == node)
    }

    /// The value a number field of the tuning panel shows.
    #[cfg(feature = "tuning")]
    pub fn field_value(&self, node: NodeId) -> f64 {
        rf_widgets::number::value(&self.ui, node)
    }

    /// The line under the tuning panel's buttons: where the settings are.
    pub fn set_save_note(&mut self, note: &str) -> Result<(), Error> {
        if let Some(n) = self.ui.find("tune-file") {
            self.ui.set(n, "text", note.to_string())?;
        }
        Ok(())
    }

    /// A number of the tuning panel is being typed (its keys go to it).
    pub fn typing(&self) -> bool {
        self.rows.iter().any(|r| self.ui.has_class(r.input, "editing"))
    }

    /// The number field of knob `i` (for tests).
    #[cfg(all(test, feature = "tuning"))]
    pub fn knob_field(&self, i: usize) -> NodeId {
        self.rows[i].input
    }

    /// The tuning panel's values, the changed ones marked, and the
    /// selected row (kept in view). Only what changed is set.
    fn tune_rows(&mut self, game: &Game) -> Result<(), Error> {
        if self.tune_shown == (game.knob, game.tune_version) {
            return Ok(());
        }
        let defaults = crate::tune::Tune::default();
        if self.row_values.len() != self.rows.len() {
            self.row_values = vec![String::new(); self.rows.len()];
        }
        for (i, (k, r)) in game.knobs.iter().zip(&self.rows).enumerate() {
            let text = game.tune.show(k.target);
            if text != self.row_values[i] {
                // the field shows the value (no action goes out); a damage
                // type's button its name
                match r.label {
                    Some(label) => self.ui.set(label, "text", text.clone())?,
                    #[cfg(feature = "tuning")]
                    None => rf_widgets::number::set_value(&mut self.ui, r.input, game.tune.get(k.target) as f64)?,
                    #[cfg(not(feature = "tuning"))]
                    None => {}
                }
                self.ui.set_class(r.row, "changed", game.tune.get(k.target) != defaults.get(k.target))?;
                self.row_values[i] = text;
            }
        }
        if self.tune_shown.0 != game.knob {
            if let Some(r) = self.rows.get(self.tune_shown.0) {
                self.ui.set_class(r.row, "selected", false)?;
            }
            if let Some(r) = self.rows.get(game.knob) {
                self.ui.set_class(r.row, "selected", true)?;
                self.ui.scroll_into_view(r.row, renderfi::ScrollIntoView::default());
            }
        }
        self.tune_shown = (game.knob, game.tune_version);
        Ok(())
    }

    pub fn slot_index(&self, node: NodeId) -> Option<usize> {
        self.slots.iter().position(|s| s.node == node)
    }

    /// The code shown in inventory slot `i`.
    #[cfg(test)]
    pub fn slot_code(&self, i: usize) -> String {
        self.ui.get(self.slots[i].code, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }

    /// The classes of weapon card `w`, and of minimap marks (for tests).
    #[cfg(test)]
    pub fn card_class(&self, w: usize) -> String {
        self.ui.get(self.cards[w].node, "class").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
    }
    #[cfg(test)]
    pub fn pickup_mark_classes(&self) -> Vec<String> {
        let get = |n: &NodeId| self.ui.get(*n, "class").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        self.pickup_marks.nodes.iter().chain(&self.mine_marks.nodes).map(get).filter(|c| !c.contains("off")).collect()
    }

    /// Copy the game's state into the HUD.
    pub fn update(&mut self, game: &mut Game) -> Result<(), Error> {
        let now = self.ui.now();
        // first the new notes: a new weapon's card lights up this frame
        self.add_damage(game, now)?;
        self.add_notes(game, now)?;
        let next = xp_for(game.level);
        let from = if game.level > 1 { xp_for(game.level - 1) } else { 0 };
        let s = Shown {
            health: game.health.ceil() as u32,
            health_pct: (game.health / game.max_health() * 100.0).ceil() as u32,
            shield: game.shield.ceil() as u32,
            cards: std::array::from_fn(|w| {
                let (active, weapon) = (w == game.weapon, &game.tune.arms[w]);
                let reloading = active && game.reload_left > 0.0;
                CardShown {
                    owned: game.owned[w],
                    active,
                    fresh: now - self.unlocked_at[w] < FRESH,
                    clip: game.clips[w],
                    reserve: if active { game.reserve_rounds() } else { 0 },
                    bar: if !active {
                        0
                    } else if reloading {
                        ((1.0 - game.reload_left / game.reload_time) * 50.0) as u32 * 2
                    } else {
                        game.clips[w] * 100 / weapon.mag
                    },
                    reloading,
                }
            }),
            dials: std::array::from_fn(|i| {
                if i == 0 {
                    // the crush shield: its meter, and while it is on, what
                    // is left of it
                    let m = game.meter / METER_MAX;
                    let active = if game.crushing { (m * 100.0).ceil().max(1.0) as u32 } else { 0 };
                    return ((m * 400.0) as u32, game.meter.ceil() as u32, active, game.time - game.denied[0] < DENIED, !game.crushing && game.meter >= METER_START);
                }
                let left = game.cooldown_left(i);
                let progress = ((1.0 - left / COOLDOWNS[i]) * 400.0) as u32;
                (progress, (left * 10.0).ceil() as u32, 0, game.time - game.denied[i] < DENIED, progress >= 400)
            }),
            heading: (game.heading() * 10.0) as i32,
            player: ((game.pos.x / ARENA.x * 1000.0) as i32, (game.pos.y / ARENA.y * 1000.0) as i32),
            wave: game.wave,
            wave_break: game.wave_break > 0.0,
            level: game.level,
            xp: ((game.xp.saturating_sub(from)) * 50 / (next - from).max(1)).min(50) * 2,
            enemies_left: game.enemies.len() + game.left_to_spawn() as usize,
            score: game.score,
            best: game.best.max(game.score),
            combo: (game.combo, if game.combo > 1 { (game.combo_left / COMBO_TIME * 50.0) as u32 * 2 } else { 0 }),
            chain: if game.chain >= 2 { game.chain } else { 0 },
            help: game.time < HELP && game.wave <= 1 && game.mode == Mode::Play,
            muted: game.muted,
            volumes: (game.sfx_volume, game.music_volume),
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
        if changed(&old, &s, |s| (s.health, s.health_pct)) {
            ui.set_style(self.health_fill, &format!("width: {}%", s.health_pct))?;
            ui.set_style(self.health_chip, &format!("width: {}%", s.health_pct))?;
            ui.set(self.health_text, "text", s.health.to_string())?;
            ui.set_class(self.vitals, "low", s.health_pct < LOW_HEALTH)?;
            ui.set_class(self.vignette, "on", s.health_pct < LOW_HEALTH)?;
        }
        if changed(&old, &s, |s| s.shield) {
            ui.set_style(self.shield_fill, &format!("width: {}%", s.shield))?;
            ui.set_style(self.shield_chip, &format!("width: {}%", s.shield))?;
        }
        for (w, c) in s.cards.iter().enumerate() {
            let was = old.as_ref().map(|o| o.cards[w]);
            if was == Some(*c) {
                continue;
            }
            let card = &self.cards[w];
            let weapon = &game.tune.arms[w];
            let low = c.clip <= weapon.mag / 4;
            let state = if !c.owned {
                "card empty"
            } else if !c.active {
                if low { "card owned low" } else { "card owned" }
            } else if c.reloading {
                "card active reloading"
            } else if c.clip == 0 && c.reserve == 0 {
                "card active dry low"
            } else if low {
                "card active low"
            } else {
                "card active"
            };
            if was.is_none_or(|o| (o.owned, o.active, o.reloading, o.clip <= weapon.mag / 4, o.clip == 0 && o.reserve == 0) != (c.owned, c.active, c.reloading, low, c.clip == 0 && c.reserve == 0)) {
                ui.set(card.node, "class", state)?;
                ui.set(card.state, "text", if c.reloading { "Reloading" } else { "No ammo" })?;
            }
            if was.is_none_or(|o| o.fresh != c.fresh) {
                ui.set_class(card.node, "fresh", c.fresh)?;
            }
            if was.is_none_or(|o| o.clip != c.clip) {
                ui.set(card.count, "text", c.clip.to_string())?;
            }
            if was.is_none_or(|o| o.reserve != c.reserve) {
                ui.set(card.reserve, "text", c.reserve.to_string())?;
            }
            if was.is_none_or(|o| o.bar != c.bar) {
                ui.set_style(card.fill, &format!("width: {}%", c.bar))?;
            }
        }
        for (i, &(progress, number, active, denied, ready)) in s.dials.iter().enumerate() {
            if changed(&old, &s, |s| s.dials[i]) {
                ui.set(self.dials[i], "progress", progress as f64 / 400.0)?;
                if i == 0 {
                    ui.set(self.dials[i], "number", number as f64)?;
                } else {
                    ui.set(self.dials[i], "seconds", number as f64 / 10.0)?;
                }
                ui.set(self.dials[i], "active", active as f64 / 100.0)?;
                ui.set_class(self.abilities[i], "ready", ready)?;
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
        // the minimap: enemies, pickups (they blink before they go, as in
        // the arena) and mines; no list is made, the marks are set in place
        for i in 0..DOTS {
            let (p, kind) = game.enemies.get(i).map_or((V::default(), 0), |e| (e.pos, if e.kind.big() { 2 } else { 1 }));
            self.enemy_marks.set(ui, i, p, kind, &ENEMY_MARKS)?;
        }
        for i in 0..PICKUP_MARKS {
            let (p, kind) = game.pickups.get(i).map_or((V::default(), 0), |p| {
                let blink = p.life < 3.0 && (p.life * 8.0) as i32 % 2 == 0;
                let kind = match p.loot {
                    Loot::Ammo => 1,
                    Loot::Item(Item::Medkit) => 2,
                    Loot::Item(Item::ShieldCell) => 3,
                    Loot::Item(Item::ChargeCell) => 4,
                    Loot::Item(Item::Weapon(_)) => 5,
                };
                (p.pos, if blink { 0 } else { kind })
            });
            self.pickup_marks.set(ui, i, p, kind, &PICKUP_KINDS)?;
        }
        for i in 0..MINE_MARKS {
            let (p, kind) = game.mines.get(i).map_or((V::default(), 0), |m| (m.pos, 1));
            self.mine_marks.set(ui, i, p, kind, &MINE_KINDS)?;
        }
        if changed(&old, &s, |s| (s.wave, s.wave_break)) {
            let title = match (s.wave, s.wave_break) {
                (0, _) => "Get ready".to_string(),
                (n, true) => format!("Wave {n} cleared"),
                (n, false) => format!("Wave {n}"),
            };
            ui.set(self.wave_title, "text", title)?;
        }
        if changed(&old, &s, |s| (s.level, s.xp)) {
            ui.set(self.level, "text", s.level.to_string())?;
            ui.set_style(self.xp_fill, &format!("width: {}%", s.xp))?;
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
        if changed(&old, &s, |s| s.chain) {
            ui.set_class(self.chain, "on", s.chain > 0)?;
            if s.chain > 0 {
                ui.set(self.chain_count, "text", format!("x{}", s.chain))?;
                // the number pops at each new link: the class goes off for
                // a frame, then on again
                ui.set_class(self.chain, "bump", false)?;
                self.bump = true;
            }
        } else if self.bump {
            ui.set_class(self.chain, "bump", true)?;
            self.bump = false;
        }
        if changed(&old, &s, |s| s.help) {
            ui.set_class(self.help, "gone", !s.help)?;
        }
        if changed(&old, &s, |s| s.volumes) {
            for ((fill, value), v) in self.volume_nodes.iter().zip([s.volumes.0, s.volumes.1]) {
                ui.set_style(*fill, &format!("width: {v}%"))?;
                ui.set(*value, "text", format!("{v}%"))?;
            }
        }
        if changed(&old, &s, |s| s.muted) {
            ui.set_class(self.sound, "muted", s.muted)?;
            ui.set(self.sound_text, "text", if s.muted { "Muted" } else { "Sound on" })?;
        }
        if changed(&old, &s, |s| (s.aim, s.firing, s.hit, s.crit)) {
            ui.set_style(self.crosshair, &format!("left: {}; top: {}", s.aim.0, s.aim.1))?;
            ui.set_class(self.crosshair, "firing", s.firing)?;
            ui.set_class(self.crosshair, "hit", s.hit)?;
            ui.set_class(self.crosshair, "crit", s.crit)?;
        }
        if changed(&old, &s, |s| (s.mode, s.menu)) {
            let (paused, over) = (s.mode == Some(Mode::Paused), s.mode == Some(Mode::Over));
            ui.set_class(self.title, "hidden", s.mode != Some(Mode::Title))?;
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
        if changed(&old, &s, |s| (s.mode, s.slot, s.items, s.cards.iter().position(|c| c.active))) {
            ui.set_class(self.inventory, "hidden", !inventory)?;
            if inventory {
                self.slots(game)?;
            }
        }
        if inventory {
            self.place_tooltip(s.slot)?;
        }
        let tuning = s.mode == Some(Mode::Tuning);
        if changed(&old, &s, |s| s.mode == Some(Mode::Tuning)) {
            self.ui.set_class(self.tuning, "hidden", !tuning)?;
        }
        if tuning {
            self.tune_rows(game)?;
            #[cfg(feature = "tuning")]
            self.widgets.frame(&mut self.ui);
        }
        self.shown = Some(s);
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
                Item::Weapon(w) if w == game.weapon => "In hand".to_string(),
                Item::Weapon(w) => format!("Enter, click or {}: take in hand", key_of(w)),
                _ => "Enter or click: use".to_string(),
            };
            for (n, value) in self.tip.iter().zip([name, rarity, text, &using]) {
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
        let hits = std::mem::take(&mut game.hits);
        for hit in &hits {
            let p = game.to_screen(hit.pos);
            // the colour tells the layer: blue shield, amber armor, white
            // health (gold when critical)
            let class = match (hit.crit, hit.layer) {
                (true, _) => "damage crit",
                (_, Layer::Shield) => "damage shield",
                (_, Layer::Armor) => "damage armor",
                (_, Layer::Health) => "damage",
            };
            let n = child(&mut self.ui, self.damage_layer, "box", class)?;
            self.ui.set_style(n, &format!("left: {}; top: {}", p.x.round(), p.y.round()))?;
            for class in ["shade", "value"] {
                text(&mut self.ui, n, class, &hit.amount.to_string())?;
            }
            self.transient.push((n, now + DAMAGE_LIFE));
        }
        // the list goes back to the game, so it keeps its room
        game.hits = hits;
        game.hits.clear();
        let numbers = self.transient.len();
        if numbers > DAMAGE_MAX {
            for e in &mut self.transient[..numbers - DAMAGE_MAX] {
                e.1 = e.1.min(now);
            }
        }
        Ok(())
    }

    /// New lines of the kill feed (kills and pickups, at the bottom of the
    /// feed), a banner when a wave starts, and a notice at a new level.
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
                Note::Level { level, weapon } => {
                    // one notice at a time: a newer one takes the place
                    for t in &mut self.transient {
                        if self.ui.has_class(t.0, "notice") {
                            t.1 = t.1.min(now);
                        }
                    }
                    let b = child(&mut self.ui, self.notices, "box", "notice")?;
                    match weapon {
                        Some(w) => {
                            self.unlocked_at[w] = now;
                            text(&mut self.ui, b, "notice-eyebrow", &format!("Level {level}  ·  New weapon"))?;
                            text(&mut self.ui, b, "notice-title", WEAPONS[w].name)?;
                            text(&mut self.ui, b, "notice-hint", &format!("{} damage  ·  press {} or turn the wheel", capital(WEAPONS[w].dmg.name()), key_of(w)))?;
                        }
                        None => {
                            text(&mut self.ui, b, "notice-eyebrow", &format!("Level {level}"))?;
                            text(&mut self.ui, b, "notice-title", "Level up")?;
                            text(&mut self.ui, b, "notice-hint", "Shield full, health and overdrive up")?;
                        }
                    }
                    self.transient.push((b, now + NOTICE_LIFE));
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

    /// Damage numbers, banners, notices and feed entries whose time is
    /// over go.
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

/// `s` with a capital first letter.
fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().chain(c).collect())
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

/// One weapon card: the slanted face, its damage stripe, the key, the code (small card), the
/// name (wide card), the rounds and the reserve, the bar, and the
/// "reloading" text. hud.css shows the parts that fit the card's state.
fn card(ui: &mut Ui, parent: NodeId, w: usize) -> Result<Card, Error> {
    let node = child(ui, parent, "box", "card empty")?;
    child(ui, node, "box", "card-face")?;
    // a stripe in the colour of its kind of damage
    child(ui, node, "box", &format!("card-type {}", WEAPONS[w].dmg.name()))?;
    text(ui, node, "card-key", &key_of(w).to_string())?;
    text(ui, node, "card-code", WEAPONS[w].code)?;
    text(ui, node, "card-name", WEAPONS[w].name)?;
    let ammo = child(ui, node, "box", "card-ammo")?;
    let count = text(ui, ammo, "card-count", "0")?;
    let reserve = text(ui, ammo, "card-reserve", "0")?;
    let bar = child(ui, node, "box", "card-bar")?;
    let fill = child(ui, bar, "box", "card-fill")?;
    let state = text(ui, node, "card-state", "")?;
    Ok(Card { node, count, reserve, fill, state })
}

/// One row of the tuning panel: the row, its input (a number field, or
/// a damage type's button), and the button's text (`None` for a field).
struct TuneRow {
    row: NodeId,
    input: NodeId,
    label: Option<NodeId>,
}

/// The tuning panel's rows: a title for each group, then a row for each
/// knob with its name and a number field (rf-widgets' `number-field`:
/// drag to scrub, click to type, the wheel and the arrows step), or for a
/// damage type a button that goes round the four kinds. A field's drag
/// speed follows its range, so one drag goes from a small value to a
/// large one, and Shift makes it ten times finer. Without the feature
/// `tuning` (no rf-widgets) there is no panel.
#[cfg(feature = "tuning")]
fn tune_list(ui: &mut Ui, list: NodeId) -> Result<Vec<TuneRow>, Error> {
    use crate::tune::{Field, Target};
    let mut rows = Vec::new();
    let mut group = String::new();
    for k in crate::tune::Tune::knobs() {
        if k.group != group {
            text(ui, list, "tune-group", &k.group)?;
            group = k.group.clone();
        }
        let row = child(ui, list, "box", "tune-row")?;
        text(ui, row, "tune-label", k.label)?;
        if matches!(k.target, Target::Weapon(_, Field::Type)) {
            let input = child(ui, row, "box", "tune-type")?;
            ui.set(input, "on-click", "tune-type")?;
            let label = text(ui, input, "tune-type-name", "")?;
            rows.push(TuneRow { row, input, label: Some(label) });
            continue;
        }
        let input = child(ui, row, "number-field", "tune-field")?;
        let precision = if k.step >= 1.0 { 0 } else if k.step >= 0.1 { 1 } else if k.step >= 0.01 { 2 } else { 3 };
        // a drag over about 400 pixels goes across the range, and never
        // slower than a tenth of a step a pixel
        let speed = ((k.max - k.min) / 400.0).max(k.step / 10.0).min((k.max - k.min) / 50.0);
        let speed = if k.max - k.min > 1000.0 { (k.max - k.min) / 2000.0 } else { speed };
        for (prop, v) in [("min", k.min as f64), ("max", k.max as f64), ("step", k.step as f64), ("speed", speed as f64)] {
            ui.set(input, prop, v)?;
        }
        ui.set(input, "precision", precision as i64)?;
        ui.set(input, "on-change", "tune")?;
        rows.push(TuneRow { row, input, label: None });
    }
    Ok(rows)
}

#[cfg(not(feature = "tuning"))]
fn tune_list(_ui: &mut Ui, _list: NodeId) -> Result<Vec<TuneRow>, Error> {
    Ok(Vec::new())
}

/// One inventory slot: its short code and its count (the game fills them).
fn slot(ui: &mut Ui, parent: NodeId) -> Result<Slot, Error> {
    let node = child(ui, parent, "box", "slot")?;
    ui.set(node, "on-click", "slot")?;
    ui.set(node, "on-hover", "slot")?;
    Ok(Slot { node, code: text(ui, node, "slot-code", "")?, count: text(ui, node, "slot-count", "")? })
}
