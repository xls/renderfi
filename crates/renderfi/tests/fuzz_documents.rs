//! Whole-document fuzzing of the sandbox: random markup, CSS, includes and
//! files from a fake loader are loaded as documents that are not trusted.
//! For every document:
//!
//! - nothing panics (parsing, building, styling, layout, drawing, hit
//!   tests, input, decoding the "files");
//! - the limits of the policy hold;
//! - nothing leaves the container: the picture outside it is the same as
//!   without the document, no point outside it hits a node of the
//!   document, and no action leaves that is not on the policy's list;
//! - the app around it keeps its own styles.
//!
//! The run is the same every time. A longer one:
//! `RF_FUZZ_ITERS=200000 RF_FUZZ_SEED=7 cargo test --release -p renderfi --test fuzz_documents -- --nocapture`

use renderfi::{AssetSource, DocumentLimits, DocumentPolicy, DocumentSource, Input, Modifiers, NodeId, OriginPolicy, PayloadKind, PointerButton, Ui};
use std::borrow::Cow;
use std::time::{Duration, Instant};

/// A small random number source (xorshift): the same numbers on every run.
/// `clean`: make only text that parses and builds (hostile in what it
/// asks for, not in its form), so that the document loads and the later
/// stages are tested too.
#[derive(Clone)]
struct Rng(u64, bool);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1, false)
    }
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn clean(&self) -> bool {
        self.1
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

const TAGS: &[&str] = &["box", "box", "box", "text", "text", "image", "svg", "input", "textarea", "span", "b", "i", "code", "include", "repeat", "canvas", "splitter", "button", "script", "component", "slot", "x-widget", "link", "style"];
const CLASSES: &[&str] = &["a", "b", "c", "row", "heading", "open"];
const IDS: &[&str] = &["title", "root", "frame", "x", "y", "z"];
const FILES: &[&str] = &["a.rfml", "b.rfml", "sub/c.rfml", "../app/secret.rfml", "/etc/hostname", "file:///etc/passwd", "https://evil.example/x.rfml", "http://127.0.0.1:1/x", "look.css", "more.css", "pic.qoi", "bad.qoi", "big.qoi", "icon.svg", "junk.png", "//host/x", "fuzz/a.rfml", "fuzz/pic.qoi", "", " ", "\u{0}", "a.rfml?x=1#y"];
const PROPS: &[&str] = &[
    "width", "height", "left", "top", "right", "bottom", "position", "background-color", "color", "opacity", "transform", "transform-origin", "overflow", "display", "flex-direction", "flex-grow", "flex-shrink", "gap", "padding", "margin", "border-width",
    "border-color", "border-radius", "font-size", "line-height", "transition", "animation", "modal", "inert", "pointer-events", "cursor", "box-shadow", "min-width", "max-height", "z-index", "bogus", "--v", "text", "src", "on-click",
];
const VALUES: &[&str] = &[
    "0", "1", "10", "100", "5000", "-5000", "99999999", "-99999999", "1e30", "NaN", "inf", "50%", "-50%", "1000%", "auto", "absolute", "relative", "fixed", "none", "row", "column", "scroll", "hidden", "visible", "true", "false", "#ff0000", "#00ff0080",
    "red", "transparent", "var(--v)", "var(--v, var(--v))", "calc(100% + 5000px)", "calc(1/0)", "scale(50)", "scale(-3, 0)", "rotate(45deg)", "translate(-9999px, -9999px)", "matrix(1, 2, 3, 4, 5, 6)", "translate(1e30px, 0) scale(1e30)",
    "all 0.1s", "spin 0.01s infinite", "width 1e9s", "0 0 5000px #000000", "url(pic.qoi)", "url(https://evil.example/leak)", "", "\u{feff}", "💥",
];
const ACTIONS: &[&str] = &["ok", "ok-text", "delete-account", "widget:close", "app.quit", "nav:home", ""];
const PATHS: &[&str] = &["feed.title", "feed.items", "user.token", "item.name", "item", "a..b", "feed"];

/// Declarations that every element takes, with values that try to get
/// out of the container or to cost a lot.
const DECLS: &[&str] = &[
    "width: 5000", "width: 50%", "width: auto", "height: 5000", "height: 1", "min-width: 99999", "max-height: 3", "left: -5000", "left: 9999", "top: -5000", "top: 40", "right: -300", "bottom: -300", "position: absolute", "position: relative",
    "background-color: #ff0000", "background-color: #00ff0080", "color: #ffffff", "opacity: 0.5", "opacity: 1", "transform: scale(50)", "transform: translate(-9999px, -9999px)", "transform: rotate(45deg)", "transform: scale(-3, 0.1) translate(500px, 0)",
    "overflow: visible", "overflow: hidden", "overflow: scroll", "display: none", "flex-direction: row", "flex-direction: column", "flex-grow: 1000", "flex-shrink: 0", "gap: 99999", "padding: 5000", "margin: -5000", "margin: 300", "border-width: 500",
    "border-color: #0000ff", "border-radius: 9999", "font-size: 5000", "font-size: 1", "line-height: 50", "transition: all 0.1s", "animation: spin 0.01s infinite", "pointer-events: none", "box-shadow: 0 0 5000px #000000", "cursor: pointer",
];

/// Markup that parses and builds: built-in elements, valid attributes.
fn gen_clean(r: &mut Rng, depth: usize, out: &mut String) {
    let n = if depth == 0 { 1 + r.below(3) } else { r.below(5) };
    for _ in 0..n {
        if out.len() > 6000 {
            return;
        }
        if r.chance(6) {
            out.push_str("<style>");
            gen_css(r, out);
            out.push_str("</style>");
            continue;
        }
        if r.chance(4) {
            out.push_str(&format!(r#"<link rel="stylesheet" href="{}"/>"#, r.pick(&["look.css", "more.css", "fuzz/look.css", "https://evil.example/x.css", "../app/app.css"])));
            continue;
        }
        if r.chance(2) {
            let count = [10, 70, 300, 3000][r.below(4)];
            if r.chance(50) {
                out.push_str(&"<box>".repeat(count));
                out.push_str(&"</box>".repeat(count));
            } else {
                out.push_str(&"<box/>".repeat(count));
            }
            continue;
        }
        let tag = r.pick(&["box", "box", "box", "box", "text", "text", "image", "svg", "input", "textarea", "include", "canvas"]);
        out.push('<');
        out.push_str(tag);
        let mut used = [false; 6];
        for _ in 0..r.below(4) {
            let k = r.below(6);
            if std::mem::replace(&mut used[k], true) {
                continue;
            }
            out.push(' ');
            match k {
                0 => out.push_str(&format!(r#"id="{}""#, r.pick(IDS))),
                1 => out.push_str(&format!(r#"class="{} {}""#, r.pick(CLASSES), r.pick(CLASSES))),
                2 => {
                    out.push_str("style=\"");
                    for _ in 0..r.below(6) {
                        out.push_str(r.pick(DECLS));
                        out.push_str("; ");
                    }
                    out.push('"');
                }
                3 if matches!(tag, "image" | "svg" | "include") => out.push_str(&format!(r#"src="{}""#, r.pick(FILES).trim_matches('\0'))),
                4 => out.push_str(&format!(r#"on-click="{}""#, r.pick(ACTIONS))),
                5 => out.push_str(&format!(r#"{}="{}""#, r.pick(&["on-press", "on-hover", "on-key", "on-drag"]), r.pick(ACTIONS))),
                _ => out.push_str("disabled"),
            }
        }
        match tag {
            "box" if depth < 9 => {
                out.push('>');
                gen_clean(r, depth + 1, out);
                out.push_str("</box>");
            }
            "text" => {
                out.push('>');
                out.push_str(r.pick(&["hello", "a &lt; b", "x", "many words that wrap over the lines of a small box", "💥"]));
                if r.chance(30) {
                    out.push_str("<b>bold</b> <i>it</i>");
                }
                out.push_str("</text>");
            }
            _ => out.push_str("/>"),
        }
    }
}

/// Random markup: mostly well formed, with some damage.
fn gen_markup(r: &mut Rng, depth: usize, out: &mut String) {
    if r.clean() {
        return gen_clean(r, depth, out);
    }
    let n = if depth == 0 { 1 + r.below(3) } else { r.below(5) };
    for _ in 0..n {
        if out.len() > 6000 {
            return;
        }
        if r.chance(15) {
            out.push_str(r.pick(&["hello", " world ", "&amp;", "&bogus;", "&#0;", "<", "]]>", "a &lt; b", "💥", "\u{202e}rtl"]));
            continue;
        }
        if r.chance(6) {
            out.push_str("<style>");
            gen_css(r, out);
            out.push_str("</style>");
            continue;
        }
        if r.chance(4) {
            out.push_str(&format!(r#"<link rel="stylesheet" href="{}"/>"#, r.pick(FILES)));
            continue;
        }
        if r.chance(2) {
            // very deep or very wide
            let (tag, count) = (r.pick(&["box", "text", "span"]), [10, 70, 300, 3000][r.below(4)]);
            if r.chance(50) {
                out.push_str(&format!("<{tag}>").repeat(count));
                out.push_str(&format!("</{tag}>").repeat(count));
            } else {
                out.push_str(&format!("<{tag}/>").repeat(count));
            }
            continue;
        }
        let tag = r.pick(TAGS);
        out.push('<');
        out.push_str(tag);
        for _ in 0..r.below(4) {
            out.push(' ');
            match r.below(12) {
                0 => out.push_str(&format!(r#"id="{}""#, r.pick(IDS))),
                1 => out.push_str(&format!(r#"class="{} {}""#, r.pick(CLASSES), r.pick(CLASSES))),
                2 | 3 => {
                    out.push_str("style=\"");
                    for _ in 0..r.below(5) {
                        out.push_str(&format!("{}: {}; ", r.pick(PROPS), r.pick(VALUES)));
                    }
                    out.push('"');
                }
                4 | 5 => out.push_str(&format!(r#"src="{}""#, r.pick(FILES))),
                6 => out.push_str(&format!(r#"on-click="{}""#, r.pick(ACTIONS))),
                7 => out.push_str(&format!(r#"{}="{}""#, r.pick(&["on-press", "on-load", "on-error", "on-hover", "on-key", "on-drag", "on-change"]), r.pick(ACTIONS))),
                8 => out.push_str(r.pick(&["modal", "disabled", "inert", "checked", "autofocus", "scoped", "debug-only"])),
                9 => out.push_str(&format!("{}={{{}}}", r.pick(&["text", "each", "src", "class", "width"]), r.pick(PATHS))),
                10 => out.push_str(&format!(r#"{}="{}""#, r.pick(PROPS), r.pick(VALUES))),
                _ => out.push_str(r.pick(&["=", "\"", "x=y", "a='b", "{", "<", "rel=\"component\"", "name=\"box\"", "props=\"a b:int=x\""])),
            }
        }
        if r.chance(25) {
            out.push_str("/>");
        } else {
            out.push('>');
            if depth < 9 {
                gen_markup(r, depth + 1, out);
            }
            if !r.chance(3) {
                out.push_str(&format!("</{}>", if r.chance(3) { r.pick(TAGS) } else { tag }));
            }
        }
    }
}

fn gen_selector(r: &mut Rng, out: &mut String) {
    let most = if r.chance(5) { 30 } else { 4 };
    let clean = r.clean();
    for i in 0..1 + r.below(most) {
        if i > 0 {
            out.push_str(r.pick(if clean { &[" ", " ", " > ", ", "] } else { &[" ", " ", " > ", " + ", ", "] }));
        }
        match r.below(if clean { 9 } else { 12 }) {
            0 | 1 => out.push_str(r.pick(TAGS)),
            2 | 3 => out.push_str(&format!(".{}", r.pick(CLASSES))),
            4 => out.push_str(&format!("#{}", r.pick(IDS))),
            5 => out.push('*'),
            6 => out.push_str(&format!("[{}={}]", r.pick(&["class", "id", "text", "src"]), r.pick(CLASSES))),
            7 => out.push_str(&format!("[{}]", r.pick(&["disabled", "modal", "src"]))),
            8 => out.push_str(r.pick(&[":hover", ":active", ":focus", ":root", ":first-child", ":last-child", ":checked", ":loading"])),
            9 => out.push_str(r.pick(&[":host", ":host(.a)", "::part(x)", "box::part(thumb)", ":not(.a)", "::before"])),
            10 => out.push_str(&format!("{}.{}:hover", r.pick(TAGS), r.pick(CLASSES))),
            _ => out.push_str(r.pick(&["", "{", "}", "@", "\\", "💥"])),
        }
    }
}

fn gen_css(r: &mut Rng, out: &mut String) {
    if r.clean() {
        for _ in 0..r.below(8) {
            match r.below(10) {
                0 => out.push_str(&format!("@keyframes {} {{ from {{ {} }} to {{ {} }} }}\n", r.pick(&["spin", "pulse", "x"]), r.pick(DECLS), r.pick(DECLS))),
                1 => {
                    out.push_str(&format!("@media (min-width: {}px) {{ ", r.below(500)));
                    gen_selector(r, out);
                    out.push_str(&format!(" {{ {} }} }}\n", r.pick(DECLS)));
                }
                2 => {
                    out.push_str(r.pick(&[":host", "box::part(x)", "#frame", "#root", "#title", ".heading", "*", "[class=heading] box", "#root box"]));
                    out.push_str(&format!(" {{ {}; {}; modal: true }}\n", r.pick(DECLS), r.pick(DECLS)));
                }
                _ => {
                    gen_selector(r, out);
                    out.push_str(" { ");
                    for _ in 0..r.below(5) {
                        out.push_str(&format!("{}{}; ", r.pick(DECLS), if r.chance(10) { " !important" } else { "" }));
                    }
                    out.push_str("}\n");
                }
            }
        }
        return;
    }
    for _ in 0..r.below(8) {
        match r.below(14) {
            0 => out.push_str(&format!("@import \"{}\";\n", r.pick(FILES))),
            1 => {
                out.push_str(&format!("@keyframes {} {{ from {{ {}: {} }} to {{ {}: {} }} }}\n", r.pick(&["spin", "pulse", "x"]), r.pick(PROPS), r.pick(VALUES), r.pick(PROPS), r.pick(VALUES)));
            }
            2 => {
                out.push_str(&format!("@media (min-width: {}px) {{ ", r.below(500)));
                gen_selector(r, out);
                out.push_str(&format!(" {{ {}: {} }} }}\n", r.pick(PROPS), r.pick(VALUES)));
            }
            3 => out.push_str(r.pick(&["}", "{", "/*", "@font-face { }", "@charset \"x\";", "a { b: c", "!important"])),
            _ => {
                gen_selector(r, out);
                out.push_str(" { ");
                for _ in 0..r.below(5) {
                    out.push_str(&format!("{}: {}{}; ", r.pick(PROPS), r.pick(VALUES), if r.chance(10) { " !important" } else { "" }));
                }
                out.push_str("}\n");
            }
        }
    }
}

fn gen_svg(r: &mut Rng) -> String {
    let mut s = format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="{}" height="{}" viewBox="0 0 {} {}" preserveAspectRatio="{}">"#, r.pick(VALUES), r.pick(VALUES), r.below(50), r.below(50), r.pick(&["x", "xMidYMid", "none", "xMaxYMax slice", ""]));
    for _ in 0..r.below(8) {
        match r.below(6) {
            0 => s.push_str(&format!(r#"<rect id="p" width="{}" height="{}" fill="{}"/>"#, r.pick(VALUES), r.pick(VALUES), r.pick(&["red", "url(#g)", "url(#g) url(#g) url(#g) red", "none", "#12"]))),
            1 => s.push_str(&format!(r#"<path d="M{} {} L{} {} C1 2 3 4 5 6 A{} 2 0 1 1 9 9 z {}" stroke="red" stroke-dasharray="{}"/>"#, r.below(99), r.below(99), r.pick(VALUES), r.below(99), r.pick(VALUES), r.pick(&["", "Q", "M", "1e99"]), r.pick(&["1", "0.000001", "0", "-1", "1e30 1"]))),
            2 => s.push_str(&r##"<g><use href="#p"/><use href="#p"/>"##.repeat(1 + r.below(20))),
            3 => s.push_str(r##"<linearGradient id="g" href="#g"><stop offset="2" stop-color="red"/></linearGradient>"##),
            4 => s.push_str(&"<g>".repeat([1, 50, 400][r.below(3)])),
            _ => s.push_str(r.pick(&["</g>", "<svg>", "</svg>", "<!--", "<![CDATA[", "&e;", "<image href=\"file:///etc/passwd\"/>"])),
        }
    }
    s.push_str("</svg>");
    s
}

/// A tiny image, with its bytes damaged now and then, or a header that
/// claims a huge size.
fn gen_image(r: &mut Rng, path: &str) -> Vec<u8> {
    let mut f = b"qoif\0\0\0\x03\0\0\0\x02\x03\0".to_vec();
    f.extend_from_slice(&[0xFE, 9, 9, 9, 0xC4, 0, 0, 0, 0, 0, 0, 0, 1]);
    if path.contains("big") {
        f[4..12].copy_from_slice(&[0, 0, 0x4e, 0x20, 0, 0, 0x4e, 0x20]); // 20000 x 20000
    }
    if path.contains("bad") || path.contains("junk") {
        // other formats too: the first bytes pick the decoder
        let heads: [&[u8]; 8] = [b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\xff\xff\0\0\x40\0\x08\x06\0\0\0", b"GIF89a\xff\xff\xff\xff\x80\0\0", b"BM\0\0\0\0\0\0\0\0\x3a\0\0\0\x28\0\0\0\xff\xff\0\0\0\x40\0\0\x01\0\x08\0\x01\0\0\0", b"RIFF\x1e\0\0\0WEBPVP8X\x0a\0\0\0\x02\0\0\0\xfe\xff\0\xff\x3f\0ANMF\0\0\0\0", b"\xff\xd8\xff\xe0\0\x10JFIF", b"II*\0\x08\0\0\0", b"8BPS\0\x01\0\0\0\0\0\0\0\x03\0\0\x40\0\0\0\xff\xff\0\x08\0\x03", b"qoif"];
        f = heads[r.below(heads.len())].to_vec();
        for _ in 0..r.below(64) {
            f.push(r.next() as u8);
        }
    }
    for _ in 0..r.below(3) {
        let i = r.below(f.len());
        f[i] = r.next() as u8;
    }
    f
}

/// Every path has a file: what is in it comes from the path and the seed.
/// So includes can go on for ever, in chains and in circles.
struct FakeLoader {
    seed: u64,
}

impl AssetSource for FakeLoader {
    fn read(&self, path: &str) -> Option<Cow<'_, [u8]>> {
        let mut h = self.seed;
        for b in path.bytes() {
            h = (h ^ b as u64).wrapping_mul(0x100_0000_01b3);
        }
        let mut r = Rng::new(h);
        if r.chance(10) {
            return None;
        }
        r.1 = r.chance(60);
        let mut s = String::new();
        let bytes = match path.rsplit('.').next().unwrap_or("") {
            "rfml" => {
                gen_markup(&mut r, 3, &mut s);
                // chains: most files include another one
                if r.chance(70) {
                    s.push_str(&format!(r#"<include src="fuzz/n{}.rfml"/>"#, r.below(40)));
                }
                s.into_bytes()
            }
            "css" => {
                gen_css(&mut r, &mut s);
                s.into_bytes()
            }
            "svg" => gen_svg(&mut r).into_bytes(),
            _ => gen_image(&mut r, path),
        };
        Some(Cow::Owned(bytes))
    }
}

/// The app around the document: a root with a title, and the container.
fn app(seed: u64) -> (Ui, NodeId, NodeId) {
    let mut ui = Ui::with_threads(1);
    ui.set_time(0.0);
    ui.set_assets(FakeLoader { seed });
    // (`user-select: none`: the clicks of the test itself must not select
    // the app's title, which would change the picture of the app)
    ui.set_stylesheet("app", "#title { width: 60; height: 20; background-color: #224466; user-select: none } .heading { color: #ffffff }").unwrap();
    let root = ui
        .load_markup(
            r#"<box id="root" style="width: 200; height: 150; background-color: #102030">
                 <text id="title" class="heading" on-click="app-title">App</text>
                 <box id="frame" style="position: absolute; left: 40; top: 30; width: 120; height: 90"/>
               </box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    let frame = ui.find("frame").unwrap();
    (ui, frame, root)
}

fn picture(ui: &mut Ui) -> Vec<u32> {
    ui.update(200.0, 150.0);
    let s = ui.render(200, 150, 1.0);
    let mut out = Vec::with_capacity(200 * 150);
    for y in 0..150 {
        for x in 0..200 {
            out.push(s.pixel(x, y));
        }
    }
    out
}

fn inside(x: u32, y: u32) -> bool {
    (40..160).contains(&x) && (30..120).contains(&y)
}

/// Nodes and depth of the document below `node`.
fn measure(ui: &Ui, node: NodeId, depth: usize, count: &mut usize, deepest: &mut usize) {
    *deepest = (*deepest).max(depth);
    for &c in &ui.context().node(node).unwrap().children {
        *count += 1;
        measure(ui, c, depth + 1, count, deepest);
    }
}

/// One document. Returns (it loaded, the nodes it had).
fn run(seed: u64, baseline: &[u32]) -> (bool, usize) {
    let mut r = Rng::new(seed);
    let (mut ui, frame, _root) = app(seed);
    let limits = DocumentLimits {
        nodes: [5, 50, 400, 4000][r.below(4)],
        depth: [2, 8, 30, 64, 1000][r.below(5)],
        includes: r.below(6),
        include_depth: r.below(5),
        stylesheet_bytes: [0, 100, 4000, 1 << 20][r.below(4)],
        selector_parts: 1 + r.below(8),
        markup_bytes: [200, 5000, 1 << 20][r.below(3)],
        image_pixels: [1, 6, 10_000][r.below(3)],
        decoded_bytes: [0, 24, 1 << 20][r.below(3)],
        fonts: 0,
    };
    let mut policy = DocumentPolicy::untrusted().limits(limits).allow_action("ok", PayloadKind::None).allow_action("ok-text", PayloadKind::Text(64));
    if r.chance(60) {
        policy = policy.origins(OriginPolicy::same_origin());
    }
    policy.app_styles = r.chance(30);
    policy.attribute_selectors = r.chance(30);
    policy.popups = r.chance(20);
    if r.chance(30) {
        policy = policy.badge("Remote");
    }
    if r.chance(30) {
        policy = policy.allow_data("feed");
    }
    let badge = policy.badge.is_some();

    let mut text = String::new();
    r.1 = r.chance(70);
    let clean = r.clean();
    gen_markup(&mut r, 0, &mut text);
    if clean {
        // (a document has any number of roots)
    } else if r.chance(10) {
        // raw damage
        let mut bytes = text.into_bytes();
        for _ in 0..1 + r.below(6) {
            if !bytes.is_empty() {
                let i = r.below(bytes.len());
                bytes[i] = r.next() as u8;
            }
        }
        text = String::from_utf8_lossy(&bytes).into_owned();
    }
    let source = match r.below(3) {
        0 => DocumentSource::Markup { text: &text, base: None },
        1 => DocumentSource::Markup { text: &text, base: Some("fuzz/doc.rfml") },
        _ => DocumentSource::Markup { text: &text, base: Some(r.pick(&["https://site.example/ui/doc.rfml", "doc.rfml", "rfdoc1://b/x", "file:///tmp/x", "::"])) },
    };
    if std::env::var_os("RF_FUZZ_DUMP").is_some() {
        // for a failing seed: `RF_FUZZ_DUMP=1 RF_FUZZ_SEED=n RF_FUZZ_ITERS=1 ... -- --nocapture`
        eprintln!("seed {seed}: {source:?}\n{policy:?}");
    }
    let loaded = ui.load_document(frame, source, &policy).is_ok();

    // let the "files" arrive and the images decode (never for ever)
    let started = Instant::now();
    loop {
        ui.update(200.0, 150.0);
        if ui.assets_pending() == 0 || started.elapsed() > Duration::from_secs(5) {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
    assert!(started.elapsed() < Duration::from_secs(5), "seed {seed}: loads did not end");

    // the limits hold
    let (mut count, mut deepest) = (0, 0);
    measure(&ui, frame, 0, &mut count, &mut deepest);
    if !loaded {
        assert_eq!(count, 0, "seed {seed}: a refused document leaves nodes");
        assert!(ui.document_policy(frame).is_none());
    }
    // (rows of repeats and text nodes of the last element can add a few; includes each add their node)
    assert!(count <= limits.nodes + limits.includes + 1, "seed {seed}: {count} nodes, limit {}", limits.nodes);
    assert!(deepest <= limits.depth.min(256) + limits.include_depth + 2, "seed {seed}: depth {deepest}, limit {}", limits.depth);
    assert!(deepest <= 256 + 2, "seed {seed}: depth {deepest}");

    // the app's own node keeps its style, and is still found by its id
    let title = ui.find("title").expect("the app's title");
    assert_eq!(ui.document_of(title), None, "seed {seed}");
    let l = ui.layout(title).unwrap();
    assert_eq!((l.rect.width, l.rect.height, l.style.paint.background, l.style.text.color), (60.0, 20.0, 0xFF22_4466, 0xFFFF_FFFF), "seed {seed}: the app's style changed");
    assert!(ui.modal_scope().is_none(), "seed {seed}: the document made the app inert");

    // the picture outside the container is the picture without the document
    let now = picture(&mut ui);
    for y in 0..150u32 {
        for x in 0..200u32 {
            if !inside(x, y) {
                let i = (y * 200 + x) as usize;
                assert_eq!(now[i], baseline[i], "seed {seed}: the pixel at {x},{y} changed (outside the container){}", if badge { " with a badge" } else { "" });
            }
        }
    }

    // input: outside the container nothing of the document is hit; no
    // action leaves that is not on the list
    for _ in 0..12 {
        let (x, y) = (r.below(200) as f32 + 0.5, r.below(150) as f32 + 0.5);
        if let Some(hit) = ui.hit_test(x, y)
            && !inside(x as u32, y as u32)
        {
            assert_eq!(ui.document_of(hit), None, "seed {seed}: a node of the document is hit at {x},{y}");
        }
        let mut actions = ui.input(Input::PointerMove { x, y });
        actions.extend(ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() }));
        actions.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
        if r.chance(20) {
            actions.extend(ui.input(Input::Wheel { dx: 0.0, dy: 30.0 }));
        }
        ui.update(200.0, 150.0);
        actions.extend(ui.take_actions());
        for a in &actions {
            let from_document = ui.context().node(a.node).is_some() && ui.document_of(a.node).is_some();
            assert!(!from_document || matches!(&*a.name, "ok" | "ok-text"), "seed {seed}: action '{}' left the document", a.name);
            // also with a node of the app as its node (the container, for
            // `on-load` and `on-error` of an include or a link at the top
            // of the document): the app itself sends only "app-title"
            assert!(matches!(&*a.name, "ok" | "ok-text" | "app-title"), "seed {seed}: action '{}' left the document with a node of the app", a.name);
            if &*a.name == "app-title" {
                assert_eq!(a.node, title);
            }
        }
    }
    let _ = ui.dump_tree();
    let _ = ui.take_warnings();
    let _ = ui.take_blocked_actions();
    // unloading leaves the app as it was
    ui.unload_document(frame);
    let after = picture(&mut ui);
    if let Some(i) = (0..after.len()).find(|&i| after[i] != baseline[i]) {
        panic!("seed {seed}: the app is not as before after unloading: the pixel at {},{} is {:08x}, was {:08x}", i % 200, i / 200, after[i], baseline[i]);
    }
    (loaded, count)
}

#[test]
fn random_documents_stay_in_the_sandbox() {
    let iters: u64 = std::env::var("RF_FUZZ_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
    let first: u64 = std::env::var("RF_FUZZ_SEED").ok().and_then(|v| v.parse().ok()).unwrap_or(1);
    let baseline = {
        let (mut ui, _, _) = app(0);
        picture(&mut ui)
    };
    let started = Instant::now();
    let (mut loaded, mut nodes) = (0, 0);
    for seed in first..first + iters {
        let (ok, count) = run(seed, &baseline);
        loaded += u64::from(ok);
        nodes += count;
        if iters > 2000 && seed % 1000 == 0 {
            eprintln!("seed {seed} ({:?})", started.elapsed());
        }
    }
    eprintln!("{iters} documents in {:?}: {loaded} loaded, {nodes} nodes built", started.elapsed());
    // the test is worth something only when a good part of the documents load
    assert!(loaded * 5 >= iters, "only {loaded} of {iters} documents loaded");
}

/// The parsers alone, with plain random bytes and damaged text: no panic.
#[test]
fn random_text_does_not_crash_the_parsers() {
    let iters: u64 = std::env::var("RF_FUZZ_ITERS").ok().and_then(|v| v.parse().ok()).unwrap_or(400);
    for seed in 1..=iters * 5 {
        let mut r = Rng::new(seed ^ 0xabcdef);
        let mut text = String::new();
        match r.below(3) {
            0 => gen_markup(&mut r, 0, &mut text),
            1 => gen_css(&mut r, &mut text),
            _ => text = gen_svg(&mut r),
        }
        let mut bytes = text.into_bytes();
        for _ in 0..r.below(10) {
            if !bytes.is_empty() {
                let i = r.below(bytes.len());
                bytes[i] = r.next() as u8;
            }
        }
        let text = String::from_utf8_lossy(&bytes);
        let _ = rf_markup::parse_document(&text);
        let _ = rf_markup::parse_stylesheet_partial(&text);
        let _ = rf_markup::parse_selectors(&text);
        let _ = rf_svg::parse(&text);
    }
}
