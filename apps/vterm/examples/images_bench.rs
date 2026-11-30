//! Timing of terminal images: a 3840x2160 picture sent by each protocol
//! and transfer path, through the parser, the decoders (on renderfi's
//! worker threads) and onto the screen.
//!
//!   cargo run --release -p vterm --example images_bench
//!
//! For each path: the bytes on the wire, the parse time (base64 and
//! chunks, fed in 64 KiB pieces like pty reads), the decode time (inflate,
//! PNG, raw to pixels; off the UI thread), and the time to show it (sync
//! and layout of the next frame). The window is 1920x1080 at scale 2, so
//! the picture shows 1:1 on the device.

use renderfi::Ui;
use renderfi::time::Instant;
use vterm::{Vterm, demo};

const W: f32 = 1920.0;
const H: f32 = 1080.0;

/// A 4K picture: gradients with some noise, so it compresses like a photo.
fn photo(w: u32, h: u32) -> Vec<u8> {
    let mut seed = 0x2545_F491u32;
    let mut px = demo::picture(w, h, 0xE0A040);
    for p in px.iter_mut() {
        seed ^= seed << 13;
        seed ^= seed >> 17;
        seed ^= seed << 5;
        *p = p.saturating_add((seed & 7) as u8);
    }
    px
}

struct Run {
    wire: usize,
    parse_ms: f64,
    decode_ms: f64,
    show_ms: f64,
}

/// Feed `bytes` (with `setup` run first), wait for the decode, show it.
fn run(bytes: &[u8], setup: impl FnOnce()) -> Run {
    let mut ui = Ui::with_threads(0);
    let mut vt = Vterm::new(&mut ui, W, H);
    vt.set_scale(&mut ui, 2.0);
    vt.resize(&mut ui, W, H);
    vt.sync(&mut ui);
    ui.update(W, H);
    setup();
    let t = Instant::now();
    for piece in bytes.chunks(64 * 1024) {
        vt.feed(piece);
    }
    let parse_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    vt.sync(&mut ui);
    while ui.images_loading() > 0 {
        std::thread::sleep(std::time::Duration::from_micros(100));
        ui.update(W, H);
    }
    let decode_ms = t.elapsed().as_secs_f64() * 1e3;
    let t = Instant::now();
    vt.sync(&mut ui);
    ui.update(W, H);
    let show_ms = t.elapsed().as_secs_f64() * 1e3;
    assert_eq!(vt.view.images.shown(), 1, "the image is shown");
    for w in ui.take_warnings() {
        eprintln!("warning: {w}");
    }
    Run { wire: bytes.len(), parse_ms, decode_ms, show_ms }
}

fn report(name: &str, payload: usize, pixels: usize, r: Run) {
    let total = r.parse_ms + r.decode_ms + r.show_ms;
    // a file or shared memory: only its name is on the wire
    let rate = if r.wire < 4096 { "name only".to_string() } else { format!("{:>5.0} MB/s", r.wire as f64 / 1e3 / r.parse_ms) };
    println!(
        "{name:<38} {:>5.1} MB wire  parse {:>5.1} ms ({rate:>9})  decode {:>6.1} ms ({:>5.0} Mpx/s)  show {:>4.2} ms  total {:>6.1} ms  [payload {:.1} MB]",
        r.wire as f64 / 1e6,
        r.parse_ms,
        r.decode_ms,
        pixels as f64 / 1e3 / r.decode_ms,
        r.show_ms,
        total,
        payload as f64 / 1e6,
    );
}

fn main() {
    let (w, h) = (3840u32, 2160u32);
    let px = (w * h) as usize;
    let t = Instant::now();
    let rgba = photo(w, h);
    let rgb: Vec<u8> = rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let png = demo::png(w, h, &rgba);
    let z_rgba = demo::zlib_compress(&rgba);
    let z_rgb = demo::zlib_compress(&rgb);
    let z_png = demo::zlib_compress(&png);
    println!("made the test data in {:.0} ms: PNG {:.1} MB, zlib RGBA {:.1} MB, zlib RGB {:.1} MB", t.elapsed().as_secs_f64() * 1e3, png.len() as f64 / 1e6, z_rgba.len() as f64 / 1e6, z_rgb.len() as f64 / 1e6);
    println!("{w}x{h}, window {W}x{H} at scale 2 (the image shows 1:1 on the device)\n");

    let keys = |k: &str| format!("a=T,q=2,{k}");
    report("kitty f=100 PNG, chunked", png.len(), px, run(&demo::kitty_chunks(&keys("f=100"), &png), || {}));
    report("kitty f=100 PNG + o=z, chunked", z_png.len(), px, run(&demo::kitty_chunks(&keys("f=100,o=z"), &z_png), || {}));
    report("kitty f=32 RGBA, chunked", rgba.len(), px, run(&demo::kitty_chunks(&keys(&format!("f=32,s={w},v={h}")), &rgba), || {}));
    report("kitty f=32 RGBA + o=z, chunked", z_rgba.len(), px, run(&demo::kitty_chunks(&keys(&format!("f=32,s={w},v={h},o=z")), &z_rgba), || {}));
    report("kitty f=24 RGB + o=z, chunked", z_rgb.len(), px, run(&demo::kitty_chunks(&keys(&format!("f=24,s={w},v={h},o=z")), &z_rgb), || {}));

    // files and shared memory: the payload is only the name
    let dir = std::env::temp_dir();
    let file = dir.join("vterm-bench-tty-graphics-protocol.png");
    let cmd = |k: &str, path: &str| demo::kitty_chunks(&keys(k), path.as_bytes());
    let file_s = file.to_string_lossy().to_string();
    report("kitty t=f PNG file", png.len(), px, run(&cmd("f=100,t=f", &file_s), || std::fs::write(&file, &png).unwrap()));
    report("kitty t=t PNG temp file", png.len(), px, run(&cmd("f=100,t=t", &file_s), || std::fs::write(&file, &png).unwrap()));
    assert!(!file.exists(), "the temp file was deleted");
    if cfg!(target_os = "linux") {
        let shm = std::path::Path::new("/dev/shm/vterm-bench");
        report("kitty t=s RGBA shared memory", rgba.len(), px, run(&cmd(&format!("f=32,s={w},v={h},t=s"), "/vterm-bench"), || std::fs::write(shm, &rgba).unwrap()));
        report("kitty t=s RGBA + o=z shared memory", z_rgba.len(), px, run(&cmd(&format!("f=32,s={w},v={h},t=s,o=z"), "/vterm-bench"), || std::fs::write(shm, &z_rgba).unwrap()));
        let _ = std::fs::remove_file(shm);
    }
    let _ = std::fs::remove_file(&file);
    report("iTerm2 OSC 1337 PNG", png.len(), px, run(&demo::iterm_image("", &png), || {}));

    // sixel is a slow format: a 1280x720 picture
    let (sw, sh) = (1280u32, 720u32);
    let six = demo::sixel(sw, sh, &photo(sw, sh));
    let r = run(&six, || {});
    report("sixel 1280x720 (decoded while parsed)", six.len(), (sw * sh) as usize, r);
}
