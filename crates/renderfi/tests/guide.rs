//! Keeps docs/guide true. The guide and the code cannot drift:
//!
//! - every ```html block is loaded as markup and every ```css block is parsed
//!   and applied, and `take_warnings()` must be empty;
//! - a block written ```html bad or ```css bad must fail, and the ```text
//!   block right after it must hold exactly the problems it makes;
//! - every ```rust, ```c, ```cpp and ```python block starts with
//!   `// from: path#name` (`# from:` in Python) and must equal that region of
//!   the file (the lines between `region: name` and `endregion`);
//! - the examples behind those blocks run here (they render PNGs to out/guide);
//!   the code of testing.md runs in rf-testkit's tests (tests/guide_testing.rs);
//! - relative links in the guide point to files that exist.
//!
//! After you change an example, `RF_GUIDE_SYNC=1 cargo test -p renderfi --test guide`
//! copies the regions into the guide and writes the problem texts.

// Each example includes tests/common/guide.rs itself (it must run on its own), and so do we.
#![allow(clippy::duplicate_mod)]

use renderfi::canvas::Drawing;
use renderfi::Ui;
use rf_widgets::Widgets;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

#[path = "common/guide.rs"]
mod common;

#[allow(dead_code, unused)]
#[path = "../examples/guide_api.rs"]
mod guide_api;
#[allow(dead_code, unused)]
#[path = "../examples/guide_app.rs"]
mod guide_app;
#[allow(dead_code, unused)]
#[path = "../examples/guide_appkit.rs"]
mod guide_appkit;
#[path = "../examples/guide_assets.rs"]
mod guide_assets;
#[path = "../examples/guide_composite.rs"]
mod guide_composite;
#[allow(dead_code, unused)]
#[path = "../examples/guide_components.rs"]
mod guide_components;
#[allow(dead_code, unused)]
#[path = "../examples/guide_data.rs"]
mod guide_data;
#[allow(dead_code, unused)]
#[path = "../examples/guide_code.rs"]
mod guide_code;
#[allow(dead_code, unused)]
#[path = "../examples/guide_datagrid.rs"]
mod guide_datagrid;
#[allow(dead_code, unused)]
#[path = "../examples/guide_dialogs.rs"]
mod guide_dialogs;
#[allow(dead_code, unused)]
#[path = "../examples/guide_draw.rs"]
mod guide_draw;
#[allow(dead_code, unused)]
#[path = "../examples/guide_forms.rs"]
mod guide_forms;
#[allow(dead_code, unused)]
#[path = "../examples/guide_hello.rs"]
mod guide_hello;
#[allow(dead_code, unused)]
#[path = "../examples/guide_native.rs"]
mod guide_native;
#[allow(dead_code, unused)]
#[path = "../examples/guide_overlays.rs"]
mod guide_overlays;
#[path = "../examples/guide_propgrid.rs"]
mod guide_propgrid;
#[allow(dead_code, unused)]
#[path = "../examples/guide_rtl.rs"]
mod guide_rtl;
#[allow(dead_code, unused)]
#[path = "../examples/guide_scripts.rs"]
mod guide_scripts;
#[allow(dead_code, unused)]
#[path = "../examples/guide_scroll.rs"]
mod guide_scroll;
#[allow(dead_code, unused)]
#[path = "../examples/guide_tree.rs"]
mod guide_tree;
#[allow(dead_code, unused)]
#[path = "../examples/guide_skins.rs"]
mod guide_skins;
#[allow(dead_code, unused)]
#[path = "../examples/guide_trouble.rs"]
mod guide_trouble;
#[allow(dead_code, unused)]
#[path = "../examples/guide_memory.rs"]
mod guide_memory;
#[allow(dead_code, unused)]
#[path = "../examples/guide_widgets.rs"]
mod guide_widgets;
#[allow(dead_code, unused)]
#[path = "../examples/guide_view3d.rs"]
mod guide_view3d;

// ---- the examples run ----------------------------------------------------------

