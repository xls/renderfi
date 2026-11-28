//! A game HUD on core renderfi: no rf-widgets, no developer tools.
//!
//!   cargo run --release -p game-hud
//!   RF_AUTOCLOSE_MS=3000 cargo run --release -p game-hud   # closes itself
//!   RF_PLATFORM=headless RF_AUTOCLOSE_MS=1000 ...           # no window at all
//!   cargo run --release -p game-hud -- --shots out/game_hud # PNGs, no window
//!
//! The game owns the loop. Each turn it
//! 1. reads the window's events (Escape pauses, Tab opens the inventory,
//!    Q E R use abilities, Space fires, the arrows and Enter work the
//!    menus; the pointer goes to the HUD, whose menus send actions),
//! 2. moves its world in fixed ticks of 1/60 s, however fast frames come,
//! 3. draws its own scene first (scene.rs: a night sky over a grid floor),
//!    as a display list into the render target `scene` (the GPU renderer
//!    fills the texture, the CPU renderer the pixels),
//! 4. copies its state into the HUD (hud.rs; only what changed),
//! 5. draws the frame: the scene under the HUD.
//!
//! The HUD is markup and CSS (hud.rfml, hud.css): shield and health bars,
//! ammo, objectives, a compass, a minimap, a kill feed, damage numbers, a
//! crosshair, a pause menu and an inventory. Its one native widget is the
//! cooldown dial (dial.rs). The C version of the same loop is
//! examples/c/game_hud.c.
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

/// The window, its renderer and the HUD, made in `init`.
struct Running {
    window: pf::Window,
    renderer: rf_app::Renderer,
    hud: Hud,
    close_at: Option<Instant>,
    start: Instant,
    simulated: f64,
    next_frame: Instant,
}

/// The game for `rf_app::run`. The game still owns its loop: `run` only
/// calls its parts, one turn at a time (in a browser the page does).
struct App {
    game: Game,
    running: Option<Running>,
    /// Why the loop ended, when it ended with an error.
    failed: Rc<RefCell<Option<Error>>>,
}

impl App {
    /// One frame: steps 2 to 5 of the loop (see the top of this file).
    fn draw(&mut self) -> Result<(), Error> {
        let (game, Some(r)) = (&mut self.game, &mut self.running) else { return Ok(()) };
        // 2. fixed ticks: the world moves the same at any frame rate
        let elapsed = r.start.elapsed().as_secs_f64();
        while r.simulated + TICK <= elapsed {
            game.tick(TICK);
            r.simulated += TICK;
        }
        // 3. the game's scene, into the render target under the HUD
        let (pw, ph) = r.window.physical_size();
        let scale = r.window.scale();
        let (w, h) = (pw as f32 / scale, ph as f32 / scale);
        draw_scene(&mut r.hud, game, w, h, scale)?;
        // 4. the HUD follows the game
        r.hud.update(game)?;
        // 5. the frame: scene, then HUD
        if let Err(e) = r.renderer.draw(&mut r.hud.ui, &mut r.window, pw, ph, scale) {
            eprintln!("game-hud: render failed: {e}");
        }
        Ok(())
    }
}

impl rf_app::App for App {
    fn init(&mut self, platform: &mut pf::Platform) -> Result<(), pf::Error> {
        let desc = pf::WindowDesc { title: "Game HUD".into(), width: 1280, height: 720, app_id: "renderfi.game-hud".into(), ..Default::default() };
        let window = platform.create_window(&desc)?;
        let renderer = rf_app::Renderer::new(&window);
        eprintln!("game-hud: {}", renderer.name());
        let failed = |e: Error| pf::Error(e.to_string());
        let mut hud = Hud::new().map_err(failed)?;
        hud.set_reduced_motion(platform.appearance().reduced_motion).map_err(failed)?;
        let now = Instant::now();
        let close_at = rf_app::auto_close().map(|d| now + d);
        self.running = Some(Running { window, renderer, hud, close_at, start: now, simulated: 0.0, next_frame: now });
        Ok(())
    }

