//! A subset of the Web Platform Tests (WPT) as box checks.
//!
//! `scripts/wpt_import.py` turns the WPT tests that use
//! check-layout-th.js into pages of the HTML preset in `tests/wpt/`. The
//! expected boxes are attributes in the markup (`data-expected-width`,
//! `data-offset-x` ...). This test loads each page in an 800 x 600 window
//! and compares the attributes with the layout, by the rules of
//! check-layout-th.js: the nodes the page's selector matches are the
//! subtests; a subtest checks the parent of its node and every node in
//! its node's subtree; a value is right when it is less than 1 px off.
//!
//! `tests/wpt/expected-failures.txt` lists the pages with failing
//! subtests (failing/all and the first failure). The test fails when a
//! page fails more or fewer subtests than the file says: a new failure is
//! a regression, a new pass means the file is old.
//!
//! - `RF_WPT_WRITE=1` writes the file new (look at the difference first).
//! - `RF_WPT_ONLY=css-flexbox/align,gap-` runs only the pages whose path
//!   has one of the parts.
//! - `RF_WPT_DUMP=1` prints the tree of each page (`Ui::dump_tree`).
//! - `RF_WPT_VERBOSE=1` prints every failing check.

use renderfi::{DirAssets, Font, NodeId, Ui};
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

const WIDTH: f32 = 800.0;
const HEIGHT: f32 = 600.0;

fn dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/wpt")
}