#[test]
fn example_hello() {
    guide_hello::main();
}
#[test]
fn example_api() {
    guide_api::main();
}
#[test]
fn example_app() {
    guide_app::main();
}
#[test]
fn example_appkit() {
    guide_appkit::main();
}
#[test]
fn example_forms() {
    guide_forms::main();
}
#[test]
fn example_components() {
    guide_components::main();
}
#[test]
fn example_scripts() {
    guide_scripts::main();
}
#[test]
fn example_rtl() {
    guide_rtl::main();
}
#[test]
fn example_datagrid() {
    guide_datagrid::main();
}
#[test]
fn example_code() {
    guide_code::main();
}
#[test]
fn example_dialogs() {
    guide_dialogs::main();
}
#[test]
fn example_assets() {
    guide_assets::main();
}
#[test]
fn example_data() {
    guide_data::main();
}
#[test]
fn example_draw() {
    guide_draw::main();
}
#[test]
fn example_widgets() {
    guide_widgets::main();
}
#[test]
fn example_composite() {
    guide_composite::main();
}
#[test]
fn example_native() {
    guide_native::main();
}
#[test]
fn example_overlays() {
    guide_overlays::main();
}
#[test]
fn example_scroll() {
    guide_scroll::main();
}
#[test]
fn example_propgrid() {
    guide_propgrid::main();
}
#[test]
fn example_tree() {
    guide_tree::main();
}
#[test]
fn example_skins() {
    guide_skins::main();
}
#[test]
fn example_trouble() {
    guide_trouble::main();
}
#[test]
fn example_memory() {
    guide_memory::main();
}
#[test]
fn example_view3d() {
    guide_view3d::main();
}

// ---- reading the guide -----------------------------------------------------------

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn guide_dir() -> PathBuf {
    repo().join("docs/guide")
}

fn sync_mode() -> bool {
    std::env::var("RF_GUIDE_SYNC").is_ok()
}

/// The guide files, sorted: (file name, text).
fn guide_files() -> Vec<(String, String)> {
    let mut files: Vec<_> = std::fs::read_dir(guide_dir())
        .expect("docs/guide exists")
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .map(|e| (e.file_name().to_string_lossy().to_string(), std::fs::read_to_string(e.path()).unwrap()))
        .collect();
    files.sort();
    files
}

/// A fenced code block: lines `start..end` of the file are the fence lines.
#[derive(Debug, Clone)]
struct Block {
    /// The first word after the fence ("html", "css", "rust", ...).
    lang: String,
    /// The rest of the info string ("bad").
    flag: String,
    /// Line index (0-based) of the opening fence.
    open: usize,
    /// Line index of the closing fence.
    close: usize,
    body: String,
}

fn blocks(text: &str) -> Vec<Block> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if let Some(info) = lines[i].strip_prefix("```") {
            let mut words = info.split_whitespace();
            let lang = words.next().unwrap_or("").to_string();
            let flag = words.collect::<Vec<_>>().join(" ");
            let close = (i + 1..lines.len()).find(|&j| lines[j].starts_with("```")).unwrap_or_else(|| panic!("a code block opened at line {} is not closed", i + 1));
            out.push(Block { lang, flag, open: i, close, body: lines[i + 1..close].join("\n") });
            i = close + 1;
        } else {
            i += 1;
        }
    }
    out
}

// ---- markup and CSS --------------------------------------------------------------

/// A UI like an app's: the widget and dock types, the default widget look.
fn app_ui() -> Ui {
    let mut ui = Ui::new();
    rf_widgets::dock::register(&mut ui).unwrap();
    rf_widgets::register(&mut ui).unwrap();
    rf_timeline::register(&mut ui).unwrap();
    rf_app_kit::register(&mut ui).unwrap();
    rf_widgets::nodegraph::register(&mut ui).unwrap();
    rf_charts::register(&mut ui).unwrap();
    rf_markdown::Markdown::register(&mut ui).unwrap();
    rf_math::register(&mut ui).unwrap();
    guide_native::register(&mut ui);
    ui.register_script_host(&["text/angelscript"], std::sync::Arc::new(QuietScripts)).unwrap();
    ui.set_stylesheet("widgets", rf_widgets::STYLE).unwrap();
    ui.set_stylesheet("timeline", rf_timeline::STYLE).unwrap();
    ui
}

