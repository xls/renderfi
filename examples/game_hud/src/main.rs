//! A game HUD on core renderfi: no rf-widgets, no developer tools.
//!
//!   cargo run --release -p game-hud
//!   RF_AUTOCLOSE_MS=3000 cargo run --release -p game-hud   # closes itself
//!   RF_PLATFORM=headless RF_AUTOCLOSE_MS=1000 ...           # no window at all
//!
//! The game owns the loop. Each turn it
//! 1. reads the window's events (Escape pauses, Q E R use abilities, Space
//!    fires; the pointer goes to the HUD, whose pause menu sends actions),
//! 2. moves its world in fixed ticks of 1/60 s, however fast frames come,
//! 3. draws its own scene first: a spinning star, as a display list into
//!    the render target `scene` (the GPU renderer fills the texture, the
//!    CPU renderer the pixels),
//! 4. copies its state into the HUD (only what changed),
//! 5. draws the frame: the scene under the HUD.
//!
//! The HUD is markup and CSS (hud.rfml, hud.css): a health bar, ammo, a
//! minimap frame, an inventory grid, damage numbers that float up (CSS
//! `@keyframes`) and a pause menu. Its one native widget is the cooldown
//! dial (dial.rs). The C version of the same loop is examples/c/game_hud.c.
//!
//! # Where "bring your own GPU device" would help
//!
//! Today rf-app makes the GPU device and the swapchain, and the game gives
//! its scene to the engine as a display list. A real game has its own
//! renderer and device. With item 9 of the architecture review (the app
//! hands renderfi its GPU device, queue and target texture):
//! - the game would draw its 3D scene with its own pipeline into its own
//!   swapchain image, and renderfi would draw the HUD on top in the same
//!   frame and command buffer: no `scene` render target, no extra copy, no
//!   second device;
//! - the HUD would use the game's frame pacing (its present and vsync)
//!   instead of rf-app's;
//! - the game could keep render targets of its own (a minimap camera) as
//!   textures of its device and show them in `<image>` nodes directly.
//!
//! Until then, `Ui::create_target` plus `render_to_target` (as here) or a
//! custom renderer of `rf_render::gpu::RenderTargets` (the modeler's 3D
//! viewport) are the hooks.

mod dial;

use renderfi::{Action, Fill, FillRule, Paint, Path, PathVerb, Rect, Ui};
use rf_platform as pf;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HUD: &str = include_str!("hud.rfml");
const STYLE: &str = include_str!("hud.css");

/// One step of the game world.
const TICK: f64 = 1.0 / 60.0;
/// The shortest time between two frames.
const FRAME: Duration = Duration::from_micros(16_667);
/// Seconds a damage number stays (its CSS animation is a little shorter).
const DAMAGE_LIFE: f64 = 1.0;
/// Seconds each ability takes to charge: Q, E, R.
const COOLDOWNS: [f64; 3] = [2.0, 5.0, 12.0];
const CLIP: u32 = 30;

/// The game's own state. The HUD only shows it.
struct Game {
    time: f64,
    health: f64,
    clip: u32,
    reserve: u32,
    /// Seconds since each ability was used.
    since_used: [f64; 3],
    /// The player's place on the minimap, -1..1.
    player: (f64, f64),
    spin: f64,
    paused: bool,
    /// Damage numbers to show: (x, y, amount, critical).
    hits: Vec<(f32, f32, u32, bool)>,
    /// A tiny random number generator (no crates).
    seed: u64,
}

impl Game {
    fn new() -> Game {
        Game { time: 0.0, health: 100.0, clip: CLIP, reserve: 90, since_used: COOLDOWNS, player: (0.0, 0.0), spin: 0.0, paused: false, hits: Vec::new(), seed: 0x9E37_79B9_7F4A_7C15 }
    }

    fn random(&mut self) -> f64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 11) as f64 / (1u64 << 53) as f64
    }

    /// One fixed step.
    fn tick(&mut self, dt: f64) {
        if self.paused {
            return;
        }
        self.time += dt;
        self.spin += dt * 0.9;
        self.player = ((self.time * 0.4).cos() * 0.6, (self.time * 0.55).sin() * 0.6);
        for t in &mut self.since_used {
            *t += dt;
        }
        // the player takes some damage now and then, and heals slowly
        if self.random() < dt * 0.8 {
            self.health = (self.health - 6.0 - self.random() * 14.0).max(5.0);
        }
        self.health = (self.health + dt * 2.5).min(100.0);
        // a demo: fire by itself at times, so a run without a person shows numbers
        if self.random() < dt * 1.5 {
            self.fire();
        }
    }

    fn fire(&mut self) {
        if self.paused {
            return;
        }
        if self.clip == 0 {
            // reload
            let n = CLIP.min(self.reserve);
            (self.clip, self.reserve) = (n, self.reserve - n);
            return;
        }
        self.clip -= 1;
        let (x, y) = (0.3 + self.random() * 0.4, 0.3 + self.random() * 0.3);
        let crit = self.random() < 0.2;
        let amount = (12.0 + self.random() * 30.0) as u32 * if crit { 2 } else { 1 };
        self.hits.push((x as f32, y as f32, amount, crit));
    }

    fn use_ability(&mut self, i: usize) {
        if !self.paused && self.since_used[i] >= COOLDOWNS[i] {
            self.since_used[i] = 0.0;
        }
    }
}

