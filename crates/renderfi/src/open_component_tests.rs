//! Components with no node of their own (`<component>` without
//! `scoped`): what a use makes, props, actions, two-way binding, files,
//! and the texts of the errors and warnings. That a page with them is
//! the page written out is in `component_equivalence_tests.rs`.

use crate::*;

/// Markup files as assets.
struct Files(Vec<(&'static str, &'static str)>);

impl AssetSource for Files {
    fn read(&self, path: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        self.0.iter().find(|(p, _)| *p == path).map(|(_, t)| std::borrow::Cow::Borrowed(t.as_bytes()))
    }
}

fn load(src: &str) -> (Ui, NodeId) {
    let mut ui = Ui::with_threads(1);
    let root = ui.load_markup(src).unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    (ui, root)
}

/// The errors of loading `src`.
fn errors(src: &str) -> Vec<String> {
    let mut ui = Ui::with_threads(1);
    match ui.load_markup(src) {
        Err(d) => d.iter().map(|d| format!("{}: {}", d.pos, d.message)).collect(),
        Ok(_) => Vec::new(),
    }
}

fn kids(ui: &Ui, node: NodeId) -> Vec<NodeId> {
    ui.context().node(node).unwrap().children.clone()
}

fn type_of(ui: &Ui, node: NodeId) -> String {
    let ctx = ui.context();
    ctx.registry().get(ctx.node(node).unwrap().ty).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default().to_string()
}

