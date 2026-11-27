//! A photo grid: 10,000 pictures in plain `<image>` nodes. There is no
//! thumbnail widget: a flex-wrap box (or a virtual list of rows) of image
//! nodes is fast because the image cache decodes each picture at the size
//! it is shown at, the ones on screen first, and keeps the decoded pixels
//! within a memory budget (docs/guide/assets.md, "Many pictures").
//!
//!   cargo run --release -p thumbnails                      # a window
//!   cargo run --release -p thumbnails -- --bench           # no window: the bench
//!   cargo run --release -p thumbnails -- --bench --list    # rows of a virtual list
//!
//! Options: `--count N` pictures (10000), `--scale S` device pixels per
//! logical pixel (1), `--budget MIB` for the cache (128), `--threads N`
//! decode threads, `--frames N` scroll frames of the bench (600).
//!
//! The pictures are made at start (photos.rs): 48 landscapes of camera
//! size (1600 x 1200, 1200 x 1600, 1920 x 1080) as JPEG files in memory;
//! photo n is file n % 48, read and decoded on its own.
//!
//! The bench draws with the CPU renderer into a pixel buffer, 1280 x 800,
//! and prints:
//! - the time to the first frame and to the first frame with every
//!   picture on screen decoded;
//! - the time of each scroll frame (update and drawing; decodes run on
//!   other threads meanwhile), and how many pictures on screen were still
//!   placeholders in those frames;
//! - the peak memory of the process and of the cache, and the decode,
//!   eviction and cancel counts;
//! - one JPEG decoded at full size and at thumbnail size, for scale.

mod photos;

use photos::Photos;
use renderfi::{NodeId, Surface, Ui};
use std::time::{Duration, Instant};

const W: f32 = 1280.0;
const H: f32 = 800.0;
/// A thumbnail and the gap between thumbnails, in logical pixels.
const THUMB: (f32, f32) = (150.0, 112.0);
const GAP: f32 = 8.0;
/// Thumbnails per row in the virtual list.
const PER_ROW: usize = 8;
/// Different picture files behind the photos.
const KINDS: usize = 48;