/// What the HUD shows now, to change only what changed.
#[derive(Default, PartialEq, Clone)]
struct Shown {
    health: u32,
    clip: u32,
    reserve: u32,
    dot: (i32, i32),
    /// Dial progress in steps of 1/200.
    dials: [u32; 3],
    paused: bool,
}

/// The HUD: the `Ui` and the nodes the game writes to.
struct Hud {
    ui: Ui,
    health_fill: renderfi::NodeId,
    health_text: renderfi::NodeId,
    clip: renderfi::NodeId,
    reserve: renderfi::NodeId,
    ammo: renderfi::NodeId,
    dot: renderfi::NodeId,
    dials: [renderfi::NodeId; 3],
    pause: renderfi::NodeId,
    damage_layer: renderfi::NodeId,
    /// Damage numbers on screen and when they go.
    damage: Vec<(renderfi::NodeId, f64)>,
    shown: Option<Shown>,
    viewport: (f32, f32),
}

impl Hud {
    fn new() -> Hud {
        let mut ui = Ui::new();
        dial::register(&mut ui).expect("cooldown-dial");
        ui.create_target("scene", 1, 1);
        ui.set_stylesheet("hud", STYLE).unwrap_or_else(|e| panic!("hud.css: {e:?}"));
        let root = ui.load_markup(HUD).unwrap_or_else(|e| panic!("hud.rfml: {e:?}"));
        ui.set_root(root).unwrap();
        let find = |ui: &Ui, id: &str| ui.find(id).unwrap_or_else(|| panic!("no #{id} in hud.rfml"));
        Hud {
            health_fill: find(&ui, "health-fill"),
            health_text: find(&ui, "health-text"),
            clip: find(&ui, "ammo-clip"),
            reserve: find(&ui, "ammo-reserve"),
            ammo: find(&ui, "ammo"),
            dot: find(&ui, "map-dot"),
            dials: [find(&ui, "dial-q"), find(&ui, "dial-e"), find(&ui, "dial-r")],
            pause: find(&ui, "pause"),
            damage_layer: find(&ui, "damage-layer"),
            damage: Vec::new(),
            shown: None,
            viewport: (0.0, 0.0),
            ui,
        }
    }

    /// Copy the game's state into the HUD. Only values that changed are set,
    /// so an unchanged HUD costs no style or layout work.
    fn update(&mut self, game: &mut Game) -> Result<(), renderfi::Error> {
        let now = self.ui.now();
        let s = Shown {
            health: game.health.round() as u32,
            clip: game.clip,
            reserve: game.reserve,
            dot: ((game.player.0 * 50.0) as i32, (game.player.1 * 50.0) as i32),
            dials: std::array::from_fn(|i| ((game.since_used[i] / COOLDOWNS[i]).min(1.0) * 200.0) as u32),
            paused: game.paused,
        };
        let old = self.shown.take();
        let ui = &mut self.ui;
        if old.as_ref().is_none_or(|o| o.health != s.health) {
            ui.set_style(self.health_fill, &format!("width: {}%", s.health))?;
            ui.set(self.health_text, "text", s.health.to_string())?;
            if s.health < 30 { ui.add_class(self.health_fill, "low")? } else { ui.remove_class(self.health_fill, "low")? }
        }
        if old.as_ref().is_none_or(|o| (o.clip, o.reserve) != (s.clip, s.reserve)) {
            ui.set(self.clip, "text", s.clip.to_string())?;
            ui.set(self.reserve, "text", format!("/ {}", s.reserve))?;
            if s.clip == 0 { ui.add_class(self.ammo, "empty")? } else { ui.remove_class(self.ammo, "empty")? }
        }
        if old.as_ref().is_none_or(|o| o.dot != s.dot) {
            ui.set_style(self.dot, &format!("left: {}; top: {}", 56 + s.dot.0, 56 + s.dot.1))?;
        }
        for (i, &d) in s.dials.iter().enumerate() {
            if old.as_ref().is_none_or(|o| o.dials[i] != d) {
                ui.set(self.dials[i], "progress", d as f64 / 200.0)?;
            }
        }
        if old.as_ref().is_none_or(|o| o.paused != s.paused) {
            if s.paused { ui.remove_class(self.pause, "hidden")? } else { ui.add_class(self.pause, "hidden")? }
        }
        self.shown = Some(s);
        // new damage numbers, and the old ones go
        let (w, h) = self.viewport;
        for (x, y, amount, crit) in game.hits.drain(..) {
            let n = ui.add(Some(self.damage_layer), "text", &format!("left: {}; top: {}", x * w, y * h))?;
            ui.set(n, "text", amount.to_string())?;
            ui.add_class(n, "damage")?;
            if crit {
                ui.add_class(n, "crit")?;
            }
            self.damage.push((n, now + DAMAGE_LIFE));
        }
        let mut i = 0;
        while i < self.damage.len() {
            if self.damage[i].1 <= now {
                ui.destroy(self.damage[i].0)?;
                self.damage.swap_remove(i);
            } else {
                i += 1;
            }
        }
        Ok(())
    }
}

