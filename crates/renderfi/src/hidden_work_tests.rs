//! A guard against hidden work. A random page is built twice: once as it
//! is, and once with a lot of extra content that is not on screen (below
//! the fold of a scroll container or of the document, outside a clip, in
//! `display: none`, far away under a transform, in a closed `details` or
//! `dialog`, in hidden tabs, under `content-visibility: hidden`, in boxes
//! that escape a clip to a place far off the page). Then the same frames
//! run on both: an idle frame, pointer moves with a hover, a small change
//! of style in view, scroll frames and animation frames. The work of each
//! frame is counted: nodes styled and laid out, nodes painted, display
//! list commands, pictures placed and decoded, observer checks, nodes the
//! hit test visits, and what the GPU builder makes (draw calls, instances,
//! passes, pictures). The page with the extra content must not do more.
//! An idle frame does no work at all.
//!
//! The pages are written in HTML (the HTML preset) and in renderfi markup.
//! They mix scroll containers, the document scroller, 2D, 3D and moving
//! transforms, layers (opacity, filter, will-change, isolation), boxes
//! lifted with `z-index`, fixed, sticky and absolute boxes (and boxes that
//! escape an overflow clip), `content-visibility`, `visibility: hidden`,
//! pictures, text, intersection observers, animations and transitions.
//!
//! On a failure the test prints the seed, the case, the frame and the
//! counter that grew, every counter that grew, and the smallest page it
//! could find that still fails the same way (with its markup).
//!
//! Hidden work that is known and not fixed yet is left out of the extra
//! content (`known`, with the place to fix and a seed for each).
//!
//! What is left out must not show: a second test draws the pages with a
//! display list that holds every node, and lets the observers measure
//! every node. The pictures and the observer entries are the same.
//!
//!   cargo test --release -p renderfi --lib hidden_work -- --nocapture
//!   RF_CASES=2000 cargo test --release -p renderfi --lib hidden_work
//!   RF_SEED=1234 cargo test --release -p renderfi --lib hidden_work -- --nocapture
//!
//! More switches: `RF_ALL=1` goes on after a failure, `RF_REDUCE=0` prints
//! the page as it is, `RF_FRAMES=2,4` looks at these kinds of frames alone
//! (their numbers in `FRAMES`), `RF_KNOWN=1` puts the known hidden work
//! back, `RF_HW_TRACE=1` prints the numbers of each frame drawn.

use crate::*;
use rf_render::gpu::{BuilderOptions, FrameCounter};
use rf_util::Rng;
use std::borrow::Cow;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

const W: f32 = 480.0;
const H: f32 = 720.0;
const SCALE: f32 = 2.0;
/// Rows of extra content in each place that hides some.
const EXTRA: usize = 120;
/// Rows at the end of the document, below the fold in both pages: what is
/// near the view (a margin for pictures and paint) is the same in both.
const FILLER: usize = 40;

#[derive(Clone)]
struct Mem(Arc<HashMap<String, Vec<u8>>>);

impl AssetSource for Mem {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        self.0.get(path).map(|b| Cow::Borrowed(b.as_slice()))
    }
}

fn pictures() -> Mem {
    let files = (0..4u32)
        .map(|k| {
            let px = (0..48 * 32).map(|i| 0xFF00_0000 | ((i * 7 + k * 40) & 0xFF) << 8 | (k * 50)).collect();
            (format!("p/{k}.jpg"), rf_image::jpeg::encode(&rf_image::ImageBuf::new(48, 32, px).unwrap(), 80).unwrap())
        })
        .collect();
    Mem(Arc::new(files))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Lang {
    Html,
    Markup,
}

/// How a section hides its extra content.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Hide {
    /// Below the fold of a scroll container.
    Scroller,
    /// Below the bottom of an `overflow: hidden` box.
    Clip,
    /// In a `display: none` box.
    None,
    /// In a box moved far away by a transform.
    Far,
    /// In a closed `details` (markup: a `display: none` box).
    Details,
    /// In a closed `dialog` (markup: a `display: none` box).
    Dialog,
    /// In tab panels that are `hidden`.
    Tabs,
    /// Under `content-visibility: hidden`.
    CvHidden,
    /// Absolute boxes that escape an `overflow: hidden` box (its
    /// containing block is above the clip) to a place far left of the page.
    Escape,
}

const HIDES: [Hide; 9] = [Hide::Scroller, Hide::Clip, Hide::None, Hide::Far, Hide::Details, Hide::Dialog, Hide::Tabs, Hide::CvHidden, Hide::Escape];

/// A box around a section, with what makes it special.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Wrap {
    Rotate,
    Persp3d,
    Preserve3d,
    /// A transform that moves (an animation, while the case runs them).
    Spin,
    Opacity,
    Filter,
    WillChange,
    Isolate,
    /// `position: relative; z-index: 3`.
    Lifted,
    Sticky,
    /// A fixed panel at the bottom right, with its own clip.
    Fixed,
    /// `content-visibility: auto`.
    CvAuto,
}

const WRAPS: [Wrap; 12] = [Wrap::Rotate, Wrap::Persp3d, Wrap::Preserve3d, Wrap::Spin, Wrap::Opacity, Wrap::Filter, Wrap::WillChange, Wrap::Isolate, Wrap::Lifted, Wrap::Sticky, Wrap::Fixed, Wrap::CvAuto];

