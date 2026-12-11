//! A small game on core renderfi: no developer tools; rf-widgets only for
//! the number fields of the hidden tuning panel (feature `tuning`).
//!
//!   cargo run --release -p game-hud
//!   RF_AUTOCLOSE_MS=3000 cargo run --release -p game-hud   # closes itself
//!   RF_PLATFORM=headless RF_AUTOCLOSE_MS=1000 ...           # no window at all
//!   cargo run --release -p game-hud --features shots -- --shots out/game_hud # PNGs, no window
//!   cargo run --release -p game-hud -- --demo               # the game plays itself
//!
//! The game is a top-down arena shooter (game.rs). How to play:
//! - WASD or the arrows move, the mouse aims, the left button fires (hold
//!   it for auto-fire), R reloads.
//! - Kills give experience. Each new level unlocks the next of ten
//!   weapons; 1 to 9 and 0 or the mouse wheel take one in hand. Weapons
//!   do kinetic, armor-piercing, energy or blast damage, and the later
//!   enemies have a shield, armor or both: each kind of damage does best
//!   against another layer.
//! - Q: overdrive, the crush shield. A ring around the ship grinds the
//!   enemies that touch it, pushes them back and stops their shots; it
//!   runs on a meter that fills with time and kills. E: pulse (hurts and
//!   pushes back the enemies near you). Space: dash (a quick dodge;
//!   nothing hits you while you dash). The dials show the meter and the
//!   cooldowns.
//! - Enemies come in waves and drop pickups: ammo, medkits, shield cells
//!   and charge cells. Tab or I opens the inventory: the arrows and
//!   Enter, or the mouse, use an item or take a weapon in hand.
//! - The program starts on a title screen (Enter, Space or a click
//!   starts). M or the sound button mutes; N turns the music off and on.
//!   The tuning, the volumes, mute and music are kept in a JSON file
//!   across runs (settings.rs; `--tuning FILE` picks the file). P opens a hidden tuning panel (tune.rs): every number of the
//!   weapons, the crush shield and the enemies, changed live while the
//!   game waits, with "Reset to defaults" and "Print to log". Escape pauses (Resume, Restart, Quit).
//!   At no health the game is over; the best score stays while the
//!   program runs.
//!
//! The game owns the loop. Each turn it
//! 1. reads the window's events (the keys and the mouse go to the game;
//!    the pointer also goes to the HUD, whose menus send actions),
//! 2. moves its world in fixed ticks of 1/60 s, however fast frames come,
//! 3. draws its own scene first (scene.rs: the arena from above), as a
//!    display list into the render target `scene` (the GPU renderer fills
//!    the texture, the CPU renderer the pixels),
//! 4. copies its state into the HUD (hud.rs; only what changed) and plays
//!    the sounds the game asked for (audio.rs),
//! 5. draws the frame: the scene under the HUD.
//!
//! The HUD is markup and CSS (hud.rfml, hud.css): shield and health bars,
//! a slanted card for each weapon slot (the one in hand wide, with its
//! ammo and reload), wave, level, score and combo, a compass, a minimap
//! with enemies, pickups and mines, a kill feed, damage numbers in the
//! colour of the layer hit, a crosshair at the pointer, a notice for each
//! new level and weapon, a sound button, a pause menu, a game over screen
//! and an inventory. Its one native widget is the cooldown
//! dial (dial.rs). The C version (examples/c/game_hud.c) is still the
//! HUD over a scripted demo; it has no game.
//!
//! When the program ends it prints how long its frames took on the CPU.
//!
//! The turns of the loop are the parts of an `rf_app::App`, so the same
//! game runs in a browser, where a program cannot own a loop
//! (`scripts/build_web.sh game-hud`, docs/platforms/web.md).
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

mod audio;
mod dial;
mod game;
mod hud;
mod scene;
mod settings;
mod music;
mod sid;
mod tune;

use game::Game;
use hud::Hud;
use renderfi::time::Instant;
use rf_app::Flow;
use rf_platform as pf;
use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

pub type Error = Box<dyn std::error::Error>;

/// One step of the game world.
const TICK: f64 = 1.0 / 60.0;
/// The shortest time between two frames.
const FRAME: Duration = Duration::from_micros(16_667);
/// The most game time one frame catches up (after a stall).
const CATCH_UP: f64 = 0.25;
/// The seed of the first game; a restart makes a new one from it.
const SEED: u64 = 0x2545_F491_4F6C_DD1D;

/// The window, its renderer and the HUD, made in `init`.
struct Running {
    window: pf::Window,
    renderer: rf_app::Renderer,
    hud: Hud,
    close_at: Option<Instant>,
    start: Instant,
    simulated: f64,
    next_frame: Instant,
    cursor: pf::CursorIcon,
    /// The sound; `None` when there is no sound device (or no host yet).
    audio: Option<audio::Audio>,
    /// CPU time of each frame in microseconds: the game and the HUD, then
    /// the renderer.
    times: Vec<(u32, u32)>,
}

/// The game for `rf_app::run`. The game still owns its loop: `run` only
/// calls its parts, one turn at a time (in a browser the page does).
struct App {
    game: Game,
    /// `--demo`: the autopilot of game.rs plays (to watch, and to measure
    /// frames with a busy screen).
    #[cfg_attr(not(feature = "shots"), allow(dead_code))]
    demo: bool,
    running: Option<Running>,
    /// Why the loop ended, when it ended with an error.
    failed: Rc<RefCell<Option<Error>>>,
    /// Where the settings are kept, what was last kept (a stamp of the
    /// tuning, volumes, mute and music) and the mode of the last frame.
    store: settings::Store,
    saved: Stamp,
    last_mode: game::Mode,
}

