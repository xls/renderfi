//! Bug hunt: a mutation fuzzer for the SVG parser and builder.
//!
//! Seeds are small documents that use every feature. Mutations work on the
//! text: numbers become extreme numbers, attribute values become hostile
//! strings, pieces are cut, repeated and moved. Each parse is watched for a
//! panic, for its time and for its largest allocation.
//!
//! `BH_ITERS=20000 BH_SEED=3 cargo test -p rf-svg --test bughunt_svg -- --ignored --nocapture`

use rf_svg::{Node, PathCmd, Svg};
use std::alloc::{GlobalAlloc, Layout, System};
use std::collections::BTreeMap;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Instant;

struct Track;
static LIVE: AtomicUsize = AtomicUsize::new(0);
static PEAK: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Track {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let live = LIVE.fetch_add(l.size(), Ordering::Relaxed) + l.size();
        PEAK.fetch_max(live, Ordering::Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        LIVE.fetch_sub(l.size(), Ordering::Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        if new > l.size() {
            let live = LIVE.fetch_add(new - l.size(), Ordering::Relaxed) + new - l.size();
            PEAK.fetch_max(live, Ordering::Relaxed);
        } else {
            LIVE.fetch_sub(l.size() - new, Ordering::Relaxed);
        }
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static A: Track = Track;

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const SEEDS: &[&str] = &[
    r##"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="120" height="80" viewBox="0 0 120 80" preserveAspectRatio="xMidYMid meet">
<defs>
<linearGradient id="lg" x1="0" y1="0" x2="1" y2="1" gradientUnits="objectBoundingBox" spreadMethod="reflect" gradientTransform="rotate(30) scale(1.5 0.5)"><stop offset="0" stop-color="red"/><stop offset="50%" stop-color="#0f0" stop-opacity="0.5"/><stop offset="1" stop-color="rgb(0,0,255)"/></linearGradient>
<radialGradient id="rg" cx="50%" cy="50%" r="50%" fx="30%" fy="30%" href="#lg" gradientUnits="userSpaceOnUse"/>
<clipPath id="cp" clipPathUnits="objectBoundingBox"><circle cx="0.5" cy="0.5" r="0.4"/><use href="#r1" x="1"/></clipPath>
<mask id="mk" maskUnits="objectBoundingBox" maskContentUnits="userSpaceOnUse" x="0" y="0" width="1" height="1" mask-type="alpha"><rect width="50" height="50" fill="white" opacity="0.5"/></mask>
<pattern id="pt" x="0" y="0" width="10" height="10" patternUnits="userSpaceOnUse" patternTransform="skewX(10)" viewBox="0 0 5 5"><circle cx="2" cy="2" r="2" fill="url(#lg)"/></pattern>
<marker id="mr" markerWidth="4" markerHeight="4" refX="2" refY="2" orient="auto-start-reverse" markerUnits="strokeWidth" viewBox="0 0 4 4"><path d="M0 0L4 2L0 4z"/></marker>
<filter id="f1" x="-10%" y="-10%" width="120%" height="120%" filterUnits="objectBoundingBox" primitiveUnits="userSpaceOnUse"><feGaussianBlur in="SourceAlpha" stdDeviation="2 3" result="b"/><feOffset dx="2" dy="2" in="b" result="o"/><feFlood flood-color="#123" flood-opacity="0.5"/><feComposite in2="o" operator="arithmetic" k1="0" k2="1" k3="1" k4="0"/><feColorMatrix type="matrix" values="1 0 0 0 0 0 1 0 0 0 0 0 1 0 0 0 0 0 1 0"/><feColorMatrix type="saturate" values="0.5"/><feColorMatrix type="hueRotate" values="90"/><feComponentTransfer><feFuncA type="linear" slope="0.5" intercept="0.1"/><feFuncR type="table" tableValues="0 1"/></feComponentTransfer><feBlend mode="multiply" in2="SourceGraphic"/><feMerge><feMergeNode in="o"/><feMergeNode in="SourceGraphic"/></feMerge><feDropShadow dx="1" dy="1" stdDeviation="1"/><feTurbulence baseFrequency="0.05" numOctaves="2"/><feTile/><feImage href="#r1"/></filter>
<symbol id="sy" viewBox="0 0 10 10" preserveAspectRatio="xMaxYMin slice"><rect id="r1" width="10" height="10" rx="2" ry="3"/></symbol>
</defs>
<style>.a{fill:url(#lg);stroke:blue} #p1{stroke-width:2} rect.a > circle, g path{opacity:.5} :root{--c:red;--w:calc(1px)} *{color:var(--c, blue)}</style>
<g id="g1" transform="translate(10,10) rotate(45 5 5) matrix(1 0 0 1 0 0)" opacity="0.8" clip-path="url(#cp)" mask="url(#mk)" filter="url(#f1)" style="mix-blend-mode:screen">
<path id="p1" class="a" d="M10 10 L20 20 H30 V40 C1 2 3 4 5 6 S7 8 9 10 Q1 2 3 4 T5 6 A10 20 30 1 0 40 50 z m1 1 l2 2 h3 v4 c1 2 3 4 5 6 s1 2 3 4 q1 2 3 4 t5 6 a1 2 3 0 1 4 5 Z" stroke-dasharray="4 2 1" stroke-dashoffset="1" stroke-linecap="round" stroke-linejoin="miter" stroke-miterlimit="4" marker-start="url(#mr)" marker-mid="url(#mr)" marker-end="url(#mr)" vector-effect="non-scaling-stroke" paint-order="stroke"/>
<rect x="1" y="2" width="30" height="20" rx="5" fill="url(#pt)" stroke="url(#rg) red" stroke-width="3"/>
<circle cx="50" cy="50" r="10" fill="currentColor" fill-rule="evenodd"/><ellipse cx="5" cy="5" rx="3" ry="2" fill="hsl(120, 50%, 50%)"/>
<line x1="0" y1="0" x2="10" y2="10" stroke="#abc"/><polyline points="0,0 10,10 20,0" fill="none" stroke="black"/><polygon points="0 0 10 10 20 0"/>
<use xlink:href="#sy" x="5" y="5" width="20" height="20"/><use href="#g2"/>
<text x="10 20" y="20" dx="1" dy="2" font-family="sans" font-size="12" font-weight="bold" font-style="italic" text-anchor="middle">Hi <tspan x="5" dy="1em" fill="red">there</tspan> &amp; you</text>
<image href="data:image/png;base64,iVBORw0KGgo=" x="0" y="0" width="10" height="10" preserveAspectRatio="none"/>
<switch><foreignObject requiredExtensions="x"/><g systemLanguage="en"><rect width="1" height="1"/></g></switch>
</g>
<g id="g2" display="inline" visibility="visible"><svg x="1" y="1" width="10" height="10" viewBox="0 0 20 20" overflow="hidden"><circle r="5"/></svg></g>
</svg>"##,
    r##"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2"><path d="M12 2l3.09 6.26L22 9.27l-5 4.87 1.18 6.88L12 17.77l-6.18 3.25L7 14.14 2 9.27l6.91-1.01L12 2z"/><circle cx="12" cy="12" r="3" style="fill:var(--x,#f00);filter:blur(2px) drop-shadow(1px 1px 2px red) brightness(1.2) hue-rotate(90deg)"/></svg>"##,
    r##"<svg width="10em" height="50%"><defs><g id="a"><use href="#b"/></g><g id="b"><use href="#a"/><path d="M0 0h1"/></g><linearGradient id="x" href="#y"/><linearGradient id="y" href="#x"><stop offset="0"/></linearGradient><pattern id="p" href="#p" width="1" height="1"/><mask id="m" mask="url(#m)"><rect width="9" height="9" mask="url(#m)"/></mask><clipPath id="c" clip-path="url(#c)"><rect width="9" height="9" clip-path="url(#c)"/></clipPath><filter id="f"><feImage href="#fr"/></filter><rect id="fr" filter="url(#f)" width="4" height="4"/><marker id="k"><path d="M0 0L1 1" marker-end="url(#k)"/></marker></defs><use href="#a"/><rect width="5" height="5" fill="url(#x)" stroke="url(#p)" mask="url(#m)" clip-path="url(#c)" filter="url(#f)"/><path d="M0 0L5 5" marker-start="url(#k)"/></svg>"##,
];

const NUMBERS: &[&str] = &[
    "0", "-0", "1e308", "-1e308", "1e39", "-1e39", "3.5e38", "1e-320", "1e-45", "NaN", "inf", "-inf", "infinity", "99999999999999999999999", "4294967296", "2147483648", "-2147483649", "65536", "16777217", "0.0000001", "1e999", "-1e999", "1e", "1e+", ".", "-", "+.e1", "100%", "-100%", "1e10%", "1em", "1e5em", "360000000", "0x10", "1e-999", "18446744073709551616", "9007199254740993", "1.5", "-1", "1000000", "2e9",
];

const VALUES: &[&str] = &[
    "", " ", "url(", "url()", "url(#", "url(#)", "url(#lg", "url(#lg) url(#lg) url(#lg)", "none", "inherit", "currentColor", "var(", "var(--c", "var(--c,var(--c,var(--c)))", "var(--w)", "calc(", "#", "#12", "#1234567", "rgb(", "rgb(1,2", "rgba(1e99,-1,300,2)", "hsl(1e30,200%,-5%)", "auto", "auto-start-reverse", "é", "\u{feff}", "x", "xMidYMid", "xMidYMid slice x", "translate(", "rotate(1e30)", "matrix(1e200 0 0 1e200 0 0)", "matrix(0 0 0 0 0 0)", "scale(0)", "scale(1e-300)", "skewX(90)", "skewY(1e9)", "0 0 0 0", "0 0 -1 -1", "0 0 1e30 1e30", "1e30 1e30 1 1", "#g1", "#p1", "#sy", "#mr", "#f1", "data:", "data:image/svg+xml,<svg/>", "data:image/png;base64,", "data:;base64,AAAA", "M0 0", "M", "M0 0A", "M1e30 1e30L-1e30 -1e30", "M0 0a1e30 1e-30 1e9 1 1 1 1", "M0 0 A0 0 0 0 0 0 0", "M0,0 a1 1 0 01.5.5", "0", "1e30", "-1e30", "0 0", "1e-30 1e-30", "0.0001", "1 1e30", "blur(1e30px)", "blur(-1px)", "drop-shadow(", "strokeWidth", "userSpaceOnUse", "objectBoundingBox", "stroke fill markers", "table", "discrete", "gamma", "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21",
];

fn number_spans(s: &str) -> Vec<(usize, usize)> {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_digit() {
            let st = i;
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            out.push((st, i));
        } else {
            i += 1;
        }
    }
    out
}

/// The spans of attribute values: between `="` and the next `"`.
fn value_spans(s: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(i) = s[from..].find("=\"") {
        let st = from + i + 2;
        match s[st..].find('"') {
            Some(j) => {
                out.push((st, st + j));
                from = st + j + 1;
            }
            None => break,
        }
    }
    out
}

fn boundary(s: &str, mut i: usize) -> usize {
    i = i.min(s.len());
    while !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn mutate_once(rng: &mut Rng, s: &mut String) {
    if s.is_empty() {
        s.push('<');
        return;
    }
    match rng.below(12) {
        // a number becomes an extreme number
        0..=3 => {
            let spans = number_spans(s);
            if !spans.is_empty() {
                let (a, b) = spans[rng.below(spans.len())];
                s.replace_range(a..b, rng.pick(NUMBERS));
            }
        }
        // an attribute value becomes a hostile one
        4..=6 => {
            let spans = value_spans(s);
            if !spans.is_empty() {
                let (a, b) = spans[rng.below(spans.len())];
                if rng.below(4) == 0 {
                    // a value of another attribute
                    let (c, d) = spans[rng.below(spans.len())];
                    let v = s[c..d].to_string();
                    s.replace_range(a..b, &v);
                } else {
                    s.replace_range(a..b, rng.pick(VALUES));
                }
            }
        }
        // cut the text
        7 => {
            let i = boundary(s, rng.below(s.len()));
            s.truncate(i);
        }
        // repeat a piece somewhere else
        8 => {
            let a = boundary(s, rng.below(s.len()));
            let b = boundary(s, a + rng.below(200));
            let at = boundary(s, rng.below(s.len()));
            let piece = s[a..b].to_string();
            s.insert_str(at, &piece);
        }
        // remove a piece
        9 => {
            let a = boundary(s, rng.below(s.len()));
            let b = boundary(s, a + rng.below(60));
            s.replace_range(a..b, "");
        }
        // one byte becomes a syntax character
        10 => {
            let i = rng.below(s.len());
            if s.is_char_boundary(i) && s.is_char_boundary(i + 1) {
                let c = rng.pick(&["<", ">", "\"", "'", "/", "=", "&", ";", "#", "(", ")", "%", "-", "e", " ", ",", "{", "}", ":", "\u{80}", "é"]);
                s.replace_range(i..i + 1, c);
            }
        }
        // a value repeated many times (long lists)
        _ => {
            let spans = value_spans(s);
            if !spans.is_empty() {
                let (a, b) = spans[rng.below(spans.len())];
                let v = format!("{} ", &s[a..b]).repeat(1 + rng.below(40));
                s.replace_range(a..b, &v);
            }
        }
    }
}

static LAST_PANIC: Mutex<String> = Mutex::new(String::new());

struct Found {
    count: usize,
    text: String,
}

fn note(found: &mut BTreeMap<String, Found>, key: String, text: &str) {
    let e = found.entry(key).or_insert_with(|| Found { count: 0, text: text.into() });
    e.count += 1;
    if text.len() < e.text.len() {
        e.text = text.into();
    }
}

/// Count nodes and path commands.
fn measure(nodes: &[Node], cmds: &mut usize, count: &mut usize, bad: &mut usize) {
    for n in nodes {
        *count += 1;
        match n {
            Node::Shape(it) => {
                *cmds += it.path.len();
                for c in &it.path {
                    let ok = match c {
                        PathCmd::MoveTo(x, y) | PathCmd::LineTo(x, y) => x.is_finite() && y.is_finite(),
                        PathCmd::QuadTo(a, b, c, d) => [a, b, c, d].iter().all(|v| v.is_finite()),
                        PathCmd::CubicTo(a, b, c, d, e, f) => [a, b, c, d, e, f].iter().all(|v| v.is_finite()),
                        PathCmd::Close => true,
                    };
                    if !ok {
                        *bad += 1;
                    }
                }
            }
            Node::Group(g) => measure(&g.children, cmds, count, bad),
            _ => {}
        }
    }
}

const ALLOC_CAP: usize = 256 << 20;
const TIME_CAP: f64 = 2.0;

fn check(found: &mut BTreeMap<String, Found>, text: &str) -> Option<Svg> {
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let t = Instant::now();
    let r = catch_unwind(AssertUnwindSafe(|| rf_svg::parse(text)));
    let secs = t.elapsed().as_secs_f64();
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base);
    if secs > TIME_CAP {
        note(found, format!("SLOW over {TIME_CAP} s"), text);
        eprintln!("slow: {secs:.1} s for {} bytes", text.len());
    }
    if peak > ALLOC_CAP {
        note(found, format!("ALLOC over {} MiB live", ALLOC_CAP >> 20), text);
        eprintln!("alloc: {} MiB live for {} bytes", peak >> 20, text.len());
    }
    match r {
        Err(_) => {
            let msg = LAST_PANIC.lock().unwrap().clone();
            note(found, format!("PANIC {}", msg.chars().take(200).collect::<String>().replace(|c: char| c.is_ascii_digit(), "#")), text);
            None
        }
        Ok(Ok(svg)) => {
            let (mut cmds, mut count, mut bad) = (0, 0, 0);
            measure(&svg.nodes, &mut cmds, &mut count, &mut bad);
            if cmds > 2_100_000 {
                note(found, "LIMIT more than 2 million path commands".into(), text);
            }
            if !svg.width.is_finite() || !svg.height.is_finite() {
                note(found, "NUMBER size of the svg is not finite".into(), text);
            }
            if bad > 0 {
                note(found, "NUMBER a path coordinate is not finite".into(), text);
            }
            Some(svg)
        }
        Ok(Err(_)) => None,
    }
}

fn hunt(iters: u64, seed: u64) -> BTreeMap<String, Found> {
    std::panic::set_hook(Box::new(|info| {
        let loc = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        let msg = info.payload().downcast_ref::<String>().cloned().or_else(|| info.payload().downcast_ref::<&str>().map(|s| s.to_string())).unwrap_or_default();
        *LAST_PANIC.lock().unwrap() = format!("{loc}: {msg}");
    }));
    let mut rng = Rng(seed | 1);
    let mut found = BTreeMap::new();
    for s in SEEDS {
        assert!(rf_svg::parse(s).is_ok(), "seed does not parse: {:?}", rf_svg::parse(s).err());
    }
    for i in 0..iters {
        let mut text = SEEDS[(i % SEEDS.len() as u64) as usize].to_string();
        for _ in 0..1 + rng.below(4) {
            mutate_once(&mut rng, &mut text);
        }
        check(&mut found, &text);
        // the path and colour parsers alone
        if i % 4 == 0 {
            let spans = value_spans(&text);
            if !spans.is_empty() {
                let (a, b) = spans[rng.below(spans.len())];
                let v = text[a..b].to_string();
                let r = catch_unwind(AssertUnwindSafe(|| {
                    let _ = rf_svg::parse_path(&v);
                    let _ = rf_svg::parse_color(&v);
                }));
                if r.is_err() {
                    let msg = LAST_PANIC.lock().unwrap().clone();
                    note(&mut found, format!("PANIC (path or colour) {msg}"), &v);
                }
            }
        }
    }
    let _ = std::panic::take_hook();
    found
}

/// BUG: `Style::substitute` (rf-svg/src/style.rs) replaces `var()` by the
/// text of the custom property, which may hold more `var()`. Only the
/// depth has a limit (16 levels); the size of the result and the count of
/// replacements have none. A property that names the one before it four
/// times makes four times the text at every level.
///
/// Here 10 levels with 4 references each (a text of about 800 bytes) make
/// 16 MiB of text. With 8 references and 15 levels (about 2 KB) the same
/// SVG asks for 8^15 = 35 * 10^12 replacements: the parse never ends and
/// takes all memory. For `<svg src=...>` the parse runs on the UI thread.
/// The CSS of the UI itself has a limit for this (`MAX_VALUE_LEN` in
/// rf-markup/src/cascade.rs); the SVG code has none.
#[test]
#[ignore = "bug: var() in an SVG multiplies text without a limit"]
fn var_cannot_multiply_text_without_end() {
    let (levels, refs) = (10, 4);
    let mut style = String::from("--v0:xxxxxxxxxxxxxxxx;");
    for i in 1..=levels {
        style.push_str(&format!("--v{i}:{};", format!("var(--v{}) ", i - 1).repeat(refs)));
    }
    style.push_str(&format!("fill:var(--v{levels}) y"));
    let svg = format!("<svg width=\"10\" height=\"10\"><rect width=\"1\" height=\"1\" style=\"{style}\"/></svg>");
    let base = LIVE.load(Ordering::Relaxed);
    PEAK.store(base, Ordering::Relaxed);
    let t = Instant::now();
    let r = rf_svg::parse(&svg);
    let secs = t.elapsed().as_secs_f64();
    let peak = PEAK.load(Ordering::Relaxed).saturating_sub(base);
    eprintln!("svg text: {} bytes; parse ok: {}; {secs:.2} s; peak {} KiB", svg.len(), r.is_ok(), peak >> 10);
    assert!(peak < 1 << 20, "an SVG of {} bytes took {} MiB while parsing ({secs:.2} s)", svg.len(), peak >> 20);
}

#[test]
#[ignore = "hunt: slow mutation fuzzer, run by hand"]
fn hunt_svg() {
    let env = |k: &str| std::env::var(k).ok().and_then(|s| s.parse::<u64>().ok());
    let iters = env("BH_ITERS").unwrap_or(3000);
    let seed = env("BH_SEED").unwrap_or(0xB06_0002);
    let found = hunt(iters, seed);
    for (i, (key, f)) in found.iter().enumerate() {
        let path = format!("/tmp/claude-1000/bh/bh-sec-svg-s{seed}-{i}.svg");
        let _ = std::fs::write(&path, &f.text);
        eprintln!("FOUND x{} {key}\n    smallest input ({} bytes) saved to {path}", f.count, f.text.len());
    }
    assert!(found.is_empty(), "{} kinds of failure, see above", found.len());
}
