//! `Ui::computed_style` writes what `Ui::computed` holds, for every
//! property of every element of a page, and the keywords (`display` and
//! the other enums) are the ones CSS writes (`Ui::computed_text`).

use renderfi::{Ui, Value};

const SRC: &str = r##"<link rel="preset" href="html">
<style>
  .k-block { display: block } .k-ib { display: inline-block } .k-flex { display: flex } .k-if { display: inline-flex }
  .k-grid { display: grid } .k-ig { display: inline-grid } .k-contents { display: contents } .k-none { display: none }
  .k-li { display: list-item } .k-fr { display: flow-root } .k-inline { display: inline }
</style>
<body>
  <div style="width: 380px"><span id="s">Only this</span></div>
  <div><b id="b">x</b> y <i id="i">i</i> <code id="code">c</code> <em id="em">e</em> <strong id="strong">s</strong></div>
  <div id="k-block" class="k-block">a</div> <div id="k-ib" class="k-ib">a</div> <div id="k-flex" class="k-flex">a</div>
  <div id="k-if" class="k-if">a</div> <div id="k-grid" class="k-grid">a</div> <div id="k-ig" class="k-ig">a</div>
  <div id="k-contents" class="k-contents">a</div> <div id="k-none" class="k-none">a</div> <div id="k-li" class="k-li">a</div>
  <div id="k-fr" class="k-fr">a</div> <div id="k-inline" class="k-inline">a</div>
  <p id="p">p</p> <h1 id="h1">h</h1> <a id="a" href="#">a</a> <label id="label">l</label> <button id="button">b</button>
  <ul id="ul"><li id="li">one</li></ul> <img id="img"> <input id="input"> <pre id="pre">x</pre> <hr id="hr">
  <section id="section">s</section> <slot id="slot"></slot> <table id="table"><tr id="tr"><td id="td">1</td></tr></table>
  <span id="s-block" style="display: block">sb</span> <span id="s-flex" style="display: flex">sf</span>
</body>"##;

const IDS: &[&str] = &[
    "s", "b", "i", "code", "em", "strong", "k-block", "k-ib", "k-flex", "k-if", "k-grid", "k-ig", "k-contents", "k-none", "k-li", "k-fr", "k-inline", "p", "h1", "a", "label", "button", "ul", "li", "img", "input", "pre", "hr", "section", "slot", "table",
    "tr", "td", "s-block", "s-flex",
];

fn page() -> Ui {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(SRC).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    ui
}

fn display(ui: &Ui, id: &str) -> String {
    let n = ui.find(id).unwrap_or_else(|| panic!("no #{id}"));
    ui.computed_style(n).into_iter().find(|(k, _)| &**k == "display").unwrap().1
}

/// The repro: an inline span printed `flex`.
#[test]
fn spans_print_inline() {
    let ui = page();
    for id in ["s", "b", "i", "code", "em", "strong"] {
        assert_eq!(display(&ui, id), "inline", "#{id}");
        let n = ui.find(id).unwrap();
        assert_eq!(ui.computed_text(n, "display").as_deref(), Some("inline"), "#{id}");
    }
    // a declared display wins
    assert_eq!(display(&ui, "s-block"), "block");
    assert_eq!(display(&ui, "s-flex"), "flex");
}

#[test]
fn every_display_value_prints_as_css() {
    let ui = page();
    for (id, want) in [
        ("k-block", "block"),
        ("k-ib", "inline-block"),
        ("k-flex", "flex"),
        ("k-if", "inline-flex"),
        ("k-grid", "grid"),
        ("k-ig", "inline-grid"),
        ("k-contents", "contents"),
        ("k-none", "none"),
        ("k-li", "list-item"),
        ("k-fr", "flow-root"),
        ("k-inline", "inline"),
        ("p", "block"),
        ("h1", "block"),
        ("a", "inline"),
        ("label", "inline"),
        ("button", "inline-block"),
        ("ul", "block"),
        ("li", "list-item"),
        ("pre", "block"),
        ("section", "block"),
        ("slot", "contents"),
    ] {
        assert_eq!(display(&ui, id), want, "#{id}");
        let n = ui.find(id).unwrap();
        assert_eq!(ui.computed_text(n, "display").as_deref(), Some(want), "#{id} (computed_text)");
    }
}

