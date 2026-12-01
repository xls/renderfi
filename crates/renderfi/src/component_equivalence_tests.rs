//! A component with no node of its own (`<component>` without `scoped`)
//! is no element: a page that uses components lays out as the same page
//! with the markup of the components written out, and has the same number
//! of nodes. The random test of `template_equivalence_tests.rs` makes the
//! pages; here a third writer takes parts of a page out into components:
//!
//! - an element becomes the root of a component; some of its classes come
//!   from the use site (`class` goes to the root);
//! - a run of sibling elements becomes a component with several roots;
//! - children go through the default slot or a named slot, also a slot
//!   inside a `<show>` or a `<repeat>` of the component;
//! - values, conditions and lists are props (a path, an expression, a
//!   constant), and the row of a `<repeat>` around the use site is a prop
//!   of kind `record`;
//! - components are used in components, in rows and in slots.
//!
//! Each case is compared with the written-out page (boxes, styles and so
//! selector matches) after every change of the lists, conditions and
//! values, and its node count with the page written with `<show>` and
//! `<repeat>` only.
//!
//! `RF_CASES` (cases) and `RF_SEED` (one case: the seed a failure
//! printed), as in the other file. Every failing case is printed.

use super::template_equivalence_tests::{N, Rng, State, apply, body, build, case, change, differ, new_ui, page, plain_page, same, state, twin_page};
use crate::*;
use std::fmt::Write as _;

/// Where markup is written: the page, the template of a component, or the
/// content of a slot (which reads the names of the place of its use site).
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Page,
    Template,
    Slot,
}

struct Frame {
    kind: Kind,
    /// The frame whose names this one reads: for a slot the frame of the
    /// use site; for a template the frame of its use site (for its args).
    site: usize,
    /// `<repeat>`s of this frame around the place being written.
    repeats: usize,
    /// A template: the declarations of its props and the attributes of
    /// its use site.
    props: Vec<String>,
    args: Vec<String>,
    /// A template: the prop that holds the row around the use site.
    row: Option<String>,
}

struct Writer<'a> {
    r: &'a mut Rng,
    frames: Vec<Frame>,
    defs: String,
    next: usize,
    /// Extract components at all (false: the writer is the plain twin).
    on: bool,
    /// The content of a named slot is being written: each node at its
    /// top gets this `slot="..."` attribute.
    slot: Option<String>,
    /// The attribute for the tag that is written next.
    tag_slot: String,
}

/// Does the subtree read the row of a `<repeat>` that is not inside it?
fn free_item(kids: &[N], depth: usize) -> bool {
    kids.iter().any(|n| match n {
        N::Item => depth == 0,
        N::ItemShow(c) => depth == 0 || free_item(c, depth),
        N::El(_, _, c) | N::Show(_, c) => free_item(c, depth),
        N::Repeat(_, c) => free_item(c, depth + 1),
        _ => false,
    })
}