/// What the settings file holds, to write it only when it changed.
type Stamp = (u32, u8, u8, bool, bool);

fn stamp(game: &Game) -> Stamp {
    (game.tune_version, game.sfx_volume, game.music_volume, game.muted, game.music)
}

impl App {
    fn new(game: Game, demo: bool, failed: Rc<RefCell<Option<Error>>>, store: settings::Store) -> App {
        let mode = game.mode;
        App { saved: stamp(&game), game, demo, running: None, failed, store, last_mode: mode }
    }

    /// Read the settings (at start).
    fn load_settings(&mut self) {
        if let Some(text) = self.store.load() {
            for w in settings::apply(&mut self.game, &text) {
                eprintln!("game-hud: settings in {}: {w}", self.store.describe());
            }
        }
        self.saved = stamp(&self.game);
    }

    /// Write the settings when they changed: on Save or a reset, when the
    /// tuning panel or the pause menu closes, and at exit (`force`).
    fn save_settings(&mut self, force: bool) {
        let leaving = matches!(self.last_mode, game::Mode::Tuning | game::Mode::Paused) && self.game.mode != self.last_mode;
        self.last_mode = self.game.mode;
        let now = stamp(&self.game);
        if !(self.game.save_now || ((leaving || force) && now != self.saved)) {
            return;
        }
        self.game.save_now = false;
        match self.store.save(&settings::to_json(&self.game)) {
            Ok(()) => self.saved = now,
            Err(e) => eprintln!("game-hud: the settings were not saved: {e}"),
        }
    }
}

impl App {
    /// One frame: steps 2 to 5 of the loop (see the top of this file).
    fn draw(&mut self) -> Result<(), Error> {
        let (game, Some(r)) = (&mut self.game, &mut self.running) else { return Ok(()) };
        let begin = Instant::now();
        let (pw, ph) = r.window.physical_size();
        let scale = r.window.scale();
        let (w, h) = (pw as f32 / scale, ph as f32 / scale);
        game.view = (w, h);
        #[cfg(feature = "shots")]
        if self.demo {
            if game.mode == game::Mode::Over {
                game.restart();
            }
            game.autopilot();
        }
        // 2. fixed ticks: the world moves the same at any frame rate
        let elapsed = r.start.elapsed().as_secs_f64();
        r.simulated = r.simulated.max(elapsed - CATCH_UP);
        while r.simulated + TICK <= elapsed {
            game.tick(TICK);
            r.simulated += TICK;
        }
        // 3. the game's scene, into the render target under the HUD
        draw_scene(&mut r.hud, game, scale)?;
        // 4. the HUD follows the game, and the sounds play
        r.hud.update(game)?;
        match &mut r.audio {
            Some(a) => a.update(game),
            None => game.sfx = [0; game::Sfx::COUNT],
        }
        let half = Instant::now();
        // 5. the frame: scene, then HUD
        if let Err(e) = r.renderer.draw(&mut r.hud.ui, &mut r.window, pw, ph, scale) {
            eprintln!("game-hud: render failed: {e}");
        }
        let end = Instant::now();
        let us = |a: Instant, b: Instant| b.saturating_duration_since(a).as_micros() as u32;
        r.times.push((us(begin, half), us(half, end)));
        // the system's crosshair while playing, the arrow in the menus
        let cursor = if game.playing() { pf::CursorIcon::Crosshair } else { pf::CursorIcon::Default };
        if cursor != r.cursor {
            r.cursor = cursor;
            r.window.set_cursor(cursor);
        }
        Ok(())
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "Game HUD".into(), width: 1280, height: 720, app_id: "renderfi.game-hud".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
        let window = platform.create_window(&desc)?;
        let renderer = rf_app::Renderer::new(&window);
        eprintln!("game-hud: {}", renderer.name());
        let failed = |e: Error| pf::Error(e.to_string());
        let mut hud = Hud::new().map_err(failed)?;
        self.load_settings();
        hud.set_save_note(&format!("Saved to {}", self.store.describe())).map_err(failed)?;
        hud.set_reduced_motion(platform.appearance().reduced_motion).map_err(failed)?;
        let now = Instant::now();
        let close_at = rf_app::auto_close().map(|d| now + d);
        let cursor = pf::CursorIcon::Default;
        // no sound without a screen (the tests, a headless run)
        let audio = if platform.backend() == pf::Backend::Headless { None } else { audio::Audio::open() };
        self.running = Some(Running { window, renderer, hud, close_at, start: now, simulated: 0.0, next_frame: now, cursor, audio, times: Vec::new() });
        Ok(())
    }

