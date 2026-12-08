//! Keeps docs/guide true. The guide and the code cannot drift:
//!
//! - every ```html block is loaded as markup and every ```css block is parsed
//!   and applied, and `take_warnings()` must be empty;
//! - a block written ```html bad or ```css bad must fail, and the ```text
//!   block right after it must hold exactly the problems it makes;
//! - every ```rust, ```c, ```cpp, ```python, ```typescript and ```jsx block starts with
//!   `// from: path#name` (`# from:` in Python) and must equal that region of
//!   the file (the lines between `region: name` and `endregion`);
//! - an ```html block that starts with `<!-- from: path#name -->` and a ```css
//!   block that starts with `/* from: path#name */` quote a markup or CSS file
//!   the same way, and are checked by that file's own tests;
//! - the examples behind those blocks run here (they render PNGs to out/guide);
//!   the code of testing.md runs in rf-testkit's tests (tests/guide_testing.rs);
//! - relative links in the guide point to files that exist.
//!
//! The same checks run over the Claude Code skills (`.claude/skills`), the
//! root `CLAUDE.md` and the parity matrix (`docs/parity.md`): see "the skills
//! and the parity matrix" at the end of this file.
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
#[allow(dead_code, unused)]
#[path = "../examples/guide_lifecycle.rs"]
mod guide_lifecycle;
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
#[path = "../examples/guide_rich.rs"]
mod guide_rich;
#[allow(dead_code, unused)]
#[path = "../examples/guide_motion_events.rs"]
mod guide_motion_events;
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
#[path = "../examples/guide_intl.rs"]
mod guide_intl;
#[allow(dead_code, unused)]
#[path = "../examples/guide_native.rs"]
mod guide_native;
#[allow(dead_code, unused)]
#[path = "../examples/guide_overlays.rs"]
mod guide_overlays;
#[allow(dead_code, unused)]
#[path = "../examples/guide_port.rs"]
mod guide_port;
#[path = "../examples/guide_port_still.rs"]
mod guide_port_still;
#[path = "../examples/guide_propgrid.rs"]
mod guide_propgrid;
#[allow(dead_code, unused)]
#[path = "../examples/guide_state.rs"]
mod guide_state;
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
#[path = "../examples/guide_virtual.rs"]
mod guide_virtual;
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
#[allow(dead_code, unused)]
#[path = "../examples/guide_code_only.rs"]
mod guide_code_only;

// ---- the examples run ----------------------------------------------------------

