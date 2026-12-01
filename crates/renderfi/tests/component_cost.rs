//! What a component with no node of its own costs against the same
//! markup written out: the same number of nodes, always, and a few bytes
//! per use (the note of the use, for warnings and tools). The avatar of
//! the port (docs/design/components-unscoped.md, part 10), 5 000 times.
//!
//!   cargo test --release -p renderfi --test component_cost -- --nocapture
//!
//! The times are printed, not checked (they change with the machine).

use renderfi::{Row, Ui};
use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicIsize, Ordering};

/// Counts the bytes in use (one test runs in this binary).
struct Counting;
static LIVE: AtomicIsize = AtomicIsize::new(0);
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        LIVE.fetch_add(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        LIVE.fetch_sub(layout.size() as isize, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        LIVE.fetch_add(new_size as isize - layout.size() as isize, Ordering::Relaxed);
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

const N: usize = 5000;
/// Bytes a use may cost more than the markup written out.
const BYTES_PER_USE: f64 = 128.0;

const CSS: &str = "<style>
.list { flex-direction: column }
.row { flex-direction: row; gap: 4 }
.row > :first-child { margin-left: 2 }
.row .avatar { width: 40; height: 40 }
.avatar-inner + .avatar-ring { border-width: 1 }
.row:has(.avatar-initials) { padding: 1 }
.name { font-weight: bold }
</style>";

const AVATAR: &str = r#"<component name="avatar" props="initial size:int=40">
  <box class="avatar" style={"width: " + size + "; height: " + size}><box class="avatar-inner"><text class="avatar-initials">{initial}</text></box><box class="avatar-ring"/></box>
</component>"#;

struct Cost {
    nodes: usize,
    bytes: f64,
    load: f64,
    first: f64,
    idle: f64,
    bindings: usize,
}

fn ms(f: &mut dyn FnMut()) -> f64 {
    let t = renderfi::time::Instant::now();
    f();
    t.elapsed().as_secs_f64() * 1000.0
}

fn run(name: &str, page: &str, rows: bool) -> Cost {
    let before = LIVE.load(Ordering::Relaxed);
    let mut ui = Ui::with_threads(1);
    let load = ms(&mut || {
        let r = ui.load_markup(page).unwrap_or_else(|e| panic!("{name}: {e:#?}"));
        ui.set_root(r).unwrap();
        if rows {
            ui.set_list("people", (0..N).map(|i| Row::new(format!("k{i}")).with("initial", format!("A{i}"))).collect());
        }
    });
    let first = ms(&mut || {
        ui.update(800.0, 600.0);
    });
    let nodes = ui.context().tree().len();
    let bytes = (LIVE.load(Ordering::Relaxed) - before) as f64 / N as f64;
    let idle = ms(&mut || {
        for _ in 0..100 {
            ui.update(800.0, 600.0);
        }
    }) / 100.0;
    let bindings = ui.binding_count();
    assert_eq!(ui.take_warnings(), Vec::<String>::new(), "{name}");
    println!("{name:22} nodes {nodes:6}  load {load:7.2} ms  first update {first:7.2} ms  idle frame {idle:.4} ms  {bytes:6.0} bytes per row  {bindings} bindings");
    Cost { nodes, bytes, load, first, idle, bindings }
}

#[test]
fn a_use_costs_what_the_markup_written_out_costs() {
    let written = |i: &str| format!(r#"<box class="avatar" style="width: 40; height: 40"><box class="avatar-inner"><text class="avatar-initials">{i}</text></box><box class="avatar-ring"/></box>"#);
    // 1. in the markup, N times
    let mut out = format!("<box class=\"list\">{CSS}");
    let mut used = format!("<box class=\"list\">{CSS}{AVATAR}");
    for i in 0..N {
        out.push_str(&format!(r#"<box class="row">{}<text class="name">N{i}</text></box>"#, written(&format!("A{i}"))));
        used.push_str(&format!(r#"<box class="row"><avatar initial="A{i}"/><text class="name">N{i}</text></box>"#));
    }
    out.push_str("</box>");
    used.push_str("</box>");
    // 2. in the rows of a list
    let rows_out = format!(r#"<box class="list">{CSS}<repeat each={{people}}><box class="row">{}<text class="name">N</text></box></repeat></box>"#, written("{item.initial}"));
    let rows_used = format!(r#"<box class="list">{CSS}{AVATAR}<repeat each={{people}}><box class="row"><avatar initial={{item.initial}}/><text class="name">N</text></box></repeat></box>"#);

    // (twice: the first run warms the allocator and the caches)
    let mut last = None;
    for _ in 0..2 {
        let a = run("written out", &out, false);
        let b = run("component", &used, false);
        let c = run("written out, in rows", &rows_out, true);
        let d = run("component, in rows", &rows_used, true);
        println!();
        last = Some((a, b, c, d));
    }
    let (a, b, c, d) = last.unwrap();
    assert_eq!(b.nodes, a.nodes, "a use makes no node");
    assert_eq!(d.nodes, c.nodes, "a use in a row makes no node");
    assert_eq!((b.bindings, d.bindings), (a.bindings, c.bindings), "a constant prop makes no binding; a path makes the binding of the markup written out");
    assert!(b.bytes - a.bytes <= BYTES_PER_USE, "a use costs {:.0} bytes more than the markup written out (the budget is {BYTES_PER_USE})", b.bytes - a.bytes);
    assert!(d.bytes - c.bytes <= BYTES_PER_USE, "a use in a row costs {:.0} bytes more than the markup written out (the budget is {BYTES_PER_USE})", d.bytes - c.bytes);
    // (printed for the eye; an idle frame does no work per use)
    let _ = (a.load, b.load, c.first, d.first, a.idle, b.idle);
}