    // 1. events: keys and the mouse to the game, the pointer also to the HUD
    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let (game, Some(r)) = (&mut self.game, &mut self.running) else { return Flow::Exit };
        match &event {
            pf::Event::CloseRequested { .. } => return Flow::Exit,
            // in the tuning panel, the keys the game does not use (and every
            // key while a number is typed) go to the panel's fields
            pf::Event::Key { key, .. } if game.mode == game::Mode::Tuning && (r.hud.typing() || !matches!(key, pf::Key::Up | pf::Key::Down | pf::Key::Left | pf::Key::Right | pf::Key::Escape | pf::Key::Char('p' | 'm' | 'n'))) => {}
            pf::Event::Key { key, pressed: true, repeat, .. } => {
                if !game.key(key, *repeat) {
                    return Flow::Exit;
                }
                return Flow::Continue;
            }
            pf::Event::Key { key, pressed: false, .. } => {
                game.key_up(key);
                return Flow::Continue;
            }
            pf::Event::Focused { focused: false, .. } => game.focus_lost(),
            pf::Event::PointerMoved { x, y, .. } => game.mouse = (*x, *y),
            pf::Event::PointerButton { button: pf::MouseButton::Left, pressed, x, y, .. } => {
                game.mouse = (*x, *y);
                // a press on the sound button does not fire
                let on_button = *pressed && r.hud.ui.hit_test(*x, *y) == Some(r.hud.sound);
                game.button(*pressed && !on_button);
            }
            pf::Event::Wheel { dy, source, .. } => game.wheel(*dy, *source == pf::WheelSource::Wheel),
            // a finger (a touch screen) aims and fires like the mouse
            pf::Event::Pointer { x, y, phase, kind: pf::PointerKind::Touch, .. } => {
                game.mouse = (*x, *y);
                match phase {
                    pf::PointerPhase::Down => game.button(true),
                    pf::PointerPhase::Up | pf::PointerPhase::Cancelled => game.button(false),
                    _ => {}
                }
            }
            _ => {}
        }
        if let Some(input) = rf_app::map_event(&event) {
            for action in r.hud.input(input) {
                if !pointer(&r.hud, &action, game) {
                    return Flow::Exit;
                }
            }
        }
        Flow::Continue
    }

    fn frame(&mut self, _platform: &mut pf::Platform) -> Flow {
        let Some(r) = &mut self.running else { return Flow::Exit };
        let now = Instant::now();
        if r.close_at.is_some_and(|t| now >= t) {
            return Flow::Exit;
        }
        if now < r.next_frame {
            return Flow::Continue;
        }
        r.next_frame = Instant::now() + FRAME;
        let drawn = self.draw();
        self.save_settings(false);
        match drawn {
            Ok(()) => Flow::Continue,
            Err(e) => {
                *self.failed.borrow_mut() = Some(e);
                Flow::Exit
            }
        }
    }

    /// The loop sleeps until the next frame is due.
    fn timeout(&self) -> Option<Duration> {
        self.running.as_ref().map(|r| r.next_frame.saturating_duration_since(Instant::now()))
    }

    fn exit(&mut self, _platform: &mut pf::Platform) {
        self.save_settings(true);
        if let Some(r) = &self.running {
            print_times(&r.times, r.window.physical_size());
        }
    }
}

/// How long the frames took on the CPU: the mean and the slowest but one
/// in a hundred, for the game with the HUD and for the renderer.
fn print_times(times: &[(u32, u32)], (w, h): (u32, u32)) {
    // the first frames load fonts and fill caches: they do not count
    let times = times.get(30.min(times.len())..).unwrap_or_default();
    if times.is_empty() {
        return;
    }
    let stats = |pick: fn(&(u32, u32)) -> u32| {
        let mut v: Vec<u32> = times.iter().map(pick).collect();
        v.sort_unstable();
        let mean = v.iter().map(|&t| t as f64).sum::<f64>() / v.len() as f64;
        (mean / 1000.0, v[(v.len() * 99 / 100).min(v.len() - 1)] as f64 / 1000.0)
    };
    let (game, render) = (stats(|t| t.0), stats(|t| t.1));
    eprintln!(
        "game-hud: {} frames at {w} x {h}; CPU per frame: game + scene + HUD {:.2} ms (99%: {:.2} ms), renderer {:.2} ms (99%: {:.2} ms)",
        times.len(),
        game.0,
        game.1,
        render.0,
        render.1
    );
    let mut v: Vec<u32> = times.iter().map(|t| t.1).collect();
    v.sort_unstable();
    let at = |per_cent: usize| v[(v.len() * per_cent / 100).min(v.len() - 1)] as f64 / 1000.0;
    eprintln!("game-hud: renderer ms: 50%: {:.2}, 95%: {:.2}, 99%: {:.2}, slowest: {:.2}", at(50), at(95), at(99), v[v.len() - 1] as f64 / 1000.0);
}

fn main() -> Result<(), Error> {
    #[cfg(all(feature = "shots", not(target_arch = "wasm32")))]
    {
        let args: Vec<String> = std::env::args().collect();
        if let [_, flag, dir] = &args[..]
            && flag == "--shots"
        {
            return shots(dir.as_ref());
        }
    }
    let demo = cfg!(feature = "shots") && std::env::args().any(|a| a == "--demo");
    let failed = Rc::new(RefCell::new(None));
    // the program starts on the title screen (the demo plays at once)
    let mut game = Game::new(SEED);
    if !demo {
        game.mode = game::Mode::Title;
    }
    // `--tuning FILE`: the settings in a file of the user's choice
    let args: Vec<String> = std::env::args().collect();
    let file = args.iter().position(|a| a == "--tuning").and_then(|i| args.get(i + 1)).map(std::path::PathBuf::from);
    let store = settings::Store::find(file);
    rf_app::run(App::new(game, demo, failed.clone(), store))?;
    failed.take().map_or(Ok(()), Err)
}

/// Draw the game's scene into the render target, at the window's size.
fn draw_scene(hud: &mut Hud, game: &Game, scale: f32) -> Result<(), Error> {
    let (w, h) = game.view;
    hud.viewport = (w, h);
    let (pw, ph) = (((w * scale) as u32).max(1), ((h * scale) as u32).max(1));
    hud.ui.create_target("scene", pw, ph);
    hud.ui.render_to_target("scene", scene::scene(game), scale, 0xFF000000)?;
    Ok(())
}

