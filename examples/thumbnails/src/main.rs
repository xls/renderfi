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
//! decode threads, `--frames N` scroll frames of the bench (600), `--gpu`
//! draws the bench with the GPU renderer (into a texture) instead of the
//! CPU one.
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
use std::time::Duration;
use renderfi::time::Instant;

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
    gpu: bool,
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
            gpu: args.iter().any(|a| a == "--gpu"),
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
            format!(r#"<box id="grid" class="grid"><repeat each={{rows}} item-size="{}" style="flex-direction: column"><box class="row" style="height: {}">{cells}</box></repeat></box>"#, THUMB.1 + GAP, THUMB.1 + GAP)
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
    let mut painter = Painter::new(o.gpu, pw, ph, o.scale);
    let frame = |ui: &mut Ui, painter: &mut Painter| {
        ui.update(W, H);
        painter.draw(ui);
    };
    frame(&mut ui, &mut painter);
    let first = t0.elapsed();
    // first frame with every picture on screen
    loop {
        let srcs = on_screen(&ui, grid, o);
        if !srcs.is_empty() && missing(&ui, &srcs) == 0 {
            break;
        }
        assert!(t0.elapsed() < Duration::from_secs(60), "pictures did not load");
        std::thread::sleep(Duration::from_micros(200));
        frame(&mut ui, &mut painter);
    }
    let complete = t0.elapsed();
    let shown = on_screen(&ui, grid, o).len();
    println!("layout {:?}, {} pictures on screen, scale {}, drawn by {}", o.layout, shown, o.scale, painter.name());
    println!("first frame: {:.1} ms; every picture on screen: {:.1} ms (decodes so far: {})", ms(first), ms(complete), ui.image_stats().decodes);

    // scroll down at 2400 px a second (40 px a frame at 60 fps), as a fast flick
    let mut times = Vec::with_capacity(o.frames);
    let mut gaps = 0usize;
    let mut gap_frames = 0usize;
    for k in 0..o.frames {
        let t = Instant::now();
        ui.set_scroll_offset(grid, 0.0, (k + 1) as f32 * 40.0);
        frame(&mut ui, &mut painter);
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
    wheel(&mut ui, grid, &mut painter);
    // and back to the top in one jump: the dropped pictures come back
    let t = Instant::now();
    ui.set_scroll_offset(grid, 0.0, 0.0);
    frame(&mut ui, &mut painter);
    while missing(&ui, &on_screen(&ui, grid, o)) > 0 {
        assert!(t.elapsed() < Duration::from_secs(60), "pictures did not come back");
        std::thread::sleep(Duration::from_micros(200));
        frame(&mut ui, &mut painter);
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

/// The time of each rf-trace zone of the UI thread: per frame, and the
/// longest one.
fn print_zones(collector: &mut rf_trace::Collector, frames: usize) {
    collector.collect();
    let capture = collector.capture();
    let mut total: Vec<(String, u64, u64)> = Vec::new();
    // (the UI thread made the frame marks)
    let ui_thread = capture.frame_thread.and_then(|i| capture.threads.get(i as usize));
    for zone in ui_thread.iter().flat_map(|t| t.rows.iter().flatten()) {
        let (name, d) = (capture.name(zone.name), zone.duration());
        match total.iter_mut().find(|t| t.0 == name) {
            Some(t) => (t.1, t.2) = (t.1 + d, t.2.max(d)),
            None => total.push((name.to_string(), d, d)),
        }
    }
    total.sort_by_key(|t| std::cmp::Reverse(t.1));
    println!("  zones (UI thread): per frame, longest");
    for (name, ns, max) in total.iter().take(24) {
        println!("    {name:<28} {:>8.1} us {:>8.1} us", *ns as f64 / 1e3 / frames as f64, *max as f64 / 1e3);
    }
}

/// The cache's counters in the title bar.
fn set_status(ui: &mut Ui) {
    let s = ui.image_stats();
    ui.set_data("status", format!("{} decoded, {:.0} of {:.0} MiB, {} waiting", s.decoded, s.bytes as f64 / 1048576.0, s.budget as f64 / 1048576.0, s.queued));
}

/// Draws the bench's frames: with the CPU renderer into a pixel buffer,
/// or (`--gpu`) with the GPU renderer into a texture.
enum Painter {
    Cpu { surface: Surface, damage: Vec<renderfi::PixelRect>, scale: f32 },
    #[cfg(not(target_arch = "wasm32"))]
    Gpu { gpu: Box<rf_app::GpuRenderer>, size: (u32, u32), scale: f32 },
}

impl Painter {
    fn new(gpu: bool, pw: u32, ph: u32, scale: f32) -> Painter {
        #[cfg(not(target_arch = "wasm32"))]
        if gpu {
            // as in a window: new pictures take at most 2 ms of a frame
            let mut options = rf_app::GpuOptions::default();
            options.builder.upload_budget = Some(rf_app::IMAGE_UPLOAD_BUDGET);
            match rf_app::GpuRenderer::new(&options) {
                Ok(g) => return Painter::Gpu { gpu: Box::new(g), size: (pw, ph), scale },
                Err(e) => eprintln!("no GPU ({e}): the CPU renderer draws"),
            }
        }
        let _ = gpu;
        Painter::Cpu { surface: Surface::new(pw, ph), damage: Vec::new(), scale }
    }

    fn name(&self) -> &'static str {
        match self {
            Painter::Cpu { .. } => "the CPU",
            #[cfg(not(target_arch = "wasm32"))]
            Painter::Gpu { .. } => "the GPU",
        }
    }

    /// Draw the UI as it is after `update`.
    fn draw(&mut self, ui: &mut Ui) {
        match self {
            Painter::Cpu { surface, damage, scale } => {
                ui.render_changes_into(surface, *scale, damage);
            }
            #[cfg(not(target_arch = "wasm32"))]
            Painter::Gpu { gpu, size, scale } => {
                ui.set_pixel_scale(*scale);
                let (list, fonts) = ui.prepare_frame(W, H);
                gpu.draw_offscreen(list, fonts, size.0, size.1, *scale, 0xFF00_0000, false).expect("draw");
            }
        }
    }
}

/// Scroll down with a mouse wheel for 2 seconds of 60 Hz frames: a notch
/// every third frame (20 a second, a fast spin), on the UI clock, so the
/// glides run as they would in a window. Prints the frame times, the
/// largest move of one frame and how many frames laid out again.
fn wheel(ui: &mut Ui, grid: NodeId, painter: &mut Painter) {
    use renderfi::{Input, ScrollSource};
    let frames = 120;
    let start = ui.now();
    ui.input(Input::PointerMove { x: W / 2.0, y: H / 2.0 });
    let (mut times, mut updates, mut steps, mut relayouts) = (Vec::new(), Vec::new(), Vec::new(), 0);
    let first = ui.scroll_offset(grid).1;
    let mut last = first;
    // RF_LOAD_TRACE=1: the rf-trace zones of the UI thread in these frames
    let mut collector = rf_util::env::on("RF_LOAD_TRACE").then(|| {
        rf_trace::set_enabled(true);
        rf_trace::set_thread_name("ui");
        rf_trace::Collector::new(60.0)
    });
    for k in 0..frames {
        ui.set_time(start + k as f64 / 60.0);
        let t = Instant::now();
        // a notch every third frame for 1.5 s, then the glide ends
        if k % 3 == 0 && k < 90 {
            ui.input(Input::Scroll { dx: 0.0, dy: 48.0, source: ScrollSource::Wheel });
        }
        // the title bar shows the cache's counters, as in the window
        set_status(ui);
        let stats = ui.update(W, H);
        updates.push(ms(t.elapsed()));
        painter.draw(ui);
        times.push(ms(t.elapsed()));
        relayouts += usize::from(stats.relayout);
        let y = ui.scroll_offset(grid).1;
        steps.push((y - last) as f64);
        last = y;
        rf_trace::frame_mark();
        std::thread::sleep(Duration::from_secs_f64((16.7 - ms(t.elapsed())).max(0.0) / 1000.0));
    }
    ui.use_real_time();
    if let Some(c) = &mut collector {
        print_zones(c, frames);
        rf_trace::set_enabled(false);
    }
    println!(
        "wheel: {frames} frames, {:.0} px; frame time p50 {:.2} ms, p95 {:.2}, max {:.2} (update p50 {:.2}, max {:.2}); frames that laid out again: {relayouts}",
        last - first,
        percentile(&times, 0.5),
        percentile(&times, 0.95),
        percentile(&times, 1.0),
        percentile(&updates, 0.5),
        percentile(&updates, 1.0)
    );
    // while notches come (after the first few frames): how even the motion is
    let steady = &steps[10..90];
    println!("  move per frame while the wheel turns: min {:.1} px, p50 {:.1}, max {:.1}", percentile(steady, 0.0), percentile(steady, 0.5), percentile(steady, 1.0));
}

/// The grid in a window. Scroll with the wheel or the scrollbar.
fn window(o: &Options) {
    use rf_platform as pf;
    let photos = Photos::generate(KINDS);
    let mut platform = pf::Platform::new().expect("no window system");
    let desc = pf::WindowDesc { title: "thumbnails".into(), width: W as u32, height: H as u32, app_id: "renderfi.thumbnails".into(), fullscreen: cfg!(target_os = "android"), ..Default::default() };
    // The window draws in step with the display (its frame clock): one
    // frame per display frame while the view glides, and each frame shows
    // where the view is when the frame is on the screen. So the scrolling
    // moves the same distance in every frame.
    let mut win = rf_app::AppWindow::open(&mut platform, &desc, make_ui(photos, o), None).expect("window");
    // finished decodes wake the loop
    let waker = platform.waker();
    win.ui.set_wake_callback(move || waker.wake());
    let close_at = rf_app::auto_close().map(|d| Instant::now() + d);
    loop {
        let timeout = [win.timeout(), close_at.map(|t| t.saturating_duration_since(Instant::now()))].into_iter().flatten().min();
        for event in platform.wait_events(timeout) {
            if let pf::Event::CloseRequested { .. } = event {
                return;
            }
            win.event(&event);
        }
        if close_at.is_some_and(|t| Instant::now() >= t) {
            return;
        }
        set_status(&mut win.ui);
        win.draw();
    }
}

/// On iOS UIKit starts first and then runs the app's code
/// (`rf_platform::launch`); elsewhere this just calls it.
fn main() {
    rf_platform::launch(app_main);
}

fn app_main() {
    let o = Options::parse();
    if o.bench { bench(&o) } else { window(&o) }
}