impl Wrap {
    fn class(self) -> &'static str {
        match self {
            Wrap::Rotate => "w w-rot",
            Wrap::Persp3d => "w w-3d",
            Wrap::Preserve3d => "w w-p3d",
            Wrap::Spin => "w w-spin anim",
            Wrap::Opacity => "w w-op",
            Wrap::Filter => "w w-fil",
            Wrap::WillChange => "w w-wc",
            Wrap::Isolate => "w w-iso",
            Wrap::Lifted => "w w-z",
            Wrap::Sticky => "w w-st",
            Wrap::Fixed => "w w-fx",
            Wrap::CvAuto => "w w-cva",
        }
    }
}

/// What the rows of a section have.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
struct Rows {
    picture: bool,
    /// A badge lifted with `z-index` in each row.
    badge: bool,
    /// A `:hover` look, with a transition.
    hover: bool,
    /// A turning transform, while the case runs animations.
    spin: bool,
    /// A fading opacity, while the case runs animations.
    pulse: bool,
    /// A `visibility: hidden` part.
    hidden_part: bool,
}

impl Rows {
    fn simpler(self) -> Vec<Rows> {
        let mut out = Vec::new();
        for k in 0..6 {
            let mut r = self;
            let f = match k {
                0 => &mut r.picture,
                1 => &mut r.badge,
                2 => &mut r.hover,
                3 => &mut r.spin,
                4 => &mut r.pulse,
                _ => &mut r.hidden_part,
            };
            if *f {
                *f = false;
                out.push(r);
            }
        }
        out
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Section {
    wraps: Vec<Wrap>,
    hide: Hide,
    /// Rows in view (before the part that hides the extra content).
    rows: usize,
    rows_of: Rows,
    /// The rows are watched by an intersection observer.
    observed: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Bar {
    No,
    Sticky,
    Fixed,
}

#[derive(Clone, Debug, PartialEq)]
struct Page {
    lang: Lang,
    top: Bar,
    tab_bar: bool,
    sections: Vec<Section>,
    /// Extra rows at the end of the document.
    tail: bool,
    /// The rows at the end are `content-visibility: auto`.
    tail_cv: bool,
    tail_rows: Rows,
}

fn random_rows(r: &mut Rng) -> Rows {
    Rows { picture: r.one_in(2), badge: r.one_in(2), hover: r.one_in(2), spin: r.one_in(4), pulse: r.one_in(4), hidden_part: r.one_in(4) }
}

fn random_page(seed: u64) -> Page {
    let mut r = Rng::new(seed);
    let lang = if r.one_in(2) { Lang::Html } else { Lang::Markup };
    let top = *r.pick(&[Bar::No, Bar::Sticky, Bar::Fixed]);
    let n = 2 + r.below(4);
    let mut fixed = false;
    let sections = (0..n)
        .map(|k| {
            let mut wraps = Vec::new();
            for _ in 0..r.below(3) {
                let w = *r.pick(&WRAPS);
                // (one fixed panel: two would sit on each other; and not the
                // first section, which has the nodes the frames point at)
                if !wraps.contains(&w) && !(w == Wrap::Fixed && (k == 0 || fixed)) {
                    fixed |= w == Wrap::Fixed;
                    wraps.push(w);
                }
            }
            Section { wraps, hide: *r.pick(&HIDES), rows: 3 + r.below(3), rows_of: random_rows(&mut r), observed: r.one_in(3) }
        })
        .collect();
    Page { lang, top, tab_bar: r.one_in(3), sections, tail: r.one_in(2), tail_cv: r.one_in(3), tail_rows: random_rows(&mut r) }
}

const CSS: &str = "
body { margin: 0; font: 14px sans-serif; background-color: #0d0f14; color: #eeeeff }
.app { display: flex; flex-direction: column; background-color: #0d0f14; align-items: stretch }
.app.rf { height: 100vh; overflow-y: auto }
.top { height: 48px; flex-shrink: 0; background-color: #202533; z-index: 5 }
.top.sticky { position: sticky; top: 0 }
.top.fixed { position: fixed; top: 0; left: 0; right: 0 }
.tabbar { position: fixed; left: 0; right: 0; bottom: 0; height: 44px; z-index: 5; background-color: #202533 }
.sec { position: relative; display: flex; flex-direction: column; gap: 6px; padding: 8px; margin: 6px 0; background-color: #1b1f2a; flex-shrink: 0; align-items: stretch }
.row { position: relative; display: flex; flex-direction: row; align-items: center; gap: 8px; height: 40px; padding: 4px; background-color: #252a36; flex-shrink: 0 }
.row.hov { transition: background-color 0.2s }
.row.hov:hover { background-color: #3a4256 }
#chg.on { background-color: #445566; padding-left: 12px }
.badge { position: absolute; right: 6px; top: 4px; z-index: 1; padding: 1px 4px; background-color: #cc3333 }
.pic { width: 48px; height: 32px; flex-shrink: 0 }
.t { margin: 0; font-size: 14px }
.vh { visibility: hidden; width: 30px; height: 20px; background-color: #ff0000 }
.box-scroll { height: 200px; overflow-y: auto; display: flex; flex-direction: column; gap: 6px; flex-shrink: 0; align-items: stretch }
.box-clip { height: 140px; overflow: hidden; display: flex; flex-direction: column; gap: 6px; flex-shrink: 0; align-items: stretch }
.far { height: 0; display: flex; flex-direction: column; transform: translate(-9000px, -9000px); align-items: stretch }
.cvh { content-visibility: hidden; contain-intrinsic-size: auto 40px; display: flex; flex-direction: column; align-items: stretch }
.esc-clip { height: 100px; overflow: hidden; display: flex; flex-direction: column; gap: 6px; flex-shrink: 0; align-items: stretch }
.esc { position: absolute; left: 4px; top: 4px; width: 160px; height: 30px; z-index: 2; background-color: #33aa55 }
.esc.away { left: -7000px }
.panel { display: flex; flex-direction: column; gap: 6px; align-items: stretch }
.w { display: flex; flex-direction: column; align-items: stretch }
.w-rot { transform: rotate(0.5deg) }
.w-3d { transform: perspective(800px) rotateX(4deg) }
.w-p3d { transform-style: preserve-3d; transform: rotateY(3deg) }
.w-op { opacity: 0.92 }
.w-fil { filter: brightness(1.1) }
.w-wc { will-change: transform }
.w-iso { isolation: isolate }
.w-z { position: relative; z-index: 3 }
.w-st { position: sticky; top: 0 }
.w-fx { position: fixed; right: 4px; bottom: 50px; width: 220px; max-height: 240px; overflow: hidden; z-index: 4 }
.w-cva { content-visibility: auto; contain-intrinsic-size: auto 300px }
.tail-cv { content-visibility: auto; contain-intrinsic-size: auto 40px }
@keyframes wob { from { transform: rotate(0deg) } to { transform: rotate(1deg) } }
@keyframes turn { from { transform: rotate(0deg) } to { transform: rotate(360deg) } }
@keyframes fade { from { opacity: 1 } to { opacity: 0.4 } }
.w-spin.run { animation: wob 2s linear infinite }
.spin.run .pic { animation: turn 3s linear infinite }
.pulse.run { animation: fade 1s infinite alternate }
/* (last: it wins over the display of the classes above) */
.none, .panel[hidden] { display: none }
";

/// Hidden work that is known and not fixed yet: the extra content leaves
/// out what makes it, so that the other cases still guard. `RF_KNOWN=1`
/// puts it back (to see whether a fix works). Each entry names the place
/// to fix. (The rows of the extra content, whether they are watched, and
/// whether the section has extra content at all.)
fn known(sec: &Section, mut rows: Rows) -> (Rows, bool, bool) {
    if rf_util::env::on("RF_KNOWN") {
        return (rows, sec.observed, true);
    }
    // An animation in rows moved far away, below a box that turns in an
    // animation, does not sleep: styles (and layout) in every frame. What
    // such a box can reach is a turn by any angle (animate.rs, `Reach`:
    // `Step::Turn`), so rows 9000 px away can come into view
    // (RF_SEED=3029406296970508695). The display list leaves them out.
    if sec.wraps.contains(&Wrap::Spin) && sec.hide == Hide::Far {
        (rows.spin, rows.pulse) = (false, false);
    }
    // The ink of a box holds the lifted boxes inside it, also those that
    // escape a clip (frame.rs, `ink_of`). Below a turned box the boxes far
    // to the side turn up or down with it: the box around the ink of the
    // boxes above them reaches the view, and those boxes are walked (one
    // node each, not one per box far away; RF_SEED=1985573260227007242,
    // 8469578401497206987). The same below a box that turns in an
    // animation: all it can reach is a square around the far boxes, so it
    // is drawn while it is near the view (RF_SEED=1492686054994618611).
    let any = !(sec.hide == Hide::Escape && sec.wraps.iter().any(|w| matches!(w, Wrap::Rotate | Wrap::Spin)));
    (rows, sec.observed, any)
}

/// Writes a page in its language.
struct Out<'a> {
    page: &'a Page,
    s: String,
    /// The page with the extra content.
    extra: bool,
    n: usize,
    /// The number of the next extra row.
    m: usize,
}

impl Out<'_> {
    fn html(&self) -> bool {
        self.page.lang == Lang::Html
    }

    fn open(&mut self, class: &str, id: Option<&str>) {
        let tag = if self.html() { "div" } else { "box" };
        let id = id.map(|id| format!(r#" id="{id}""#)).unwrap_or_default();
        let _ = write!(self.s, r#"<{tag} class="{class}"{id}>"#);
    }

    fn close(&mut self) {
        self.s.push_str(if self.html() { "</div>" } else { "</box>" });
    }

    fn text(&mut self, class: &str, t: &str) {
        if self.html() {
            let _ = write!(self.s, r#"<p class="{class}">{t}</p>"#);
        } else {
            let _ = write!(self.s, r#"<text class="{class}">{t}</text>"#);
        }
    }

    fn row(&mut self, rows: Rows, observed: bool, id: Option<&str>) {
        let i = self.n;
        self.n += 1;
        let mut class = String::from("row");
        for (on, c) in [(rows.hover, " hov"), (rows.spin, " spin anim"), (rows.pulse, " pulse anim"), (observed, " obs")] {
            if on {
                class.push_str(c);
            }
        }
        self.open(&class, id);
        if rows.picture {
            let src = format!("p/{}.jpg", i % 4);
            if self.html() {
                let _ = write!(self.s, r#"<img class="pic" src="{src}" alt="">"#);
            } else {
                let _ = write!(self.s, r#"<image class="pic" src="{src}"/>"#);
            }
        }
        self.text("t", &format!("Row {i:06}: the islanders woke up to a text"));
        if rows.badge {
            self.open("badge", None);
            self.text("t", &format!("{}", i % 9 + 1));
            self.close();
        }
        if rows.hidden_part {
            self.open("vh", None);
            self.text("t", "secret");
            self.close();
        }
        self.close();
    }

    fn rows(&mut self, n: usize, rows: Rows, observed: bool) {
        for _ in 0..n {
            self.row(rows, observed, None);
        }
    }

    fn extra_rows(&mut self, n: usize, rows: Rows, observed: bool) {
        if self.extra {
            // (numbered apart: the rows after them have the same text in both
            // pages; six digits for all: a wider text would widen the column)
            let keep = self.n;
            self.n = self.m;
            self.rows(n, rows, observed);
            (self.m, self.n) = (self.n, keep);
        }
    }

    fn section(&mut self, k: usize, sec: &Section) {
        for w in &sec.wraps {
            self.open(w.class(), None);
        }
        self.open("sec", Some(&format!("s{k}")));
        let (rows, obs) = (sec.rows_of, sec.observed);
        for j in 0..sec.rows {
            // the first section has the nodes the frames point at
            let id = match (k, j) {
                (0, 0) => Some("h1"),
                (0, 1) => Some("h2"),
                (0, 2) => Some("chg"),
                _ => None,
            };
            self.row(rows, obs, id);
        }
        let html = self.html();
        let (xrows, xobs, any) = known(sec, rows);
        let keep = self.extra;
        self.extra &= any;
        match sec.hide {
            Hide::Scroller => {
                self.open("box-scroll", Some(&format!("sc{k}")));
                self.rows(16, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.close();
            }
            Hide::Clip => {
                self.open("box-clip", None);
                self.rows(8, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.close();
            }
            Hide::None => {
                self.open("none", None);
                self.rows(1, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.close();
            }
            Hide::Far => {
                self.open("far", None);
                self.rows(1, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.close();
            }
            Hide::Details if html => {
                self.s.push_str("<details><summary>More</summary>");
                self.rows(1, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.s.push_str("</details>");
            }
            Hide::Dialog if html => {
                self.s.push_str("<dialog>");
                self.rows(1, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.s.push_str("</dialog>");
            }
            Hide::Details | Hide::Dialog => {
                self.open("none", None);
                self.rows(1, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.close();
            }
            Hide::Tabs => {
                self.open("panel", None);
                self.rows(1, rows, obs);
                self.close();
                for _ in 0..2 {
                    if html {
                        self.s.push_str(r#"<div class="panel" hidden>"#);
                    } else {
                        self.open("panel none", None);
                    }
                    self.rows(1, rows, obs);
                    self.extra_rows(EXTRA / 2, xrows, xobs);
                    self.close();
                }
            }
            Hide::CvHidden => {
                self.open("cvh", None);
                self.rows(1, rows, obs);
                self.extra_rows(EXTRA, xrows, xobs);
                self.close();
            }
            Hide::Escape => {
                self.open("esc-clip", None);
                self.rows(2, rows, obs);
                // escapes the clip: its containing block is the section
                // (with a text as the boxes far away have: the ink of the
                // boxes above holds theirs, a text reaches above its box)
                self.open("esc", None);
                self.text("t", "near");
                self.close();
                if self.extra {
                    // (side by side, at the height of the box in view: the
                    // ink of the boxes above them holds them, and a box that
                    // holds ink above and below the view is not left out)
                    for i in 0..EXTRA {
                        let tag = if html { "div" } else { "box" };
                        let _ = write!(self.s, r#"<{tag} class="esc away" style="left: {}px">"#, -7000 - 200 * i as i32);
                        self.text("t", "far");
                        self.close();
                    }
                }
                self.close();
            }
        }
        self.extra = keep;
        self.close();
        for _ in &sec.wraps {
            self.close();
        }
    }

    fn write(page: &Page, extra: bool) -> String {
        let mut o = Out { page, s: String::new(), extra, n: 0, m: 100_000 };
        if o.html() {
            let _ = write!(o.s, r#"<!DOCTYPE html><link rel="preset" href="html"><html><head><style>{CSS}</style></head><body><div class="app" id="app">"#);
        } else {
            let _ = write!(o.s, r#"<box class="app rf" id="app"><style>{CSS}</style>"#);
        }
        match page.top {
            Bar::No => {}
            Bar::Sticky => o.open("top sticky", None),
            Bar::Fixed => o.open("top fixed", None),
        }
        if page.top != Bar::No {
            o.text("t", "News");
            o.close();
        }
        for (k, sec) in page.sections.iter().enumerate() {
            o.section(k, sec);
        }
        o.open("sec", Some("tail"));
        let extra_tail = if extra && page.tail { 3 * EXTRA } else { 0 };
        for _ in 0..FILLER + extra_tail {
            let rows = page.tail_rows;
            if page.tail_cv {
                o.open("tail-cv", None);
            }
            o.row(rows, false, None);
            if page.tail_cv {
                o.close();
            }
        }
        o.close();
        if page.tab_bar {
            o.open("tabbar", None);
            o.text("t", "Home");
            o.close();
        }
        o.close();
        if o.html() {
            o.s.push_str("</body></html>");
        }
        o.s
    }
}

/// The counters of one kind of frame, summed over its frames.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Work {
    updates: u64,
    styled: u64,
    rule_tests: u64,
    laid_out: u64,
    measured: u64,
    shaped: u64,
    painted: u64,
    commands: u64,
    placed: u64,
    decodes: u64,
    observer_checks: u64,
    hit_visits: u64,
    draws: u64,
    instances: u64,
    passes: u64,
    pictures_made: u64,
    /// Frames drawn (`needs_render` said yes).
    drawn: u64,
}

impl Work {
    fn named(&self) -> [(&'static str, u64); 17] {
        [
            ("updates", self.updates),
            ("nodes styled", self.styled),
            ("rule tests", self.rule_tests),
            ("nodes laid out", self.laid_out),
            ("sizes measured", self.measured),
            ("texts shaped", self.shaped),
            ("nodes painted", self.painted),
            ("display list commands", self.commands),
            ("pictures placed", self.placed),
            ("pictures decoded", self.decodes),
            ("observer checks", self.observer_checks),
            ("hit test nodes visited", self.hit_visits),
            ("GPU draw calls", self.draws),
            ("GPU instances", self.instances),
            ("GPU passes", self.passes),
            ("GPU pictures made", self.pictures_made),
            ("frames drawn", self.drawn),
        ]
    }
}

/// What the frame counts read at a moment: the counters that only grow.
#[derive(Clone, Copy)]
struct Mark {
    updates: u64,
    styled: u64,
    rule_tests: u64,
    placed: u64,
    decodes: u64,
    checks: u64,
    hits: u64,
}

struct Run {
    ui: Ui,
    gpu: FrameCounter,
    t: f64,
}

impl Run {
    fn new(page: &Page, extra: bool, files: &Mem) -> Run {
        let mut ui = Ui::with_threads(1);
        ui.set_assets(files.clone());
        ui.set_pixel_scale(SCALE);
        ui.set_time(0.0);
        let src = Out::write(page, extra);
        let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("the page does not load: {e:?}\n{src}"));
        ui.set_root(root).unwrap();
        let mut run = Run { ui, gpu: FrameCounter::new(BuilderOptions::default(), true), t: 0.0 };
        // the observers: all rows of the observed sections
        let rows = run.ui.find_by_class("obs");
        if !rows.is_empty() {
            let o = run.ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, thresholds: &[0.0, 1.0], ..Default::default() }).unwrap();
            for n in rows {
                run.ui.observe(o, n).unwrap();
            }
        }
        run.settle();
        run
    }

    fn mark(&self) -> Mark {
        let t = self.ui.frame.totals;
        let i = self.ui.image_stats();
        Mark {
            updates: t.updates,
            styled: t.styled,
            rule_tests: t.rule_tests,
            placed: i.placed,
            decodes: i.decodes + i.queued as u64 + i.running as u64,
            checks: self.ui.observer_stats().checked,
            hits: self.ui.frame.hit_visits.get() as u64,
        }
    }

    /// Frames until nothing changes and every picture is decoded.
    fn settle(&mut self) {
        let end = rf_util::time::Instant::now() + std::time::Duration::from_secs(30);
        // the pictures first, with updates and no frame: both pages draw
        // their first frame with all of them (the kept pieces of the
        // frames after it are the same)
        let loading = |ui: &Ui| {
            let i = ui.image_stats();
            ui.images_loading() > 0 || ui.assets_pending() > 0 || i.queued > 0 || i.running > 0
        };
        self.ui.update(W, H);
        while loading(&self.ui) && rf_util::time::Instant::now() < end {
            std::thread::sleep(std::time::Duration::from_millis(1));
            self.ui.update(W, H);
        }
        let mut quiet = 0;
        while quiet < 3 && rf_util::time::Instant::now() < end {
            let drawn = self.frame(&mut Work::default());
            let loading = loading(&self.ui);
            if loading {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            quiet = if drawn || loading { 0 } else { quiet + 1 };
        }
        // The same state in both pages from here: the pictures may have
        // come in another frame, and the kept pieces and the GPU builder
        // remember the frames before. The same clock, all kept pieces made
        // again, a GPU builder with no frame before.
        assert!(self.t < 5.0, "the page took {} s of frames to settle", self.t);
        self.t = 5.0;
        self.ui.frame.invalidate_paint();
        self.gpu = FrameCounter::new(BuilderOptions::default(), true);
        for _ in 0..3 {
            self.frame(&mut Work::default());
        }
    }

    /// One frame of an app's loop. True when it was drawn.
    fn frame(&mut self, w: &mut Work) -> bool {
        self.t += 1.0 / 60.0;
        self.ui.set_time(self.t);
        self.ui.take_observer_entries();
        if !self.ui.needs_render(W, H) {
            return false;
        }
        let (list, fonts) = self.ui.prepare_frame(W, H);
        w.commands += list.total_len() as u64;
        let r = self.gpu.frame(list, fonts, (W * SCALE) as u32, (H * SCALE) as u32, SCALE, 0xFF0D_0F14);
        (w.draws, w.instances, w.passes, w.pictures_made) = (w.draws + r.draw_calls as u64, w.instances + r.instances as u64, w.passes + r.render_passes as u64, w.pictures_made + r.pictures_made as u64);
        let fw = self.ui.frame_work();
        w.laid_out += fw.sum.laid_out as u64;
        w.measured += fw.sum.measured as u64;
        w.shaped += fw.sum.shaped as u64;
        w.painted += self.ui.stats().painted as u64;
        if std::env::var("RF_HW_TRACE").is_ok() {
            eprintln!("  frame t={:.3} painted {} commands {} reused {} draws {} instances {} pixels {}", self.t, self.ui.stats().painted, self.ui.stats().commands, self.ui.stats().reused, r.draw_calls, r.instances, r.drawn_pixels);
        }
        w.drawn += 1;
        true
    }

    /// `frames` frames, with `step(run, k)` before frame `k`: what they did.
    fn measure(&mut self, frames: usize, mut step: impl FnMut(&mut Run, usize)) -> Work {
        let a = self.mark();
        let mut w = Work::default();
        for k in 0..frames {
            step(self, k);
            self.frame(&mut w);
        }
        // decodes that the frames asked for and that still run count too
        let b = self.mark();
        w.updates = b.updates - a.updates;
        w.styled = b.styled - a.styled;
        w.rule_tests = b.rule_tests - a.rule_tests;
        w.placed = b.placed - a.placed;
        w.decodes = b.decodes - a.decodes;
        w.observer_checks = b.checks - a.checks;
        w.hit_visits = b.hits - a.hits;
        w
    }

    fn point_at(&mut self, id: &str) {
        let Some(n) = self.ui.find(id) else { return };
        let Some(r) = self.ui.screen_rect(n) else { return };
        let (x, y) = ((r.x + r.width * 0.3).clamp(1.0, W - 1.0), (r.y + r.height * 0.5).clamp(1.0, H - 1.0));
        self.ui.input(Input::PointerMove { x, y });
    }
}

/// The kinds of frames.
const FRAMES: [&str; 6] = ["idle", "pointer moves", "style change", "scroll of a box", "scroll of the document", "animation"];

/// Runs the frames of the case on one page: the work of each kind.
fn frames_of(page: &Page, extra: bool, files: &Mem) -> Vec<Work> {
    let mut run = Run::new(page, extra, files);
    let mut out = Vec::new();
    // an idle frame
    out.push(run.measure(3, |_, _| {}));
    // the pointer comes onto a row, moves in it, then onto the next row
    out.push(run.measure(20, |run, k| match k {
        0 => run.point_at("h1"),
        1 => {
            run.point_at("h1");
            run.point_at("h2");
        }
        _ => {}
    }));
    // a small change of style in view
    out.push(run.measure(16, |run, k| {
        if k == 0
            && let Some(n) = run.ui.find("chg")
        {
            run.ui.set_class(n, "on", true).unwrap();
        }
    }));
    // the scroll containers, by steps of a finger
    let boxes: Vec<NodeId> = (0..page.sections.len()).filter_map(|k| run.ui.find(&format!("sc{k}"))).collect();
    out.push(run.measure(4 * boxes.len(), |run, k| run.ui.set_scroll_offset(boxes[k / 4], 0.0, 31.3 * (k % 4 + 1) as f32)));
    // the document
    let doc = run.ui.context().root().unwrap();
    out.push(run.measure(6, |run, k| run.ui.set_scroll_offset(doc, 0.0, 31.3 * (k + 1) as f32)));
    // the animations run; the frames after the first few count
    for n in run.ui.find_by_class("anim") {
        run.ui.set_class(n, "run", true).unwrap();
    }
    for _ in 0..3 {
        run.frame(&mut Work::default());
    }
    out.push(run.measure(20, |_, _| {}));
    out
}

/// A counter that grew: (frame kind, counter, without, with the extra content).
type Grew = (&'static str, &'static str, u64, u64);

/// The slack a counter may have, for the work `base` of the page without
/// the extra content. One GPU instance and one draw call per frame drawn:
/// a scroll bar's thumb is shorter and in another place when there is more
/// to scroll; a rounded box of another length can take another number of
/// quads, and a batch in another place can touch the part of the frame
/// that is drawn again. Nothing else.
fn slack(counter: &str, base: &Work) -> u64 {
    match counter {
        "GPU instances" | "GPU draw calls" => base.drawn,
        _ => 0,
    }
}

/// Every counter that grew. `RF_FRAMES=2,4` looks at these kinds of
/// frames alone (their numbers in `FRAMES`).
fn growths(page: &Page, files: &Mem) -> Vec<Grew> {
    let only: Option<Vec<usize>> = std::env::var("RF_FRAMES").ok().map(|v| v.split(',').filter_map(|k| k.trim().parse().ok()).collect());
    let small = frames_of(page, false, files);
    let large = frames_of(page, true, files);
    let mut out = Vec::new();
    for (k, (a, b)) in small.iter().zip(&large).enumerate() {
        if only.as_ref().is_some_and(|o| !o.contains(&k)) {
            continue;
        }
        for ((name, x), (_, y)) in a.named().iter().zip(b.named().iter()) {
            // an idle frame does nothing, with or without the extra content
            if (k == 0 && (*x > 0 || *y > 0)) || *y > x + slack(name, a) {
                out.push((FRAMES[k], *name, *x, *y));
            }
        }
    }
    out
}

fn check(page: &Page, files: &Mem) -> Option<Grew> {
    growths(page, files).into_iter().next()
}

/// Smaller pages that may fail the same way.
fn simpler(page: &Page) -> Vec<Page> {
    let mut out = Vec::new();
    for k in 0..page.sections.len() {
        if page.sections.len() > 1 {
            let mut p = page.clone();
            p.sections.remove(k);
            out.push(p);
        }
        for w in 0..page.sections[k].wraps.len() {
            let mut p = page.clone();
            p.sections[k].wraps.remove(w);
            out.push(p);
        }
        for rows in page.sections[k].rows_of.simpler() {
            let mut p = page.clone();
            p.sections[k].rows_of = rows;
            out.push(p);
        }
        if page.sections[k].observed {
            let mut p = page.clone();
            p.sections[k].observed = false;
            out.push(p);
        }
    }
    let mut p = page.clone();
    if p.top != Bar::No {
        p.top = Bar::No;
        out.push(p);
    }
    let mut p = page.clone();
    if p.tab_bar {
        p.tab_bar = false;
        out.push(p);
    }
    let mut p = page.clone();
    if p.tail {
        p.tail = false;
        out.push(p);
    }
    let mut p = page.clone();
    if p.tail_cv {
        p.tail_cv = false;
        out.push(p);
    }
    for rows in page.tail_rows.simpler() {
        let mut p = page.clone();
        p.tail_rows = rows;
        out.push(p);
    }
    out
}

/// The smallest page that still fails with the same counter in the same
/// kind of frame.
fn reduce(mut page: Page, grew: Grew, files: &Mem) -> (Page, Grew) {
    let mut last = grew;
    'outer: loop {
        for p in simpler(&page) {
            if let Some(g) = check(&p, files)
                && (g.0, g.1) == (grew.0, grew.1)
            {
                page = p;
                last = g;
                continue 'outer;
            }
        }
        return (page, last);
    }
}

fn run_cases(first: u64, default_cases: u64) {
    let files = pictures();
    let seeds: Vec<u64> = match rf_util::env::number("RF_SEED") {
        Some(s) => vec![s],
        None => {
            let mut r = Rng::new(first);
            (0..rf_util::env::number("RF_CASES").unwrap_or(default_cases)).map(|_| r.bits()).collect()
        }
    };
    // (`RF_ALL=1`: go on after a failure, print each reduced case)
    let all = rf_util::env::on("RF_ALL");
    let mut failed = 0;
    for seed in seeds {
        let page = random_page(seed);
        let all_grew = growths(&page, &files);
        if let Some(&grew) = all_grew.first() {
            // (`RF_REDUCE=0`: the page as it is)
            let (small, (frame, counter, x, y)) = if rf_util::env::number("RF_REDUCE") == Some(0) { (page.clone(), grew) } else { reduce(page.clone(), grew, &files) };
            let msg = format!(
                "RF_SEED={seed}: in the frames \"{}\", {} grew with the extra content: {} without it, {} with it.\n\
                 All that grew: {all_grew:?}\n\
                 Smallest page that fails the same way: {frame:?} {counter}: {x} -> {y}\n{small:#?}\n--- the page, without the extra content:\n{}",
                grew.0,
                grew.1,
                grew.2,
                grew.3,
                Out::write(&small, false)
            );
            if !all {
                panic!("{msg}");
            }
            eprintln!("{msg}\n");
            failed += 1;
        }
    }
    assert_eq!(failed, 0, "cases failed");
}

#[test]
fn hidden_content_adds_no_work_to_a_frame() {
    run_cases(0x41D0_E40C_0FFE, 60);
}

/// What the frames of a page with the extra content show and tell: the
/// picture after each kind of frame, and the entries of the intersection
/// observers of each frame (the node, whether it is in view, the ratio and
/// the part in view). `all`: nothing is left out. The display list holds
/// every node that is shown (`RF_PAINT_CULL=0`) and the observers measure
/// every node they watch.
fn shown_and_told(page: &Page, files: &Mem, all: bool) -> (Vec<Vec<u32>>, Vec<String>) {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(files.clone());
    ui.set_time(0.0);
    ui.frame.no_cull = all;
    ui.observers.measure_all = all;
    let src = Out::write(page, true);
    let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("the page does not load: {e:?}\n{src}"));
    ui.set_root(root).unwrap();
    let rows = ui.find_by_class("obs");
    if !rows.is_empty() {
        let o = ui.create_observer(&ObserverInfo { kind: ObserverKind::Intersection, thresholds: &[0.0, 0.5, 1.0], ..Default::default() }).unwrap();
        for n in rows {
            ui.observe(o, n).unwrap();
        }
    }
    let (mut pictures, mut told) = (Vec::new(), Vec::new());
    let mut t = 0.0;
    // one frame: the update, and what the observers tell
    let mut frame = |ui: &mut Ui, told: &mut Vec<String>| {
        t += 1.0 / 60.0;
        ui.set_time(t);
        ui.update(W, H);
        ui.display_list();
        for e in ui.take_observer_entries() {
            let r = e.intersection_rect;
            told.push(format!("frame {}: {:?} in view {} ratio {:.4} part {:.2} {:.2} {:.2} {:.2}", (t * 60.0f64).round(), e.node, e.is_intersecting, e.ratio, r.x, r.y, r.width, r.height));
        }
    };
    // the picture, with every picture near the view decoded
    let picture = |ui: &mut Ui| {
        let end = rf_util::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            ui.update(W, H);
            let i = ui.image_stats();
            if !(ui.images_loading() > 0 || ui.assets_pending() > 0 || i.queued > 0 || i.running > 0) || rf_util::time::Instant::now() > end {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        ui.render(W as u32, H as u32, 1.0).pixels().0.to_vec()
    };
    for _ in 0..3 {
        frame(&mut ui, &mut told);
    }
    pictures.push(picture(&mut ui));
    // the pointer on a row, a change of style in view
    if let Some(n) = ui.find("h1")
        && let Some(r) = ui.screen_rect(n)
    {
        ui.input(Input::PointerMove { x: (r.x + r.width * 0.3).clamp(1.0, W - 1.0), y: (r.y + r.height * 0.5).clamp(1.0, H - 1.0) });
    }
    if let Some(n) = ui.find("chg") {
        ui.set_class(n, "on", true).unwrap();
    }
    for _ in 0..16 {
        frame(&mut ui, &mut told);
    }
    pictures.push(picture(&mut ui));
    // the scroll containers, then the document, by steps of a finger
    let boxes: Vec<NodeId> = (0..page.sections.len()).filter_map(|k| ui.find(&format!("sc{k}"))).collect();
    for b in boxes {
        for k in 0..4 {
            ui.set_scroll_offset(b, 0.0, 31.3 * (k + 1) as f32);
            frame(&mut ui, &mut told);
        }
    }
    pictures.push(picture(&mut ui));
    let doc = ui.context().root().unwrap();
    for k in 0..12 {
        ui.set_scroll_offset(doc, 0.0, 47.3 * (k + 1) as f32);
        frame(&mut ui, &mut told);
        if k % 4 == 3 {
            pictures.push(picture(&mut ui));
        }
    }
    // the animations run
    for n in ui.find_by_class("anim") {
        ui.set_class(n, "run", true).unwrap();
    }
    for k in 0..24 {
        frame(&mut ui, &mut told);
        if k % 8 == 7 {
            pictures.push(picture(&mut ui));
        }
    }
    // and the document goes back up while they run
    for k in 0..6 {
        ui.set_scroll_offset(doc, 0.0, 47.3 * (10 - 2 * k) as f32);
        frame(&mut ui, &mut told);
    }
    pictures.push(picture(&mut ui));
    (pictures, told)
}

/// `shown_and_told` with and without leaving out what is far: what
/// differs (its kind and a text), and the number of observer entries.
fn left_out_shows(page: &Page, files: &Mem) -> (Option<(&'static str, String)>, usize) {
    let (pics, told) = shown_and_told(page, files, false);
    let (all_pics, all_told) = shown_and_told(page, files, true);
    if told != all_told {
        let first = told.iter().zip(&all_told).position(|(a, b)| a != b).unwrap_or(told.len().min(all_told.len()));
        let msg = format!("the observers tell {} entries, and {} when they measure every node. The first that differs: {:?} and {:?}", told.len(), all_told.len(), told.get(first), all_told.get(first));
        return (Some(("entries", msg)), told.len());
    }
    // (Not the pictures of a page with `perspective()`: the CPU renderer
    // draws such a plane as a flat picture of the commands in it and
    // warps that. How sharp the picture is follows its size, and with
    // less in the list it is smaller. A GPU works out each shape per
    // pixel: rf-vulkan/tests/culled3d.rs compares those pictures.)
    let warped = page.sections.iter().any(|s| s.wraps.contains(&Wrap::Persp3d));
    // (Nor the pictures of a page with a layer below a transform that
    // holds the rows moved far away. The CPU renderer does not cut the
    // picture of a layer below a transform to the window: it makes the
    // first 8192 px of the layer, and the rows in view are past that. So
    // the list that holds every node shows the section empty, and the
    // list without the far rows shows it.)
    let layer_far = page.sections.iter().any(|s| {
        let any = |of: &[Wrap]| s.wraps.iter().any(|w| of.contains(w));
        s.hide == Hide::Far && any(&[Wrap::Opacity, Wrap::Filter, Wrap::WillChange, Wrap::Isolate]) && any(&[Wrap::Rotate, Wrap::Spin, Wrap::Preserve3d])
    });
    // The pixels that differ by more than 2 of 255 in a channel. (Below a
    // transform the CPU renderer draws a clip or a layer as a picture
    // that it reads back with a filter; with other commands in the list
    // that picture starts at another place, and a few pixels at the edges
    // of text come out 1 of 255 lighter or darker. A node left out that
    // shows is a box of pixels of another color.)
    let far = |a: &[u32], b: &[u32]| a.iter().zip(b).filter(|(a, b)| a != b && (0..4).any(|k| ((*a >> (8 * k)) & 255).abs_diff((*b >> (8 * k)) & 255) > 2)).count();
    let differ: Vec<(usize, usize)> = (0..pics.len()).map(|k| (k, far(&pics[k], &all_pics[k]))).filter(|d| d.1 > 0 && !warped && !layer_far).collect();
    if !differ.is_empty() {
        return (Some(("pictures", format!("of {} pictures, these differ from the ones of a display list that holds every node (the picture, the pixels that differ): {differ:?}", pics.len()))), told.len());
    }
    (None, told.len())
}

/// What is left out because it is far from the view changes nothing that
/// can be seen: the pictures (of the CPU renderer) are the same as with a
/// display list that holds every node (see `left_out_shows`), and the
/// intersection observers tell the same as when they measure every node
/// (in view or not, the ratio, the part in view). On the random pages of
/// the guard, with all the extra content: below 2D and 3D transforms,
/// `perspective()`, `preserve-3d`, transforms that move, sticky and fixed
/// boxes.
///
///   RF_CASES=300 cargo test --release -p renderfi --lib leaving_out
///   RF_SEED=1234 cargo test --release -p renderfi --lib leaving_out -- --nocapture
///
/// A failure prints the smallest page that still fails the same way.
#[test]
fn leaving_out_what_is_far_changes_no_picture_and_no_observer_entry() {
    let files = pictures();
    let seeds: Vec<u64> = match rf_util::env::number("RF_SEED") {
        Some(s) => vec![s],
        None => {
            let mut r = Rng::new(0x5EE_7411);
            (0..rf_util::env::number("RF_CASES").unwrap_or(24)).map(|_| r.bits()).collect()
        }
    };
    let (mut entries, mut transformed) = (0, 0);
    for seed in seeds {
        let page = random_page(seed);
        let (what, told) = left_out_shows(&page, &files);
        if let Some((kind, msg)) = what {
            // the smallest page that fails the same way
            let (mut small, mut last) = (page.clone(), msg.clone());
            'outer: loop {
                for p in simpler(&small) {
                    if let (Some((k, m)), _) = left_out_shows(&p, &files)
                        && k == kind
                    {
                        (small, last) = (p, m);
                        continue 'outer;
                    }
                }
                break;
            }
            panic!("RF_SEED={seed}: {msg}\nSmallest page that fails the same way: {last}\n{small:#?}\n--- the page:\n{}", Out::write(&small, true));
        }
        entries += told;
        transformed += page.sections.iter().any(|s| s.observed && s.wraps.iter().any(|w| matches!(w, Wrap::Rotate | Wrap::Persp3d | Wrap::Preserve3d | Wrap::Spin | Wrap::Sticky | Wrap::Fixed))) as usize;
    }
    if rf_util::env::number::<u64>("RF_SEED").is_none() {
        assert!(entries > 100 && transformed > 2, "the cases tell too little: {entries} entries, {transformed} pages with observed rows below a transform or a sticky or fixed box");
    }
}