/// An action from the pointer: a menu entry or an inventory slot. False: quit.
fn pointer(hud: &Hud, action: &renderfi::Action, game: &mut Game) -> bool {
    match (&*action.name, action.event) {
        ("menu", "enter") => game.menu = hud.menu_index(action.node).unwrap_or(game.menu),
        ("slot", "enter") => game.slot = hud.slot_index(action.node).unwrap_or(game.slot),
        // the tuning panel: a number field changed, or a damage type's
        // button goes to the next kind
        #[cfg(feature = "tuning")]
        ("tune", _) => {
            if let Some(i) = hud.knob_of(action.node) {
                game.set_knob(i, hud.field_value(action.node) as f32);
            }
        }
        ("tune-type", "click") => {
            if let Some(i) = hud.knob_of(action.node) {
                game.nudge(i, 1);
            }
        }
        ("slot", "click") => {
            if let Some(i) = hud.slot_index(action.node) {
                game.slot = i;
                game.use_slot(i);
            }
        }
        (name, "click") => return game.menu_action(name),
        _ => {}
    }
    true
}

// (the feature `shots`: the CPU renderer, not in the web build)
#[cfg(all(feature = "shots", not(target_arch = "wasm32")))]
/// What happens in a screenshot run, at a time in seconds.
enum Step {
    /// The autopilot plays (true) or stops.
    Bot(bool),
    /// The next wave is this one, and it comes soon.
    Wave(u32),
    Key(pf::Key),
    Give(game::Item),
    Damage(f64),
    /// The player reaches this level (with its weapons).
    Level(u32),
    /// An enemy of this kind at this offset from the player.
    Spawn(game::Kind, f32, f32),
    /// A pickup at this offset from the player.
    Drop(game::Loot, f32, f32),
    /// A full overdrive meter.
    Meter,
    /// The title screen.
    Title,
    /// A tethered group of this many linkers at this offset.
    Group(usize, f32, f32),
}

// (the feature `shots`: the CPU renderer, not in the web build)
#[cfg(all(feature = "shots", not(target_arch = "wasm32")))]
/// A screenshot run: steps at times in seconds.
type Script<'a> = &'a [(f64, Step)];