impl Writer<'_> {
    fn top(&mut self) -> &mut Frame {
        self.frames.last_mut().unwrap()
    }

    /// What names the row of the innermost `<repeat>` around the place
    /// being written, in frame `f`.
    fn item(&mut self, f: usize) -> String {
        if self.frames[f].repeats > 0 {
            return "item".into();
        }
        match self.frames[f].kind {
            Kind::Page => "item".into(), // (not reached: an item is in a repeat)
            Kind::Slot => {
                let site = self.frames[f].site;
                self.item(site)
            }
            Kind::Template => {
                if let Some(r) = &self.frames[f].row {
                    return r.clone();
                }
                let site = self.frames[f].site;
                let outer = self.item(site);
                let name = format!("r{}", self.frames[f].props.len());
                self.frames[f].props.push(format!("{name}:record"));
                self.frames[f].args.push(format!("{name}={{{outer}}}"));
                self.frames[f].row = Some(name.clone());
                name
            }
        }
    }

    /// A value of the page (`v3`, `s1`, `l0`) as the place being written
    /// reads it: the signal itself, or in a template a prop that gets it.
    fn global(&mut self, path: &str, kind: &str) -> String {
        let f = self.frames.len() - 1;
        if self.frames[f].kind != Kind::Template || self.r.chance(40) {
            return path.to_string();
        }
        let name = format!("p{}", self.frames[f].props.len());
        self.frames[f].props.push(if kind.is_empty() { name.clone() } else { format!("{name}:{kind}") });
        // (a condition also as an expression: more than a path)
        let value = if kind == "bool" && self.r.chance(30) { format!("{path} && true") } else { path.to_string() };
        self.frames[f].args.push(format!("{name}={{{value}}}"));
        name
    }

    fn kids(&mut self, kids: &[N], out: &mut String) {
        let mut i = 0;
        let slot = self.slot.take();
        while i < kids.len() {
            self.tag_slot = slot.as_ref().map(|s| format!(" slot=\"{s}\"")).unwrap_or_default();
            // a run of nodes (elements, text, templates) as a component
            // with several roots
            let run = (kids.len() - i).min(4);
            if self.on && run >= 2 && self.r.chance(8) {
                let n = 2 + self.r.below(run - 1);
                self.component(&kids[i..i + n], out);
                i += n;
                continue;
            }
            match &kids[i] {
                N::El(..) if self.on && self.r.chance(30) => self.component(&kids[i..i + 1], out),
                n => self.node(n, out),
            }
            i += 1;
        }
    }

    fn node(&mut self, n: &N, out: &mut String) {
        let f = self.frames.len() - 1;
        let slot = std::mem::take(&mut self.tag_slot);
        match n {
            N::El(tag, c, k) => {
                let _ = write!(out, "<{tag} class=\"{c}\"{slot}>");
                self.kids(k, out);
                let _ = write!(out, "</{tag}>");
            }
            N::Txt(s) => out.push_str(s),
            N::TextEl(s, false) => {
                let _ = write!(out, "<text>{s}</text>");
            }
            N::TextEl(s, true) => {
                let _ = write!(out, "<text>{{\"{s}\"}}</text>");
            }
            N::Mix(a, k, b) => {
                let v = self.global(&format!("v{k}"), "");
                let _ = write!(out, "{a}{{{v}}}{b}");
            }
            N::Show(k, c) => {
                let s = self.global(&format!("s{k}"), "bool");
                let _ = write!(out, "<show when={{{s}}}{slot}>");
                self.kids(c, out);
                out.push_str("</show>");
            }
            N::Repeat(k, c) => {
                let l = self.global(&format!("l{k}"), "list");
                let _ = write!(out, "<repeat each={{{l}}}{slot}>");
                self.top().repeats += 1;
                self.kids(c, out);
                self.top().repeats -= 1;
                out.push_str("</repeat>");
            }
            N::Item => {
                let row = self.item(f);
                let _ = write!(out, "{{{row}.t}}");
            }
            N::ItemShow(c) => {
                let row = self.item(f);
                let _ = write!(out, "<show when={{{row}.on}}{slot}>");
                self.kids(c, out);
                out.push_str("</show>");
            }
            // (markup as it is: the hardening cases of the template test)
            N::Raw(s) => out.push_str(s),
        }
    }

    /// Write the elements `roots` as a use of a new component.
    fn component(&mut self, roots: &[N], out: &mut String) {
        let slot = std::mem::take(&mut self.tag_slot);
        let name = format!("c{}", self.next);
        self.next += 1;
        let site = self.frames.len() - 1;
        self.frames.push(Frame { kind: Kind::Template, site, repeats: 0, props: Vec::new(), args: Vec::new(), row: None });
        let me = self.frames.len() - 1;
        let mut template = String::new();
        // (slot name, its content as written at the use site)
        let mut slots: Vec<(String, String)> = Vec::new();
        let mut use_class = String::new();
        for (ri, root) in roots.iter().enumerate() {
            let N::El(tag, c, k) = root else {
                // (text, a value, a <show> or a <repeat> at the top of the template)
                self.node(root, &mut template);
                continue;
            };
            // with one root some classes come from the use site
            let mut own = c.as_str();
            if roots.len() == 1
                && self.r.chance(50)
                && let Some((first, rest)) = c.split_once(' ')
            {
                own = first;
                use_class = rest.to_string();
            }
            let _ = write!(template, "<{tag} class=\"{own}\">");
            self.template_kids(k, me, ri, &mut slots, &mut template);
            let _ = write!(template, "</{tag}>");
        }
        let frame = self.frames.pop().unwrap();
        let props = if frame.props.is_empty() { String::new() } else { format!(" props=\"{}\"", frame.props.join(" ")) };
        let _ = writeln!(self.defs, "<component name=\"{name}\"{props}>{template}</component>");
        let _ = write!(out, "<{name}{slot}");
        if !use_class.is_empty() {
            let _ = write!(out, " class=\"{use_class}\"");
        }
        for a in &frame.args {
            let _ = write!(out, " {a}");
        }
        out.push('>');
        for (_, content) in slots {
            out.push_str(&content);
        }
        let _ = write!(out, "</{name}>");
    }

    /// The children of a root of a template: some stay in the template,
    /// some go through a slot.
    fn template_kids(&mut self, kids: &[N], me: usize, root: usize, slots: &mut Vec<(String, String)>, out: &mut String) {
        let mut i = 0;
        while i < kids.len() {
            let default_free = !slots.iter().any(|s| s.0.is_empty());
            // (any node can go through the default slot: elements,
            // templates, text; a named slot takes nodes with a tag, which
            // carry slot="name")
            let tagged = |n: &N| matches!(n, N::El(..) | N::Show(..) | N::Repeat(..) | N::ItemShow(..));
            let slottable = |n: &N| default_free || tagged(n);
            if slottable(&kids[i]) && self.r.chance(25) {
                let named = !default_free || (tagged(&kids[i]) && self.r.chance(40));
                let run = kids[i..].iter().take_while(|n| if named { tagged(n) } else { true }).count();
                let n = 1 + self.r.below(run);
                let name = if named { format!("s{root}x{}", slots.len()) } else { String::new() };
                let content = self.slot_content(&kids[i..i + n], me, &name);
                let _ = if name.is_empty() { write!(out, "<slot/>") } else { write!(out, "<slot name=\"{name}\"/>") };
                slots.push((name, content));
                i += n;
                continue;
            }
            match &kids[i] {
                // a slot inside a <show> of the component
                N::Show(k, c) if self.r.chance(30) && c.iter().all(tagged) => {
                    let s = self.global(&format!("s{k}"), "bool");
                    let name = format!("s{root}x{}", slots.len());
                    let content = self.slot_content(c, me, &name);
                    let _ = write!(out, "<show when={{{s}}}><slot name=\"{name}\"/></show>");
                    slots.push((name, content));
                }
                // a slot inside a <repeat> of the component: its content
                // is built once per row, and cannot read that row
                N::Repeat(k, c) if self.r.chance(30) && c.iter().all(tagged) && !free_item(c, 0) => {
                    let l = self.global(&format!("l{k}"), "list");
                    let name = format!("s{root}x{}", slots.len());
                    let content = self.slot_content(c, me, &name);
                    let _ = write!(out, "<repeat each={{{l}}}><slot name=\"{name}\"/></repeat>");
                    slots.push((name, content));
                }
                n => {
                    let one = std::slice::from_ref(n);
                    self.kids(one, out);
                }
            }
            i += 1;
        }
    }

    /// Write `kids` as the content of a slot of the component of frame
    /// `me`: with the names of the place of its use site.
    fn slot_content(&mut self, kids: &[N], me: usize, name: &str) -> String {
        let site = self.frames[me].site;
        self.frames.push(Frame { kind: Kind::Slot, site, repeats: 0, props: Vec::new(), args: Vec::new(), row: None });
        let mut s = String::new();
        self.slot = (!name.is_empty()).then(|| name.to_string());
        self.kids(kids, &mut s);
        self.frames.pop();
        s
    }
}