#[test]
fn example_hello() {
    guide_hello::main();
}
#[test]
fn example_code_only() {
    guide_code_only::main();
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
fn example_lifecycle() {
    guide_lifecycle::main();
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
fn example_rich() {
    guide_rich::main();
}
#[test]
fn example_motion_events() {
    guide_motion_events::main();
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
fn example_intl() {
    guide_intl::main();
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
fn example_virtual() {
    guide_virtual::main();
}
#[test]
fn example_port() {
    guide_port::main();
}
#[test]
fn example_port_still() {
    guide_port_still::main();
}
#[test]
fn example_propgrid() {
    guide_propgrid::main();
}
#[test]
fn example_state() {
    guide_state::main();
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
    rf_util::env::on("RF_GUIDE_SYNC")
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
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::default()).unwrap();
    rf_app_kit::register(&mut ui).unwrap();
    rf_charts::register(&mut ui).unwrap();
    rf_markdown::Markdown::register(&mut ui).unwrap();
    rf_math::register(&mut ui).unwrap();
    rf_nodegraph::install(&mut ui).unwrap();
    guide_native::register(&mut ui);
    ui.register_script_host(&["text/angelscript", "text/typescript"], std::sync::Arc::new(QuietScripts)).unwrap();
    ui
}

/// A script host that takes every text and has no functions. The guide's
/// markup with `<script type="text/angelscript">` (or `text/typescript`)
/// loads with it; the code itself is run by the example hosts
/// (examples/angelscript, examples/quickjs).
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
            if rf_markup::parse_content(&value).is_none() && !matches!(value.trim(), "none" | "normal") {
                out.push(format!("CSS: content: {value}: only strings, attr(), counter(), counters(), quotes, url() and gradients are read"));
            }
            continue;
        }
        // `all` is a shorthand of every property that takes the CSS-wide keywords only
        if name == "all" {
            if rf_markup::css_wide(&value).is_none() {
                out.push(format!("CSS: all: {value}: only inherit, initial, unset, revert and revert-layer"));
            }
            continue;
        }
        // the node types a property may belong to: take the first one that has it
        let mut result = Err(renderfi::Error::unknown_property("", name, []));
        for ty in types {
            let probe = ui.add(Some(root), ty, "").unwrap();
            // (inherit and the like are for rules: here the property must exist)
            let wide = ["inherit", "initial", "unset", "revert", "revert-layer"].contains(&value.as_str());
            result = if wide { ui.get(probe, name).map(drop) } else { ui.set_declaration(probe, name, value.as_str()) };
            if !matches!(result, Err(renderfi::Error::UnknownProperty { .. })) {
                break;
            }
        }
        match result {
            Ok(()) => {}
            Err(renderfi::Error::UnknownProperty { .. }) => out.push(format!("CSS: unknown property '{name}'")),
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
    // a block that quotes a file (`<!-- from: path#name -->`, `/* from: path#name */`)
    // must equal it; the file is checked where it is used (its own tests)
    if from_spec(b.body.lines().next().unwrap_or("")).is_some() {
        fixes.extend(from_fix(&format!("{file}:{}", b.open + 1), b));
        return;
    }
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
        apply_fixes(&guide_dir().join(&file), &text, fixes);
    }
    assert!(count >= 40, "the guide has {count} markup and CSS blocks: did the fences change?");
}

// ---- code from the examples -------------------------------------------------------

/// The text of `region: name` in a file: the lines between its marker and `endregion`.
fn region(path: &str, name: &str) -> String {
    let text = std::fs::read_to_string(repo().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    let marker = format!("region: {name}");
    let mut lines = text.lines();
    lines.find(|l| l.trim_start().starts_with(['/', '#', '<']) && l.trim_end().trim_end_matches("*/").trim_end_matches("-->").trim_end().ends_with(&marker)).unwrap_or_else(|| panic!("{path} has no `{marker}`"));
    let body: Vec<&str> = lines.take_while(|l| !l.contains("endregion")).collect();
    body.join("\n").trim_end().to_string()
}

fn apply_fixes(file: &Path, text: &str, mut fixes: Vec<(usize, usize, String)>) {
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
    std::fs::write(file, out).unwrap();
}

/// The `path#name` of a first line that quotes a file: `// from: `, `# from: `
/// (Python), `<!-- from: ... -->` (markup) or `/* from: ... */` (CSS).
fn from_spec(first: &str) -> Option<&str> {
    first
        .strip_prefix("// from: ")
        .or_else(|| first.strip_prefix("# from: "))
        .or_else(|| first.strip_prefix("<!-- from: ").map(|r| r.trim_end().trim_end_matches("-->")))
        .or_else(|| first.strip_prefix("/* from: ").map(|r| r.trim_end().trim_end_matches("*/")))
}

/// A code block must equal the region its first line names (`// from: path#name`).
/// In sync mode an old block gives the lines to write in its place.
fn from_fix(at: &str, b: &Block) -> Option<(usize, usize, String)> {
    let first = b.body.lines().next().unwrap_or("");
    let spec = from_spec(first).unwrap_or_else(|| panic!("{at}: a code block starts with `// from: path#name` (`# from:` in Python)"));
    let (path, name) = spec.trim().split_once('#').unwrap_or_else(|| panic!("{at}: `from:` needs path#name"));
    let want = format!("{first}\n{}", region(path, name));
    if b.body == want {
        return None;
    }
    assert!(sync_mode(), "{at}: out of date with {path}#{name}. Run with RF_GUIDE_SYNC=1 to copy it.");
    Some((b.open + 1, b.close, want))
}

#[test]
fn code_in_the_guide_comes_from_the_examples() {
    let mut count = 0;
    for (file, text) in guide_files() {
        let mut fixes = Vec::new();
        for b in blocks(&text) {
            if !matches!(b.lang.as_str(), "rust" | "c" | "cpp" | "python" | "typescript" | "jsx") {
                continue;
            }
            count += 1;
            fixes.extend(from_fix(&format!("{file}:{}", b.open + 1), &b));
        }
        apply_fixes(&guide_dir().join(&file), &text, fixes);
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
    rf_widgets::install(&mut ui, &rf_widgets::WidgetsInfo::unstyled()).unwrap();
    rf_app_kit::register(&mut ui).unwrap();
    rf_charts::register(&mut ui).unwrap();
    rf_markdown::Markdown::register(&mut ui).unwrap();
    let ctx = ui.context();
    let reg = ctx.registry();
    let builtin = ["node", "box", "text", "svg", "input", "textarea", "splitter", "span", "b", "code", "repeat", "image", "canvas", "include", "backdrop"];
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

// ---- the skills and the parity matrix -------------------------------------------------
//
// `.claude/skills/**/*.md`, the root `CLAUDE.md` and `README.md`, and
// `docs/parity.md` follow the rules of the guide, so they cannot go stale:
//
// - ```html and ```css blocks load without problems;
// - ```rust, ```c, ```cpp, ```python, ```swift, ```jsx and ```angelscript blocks
//   are regions of real files (`// from: path#name`);
// - ```sh, ```powershell and ```bat blocks are commands: the repository paths,
//   the packages (`-p name`) and the examples and tests they name must exist;
//   ```toml blocks name crates that exist; ```text blocks are free;
// - a path of the repository in `backticks` must exist, and so must the target
//   of every relative link (with its heading);
// - every skill has a `name` and a `description`, and `CLAUDE.md` lists it;
// - the parity matrix: see `the_parity_matrix_is_true`.

/// (path from the repository root, text) of every page that agents read.
fn agent_pages() -> Vec<(String, String)> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(dir).map(|d| d.flatten().map(|e| e.path()).collect()).unwrap_or_default();
        entries.sort();
        for path in entries {
            if path.is_dir() {
                walk(&path, out);
            } else if path.extension().is_some_and(|x| x == "md") {
                out.push(path);
            }
        }
    }
    let root = repo();
    let mut paths = vec![root.join("CLAUDE.md"), root.join("README.md"), root.join("docs/parity.md")];
    walk(&root.join(".claude/skills"), &mut paths);
    paths
        .into_iter()
        .map(|p| {
            let name = p.strip_prefix(&root).unwrap().to_string_lossy().replace('\\', "/");
            let text = std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{name}: {e}"));
            (name, text)
        })
        .collect()
}

/// The folders whose paths the pages may name. A word that starts with one of
/// them is a path of the repository and must exist.
const ROOTS: [&str; 15] = ["scripts/", "examples/", "crates/", "apps/", "docs/", "spec/", "tools/", "bench/", "web/", "bindings/", "include/", "shaders/", "assets/", ".claude/", "templates/"];

/// The path of the repository that a word names, if it names one: without
/// quotes and punctuation around it, without `#region` and `:line`, with `/`.
fn repo_path(word: &str) -> Option<String> {
    let word = word.trim_matches(|c: char| "\"'(),;:`[]".contains(c)).replace('\\', "/");
    let word = word.trim_end_matches('.');
    if word.contains(['<', '>', '*', '{', '}', '$', '|', '=', '%']) || word.contains("...") {
        return None; // a pattern or a placeholder, not one path
    }
    let word = word.split(['#', ':']).next().unwrap_or("");
    ROOTS.iter().any(|r| word.starts_with(r) && word.len() > r.len()).then(|| word.to_string())
}

/// The packages of the workspace: (name, folder from the repository root).
fn packages() -> Vec<(String, String)> {
    let manifest = std::fs::read_to_string(repo().join("Cargo.toml")).unwrap();
    let members = manifest.split("members = [").nth(1).and_then(|m| m.split(']').next()).expect("the workspace members");
    let mut out = Vec::new();
    for dir in members.split(',').map(|m| m.trim().trim_matches('"')).filter(|m| !m.is_empty() && !m.starts_with('#')) {
        let toml = std::fs::read_to_string(repo().join(dir).join("Cargo.toml")).unwrap_or_else(|e| panic!("{dir}/Cargo.toml: {e}"));
        let name = toml.lines().find_map(|l| l.strip_prefix("name = ")).unwrap_or_else(|| panic!("{dir}/Cargo.toml has no name"));
        out.push((name.trim().trim_matches('"').to_string(), dir.to_string()));
    }
    out
}

/// What is wrong with the paths and the cargo arguments in a piece of text
/// (a command line, or the text of a `code span`).
fn command_problems(text: &str, packages: &[(String, String)]) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        for w in &words {
            if let Some(path) = repo_path(w).filter(|p| !repo().join(p).exists()) {
                out.push(format!("`{path}` does not exist"));
            }
        }
        if !words.contains(&"cargo") && !words.iter().any(|w| w.ends_with("cargo-clippy")) {
            continue;
        }
        let after = |flag: &str| words.iter().position(|w| *w == flag).and_then(|i| words.get(i + 1)).copied();
        let Some(package) = after("-p").filter(|p| !p.contains('<')) else { continue };
        let Some((_, dir)) = packages.iter().find(|(name, _)| name == package) else {
            out.push(format!("`-p {package}`: the workspace has no such package"));
            continue;
        };
        let manifest = std::fs::read_to_string(repo().join(dir).join("Cargo.toml")).unwrap();
        for (flag, folder) in [("--example", "examples"), ("--test", "tests"), ("--bench", "benches")] {
            let Some(name) = after(flag) else { continue };
            let file = repo().join(dir).join(folder).join(format!("{name}.rs"));
            if !file.exists() && !manifest.contains(&format!("name = \"{name}\"")) {
                out.push(format!("`-p {package} {flag} {name}`: {dir}/{folder}/{name}.rs does not exist"));
            }
        }
    }
    out
}