    // 1. events: the game's keys first, the pointer to the HUD
    fn event(&mut self, _platform: &mut pf::Platform, event: pf::Event) -> Flow {
        let (game, Some(r)) = (&mut self.game, &mut self.running) else { return Flow::Exit };
        match &event {
            pf::Event::CloseRequested { .. } => return Flow::Exit,
            pf::Event::Key { key, pressed: true, repeat, .. } => {
                if !game.key(key, *repeat) {
                    return Flow::Exit;
                }
            }
            _ => {
                if let Some(input) = rf_app::map_event(&event) {
                    for action in r.hud.ui.input(input) {
                        if !pointer(&r.hud, &action, game) {
                            return Flow::Exit;
                        }
                    }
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
    let failed = Rc::new(RefCell::new(None));
    rf_app::run(App { game: Game::new(), running: None, failed: failed.clone() })?;
    failed.take().map_or(Ok(()), Err)
}

/// Draw the game's scene into the render target, at the window's size.
fn draw_scene(hud: &mut Hud, game: &Game, w: f32, h: f32, scale: f32) -> Result<(), Error> {
    hud.viewport = (w, h);
    let (pw, ph) = (((w * scale) as u32).max(1), ((h * scale) as u32).max(1));
    hud.ui.create_target("scene", pw, ph);
    hud.ui.render_to_target("scene", scene::scene(w, h, game.time, game.heading), scale, 0xFF000000)?;
    Ok(())
}

/// An action from the pointer: a menu entry or an inventory slot. False: quit.
fn pointer(hud: &Hud, action: &renderfi::Action, game: &mut Game) -> bool {
    match (&*action.name, action.event) {
        ("menu", "enter") => game.menu = hud.menu_index(action.node).unwrap_or(game.menu),
        ("slot", "enter" | "click") => game.slot = hud.slot_index(action.node).unwrap_or(game.slot),
        (name, "click") => return game.menu_action(name),
        _ => {}
    }
    true
}

// (the feature `shots`: the CPU renderer, not in the web build)
#[cfg(all(feature = "shots", not(target_arch = "wasm32")))]
/// What happens in a screenshot run, at a time in seconds.
enum Step {
    Shoot(bool),
    Kill(bool),
    Damage(f64),
    Key(pf::Key),
}

// (the feature `shots`: the CPU renderer, not in the web build)
#[cfg(all(feature = "shots", not(target_arch = "wasm32")))]
/// A screenshot run: steps at times in seconds.
type Script<'a> = &'a [(f64, Step)];

// (the feature `shots`: the CPU renderer, not in the web build)
#[cfg(all(feature = "shots", not(target_arch = "wasm32")))]
/// `--shots DIR`: play short scripted scenes on a fixed clock and save the
/// last frame of each as a PNG (CPU renderer, no window), at 1280 x 720
/// and 1920 x 1080. For looking at the HUD without running the game.
fn shots(dir: &std::path::Path) -> Result<(), Error> {
    use Step::*;
    use pf::Key::*;
    let fight: Script = &[
        (0.5, Key(Char('r'))),
        (1.2, Kill(false)),
        (2.0, Damage(70.0)),
        (2.4, Key(Char('e'))),
        (2.6, Kill(true)),
        (3.6, Key(Char('q'))),
        (4.4, Damage(75.0)),
        (4.8, Kill(false)),
        (5.3, Shoot(false)),
        (5.45, Shoot(false)),
        (5.55, Damage(40.0)),
        (5.62, Shoot(true)),
        (5.8, Shoot(false)),
    ];
    let calm: Script = &[(1.0, Kill(false)), (2.3, Shoot(false)), (2.6, Shoot(false))];
    let pause: Script = &[(1.0, Damage(40.0)), (1.5, Key(Escape)), (1.8, Key(Down)), (2.0, Key(Down))];
    let inventory: Script = &[(1.0, Key(Tab)), (1.3, Key(Right)), (1.6, Key(Down))];
    let scenes: [(&str, Script, f64); 4] = [("calm", calm, 3.0), ("fight", fight, 5.9), ("pause", pause, 2.6), ("inventory", inventory, 2.6)];
    std::fs::create_dir_all(dir)?;
    for (w, h) in [(1280u32, 720u32), (1920, 1080)] {
        for (name, script, end) in &scenes {
            let mut hud = Hud::new()?;
            let mut game = Game::new();
            game.demo = false;
            let mut next = 0;
            let frames = (end / TICK).round() as usize;
            for frame in 0..=frames {
                let t = frame as f64 * TICK;
                while let Some((_, step)) = script.get(next).filter(|(at, _)| *at <= t) {
                    match step {
                        Shoot(crit) => game.shoot(*crit),
                        Kill(crit) => game.kill(*crit),
                        Damage(amount) => game.damage(*amount),
                        Key(key) => _ = game.key(key, false),
                    }
                    next += 1;
                }
                game.tick(TICK);
                hud.ui.set_time(t);
                hud.viewport = (w as f32, h as f32);
                hud.update(&mut game)?;
                hud.ui.update(w as f32, h as f32);
            }
            draw_scene(&mut hud, &game, w as f32, h as f32, 1.0)?;
            let path = dir.join(format!("{name}-{w}x{h}.png"));
            hud.ui.render_to_image(&path, &renderfi::ImageOptions::new(w, h))?;
            for warning in hud.ui.take_warnings() {
                eprintln!("game-hud: {warning}");
            }
            println!("{}", path.display());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rf_app::App as _;

    /// A key behind a flood of pointer motion is handled in the same turn
    /// of the loop, and the frame of that turn shows it.
    #[test]
    fn escape_behind_a_flood_of_motion_pauses_in_one_turn() {
        let mut platform = pf::Platform::headless();
        let mut app = App { game: Game::new(), running: None, failed: Rc::new(RefCell::new(None)) };
        app.init(&mut platform).unwrap();
        let window = app.running.as_ref().unwrap().window.id();
        for i in 0..5000 {
            platform.inject(pf::Event::PointerMoved { window, x: (i % 1000) as f32, y: 300.0 });
        }
        let key = |key, repeat| pf::Event::Key { window, key, pressed: true, repeat, mods: pf::Modifiers::default() };
        platform.inject(key(pf::Key::Escape, false));
        // one turn, as `rf_app::run` makes it
        for event in platform.wait_events(Some(Duration::ZERO)) {
            assert_eq!(app.event(&mut platform, event), Flow::Continue);
        }
        assert!(app.game.paused);
        assert_eq!(app.frame(&mut platform), Flow::Continue);
        // a held Escape repeats: the game stays paused
        for _ in 0..5 {
            platform.inject(key(pf::Key::Escape, true));
        }
        for event in platform.wait_events(Some(Duration::ZERO)) {
            app.event(&mut platform, event);
        }
        assert!(app.game.paused);
    }
}