/// The page with parts of it taken out into components.
fn component_page(kids: &[N], seed: u64) -> String {
    let mut r = Rng::new(seed ^ 0xC0FF_EE00);
    let mut w = Writer { r: &mut r, frames: vec![Frame { kind: Kind::Page, site: 0, repeats: 0, props: Vec::new(), args: Vec::new(), row: None }], defs: String::new(), next: 0, on: true, slot: None, tag_slot: String::new() };
    let mut s = String::new();
    w.kids(kids, &mut s);
    let defs = w.defs;
    page(&s).replacen("<body", &format!("{defs}<body"), 1)
}

fn check(kids: &[N], states: &[State], seed: u64) -> Result<(), String> {
    let src = component_page(kids, seed);
    let mut ui = build(&src, Some(&states[0]))?;
    let mut twin = build(&twin_page(kids), Some(&states[0]))?;
    for (k, st) in states.iter().enumerate() {
        if k > 0 {
            apply(&mut ui, st);
            ui.update(super::template_equivalence_tests::W, super::template_equivalence_tests::H);
            apply(&mut twin, st);
            twin.update(super::template_equivalence_tests::W, super::template_equivalence_tests::H);
        }
        let flat = plain_page(kids, st);
        let fresh = build(&flat, None)?;
        let report = |d: String| format!("step {k}: {d}\n--- page with components\n{src}\n--- written-out body\n{}\n--- state\n{st:?}", body(&flat));
        // (the page with <show> and <repeat> written by hand is the
        // measure: where that one differs from the written-out page, a
        // seam of the templates that the other file lists, the page
        // with components differs in the same way)
        if let Some(d) = differ(&ui, &twin) {
            return Err(report(format!("against the page with templates only: {d}")));
        }
        if differ(&twin, &fresh).is_none()
            && let Some(d) = differ(&ui, &fresh)
        {
            return Err(report(d));
        }
        let (a, b) = (count_nodes(&ui), count_nodes(&twin));
        if a != b {
            return Err(report(format!("{a} nodes with components, {b} with the templates written out")));
        }
        let w = ui.take_warnings();
        if !w.is_empty() {
            return Err(report(format!("warnings: {w:#?}")));
        }
    }
    Ok(())
}

