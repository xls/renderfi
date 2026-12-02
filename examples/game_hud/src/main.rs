//! A small game on core renderfi: no rf-widgets, no developer tools.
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
//! - Q: overdrive (faster, and the weapon fires faster and hits harder for
//!   5 seconds). E: pulse (hurts and pushes back the enemies near you).
//!   Space: dash (a quick dodge; nothing hits you while you dash). Each
//!   has a cooldown, which its dial shows.
//! - Enemies come in waves and drop pickups: ammo, medkits, shield cells,
//!   charge cells and weapons. Tab or I opens the inventory: the arrows
//!   and Enter, or the mouse, use an item or take a weapon in hand. 1, 2
//!   and 3 change the weapon too.
//! - Escape pauses (Resume, Restart, Quit). At no health the game is over;
//!   the best score stays while the program runs.
//!
//! The game owns the loop. Each turn it
//! 1. reads the window's events (the keys and the mouse go to the game;
//!    the pointer also goes to the HUD, whose menus send actions),
//! 2. moves its world in fixed ticks of 1/60 s, however fast frames come,
//! 3. draws its own scene first (scene.rs: the arena from above), as a
//!    display list into the render target `scene` (the GPU renderer fills
//!    the texture, the CPU renderer the pixels),
//! 4. copies its state into the HUD (hud.rs; only what changed),
//! 5. draws the frame: the scene under the HUD.
//!
//! The HUD is markup and CSS (hud.rfml, hud.css): shield and health bars,
//! ammo and reload, wave, score and combo, a compass, a minimap, a kill
//! feed, damage numbers, a crosshair at the pointer, a pause menu, a game
//! over screen and an inventory. Its one native widget is the cooldown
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

mod dial;
mod game;
mod hud;
mod scene;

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
        // 4. the HUD follows the game
        r.hud.update(game)?;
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
        hud.set_reduced_motion(platform.appearance().reduced_motion).map_err(failed)?;
        let now = Instant::now();
        let close_at = rf_app::auto_close().map(|d| now + d);
        let cursor = pf::CursorIcon::Default;
        self.running = Some(Running { window, renderer, hud, close_at, start: now, simulated: 0.0, next_frame: now, cursor, times: Vec::new() });
        Ok(())
    }

    // 1. events: keys and the mouse to the game, the pointer also to the HUD
    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let (game, Some(r)) = (&mut self.game, &mut self.running) else { return Flow::Exit };
        match &event {
            pf::Event::CloseRequested { .. } => return Flow::Exit,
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
                game.button(*pressed);
            }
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
            for action in r.hud.ui.input(input) {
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
        match self.draw() {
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
    rf_app::run(App { game: Game::new(SEED), demo, running: None, failed: failed.clone() })?;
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
    use game::Item;
    use pf::Key::*;
    let fight: Script = &[(0.0, Wave(3)), (0.0, Bot(true)), (4.0, Damage(40.0)), (7.6, Damage(25.0))];
    let overdrive: Script = &[(0.0, Wave(2)), (0.0, Bot(true)), (5.0, Key(Char('q'))), (5.6, Key(Char('q')))];
    let inventory: Script = &[(0.0, Bot(true)), (5.0, Give(Item::ShieldCell)), (5.0, Give(Item::Weapon(1))), (5.0, Give(Item::ChargeCell)), (5.2, Key(Tab)), (5.4, Key(Right)), (5.6, Key(Right))];
    let pause: Script = &[(0.0, Wave(2)), (0.0, Bot(true)), (4.0, Damage(70.0)), (4.5, Key(Escape)), (4.8, Key(Down))];
    let over: Script = &[(0.0, Wave(4)), (0.0, Bot(true)), (6.0, Damage(500.0))];
    let scenes: [(&str, Script, f64); 5] = [("fight", fight, 8.0), ("overdrive", overdrive, 6.0), ("inventory", inventory, 6.0), ("pause", pause, 5.2), ("gameover", over, 6.8)];
    std::fs::create_dir_all(dir)?;
    for (w, h) in [(1280u32, 720u32), (1920, 1080)] {
        for (name, script, end) in &scenes {
            let mut hud = Hud::new()?;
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
        let mut app = App { game: Game::new(SEED), demo: false, running: None, failed: Rc::new(RefCell::new(None)) };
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
        app.frame(platform)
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

    /// Q starts overdrive; over the next frames the dial shows the
    /// cooldown filling up and the time of the effect running out.
    #[test]
    fn the_overdrive_dial_shows_its_cooldown() {
        let mut rig = Rig::new();
        rig.frames(2);
        let dial = rig.hud.dials[0];
        assert_eq!(rig.get(dial, "progress").as_f32(), Some(1.0));
        rig.game.key(&pf::Key::Char('q'), false);
        rig.frames(1);
        let first = rig.get(dial, "progress").as_f32().unwrap();
        assert!(first < 0.01);
        assert!(rig.get(dial, "active").as_f32().unwrap() > 0.95);
        let mut last = first;
        for _ in 0..5 {
            rig.frames(60);
            let p = rig.get(dial, "progress").as_f32().unwrap();
            assert!(p > last, "{p} after {last}");
            last = p;
        }
        assert!((last - 5.0 / 15.0).abs() < 0.01, "{last}");
        assert_eq!(rig.get(dial, "active").as_f32(), Some(0.0), "overdrive is over");
        assert_eq!(rig.get(dial, "seconds").as_f32(), Some(10.0));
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
