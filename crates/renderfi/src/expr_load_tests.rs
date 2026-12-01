//! Every expression of a document is checked when it loads, also the ones
//! in parts that are not built then: a `<show>` that is false, the template
//! of a `<repeat>` with no rows, a component's template, an included file.
//! The check is made once: a part built later, or once per row, is not
//! checked again, and its expressions are not parsed again.

use crate::*;

/// Markup files as assets.
struct Files(Vec<(&'static str, &'static str)>);

impl AssetSource for Files {
    fn read(&self, path: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        self.0.iter().find(|(p, _)| *p == path).map(|(_, t)| std::borrow::Cow::Borrowed(t.as_bytes()))
    }
}

/// The errors of loading `src`.
fn errors(src: &str) -> Vec<String> {
    let mut ui = Ui::with_threads(1);
    match ui.load_markup(src) {
        Err(d) => d.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect(),
        Ok(_) => Vec::new(),
    }
}

/// The warnings of loading `src` (it loads).
fn warnings(src: &str) -> Vec<String> {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:?}"));
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    ui.take_warnings()
}

/// A bad expression in a `<show>` that is false is an error at load, as
/// in one that is built: with its line, column and why; also in a show in
/// a show, in a line of an HTML page, and the condition of a show itself.
#[test]
fn a_false_show_with_a_bad_expression_fails_at_load() {
    let src = "<box>\n  <show when={false}>\n    <box class={a &amp;&amp; b}/>\n  </show>\n</box>";
    assert_eq!(errors(src), ["3:10: class={a &amp;&amp; b}: '&' is not part of the expression language (at character 3)"]);
    let src = "<box>\n  <show when={false}>\n    <show when={x}>\n      <text>{a +}</text>\n    </show>\n  </show>\n</box>";
    assert_eq!(errors(src), ["4:7: {a +}: the expression ends too early (at character 4)"]);
    let src = "<box><show when={false}><box class={nofn(1)}/></show></box>";
    assert!(errors(src)[0].starts_with("1:30: class={nofn(1)}: there is no function 'nofn'"), "{:?}", errors(src));
    let src = r#"<link rel="preset" href="html"><body><p>words <show when={false}><b class={a +}>b</b></show></p></body>"#;
    assert_eq!(errors(src), ["1:69: class={a +}: the expression ends too early (at character 4)"]);
    assert_eq!(errors("<box><show when={a +}><text>x</text></show></box>"), ["1:12: when={a +}: the expression ends too early (at character 4)"]);
}

/// The template of a repeat with no rows, a show in it, and a component
/// that no one uses: their bad expressions fail at load.
#[test]
fn templates_with_a_bad_expression_fail_at_load() {
    assert_eq!(errors("<box><repeat each={rows}><text>{item.a +}</text></repeat></box>"), ["1:26: {item.a +}: the expression ends too early (at character 9)"]);
    assert_eq!(errors("<box><repeat each={rows}><show when={item.x}><text>{item.a +}</text></show></repeat></box>"), ["1:46: {item.a +}: the expression ends too early (at character 9)"]);
    let src = r#"<box><component name="card" scoped props="title"><box><show when={false}><text class={title +}>x</text></show></box></component><box/></box>"#;
    assert_eq!(errors(src), ["1:80: class={title +}: the expression ends too early (at character 8)"]);
}

/// A bad expression in a false show of an included file names that file.
#[test]
fn a_bad_expression_in_an_included_file_names_the_file() {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(Files(vec![
        ("main.rfml", "<box>\n  <show when={false}><include src=\"part.rfml\"/></show>\n</box>"),
        ("part.rfml", "<box>\n  <text>{a +}</text>\n</box>"),
    ]));
    let e = ui.load_markup_file("main.rfml").unwrap_err();
    let e: Vec<String> = e.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect();
    assert_eq!(e.len(), 1, "{e:?}");
    assert!(e[0].starts_with("2:3: ") && e[0].contains("part.rfml") && e[0].contains("{a +}: the expression ends too early"), "{e:?}");
}

/// Attributes that look like bindings but are not: a handler in quotes
/// (the name of an action in braces does nothing), a binding in quotes
/// (text), a comparison in a handler. Each is a warning with its place.
#[test]
fn look_alike_bindings_warn_at_load() {
    let w = warnings("<box>\n  <show when={false}><box on-click=\"{open = !open}\"/></show>\n  <box class=\"{theme}\"/>\n  <box on-click={open == true}/>\n</box>");
    assert!(w.iter().any(|w| w.starts_with("2:27: on-click=\"{open = !open}\": in quotes it is the name of an action")), "{w:?}");
    assert!(w.iter().any(|w| w.starts_with("3:8: class=\"{theme}\": in quotes it is text, not a binding; write class={theme}")), "{w:?}");
    assert!(w.iter().any(|w| w.starts_with("4:8: on-click={open == true}: a comparison gives true or false")), "{w:?}");
    // data-* text, JSON and text in braces that is no expression stay as they are
    let w = warnings(r#"<box><box data-x="{a}"/><text text="{ not an: expression }"/><repeat each={rows}><box on-click={item.remove}/></repeat><box on-click={a ? "x" : "y"}/></box>"#);
    assert!(w.iter().all(|w| !w.contains("quotes") && !w.contains("comparison")), "{w:?}");
}

/// Good markup, with false shows and templates, gives no warning.
#[test]
fn good_markup_gives_no_new_warnings() {
    let src = r#"<box>
      <show when={user.in}><text>Hello {user.name}</text></show>
      <show when={!user.in}><box on-click={user.in = true}><text>Sign in</text></box></show>
      <repeat each={rows}><box class={["row", item.done && "done"]} on-click={item.done = !item.done}><text>{item.title}</text></box></repeat>
    </box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_data("user.in", false);
    ui.set_data("user.name", "Ada");
    ui.set_list("rows", Vec::new());
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
}

/// A show is checked when its markup loads, not each time it is built
/// again, and the expressions parsed then are the ones its nodes use
/// later: none is parsed again, even when many other expressions come
/// and go.
#[test]
fn a_part_is_checked_once_and_parsed_once() {
    let src = r#"<box>
      <show when={open}><box id="in"><show when={deep}><text id="t">{label + " (" + count + ")"}</text></show></box></show>
    </box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_data("open", false);
    ui.set_data("deep", false);
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 200.0);
    // (held weakly: the cache alone keeps it)
    let parsed = std::sync::Arc::downgrade(&ui.signals.exprs.get(r#"{label + " (" + count + ")"}"#, crate::expr::Form::Text).unwrap());
    // many expressions from code: the cache forgets those, not the ones of markup
    for k in 0..5000 {
        let _ = ui.signals.exprs.get(&format!("x{k} + 1"), crate::expr::Form::Text);
    }
    ui.set_data("open", true);
    ui.update(300.0, 200.0);
    ui.set_data("deep", true);
    ui.update(300.0, 200.0);
    assert!(ui.find("t").is_some());
    let again = ui.signals.exprs.get(r#"{label + " (" + count + ")"}"#, crate::expr::Form::Text).unwrap();
    assert!(parsed.upgrade().is_some_and(|p| std::sync::Arc::ptr_eq(&p, &again)), "parsed once");
}