/// The nodes of the page, without the bare `<show>` nodes (a slot's
/// content in a named slot is held by one here) and what is in none.
fn count_nodes(ui: &Ui) -> usize {
    let ctx = ui.context();
    let mut n = 0;
    let mut todo: Vec<NodeId> = ctx.root().into_iter().collect();
    while let Some(id) = todo.pop() {
        let Some(node) = ctx.node(id) else { continue };
        let ty = ctx.registry().get(node.ty).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default();
        if &*ty != "show" {
            n += 1;
        }
        todo.extend(node.children.iter().copied());
    }
    n
}

#[test]
fn components_lay_out_as_their_markup_written_out() {
    let steps = 10;
    let seeds: Vec<u64> = match rf_util::env::number("RF_SEED") {
        Some(s) => vec![s],
        None => {
            let mut r = Rng::new(0xC0DE_C0DE_5EED_0002);
            (0..rf_util::env::number("RF_CASES").unwrap_or(120)).map(|_| r.next()).collect()
        }
    };
    let mut failed = 0;
    let mut used = 0;
    // (slots, rows as props, lists, conditions, classes, named slots)
    let mut kinds = [0usize; 6];
    for seed in seeds {
        let (kids, mut states) = case(seed, steps);
        // (a few more changes: the rows and conditions the components read)
        let mut r = Rng::new(seed ^ 0x5151);
        let mut key = 1000;
        for _ in 0..2 {
            let s = change(&mut r, states.last().unwrap(), &mut key);
            states.push(s);
        }
        let src = component_page(&kids, seed);
        used += src.matches("<component ").count();
        for (k, what) in ["<slot", ":record", ":list", ":bool", " class=\"", "<slot name"].iter().enumerate() {
            kinds[k] += src.matches(what).count();
        }

        if let Err(e) = check(&kids, &states, seed) {
            eprintln!("RF_SEED={seed} fails:\n{e}\n");
            failed += 1;
        }
    }
    assert_eq!(failed, 0, "cases failed");
    eprintln!("{used} components; slots, rows as props, lists, conditions, classes, named slots: {kinds:?}");
    assert!((used > 0 && kinds.iter().all(|&k| k > 0)) || rf_util::env::number::<u64>("RF_SEED").is_some() || rf_util::env::number::<u64>("RF_CASES").is_some(), "the cases do not use every part: {used} components, {kinds:?}");
}