/// The `code spans` of a line of prose.
fn code_spans(line: &str) -> impl Iterator<Item = &str> {
    line.split('`').skip(1).step_by(2)
}

#[test]
fn the_skills_follow_the_rules_of_the_guide() {
    let packages = packages();
    let pages = agent_pages();
    assert!(pages.len() >= 12, "CLAUDE.md, README.md, docs/parity.md and nine skills: found {} pages", pages.len());
    let mut from_blocks = 0;
    for (file, text) in &pages {
        let bs = blocks(text);
        let mut fixes = Vec::new();
        let mut vars = HashMap::new();
        for (i, b) in bs.iter().enumerate() {
            let at = format!("{file}:{}", b.open + 1);
            match b.lang.as_str() {
                "html" | "css" => check_block(file, b, bs.get(i + 1), &mut vars, &mut fixes),
                "rust" | "c" | "cpp" | "python" | "swift" | "jsx" | "angelscript" | "typescript" => {
                    from_blocks += 1;
                    fixes.extend(from_fix(&at, b));
                }
                "sh" | "powershell" | "bat" => {
                    let problems = command_problems(&b.body, &packages);
                    assert!(problems.is_empty(), "{at}: {problems:#?}");
                }
                "toml" => {
                    for line in b.body.lines() {
                        if let Some(rest) = line.split("path/to/renderfi/").nth(1) {
                            let path = rest.split('"').next().unwrap_or("");
                            assert!(repo().join(path).join("Cargo.toml").exists(), "{at}: `{path}` is not a crate of the repository");
                        }
                    }
                }
                "text" => {}
                other => panic!("{at}: a ```{other} block cannot be checked. Use html, css, a language with `// from: path#name`, sh, powershell, bat, toml or text"),
            }
        }
        apply_fixes(&repo().join(file), text, fixes);

        // paths and cargo commands in the prose, and the links
        let mut in_code = false;
        for (n, line) in text.lines().enumerate() {
            if line.starts_with("```") {
                in_code = !in_code;
            }
            if in_code {
                continue;
            }
            for span in code_spans(line) {
                let problems = command_problems(span, &packages);
                assert!(problems.is_empty(), "{file}:{}: {problems:#?}", n + 1);
            }
            check_links(file, n + 1, line);
        }
    }
    assert!(from_blocks >= 8, "the skills have {from_blocks} code blocks from examples: did the fences change?");
}