const CSS: &str = r#"
.app { width: 100%; height: 100%; flex-direction: column; background-color: #15171a; color: #d8dbe0; font-size: 13 }
.bar { height: 36; padding: 0 12; flex-direction: row; align-items: center; gap: 16; flex-shrink: 0 }
.title { font-size: 15; font-weight: bold }
.grid { flex-grow: 1; overflow: scroll; padding: 8 }
.wrap { flex-direction: row; flex-wrap: wrap; gap: 8; align-content: flex-start }
.row { flex-direction: row; gap: 8 }
.thumb { width: 150; height: 112; border-radius: 6; flex-shrink: 0 }
/* the loading state: a plain tile (a dropped picture shows its blurred preview) */
.thumb:loading { background-color: #2a2d33 }
.thumb:broken { background-color: #5a2a2a }
"#;

/// How the grid is built.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Layout {
    /// One flex-wrap box with a node per picture.
    Wrap,
    /// A virtual list of rows: only the rows in view are nodes.
    List,
}

struct Options {
    bench: bool,
    layout: Layout,
    count: usize,
    scale: f32,
    budget: usize,
    threads: Option<usize>,
    frames: usize,
}

impl Options {
    fn parse() -> Options {
        let args: Vec<String> = std::env::args().collect();
        let value = |name: &str| args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse::<f64>().ok());
        Options {
            bench: args.iter().any(|a| a == "--bench"),
            layout: if args.iter().any(|a| a == "--list") { Layout::List } else { Layout::Wrap },
            count: value("--count").map_or(10_000, |v| v as usize),
            scale: value("--scale").map_or(1.0, |v| v as f32),
            budget: value("--budget").map_or(128 << 20, |v| (v * 1048576.0) as usize),
            threads: value("--threads").map(|v| v as usize),
            frames: value("--frames").map_or(600, |v| v as usize),
        }
    }
}

/// The UI: a title bar and the grid.
fn make_ui(photos: Photos, o: &Options) -> Ui {
    // region: setup
    let mut ui = Ui::new();
    // `<image src="photos/7.jpg"/>` reads its file from the asset source
    ui.set_assets(photos);
    // decoded pixels the cache keeps (128 MiB by default)
    ui.set_image_budget(o.budget);
    // decode threads (by default the cores, at most 4)
    if let Some(t) = o.threads {
        ui.set_image_threads(t);
    }
    // endregion
    ui.set_stylesheet("app", CSS).expect("css");
    let grid = match o.layout {
        Layout::Wrap => {
            let mut items = String::with_capacity(o.count * 64);
            for i in 0..o.count {
                items += &format!(r#"<image id="p{i}" class="thumb" fit="cover" src="photos/{i}.jpg"/>"#);
            }
            format!(r#"<box id="grid" class="grid wrap">{items}</box>"#)
        }
        Layout::List => {
            let cells: String = (0..PER_ROW).map(|c| format!(r#"<image class="thumb" fit="cover" src={{item.p{c}}}/>"#)).collect();
            format!(r#"<box id="grid" class="grid"><repeat each={{rows}} row-height="{}" style="flex-direction: column"><box class="row" style="height: {}">{cells}</box></repeat></box>"#, THUMB.1 + GAP, THUMB.1 + GAP)
        }
    };
    let markup = format!(r#"<box class="app"><box class="bar"><text class="title">{} photos</text><text text={{status}}/></box>{grid}</box>"#, o.count);
    let root = ui.load_markup(&markup).expect("markup");
    ui.set_root(root).expect("root");
    if o.layout == Layout::List {
        let rows = (0..o.count.div_ceil(PER_ROW))
            .map(|r| {
                let mut row = renderfi::Row::new(r.to_string());
                for c in 0..PER_ROW {
                    let n = r * PER_ROW + c;
                    // past the end: an empty src (a node that shows nothing)
                    row = row.with(format!("p{c}"), if n < o.count { format!("photos/{n}.jpg") } else { String::new() });
                }
                row
            })
            .collect();
        ui.set_list("rows", rows);
    }
    ui
}

/// The srcs of the thumbnails on screen.
fn on_screen(ui: &Ui, grid: NodeId, o: &Options) -> Vec<String> {
    let Some(view) = ui.screen_rect(grid) else { return Vec::new() };
    let inside = |n: NodeId| ui.screen_rect(n).is_some_and(|r| r.y < view.y + view.height && r.y + r.height > view.y);
    let src = |n: NodeId| ui.get(n, "src").ok().and_then(|v| v.as_str().map(str::to_string)).filter(|s| !s.is_empty());
    match o.layout {
        Layout::Wrap => {
            // only the rows near the scroll position
            let cols = (((view.width - 2.0 * GAP + GAP) / (THUMB.0 + GAP)).floor() as usize).max(1);
            let first_row = (ui.scroll_offset(grid).1 / (THUMB.1 + GAP)) as usize;
            let rows = (view.height / (THUMB.1 + GAP)).ceil() as usize + 2;
            let range = first_row.saturating_sub(1) * cols..((first_row + rows) * cols).min(o.count);
            range.filter_map(|i| ui.find(&format!("p{i}"))).filter(|&n| inside(n)).filter_map(src).collect()
        }
        Layout::List => ui.select("image.thumb").unwrap_or_default().into_iter().filter(|&n| inside(n)).filter_map(src).collect(),
    }
}

/// Pictures on screen that are not decoded yet (or show only a preview).
fn missing(ui: &Ui, srcs: &[String]) -> usize {
    srcs.iter().filter(|s| ui.image_pixel_size(s).is_none_or(|(w, h)| w.max(h) <= 8)).count()
}

/// The peak memory of the process (Linux), in MiB.
fn peak_rss_mib() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn percentile(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s.get(((s.len() as f64 - 1.0) * p).round() as usize).copied().unwrap_or(0.0)
}

fn bench(o: &Options) {
    let t = Instant::now();
    let photos = Photos::generate(KINDS);
    println!("pictures: {} photos from {KINDS} JPEG files ({:.1} MiB), made in {:.0} ms", o.count, photos.bytes() as f64 / 1048576.0, ms(t.elapsed()));
    // one picture, decoded whole and at the size of a thumbnail
    let file = photos.file(0).to_vec();
    let reg = renderfi::rf_image::Registry::standard();
    let src = renderfi::rf_image::Source::from_bytes(&file, None);
    let time = |target: Option<(u32, u32)>| {
        let mut opts = renderfi::rf_image::DecodeOptions::default();
        opts.target = target;
        let t = Instant::now();
        let mut img = None;
        for _ in 0..5 {
            img = Some(reg.decode(&src, &opts).expect("decode"));
        }
        let img = img.unwrap();
        (ms(t.elapsed()) / 5.0, img.width(), img.height())
    };
    let (full, fw, fh) = time(None);
    let thumb_px = ((THUMB.0 * o.scale) as u32, (THUMB.1 * o.scale) as u32);
    let (small, sw, sh) = time(Some(thumb_px));
    println!("one JPEG: {fw} x {fh} in {full:.1} ms; at {} x {}: {sw} x {sh} in {small:.1} ms", thumb_px.0, thumb_px.1);

    // the peak memory counts from here: making the pictures is not part of it
    // (Linux: writing 5 to clear_refs sets the peak back to the memory in use)
    let _ = std::fs::write("/proc/self/clear_refs", "5");
    let start_rss = peak_rss_mib().unwrap_or(0.0);
    let t0 = Instant::now();
    let mut ui = make_ui(photos, o);
    let grid = ui.find("grid").expect("grid");
    let (pw, ph) = ((W * o.scale) as u32, (H * o.scale) as u32);
    let mut surface = Surface::new(pw, ph);
    let mut damage = Vec::new();
    let mut frame = |ui: &mut Ui, surface: &mut Surface| {
        ui.update(W, H);
        ui.render_changes_into(surface, o.scale, &mut damage);
    };
    frame(&mut ui, &mut surface);
    let first = t0.elapsed();
    // first frame with every picture on screen
    loop {
        let srcs = on_screen(&ui, grid, o);
        if !srcs.is_empty() && missing(&ui, &srcs) == 0 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "pictures did not load");
        std::thread::sleep(Duration::from_micros(200));
        frame(&mut ui, &mut surface);
    }
    let complete = t0.elapsed();
    let shown = on_screen(&ui, grid, o).len();
    println!("layout {:?}, {} pictures on screen, scale {}", o.layout, shown, o.scale);
    println!("first frame: {:.1} ms; every picture on screen: {:.1} ms (decodes so far: {})", ms(first), ms(complete), ui.image_stats().decodes);

    // scroll down at 2400 px a second (40 px a frame at 60 fps), as a fast flick
    let mut times = Vec::with_capacity(o.frames);
    let mut gaps = 0usize;
    let mut gap_frames = 0usize;
    for k in 0..o.frames {
        let t = Instant::now();
        ui.set_scroll_offset(grid, 0.0, (k + 1) as f32 * 40.0);
        frame(&mut ui, &mut surface);
        times.push(ms(t.elapsed()));
        let m = missing(&ui, &on_screen(&ui, grid, o));
        gaps += m;
        gap_frames += usize::from(m > 0);
        // a display frame is 16.7 ms: decodes go on meanwhile
        std::thread::sleep(Duration::from_secs_f64((16.7 - ms(t.elapsed())).max(0.0) / 1000.0));
    }
    let mean = times.iter().sum::<f64>() / times.len().max(1) as f64;
    println!(
        "scroll: {} frames, {:.0} px; frame time mean {mean:.2} ms, p50 {:.2}, p95 {:.2}, max {:.2}",
        times.len(),
        o.frames as f32 * 40.0,
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        percentile(&times, 1.0)
    );
    println!("  frames with placeholders on screen: {gap_frames} of {} ({gaps} placeholder tiles in all)", times.len());
    // and back to the top in one jump: the dropped pictures come back
    let t = Instant::now();
    ui.set_scroll_offset(grid, 0.0, 0.0);
    frame(&mut ui, &mut surface);
    while missing(&ui, &on_screen(&ui, grid, o)) > 0 {
        assert!(t.elapsed() < Duration::from_secs(60), "pictures did not come back");
        std::thread::sleep(Duration::from_micros(200));
        frame(&mut ui, &mut surface);
    }
    println!("jump back to the top: every picture on screen again in {:.1} ms", ms(t.elapsed()));
    let s = ui.image_stats();
    println!(
        "memory: process {:.0} MiB at the start (the pictures made), peak {:.0} MiB; cache peak {:.1} MiB of {:.0} MiB budget, now {:.1} MiB in {} pictures, previews {:.2} MiB",
        start_rss,
        peak_rss_mib().unwrap_or(0.0),
        s.peak_bytes as f64 / 1048576.0,
        s.budget as f64 / 1048576.0,
        s.bytes as f64 / 1048576.0,
        s.decoded,
        s.preview_bytes as f64 / 1048576.0
    );
    println!(
        "decodes: {} ({:.2} ms each on a worker), evictions {}, cancelled {}, still queued {} (held {})",
        s.decodes,
        s.decode_micros as f64 / 1000.0 / s.decodes.max(1) as f64,
        s.evictions,
        s.cancelled,
        s.queued,
        s.held
    );
    for w in ui.take_warnings() {
        eprintln!("warning: {w}");
    }
}

/// The grid in a window. Scroll with the wheel or the scrollbar.
fn window(o: &Options) {
    use rf_platform as pf;
    let photos = Photos::generate(KINDS);
    let mut platform = pf::Platform::new().expect("no window system");
    let desc = pf::WindowDesc { title: "thumbnails".into(), width: W as u32, height: H as u32, app_id: "renderfi.thumbnails".into(), ..Default::default() };
    let mut window = platform.create_window(&desc).expect("window");
    let mut renderer = rf_app::Renderer::new(&window);
    let mut ui = make_ui(photos, o);
    // finished decodes wake the loop
    let waker = platform.waker();
    ui.set_wake_callback(move || waker.wake());
    let close_at = rf_app::auto_close().map(|d| Instant::now() + d);
    let mut force = true;
    loop {
        let timeout = if ui.is_animating() { Some(Duration::from_millis(8)) } else { ui.next_frame_in().map(Duration::from_secs_f64) };
        for event in platform.wait_events(timeout) {
            match &event {
                pf::Event::CloseRequested { .. } => return,
                pf::Event::Resized { .. } | pf::Event::RedrawRequested { .. } => force = true,
                e => {
                    if let Some(input) = rf_app::map_event(e) {
                        ui.input(input);
                    }
                }
            }
        }
        if close_at.is_some_and(|t| Instant::now() >= t) {
            return;
        }
        let (pw, ph) = window.physical_size();
        let scale = window.scale();
        if pw == 0 || ph == 0 {
            continue;
        }
        let s = ui.image_stats();
        ui.set_data("status", format!("{} decoded, {:.0} of {:.0} MiB, {} waiting", s.decoded, s.bytes as f64 / 1048576.0, s.budget as f64 / 1048576.0, s.queued));
        if ui.needs_render(pw as f32 / scale, ph as f32 / scale) || force {
            force = false;
            if let Err(e) = renderer.draw(&mut ui, &mut window, pw, ph, scale) {
                eprintln!("render failed: {e}");
            }
        }
    }
}

fn main() {
    let o = Options::parse();
    if o.bench { bench(&o) } else { window(&o) }
}
