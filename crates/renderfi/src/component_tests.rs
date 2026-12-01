//! Markup components (component.rs): types, prototypes, bindings, slots,
//! scoped styles, parts, actions, nesting.

use crate::*;

const CARD: &str = r##"
<component name="card" scoped props="title image subtitle='none' count:int=0 done:bool tint:color=#ff0000 size:enum(small|large)=small" actions="visit close" role="group" doc="A card with a picture.">
  <style scoped>
    :host { padding: 12; flex-direction: column }
    :host(.wide) { width: 300 }
    .title { font-weight: bold; color: #00ff00 }
    text { font-size: 13 }
  </style>
  <image class="pic" src="pics/{image}.png" style="width: 10; height: 10"/>
  <text class="title">{title}</text>
  <text part="subtitle" class="sub">{subtitle} ({count})</text>
  <box class="body"><slot><text class="empty">Nothing here</text></slot></box>
  <box class="actions"><slot name="actions"/></box>
  <box class="go" on-click="@visit" style="width: 20; height: 20"/>
</component>"##;

fn ui_with_card() -> Ui {
    let mut ui = Ui::with_threads(1);
    ui.load_components(CARD).unwrap();
    for name in ["pics/.png", "pics/mars.png", "pics/earth.png"] {
        ui.set_image(name, 1, 1, vec![0xFF00_0000]);
    }
    ui
}

fn load(ui: &mut Ui, src: &str) -> NodeId {
    let root = ui.load_markup(src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 400.0);
    root
}

/// The node with `class` inside instance `host`.
fn inner(ui: &Ui, host: NodeId, class: &str) -> NodeId {
    let mut stack = vec![host];
    while let Some(n) = stack.pop() {
        if n != host && ui.component_host(n) == Some(host) && ui.has_class(n, class) {
            return n;
        }
        stack.extend(ui.context().node(n).unwrap().children.iter().copied());
    }
    panic!("no .{class} in {host:?}");
}

fn text(ui: &Ui, n: NodeId) -> String {
    ui.get(n, "text").unwrap().as_str().unwrap().to_string()
}

fn color(ui: &Ui, n: NodeId) -> u32 {
    ui.layout(n).unwrap().style.text.color
}

#[test]
fn a_component_is_a_reflected_type() {
    let ui = ui_with_card();
    let ty = ui.component_type("card").unwrap();
    assert_eq!(ui.components(), [ty]);
    let info = ui.context().registry().get(ty).unwrap();
    assert!(info.component);
    assert_eq!(&*info.doc, "A card with a picture.");
    let prop = |name: &str| info.property(ui.context().lookup_atom(name).unwrap()).unwrap().clone();
    assert_eq!(prop("title").kind, Kind::String);
    assert_eq!(prop("subtitle").default, Value::from("none"));
    assert_eq!((prop("count").kind, prop("count").default), (Kind::Int, Value::Int(0)));
    assert_eq!(prop("done").kind, Kind::Bool);
    assert_eq!(prop("tint").default, Value::Color(0xFFFF_0000));
    assert_eq!(prop("size").kind.name(), "enum");
    assert_eq!(prop("on-visit").kind, Kind::String);
    let visit = ui.context().lookup_atom("visit").unwrap();
    assert!(info.events.iter().any(|e| e.name == visit && e.handler == ui.context().lookup_atom("on-visit").unwrap()));
    // `role` is a new default of the base type's property
    assert_eq!(prop("role").default, Value::Atom(ui.context().lookup_atom("group").unwrap()));
    // a name that is a type already is refused
    let mut ui = ui;
    let e = ui.load_components(r#"<component name="text" scoped/>"#).unwrap_err();
    assert!(e[0].message.contains("a type of that name already"), "{e:?}");
    let e = ui.load_components(r#"<component name="x" scoped props="a:vector"/>"#).unwrap_err();
    assert!(e[0].message.contains("unknown kind"), "{e:?}");
}

#[test]
fn instances_bind_props_and_fill_slots() {
    let mut ui = ui_with_card();
    let root = load(
        &mut ui,
        r#"<box><card id="mars" title="Mars" image="mars" count="4">
             <text id="about">Fourth planet</text>
             <box id="visit" slot="actions"/>
           </card></box>"#,
    );
    let mars = ui.find("mars").unwrap();
    assert_eq!(ui.component_instance_count(), 1);
    assert_eq!(text(&ui, inner(&ui, mars, "title")), "Mars");
    assert_eq!(text(&ui, inner(&ui, mars, "sub")), "none (4)", "a default and an int inside a text");
    assert_eq!(ui.get(inner(&ui, mars, "pic"), "src").unwrap(), Value::from("pics/mars.png"));
    // slotted children are in the slots' places; the fallback is not shown
    let about = ui.find("about").unwrap();
    let visit = ui.find("visit").unwrap();
    let parent = |n: NodeId| ui.context().node(n).unwrap().parent;
    assert_eq!(parent(about), Some(inner(&ui, mars, "body")));
    assert_eq!(parent(visit), Some(inner(&ui, mars, "actions")));
    assert_eq!(ui.component_children(mars), [about, visit]);
    // slotted children stay the page's: no host
    assert_eq!(ui.component_host(about), None);
    assert_eq!(ui.component_host(inner(&ui, mars, "title")), Some(mars));
    assert!(ui.select(".empty").unwrap().is_empty());
    assert_eq!(ui.context().node(root).unwrap().children, [mars]);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn changing_a_prop_updates_only_the_bound_nodes() {
    let mut ui = ui_with_card();
    load(&mut ui, r#"<box><card id="a" title="Mars" image="mars"/><card id="b" title="Venus"/></box>"#);
    let a = ui.find("a").unwrap();
    let title = inner(&ui, a, "title");
    let sub = inner(&ui, a, "sub");
    let w0 = ui.layout(title).unwrap().rect.width;
    ui.set(a, "title", "Jupiter and its moons").unwrap();
    // at once, before any update
    assert_eq!(text(&ui, title), "Jupiter and its moons");
    let stats = ui.update(400.0, 400.0);
    assert!(stats.relayout);
    assert!(stats.styled <= 2, "only the changed text is styled again, not {}", stats.styled);
    assert!(ui.layout(title).unwrap().rect.width > w0);
    assert_eq!(text(&ui, sub), "none (0)");
    // a prop bound inside a longer value
    ui.set(a, "image", "earth").unwrap();
    assert_eq!(ui.get(inner(&ui, a, "pic"), "src").unwrap(), Value::from("pics/earth.png"));
    // the other instance is untouched
    let b = ui.find("b").unwrap();
    assert_eq!(text(&ui, inner(&ui, b, "title")), "Venus");
    // props changed any other way (a transaction, the C API) apply at the next update
    let mut tx = ui.context().transaction();
    tx.set(b, "count", 7);
    ui.context_mut().commit(tx).unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(text(&ui, inner(&ui, b, "sub")), "none (7)");
    // a prop from a data binding
    let root = ui.load_markup(r#"<card id="c" title={planet.name}/>"#).unwrap();
    ui.set_data("planet.name", "Saturn");
    ui.update(400.0, 400.0);
    assert_eq!(text(&ui, inner(&ui, root, "title")), "Saturn");
}

#[test]
fn slots_show_fallbacks_and_take_children_added_later() {
    let mut ui = ui_with_card();
    load(&mut ui, r#"<box><card id="a" title="A"/></box>"#);
    let a = ui.find("a").unwrap();
    let body = inner(&ui, a, "body");
    let empty = inner(&ui, a, "empty");
    assert_eq!(ui.context().node(body).unwrap().children, [empty], "the fallback shows");
    // a child added in code goes to its slot
    let t = ui.add(None, "text", "").unwrap();
    ui.append_child(a, t).unwrap();
    assert_eq!(ui.context().node(body).unwrap().children, [t]);
    let act = ui.add(None, "box", "").unwrap();
    ui.set(act, "slot", "actions").unwrap();
    ui.append_child(a, act).unwrap();
    assert_eq!(ui.context().node(inner(&ui, a, "actions")).unwrap().children, [act]);
    assert_eq!(ui.component_children(a), [t, act]);
    // destroyed: the fallback comes back at the next update
    ui.destroy(t).unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(ui.context().node(body).unwrap().children, [empty]);
    // a child added with the context (as the C API does) is found at the next update
    let late = ui.context_mut().create("text").unwrap();
    ui.context_mut().append_child(a, late).unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(ui.context().node(body).unwrap().children, [late]);
    // destroying the instance destroys its hidden fallback too
    let before = ui.context().tree().len();
    ui.destroy(a).unwrap();
    ui.update(400.0, 400.0);
    assert!(ui.context().node(empty).is_none());
    assert_eq!(ui.component_instance_count(), 0);
    assert!(ui.context().tree().len() < before);
}

#[test]
fn scoped_style_is_isolated_both_ways() {
    let mut ui = ui_with_card();
    load(
        &mut ui,
        r#"<box id="page" style="color: #0000ff">
             <style>
               .title { color: #ff00ff }
               .page-text { font-size: 20 }
               card { color: #123456 }
               card.wide { width: 100 }
             </style>
             <card id="a" class="wide" title="A"><text id="slotted" class="title page-text">Mine</text></card>
             <text id="outside" class="title">Outside</text>
           </box>"#,
    );
    let a = ui.find("a").unwrap();
    // the component's .title wins inside, the page's .title does not reach in
    assert_eq!(color(&ui, inner(&ui, a, "title")), 0xFF00_FF00);
    // the component's rules do not leak out
    let outside = ui.find("outside").unwrap();
    assert_eq!(color(&ui, outside), 0xFFFF_00FF);
    // slotted children are styled by the page's sheet, not the component's
    let slotted = ui.find("slotted").unwrap();
    assert_eq!(color(&ui, slotted), 0xFFFF_00FF);
    assert_eq!(ui.layout(slotted).unwrap().style.text.font_size, 20.0);
    // :host styles the instance; the page's rule for card wins over :host(.wide)
    let l = ui.layout(a).unwrap();
    assert_eq!(l.content.x - l.rect.x, 12.0);
    assert_eq!(ui.layout(a).unwrap().rect.width, 100.0);
    // inherited properties from outside reach the inside
    assert_eq!(color(&ui, inner(&ui, a, "sub")), 0xFF12_3456);
    let w = ui.take_warnings();
    assert!(w.is_empty(), "{w:?}");
}

#[test]
fn parts_can_be_styled_from_outside() {
    let mut ui = ui_with_card();
    load(
        &mut ui,
        r#"<box>
             <style> card::part(subtitle) { color: #abcdef } .sub { color: #111111 } </style>
             <card id="a" title="A"/>
           </box>"#,
    );
    let a = ui.find("a").unwrap();
    assert_eq!(ui.component_part(a, "subtitle"), Some(inner(&ui, a, "sub")));
    assert_eq!(color(&ui, inner(&ui, a, "sub")), 0xFFAB_CDEF);
}

#[test]
fn actions_leave_the_instance() {
    let mut ui = ui_with_card();
    load(&mut ui, r#"<box><card id="a" title="A" on-visit="planet.visit"/><card id="b" title="B"/></box>"#);
    let a = ui.find("a").unwrap();
    let go = ui.layout(inner(&ui, a, "go")).unwrap().rect;
    let (x, y) = (go.x + 5.0, go.y + 5.0);
    let mut acts = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    acts.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    let click: Vec<&Action> = acts.iter().filter(|a| a.event == "click").collect();
    assert_eq!(click.len(), 1);
    assert_eq!(&*click[0].name, "planet.visit");
    assert_eq!(click[0].node, a);
    // without an on-visit value the action is dropped
    let b = ui.find("b").unwrap();
    let go = ui.layout(inner(&ui, b, "go")).unwrap().rect;
    let (x, y) = (go.x + 5.0, go.y + 5.0);
    let mut acts = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    acts.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    assert!(acts.iter().all(|a| a.event != "click"), "{acts:?}");
}

#[test]
fn components_use_components() {
    let mut ui = Ui::with_threads(1);
    // a component used by another, defined in the same markup in any order
    ui.load_components(
        r#"<box>
             <component name="planet-list" scoped props="heading" actions="pick">
               <text class="h">{heading}</text>
               <badge class="b" label="{heading}!" on-tap="@pick"><text class="inner">in badge</text></badge>
               <slot/>
             </component>
             <component name="badge" scoped props="label" actions="tap">
               <style scoped> .l { color: #00ff00 } </style>
               <text class="l">{label}</text>
               <slot/>
               <box class="tap" on-click="@tap" style="width: 10; height: 10"/>
             </component>
           </box>"#,
    )
    .unwrap();
    load(&mut ui, r#"<box><planet-list id="l" heading="Inner" on-pick="list.pick"><text id="mine">x</text></planet-list></box>"#);
    let l = ui.find("l").unwrap();
    let badge = inner(&ui, l, "b");
    assert_eq!(ui.component_host(badge), Some(l));
    assert_eq!(ui.component_instance_count(), 2);
    let label = inner(&ui, badge, "l");
    assert_eq!(text(&ui, label), "Inner!");
    assert_eq!(color(&ui, label), 0xFF00_FF00);
    // the outer template's text is in the badge's slot, and keeps the outer host
    let in_badge = inner(&ui, l, "inner");
    assert_eq!(ui.context().node(in_badge).unwrap().parent, Some(badge));
    // a prop flows through both
    ui.set(l, "heading", "Outer").unwrap();
    assert_eq!(text(&ui, label), "Outer!");
    // an action goes out through both instances
    ui.update(400.0, 400.0);
    let r = ui.layout(inner(&ui, badge, "tap")).unwrap().rect;
    let (x, y) = (r.x + 2.0, r.y + 2.0);
    let mut acts = ui.input(Input::PointerDown { x, y, button: PointerButton::Primary, mods: Modifiers::default() });
    acts.extend(ui.input(Input::PointerUp { x, y, button: PointerButton::Primary }));
    let click = acts.iter().find(|a| a.event == "click").unwrap();
    assert_eq!((&*click.name, click.node), ("list.pick", l));
    // a component that uses itself is refused
    let e = ui.load_components(r#"<component name="loop" scoped><loop/></component>"#).unwrap_err();
    assert!(e[0].message.contains("uses itself"), "{e:?}");
}

#[test]
fn instances_from_code_and_inline_definitions() {
    let mut ui = Ui::with_threads(1);
    // inline in the same markup as its use, next to the root
    let root = load(
        &mut ui,
        r#"<component name="row" scoped props="key value"><text class="k">{key}</text><text class="v">{value}</text></component>
           <box id="root"><row id="r" key="Size" value="12"/></box>"#,
    );
    assert_eq!(ui.find("root"), Some(root));
    let r = ui.find("r").unwrap();
    assert_eq!(text(&ui, inner(&ui, r, "v")), "12");
    // Ui::add makes the template at once
    let made = ui.add(Some(root), "row", "").unwrap();
    ui.set(made, "key", "Name").unwrap();
    assert_eq!(text(&ui, inner(&ui, made, "k")), "Name");
    // a node made through the context gets its template at the next update
    let raw = ui.context_mut().create("row").unwrap();
    ui.context_mut().append_child(root, raw).unwrap();
    ui.context_mut().set(raw, "value", "x").unwrap();
    ui.update(400.0, 400.0);
    assert_eq!(text(&ui, inner(&ui, raw, "v")), "x");
    // tests and tools find nodes inside components with selectors
    assert_eq!(ui.select("row .v").unwrap().len(), 3);
    assert_eq!(ui.select("row").unwrap().len(), 3);
}

/// 10 000 cards against 10 000 equal trees written out: `cargo test
/// --release -p renderfi components_are_fast -- --ignored --nocapture`.
#[test]
#[ignore]
fn components_are_fast() {
    const N: usize = 10_000;
    let def = r#"<component name="item" scoped props="title subtitle">
        <style scoped> .t { font-weight: bold } </style>
        <box class="pic" style="width: 32; height: 32"/>
        <box class="text" style="flex-direction: column"><text class="t">{title}</text><text class="s">{subtitle}</text></box>
        <slot/>
      </component>"#;
    let mut cards = String::from("<box>");
    let mut trees = String::from("<box>");
    for i in 0..N {
        cards.push_str(&format!(r#"<item title="Planet {i}" subtitle="Number {i}"/>"#));
        trees.push_str(&format!(
            r#"<box class="item"><box class="pic" style="width: 32; height: 32"/><box class="text" style="flex-direction: column"><text class="t">Planet {i}</text><text class="s">Number {i}</text></box></box>"#
        ));
    }
    cards.push_str("</box>");
    trees.push_str("</box>");
    let time = |f: &mut dyn FnMut()| {
        let t = rf_util::time::Instant::now();
        f();
        t.elapsed().as_secs_f64() * 1000.0
    };
    let mut ui = Ui::with_threads(1);
    ui.load_components(def).unwrap();
    let c = time(&mut || {
        ui.load_markup(&cards).unwrap();
    });
    let mut ui2 = Ui::with_threads(1);
    let h = time(&mut || {
        ui2.load_markup(&trees).unwrap();
    });
    let mut ui3 = Ui::with_threads(1);
    ui3.load_components(def).unwrap();
    let root = ui3.add(None, "box", "").unwrap();
    let code = time(&mut || {
        for i in 0..N {
            let n = ui3.add(Some(root), "item", "").unwrap();
            ui3.set(n, "title", format!("Planet {i}")).unwrap();
        }
    });
    let bound = ui3.context().node(root).unwrap().children[0];
    let set = time(&mut || {
        for i in 0..N {
            ui3.set(bound, "title", format!("Title {i}")).unwrap();
        }
    });
    println!("{N} cards from markup: {c:.1} ms; {N} written-out trees: {h:.1} ms; {N} cards from code: {code:.1} ms; {N} prop changes: {set:.1} ms");
}

/// A component on a native type is that native widget with a template:
/// the engine lays out and paints the template's nodes over its drawing.
#[test]
fn a_component_can_be_a_native_widget() {
    struct Meter;
    impl native::NativeWidget for Meter {
        fn paint(&mut self, cx: &mut WidgetCx, p: &mut native::Painter) {
            let s = cx.size();
            p.rect(Rect::new(0.0, 0.0, s.width * cx.prop_f32("level"), s.height), 0xFF40_C060);
        }
    }
    let mut ui = Ui::with_threads(1);
    ui.register_native("meter", "box", vec![native::prop("level", Kind::Float, 0.0)], &[], |_| Box::new(Meter)).unwrap();
    ui.load_components(r#"<component name="labelled-meter" scoped base="meter" props="label level" style="height: 20"><text class="l">{label}: {level}</text></component>"#).unwrap();
    load(&mut ui, r#"<box><labelled-meter id="m" label="Disk" level="0.5"/></box>"#);
    let m = ui.find("m").unwrap();
    assert!(ui.is_native(m));
    assert_eq!(text(&ui, inner(&ui, m, "l")), "Disk: 0.5");
    // `level` is the native type's own property: the prop binds to it
    ui.set(m, "level", 0.75).unwrap();
    assert_eq!(text(&ui, inner(&ui, m, "l")), "Disk: 0.75");
}

#[test]
fn package_names_with_a_colon() {
    let mut ui = Ui::with_threads(1);
    ui.load_components(r#"<component name="mylib:card" scoped props="title"><text class="t">{title}</text></component>"#).unwrap();
    // the markup, CSS with an escaped colon (also as a hex escape), queries, code
    let root = load(&mut ui, r#"<box><style>mylib\:card { padding: 7 } mylib\3A card { margin-left: 3 }</style><mylib:card id="c" title="x"/></box>"#);
    let c = ui.find("c").unwrap();
    let type_name = |ui: &Ui, n: NodeId| ui.context().atom_name(ui.context().type_info(n).unwrap().name).unwrap().to_string();
    assert_eq!(type_name(&ui, c), "mylib:card");
    assert_eq!(ui.layout(c).unwrap().style.layout.padding.left, rf_layout::Dimension::Px(7.0));
    assert_eq!(ui.layout(c).unwrap().style.layout.margin.left, rf_layout::Dimension::Px(3.0));
    assert_eq!(ui.select("mylib\\:card").unwrap(), vec![c]);
    let made = ui.add(Some(root), "mylib:card", "").unwrap();
    assert_eq!(type_name(&ui, made), "mylib:card");
    // one colon, between two names
    for bad in ["mylib:", ":card", "a:b:c"] {
        let e = ui.load_components(&format!(r#"<component name="{bad}" scoped><box/></component>"#)).unwrap_err();
        assert!(e.iter().any(|d| d.message.contains("mylib:card")), "{bad}: {e:?}");
    }
}
