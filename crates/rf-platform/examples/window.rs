//! Opens a window, draws a moving gradient and a rectangle that follows the
//! pointer, and prints every input event. Escape or the close button quits.
//!
//! The input method is on, with its candidate list at the pointer, so
//! `ImePreedit` events show up when you type with one. Ctrl+C (Cmd+C on
//! macOS) copies a sample text; Ctrl+V (Cmd+V) pastes and prints how long
//! the text is (not the text
//! itself, which may be private).
//!
//! L locks the pointer to the window and frees it again: while locked the
//! cursor is hidden and the mouse moves the gradient (`PointerDelta`).
//!
//! Environment:
//! - `RF_AUTOCLOSE_MS=3000`: quit after that many milliseconds.
//! - `RF_POINTER_LOCK=1`: lock the pointer at the start (with
//!   `RF_AUTOCLOSE_MS`, a check without a person).
//! - `RF_PLATFORM=x11|wayland|macos|headless`: force a backend.
//! - `RF_PLATFORM_LOG=1`: also print what the backend does.
//!
//! Run: `cargo run -p rf-platform --example window`

use std::time::{Duration, Instant};

use rf_platform::{CursorIcon, Event, Key, MouseButton, Platform, WindowDesc, physical_size};

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), rf_platform::Error> {
    let autoclose =
        std::env::var("RF_AUTOCLOSE_MS").ok().and_then(|v| v.parse::<u64>().ok()).map(Duration::from_millis);
    let mut platform = Platform::new()?;
    println!("backend: {:?}", platform.backend());
    // A headless window never gets a close event. Do not run forever.
    let autoclose = match platform.backend() {
        rf_platform::Backend::Headless => Some(autoclose.unwrap_or(Duration::from_secs(1))),
        _ => autoclose,
    };
    let desc = WindowDesc { title: "rf-platform window example".into(), width: 800, height: 500, ..WindowDesc::default() };
    let mut window = platform.create_window(&desc)?;
    println!("window {:?}: size {:?}, handle {:?}", window.id(), window.size(), window.raw_handle());
    window.set_ime_allowed(true);
    if std::env::var_os("RF_POINTER_LOCK").is_some() {
        println!("pointer lock at the start: {}", window.set_pointer_lock(true));
    }

    let start = Instant::now();
    let mut pixels: Vec<u32> = Vec::new();
    let mut pointer: Option<(f32, f32)> = None;
    let mut pressed = false;
    let mut frames = 0u32;
    let mut redraw_events = 0u32;
    let mut pointer_events = 0u32;
    // Raw motion while the pointer is locked: how many events, and their sum.
    let mut deltas = 0u32;
    let mut travel = (0.0f32, 0.0f32);

    'main: loop {
        // With an auto-close time we must wake up for it. Else sleep until
        // something happens.
        let timeout = autoclose.map(|a| a.saturating_sub(start.elapsed()));
        for event in platform.wait_events(timeout) {
            match &event {
                // These two come all the time. Print the first few only.
                Event::RedrawRequested { .. } => {
                    redraw_events += 1;
                    if redraw_events <= 3 {
                        println!("{event:?}");
                    }
                }
                Event::PointerMoved { .. } => {
                    pointer_events += 1;
                    if pointer_events <= 3 {
                        println!("{event:?}");
                    }
                }
                Event::PointerDelta { .. } => {
                    deltas += 1;
                    if deltas <= 3 {
                        println!("{event:?}");
                    }
                }
                Event::Clipboard { text, .. } => {
                    println!("Clipboard: {:?} chars", text.as_ref().map(|t| t.chars().count()));
                }
                _ => println!("{event:?}"),
            }
            match event {
                Event::CloseRequested { .. } => break 'main,
                Event::Key { key: Key::Escape, pressed: true, .. } => break 'main,
                Event::Key { key: Key::Char('c'), pressed: true, mods, .. } if mods.command() => {
                    window.set_clipboard("Hello from rf-platform ✓");
                    println!("copied a sample text");
                }
                Event::Key { key: Key::Char('v'), pressed: true, mods, .. } if mods.command() => {
                    window.request_clipboard();
                }
                Event::PointerMoved { x, y, .. } => {
                    pointer = Some((x, y));
                    window.set_ime_cursor_area(x, y, 1.0, 20.0);
                }
                Event::PointerLeft { .. } => pointer = None,
                Event::Key { key: Key::Char('l'), pressed: true, repeat: false, .. } => {
                    let lock = !window.pointer_locked();
                    println!("pointer lock {lock}: {}", window.set_pointer_lock(lock));
                }
                Event::PointerDelta { dx, dy, .. } => travel = (travel.0 + dx, travel.1 + dy),
                Event::PointerButton { button: MouseButton::Left, pressed: down, .. } => {
                    pressed = down;
                    window.set_cursor(if down { CursorIcon::Grabbing } else { CursorIcon::Crosshair });
                }
                Event::Resized { .. } => window.set_cursor(CursorIcon::Crosshair),
                Event::RedrawRequested { .. } => {
                    let (w, h, scale) = window.size();
                    let (pw, ph) = physical_size(w, h, scale);
                    // a locked pointer has no place: the mouse moves the gradient
                    let pointer = pointer.filter(|_| !window.pointer_locked());
                    draw(&mut pixels, pw, ph, scale, start.elapsed().as_secs_f32() + travel.0 / 60.0, pointer, pressed);
                    window.present(&pixels, pw, ph, pw)?;
                    frames += 1;
                    if frames <= 3 || frames.is_multiple_of(60) {
                        println!("presented frame {frames}: {pw}x{ph} (logical {w}x{h}, scale {scale})");
                    }
                    // Animate: ask for the next frame right away. The
                    // backend paces it to the display.
                    window.request_redraw();
                }
                _ => {}
            }
        }
        if autoclose.is_some_and(|a| start.elapsed() >= a) {
            println!("auto-close after {:?}", start.elapsed());
            break;
        }
    }
    if window.pointer_locked() {
        window.set_pointer_lock(false);
    }
    println!("{deltas} pointer deltas, sum ({}, {})", travel.0, travel.1);
    let secs = start.elapsed().as_secs_f32();
    println!("{frames} frames in {secs:.2} s ({:.1} fps), {redraw_events} redraw events", frames as f32 / secs);
    Ok(())
}