/// For every property of every element: the text of `computed_style` is
/// the value of `computed`, and a keyword is the one `computed_text` writes
/// (only the font weight words differ: CSS writes the number).
#[test]
fn computed_style_matches_computed() {
    let ui = page();
    let mut wrong = Vec::new();
    let mut seen = 0;
    for id in IDS {
        let n = ui.find(id).unwrap_or_else(|| panic!("no #{id}"));
        for (name, text) in ui.computed_style(n) {
            seen += 1;
            let Some(v) = ui.computed(n, &name) else {
                wrong.push(format!("#{id} {name}: text {text:?}, computed has no value"));
                continue;
            };
            match &v {
                Value::Atom(_) => {
                    let css = ui.computed_text(n, &name).unwrap_or_default();
                    if text != css && &*name != "font-weight" && text != "currentcolor" {
                        wrong.push(format!("#{id} {name}: {text:?}, CSS {css:?}"));
                    }
                }
                Value::String(s) if text != **s => wrong.push(format!("#{id} {name}: {text:?}, computed {v:?}")),
                Value::Bool(b) if text != b.to_string() => wrong.push(format!("#{id} {name}: {text:?}, computed {v:?}")),
                Value::Int(i) if text != i.to_string() => wrong.push(format!("#{id} {name}: {text:?}, computed {v:?}")),
                _ => {}
            }
        }
    }
    assert!(seen > 1000, "only {seen} properties seen");
    assert!(wrong.is_empty(), "{} differ:\n{}", wrong.len(), wrong.join("\n"));
}

/// A shorthand with `var()` shows as DevTools shows it: one declaration
/// with its name and its text as written, not its longhands with the
/// shorthand's name glued to the value.
#[test]
fn matched_styles_keep_a_shorthand_with_var() {
    let cases = [
        ("background", "var(--c)"),
        ("background", "url(a.png) var(--c) no-repeat"),
        ("border", "1px solid var(--c)"),
        ("margin", "var(--m) 4px"),
        ("font", "italic 12px var(--f)"),
        ("flex", "var(--g) 1 0"),
        ("grid-template", "var(--rows) / 1fr 2fr"),
    ];
    for (name, value) in cases {
        let mut ui = Ui::with_threads(1);
        let src = format!(r#"<link rel="preset" href="html"><style>:root {{ --c: red; --m: 2px; --f: serif; --g: 2; --rows: auto }} #x {{ {name}: {value} }}</style><body><div id="x" style="{name}: {value}">x</div></body>"#);
        let root = ui.load_markup(&src).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.update(400.0, 400.0);
        let x = ui.find("x").unwrap();
        let m = ui.matched_styles(x);
        let decls: Vec<_> = m.rules.iter().chain(m.own.iter()).flat_map(|r| &r.declarations).collect();
        // (the rule and the style attribute: each gives one declaration)
        let mine: Vec<_> = decls.iter().filter(|d| d.name == name).collect();
        assert!(!mine.is_empty() && mine.iter().all(|d| d.value == value), "{name}: {decls:?}");
        assert!(decls.iter().all(|d| !d.value.contains('\u{1}') && (d.name == name || d.value != value)), "{name}: a longhand holds the text: {decls:?}");
        assert!(!decls.iter().any(|d| d.value.starts_with(name) && d.name != name), "{name}: {decls:?}");
        assert!(ui.computed_style(x).iter().all(|(_, v)| !v.contains('\u{1}')), "{name}");
    }
}