/// The pages, as paths relative to `tests/wpt`, sorted.
fn pages(root: &Path) -> Vec<String> {
    fn walk(root: &Path, at: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(at) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                walk(root, &p, out);
            } else if p.extension().is_some_and(|x| x == "html") {
                out.push(p.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut out = Vec::new();
    walk(root, root, &mut out);
    out.sort();
    out
}

/// What one page gave.
struct Outcome {
    failed: usize,
    total: usize,
    /// The first failure, or why the page did not load.
    first: String,
    /// Every failing check (for `RF_WPT_VERBOSE`).
    all: Vec<String>,
}

fn run_page(root: &Path, rel: &str, ahem: &[u8]) -> Outcome {
    let src = std::fs::read_to_string(root.join(rel)).unwrap();
    let (head, body) = src.split_once('\n').unwrap_or(("", &src));
    let selector = head.split_once("check: ").and_then(|(_, s)| s.strip_suffix(" -->")).unwrap_or("body").to_string();
    let mut ui = Ui::with_threads(1);
    ui.set_assets(DirAssets::new(root));
    ui.fonts_mut().add(Font::from_bytes(ahem.to_vec()).expect("Ahem parses"));
    // A browser's default is `box-sizing: content-box`; renderfi's is
    // `border-box`, also with the HTML preset (porting-from-the-web.md). The
    // rule comes first, so the page's own rules win over it.
    let body = body.replacen("<style>", "<style>* { box-sizing: content-box }\n", 1);
    let markup = format!("<link rel=\"preset\" href=\"html\">\n{body}");
    let fail = |why: String| Outcome { failed: 1, total: 1, first: why.clone(), all: vec![why] };
    // An element HTML does not know (a custom element, `<container>`) is an
    // inline element of no meaning, as in a browser: a span.
    let mut doc = ui.load_markup(&markup);
    for _ in 0..8 {
        let unknown = match &doc {
            Err(e) => e.iter().find_map(|d| d.message.strip_prefix("unknown element <").and_then(|m| m.split_once('>')).map(|(t, _)| t.to_string())),
            Ok(_) => None,
        };
        let Some(tag) = unknown else { break };
        if ui.context_mut().add_type(&tag, "span", "an unknown HTML element", &[], Vec::new()).is_err() {
            break;
        }
        doc = ui.load_markup(&markup);
    }
    let doc = match doc {
        Ok(d) => d,
        Err(e) => {
            let msg = e.first().map(|d| d.message.clone()).unwrap_or_default();
            return fail(format!("does not load: {}", one_line(&msg)));
        }
    };
    if let Err(e) = ui.set_root(doc) {
        return fail(format!("no root: {e}"));
    }
    ui.set_time(0.0);
    for _ in 0..3 {
        ui.update(WIDTH, HEIGHT);
    }
    if std::env::var_os("RF_WPT_DUMP").is_some() {
        println!("{rel}:\n{}", ui.dump_tree());
    }
    let nodes = match ui.select(&selector) {
        Ok(n) => n,
        Err(e) => return fail(format!("selector {selector:?}: {}", one_line(&e.message))),
    };
    if nodes.is_empty() {
        return fail(format!("selector {selector:?} matches nothing"));
    }
    let mut out = Outcome { failed: 0, total: nodes.len(), first: String::new(), all: Vec::new() };
    for (i, &n) in nodes.iter().enumerate() {
        let mut errors = Vec::new();
        if let Some(p) = ui.context().node(n).and_then(|x| x.parent) {
            check_node(&ui, p, &mut errors);
        }
        let mut stack = vec![n];
        while let Some(x) = stack.pop() {
            check_node(&ui, x, &mut errors);
            if let Some(node) = ui.context().node(x) {
                stack.extend(node.children.iter().rev());
            }
        }
        if !errors.is_empty() {
            out.failed += 1;
            if out.first.is_empty() {
                out.first = format!("#{}: {}", i + 1, errors[0]);
            }
            out.all.extend(errors.into_iter().map(|e| format!("#{}: {e}", i + 1)));
        }
    }
    out
}

fn one_line(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > 120 { s.chars().take(117).collect::<String>() + "..." } else { s }
}

/// A short name of a node for messages: its tag, id and class.
fn describe(ui: &Ui, n: NodeId) -> String {
    let ctx = ui.context();
    let mut s = ctx.node(n).and_then(|node| ctx.registry().get(node.ty)).and_then(|t| ctx.atom_name(t.name)).map(|a| a.to_string()).unwrap_or_default();
    let attr = |name: &str| ui.get(n, name).ok().and_then(|v| v.as_str().map(str::to_string)).filter(|v| !v.is_empty());
    if let Some(id) = attr("id") {
        let _ = write!(s, "#{id}");
    }
    if let Some(class) = attr("class") {
        for c in class.split_whitespace() {
            let _ = write!(s, ".{c}");
        }
    }
    s
}

fn type_name(ui: &Ui, n: NodeId) -> String {
    let ctx = ui.context();
    ctx.node(n).and_then(|node| ctx.registry().get(node.ty)).and_then(|t| ctx.atom_name(t.name)).map(|a| a.to_string()).unwrap_or_default()
}

/// The boxes of a node as the DOM gives them.
struct Boxes {
    offset: (f32, f32, f32, f32),
    client: (f32, f32),
    client_left_top: (f32, f32),
    scroll: (f32, f32),
}

/// The offsetParent's padding-box corner, or the origin when it is the
/// body or there is none (CSSOM View: offsetLeft and offsetTop).
fn offset_origin(ui: &Ui, n: NodeId) -> (f32, f32) {
    let ctx = ui.context();
    if type_name(ui, n) == "body" {
        return (f32::NAN, f32::NAN);
    }
    if ui.layout(n).is_some_and(|l| l.style.layout.position == rf_layout::Position::Fixed && l.style.positioned) {
        return (0.0, 0.0);
    }
    let mut at = ctx.node(n).and_then(|x| x.parent);
    while let Some(p) = at {
        if type_name(ui, p) == "body" {
            return (0.0, 0.0);
        }
        if let Some(l) = ui.layout(p)
            && (l.style.positioned || l.style.sticky)
            && !l.is_span
        {
            let b = &l.style.layout.border;
            return (l.rect.x + b.left, l.rect.y + b.top);
        }
        at = ctx.node(p).and_then(|x| x.parent);
    }
    (0.0, 0.0)
}

fn boxes(ui: &Ui, n: NodeId) -> Boxes {
    let zero = Boxes { offset: (0.0, 0.0, 0.0, 0.0), client: (0.0, 0.0), client_left_top: (0.0, 0.0), scroll: (0.0, 0.0) };
    let Some(l) = ui.layout(n) else { return zero };
    if l.style.layout.display == rf_layout::Display::None {
        return zero;
    }
    let r = l.rect;
    let origin = offset_origin(ui, n);
    let (x, y) = if origin.0.is_nan() { (0.0, 0.0) } else { (r.x - origin.0, r.y - origin.1) };
    if l.is_span || l.style.inline {
        return Boxes { offset: (x, y, r.width, r.height), ..zero };
    }
    let b = &l.style.layout.border;
    let client = ((r.width - b.left - b.right).max(0.0), (r.height - b.top - b.bottom).max(0.0));
    let scroll = (client.0.max(l.content_size.0), client.1.max(l.content_size.1));
    Boxes { offset: (x, y, r.width, r.height), client, client_left_top: (b.left, b.top), scroll }
}

/// The used value of an `auto` margin (getComputedStyle gives it): the
/// room between the border box and the parent's content box on that side.
/// `None` when the margin is not `auto`. (`side`: top, right, bottom, left.)
fn used_margin(ui: &Ui, n: NodeId, side: usize) -> Option<f32> {
    let l = ui.layout(n)?;
    let m = &l.style.layout.margin;
    let d = [m.top, m.right, m.bottom, m.left][side];
    if !matches!(d, rf_layout::Dimension::Auto) {
        return None;
    }
    let p = ui.layout(ui.context().node(n)?.parent?)?;
    let (r, c) = (l.rect, p.content);
    Some([r.y - c.y, c.x + c.width - r.x - r.width, c.y + c.height - r.y - r.height, r.x - c.x][side])
}

/// The computed `display` as getComputedStyle gives it.
fn display(ui: &Ui, n: NodeId) -> String {
    use rf_layout::Display as D;
    let Some(l) = ui.layout(n) else { return "none".into() };
    let s = &l.style;
    let inline = s.inline_box;
    match s.layout.display {
        D::None => "none",
        D::Contents => "contents",
        _ if l.is_span || s.inline => "inline",
        _ if s.list_item => "list-item",
        // (a box that is not a flex or grid container by CSS is a flex box
        // inside: a block for CSS)
        D::Flex | D::Grid if !s.items && inline => "inline-block",
        D::Flex | D::Grid if !s.items => "block",
        D::Block if inline => "inline-block",
        D::Block => "block",
        D::Flex if inline => "inline-flex",
        D::Flex => "flex",
        D::Grid if inline => "inline-grid",
        D::Grid => "grid",
        #[allow(unreachable_patterns)]
        _ => "other",
    }
    .into()
}

fn check_node(ui: &Ui, n: NodeId, errors: &mut Vec<String>) {
    let attr = |name: &str| ui.get(n, name).ok().and_then(|v| v.as_str().map(str::to_string)).filter(|v| !v.is_empty());
    const NAMES: [&str; 21] = [
        "data-expected-width",
        "data-expected-height",
        "data-offset-x",
        "data-offset-y",
        "data-expected-client-width",
        "data-expected-client-height",
        "data-expected-scroll-width",
        "data-expected-scroll-height",
        "data-expected-bounding-client-rect-width",
        "data-expected-bounding-client-rect-height",
        "data-total-x",
        "data-total-y",
        "data-expected-display",
        "data-expected-padding-top",
        "data-expected-padding-right",
        "data-expected-padding-bottom",
        "data-expected-padding-left",
        "data-expected-margin-top",
        "data-expected-margin-right",
        "data-expected-margin-bottom",
        "data-expected-margin-left",
    ];
    let wanted: Vec<(&str, String)> = NAMES.iter().filter_map(|&k| attr(k).map(|v| (k, v))).collect();
    if wanted.is_empty() {
        return;
    }
    let b = boxes(ui, n);
    let model = ui.box_model(n);
    for (name, want) in wanted {
        let short = name.trim_start_matches("data-").trim_start_matches("expected-");
        if name == "data-expected-display" {
            let got = display(ui, n);
            if got != want {
                errors.push(format!("{} {short} {got}, expected {want}", describe(ui, n)));
            }
            continue;
        }
        let got = match name {
            "data-expected-width" => b.offset.2,
            "data-expected-height" => b.offset.3,
            "data-offset-x" => b.offset.0,
            "data-offset-y" => b.offset.1,
            "data-expected-client-width" => b.client.0,
            "data-expected-client-height" => b.client.1,
            "data-expected-scroll-width" => b.scroll.0,
            "data-expected-scroll-height" => b.scroll.1,
            "data-expected-bounding-client-rect-width" => model.as_ref().map_or(0.0, |m| m.border.width),
            "data-expected-bounding-client-rect-height" => model.as_ref().map_or(0.0, |m| m.border.height),
            "data-total-x" => b.offset.0 + b.client_left_top.0,
            "data-total-y" => b.offset.1 + b.client_left_top.1,
            _ => {
                // padding and margin: [top, right, bottom, left]
                let side = ["top", "right", "bottom", "left"].iter().position(|s| name.ends_with(s)).unwrap();
                let m = model.as_ref();
                if name.contains("padding") { m.map_or(0.0, |m| m.padding_widths[side]) } else { used_margin(ui, n, side).unwrap_or_else(|| m.map_or(0.0, |m| m.margin_widths[side])) }
            }
        };
        let exact = name.contains("padding") || name.contains("margin");
        let ok = match want.trim().parse::<f32>() {
            Ok(w) if exact => (got - w).abs() < 0.01,
            Ok(w) => (got - w).abs() < 1.0,
            Err(_) => false,
        };
        if !ok {
            errors.push(format!("{} {short} {}, expected {want}", describe(ui, n), (got * 100.0).round() / 100.0));
        }
    }
}

/// One line of the expectations: failing and all subtests, why (written
/// by hand, kept when the file is written new), the first failure.
struct Expected {
    failed: usize,
    total: usize,
    reason: String,
    first: String,
}

/// The expectations by page. A line is the page, failing/all, the reason
/// and the first failure, split by tabs.
fn read_expected(path: &Path) -> BTreeMap<String, Expected> {
    let mut out = BTreeMap::new();
    let Ok(text) = std::fs::read_to_string(path) else { return out };
    for line in text.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        let mut parts = line.splitn(4, '\t');
        let (Some(page), Some(count)) = (parts.next(), parts.next()) else { continue };
        let Some((f, t)) = count.split_once('/') else { continue };
        let (Ok(failed), Ok(total)) = (f.parse(), t.parse()) else { continue };
        let reason = parts.next().unwrap_or("").to_string();
        let first = parts.next().unwrap_or("").to_string();
        out.insert(page.to_string(), Expected { failed, total, reason, first });
    }
    out
}

#[test]
fn wpt_boxes() {
    let root = dir();
    let ahem = std::fs::read(root.join("Ahem.ttf")).expect("tests/wpt/Ahem.ttf");
    let only = std::env::var("RF_WPT_ONLY").ok();
    let verbose = std::env::var_os("RF_WPT_VERBOSE").is_some();
    let write = std::env::var_os("RF_WPT_WRITE").is_some();
    let expected_path = root.join("expected-failures.txt");
    let expected = read_expected(&expected_path);
    let mut results = BTreeMap::new();
    for rel in pages(&root) {
        if only.as_ref().is_some_and(|o| !o.split(',').any(|o| rel.contains(o))) {
            continue;
        }
        let out = run_page(&root, &rel, &ahem);
        if verbose && out.failed > 0 {
            println!("{rel}: {}/{}", out.failed, out.total);
            for e in &out.all {
                println!("    {e}");
            }
        }
        results.insert(rel, out);
    }

    // per folder: pages that pass, pages that fail
    let mut folders: BTreeMap<String, (usize, usize)> = BTreeMap::new();
    for (rel, out) in &results {
        let folder = if rel.starts_with("CSS2/") { rel.splitn(3, '/').take(2).collect::<Vec<_>>().join("/") } else { rel.split('/').next().unwrap().to_string() };
        let e = folders.entry(folder).or_default();
        if out.failed == 0 { e.0 += 1 } else { e.1 += 1 }
    }
    println!("WPT pages: {} ({} pass)", results.len(), results.values().filter(|o| o.failed == 0).count());
    for (folder, (pass, fail)) in &folders {
        println!("    {folder}: {pass} pass, {fail} fail");
    }

    if write {
        // (the pages that did not run keep their lines)
        let mut lines = expected;
        for (rel, out) in &results {
            match lines.get_mut(rel) {
                _ if out.failed == 0 => {
                    lines.remove(rel);
                }
                Some(e) => (e.failed, e.total, e.first) = (out.failed, out.total, one_line(&out.first)),
                None => {
                    lines.insert(rel.clone(), Expected { failed: out.failed, total: out.total, reason: "new: say why".into(), first: one_line(&out.first) });
                }
            }
        }
        let mut text = String::from(
            "# WPT pages with failing subtests, split by tabs: the page, failing/all\n\
             # subtests, why (by hand: kept when the file is written new), the first\n\
             # failure. crates/renderfi/tests/wpt.rs reads it; RF_WPT_WRITE=1 writes it new.\n",
        );
        for (rel, e) in &lines {
            let _ = writeln!(text, "{rel}\t{}/{}\t{}\t{}", e.failed, e.total, e.reason, e.first);
        }
        std::fs::write(&expected_path, text).unwrap();
        return;
    }
    let mut problems = Vec::new();
    for (rel, out) in &results {
        match expected.get(rel) {
            None if out.failed > 0 => problems.push(format!("new failure: {rel} {}/{}: {}", out.failed, out.total, out.first)),
            Some(e) if (e.failed, e.total) != (out.failed, out.total) => {
                let what = if out.failed > e.failed { "more failures" } else { "fewer failures (update the file)" };
                problems.push(format!("{what}: {rel} {}/{} (the file says {}/{}): {}", out.failed, out.total, e.failed, e.total, out.first));
            }
            _ => {}
        }
    }
    if only.is_none() {
        for rel in expected.keys().filter(|r| !results.contains_key(*r)) {
            problems.push(format!("listed but not there: {rel}"));
        }
    }
    assert!(problems.is_empty(), "{} WPT pages differ from tests/wpt/expected-failures.txt (RF_WPT_WRITE=1 writes it new):\n{}", problems.len(), problems.join("\n"));
}