/// The game's own picture: a dark sky and a spinning star, as a display
/// list for the render target. Coordinates are logical pixels.
fn scene(w: f32, h: f32, spin: f64) -> renderfi::DisplayList {
    let mut list = renderfi::DisplayList::new();
    list.rect(Rect::new(0.0, 0.0, w, h), 0.0, Fill::VerticalGradient(0xFF0B1230, 0xFF2A1840));
    let (cx, cy, r) = (w / 2.0, h / 2.0, w.min(h) * 0.22);
    let mut verbs = Vec::with_capacity(12);
    for i in 0..10 {
        let a = i as f32 * std::f32::consts::PI / 5.0;
        let rr = if i % 2 == 0 { r } else { r * 0.45 };
        let (x, y) = (rr * a.sin(), -rr * a.cos());
        verbs.push(if i == 0 { PathVerb::MoveTo(x, y) } else { PathVerb::LineTo(x, y) });
    }
    verbs.push(PathVerb::Close);
    let (s, c) = (spin as f32).sin_cos();
    // rotate about the origin, then move to the middle
    let turn = [c, s, -s, c, cx, cy];
    list.path(Arc::new(Path::new(verbs)), turn, Some((Paint::Solid(0xFFF2C14E), FillRule::NonZero)), None);
    list
}

fn main() {
    let mut platform = pf::Platform::new().expect("window system");
    let desc = pf::WindowDesc { title: "Game HUD".into(), width: 1024, height: 640, app_id: "renderfi.game-hud".into(), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("window");
    let mut renderer = rf_app::Renderer::new(&window);
    eprintln!("game-hud: {}", renderer.name());
    let mut hud = Hud::new();
    let mut game = Game::new();
    let close_at = rf_app::auto_close().map(|d| Instant::now() + d);
    let start = Instant::now();
    let (mut simulated, mut next_frame) = (0.0f64, Instant::now());
    'game: loop {
        // 1. events: the game's keys first, the pointer to the HUD
        let wait = next_frame.saturating_duration_since(Instant::now());
        for event in platform.wait_events(Some(wait)) {
            match &event {
                pf::Event::CloseRequested { .. } => break 'game,
                pf::Event::Key { key, pressed: true, .. } => match key {
                    pf::Key::Escape => game.paused = !game.paused,
                    pf::Key::Char('q') => game.use_ability(0),
                    pf::Key::Char('e') => game.use_ability(1),
                    pf::Key::Char('r') => game.use_ability(2),
                    pf::Key::Space => game.fire(),
                    _ => {}
                },
                _ => {
                    if let Some(input) = rf_app::map_event(&event) {
                        for action in hud.ui.input(input) {
                            if !menu(&action, &mut game) {
                                break 'game;
                            }
                        }
                    }
                }
            }
        }
        if close_at.is_some_and(|t| Instant::now() >= t) {
            break;
        }
        if Instant::now() < next_frame {
            continue;
        }
        next_frame = Instant::now() + FRAME;
        // 2. fixed ticks: the world moves the same at any frame rate
        let elapsed = start.elapsed().as_secs_f64();
        while simulated + TICK <= elapsed {
            game.tick(TICK);
            simulated += TICK;
        }
        // 3. the game's scene, into the render target under the HUD
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        let (w, h) = (pw as f32 / scale, ph as f32 / scale);
        hud.viewport = (w, h);
        hud.ui.create_target("scene", pw.max(1), ph.max(1));
        hud.ui.render_to_target("scene", scene(w, h, game.spin), scale, 0xFF000000).expect("scene target");
        // 4. the HUD follows the game
        hud.update(&mut game).expect("hud update");
        // 5. the frame: scene, then HUD
        if let Err(e) = renderer.draw(&mut hud.ui, &mut window, pw, ph, scale) {
            eprintln!("game-hud: render failed: {e}");
        }
    }
}

/// An action of the pause menu. False: quit.
fn menu(action: &Action, game: &mut Game) -> bool {
    match &*action.name {
        "resume" => game.paused = false,
        "restart" => *game = Game::new(),
        "quit" => return false,
        _ => {}
    }
    true
}