/// A script host that takes every text and has no functions. The guide's
/// markup with `<script type="text/angelscript">` loads with it; the code
/// itself is run by the AngelScript example host (examples/angelscript).
struct QuietScripts;

impl renderfi::ScriptHost for QuietScripts {
    fn load(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>) -> Result<(), Vec<renderfi::ScriptDiagnostic>> {
        Ok(())
    }
    fn unload(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>) {}
    fn reload(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>, _: &str) -> Result<(), Vec<renderfi::ScriptDiagnostic>> {
        Ok(())
    }
    fn call(&self, _: &mut Ui, _: &std::sync::Arc<renderfi::ScriptSection>, _: &renderfi::ScriptCall) -> bool {
        false
    }
}

/// Names used as `src="name"` in a snippet. A guide snippet may use an icon or
/// picture without showing the code that registers it.
fn src_names(markup: &str) -> Vec<String> {
    let mut out = Vec::new();
    for quote in ['"', '\''] {
        let pat = format!("src={quote}");
        let mut rest = markup;
        while let Some(i) = rest.find(&pat) {
            rest = &rest[i + pat.len()..];
            let Some(end) = rest.find(quote) else { break };
            if !rest.starts_with('<') {
                out.push(rest[..end].to_string());
            }
            rest = &rest[end..];
        }
    }
    out
}