fn text_of(ui: &Ui, node: NodeId) -> String {
    ui.get(node, "text").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// A use makes no node: the nodes of the template are children of the
/// place of the use, each time.
#[test]
fn a_use_makes_no_node() {
    let (mut ui, root) = load(r#"<box><component name="pair"><text>a</text><text>b</text></component><pair/><text>between</text><pair/></box>"#);
    let k = kids(&ui, root);
    assert_eq!(k.iter().map(|&n| text_of(&ui, n)).collect::<Vec<_>>(), ["a", "b", "between", "a", "b"]);
    assert!(k.iter().all(|&n| type_of(&ui, n) == "text"));
    assert_eq!(ui.component_kind("pair"), Some(ComponentKind::Open));
    assert_eq!(ui.open_components(), ["pair"]);
    // it is no node type: code cannot make a node of it
    assert!(ui.add(Some(root), "pair", "").is_err());
    assert!(ui.take_warnings().is_empty());
}

/// A prop that is a constant makes no binding; a path is read directly;
/// an expression of the caller is put into the template's expression.
#[test]
fn props_are_the_expressions_of_the_caller() {
    let def = r#"<component name="chip" props="label n:int=1 tone:enum(calm|loud) wide:bool"><text class={["chip", "n" + n, tone, wide && "wide"]}>{label}!</text></component>"#;
    // constants: a string, a number in braces, a flag, a default
    let (ui, root) = load(&format!(r#"<box>{def}<chip label="one" n={{2 + 1}} wide/><chip label="two" tone="loud"/></box>"#));
    let k = kids(&ui, root);
    assert_eq!(ui.binding_count(), 0, "constants are computed when the markup loads");
    assert_eq!(text_of(&ui, k[0]), "one!");
    assert_eq!(ui.get(k[0], "class").unwrap().as_str(), Some("chip n3 calm wide"));
    assert_eq!(ui.get(k[1], "class").unwrap().as_str(), Some("chip n1 loud"));
    // a path and an expression
    let mut ui = Ui::with_threads(1);
    ui.set_data("user.name", "Ada");
    ui.set_data("count", 3);
    let root = ui.load_markup(&format!(r#"<box>{def}<chip label={{user.name}} n={{count}}/><chip label={{count > 9 ? "9+" : count}}/></box>"#)).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let k = kids(&ui, root);
    assert_eq!((text_of(&ui, k[0]), text_of(&ui, k[1])), ("Ada!".into(), "3!".into()));
    assert_eq!(ui.get(k[0], "class").unwrap().as_str(), Some("chip n3 calm"));
    ui.set_data("user.name", "Grace");
    ui.set_data("count", 12);
    ui.update(400.0, 300.0);
    assert_eq!((text_of(&ui, k[0]), text_of(&ui, k[1])), ("Grace!".into(), "9+!".into()));
    assert_eq!(ui.get(k[0], "class").unwrap().as_str(), Some("chip n12 calm"));
    assert!(ui.take_warnings().is_empty());
}

/// A prop of kind bind is the caller's signal, read and written through:
/// `{bind value}` inside is a two-way binding to it, and a handler
/// writes it.
#[test]
fn a_bind_prop_is_the_signal_of_the_caller() {
    let src = r#"<box>
      <component name="field" props="label value:bind"><box class="field"><text>{label}</text><input class="in" text={bind value}/><box class="clear" on-click={value = ""}><text>x</text></box></box></component>
      <field label="Name" value={bind form.name}/>
      <repeat each={people}><field label="Row" value={bind item.name}/></repeat>
    </box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_data("form.name", "Ada");
    ui.set_list("people", vec![Row::new("p1").with("name", "Grace")]);
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let inputs = ui.select(".in").unwrap();
    assert_eq!(text_of(&ui, inputs[0]), "Ada");
    assert_eq!(text_of(&ui, inputs[1]), "Grace");
    let text = ui.context().intern("text");
    assert_eq!(ui.binding_of(inputs[0], text), Some("form.name"));
    assert_eq!(ui.binding_of(inputs[1], text), Some("people.p1.name"));
    // the handler of the template writes the caller's signal, of its row
    let clear = ui.select(".clear").unwrap();
    assert_eq!(ui.get(clear[0], "on-click").unwrap().as_str(), Some("{form.name = \"\"}@"));
    assert_eq!(ui.get(clear[1], "on-click").unwrap().as_str(), Some("{item.name = \"\"}@people.p1"));
    assert!(ui.take_warnings().is_empty());
}

/// `on-click="@pick"` is what the caller wrote for `on-pick`: a name, an
/// expression with the caller's row, or a handler. With none, no action.
#[test]
fn actions_are_named_by_the_caller() {
    let src = r#"<box>
      <component name="row" props="t" actions="pick"><box class="b" on-click="@pick"><text>{t}</text></box></component>
      <row t="a" on-pick="list.pick"/>
      <row t="b" on-pick={open = !open}/>
      <row t="c"/>
      <repeat each={rows}><row t={item.t} on-pick={"list.pick:" + item.id}/></repeat>
    </box>"#;
    let mut ui = Ui::with_threads(1);
    ui.set_list("rows", vec![Row::new("r1").with("t", "x").with("id", 7)]);
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let b = ui.select(".b").unwrap();
    let on = |n: NodeId| ui.get(n, "on-click").ok().and_then(|v| v.as_str().map(str::to_string));
    assert_eq!(on(b[0]).as_deref(), Some("list.pick"));
    assert_eq!(on(b[1]).as_deref(), Some("{open = !open}@"));
    let click = ui.context().intern("on-click");
    assert!(ui.context().node(b[2]).unwrap().get_set(click).is_none(), "no on-pick at the use: nothing is sent");
    assert_eq!(on(b[3]).as_deref(), Some("list.pick:7"));
    assert!(ui.take_warnings().is_empty());
}

/// The mistakes of a definition and of a use are errors of the load,
/// with a text that says what to do.
#[test]
fn mistakes_are_errors_of_the_load() {
    let has = |src: &str, parts: &[&str]| {
        let e = errors(src);
        assert_eq!(e.len(), 1, "{src}\n{e:#?}");
        for p in parts {
            assert!(e[0].contains(p), "{src}\nwanted '{p}' in:\n{}", e[0]);
        }
    };
    // the row of the caller is not visible in a template
    has(r#"<box><component name="c"><text>{item.name}</text></component></box>"#, &["1:32", "does not see the row", "props=\"row:record\""]);
    // (its own rows are)
    assert_eq!(errors(r#"<box><component name="c" props="rows:list"><repeat each={rows}><text>{item.name}</text></repeat></component></box>"#), Vec::<String>::new());
    // a bad expression in a template that no one uses
    has(r#"<box><component name="c" props="a"><show when={false}><text class={a +}>x</text></show></component></box>"#, &["class={a +}", "ends too early"]);
    // an action that is not declared
    has(r#"<box><component name="c"><box on-click="@go"/></component></box>"#, &["no action 'go'", "actions=\"go\""]);
    // what belongs to the other kind
    has(r#"<box><component name="c" state="open:bool=false"><box/></component></box>"#, &["state=", "not built yet"]);
    has(r#"<box><component name="c" base="box"><box/></component></box>"#, &["base= needs a node", "add scoped"]);
    has(r#"<box><component name="c" role="group"><box/></component></box>"#, &["role", "no node of its own", "root element", "add scoped"]);
    has(r#"<box><component name="c"><style scoped>.a { color: red }</style><box/></component></box>"#, &["<style scoped>", "<component name=\"c\" scoped>"]);
    has(r#"<box><component name="c" scoped props="row:record"><box/></component></box>"#, &["row", "record and list props are for a component with no node"]);
    // a use: a record prop needs a path, a number a number
    let c = r#"<component name="c" props="row:record n:int=0"><text>{row.name}</text></component>"#;
    has(&format!("<box>{c}<c row=\"x\"/></box>"), &["<c> row=\"x\"", "a path in braces"]);
    has(&format!("<box>{c}<c n=\"2\"/></box>"), &["the prop 'row' is missing"]);
    has(&format!("<box>{c}<c row={{a + b}}/></box>"), &["row={a + b}", "takes a path"]);
    has(&format!("<box>{c}<c row={{user}} n=\"two\"/></box>"), &["n=\"two\"", "a whole number"]);
    // a field of a prop that is no path
    has(r#"<box><component name="c" props="t"><text>{t.name}</text></component><c t="x"/></box>"#, &["'t.name'", "got a constant", "t={item}", "in <c>, used at 1:69"]);
    // an attribute that is no prop, and no one root to take it
    has(r#"<box><component name="c"><text>a</text><text>b</text></component><c class="x"/></box>"#, &["<c> class", "no one root element", "attribute root"]);
    // a child for a slot the component does not have
    has(r#"<box><component name="c"><box><slot name="a"/></box></component><c><text slot="b">x</text></c></box>"#, &["no slot 'b'", "it has: a"]);
    has(r#"<box><component name="c"><box/></component><c><text>x</text></c></box>"#, &["has no <slot/>", "not shown"]);
    // a component that uses itself with nothing that ends it
    has(r#"<box><component name="c"><box><c/></box></component><c/></box>"#, &["uses itself", "<show> or a <repeat>"]);
}

/// A problem inside a component names the use: the file and the place,
/// through each component around it.
#[test]
fn problems_name_the_use_site() {
    // at load: an attribute that the element of the template does not have
    let mut ui = Ui::with_threads(1);
    ui.set_assets(Files(vec![("parts/meter.rfml", "<component name=\"meter\" props=\"w\">\n  <box wdth={w}/>\n</component>"), ("page.rfml", "<box>\n  <link rel=\"component\" href=\"parts/meter.rfml\"/>\n  <meter w=\"3\"/>\n</box>")]));
    let e = ui.load_markup_file("page.rfml").unwrap_err();
    assert_eq!(e.len(), 1, "{e:#?}");
    assert!(e[0].message.contains("parts/meter.rfml") && e[0].message.contains("unknown attribute 'wdth'") && e[0].message.contains("(in <meter>, used at page.rfml:3:3)"), "{}", e[0].message);
    // while it runs: a value that the property cannot take
    let mut ui = Ui::with_threads(1);
    let root = ui
        .load_markup(
            r#"<box><component name="bar" props="w"><box class="bar" width={w}/></component>
<component name="panel" props="w"><box><bar w={w}/></box></component>
<panel w={user.w}/></box>"#,
        )
        .unwrap();
    ui.set_root(root).unwrap();
    ui.set_data("user.w", "wide");
    ui.update(400.0, 300.0);
    let w = ui.take_warnings();
    assert!(w.iter().any(|w| w.contains("could not set 'width'") && w.contains("(in <bar>, used at 2:40, in <panel>, used at 3:1)")), "{w:#?}");
    // tools ask a node for its uses: the innermost first
    let bar = ui.select(".bar").unwrap()[0];
    let uses = ui.component_uses(bar);
    assert_eq!(uses.iter().map(|u| (u.component.as_str(), u.line, u.column)).collect::<Vec<_>>(), [("bar", 2, 40), ("panel", 3, 1)]);
    assert!(ui.component_uses(root).is_empty());
}

/// The content of a slot is the caller's: a node there is not a node of
/// the component.
#[test]
fn slot_content_belongs_to_the_caller() {
    let (ui, _) = load(r#"<box><component name="frame"><box class="frame"><slot/></box></component><frame><text class="mine">x</text></frame></box>"#);
    let frame = ui.select(".frame").unwrap()[0];
    let mine = ui.select(".mine").unwrap()[0];
    assert_eq!(ui.component_uses(frame).len(), 1);
    assert!(ui.component_uses(mine).is_empty());
    assert_eq!(ui.context().node(mine).unwrap().parent, Some(frame));
}

/// Files: `<link rel="component">`, the folder rule, an `<include>` in a
/// template, and a scoped component whose template uses one.
#[test]
fn components_come_from_files() {
    let mut ui = Ui::with_threads(1);
    ui.set_assets(Files(vec![
        ("page.rfml", "<box>\n<link rel=\"component\" href=\"parts/badge.rfml\"/>\n<link rel=\"components\" href=\"parts/\"/>\n<badge n={3}/><tag-row t=\"x\"/><card title=\"T\"/>\n</box>"),
        ("parts/badge.rfml", "<component name=\"badge\" props=\"n:int\"><text class=\"badge\">{n}</text></component>"),
        // found by its name in the folder; it includes a file, which reads its props
        ("parts/tag-row.rfml", "<component name=\"tag-row\" props=\"t\"><box class=\"tag-row\"><include src=\"parts/tag-text.rfml\"/></box></component>"),
        ("parts/tag-text.rfml", "<text class=\"tag\">{t}</text>"),
        // a scoped component of the folder, whose template uses the badge
        ("parts/card.rfml", "<component name=\"card\" scoped props=\"title\"><text class=\"t\">{title}</text><badge n={7}/></component>"),
    ]));
    let root = ui.load_markup_file("page.rfml").unwrap_or_else(|e| panic!("{e:#?}"));
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    let texts = |sel: &str| ui.select(sel).unwrap().iter().map(|&n| text_of(&ui, n)).collect::<Vec<_>>();
    assert_eq!(texts(".badge"), ["3", "7"]);
    assert_eq!(texts(".tag"), ["x"]);
    assert_eq!(ui.component_kind("tag-row"), Some(ComponentKind::Open));
    assert_eq!(ui.component_kind("card"), Some(ComponentKind::Scoped));
    assert_eq!(type_of(&ui, kids(&ui, root)[2]), "card");
    // a tag that is in no folder is an unknown element, as before
    let e = ui.load_markup_file("page.rfml").map(|_| ()).and_then(|_| ui.load_markup("<box><nope/></box>").map(|_| ())).unwrap_err();
    assert!(e[0].message.contains("unknown element <nope>"), "{e:#?}");
}

/// In an HTML page the spaces around a use collapse as around what the
/// component is: an inline icon keeps the space beside it, a block does not.
#[test]
fn spaces_around_a_use_follow_its_content() {
    let page = |body: &str| format!("<link rel=\"preset\" href=\"html\"><component name=\"icon\"><span class=\"icon\">*</span></component><component name=\"blk\"><div class=\"blk\">b</div></component><body style=\"margin: 0; font: 16px sans-serif\">{body}</body>");
    let rect = |src: &str, sel: &str| {
        let (ui, _) = load(&page(src));
        let n = ui.select(sel).unwrap()[0];
        ui.layout(n).unwrap().rect
    };
    // "Save <icon/> now" is "Save <span>*</span> now": a space on each side
    let (a, b) = (rect("<p>Save <icon/> <b id=\"n\">now</b></p>", "#n"), rect("<p>Save <span class=\"icon\">*</span> <b id=\"n\">now</b></p>", "#n"));
    assert_eq!(a, b);
    let (a, b) = (rect("<p>Save <icon/><b id=\"n\">now</b></p>", "#n"), rect("<p>Save <span class=\"icon\">*</span><b id=\"n\">now</b></p>", "#n"));
    assert_eq!(a, b);
    // a block: the space before it and after it is nothing
    let (a, b) = (rect("<div>Save <blk/> <b id=\"n\">now</b></div>", "#n"), rect("<div>Save <div class=\"blk\">b</div> <b id=\"n\">now</b></div>", "#n"));
    assert_eq!(a, b);
}

/// From code, a use is markup: `load_markup` of a use alone gives the
/// root element of the template (in any language the API reaches).
#[test]
fn a_use_alone_is_markup_for_code() {
    let mut ui = Ui::with_threads(1);
    ui.load_components(r#"<component name="solo" props="t n:int=1"><box class="solo"><text>{t} {n}</text></box></component>"#).unwrap();
    ui.set_data("user.name", "Ada");
    let node = ui.load_markup(r#"<solo class="mine" t={user.name} n={2}/>"#).unwrap();
    assert_eq!(type_of(&ui, node), "box");
    assert_eq!(ui.get(node, "class").unwrap().as_str(), Some("solo mine"));
    assert_eq!(text_of(&ui, kids(&ui, node)[0]), "Ada 2");
    assert_eq!(ui.component_uses(node).len(), 1);
    assert_eq!(ui.open_component_info("solo"), Some(("", None)));
}

/// A document that is not trusted does not use the app's components
/// with no node: its tags are checked by their own names.
#[test]
fn a_document_that_is_not_trusted_does_not_use_them() {
    let (mut ui, _) = load(r#"<box><component name="secret"><text>{app.token}</text></component><box id="frame"/></box>"#);
    let frame = ui.find("frame").unwrap();
    let e = ui.load_document(frame, DocumentSource::Markup { text: "<box><secret/></box>", base: None }, &DocumentPolicy::untrusted()).unwrap_err();
    assert!(e.contains("secret"), "{e}");
    assert!(kids(&ui, frame).is_empty());
}

/// The style of a use and the style of the root: the two joined with
/// `; ` only when both are there. A side with no value adds nothing and
/// warns of nothing, also while the page runs: a style that comes and
/// goes gives what a new build with that value gives.
#[test]
fn the_style_of_a_use_joins_the_style_of_the_root_when_both_are_there() {
    let page = |use_: &str| {
        format!(
            r#"<box><component name="x"><text class="x">t</text></component>
<component name="y"><text class="y" style="font-size: 20; color: blue">t</text></component>
<component name="z" props="own=''"><text class="z" style={{own}}>t</text></component>{use_}</box>"#
        )
    };
    let build = |use_: &str, s: Option<&str>| {
        let mut ui = Ui::with_threads(1);
        if let Some(s) = s {
            ui.set_data("s", s);
        }
        let root = ui.load_markup(&page(use_)).unwrap_or_else(|e| panic!("{e:#?}"));
        ui.set_root(root).unwrap();
        ui.update(400.0, 300.0);
        ui
    };
    // what a node shows: its color and font size, and the page's warnings
    let look = |ui: &mut Ui, sel: &str| {
        let n = ui.select(sel).unwrap()[0];
        let l = ui.layout(n).unwrap();
        (l.style.text.color & 0xff_ffff, l.style.text.font_size, ui.take_warnings())
    };
    let none: Vec<String> = Vec::new();
    let size = look(&mut build("<x/>", None), ".x").1;
    // a root with no style: the style is the caller's, and with no value there is none
    assert_eq!(look(&mut build("<x style={s}/>", Some("color: red")), ".x"), (0xff0000, size, none.clone()));
    let plain = look(&mut build("<x/>", None), ".x");
    assert_eq!(look(&mut build("<x style={s}/>", Some("")), ".x"), plain);
    assert_eq!(look(&mut build("<x style={s}/>", None), ".x"), plain);
    // a root whose style is an empty constant, or a binding with no value
    assert_eq!(look(&mut build("<z style={s}/>", Some("color: red")), ".z"), (0xff0000, size, none.clone()));
    assert_eq!(look(&mut build("<z own={o} style={s}/>", Some("color: red")), ".z"), (0xff0000, size, none.clone()));
    assert_eq!(look(&mut build("<z own={o} style={s}/>", None), ".z"), plain);
    // a root with a style of its own: both, the caller's last
    assert_eq!(look(&mut build("<y style={s}/>", Some("color: red")), ".y"), (0xff0000, 20.0, none.clone()));
    assert_eq!(look(&mut build("<y style={s}/>", Some("")), ".y"), (0x0000ff, 20.0, none.clone()));
    assert_eq!(look(&mut build("<y style={s}/>", None), ".y"), (0x0000ff, 20.0, none.clone()));
    assert_eq!(look(&mut build(r#"<y style="color: red;"/>"#, None), ".y"), (0xff0000, 20.0, none.clone()));
    // the value comes, changes and goes while the page runs
    for (use_, sel) in [("<x style={s}/>", ".x"), ("<y style={s}/>", ".y"), ("<z own={o} style={s}/>", ".z")] {
        let mut ui = build(use_, Some(""));
        for s in ["color: red", "", "color: lime; font-size: 30", "color: red;", ""] {
            ui.set_data("s", s);
            ui.update(400.0, 300.0);
            assert_eq!(look(&mut ui, sel), look(&mut build(use_, Some(s)), sel), "{use_} with s = '{s}'");
        }
    }
}

/// An empty declaration in a style is nothing, as in CSS.
#[test]
fn empty_declarations_of_a_style_are_nothing() {
    let (mut ui, root) = load(r#"<box><text id="a" style="; color: red">a</text><text id="b" style="color: red;;">b</text><text id="c" style=";">c</text><text id="d" style="  ;  ; --gap: 2 ;; color: red; ">d</text></box>"#);
    let n = ui.add(Some(root), "text", "").unwrap();
    for css in ["; color: red", "color: red;;", ";", " ", "; ; --gap: 2;; color: red !important;"] {
        ui.set_style(n, css).unwrap_or_else(|e| panic!("'{css}': {e}"));
    }
    ui.update(400.0, 300.0);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
    for id in ["a", "b", "d"] {
        let node = ui.find(id).unwrap();
        assert_eq!(ui.layout(node).unwrap().style.text.color & 0xff_ffff, 0xff0000, "#{id}");
    }
}