// (the feature `shots`: the CPU renderer, not in the web build)
#[cfg(all(feature = "shots", not(target_arch = "wasm32")))]
/// `--shots DIR`: play short scripted scenes on a fixed clock and save the
/// last frame of each as a PNG (CPU renderer, no window), at 1280 x 720
/// and 1920 x 1080. The autopilot of game.rs plays; the steps add keys,
/// items and damage. The same seed gives the same pictures each time.
fn shots(dir: &std::path::Path) -> Result<(), Error> {
    use Step::*;
    use game::{Item, Kind, Loot};
    use pf::Key::*;
    let fight: Script = &[(0.0, Wave(3)), (0.0, Bot(true)), (4.0, Damage(40.0)), (7.6, Damage(25.0))];
    // the crush shield grinding a crowd
    let overdrive: Script = &[(0.0, Wave(4)), (0.0, Bot(true)), (5.0, Bot(false)), (5.0, Spawn(Kind::Raider, 90.0, 10.0)), (5.0, Spawn(Kind::Brute, -100.0, 30.0)), (5.0, Spawn(Kind::Drone, 20.0, -95.0)), (5.0, Meter), (5.05, Key(Char('q')))];
    let inventory: Script = &[(0.0, Bot(true)), (5.0, Give(Item::ShieldCell)), (5.0, Level(3)), (5.0, Give(Item::ChargeCell)), (5.2, Key(Tab)), (5.4, Key(Right)), (5.6, Key(Right))];
    // the pause menu, the effects' volume selected and turned down
    let pause: Script = &[(0.0, Wave(2)), (0.0, Bot(true)), (4.0, Damage(70.0)), (4.5, Key(Escape)), (4.6, Key(Down)), (4.7, Key(Down)), (4.8, Key(Left)), (4.9, Key(Left))];
    let over: Script = &[(0.0, Wave(4)), (0.0, Bot(true)), (6.0, Damage(500.0))];
    // rockets with smoke trails; the cards: empty, small and the one in hand
    let rockets: Script = &[(0.0, Level(4)), (0.0, Wave(3)), (0.0, Bot(true))];
    let beam: Script = &[(0.0, Level(8)), (0.0, Wave(5)), (0.0, Bot(true)), (5.4, Spawn(Kind::Bulwark, 230.0, 0.0)), (5.4, Spawn(Kind::Raider, 330.0, 20.0)), (5.4, Spawn(Kind::Wisp, 420.0, -10.0))];
    let mines: Script = &[(0.0, Level(6)), (0.0, Wave(4)), (0.0, Bot(true))];
    // mixed enemies: their shields, armor plates, layer bars and hits
    let layers: Script = &[
        (0.0, Level(5)),
        (0.0, Wave(6)),
        (0.2, Spawn(Kind::Carrier, 330.0, -140.0)),
        (0.2, Spawn(Kind::Bulwark, 300.0, 120.0)),
        (0.2, Spawn(Kind::Wisp, -260.0, -120.0)),
        (0.2, Spawn(Kind::Sniper, -330.0, 160.0)),
        (0.2, Spawn(Kind::Charger, 120.0, 260.0)),
        (0.2, Spawn(Kind::Splitter, -120.0, -250.0)),
        (0.3, Bot(true)),
    ];
    // a new weapon: the notice, its card lit; pickups and a mine on the map
    let unlock: Script = &[
        (0.0, Level(5)),
        (0.0, Wave(2)),
        (0.0, Bot(true)),
        (3.0, Drop(Loot::Ammo, 500.0, 200.0)),
        (3.0, Drop(Loot::Item(Item::Medkit), -600.0, 300.0)),
        (3.0, Drop(Loot::Item(Item::ShieldCell), 300.0, -400.0)),
        (3.0, Drop(Loot::Item(Item::ChargeCell), -400.0, -350.0)),
        (3.0, Key(Char('6'))),
        (4.4, Level(6)),
        (4.5, Key(Char('6'))),
    ];
    // a chain: the bot shoots the nearest bloater, and the bursts run
    // down the row, through wisps and raiders
    let chain: Script = &[
        (0.0, Level(3)),
        (0.0, Wave(5)),
        (0.0, Spawn(Kind::Bloater, 230.0, 0.0)),
        (0.0, Spawn(Kind::Wisp, 330.0, -60.0)),
        (0.0, Spawn(Kind::Bloater, 400.0, 30.0)),
        (0.0, Spawn(Kind::Raider, 460.0, -70.0)),
        (0.0, Spawn(Kind::Wisp, 520.0, 60.0)),
        (0.0, Spawn(Kind::Bloater, 590.0, -20.0)),
        (0.0, Spawn(Kind::Zealot, 680.0, 50.0)),
        (0.0, Spawn(Kind::Raider, 660.0, -90.0)),
        (0.0, Key(Char('1'))),
        (0.05, Bot(true)),
    ];
    // two tethered groups fence the player in
    let tethers: Script = &[(0.0, Level(5)), (0.0, Group(4, 0.0, -420.0)), (0.0, Group(3, 380.0, 300.0))];
    // the hidden tuning panel, with some numbers changed
    let tuning: Script = &[
        (0.0, Level(5)),
        (0.0, Bot(true)),
        (3.0, Bot(false)),
        (3.0, Key(Char('p'))),
        (3.05, Key(Right)),
        (3.1, Key(Right)),
        (3.15, Key(Down)),
        (3.2, Key(Down)),
        (3.25, Key(Left)),
        (3.3, Key(Down)),
        (3.35, Key(Down)),
        (3.4, Key(Down)),
        (3.45, Key(Down)),
        (3.5, Key(Down)),
        (3.55, Key(Down)),
        (3.6, Key(Down)),
        (3.65, Key(Down)),
        (3.7, Key(Down)),
        (3.75, Key(Down)),
        (3.8, Key(Down)),
        (3.85, Key(Right)),
    ];
    let scenes: [(&str, Script, f64); 14] = [
        ("fight", fight, 8.0),
        ("overdrive", overdrive, 6.2),
        ("inventory", inventory, 6.0),
        ("pause", pause, 5.2),
        ("gameover", over, 6.8),
        ("rockets", rockets, 6.0),
        ("beam", beam, 5.75),
        ("mines", mines, 7.0),
        ("layers", layers, 1.6),
        ("unlock", unlock, 5.0),
        ("chain", chain, 1.3),
        ("tethers", tethers, 3.4),
        ("tuning", tuning, 4.3),
        ("title", &[(0.0, Title)], 1.0),
    ];
    std::fs::create_dir_all(dir)?;
    for (w, h) in [(1280u32, 720u32), (1920, 1080)] {
        for (name, script, end) in &scenes {
            let mut hud = Hud::new()?;
            hud.set_save_note(&format!("Saved to {}", settings::Store::find(None).describe()))?;
            let mut game = Game::new(SEED);
            game.view = (w as f32, h as f32);
            let mut bot = false;
            let mut next = 0;
            let frames = (end / TICK).round() as usize;
            for frame in 0..=frames {
                let t = frame as f64 * TICK;
                while let Some((_, step)) = script.get(next).filter(|(at, _)| *at <= t) {
                    match step {
                        Bot(on) => bot = *on,
                        Wave(n) => game.skip_to_wave(*n),
                        Key(key) => _ = game.key(key, false),
                        Give(item) => game.give(*item),
                        Damage(amount) => game.damage(*amount),
                        Level(n) => {
                            game.skip_to_level(*n);
                            // at the start a level only sets the scene: no notice
                            if t < 0.1 {
                                game.notes.clear();
                            }
                        }
                        Spawn(kind, x, y) => game.spawn(*kind, game.pos + game::v(*x, *y)),
                        Drop(loot, x, y) => game.pickups.push(game::Pickup { pos: game.pos + game::v(*x, *y), loot: *loot, life: 16.0 }),
                        Meter => game.meter = game::METER_MAX,
                        Title => game.mode = game::Mode::Title,
                        Group(n, x, y) => game.spawn_group(*n, game.pos + game::v(*x, *y)),
                    }
                    next += 1;
                }
                if bot {
                    game.autopilot();
                }
                game.tick(TICK);
                hud.ui.set_time(t);
                hud.viewport = (w as f32, h as f32);
                hud.update(&mut game)?;
                game.sfx = [0; game::Sfx::COUNT];
                hud.ui.update(w as f32, h as f32);
            }
            draw_scene(&mut hud, &game, 1.0)?;
            let path = dir.join(format!("{name}-{w}x{h}.png"));
            hud.ui.render_to_image(&path, &renderfi::ImageOptions::new(w, h))?;
            for warning in hud.ui.take_warnings() {
                eprintln!("game-hud: {warning}");
            }
            println!("{}: wave {}, {} enemies, score {}", path.display(), game.wave, game.enemies.len(), game.score);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use game::{Item, Kind, Loot, Mode, Pickup, v};
    use rf_app::App as _;

    fn app() -> (pf::Platform, App, pf::WindowId) {
        let mut platform = pf::Platform::headless();
        let mut app = App::new(Game::new(SEED), false, Rc::new(RefCell::new(None)), settings::Store::None);
        app.init(&mut platform).unwrap();
        let window = app.running.as_ref().unwrap().window.id();
        (platform, app, window)
    }

    fn key(window: pf::WindowId, key: pf::Key, pressed: bool, repeat: bool) -> pf::Event {
        pf::Event::Key { window, key, pressed, repeat, mods: pf::Modifiers::default() }
    }

    /// One turn, as `rf_app::run` makes it: the events, then a frame.
    fn turn(platform: &mut pf::Platform, app: &mut App, events: Vec<pf::Event>) -> Flow {
        for e in events {
            platform.inject(e);
        }
        for event in platform.wait_events(Some(Duration::ZERO)) {
            if app.event(platform, event) == Flow::Exit {
                return Flow::Exit;
            }
        }
        // the frame is due now
        app.running.as_mut().unwrap().next_frame = Instant::now();
        let flow = app.frame(platform);
        // the layout, also in a build with no renderer that works here (no
        // GPU, no CPU renderer): the pointer then finds the HUD's nodes
        let (w, h) = app.game.view;
        app.running.as_mut().unwrap().hud.ui.update(w, h);
        flow
    }

    /// A HUD that follows a game stepped by hand, on a fixed clock.
    struct Rig {
        hud: Hud,
        game: Game,
        t: f64,
    }

    impl Rig {
        fn new() -> Rig {
            let mut game = Game::new(SEED);
            game.wave_break = 1e9;
            Rig { hud: Hud::new().unwrap(), game, t: 0.0 }
        }
        fn frames(&mut self, n: usize) {
            for _ in 0..n {
                self.game.tick(TICK);
                self.t += TICK;
                self.hud.ui.set_time(self.t);
                self.hud.viewport = self.game.view;
                self.hud.update(&mut self.game).unwrap();
                self.hud.ui.update(self.game.view.0, self.game.view.1);
            }
        }
        fn get(&self, node: renderfi::NodeId, prop: &str) -> renderfi::Value {
            self.hud.ui.get(node, prop).unwrap()
        }
    }

    /// A key behind a flood of pointer motion is handled in the same turn
    /// of the loop, and the frame of that turn shows it.
    #[test]
    fn escape_behind_a_flood_of_motion_pauses_in_one_turn() {
        let (mut platform, mut app, window) = app();
        let mut events: Vec<_> = (0..5000).map(|i| pf::Event::PointerMoved { window, x: (i % 1000) as f32, y: 300.0 }).collect();
        events.push(key(window, pf::Key::Escape, true, false));
        assert_eq!(turn(&mut platform, &mut app, events), Flow::Continue);
        assert_eq!(app.game.mode, Mode::Paused);
        // a held Escape repeats: the game stays paused
        let repeats = (0..5).map(|_| key(window, pf::Key::Escape, true, true)).collect();
        turn(&mut platform, &mut app, repeats);
        assert_eq!(app.game.mode, Mode::Paused);
        // Tab behind a flood opens the inventory in one turn too
        turn(&mut platform, &mut app, vec![key(window, pf::Key::Escape, true, false)]);
        let mut events: Vec<_> = (0..5000).map(|i| pf::Event::PointerMoved { window, x: 300.0, y: (i % 700) as f32 }).collect();
        events.push(key(window, pf::Key::Tab, true, false));
        turn(&mut platform, &mut app, events);
        assert_eq!(app.game.mode, Mode::Inventory);
    }

    /// The mouse aims and fires through the window's events.
    #[test]
    fn the_mouse_aims_and_fires() {
        let (mut platform, mut app, window) = app();
        let (x, y) = (900.0, 360.0);
        let press = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() };
        turn(&mut platform, &mut app, vec![pf::Event::PointerMoved { window, x, y }, press(true)]);
        assert!(app.game.firing);
        for _ in 0..3 {
            app.game.tick(TICK);
        }
        assert!(app.game.clips[0] < 30);
        assert!(app.game.aim.abs() < 0.2, "aims to the right: {}", app.game.aim);
        turn(&mut platform, &mut app, vec![press(false)]);
        assert!(!app.game.firing);
    }

    /// Clicks on the pause menu: Resume, then Restart; Quit ends the loop.
    #[test]
    fn the_pause_menu_takes_clicks() {
        let (mut platform, mut app, window) = app();
        app.game.score = 300;
        turn(&mut platform, &mut app, vec![key(window, pf::Key::Escape, true, false)]);
        // a frame lays the menu out, so the pointer finds its entries
        turn(&mut platform, &mut app, vec![]);
        let click = |app: &App, id: &str| {
            let r = app.running.as_ref().unwrap().hud.ui.screen_rect(app.running.as_ref().unwrap().hud.ui.find(id).unwrap()).unwrap();
            let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
            let button = |pressed| pf::Event::PointerButton { window, x, y, button: pf::MouseButton::Left, pressed, mods: pf::Modifiers::default() };
            vec![pf::Event::PointerMoved { window, x, y }, button(true), button(false)]
        };
        let events = click(&app, "menu-resume");
        turn(&mut platform, &mut app, events);
        assert_eq!(app.game.mode, Mode::Play);
        assert!(!app.game.firing, "the click on the menu does not fire");
        turn(&mut platform, &mut app, vec![key(window, pf::Key::Escape, true, false)]);
        turn(&mut platform, &mut app, vec![]);
        let events = click(&app, "menu-restart");
        turn(&mut platform, &mut app, events);
        assert_eq!((app.game.mode, app.game.score), (Mode::Play, 0));
        turn(&mut platform, &mut app, vec![key(window, pf::Key::Escape, true, false)]);
        turn(&mut platform, &mut app, vec![]);
        let events = click(&app, "menu-quit");
        assert_eq!(turn(&mut platform, &mut app, events), Flow::Exit);
    }

    /// Q starts the crush shield; over the next frames the dial shows its
    /// meter running down, with the number in the middle; Q again stops it.
    #[test]
    fn the_overdrive_dial_shows_its_meter() {
        let mut rig = Rig::new();
        rig.game.meter = game::METER_MAX;
        rig.frames(2);
        let dial = rig.hud.dials[0];
        assert!(rig.get(dial, "progress").as_f32().unwrap() > 0.99);
        assert_eq!(rig.get(dial, "active").as_f32(), Some(0.0));
        rig.game.key(&pf::Key::Char('q'), false);
        rig.frames(1);
        assert!(rig.get(dial, "active").as_f32().unwrap() > 0.95);
        let mut last = rig.get(dial, "progress").as_f32().unwrap();
        for _ in 0..3 {
            rig.frames(60);
            let p = rig.get(dial, "progress").as_f32().unwrap();
            assert!(p < last, "{p} after {last}");
            last = p;
        }
        assert_eq!(rig.get(dial, "number").as_f32(), Some(rig.game.meter.ceil()));
        rig.game.key(&pf::Key::Char('q'), false);
        rig.frames(1);
        assert_eq!(rig.get(dial, "active").as_f32(), Some(0.0), "off again");
    }

    /// The weapon cards: empty for weapons not found, small for the ones
    /// the player has, wide for the one in hand; a new one lights up.
    #[test]
    fn the_cards_show_the_weapons() {
        let mut rig = Rig::new();
        rig.frames(1);
        assert_eq!(rig.hud.card_class(0), "card active");
        assert_eq!(rig.hud.card_class(1), "card empty");
        rig.game.skip_to_level(3);
        rig.game.key(&pf::Key::Char('3'), false);
        rig.frames(1);
        assert_eq!(rig.hud.card_class(2), "card active fresh");
        assert_eq!(rig.hud.card_class(0), "card owned");
        assert_eq!(rig.hud.card_class(3), "card empty");
        rig.frames(120);
        assert_eq!(rig.hud.card_class(2), "card active", "the light goes");
        rig.game.reload_left = 0.5;
        rig.frames(1);
        assert!(rig.hud.card_class(2).contains("reloading"));
    }

    /// A chain of core bursts shows its counter while it lasts.
    #[test]
    fn the_chain_counter_shows() {
        let mut rig = Rig::new();
        rig.frames(1);
        let chain = rig.hud.ui.find("chain").unwrap();
        assert!(!rig.hud.ui.has_class(chain, "on"));
        rig.game.chain = 3;
        rig.game.chain_left = 1.0;
        rig.frames(1);
        assert!(rig.hud.ui.has_class(chain, "on"));
        assert_eq!(rig.get(rig.hud.ui.find("chain-count").unwrap(), "text").as_str(), Some("x3"));
        rig.frames(80);
        assert!(!rig.hud.ui.has_class(chain, "on"), "it goes when the chain ends");
    }

    /// The tuning panel's number fields: one drag takes the carbine's
    /// damage from 14 past 750, and a click lets a value be typed.
    #[cfg(feature = "tuning")]
    #[test]
    fn a_drag_and_typing_change_a_tuning_value() {
        use renderfi::{Input, Modifiers, PointerButton};
        let mut rig = Rig::new();
        rig.game.key(&pf::Key::Char('p'), false);
        rig.frames(2);
        let field = rig.hud.knob_field(0);
        let feed = |rig: &mut Rig, input: Input| {
            for action in rig.hud.input(input) {
                pointer(&rig.hud, &action, &mut rig.game);
            }
        };
        let r = rig.hud.ui.screen_rect(field).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        feed(&mut rig, Input::PointerMove { x, y });
        feed(&mut rig, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        for i in 1..=30 {
            feed(&mut rig, Input::PointerMove { x: x + i as f32 * 10.0, y });
        }
        feed(&mut rig, Input::PointerUp { x: x + 300.0, y, button: PointerButton::Primary });
        rig.frames(1);
        let damage = rig.game.tune.arms[0].damage;
        assert!(damage >= 750.0, "one drag of 300 pixels: {damage}");
        // a click without a drag: type 120 and Enter
        rig.frames(1);
        let r = rig.hud.ui.screen_rect(field).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        feed(&mut rig, Input::PointerMove { x, y });
        feed(&mut rig, Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
        feed(&mut rig, Input::PointerUp { x, y, button: PointerButton::Primary });
        rig.frames(1);
        assert!(rig.hud.typing(), "a click starts typing");
        feed(&mut rig, Input::Text("120".into()));
        feed(&mut rig, Input::Key { key: renderfi::Key::Enter, pressed: true, mods: Modifiers::default() });
        rig.frames(1);
        assert_eq!(rig.game.tune.arms[0].damage, 120.0);
        assert!(!rig.hud.typing());
    }

    /// Pickups and mines show on the minimap, each kind with its own mark.
    #[test]
    fn pickups_and_mines_show_on_the_minimap() {
        let mut rig = Rig::new();
        let p = rig.game.pos;
        for (i, loot) in [Loot::Ammo, Loot::Item(Item::Medkit), Loot::Item(Item::ChargeCell)].into_iter().enumerate() {
            rig.game.pickups.push(Pickup { pos: p + v(400.0 + i as f32 * 100.0, 200.0), loot, life: 10.0 });
        }
        rig.game.skip_to_level(6);
        rig.game.key(&pf::Key::Char('6'), false);
        rig.game.button(true);
        rig.frames(14);
        rig.game.button(false);
        rig.frames(1);
        let marks = rig.hud.pickup_mark_classes();
        assert_eq!(marks, ["map-mark ammo", "map-mark medkit", "map-mark charge", "map-mark mine"]);
        // a pickup about to go blinks on the map too
        rig.game.pickups[0].life = 2.85;
        rig.frames(1);
        assert_eq!(rig.hud.pickup_mark_classes().len(), 3);
    }

    /// A kill shows in the score; a hit shows in the shield bar; a pickup
    /// shows in the inventory.
    #[test]
    fn the_hud_follows_the_game() {
        let mut rig = Rig::new();
        rig.frames(1);
        let at = rig.game.pos + v(200.0, 0.0);
        rig.game.spawn(Kind::Drone, at);
        let s = rig.game.to_screen(at);
        rig.game.mouse = (s.x, s.y);
        rig.game.button(true);
        rig.frames(40);
        assert!(rig.game.enemies.is_empty());
        assert_eq!(rig.get(rig.hud.score, "text").as_str(), Some("50"));
        rig.game.damage(130.0);
        rig.frames(1);
        let health = rig.hud.ui.find("health-text").unwrap();
        assert_eq!(rig.get(health, "text").as_str(), Some("70"), "the shield took 100, health 30");
        rig.game.pickups.push(Pickup { pos: rig.game.pos, loot: Loot::Item(Item::ChargeCell), life: 5.0 });
        rig.frames(2);
        rig.game.key(&pf::Key::Tab, false);
        rig.frames(1);
        let codes: Vec<String> = (0..4).map(|i| rig.hud.slot_code(i)).collect();
        assert_eq!(codes, ["VX9", "MK", "CC", ""]);
    }

    /// The CPU cost of a frame at 1920 x 1080 without the GPU: the game's
    /// ticks, its scene's display list, the HUD's update and its layout.
    /// `cargo test --release -p game-hud -- --ignored --nocapture frame_cost`
    #[test]
    #[ignore]
    fn frame_cost() {
        let mut rig = Rig::new();
        rig.game.skip_to_wave(6);
        rig.game.view = (1920.0, 1080.0);
        let mut times = Vec::new();
        for frame in 0..60 * 40 {
            let begin = renderfi::time::Instant::now();
            rig.game.autopilot();
            rig.frames(1);
            let list = scene::scene(&rig.game);
            times.push(begin.elapsed().as_micros() as u32);
            if frame % 600 == 0 {
                eprintln!("frame {frame}: wave {}, {} enemies, {} particles, {} commands", rig.game.wave, rig.game.enemies.len(), rig.game.particles.len(), list.len());
            }
            if rig.game.mode == Mode::Over {
                rig.game.restart();
                rig.game.skip_to_wave(6);
                rig.game.view = (1920.0, 1080.0);
            }
        }
        times.sort_unstable();
        let mean = times.iter().map(|&t| t as f64).sum::<f64>() / times.len() as f64;
        eprintln!("frame cost: mean {:.3} ms, 99% {:.3} ms, max {:.3} ms", mean / 1000.0, times[times.len() * 99 / 100] as f64 / 1000.0, *times.last().unwrap() as f64 / 1000.0);
    }

    /// What the HUD's style pass costs per frame, and how many nodes it
    /// styles and matches (a `:has()` rule must not restyle the HUD at
    /// each new damage number).
    /// `cargo test --release -p game-hud -- --ignored --nocapture style_cost`
    #[test]
    #[ignore]
    fn style_cost() {
        let mut rig = Rig::new();
        rig.game.skip_to_wave(6);
        rig.game.view = (1920.0, 1080.0);
        let (mut times, mut styled, mut matched) = (Vec::new(), 0usize, 0usize);
        for frame in 0..60 * 40 {
            rig.game.autopilot();
            rig.frames(1);
            let s = rig.hud.ui.stats();
            if frame > 60 {
                times.push(s.style_micros as u32);
                styled += s.styled;
                matched += s.matched;
            }
            if rig.game.mode == Mode::Over {
                rig.game.restart();
                rig.game.skip_to_wave(6);
                rig.game.view = (1920.0, 1080.0);
            }
        }
        let n = times.len();
        times.sort_unstable();
        let mean = times.iter().map(|&t| t as f64).sum::<f64>() / n as f64;
        eprintln!("style: mean {:.1} us, 50% {} us, 95% {} us, 99% {} us; per frame styled {:.1}, matched {:.1}", mean, times[n / 2], times[n * 95 / 100], times[n * 99 / 100], styled as f64 / n as f64, matched as f64 / n as f64);
    }

    /// At no health the game over screen shows the score; Restart starts
    /// again and keeps the best score.
    #[test]
    fn game_over_shows_the_score_and_restarts() {
        let (mut platform, mut app, window) = app();
        app.game.score = 750;
        app.game.damage(1000.0);
        turn(&mut platform, &mut app, vec![]);
        let ui = &app.running.as_ref().unwrap().hud.ui;
        let over = ui.find("over").unwrap();
        assert!(!ui.has_class(over, "hidden"));
        assert_eq!(ui.get(ui.find("over-score").unwrap(), "text").unwrap().as_str(), Some("750"));
        turn(&mut platform, &mut app, vec![key(window, pf::Key::Enter, true, false)]);
        assert_eq!((app.game.mode, app.game.score, app.game.best), (Mode::Play, 0, 750));
        let ui = &app.running.as_ref().unwrap().hud.ui;
        assert!(ui.has_class(ui.find("over").unwrap(), "hidden"));
    }
}