/// What is wrong with this markup (an empty list: nothing).
/// `register_assets`: give names used as `src` a picture, so a snippet may
/// show an icon without showing where it came from.
fn markup_problems(src: &str, register_assets: bool) -> Vec<String> {
    let mut ui = app_ui();
    ui.set_stylesheet("theme", common::THEME_DARK).unwrap();
    if register_assets {
        for name in src_names(src) {
            ui.add_svg(&name, r#"<svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="9" fill="currentColor"/></svg>"#).unwrap();
            ui.set_image(&name, 2, 2, vec![0xFF80_8080; 4]);
            ui.set_drawing(&name, &Drawing::new());
        }
    }
    let root = match ui.load_markup(src) {
        Ok(root) => root,
        Err(problems) => return problems.iter().map(|d| d.to_string()).collect(),
    };
    ui.set_root(root).unwrap();
    let mut widgets = Widgets::new(&mut ui).unwrap();
    ui.set_time(0.0);
    for _ in 0..2 {
        ui.update(600.0, 400.0);
        widgets.frame(&mut ui);
    }
    ui.render(600, 400, 1.0); // painting finds problems too (images, fonts)
    let mut out = ui.take_warnings();
    out.extend(ui.take_errors().iter().map(|e| format!("{e:?}")));
    out
}

/// Replace `var(--name)` and `var(--name, fallback)` by the value from `vars`
/// (or the fallback). A stylesheet in the guide must define the variables it uses.
fn substitute_vars(value: &str, vars: &HashMap<String, String>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = value;
    while let Some(i) = rest.find("var(") {
        out.push_str(&rest[..i]);
        let args = &rest[i + 4..];
        let mut depth = 0;
        let mut comma = None;
        let mut close = None;
        for (k, ch) in args.char_indices() {
            match ch {
                '(' => depth += 1,
                ')' if depth == 0 => {
                    close = Some(k);
                    break;
                }
                ')' => depth -= 1,
                ',' if depth == 0 && comma.is_none() => comma = Some(k),
                _ => {}
            }
        }
        let close = close.ok_or("var( is not closed")?;
        let name = args[..comma.unwrap_or(close)].trim();
        let resolved = match (vars.get(name), comma) {
            (Some(v), _) => v.clone(),
            (None, Some(c)) => args[c + 1..close].trim().to_string(),
            (None, None) => return Err(format!("var({name}) is not defined in this snippet and has no fallback")),
        };
        out.push_str(&substitute_vars(&resolved, vars)?);
        rest = &args[close + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// What is wrong with this CSS (an empty list: nothing).
///
/// A rule can only be checked against nodes, so every declaration is also
/// tried on a probe node: a value that does not fit its property, or a
/// property that no node type has, is a problem. `flex: 1` is the classic: the
/// name is a known word, so a stylesheet drops it without a warning.
fn css_problems(css: &str, known: &mut HashMap<String, String>) -> Vec<String> {
    let mut ui = app_ui();
    if let Err(problems) = ui.set_stylesheet("guide", css) {
        return problems.iter().map(|d| d.to_string()).collect();
    }
    let sheet = rf_markup::parse_stylesheet(css).expect("it parsed above");
    // variables defined earlier on the same page can be used
    let mut vars = known.clone();
    for d in sheet.rules.iter().flat_map(|r| &r.declarations).chain(sheet.keyframes.iter().flat_map(|k| k.frames.iter().flat_map(|f| &f.1))) {
        if d.name.starts_with("--") {
            vars.insert(d.name.clone(), d.value.clone());
        }
    }
    known.extend(vars.clone());
    let mut out = Vec::new();
    let mut decls: Vec<(&str, String)> = Vec::new();
    for d in sheet.rules.iter().flat_map(|r| &r.declarations).chain(sheet.keyframes.iter().flat_map(|k| k.frames.iter().flat_map(|f| &f.1))) {
        if d.name.starts_with("--") {
            continue;
        }
        match substitute_vars(&d.value, &vars) {
            Ok(v) => decls.push((&d.name, v)),
            Err(e) => out.push(format!("{}: {e}", d.name)),
        }
    }
    ui.set_time(0.0);
    let root = ui.add(None, "box", "").unwrap();
    ui.set_root(root).unwrap();
    let types = ["box", "text", "input", "image", "svg", "canvas", "select", "slider", "number-field", "dock-panel", "menu-item", "splitter", "repeat", "tree-view", "time-ruler"];
    for (name, value) in decls {
        // `content` is a property of the nodes ::before and ::after make
        if name == "content" {
            if rf_markup::content_text(&value, &|_| None).is_none() && !matches!(value.trim(), "none" | "normal") {
                out.push(format!("CSS: content: {value}: only strings and attr() are read"));
            }
            continue;
        }
        // the node types a property may belong to: take the first one that has it
        let mut result = Err(renderfi::Error::UnknownProperty);
        for ty in types {
            let probe = ui.add(Some(root), ty, "").unwrap();
            // (inherit and the like are for rules: here the property must exist)
            let wide = ["inherit", "initial", "unset", "revert", "revert-layer"].contains(&value.as_str());
            result = if wide { ui.get(probe, name).map(drop) } else { ui.set_declaration(probe, name, value.as_str()) };
            if !matches!(result, Err(renderfi::Error::UnknownProperty)) {
                break;
            }
        }
        match result {
            Ok(()) => {}
            Err(renderfi::Error::UnknownProperty) => out.push(format!("CSS: unknown property '{name}'")),
            Err(e) => out.push(format!("CSS: {name}: {value}: {e}")),
        }
    }
    // transitions and animations are checked when they run
    for kf in &sheet.keyframes {
        let probe = ui.add(Some(root), "box", "").unwrap();
        ui.set(probe, "animation", format!("{} 1s", kf.name)).unwrap();
    }
    ui.update(300.0, 200.0);
    ui.set_time(0.5);
    ui.update(300.0, 200.0);
    out.extend(ui.take_warnings());
    out
}

fn check_block(file: &str, b: &Block, next_text: Option<&Block>, vars: &mut HashMap<String, String>, fixes: &mut Vec<(usize, usize, String)>) {
    let bad = b.flag == "bad";
    let problems = match b.lang.as_str() {
        "html" => markup_problems(&b.body, !bad),
        "css" => css_problems(&b.body, vars),
        _ => return,
    };
    let at = format!("{file}:{}", b.open + 1);
    if !bad {
        assert!(problems.is_empty(), "{at}: this {} block has problems (mark it `{} bad` if that is the point):\n{}", b.lang, b.lang, problems.join("\n"));
        return;
    }
    assert!(!problems.is_empty(), "{at}: a `{} bad` block must make a problem, and it makes none", b.lang);
    let want = problems.join("\n");
    let Some(t) = next_text.filter(|t| t.lang == "text" && t.open == b.close + 2) else {
        panic!("{at}: a `{} bad` block is followed by a blank line and a ```text block with its problems:\n{want}", b.lang);
    };
    if t.body != want {
        if sync_mode() {
            fixes.push((t.open + 1, t.close, want));
        } else {
            panic!("{at}: the ```text block after this block is out of date. Run with RF_GUIDE_SYNC=1.\nwant:\n{want}\nhave:\n{}", t.body);
        }
    }
}

#[test]
fn markup_and_css_in_the_guide_are_valid() {
    let mut count = 0;
    for (file, text) in guide_files() {
        let bs = blocks(&text);
        let mut fixes = Vec::new();
        let mut vars = HashMap::new();
        for (i, b) in bs.iter().enumerate() {
            if matches!(b.lang.as_str(), "html" | "css") {
                count += 1;
                check_block(&file, b, bs.get(i + 1), &mut vars, &mut fixes);
            }
        }
        apply_fixes(&file, &text, fixes);
    }
    assert!(count >= 40, "the guide has {count} markup and CSS blocks: did the fences change?");
}

// ---- code from the examples -------------------------------------------------------

/// The text of `region: name` in a file: the lines between its marker and `endregion`.
fn region(path: &str, name: &str) -> String {
    let text = std::fs::read_to_string(repo().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    let marker = format!("region: {name}");
    let mut lines = text.lines();
    lines.find(|l| l.trim_start().starts_with(['/', '#']) && l.trim_end().trim_end_matches("*/").trim_end().ends_with(&marker)).unwrap_or_else(|| panic!("{path} has no `{marker}`"));
    let body: Vec<&str> = lines.take_while(|l| !l.contains("endregion")).collect();
    body.join("\n").trim_end().to_string()
}

fn apply_fixes(file: &str, text: &str, mut fixes: Vec<(usize, usize, String)>) {
    if fixes.is_empty() {
        return;
    }
    // (first body line, closing fence line, new body); the last block first
    fixes.sort_by_key(|f| std::cmp::Reverse(f.0));
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    for (from, to, body) in fixes {
        lines.splice(from..to, body.lines().map(str::to_string));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    std::fs::write(guide_dir().join(file), out).unwrap();
}

#[test]
fn code_in_the_guide_comes_from_the_examples() {
    let mut count = 0;
    for (file, text) in guide_files() {
        let mut fixes = Vec::new();
        for b in blocks(&text) {
            if !matches!(b.lang.as_str(), "rust" | "c" | "cpp" | "python") {
                continue;
            }
            count += 1;
            let at = format!("{file}:{}", b.open + 1);
            let first = b.body.lines().next().unwrap_or("");
            let spec = first.strip_prefix("// from: ").or_else(|| first.strip_prefix("# from: ")).unwrap_or_else(|| panic!("{at}: a code block starts with `// from: path#name` (`# from:` in Python)"));
            let (path, name) = spec.trim().split_once('#').unwrap_or_else(|| panic!("{at}: `from:` needs path#name"));
            let want = format!("{first}\n{}", region(path, name));
            if b.body != want {
                if sync_mode() {
                    fixes.push((b.open + 1, b.close, want));
                } else {
                    panic!("{at}: out of date with {path}#{name}. Run with RF_GUIDE_SYNC=1 to copy it.");
                }
            }
        }
        apply_fixes(&file, &text, fixes);
    }
    assert!(count >= 30, "the guide has {count} code blocks from examples: did the fences change?");
}

// ---- links ---------------------------------------------------------------------------

/// The anchors of the headings of a page, the way GitHub makes them.
fn headings(page: &str) -> Vec<String> {
    let mut in_code = false;
    let mut out = Vec::new();
    for line in page.lines() {
        if line.starts_with("```") {
            in_code = !in_code;
        }
        if let (false, Some(title)) = (in_code, line.strip_prefix('#').map(|t| t.trim_start_matches('#'))) {
            let slug: String = title.trim().to_lowercase().chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == ' ' || *c == '_').map(|c| if c == ' ' { '-' } else { c }).collect();
            out.push(slug);
        }
    }
    out
}

#[test]
fn links_in_the_guide_point_to_files() {
    let files = guide_files();
    let names: Vec<&str> = files.iter().map(|f| f.0.as_str()).collect();
    for want in ["README.md", "markup.md", "css.md", "widgets.md", "app-loop.md", "themes-and-languages.md", "drawing.md", "c-and-bindings.md", "native-widgets.md", "cookbook.md", "troubleshooting.md", "app-kit.md", "testing.md"] {
        assert!(names.contains(&want), "docs/guide/{want} is missing");
    }
    for (file, text) in &files {
        let mut rest = text.as_str();
        let mut in_code = false;
        for line in text.lines() {
            if line.starts_with("```") {
                in_code = !in_code;
            }
            if in_code {
                continue;
            }
            rest = line;
            while let Some(i) = rest.find("](") {
                let after = &rest[i + 2..];
                let Some(end) = after.find(')') else { break };
                let target = &after[..end];
                rest = &after[end..];
                if target.starts_with("http") || target.starts_with('#') {
                    continue;
                }
                let (path, anchor) = target.split_once('#').unwrap_or((target, ""));
                let path = if path.is_empty() { file.as_str() } else { path };
                assert!(guide_dir().join(path).exists(), "{file}: the link ({target}) points to nothing");
                if !anchor.is_empty() && path.ends_with(".md") {
                    let page = &files.iter().find(|f| f.0 == path).unwrap_or_else(|| panic!("{file}: the link ({target}) points to a page that is not in the guide")).1;
                    assert!(headings(page).contains(&anchor.to_string()), "{file}: the link ({target}) points to a heading that does not exist");
                }
            }
        }
        let _ = rest;
    }
}

// ---- the guide covers everything ------------------------------------------------------

/// Every node type and every property that exists must be in the guide. A new
/// property in the spec fails this test until it is written down.
#[test]
fn every_type_and_property_is_documented() {
    let files = guide_files();
    let all = |names: &[&str]| -> String { files.iter().filter(|f| names.contains(&f.0.as_str())).map(|f| f.1.as_str()).collect::<Vec<_>>().join("\n") };
    let core_docs = all(&["markup.md", "css.md"]);
    let widget_docs = all(&["widgets.md", "app-kit.md"]);

    let mut ui = Ui::new();
    rf_widgets::dock::register(&mut ui).unwrap();
    rf_widgets::register(&mut ui).unwrap();
    rf_timeline::register(&mut ui).unwrap();
    rf_app_kit::register(&mut ui).unwrap();
    rf_charts::register(&mut ui).unwrap();
    rf_markdown::Markdown::register(&mut ui).unwrap();
    let ctx = ui.context();
    let reg = ctx.registry();
    let builtin = ["node", "box", "text", "svg", "input", "textarea", "splitter", "span", "b", "code", "repeat", "image", "canvas", "include"];
    // parts the widgets make themselves are listed as part names in the styling table
    let mut missing = Vec::new();
    for id in reg.ids() {
        let info = reg.get(id).unwrap();
        let name = ctx.atom_name(info.name).unwrap().to_string();
        let own_props: Vec<String> = info.props.iter().filter_map(|p| ctx.atom_name(p.name)).map(|n| n.to_string()).collect();
        if builtin.contains(&name.as_str()) {
            if name != "node" && !core_docs.contains(&format!("`{name}`")) {
                missing.push(format!("type {name}"));
            }
            for p in own_props {
                if !core_docs.contains(&format!("`{p}`")) {
                    missing.push(format!("property {p} of {name}"));
                }
            }
        } else if !widget_docs.contains(&name) {
            missing.push(format!("widget type {name}"));
        }
    }
    missing.sort();
    missing.dedup();
    assert!(missing.is_empty(), "not in the guide: {missing:#?}");
}