/// Fills `pixels` (`w` x `h`, 0xAARRGGBB, opaque) with a gradient that moves
/// with `t`, and a rectangle around the pointer.
fn draw(pixels: &mut Vec<u32>, w: u32, h: u32, scale: f32, t: f32, pointer: Option<(f32, f32)>, pressed: bool) {
    pixels.resize(w as usize * h as usize, 0);
    let shift = (t * 60.0) as u32;
    for y in 0..h {
        let row = &mut pixels[(y * w) as usize..((y + 1) * w) as usize];
        let g = (y * 255 / h.max(1)) & 0xff;
        for (x, px) in row.iter_mut().enumerate() {
            let r = ((x as u32 + shift) * 255 / w.max(1)) & 0xff;
            let b = (r ^ g) & 0xff;
            *px = 0xff00_0000 | r << 16 | g << 8 | b;
        }
    }
    // The pointer is in logical pixels. The buffer is in physical pixels.
    let Some((px, py)) = pointer else { return };
    let half = (if pressed { 50.0 } else { 30.0 }) * scale;
    let (cx, cy) = (px * scale, py * scale);
    let x0 = (cx - half).max(0.0) as u32;
    let y0 = (cy - half).max(0.0) as u32;
    let x1 = ((cx + half).max(0.0) as u32).min(w);
    let y1 = ((cy + half).max(0.0) as u32).min(h);
    let color = if pressed { 0xffff_3030 } else { 0xffff_ffff };
    for y in y0..y1 {
        for x in x0..x1 {
            pixels[(y * w + x) as usize] = color;
        }
    }
}