/// The page `src` (components and a body that uses them) with the state
/// `st` gives the boxes and styles of the written-out body `written`.
fn same_page(defs: &str, body: &str, st: &State, written: &str) -> Ui {
    let src = page(body).replacen("<body", &format!("{defs}<body"), 1);
    let mut a = build(&src, Some(st)).unwrap();
    let b = build(&page(written), None).unwrap();
    if let Some(d) = differ(&a, &b) {
        panic!("{src}\n{d}");
    }
    assert_eq!(a.take_warnings(), Vec::<String>::new(), "{src}");
    a
}

/// The avatar of the port (litty-native-app, `ui/screens/leaders.rfml`):
/// one definition, used with other sizes, gives the markup the port
/// writes out 44 times. The page's CSS reaches inside (`.lb-face
/// .avatar`), and the avatar is the first child of its holder.
#[test]
fn the_avatar_of_the_port_is_the_markup_written_out() {
    let css = "<style>.lb-face .avatar { position: relative; border-radius: 50% } .lb-face > :first-child { margin-left: 3px }
        .avatar-inner { position: absolute; inset: 2.5px; display: flex; align-items: center; justify-content: center }
        .avatar-ring { position: absolute; inset: 0; border: 2px solid } .avatar-inner + .avatar-ring { opacity: 0.5 }
        .lb-face:has(.avatar-initials) { padding: 1px }</style>";
    let def = r#"<component name="avatar" props="src='' initial='' size:int=40 ring:color=transparent">
      <div class="avatar" style={"width: " + size + "px; height: " + size + "px; overflow: visible"}>
        <show when={src != ""}><img alt="" src={src} style="position: absolute; left: 2px; top: 2px; width: calc(100% - 4px); height: calc(100% - 4px); object-fit: cover; z-index: 1"></show>
        <show when={src == ""}><div class="avatar-inner" style={"font-size: " + size / 2 + "px; z-index: 1"}><span class="avatar-initials" style={"font-size: " + round(size * 0.42) + "px"}>{initial}</span></div></show>
        <div class="avatar-ring" style={"border-color: " + ring + "; z-index: 2"}></div>
      </div>
    </component>"#;
    let written = |size: u32, inner: u32, text: u32, initial: &str, class: &str| {
        format!(
            r#"<div class="avatar{class}" style="width: {size}px; height: {size}px; overflow: visible"><div class="avatar-inner" style="font-size: {inner}px; z-index: 1"><span class="avatar-initials" style="font-size: {text}px">{initial}</span></div><div class="avatar-ring" style="border-color: transparent; z-index: 2"></div></div>"#
        )
    };
    let st = state(&[], &[], &[&["A", "B", "C"]]);
    // in the rows of a list, with the row's field; and alone, with constants
    let body = format!(
        r#"{css}<div class="lb"><repeat each={{l0}}><span class="lb-face"><avatar initial={{item.t}} size={{40}}/></span></repeat></div>
        <span class="lb-face lb-face--pod"><avatar class=" avatar--me" initial="Z" size="48"/></span><span class="lb-face"><avatar initial="Q" size={{34}}/></span>"#
    );
    let rows: String = ["A", "B", "C"].iter().map(|i| format!(r#"<span class="lb-face">{}</span>"#, written(40, 20, 17, i, ""))).collect();
    let flat = format!(
        r#"{css}<div class="lb">{rows}</div>
        <span class="lb-face lb-face--pod">{}</span><span class="lb-face">{}</span>"#,
        written(48, 24, 20, "Z", " avatar--me"),
        written(34, 17, 14, "Q", "")
    );
    let mut ui = same_page(def, &body, &st, &flat);
    // the constants are folded: only the three initials of the rows are bound
    assert_eq!(ui.binding_count(), 3, "a constant prop makes no binding");
    // a row changes: the avatar follows
    let st2 = state(&[], &[], &[&["A", "X", "C"]]);
    apply(&mut ui, &st2);
    ui.update(super::template_equivalence_tests::W, super::template_equivalence_tests::H);
    let again = build(&page(&flat.replace(">B<", ">X<")), None).unwrap();
    assert_eq!(differ(&ui, &again), None);
}

/// The spine of the shelf of the port (`ui/screens/play.rfml`, lines 65
/// and 66): two lines that differ in one letter are one component, used
/// twice in each row with the row as a prop and the row's action.
#[test]
fn the_shelf_spine_of_the_port_is_the_markup_written_out() {
    let def = r#"<component name="shelf-spine" props="book:record side:enum(l|r)" actions="go">
      <span class={"eshelf-spine eshelf-spine--" + side} on-click="@go"><span class="eshelf-spine-in"><span class="eshelf-spine-name" style={"font-size: " + book.size}>{book.t}</span><show when={book.on}><span class="eshelf-spine-tag">{book.t}</span></show></span></span>
    </component>"#;
    let css = "<style>.eshelf-book > .eshelf-spine { display: inline-block; padding: 2px } .eshelf-spine--l + .eshelf-spine--r { margin-left: 4px } .eshelf-spine-name ~ .eshelf-spine-tag { font-weight: bold }</style>";
    let body = format!(r#"{css}<repeat each={{l0}}><div class="eshelf-book"><shelf-spine book={{item}} side="l" on-go={{"play.go:" + item.t}}/><shelf-spine book={{item}} side="r" on-go={{"play.go:" + item.t}}/></div></repeat>"#);
    let spine = |side: &str, t: &str| {
        format!(
            r#"<span class="eshelf-spine eshelf-spine--{side}"><span class="eshelf-spine-in"><span class="eshelf-spine-name" style="font-size: 12px">{t}</span><span class="eshelf-spine-tag">{t}</span></span></span>"#
        )
    };
    let flat: String = ["x", "y"].iter().map(|t| format!(r#"<div class="eshelf-book">{}{}</div>"#, spine("l", t), spine("r", t))).collect();
    let mut st = state(&[], &[], &[&["x", "y"]]);
    let src = page(&body).replacen("<body", &format!("{def}<body"), 1);
    let mut ui = new_ui();
    apply(&mut ui, &st);
    for k in ["0", "1"] {
        ui.set_data(&format!("l0.{k}.size"), "12px");
    }
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 3000.0);
    let fresh = build(&page(&format!("{css}{flat}")), None).unwrap();
    assert_eq!(differ(&ui, &fresh), None, "{src}");
    // the class of each spine is a constant; the action is the caller's, with the row
    let spines = ui.select(".eshelf-spine--r").unwrap();
    assert_eq!(spines.len(), 2);
    assert_eq!(ui.get(spines[1], "on-click").unwrap().as_str(), Some("play.go:y"));
    st.lists[0][1].on = false;
    apply(&mut ui, &st);
    ui.update(300.0, 3000.0);
    assert_eq!(ui.select(".eshelf-spine-tag").unwrap().len(), 2, "one tag of each spine of the first row");
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
}

/// Small pages, one rule each.
#[test]
fn rules_of_components_with_no_node() {
    let none = state(&[], &[], &[]);
    // no node of its own: its roots are children of the place of the use
    same_page(r#"<component name="pair"><b class="e">a </b><i class="e">b </i></component>"#, r#"<div class="e"><pair/></div>"#, &none, r#"<div class="e"><b class="e">a </b><i class="e">b </i></div>"#);
    // class and style go to the root; the caller's style comes last
    same_page(
        r#"<component name="chip" props="label"><span class="e ib" style="padding: 1px">{label} </span></component>"#,
        r#"<p><chip class="k" style="padding: 3px" label="one"/></p>"#,
        &none,
        r#"<p><span class="e ib k" style="padding: 1px; padding: 3px">one </span></p>"#,
    );
    // several roots: the one marked `root` takes them
    same_page(
        r#"<component name="two"><b class="e">a </b><i class="e" root>b </i></component>"#,
        r#"<p><two class="k"/></p>"#,
        &none,
        r#"<p><b class="e">a </b><i class="e k">b </i></p>"#,
    );
    // the default slot, a named slot, the fallback of an empty slot, and {slots.x}
    let card = r#"<component name="card"><div class="e"><show when={slots.head}><p class="e k"><slot name="head"/></p></show><slot><b class="e">none </b></slot></div></component>"#;
    same_page(card, r#"<card><i class="e">body </i><b class="e" slot="head">head </b></card>"#, &none, r#"<div class="e"><p class="e k"><b class="e">head </b></p><i class="e">body </i></div>"#);
    same_page(card, r#"<card></card>"#, &none, r#"<div class="e"><b class="e">none </b></div>"#);
    // the content of a slot reads the caller's row, also in a repeat of the component
    same_page(
        r#"<component name="twice" props="n:list"><repeat each={n}><div class="e"><b class="e">{item.t}</b><slot/></div></repeat></component>"#,
        r#"<repeat each={l0}><twice n={l1}><i class="e">{item.t}</i></twice></repeat>"#,
        &state(&[], &[], &[&["x ", "y "], &["1 ", "2 "]]),
        r#"<div class="e"><b class="e">1 </b><i class="e">x </i></div><div class="e"><b class="e">2 </b><i class="e">x </i></div><div class="e"><b class="e">1 </b><i class="e">y </i></div><div class="e"><b class="e">2 </b><i class="e">y </i></div>"#,
    );
    // a prop that is an expression of the caller's row, read in a repeat of the component
    same_page(
        r#"<component name="tag" props="n:list word"><repeat each={n}><b class="e">{word}{item.t}</b></repeat></component>"#,
        r#"<repeat each={l0}><p class="e"><tag n={l1} word={item.t + "-"}/></p></repeat>"#,
        &state(&[], &[], &[&["x", "y"], &["1 ", "2 "]]),
        r#"<p class="e"><b class="e">x-1 </b><b class="e">x-2 </b></p><p class="e"><b class="e">y-1 </b><b class="e">y-2 </b></p>"#,
    );
    // a component in a component, with an action passed on
    let ui = same_page(
        r#"<component name="inner" props="t" actions="tap"><b class="e" on-click="@tap">{t} </b></component>
           <component name="outer" props="t" actions="pick"><p class="e"><inner t={t} on-tap="@pick"/></p></component>"#,
        r#"<outer t="go" on-pick="page.pick:1"/>"#,
        &none,
        r#"<p class="e"><b class="e">go </b></p>"#,
    );
    let b = ui.select("b").unwrap()[0];
    assert_eq!(ui.get(b, "on-click").unwrap().as_str(), Some("page.pick:1"));
}

/// A component uses itself inside a `<repeat>`: a tree of rows.
#[test]
fn a_component_uses_itself() {
    let def = r#"<component name="branch" props="node:record"><div class="e"><b class="e">{node.t} </b><repeat each={node.kids}><branch node={item}/></repeat></div></component>"#;
    let src = page(r#"<repeat each={tree}><branch node={item}/></repeat>"#).replacen("<body", &format!("{def}<body"), 1);
    let mut ui = new_ui();
    ui.set_list("tree", vec![Row::new("a").with("t", "a"), Row::new("b").with("t", "b")]);
    ui.set_list("tree.a.kids", vec![Row::new("a1").with("t", "a1"), Row::new("a2").with("t", "a2")]);
    ui.set_list("tree.a.kids.a2.kids", vec![Row::new("x").with("t", "deep")]);
    let root = ui.load_markup(&src).unwrap();
    ui.set_root(root).unwrap();
    ui.update(300.0, 3000.0);
    let d = |t: &str, kids: &str| format!(r#"<div class="e"><b class="e">{t} </b>{kids}</div>"#);
    let flat = format!("{}{}", d("a", &format!("{}{}", d("a1", ""), d("a2", &d("deep", "")))), d("b", ""));
    let fresh = build(&page(&flat), None).unwrap();
    assert_eq!(differ(&ui, &fresh), None);
    assert_eq!(ui.take_warnings(), Vec::<String>::new());
}

/// `same` of the other file still holds for a page with no component
/// (the writer with components off is the plain twin).
#[test]
fn a_page_with_no_component_is_not_changed() {
    same("<div class=\"e\"><repeat each={l0}><i class=\"e\">{item.t}</i></repeat></div>", &state(&[], &[], &[&["x ", "y "]]), "<div class=\"e\"><i class=\"e\">x </i><i class=\"e\">y </i></div>");
}