/// Every relative link of a line points to a file that exists, and to a heading of it.
fn check_links(file: &str, line_number: usize, line: &str) {
    let dir = repo().join(file).parent().unwrap().to_path_buf();
    let mut rest = line;
    while let Some(i) = rest.find("](") {
        let after = &rest[i + 2..];
        let Some(end) = after.find(')') else { break };
        let target = &after[..end];
        rest = &after[end..];
        if target.starts_with("http") {
            continue;
        }
        let at = format!("{file}:{line_number}");
        let (path, anchor) = target.split_once('#').unwrap_or((target, ""));
        let path = if path.is_empty() { repo().join(file) } else { dir.join(path) };
        assert!(path.exists(), "{at}: the link ({target}) points to nothing");
        if !anchor.is_empty() && path.extension().is_some_and(|x| x == "md") {
            let page = std::fs::read_to_string(&path).unwrap();
            assert!(headings(&page).contains(&anchor.to_string()), "{at}: the link ({target}) points to a heading that does not exist");
        }
    }
}

#[test]
fn every_skill_has_a_name_and_is_listed() {
    let root = repo();
    let claude = std::fs::read_to_string(root.join("CLAUDE.md")).expect("CLAUDE.md");
    let mut names: Vec<String> = std::fs::read_dir(root.join(".claude/skills")).expect(".claude/skills").flatten().filter(|e| e.path().is_dir()).map(|e| e.file_name().to_string_lossy().to_string()).collect();
    names.sort();
    assert!(names.len() >= 9, "nine skills: found {names:?}");
    for name in &names {
        let path = format!(".claude/skills/{name}/SKILL.md");
        let text = std::fs::read_to_string(root.join(&path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        let front = text.strip_prefix("---\n").and_then(|t| t.split_once("\n---\n")).unwrap_or_else(|| panic!("{path}: starts with a front matter between two `---` lines")).0;
        let field = |key: &str| front.lines().find_map(|l| l.strip_prefix(key)).map(str::trim).unwrap_or("");
        assert_eq!(field("name:"), name, "{path}: `name` is the folder's name");
        let description = field("description:");
        assert!(description.len() >= 40 && description.contains("Use "), "{path}: `description` says what the skill is for and when to use it (\"Use when ...\")");
        assert!(text.lines().count() <= 200, "{path}: keep SKILL.md short; put long reference text in a file next to it");
        assert!(claude.contains(&format!("`{name}`")), "CLAUDE.md does not list the skill `{name}`");
    }
}

// ---- the parity matrix -------------------------------------------------------------------

const STATUSES: [&str; 4] = ["done", "partial", "missing", "not planned: legacy"];

/// One row of a table of docs/parity.md.
struct ParityRow {
    /// 1: CSS, 2: DOM and platform APIs, 3: library patterns.
    part: usize,
    line: usize,
    feature: String,
    equivalent: String,
    status: String,
    proof: String,
    /// The showcase demos that show it (code spans of demo ids).
    demo: String,
}

fn parity_rows(text: &str) -> Vec<ParityRow> {
    let mut part = 0;
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if let Some(title) = line.strip_prefix("## ") {
            part = title.split('.').next().and_then(|d| d.parse().ok()).unwrap_or(0);
        }
        if part == 0 || !line.starts_with('|') {
            continue;
        }
        let cells: Vec<&str> = line.trim().trim_matches('|').split('|').map(str::trim).collect();
        assert_eq!(cells.len(), 5, "docs/parity.md:{}: a row has five cells: the web feature, the renderfi equivalent, the status, the proof, the showcase demos", n + 1);
        if cells[2] == "status" || cells[2].starts_with("--") {
            continue;
        }
        out.push(ParityRow { part, line: n + 1, feature: cells[0].into(), equivalent: cells[1].into(), status: cells[2].into(), proof: cells[3].into(), demo: cells[4].into() });
    }
    out
}

/// Properties of `type node` in the groups "Behavior" and "Accessibility"
/// that are markup attributes (the web has them as HTML or ARIA attributes).
/// Every other property of these groups is CSS or renderfi-only.
const MARKUP_ATTRIBUTES: &[&str] = &[
    "disabled", "draggable", "drag-data", "drag-preview", "checked", "indeterminate", "focusable", "role", "label", "label-key", "value-text", "level", "expanded", "selected", "inert", "modal", "top-layer", "anchor",
    "active-descendant", "labelled-by", "controls", "row-count", "col-count", "row-index", "col-index", "set-size", "pos-in-set",
    "contenteditable", "markup", "spellcheck", "on-beforeinput", "on-input", "on-selectionchange",
    "on-animationstart", "on-animationiteration", "on-animationend", "on-animationcancel", "on-transitionrun", "on-transitionstart", "on-transitionend", "on-transitioncancel",
];

/// The CSS properties of the spec: the properties of `type node` in the CSS
/// groups, and the ones of the groups "Behavior" and "Accessibility" that are
/// not markup attributes. Each is a web property (part 1 of docs/parity.md),
/// or renderfi-only (part 4).
fn spec_css_properties() -> Vec<String> {
    let spec = std::fs::read_to_string(repo().join("spec/renderfi.rfspec")).unwrap();
    let mut out = Vec::new();
    let mut category = "";
    for line in spec.lines().skip_while(|l| !l.starts_with("type node ")).skip(1).take_while(|l| *l != "end") {
        let mut words = line.split_whitespace();
        match (words.next(), words.next()) {
            (Some("category"), Some(name)) => category = name,
            (Some("prop"), Some(name)) if matches!(category, "Layout" | "Flex" | "Grid" | "Appearance" | "Text" | "Animation" | "Scrolling" | "Behavior" | "Accessibility") && !MARKUP_ATTRIBUTES.contains(&name) => {
                out.push(name.to_string());
            }
            _ => {}
        }
    }
    assert!(out.len() > 150, "spec/renderfi.rfspec: found only {} CSS properties of `type node`: did the format change?", out.len());
    out
}

/// The demo cells of docs/parity.md name demos of the showcase by id (the
/// path of their files under `apps/showcase/assets/demos`). Each one must
/// be in the showcase's list (`apps/showcase/src/demos.rs`) and have its
/// markup and its CSS file. And the rows that link a demo are counted, so
/// the column is not left empty by mistake.
#[test]
fn the_parity_matrix_names_demos_that_exist() {
    let text = std::fs::read_to_string(repo().join("docs/parity.md")).expect("docs/parity.md");
    let list = std::fs::read_to_string(repo().join("apps/showcase/src/demos.rs")).expect("apps/showcase/src/demos.rs");
    let dir = repo().join("apps/showcase/assets/demos");
    let mut wrong = Vec::new();
    let mut linked = 0;
    for row in parity_rows(&text) {
        let at = format!("docs/parity.md:{}", row.line);
        let ids: Vec<&str> = code_spans(&row.demo).collect();
        if code_spans(&row.demo).count() == 0 && !row.demo.is_empty() {
            wrong.push(format!("{at}: the demo cell names demos as code spans: `group/name`"));
        }
        linked += usize::from(!ids.is_empty());
        for id in ids {
            if !list.contains(&format!("(\"{id}\",")) {
                wrong.push(format!("{at}: the showcase has no demo `{id}` (apps/showcase/src/demos.rs)"));
            }
            for ext in ["rfml", "css"] {
                if !dir.join(format!("{id}.{ext}")).is_file() {
                    wrong.push(format!("{at}: the demo `{id}` has no file apps/showcase/assets/demos/{id}.{ext}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "docs/parity.md names demos that do not exist:\n{}", wrong.join("\n"));
    assert!(linked >= 50, "docs/parity.md: only {linked} rows name a showcase demo: did the demo column change?");
}

/// docs/parity.md says what of the web platform renderfi has. This keeps it true:
///
/// - a row is `| web feature | renderfi equivalent | status | proof | demo |`,
///   and the status is one of `STATUSES` (the demos are checked by
///   `the_parity_matrix_names_demos_that_exist`);
/// - a `done` or `partial` row links to the guide and names a test or an
///   example that exists (all paths and links are checked by
///   `the_skills_follow_the_rules_of_the_guide`);
/// - in part 1 (CSS) the feature cell is tried: a code span with `{` is a
///   stylesheet and one with `: ` is a declaration. In a `done` row each must
///   load without a problem; in a `missing` or `not planned: legacy` row each
///   must give one. So a property that starts to work fails this test until
///   its row says so, and the other way round;
/// - every CSS property of the spec is named in part 1;
/// - the summary table has the counts of the rows (`RF_GUIDE_SYNC=1` writes it).
#[test]
fn the_parity_matrix_is_true() {
    let path = repo().join("docs/parity.md");
    let text = std::fs::read_to_string(&path).expect("docs/parity.md");
    let rows = parity_rows(&text);
    assert!(rows.len() >= 100, "docs/parity.md has {} rows: did the tables change?", rows.len());
    let mut counts = [[0usize; 4]; 5];
    let mut named = std::collections::HashSet::new();
    let mut renderfi_only = std::collections::HashSet::new();
    let mut wrong = Vec::new();
    for row in &rows {
        let at = format!("docs/parity.md:{}", row.line);
        let status = STATUSES.iter().position(|s| *s == row.status).unwrap_or_else(|| panic!("{at}: the status `{}` is not one of {STATUSES:?}", row.status));
        assert!((1..=4).contains(&row.part), "{at}: a table is in part 1, 2, 3 or 4");
        counts[row.part][status] += 1;
        if status < 2 {
            assert!(row.equivalent.contains("](guide/"), "{at}: a `{}` row links to the guide page of the equivalent", row.status);
            assert!(code_spans(&row.proof).any(|s| repo_path(s).is_some()), "{at}: a `{}` row names a test or an example (a path in `backticks`)", row.status);
        }
        if row.part == 4 {
            assert_eq!(status, 0, "{at}: a renderfi-only row is `done`");
        }
        if row.part != 1 && row.part != 4 {
            continue;
        }
        for span in code_spans(&row.feature) {
            if row.part == 4 {
                // (the property a span starts with is the one the row is about)
                renderfi_only.extend(span.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).next().map(str::to_string));
            } else {
                named.extend(span.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-')).map(str::to_string));
            }
            let sheet = if span.contains('{') {
                span.to_string()
            } else if span.contains(": ") {
                format!(".parity {{ {span} }}")
            } else {
                continue;
            };
            let problems = css_problems(&sheet, &mut HashMap::new());
            match status {
                0 if !problems.is_empty() => wrong.push(format!("{at}: the row is `done`, and `{span}` has problems: {}", problems.join("; "))),
                2 | 3 if problems.is_empty() => wrong.push(format!("{at}: the row is `{}`, and `{span}` loads without a problem: is it supported now?", row.status)),
                _ => {}
            }
        }
    }
    assert!(wrong.is_empty(), "docs/parity.md does not match the code:\n{}", wrong.join("\n"));
    let missing: Vec<String> = spec_css_properties().into_iter().filter(|p| !named.contains(p) && !renderfi_only.contains(p)).collect();
    assert!(
        missing.is_empty(),
        "docs/parity.md does not name these CSS properties of spec/renderfi.rfspec: {missing:?}. A web property goes into part 1, a property that only renderfi has goes into part 4 (a markup attribute goes into MARKUP_ATTRIBUTES in this test)"
    );

    // the summary
    const BEGIN: &str = "<!-- the summary is made from the tables; RF_GUIDE_SYNC=1 cargo test -p renderfi --test guide writes it new -->\n";
    const END: &str = "<!-- end of the summary -->";
    let mut want = String::from("\n| part | done | partial | missing | not planned: legacy |\n|---|---|---|---|---|\n");
    for (part, name) in [(1, "1. CSS"), (2, "2. DOM and platform APIs"), (3, "3. Library patterns"), (4, "4. Renderfi-only features")] {
        let c = counts[part];
        want.push_str(&format!("| {name} | {} | {} | {} | {} |\n", c[0], c[1], c[2], c[3]));
    }
    want.push('\n');
    let (start, end) = (text.find(BEGIN).expect("the summary's begin mark") + BEGIN.len(), text.find(END).expect("the summary's end mark"));
    if text[start..end] != want {
        assert!(sync_mode(), "docs/parity.md: the summary does not match the tables. Run with RF_GUIDE_SYNC=1.\nwant:{want}");
        std::fs::write(&path, format!("{}{}{}", &text[..start], want, &text[end..])).unwrap();
    }
}

// region: checklist
/// The checklist for the widget of native-widgets.md: every native widget
/// type the UI has is run through the rules of the engine. The case gives
/// the markup; the element with `id="w"` is checked.
#[test]
fn the_level_meter_keeps_the_rules_of_native_widgets() {
    use rf_testkit::{NativeCase, check_native_widgets};
    let make = || {
        let mut ui = Ui::with_threads(1);
        guide_native::register(&mut ui);
        Box::new(ui)
    };
    let cases = [NativeCase::new("level-meter").markup(r#"<level-meter id="w" value="0.4"/>"#)];
    let problems = check_native_widgets(&make, &cases);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}
// endregion

/// No text file of the repository holds a conflict marker of git (a merge
/// that was committed half done).
#[test]
fn no_file_has_a_merge_conflict_marker() {
    const DIRS: [&str; 11] = ["docs", "crates", "apps", "examples", "scripts", "web", "site", "spec", "bindings", "include", ".claude/skills"];
    const KINDS: [&str; 16] = ["md", "rs", "css", "rfml", "toml", "js", "mjs", "ts", "html", "sh", "ps1", "cmd", "c", "h", "cpp", "rfspec"];
    let mut bad = Vec::new();
    let mut stack: Vec<PathBuf> = DIRS.iter().map(|d| repo().join(d)).collect();
    stack.push(repo().join("README.md"));
    while let Some(p) = stack.pop() {
        if p.is_dir() {
            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if matches!(name, "target" | "out" | "node_modules" | "worktrees") {
                continue;
            }
            if let Ok(entries) = std::fs::read_dir(&p) {
                stack.extend(entries.flatten().map(|e| e.path()));
            }
        } else if p.extension().and_then(|e| e.to_str()).is_some_and(|e| KINDS.contains(&e))
            && let Ok(text) = std::fs::read_to_string(&p)
        {
            for (i, line) in text.lines().enumerate() {
                if line.starts_with("<<<<<<< ") || line.starts_with(">>>>>>> ") {
                    bad.push(format!("{}:{}", p.strip_prefix(repo()).unwrap_or(&p).display(), i + 1));
                }
            }
        }
    }
    assert!(bad.is_empty(), "conflict markers: {}", bad.join(", "));
}
