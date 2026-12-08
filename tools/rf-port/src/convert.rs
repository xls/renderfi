//! From a captured DOM (and the JSX source, when it is given) to RFML of the
//! HTML preset.
//!
//! The capture gives the structure, the class names and the attributes as
//! the browser rendered them: the output keeps them, so the web's CSS
//! applies with no change. The source gives what a capture cannot show:
//! which text is a value (`{task.title}`), which elements are the rows of a
//! list (`<repeat>`), which are there on a condition (`<show>`), and the
//! handlers (`on-click`). Each element of the capture is matched with the
//! JSX element that made it, by its tag and its classes. What cannot be
//! mapped is kept as it was captured and written to the report.

use crate::html::{self, Element, Node};
use crate::jsx::{JAttr, JElem, JExpr, JNode, Source};
use std::collections::HashMap;
use std::fmt::Write as _;
use std::rc::Rc;

/// A note of the report: what the converter did not map, or a guess it made.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub kind: &'static str,
    pub text: String,
}

#[derive(Default)]
pub struct Options {
    pub sources: Vec<Source>,
    /// The computed `display` of each element of the capture, in document
    /// order (from the capture's box file). It tells where white space
    /// between elements does not matter, so the output can be indented.
    pub displays: Option<Vec<String>>,
    /// Write the output as a `<component>` of this name, with the props of
    /// the function whose JSX matched the root.
    pub component: Option<String>,
}

pub struct Output {
    pub rfml: String,
    pub notes: Vec<Note>,
}

/// A node of the output.
#[derive(Clone, Debug)]
enum Out {
    Elem { tag: String, attrs: Vec<(String, Val)>, children: Vec<Out>, display: Option<String> },
    /// Plain text, not escaped yet.
    Text(String),
    /// Text with bindings, already written as RFML (`{a} of {b}`).
    Template(String),
    Repeat { each: String, children: Vec<Out> },
    Show { when: String, children: Vec<Out> },
    Comment(String),
}

#[derive(Clone, Debug)]
enum Val {
    Str(String),
    Expr(String),
    Bool,
}

/// What a name of the JSX stands for in the output.
#[derive(Clone)]
enum Bound {
    /// An expression of the output (`item`, `item.title`, `"Hi"`).
    Expr(String),
    /// Nodes that the caller passed (`icon={<Gear/>}`, `children`): the
    /// capture's nodes are kept.
    Nodes,
    /// An action of a component (`onToggle` is `@toggle`).
    Action(String),
    /// JSX that the caller gave (`children`, `icon={<Gear/>}`), with the
    /// names of the caller: it is matched with the capture where the
    /// component puts it.
    Jsx(Vec<JNode>, Rc<Ctx>),
}

#[derive(Clone, Default)]
struct Ctx {
    names: HashMap<String, Bound>,
    /// The source the JSX at hand comes from.
    source: usize,
    /// The function the JSX at hand is in.
    owner: Option<String>,
    depth: usize,
}

pub fn convert(nodes: &[Node], opts: &Options) -> Output {
    let mut starts = Vec::new();
    for (si, s) in opts.sources.iter().enumerate() {
        for (ri, r) in s.roots.iter().enumerate() {
            if r.var.is_none() {
                let mut found = Vec::new();
                elems_of(&r.node, &mut found);
                starts.extend(found.into_iter().map(|n| (si, ri, n)));
            }
        }
    }
    let mut c = Conv { opts, starts, notes: Vec::new(), todo: 0, wrapped: None, missing: Vec::new() };
    let mut outs = c.walk(nodes);
    if !c.missing.is_empty() {
        let names: Vec<String> = c.missing.iter().map(|m| format!("<{m}>")).collect();
        c.note("component", format!("not in the given sources, so their nodes are kept as captured: {} (give their files with --source to map them; icons can stay as they are)", names.join(" ")));
    }
    let notes_before = c.notes.len();
    if opts.sources.is_empty() {
        for o in &outs {
            c.likely_lists(o, &mut Vec::new());
        }
    }
    // the guesses of lists are worth less than the rest: they go last
    let guesses: Vec<Note> = c.notes.drain(notes_before..).collect();
    c.notes.extend(guesses);
    let bindings = outs.iter().any(has_template);
    let mut rfml = String::new();
    rfml.push_str(if bindings { "<link rel=\"preset\" href=\"html\" bindings>\n" } else { "<link rel=\"preset\" href=\"html\">\n" });
    if let Some(name) = &opts.component {
        let (props, actions) = c.wrapped.clone().unwrap_or_default();
        let _ = write!(rfml, "<component name=\"{name}\"");
        if !props.is_empty() {
            let _ = write!(rfml, " props=\"{}\"", props.join(" "));
        }
        if !actions.is_empty() {
            let _ = write!(rfml, " actions=\"{}\"", actions.join(" "));
        }
        rfml.push_str(">\n");
        let wrapped = std::mem::take(&mut outs);
        write_nodes(&wrapped, 1, true, None, &mut rfml, bindings);
        rfml.push_str("\n</component>\n");
    } else {
        write_nodes(&outs, 0, true, None, &mut rfml, bindings);
        rfml.push('\n');
    }
    Output { rfml, notes: c.notes }
}

struct Conv<'a> {
    opts: &'a Options,
    /// Where a capture can start: every JSX tree of the sources (not the
    /// ones kept in a name) and every element in them, outer ones first.
    starts: Vec<(usize, usize, JNode)>,
    notes: Vec<Note>,
    todo: usize,
    /// The props and actions of the component the output is (`--component`).
    wrapped: Option<(Vec<String>, Vec<String>)>,
    /// Components that are not in the sources: their captured nodes are kept.
    missing: Vec<String>,
}

/// The points of an element that lines up, in [`Conv::score`].
const ELEMENT: usize = 4;

/// Element names whose boxes are blocks by default.
const BLOCK_TAGS: [&str; 30] = [
    "div", "section", "article", "aside", "header", "footer", "main", "nav", "form", "ul", "ol", "li", "p", "h1", "h2", "h3", "h4", "h5", "h6", "figure", "figcaption", "dialog", "details", "summary", "fieldset", "blockquote", "pre", "hr", "table", "dl",
];

impl Conv<'_> {
    fn note(&mut self, kind: &'static str, text: String) {
        let n = Note { kind, text };
        if !self.notes.contains(&n) {
            self.notes.push(n);
        }
    }

    fn display(&self, e: &Element) -> Option<String> {
        self.opts.displays.as_ref().and_then(|d| d.get(e.index)).filter(|d| !d.is_empty()).cloned()
    }

    // ---- the capture alone ---------------------------------------------------------

    /// The nodes of the capture, each element matched with the JSX that
    /// made it when a source has it.
    fn walk(&mut self, nodes: &[Node]) -> Vec<Out> {
        let mut out = Vec::new();
        for n in nodes {
            match n {
                Node::Element(e) => {
                    if let Some((src, root, node)) = self.best_root(e) {
                        let ctx = self.root_ctx(src, root);
                        let owner = self.opts.sources[src].roots[root].owner.clone();
                        let line = match &node {
                            JNode::Elem(j) => j.line,
                            _ => self.opts.sources[src].roots[root].line,
                        };
                        let path = self.opts.sources[src].path.clone();
                        self.note("matched", format!("<{}> is the JSX of {} ({path}:{line})", e.signature(), owner.as_deref().unwrap_or("the file")));
                        out.extend(self.match_node(&node, e, &ctx));
                    } else {
                        out.push(Out::Elem { tag: e.tag.clone(), attrs: static_attrs(e), children: self.walk(&e.children), display: self.display(e) });
                    }
                }
                Node::Text(t) => out.push(Out::Text(t.clone())),
                Node::Comment(_) => {}
            }
        }
        out
    }

    /// The JSX that made `e`: of all the JSX trees of the sources and the
    /// elements in them, the one whose elements match the most elements of
    /// the capture (at least two, or all of it). A capture can start inside
    /// a component that is not in the sources (`<FadeIn><div class="page">`).
    fn best_root(&self, e: &Element) -> Option<(usize, usize, JNode)> {
        let mut best: Option<(usize, usize, JNode, usize)> = None;
        for &(si, ri, ref node) in &self.starts {
            let r = &self.opts.sources[si].roots[ri];
            let ctx = Ctx { source: si, owner: r.owner.clone(), ..Ctx::default() };
            let Some(j) = self.first_elem(node, &ctx) else { continue };
            if !self.compatible(&j, e, &ctx) {
                continue;
            }
            let score = self.score(&j, e, &ctx, 0);
            let size = count_elems(node);
            if (score >= 2 * ELEMENT || score >= size * ELEMENT) && best.as_ref().is_none_or(|b| score > b.3) {
                best = Some((si, ri, node.clone(), score));
            }
        }
        best.map(|(s, r, n, _)| (s, r, n))
    }

    /// The names of a root's function: its props stay names of the output.
    fn root_ctx(&mut self, src: usize, root: usize) -> Ctx {
        let r = &self.opts.sources[src].roots[root];
        let mut ctx = Ctx { source: src, owner: r.owner.clone(), ..Ctx::default() };
        let Some(func) = r.owner.as_ref().and_then(|o| self.opts.sources[src].func(o)) else { return ctx };
        let mut props = Vec::new();
        let mut actions = Vec::new();
        for p in &func.params {
            if let Some(action) = handler_prop(p) {
                ctx.names.insert(p.clone(), Bound::Action(action.clone()));
                actions.push(action);
            } else if p == "children" {
                ctx.names.insert(p.clone(), Bound::Nodes);
            } else {
                let name = if func.destructured { p.clone() } else { String::new() };
                if !name.is_empty() {
                    props.push(name);
                }
            }
        }
        if !func.destructured && let Some(p) = func.params.first() {
            // props.title is the prop `title`
            ctx.names.insert(format!("{p}.*"), Bound::Expr(String::new()));
        }
        if self.opts.component.is_some() && self.wrapped.is_none() {
            self.wrapped = Some((props.clone(), actions.clone()));
        }
        if !props.is_empty() || !actions.is_empty() {
            self.note("props", format!("{}: props {} {}", func.name, if props.is_empty() { "(none)".into() } else { props.join(" ") }, if actions.is_empty() { String::new() } else { format!("and actions {}", actions.join(" ")) }));
        }
        ctx
    }

    // ---- matching ----------------------------------------------------------------

    /// The elements a JSX node can make first: both branches of a choice.
    fn first_elems(&self, n: &JNode, ctx: &Ctx) -> Vec<JElem> {
        match n {
            JNode::Expr(JExpr::Cond { then, otherwise, .. }) => {
                let mut v = self.first_elems(then, ctx);
                if let Some(o) = otherwise {
                    v.extend(self.first_elems(o, ctx));
                }
                v
            }
            JNode::Elem(e) if !self.is_tag(e, ctx) && ctx.depth <= 8 => {
                let mut v = Vec::new();
                for (si, root) in self.component_roots(&e.tag) {
                    let ctx2 = Ctx { source: si, owner: Some(e.tag.clone()), depth: ctx.depth + 1, ..Ctx::default() };
                    v.extend(self.first_elems(&root, &ctx2));
                }
                v
            }
            other => self.first_elem(other, ctx).into_iter().collect(),
        }
    }

    /// The first element a JSX node makes, with components and fragments
    /// looked through.
    fn first_elem(&self, n: &JNode, ctx: &Ctx) -> Option<JElem> {
        match n {
            JNode::Elem(e) if self.is_tag(e, ctx) => Some(e.clone()),
            JNode::Elem(e) => {
                if ctx.depth > 8 {
                    return None;
                }
                let (si, root) = self.component(&e.tag)?;
                let ctx2 = Ctx { source: si, owner: Some(e.tag.clone()), depth: ctx.depth + 1, ..Ctx::default() };
                self.first_elem(&root, &ctx2)
            }
            JNode::Fragment(kids) => kids.iter().find_map(|k| self.first_elem(k, ctx)),
            JNode::Expr(JExpr::Cond { then, otherwise, .. }) => self.first_elem(then, ctx).or_else(|| otherwise.as_ref().and_then(|o| self.first_elem(o, ctx))),
            JNode::Expr(JExpr::Map { body, .. }) => self.first_elem(body, ctx),
            _ => None,
        }
    }

    /// Is the JSX element's tag an element of HTML (or a name that holds one: `const Tag = x ? "a" : "b"`)?
    fn is_tag(&self, e: &JElem, ctx: &Ctx) -> bool {
        e.is_html() || !self.tag_var(&e.tag, ctx).is_empty()
    }

    /// The tags that a capitalized name holds: `const Tag = onClick ? "button" : "div"`.
    fn tag_var(&self, name: &str, ctx: &Ctx) -> Vec<String> {
        let Some(values) = self.opts.sources[ctx.source].consts.get(name) else { return Vec::new() };
        let mut tags = Vec::new();
        for (_, v) in values {
            for lit in string_literals(v) {
                if !lit.is_empty() && lit.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()) {
                    tags.push(lit);
                }
            }
        }
        tags
    }

    /// The JSX of a component by its name, in any source: its first `return`.
    fn component(&self, name: &str) -> Option<(usize, JNode)> {
        for (si, s) in self.opts.sources.iter().enumerate() {
            if let Some(r) = s.component_roots(name).first() {
                return Some((si, r.node.clone()));
            }
        }
        None
    }

    /// Every `return` of a component, with its source.
    fn component_roots(&self, name: &str) -> Vec<(usize, JNode)> {
        for (si, s) in self.opts.sources.iter().enumerate() {
            let roots = s.component_roots(name);
            if !roots.is_empty() {
                return roots.into_iter().map(|r| (si, r.node.clone())).collect();
            }
        }
        Vec::new()
    }

    fn compatible(&self, j: &JElem, e: &Element, ctx: &Ctx) -> bool {
        let tag_ok = if j.is_html() { j.tag == e.tag } else { self.tag_var(&j.tag, ctx).contains(&e.tag) };
        if !tag_ok {
            return false;
        }
        let have = e.classes();
        match j.attr("className").or_else(|| j.attr("class")) {
            Some(JAttr::Str(s)) => {
                let want: Vec<&str> = s.split_whitespace().collect();
                want.iter().all(|w| have.contains(w))
            }
            Some(JAttr::Expr(code)) => {
                let tokens = self.class_tokens(code, ctx);
                tokens.is_empty() || have.is_empty() || have.iter().any(|h| tokens.iter().any(|t| t == h))
            }
            _ => have.is_empty() || j.attrs.iter().any(|(_, a)| matches!(a, JAttr::Spread(_))),
        }
    }

    /// The class names a `className` expression can give: its string
    /// literals, and those of the `const` it names.
    fn class_tokens(&self, code: &str, ctx: &Ctx) -> Vec<String> {
        let mut tokens: Vec<String> = string_literals(code).iter().flat_map(|s| s.split_whitespace().map(str::to_string).collect::<Vec<_>>()).collect();
        for word in idents(code) {
            if let Some(values) = self.opts.sources[ctx.source].consts.get(&word) {
                for (_, v) in values {
                    tokens.extend(string_literals(v).iter().flat_map(|s| s.split_whitespace().map(str::to_string).collect::<Vec<_>>()));
                }
            }
        }
        // a template literal: its fixed part (`row--${tone}` gives `row--`)
        tokens.retain(|t| !t.is_empty());
        tokens
    }

    /// How many elements of the JSX tree line up with the capture.
    /// `ELEMENT` points for each element that lines up, and a point for
    /// each class of the capture that the JSX names (up to 3 an element):
    /// of two `return`s of a component, the one that names the classes wins.
    fn score(&self, j: &JElem, e: &Element, ctx: &Ctx, depth: usize) -> usize {
        let mut n = ELEMENT + self.class_fit(j, e, ctx);
        if depth > 12 {
            return n;
        }
        let doms: Vec<&Element> = e.elements().collect();
        let mut at = 0;
        for item in self.items(&j.children, ctx) {
            let Item::Node(k, over) = item else { continue };
            let kctx = over.as_deref().unwrap_or(ctx);
            let options = self.first_elems(&k, kctx);
            // the next element of the capture that lines up, within a few
            let found = (at..doms.len().min(at + 4)).find_map(|i| options.iter().find(|kj| self.compatible(kj, doms[i], kctx)).map(|kj| (i, kj)));
            let Some((i, kj)) = found else { continue };
            n += self.score(kj, doms[i], kctx, depth + 1);
            at = i + 1;
            // a list: the rows after the first are the same element
            if matches!(k, JNode::Expr(JExpr::Map { .. })) {
                while at < doms.len() && self.compatible(kj, doms[at], kctx) {
                    at += 1;
                }
            }
        }
        n
    }

    /// How many classes of the captured element the JSX element names (up to 3).
    fn class_fit(&self, j: &JElem, e: &Element, ctx: &Ctx) -> usize {
        let tokens: Vec<String> = match j.attr("className").or_else(|| j.attr("class")) {
            Some(JAttr::Str(s)) => s.split_whitespace().map(str::to_string).collect(),
            Some(JAttr::Expr(code)) => self.class_tokens(code, ctx),
            _ => Vec::new(),
        };
        e.classes().iter().filter(|c| tokens.iter().any(|t| t == *c)).count().min(3)
    }

    /// The output of a JSX node that made the captured element `e`.
    fn match_node(&mut self, j: &JNode, e: &Element, ctx: &Ctx) -> Vec<Out> {
        let kids = [Node::Element(e.clone())];
        self.match_children(std::slice::from_ref(j), &kids, ctx)
    }

    /// The output of a JSX element `j` that made the captured element `e`.
    fn match_elem(&mut self, j: &JElem, e: &Element, ctx: &Ctx) -> Out {
        let mut attrs = static_attrs(e);
        for (name, a) in &j.attrs {
            match (name.as_str(), a) {
                ("key", JAttr::Expr(_) | JAttr::Str(_)) => {}
                ("ref", _) => {}
                ("dangerouslySetInnerHTML", _) => self.note("html", format!("<{}> sets its HTML from code: its captured content is kept", e.signature())),
                (_, JAttr::Spread(code)) => self.note("spread", format!("<{}> spreads {{...{code}}}: the attributes it gave are kept as captured", e.signature())),
                ("className" | "class", JAttr::Expr(code)) => {
                    let v = self.expr(code, ctx, &format!("the class of <{}>", e.signature()));
                    set(&mut attrs, "class", Val::Expr(v));
                }
                ("style", JAttr::Expr(code)) => {
                    if code.starts_with('{') && e.attr("style").is_some() {
                        self.note("style", format!("<{}> computes its style in code (style={{{code}}}): the captured value is kept", e.signature()));
                    } else if !code.starts_with('{') {
                        let v = self.expr(code, ctx, &format!("the style of <{}>", e.signature()));
                        set(&mut attrs, "style", Val::Expr(v));
                    }
                }
                (n @ ("onChange" | "onInput"), JAttr::Expr(code)) if matches!(e.tag.as_str(), "input" | "textarea" | "select") && (j.attr("value").is_some() || j.attr("checked").is_some()) => {
                    if code.contains(".target.value") || code.contains(".target.checked") {
                        self.note("handler", format!("<{}> {n}={{{}}} only wrote the value: the binding does that", e.signature(), short(code)));
                    } else {
                        self.note("handler", format!("<{}> {n}={{{}}} is left out: the binding writes the value; if the handler did more, watch the signal in code", e.signature(), short(code)));
                    }
                }
                (n, JAttr::Expr(code)) if is_handler(n) => {
                    let event = event_attr(n);
                    let action = self.action(code, ctx);
                    self.note("handler", format!("<{}> {event}=\"{action}\" was {n}={{{}}}", e.signature(), short(code)));
                    set(&mut attrs, &event, Val::Str(action));
                }
                ("value" | "checked", JAttr::Expr(code)) if matches!(e.tag.as_str(), "input" | "textarea" | "select") => {
                    let path = self.expr(code, ctx, &format!("the {name} of <{}>", e.signature()));
                    let target = if name == "checked" {
                        "checked"
                    } else if e.tag == "select" || matches!(e.attr("type"), Some("range" | "number" | "color" | "date" | "time")) {
                        "value"
                    } else {
                        "text"
                    };
                    if target == "text" {
                        attrs.retain(|(n, _)| n != "value");
                    }
                    let bound = if is_path(&path) && has_handler(j) { format!("bind {path}") } else { path };
                    set(&mut attrs, target, Val::Expr(bound));
                }
                (n, JAttr::Expr(code)) => {
                    let html_name = html_attr(n, j.is_html() && is_svg_tag(&e.tag));
                    let v = self.expr(code, ctx, &format!("{html_name} of <{}>", e.signature()));
                    set(&mut attrs, &html_name, Val::Expr(v));
                }
                _ => {}
            }
        }
        let children = if j.children.is_empty() { self.static_nodes(&e.children) } else { self.match_children(&j.children, &e.children, ctx) };
        Out::Elem { tag: e.tag.clone(), attrs, children, display: self.display(e) }
    }

    /// Lines up JSX children with the captured children.
    fn match_children(&mut self, jkids: &[JNode], dom: &[Node], ctx: &Ctx) -> Vec<Out> {
        let items = self.items(jkids, ctx);
        let dom: Vec<&Node> = dom.iter().filter(|n| !matches!(n, Node::Comment(_))).collect();
        let mut out = Vec::new();
        let mut d = 0;
        let mut i = 0;
        while i < items.len() {
            match &items[i] {
                Item::Text(_) | Item::Value(..) => {
                    let start = i;
                    while i < items.len() && matches!(items[i], Item::Text(_) | Item::Value(..)) {
                        i += 1;
                    }
                    // a value that holds nodes: the captured element is not text
                    let run = &items[start..i];
                    let dom_text_start = d;
                    while d < dom.len() && matches!(dom[d], Node::Text(_)) {
                        d += 1;
                    }
                    let captured: String = dom[dom_text_start..d].iter().map(|n| if let Node::Text(t) = n { t.as_str() } else { "" }).collect();
                    let values: Vec<&String> = run.iter().filter_map(|it| if let Item::Value(v, _) = it { Some(v) } else { None }).collect();
                    if values.is_empty() {
                        if !captured.is_empty() {
                            out.push(Out::Text(captured));
                        }
                        continue;
                    }
                    // a value where the capture has an element: it made nodes, not text
                    if captured.trim().is_empty() && d < dom.len() && run.len() == 1 {
                        let next = items.get(i).cloned();
                        let code = values[0].clone();
                        let kept = self.keep_until(&dom, &mut d, next.as_ref(), ctx);
                        if !kept.is_empty() {
                            self.note("slot", format!("{{{}}} made {} node(s): they are kept as captured", short(&code), kept.len()));
                            out.extend(kept);
                            continue;
                        }
                    }
                    let mut tpl = String::new();
                    let mut binds = 0;
                    for it in run {
                        match it {
                            Item::Text(t) => tpl.push_str(&html::escape_text(t, true)),
                            Item::Value(code, over) => {
                                let v = self.expr(code, over.as_deref().unwrap_or(ctx), "a text");
                                if let Some(c) = fold(&v) {
                                    tpl.push_str(&html::escape_text(&jsx_text_of(&c), true));
                                } else {
                                    binds += 1;
                                    let _ = write!(tpl, "{{{v}}}");
                                }
                            }
                            _ => {}
                        }
                    }
                    if binds == 0 {
                        out.push(Out::Text(html::decode(&tpl)));
                    } else {
                        out.push(Out::Template(tpl));
                    }
                }
                Item::Nodes(code) => {
                    let next = items.get(i + 1).cloned();
                    let kept = self.keep_until(&dom, &mut d, next.as_ref(), ctx);
                    if !kept.is_empty() {
                        self.note("slot", format!("{{{code}}} of {} is content the caller gives, and the use is not in the sources: {} node(s) kept as captured", ctx.owner.as_deref().unwrap_or("the root"), kept.len()));
                    }
                    out.extend(kept);
                    i += 1;
                }
                Item::Node(n, over) => {
                    let (n, over) = (n.clone(), over.clone());
                    i += 1;
                    out.extend(self.match_item(&n, &dom, &mut d, items.get(i), over.as_deref().unwrap_or(ctx)));
                }
            }
        }
        // what is left of the capture
        if d < dom.len() {
            let rest: Vec<Out> = dom[d..].iter().map(|n| self.static_node(n)).collect();
            let elems = dom[d..].iter().filter(|n| matches!(n, Node::Element(_))).count();
            if elems > 0 {
                self.note("extra", format!("{elems} captured element(s) after the JSX's last child are kept as captured"));
            }
            out.extend(rest);
        }
        out
    }

    /// One JSX child that makes elements: an element, a component, a list or a condition.
    fn match_item(&mut self, n: &JNode, dom: &[&Node], d: &mut usize, next: Option<&Item>, ctx: &Ctx) -> Vec<Out> {
        skip_space(dom, d);
        match n {
            JNode::Elem(j) if self.is_tag(j, ctx) => {
                if let Some(e) = self.find_ahead(j, dom, d, next, ctx) {
                    return vec![self.match_elem(j, e, ctx)];
                }
                self.note("source", format!("<{}> (line {}) is not in the capture: it is built from the source", j.tag, j.line));
                self.build_from_source(n, ctx)
            }
            JNode::Elem(j) => {
                // a component: its definition, else the captured nodes
                let roots = self.component_roots(&j.tag);
                if roots.is_empty() || ctx.depth > 8 {
                    let kept = self.keep_until(dom, d, next, ctx);
                    if !self.missing.contains(&j.tag) {
                        self.missing.push(j.tag.clone());
                    }
                    return kept;
                }
                let inner = self.component_ctx(j, ctx);
                // the `return` that lines up best with the capture
                let el = match dom.get(*d) {
                    Some(Node::Element(e)) => Some(e),
                    _ => None,
                };
                let mut best: Option<(usize, usize)> = None;
                for (k, (si, root)) in roots.iter().enumerate() {
                    let c2 = Ctx { source: *si, ..inner.clone() };
                    let Some(first) = self.first_elem(root, &c2) else { continue };
                    let Some(e) = el else { continue };
                    if self.compatible(&first, e, &c2) {
                        let s = self.score(&first, e, &c2, 0);
                        if best.is_none_or(|b| s > b.1) {
                            best = Some((k, s));
                        }
                    }
                }
                let Some((k, _)) = best else {
                    self.note("source", format!("<{}> (line {}) is not in the capture: it is built from its source", j.tag, j.line));
                    let (si, root) = roots[0].clone();
                    return self.build_from_source(&root, &Ctx { source: si, ..inner });
                };
                let (si, root) = roots[k].clone();
                let c2 = Ctx { source: si, ..inner };
                let Some(Node::Element(e)) = dom.get(*d) else { return Vec::new() };
                *d += 1;
                self.match_node(&root, e, &c2)
            }
            JNode::Fragment(kids) => {
                let mut out = Vec::new();
                for k in kids {
                    out.extend(self.match_item(k, dom, d, next, ctx));
                }
                out
            }
            JNode::Expr(JExpr::Map { list, item, fields, index, body }) => {
                let each = self.expr(list, ctx, "a list");
                let mut inner = ctx.clone();
                if let Some(item) = item {
                    inner.names.insert(item.clone(), Bound::Expr("item".into()));
                }
                for f in fields {
                    inner.names.insert(f.clone(), Bound::Expr(format!("item.{f}")));
                }
                if let Some(index) = index {
                    self.note("index", format!("the list {list} reads the row's index `{index}`: give each row a field with it"));
                    inner.names.insert(index.clone(), Bound::Expr("item.index".into()));
                }
                let key = match &**body {
                    JNode::Elem(e) => match e.attr("key") {
                        Some(JAttr::Expr(k)) => Some(k.clone()),
                        _ => None,
                    },
                    _ => None,
                };
                let first = self.first_elem(body, &inner);
                let mut rows = 0;
                let mut children = Vec::new();
                skip_space(dom, d);
                if let Some(first) = &first {
                    let start = *d;
                    while let Some(Node::Element(e)) = dom.get(*d) {
                        if !self.compatible(first, e, &inner) {
                            break;
                        }
                        rows += 1;
                        *d += 1;
                        skip_space(dom, d);
                    }
                    if rows > 0 {
                        let mut at = start;
                        skip_space(dom, &mut at);
                        children = self.match_item(body, dom, &mut at, None, &inner);
                    }
                }
                if rows == 0 {
                    children = self.build_from_source(body, &inner);
                }
                self.note(
                    "list",
                    format!("{list}.map(...) is <repeat each={{{each}}}>: {rows} row(s) in the capture{}", key.map(|k| format!(", React's key {{{k}}} is the row key")).unwrap_or_default()),
                );
                vec![Out::Repeat { each, children }]
            }
            JNode::Expr(JExpr::Cond { when, then, otherwise }) => {
                let w = self.expr(when, ctx, "a condition");
                if let Some(c) = fold(&w) {
                    // a prop given as a constant: one branch is there, always
                    return match (renderfi::expr::truthy(&c), otherwise) {
                        (true, _) => self.match_item(then, dom, d, next, ctx),
                        (false, Some(o)) => self.match_item(o, dom, d, next, ctx),
                        (false, None) => Vec::new(),
                    };
                }
                let w = boolean(&w);
                let not = negate(&w);
                skip_space(dom, d);
                let el = match dom.get(*d) {
                    Some(Node::Element(e)) => Some(e),
                    _ => None,
                };
                let fits = |c: &Self, n: &JNode| el.is_some_and(|e| c.first_elem(n, ctx).is_some_and(|f| c.compatible(&f, e, ctx)));
                let mut out = Vec::new();
                if fits(self, then) {
                    out.push(Out::Show { when: w.clone(), children: self.match_item(then, dom, d, next, ctx) });
                    if let Some(o) = otherwise {
                        out.push(Out::Show { when: not.clone(), children: self.build_from_source(o, ctx) });
                    }
                } else if otherwise.as_ref().is_some_and(|o| fits(self, o)) {
                    out.push(Out::Show { when: w.clone(), children: self.build_from_source(then, ctx) });
                    out.push(Out::Show { when: not.clone(), children: self.match_item(otherwise.as_ref().unwrap(), dom, d, next, ctx) });
                } else {
                    out.push(Out::Show { when: w.clone(), children: self.build_from_source(then, ctx) });
                    if let Some(o) = otherwise {
                        out.push(Out::Show { when: not.clone(), children: self.build_from_source(o, ctx) });
                    }
                }
                out.retain(|o| !matches!(o, Out::Show { children, .. } if children.is_empty()));
                if otherwise.is_some() {
                    self.note("condition", format!("{{{} ? ... : ...}} is <show when={{{w}}}> and <show when={{{not}}}>", short(when)));
                } else {
                    self.note("condition", format!("{{{} && ...}} is <show when={{{w}}}>", short(when)));
                }
                out
            }
            JNode::Expr(JExpr::Other { code, .. }) => {
                let kept = self.keep_until(dom, d, next, ctx);
                self.note("code", format!("{{{}}} is code with JSX that is not a list or a condition: {} node(s) kept as captured", short(code), kept.len()));
                kept
            }
            JNode::Expr(JExpr::Plain(_)) | JNode::Text(_) => Vec::new(),
        }
    }

    /// The captured element that `j` made: the one at the cursor, or one
    /// a few places ahead (what is between is kept as captured).
    fn find_ahead<'b>(&mut self, j: &JElem, dom: &[&'b Node], d: &mut usize, _next: Option<&Item>, ctx: &Ctx) -> Option<&'b Element> {
        let mut k = *d;
        let mut seen = 0;
        while k < dom.len() && seen < 4 {
            if let Node::Element(e) = dom[k] {
                if self.compatible(j, e, ctx) {
                    if k > *d {
                        let between: Vec<String> = dom[*d..k].iter().filter_map(|n| if let Node::Element(x) = n { Some(x.signature()) } else { None }).collect();
                        if !between.is_empty() {
                            self.note("extra", format!("before <{}>: {} is in the capture and not in the JSX: kept as captured", e.signature(), between.join(", ")));
                        }
                    }
                    *d = k + 1;
                    return Some(e);
                }
                seen += 1;
            }
            k += 1;
        }
        None
    }

    /// The captured nodes from the cursor up to the one that the next JSX
    /// item makes, as captured.
    fn keep_until(&mut self, dom: &[&Node], d: &mut usize, next: Option<&Item>, ctx: &Ctx) -> Vec<Out> {
        let next_elems = match next {
            Some(Item::Node(n, over)) => self.first_elems(n, over.as_deref().unwrap_or(ctx)),
            _ => Vec::new(),
        };
        let mut out = Vec::new();
        while let Some(n) = dom.get(*d) {
            if let Node::Element(e) = n
                && next_elems.iter().any(|j| self.compatible(j, e, ctx))
            {
                break;
            }
            if next.is_some_and(|it| matches!(it, Item::Text(_) | Item::Value(..))) && matches!(n, Node::Text(_)) {
                break;
            }
            out.push(self.static_node(n));
            *d += 1;
            // the next item makes no element we know: keep one node
            if next_elems.is_empty() && next.is_some() {
                break;
            }
        }
        out
    }

    /// The names inside a component, from the attributes of its use.
    fn component_ctx(&mut self, use_: &JElem, ctx: &Ctx) -> Ctx {
        let mut names = HashMap::new();
        let found = self.opts.sources.iter().enumerate().find_map(|(si, s)| s.func(&use_.tag).map(|f| (si, f.clone())));
        let Some((si, func)) = found else { return Ctx { depth: ctx.depth + 1, ..ctx.clone() } };
        let given = |n: &str| use_.attrs.iter().find(|(k, _)| k == n).map(|(_, a)| a.clone());
        let mut props: Vec<(String, Option<JAttr>)> = func.params.iter().map(|p| (p.clone(), given(p))).collect();
        if !func.destructured {
            // one props object: every attribute of the use is `props.<name>`
            let p = func.params.first().cloned().unwrap_or_else(|| "props".into());
            props = use_.attrs.iter().map(|(k, a)| (format!("{p}.{k}"), Some(a.clone()))).collect();
            props.push((format!("{p}.children"), None));
        }
        for (name, a) in props {
            let bound = match a {
                None if name.ends_with(".children") || name == "children" => {
                    if use_.children.is_empty() {
                        Bound::Expr("null".into())
                    } else {
                        Bound::Jsx(use_.children.clone(), Rc::new(ctx.clone()))
                    }
                }
                None => Bound::Expr("null".into()),
                Some(JAttr::Bool) => Bound::Expr("true".into()),
                Some(JAttr::Str(s)) => Bound::Expr(js_string(&s)),
                Some(JAttr::Spread(_)) => Bound::Expr("null".into()),
                Some(JAttr::Expr(code)) => {
                    let code = code.trim();
                    if let Some(node) = jsx_value(code) {
                        Bound::Jsx(vec![node], Rc::new(ctx.clone()))
                    } else if handler_prop(name.rsplit('.').next().unwrap_or(&name)).is_some() {
                        Bound::Action(self.action(code, ctx))
                    } else {
                        Bound::Expr(self.expr_quiet(code, ctx))
                    }
                }
            };
            names.insert(name, bound);
        }
        Ctx { names, source: si, owner: Some(use_.tag.clone()), depth: ctx.depth + 1 }
    }

    // ---- the source alone ----------------------------------------------------------

    /// A JSX node that the capture does not have (a branch that was false,
    /// a list that was empty), built from the source.
    fn build_from_source(&mut self, n: &JNode, ctx: &Ctx) -> Vec<Out> {
        match n {
            JNode::Text(t) => vec![Out::Text(t.clone())],
            JNode::Fragment(kids) => kids.iter().flat_map(|k| self.build_from_source(k, ctx)).collect(),
            JNode::Elem(j) if self.is_tag(j, ctx) => {
                let tag = if j.is_html() { j.tag.clone() } else { self.tag_var(&j.tag, ctx).into_iter().next().unwrap_or_else(|| "div".into()) };
                let mut attrs = Vec::new();
                for (name, a) in &j.attrs {
                    match (name.as_str(), a) {
                        ("key" | "ref", _) => {}
                        (_, JAttr::Spread(_)) => {}
                        ("className" | "class", JAttr::Str(s)) => set(&mut attrs, "class", Val::Str(s.clone())),
                        ("className" | "class", JAttr::Expr(code)) => {
                            let v = self.expr(code, ctx, &format!("the class of <{tag}>"));
                            set(&mut attrs, "class", Val::Expr(v));
                        }
                        ("style", JAttr::Expr(code)) => {
                            if let Some(css) = style_object(code) {
                                set(&mut attrs, "style", Val::Str(css));
                            } else {
                                self.note("style", format!("<{tag}> (line {}) computes its style in code: style={{{}}} is left out", j.line, short(code)));
                            }
                        }
                        (n, JAttr::Expr(code)) if is_handler(n) => {
                            let action = self.action(code, ctx);
                            set(&mut attrs, &event_attr(n), Val::Str(action));
                        }
                        (n, JAttr::Str(s)) => set(&mut attrs, &html_attr(n, is_svg_tag(&tag)), Val::Str(s.clone())),
                        (n, JAttr::Bool) => set(&mut attrs, &html_attr(n, is_svg_tag(&tag)), Val::Bool),
                        (n, JAttr::Expr(code)) => {
                            let v = self.expr(code, ctx, &format!("{n} of <{tag}>"));
                            set(&mut attrs, &html_attr(n, is_svg_tag(&tag)), Val::Expr(v));
                        }
                    }
                }
                let mut children = Vec::new();
                let items = self.items(&j.children, ctx);
                let mut i = 0;
                while i < items.len() {
                    match &items[i] {
                        Item::Text(_) | Item::Value(..) => {
                            let mut tpl = String::new();
                            let mut binds = 0;
                            while i < items.len() {
                                match &items[i] {
                                    Item::Text(t) => tpl.push_str(&html::escape_text(t, true)),
                                    Item::Value(code, over) => {
                                        let v = self.expr(code, over.as_deref().unwrap_or(ctx), "a text");
                                        if let Some(c) = fold(&v) {
                                            tpl.push_str(&html::escape_text(&jsx_text_of(&c), true));
                                        } else {
                                            binds += 1;
                                            let _ = write!(tpl, "{{{v}}}");
                                        }
                                    }
                                    _ => break,
                                }
                                i += 1;
                            }
                            children.push(if binds == 0 { Out::Text(html::decode(&tpl)) } else { Out::Template(tpl) });
                        }
                        Item::Nodes(code) => {
                            children.push(Out::Comment(format!(" {code}: content the caller gives ")));
                            self.note("slot", format!("{{{code}}} in <{tag}> (line {}) is content the caller gives: write it as a slot", j.line));
                            i += 1;
                        }
                        Item::Node(n, over) => {
                            let (n, over) = (n.clone(), over.clone());
                            children.extend(self.build_from_source(&n, over.as_deref().unwrap_or(ctx)));
                            i += 1;
                        }
                    }
                }
                vec![Out::Elem { tag, attrs, children, display: None }]
            }
            JNode::Elem(j) => {
                if let Some((si, root)) = self.component(&j.tag).filter(|_| ctx.depth <= 8) {
                    let inner = self.component_ctx(j, ctx);
                    return self.build_from_source(&root, &Ctx { source: si, ..inner });
                }
                self.note("component", format!("<{}> (line {}) is not in the given sources and not in the capture: left as a comment", j.tag, j.line));
                vec![Out::Comment(format!(" <{}> ", j.tag))]
            }
            JNode::Expr(JExpr::Map { list, item, fields, index, body }) => {
                let each = self.expr(list, ctx, "a list");
                let mut inner = ctx.clone();
                if let Some(item) = item {
                    inner.names.insert(item.clone(), Bound::Expr("item".into()));
                }
                for f in fields {
                    inner.names.insert(f.clone(), Bound::Expr(format!("item.{f}")));
                }
                if let Some(index) = index {
                    inner.names.insert(index.clone(), Bound::Expr("item.index".into()));
                }
                vec![Out::Repeat { each, children: self.build_from_source(body, &inner) }]
            }
            JNode::Expr(JExpr::Cond { when, then, otherwise }) => {
                let w = self.expr(when, ctx, "a condition");
                if let Some(c) = fold(&w) {
                    return match (renderfi::expr::truthy(&c), otherwise) {
                        (true, _) => self.build_from_source(then, ctx),
                        (false, Some(o)) => self.build_from_source(o, ctx),
                        (false, None) => Vec::new(),
                    };
                }
                let w = boolean(&w);
                let mut out = vec![Out::Show { when: w.clone(), children: self.build_from_source(then, ctx) }];
                if let Some(o) = otherwise {
                    let not = negate(&w);
                    out.push(Out::Show { when: not.clone(), children: self.build_from_source(o, ctx) });
                }
                out
            }
            JNode::Expr(JExpr::Plain(code)) => {
                let v = self.expr(code, ctx, "a text");
                vec![Out::Template(format!("{{{v}}}"))]
            }
            JNode::Expr(JExpr::Other { code, .. }) => {
                self.note("code", format!("{{{}}} is code with JSX that is not a list or a condition, and not in the capture: left as a comment", short(code)));
                vec![Out::Comment(format!(" {} ", short(code)))]
            }
        }
    }

    /// The children of JSX as a flat list: fragments opened, names of JSX
    /// (`const body = <>...</>`) put in, values that hold nodes marked.
    fn items(&self, kids: &[JNode], ctx: &Ctx) -> Vec<Item> {
        self.items_in(kids, ctx, None)
    }

    fn items_in(&self, kids: &[JNode], ctx: &Ctx, over: Option<Rc<Ctx>>) -> Vec<Item> {
        let mut out = Vec::new();
        for k in kids {
            match k {
                JNode::Fragment(f) => out.extend(self.items_in(f, ctx, over.clone())),
                JNode::Text(t) => out.push(Item::Text(t.clone())),
                JNode::Expr(JExpr::Plain(code)) => {
                    let name = code.trim();
                    if let Some(Bound::Jsx(nodes, caller)) = ctx.names.get(name) {
                        // the caller's JSX, matched with the caller's names
                        out.extend(self.items_in(nodes, caller, Some(caller.clone())));
                    } else if let Some(var) = self.jsx_var(name, ctx) {
                        out.extend(self.items_in(std::slice::from_ref(&var), ctx, over.clone()));
                    } else if is_path(name) && matches!(ctx.names.get(name), Some(Bound::Nodes)) || name == "children" || name.ends_with(".children") {
                        out.push(Item::Nodes(name.to_string()));
                    } else {
                        out.push(Item::Value(code.clone(), over.clone()));
                    }
                }
                other => out.push(Item::Node(other.clone(), over.clone())),
            }
        }
        out
    }

    /// `const name = <jsx>` in the source of the JSX at hand.
    fn jsx_var(&self, name: &str, ctx: &Ctx) -> Option<JNode> {
        if !is_ident(name) {
            return None;
        }
        let s = &self.opts.sources[ctx.source];
        s.roots.iter().filter(|r| r.var.as_deref() == Some(name)).find(|r| ctx.owner.is_none() || r.owner == ctx.owner).or_else(|| s.roots.iter().find(|r| r.var.as_deref() == Some(name))).map(|r| r.node.clone())
    }

    // ---- static copies -------------------------------------------------------------

    fn static_node(&self, n: &Node) -> Out {
        match n {
            Node::Element(e) => Out::Elem { tag: e.tag.clone(), attrs: static_attrs(e), children: self.static_nodes(&e.children), display: self.display(e) },
            Node::Text(t) => Out::Text(t.clone()),
            Node::Comment(c) => Out::Comment(c.clone()),
        }
    }

    fn static_nodes(&self, nodes: &[Node]) -> Vec<Out> {
        nodes.iter().filter(|n| !matches!(n, Node::Comment(_))).map(|n| self.static_node(n)).collect()
    }

    /// Notes for runs of elements that look like the rows of a list, in the
    /// parts of the output that were kept as captured.
    fn likely_lists(&mut self, o: &Out, path: &mut Vec<String>) {
        let Out::Elem { tag, attrs, children, .. } = o else {
            if let Out::Repeat { children, .. } | Out::Show { children, .. } = o {
                for c in children {
                    self.likely_lists(c, path);
                }
            }
            return;
        };
        let class = attrs.iter().find_map(|(n, v)| if let (true, Val::Str(s)) = (n == "class", v) { Some(s.clone()) } else { None });
        path.push(match &class {
            Some(c) if !c.trim().is_empty() => format!("{tag}.{}", c.split_whitespace().next().unwrap()),
            _ => tag.clone(),
        });
        let sig = |o: &Out| match o {
            Out::Elem { tag, attrs, .. } => Some(format!("{tag}{}", attrs.iter().find_map(|(n, v)| if let (true, Val::Str(s)) = (n == "class", v) { Some(format!(".{}", s.split_whitespace().collect::<Vec<_>>().join("."))) } else { None }).unwrap_or_default())),
            _ => None,
        };
        let elems: Vec<&Out> = children.iter().filter(|c| matches!(c, Out::Elem { .. })).collect();
        let mut i = 0;
        while i < elems.len() {
            let s = sig(elems[i]);
            let mut k = i + 1;
            while k < elems.len() && sig(elems[k]) == s {
                k += 1;
            }
            if k - i >= 3 {
                self.note("likely-list", format!("{}: {} <{}> in a row: rows of a list? (give the JSX source to make it a <repeat>)", path.join(" > "), k - i, s.unwrap_or_default()));
            }
            i = k;
        }
        for c in children {
            self.likely_lists(c, path);
        }
        path.pop();
    }

    // ---- expressions -----------------------------------------------------------------

    /// A JavaScript expression as an expression of renderfi: names
    /// replaced, `cx(...)` as a class list, `?.` as `.`, template literals
    /// as `+`. When renderfi cannot read it, a signal `todo_<n>` stands in
    /// its place and the report says what to compute.
    fn expr(&mut self, js: &str, ctx: &Ctx, place: &str) -> String {
        let (v, ok) = self.convert_expr(js, ctx);
        if ok {
            return v;
        }
        self.todo += 1;
        let name = format!("todo_{}", self.todo);
        let why = renderfi::expr::Expr::parse(&v, false).err().map(|e| e.message.split(';').next().unwrap_or("").to_string()).unwrap_or_default();
        self.note("expression", format!("{name} stands for `{}` in {place}: renderfi cannot read it ({why}); compute it in code into the signal {name}", short(js)));
        name
    }

    /// The same, with no note: a failed expression gives `null`.
    fn expr_quiet(&mut self, js: &str, ctx: &Ctx) -> String {
        let (v, ok) = self.convert_expr(js, ctx);
        if ok { v } else { "null".into() }
    }

    fn convert_expr(&self, js: &str, ctx: &Ctx) -> (String, bool) {
        let v = self.js_to_expr(js, ctx, 0).replace("?.", ".");
        let ok = renderfi::expr::Expr::parse(&v, false).is_ok();
        (v, ok)
    }

    /// `convert_expr` without the check; `depth` counts the constants put in.
    fn js_to_expr(&self, js: &str, ctx: &Ctx, depth: usize) -> String {
        let counted = count_filters(crate::jsx::unparen(js));
        let js = counted.as_str();
        // cx("a", on && "b", className): a class list
        if let Some(parts) = class_call(js) {
            let mut items = Vec::new();
            for p in parts {
                self.class_items(p, ctx, depth, &mut items);
            }
            return format!("[{}]", items.join(", "));
        }
        self.rewrite_at(js, ctx, depth)
    }

    /// An item of a class list. A constant that is a class list itself
    /// (`const cls = cx(...)` in `cx(cls, "go")`) gives its items.
    fn class_items(&self, p: &str, ctx: &Ctx, depth: usize, out: &mut Vec<String>) {
        let p = p.trim();
        if p.is_empty() {
            return;
        }
        if depth < 4
            && is_ident(p)
            && !ctx.names.contains_key(p)
            && let Some(v) = self.local_const(p, ctx)
            && let Some(inner) = class_call(crate::jsx::unparen(&v))
        {
            for q in inner {
                self.class_items(q, ctx, depth + 1, out);
            }
            return;
        }
        out.push(self.rewrite_at(p, ctx, depth));
    }

    /// The value of `const name = value` in the function at hand, when it
    /// is a value an expression can hold (not a function, a hook or JSX).
    fn local_const(&self, name: &str, ctx: &Ctx) -> Option<String> {
        let s = &self.opts.sources[ctx.source];
        let func = ctx.owner.as_deref().and_then(|o| s.func(o));
        let values = s.consts.get(name)?;
        let mut inside = values.iter().filter(|(at, _)| func.is_none_or(|f| f.start <= *at && *at < f.end));
        let (_, v) = inside.next()?;
        if inside.next().is_some() {
            return None;
        }
        let v = v.trim();
        let code = v.starts_with("use") || v.contains("=>") || v.contains("function") || v.contains("await ") || v.starts_with('<') || v.starts_with("(<") || v.starts_with('{') || v.starts_with('[') || v.starts_with("new ");
        (!code).then(|| v.to_string())
    }


    /// Names replaced as the context says, template literals as `+`.
    fn rewrite_at(&self, js: &str, ctx: &Ctx, depth: usize) -> String {
        let b = js.as_bytes();
        let mut out = String::new();
        let mut i = 0;
        let mut after_dot = false;
        while i < b.len() {
            let c = b[i];
            if c == b'"' || c == b'\'' {
                let start = i;
                i += 1;
                while i < b.len() && b[i] != c {
                    if b[i] == b'\\' {
                        i += 1;
                    }
                    i += 1;
                }
                i = (i + 1).min(b.len());
                out.push_str(&js[start..i]);
                after_dot = false;
                continue;
            }
            if c == b'`' {
                // `a ${x} b` is ("a " + x + " b")
                let mut parts: Vec<String> = Vec::new();
                let mut lit = String::new();
                i += 1;
                while i < b.len() && b[i] != b'`' {
                    if b[i] == b'$' && b.get(i + 1) == Some(&b'{') {
                        let mut depth = 1;
                        let start = i + 2;
                        let mut k = start;
                        while k < b.len() && depth > 0 {
                            match b[k] {
                                b'{' => depth += 1,
                                b'}' => depth -= 1,
                                _ => {}
                            }
                            k += 1;
                        }
                        if !lit.is_empty() {
                            parts.push(js_string(&std::mem::take(&mut lit)));
                        }
                        parts.push(format!("({})", self.rewrite_at(&js[start..k - 1], ctx, depth)));
                        i = k;
                        continue;
                    }
                    let ch = js[i..].chars().next().unwrap();
                    lit.push(ch);
                    i += ch.len_utf8();
                }
                i += 1;
                if !lit.is_empty() {
                    parts.push(js_string(&lit));
                }
                if parts.is_empty() {
                    parts.push("\"\"".into());
                }
                // a value first would add numbers: start with text
                if parts[0].starts_with('(') {
                    parts.insert(0, "\"\"".into());
                }
                let _ = write!(out, "({})", parts.join(" + "));
                after_dot = false;
                continue;
            }
            if c.is_ascii_alphabetic() || c == b'_' || c == b'$' {
                let start = i;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || b[i] == b'$') {
                    i += 1;
                }
                let word = &js[start..i];
                if after_dot {
                    out.push_str(word);
                    after_dot = false;
                    continue;
                }
                // props.title: the prop `title`
                if b.get(i) == Some(&b'.') {
                    let rest = &js[i + 1..];
                    let field: String = rest.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$').collect();
                    let key = format!("{word}.{field}");
                    if let Some(bound) = ctx.names.get(&key) {
                        out.push_str(&bound_text(bound));
                        i += 1 + field.len();
                        continue;
                    }
                    if ctx.names.contains_key(&format!("{word}.*")) {
                        out.push_str(&field);
                        i += 1 + field.len();
                        continue;
                    }
                }
                match ctx.names.get(word) {
                    Some(bound) => {
                        let t = bound_text(bound);
                        let simple = t.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.' || c == '@' || c == '"' || c == ' ') && !t.contains(' ') || t.starts_with('"');
                        if simple {
                            out.push_str(&t);
                        } else {
                            let _ = write!(out, "({t})");
                        }
                    }
                    None => {
                        // a constant of the function: its value, worked out when it can be
                        let call = js[i..].trim_start().starts_with('(');
                        match (depth < 4 && !call).then(|| self.local_const(word, ctx)).flatten() {
                            Some(v) => {
                                let e = self.js_to_expr(&v, ctx, depth + 1);
                                match fold(&e) {
                                    Some(renderfi::Value::String(t)) => out.push_str(&js_string(&t)),
                                    Some(c) => out.push_str(&renderfi::expr::text(&c)),
                                    None if is_path(&e) => out.push_str(&e),
                                    None => {
                                        let _ = write!(out, "({e})");
                                    }
                                }
                            }
                            None => out.push_str(word),
                        }
                    }
                }
                continue;
            }
            after_dot = c == b'.';
            out.push(c as char);
            i += 1;
            // a multi-byte character: copy it whole
            while i < b.len() && (b[i] & 0xC0) == 0x80 {
                out.push_str(&js[i..i + 1]);
                i += 1;
            }
        }
        out
    }

    /// The action name of a handler: the function it calls, or `@action`
    /// when it calls a handler prop of the component.
    fn action(&mut self, code: &str, ctx: &Ctx) -> String {
        let code = code.trim();
        // () => onToggle(task.id), e => { e.preventDefault(); add(); }, add, props.onClick
        let body = code.split_once("=>").map(|(_, b)| b.trim()).unwrap_or(code);
        let body = body.trim_start_matches('{').trim();
        let mut name = String::new();
        for stmt in body.split(';') {
            let s = stmt.trim();
            let call: String = s.chars().take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '.' || *c == '$').collect();
            if call.is_empty() || call.starts_with("e.") || call.starts_with("event.") || call == "e" || call == "if" || call == "return" {
                continue;
            }
            name = call;
            break;
        }
        if name.is_empty() {
            name = "todo-action".into();
        }
        let last = name.rsplit('.').next().unwrap_or(&name).to_string();
        if let Some(Bound::Action(a)) = ctx.names.get(&name).or_else(|| ctx.names.get(&last)) {
            return a.clone();
        }
        last
    }
}

/// A JSX child, flattened. The context, when there is one, is the
/// caller's: the JSX came from a use of the component (its children).
#[derive(Clone)]
enum Item {
    Text(String),
    /// A value that is text (code).
    Value(String, Option<Rc<Ctx>>),
    /// A value that holds nodes the caller gives, not in the sources.
    Nodes(String),
    /// JSX that makes elements.
    Node(JNode, Option<Rc<Ctx>>),
}

fn bound_text(b: &Bound) -> String {
    match b {
        Bound::Expr(e) => e.clone(),
        // the caller gave nodes: in a condition they are there
        Bound::Nodes | Bound::Jsx(..) => "true".into(),
        Bound::Action(a) => js_string(a),
    }
}

/// `list.filter((t) => t.done).length` is `count(list, "done")`, and
/// `list.filter((t) => !t.done).length` is `(len(list) - count(list, "done"))`:
/// the list functions of renderfi's expressions.
fn count_filters(js: &str) -> String {
    let mut out = js.to_string();
    let mut from = 0;
    while let Some(at) = out[from..].find(".filter(").map(|i| from + i) {
        from = at + 1;
        // the list: the path before `.filter(`
        let start = out[..at].rfind(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '$')).map(|i| i + 1).unwrap_or(0);
        let list = out[start..at].to_string();
        let open = at + ".filter".len();
        let Some(close) = crate::jsx::split_top(&out[open + 1..], b')').first().map(|a| open + 1 + a.len()) else { continue };
        if !out[close + 1..].starts_with(".length") || list.is_empty() {
            continue;
        }
        let arg = &out[open + 1..close];
        let Some((param, body)) = arg.split_once("=>") else { continue };
        let param = param.trim().trim_start_matches('(').trim_end_matches(')').trim();
        let body = body.trim();
        let (negated, body) = match body.strip_prefix('!') {
            Some(b) => (true, b.trim()),
            None => (false, body),
        };
        let Some(field) = body.strip_prefix(param).and_then(|r| r.strip_prefix('.')) else { continue };
        if param.is_empty() || !is_ident(field) {
            continue;
        }
        let with = if negated { format!("(len({list}) - count({list}, \"{field}\"))") } else { format!("count({list}, \"{field}\")") };
        out.replace_range(start..close + 1 + ".length".len(), &with);
        from = start + with.len();
    }
    out
}

/// The arguments of `cx(...)`, `clsx(...)`, `classNames(...)` or `cn(...)`.
fn class_call(js: &str) -> Option<Vec<&str>> {
    let f = ["cx(", "clsx(", "classNames(", "classnames(", "cn("].into_iter().find(|f| js.starts_with(*f))?;
    let inner = js.strip_suffix(')')?.get(f.len()..)?;
    // the call must be the whole of the code
    if crate::jsx::split_top(inner, b')').len() != 1 {
        return None;
    }
    Some(crate::jsx::split_top(inner, b',').into_iter().map(str::trim).filter(|p| !p.is_empty()).collect())
}

/// The value of an expression that reads no signal (`null`, `"You" && 1`,
/// `["row", null && "on"]`), worked out now.
fn fold(v: &str) -> Option<renderfi::Value> {
    struct NoSignals;
    impl renderfi::expr::Scope for NoSignals {
        fn get(&mut self, _: usize) -> renderfi::Value {
            renderfi::Value::Null
        }
        fn rows(&mut self, _: usize) -> Option<usize> {
            None
        }
        fn each(&mut self, _: usize, _: &str, _: &mut dyn FnMut(&renderfi::Value)) {}
    }
    let e = renderfi::expr::Expr::parse(v, false).ok()?;
    if !e.names.is_empty() {
        return None;
    }
    let (value, bad) = e.eval(&mut NoSignals);
    (!bad).then_some(value)
}

/// A constant as the text of a text node, as JSX writes it: `null`,
/// `true` and `false` are nothing.
fn jsx_text_of(v: &renderfi::Value) -> String {
    match v {
        renderfi::Value::Null | renderfi::Value::Bool(_) => String::new(),
        v => renderfi::expr::text(v),
    }
}

/// A condition as a bool: `<show when>` takes a bool, and JavaScript's
/// `x && <a/>` takes any value (`!!x` is its truth). Comparisons, `!` and
/// the list functions that give a bool stay as they are.
fn boolean(w: &str) -> String {
    let t = w.trim();
    let is_bool = t.starts_with('!')
        || ["==", "!=", "<", ">", "any(", "all(", "contains(", "true", "false"].iter().any(|op| t.contains(op))
        || t.contains("&&") && !t.contains("||");
    if is_bool {
        t.to_string()
    } else if is_path(t) {
        format!("!!{t}")
    } else {
        format!("!!({t})")
    }
}

/// The other branch's condition: `!!x` is `!x`, `!x` is `!!x`.
fn negate(w: &str) -> String {
    if let Some(rest) = w.strip_prefix("!!") {
        if is_path(rest) {
            return format!("!{rest}");
        }
        if let Some(inner) = rest.strip_prefix('(').and_then(|r| r.strip_suffix(')')) {
            return format!("!({inner})");
        }
    }
    if let Some(rest) = w.strip_prefix('!').filter(|r| is_path(r)) {
        return format!("!!{rest}");
    }
    if is_path(w) { format!("!{w}") } else { format!("!({w})") }
}

/// The JSX of a prop's value (`icon={<Gear/>}`, `right={on ? <A/> : null}`),
/// when the value has JSX in it.
fn jsx_value(code: &str) -> Option<JNode> {
    match crate::jsx::classify(code)? {
        JExpr::Plain(_) => None,
        JExpr::Other { parts, code } if parts.len() == 1 && crate::jsx::unparen(&code).starts_with('<') => parts.into_iter().next(),
        other => Some(JNode::Expr(other)),
    }
}

/// `onToggle` is the action `@toggle` of a component.
fn handler_prop(p: &str) -> Option<String> {
    let rest = p.strip_prefix("on")?;
    if !rest.starts_with(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    Some(format!("@{}", kebab(rest)))
}

/// `TaskItem` is `task-item`.
pub fn kebab(name: &str) -> String {
    let mut out = String::new();
    for (i, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if i > 0 {
                out.push('-');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn is_handler(name: &str) -> bool {
    name.len() > 2 && name.starts_with("on") && name[2..].starts_with(|c: char| c.is_ascii_uppercase())
}

/// `onClick` is `on-click`, `onDoubleClick` is `on-dblclick`.
fn event_attr(name: &str) -> String {
    let rest = &name[2..];
    let ev = match rest {
        "DoubleClick" => "dblclick".to_string(),
        r => r.to_ascii_lowercase(),
    };
    format!("on-{ev}")
}

fn has_handler(j: &JElem) -> bool {
    j.attrs.iter().any(|(n, _)| n == "onChange" || n == "onInput")
}

/// The name of an attribute in HTML for its name in React.
fn html_attr(name: &str, svg: bool) -> String {
    let known = [
        ("className", "class"),
        ("htmlFor", "for"),
        ("tabIndex", "tabindex"),
        ("readOnly", "readonly"),
        ("maxLength", "maxlength"),
        ("minLength", "minlength"),
        ("autoComplete", "autocomplete"),
        ("autoFocus", "autofocus"),
        ("autoCapitalize", "autocapitalize"),
        ("autoCorrect", "autocorrect"),
        ("spellCheck", "spellcheck"),
        ("inputMode", "inputmode"),
        ("enterKeyHint", "enterkeyhint"),
        ("colSpan", "colspan"),
        ("rowSpan", "rowspan"),
        ("srcSet", "srcset"),
        ("crossOrigin", "crossorigin"),
        ("referrerPolicy", "referrerpolicy"),
        ("playsInline", "playsinline"),
        ("defaultValue", "value"),
        ("defaultChecked", "checked"),
        ("contentEditable", "contenteditable"),
        ("dateTime", "datetime"),
        ("noValidate", "novalidate"),
        ("formNoValidate", "formnovalidate"),
    ];
    if let Some((_, h)) = known.iter().find(|(r, _)| *r == name) {
        return h.to_string();
    }
    // the SVG attributes that keep their capitals
    let svg_camel = ["viewBox", "preserveAspectRatio", "gradientUnits", "gradientTransform", "patternUnits", "stdDeviation", "textLength", "pathLength"];
    if svg_camel.contains(&name) {
        return name.to_string();
    }
    if svg && name.chars().any(|c| c.is_ascii_uppercase()) {
        return kebab(name);
    }
    if name.starts_with("aria") || name.starts_with("data") {
        return name.to_string();
    }
    if name.chars().any(|c| c.is_ascii_uppercase()) { kebab(name) } else { name.to_string() }
}

fn is_svg_tag(tag: &str) -> bool {
    matches!(tag, "svg" | "path" | "circle" | "rect" | "line" | "polyline" | "polygon" | "ellipse" | "g" | "defs" | "use" | "linearGradient" | "radialGradient" | "stop" | "clipPath" | "mask" | "text" | "tspan")
}

/// The attributes of a captured element as they are. A boolean attribute
/// that the browser wrote as `name=""` is written bare.
fn static_attrs(e: &Element) -> Vec<(String, Val)> {
    const BOOL: [&str; 16] = ["disabled", "hidden", "checked", "selected", "readonly", "required", "multiple", "autofocus", "open", "inert", "novalidate", "playsinline", "muted", "autoplay", "loop", "controls"];
    e.attrs
        .iter()
        .map(|(n, v)| {
            let val = if v.is_empty() && BOOL.contains(&n.as_str()) { Val::Bool } else { Val::Str(v.clone()) };
            (n.clone(), val)
        })
        .collect()
}

fn set(attrs: &mut Vec<(String, Val)>, name: &str, v: Val) {
    // an expression with no signal in it is a constant
    let v = match v {
        Val::Expr(e) if !e.starts_with("bind ") => match fold(&e) {
            Some(renderfi::Value::Null | renderfi::Value::Bool(false)) => {
                attrs.retain(|(n, _)| n != name);
                return;
            }
            Some(renderfi::Value::Bool(true)) => Val::Bool,
            Some(c) => Val::Str(renderfi::expr::text(&c)),
            None => Val::Expr(e),
        },
        v => v,
    };
    match attrs.iter_mut().find(|(n, _)| n == name) {
        Some(slot) => slot.1 = v,
        None => attrs.push((name.to_string(), v)),
    }
}

/// The string literals of some code, without their quotes.
fn string_literals(code: &str) -> Vec<String> {
    let b = code.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'"' || c == b'\'' || c == b'`' {
            let start = i + 1;
            i += 1;
            while i < b.len() && b[i] != c {
                if b[i] == b'\\' {
                    i += 1;
                }
                if c == b'`' && b[i] == b'$' {
                    break;
                }
                i += 1;
            }
            out.push(code[start..i.min(b.len())].to_string());
            // past the end of a template literal
            if c == b'`' {
                while i < b.len() && b[i] != b'`' {
                    i += 1;
                }
            }
        }
        i += 1;
    }
    out
}

/// The names in some code (not after a dot, not in strings).
fn idents(code: &str) -> Vec<String> {
    let mut out = Vec::new();
    let b = code.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == b'"' || c == b'\'' {
            i += 1;
            while i < b.len() && b[i] != c {
                i += 1;
            }
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == b'_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            if start == 0 || b[start - 1] != b'.' {
                out.push(code[start..i].to_string());
            }
            continue;
        }
        i += 1;
    }
    out
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '$') && !s.starts_with(|c: char| c.is_ascii_digit())
}

/// A path of signals: `a`, `item.title`.
fn is_path(s: &str) -> bool {
    !s.is_empty() && s.split('.').all(is_ident)
}

/// A JavaScript string literal of `s`.
fn js_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `"text"` (a string literal and nothing else) is `text`.
fn literal_string(v: &str) -> Option<String> {
    let v = v.trim();
    let q = v.chars().next()?;
    if (q == '"' || q == '\'') && v.len() >= 2 && v.ends_with(q) && !v[1..v.len() - 1].contains(q) {
        return Some(v[1..v.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\"));
    }
    None
}

/// `{ width: 34, marginTop: "4px" }` as CSS text, when every value is a constant.
fn style_object(code: &str) -> Option<String> {
    let inner = code.trim().strip_prefix('{')?.strip_suffix('}')?;
    let mut css = Vec::new();
    for part in crate::jsx::split_top(inner, b',') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        let (k, v) = part.split_once(':')?;
        let k = kebab(k.trim().trim_matches(['"', '\'']));
        let v = v.trim();
        let value = if let Some(s) = literal_string(v) {
            s
        } else if v.parse::<f64>().is_ok() {
            if v == "0" || matches!(k.as_str(), "opacity" | "z-index" | "flex" | "flex-grow" | "flex-shrink" | "font-weight" | "line-height" | "order") { v.to_string() } else { format!("{v}px") }
        } else {
            return None;
        };
        css.push(format!("{k}: {value}"));
    }
    Some(css.join("; "))
}

fn short(code: &str) -> String {
    let one = html::collapse(code);
    if one.chars().count() > 70 { format!("{}...", one.chars().take(67).collect::<String>()) } else { one }
}

fn skip_space(dom: &[&Node], d: &mut usize) {
    while let Some(Node::Text(t)) = dom.get(*d) {
        if !t.trim().is_empty() {
            break;
        }
        *d += 1;
    }
}

/// The JSX tree and every element in it, outer ones first.
fn elems_of(n: &JNode, out: &mut Vec<JNode>) {
    match n {
        JNode::Elem(e) => {
            out.push(n.clone());
            for k in &e.children {
                elems_of(k, out);
            }
        }
        JNode::Fragment(f) => f.iter().for_each(|k| elems_of(k, out)),
        JNode::Expr(JExpr::Cond { then, otherwise, .. }) => {
            elems_of(then, out);
            if let Some(o) = otherwise {
                elems_of(o, out);
            }
        }
        JNode::Expr(JExpr::Map { body, .. }) => elems_of(body, out),
        JNode::Expr(JExpr::Other { parts, .. }) => parts.iter().for_each(|k| elems_of(k, out)),
        _ => {}
    }
}

fn count_elems(n: &JNode) -> usize {
    match n {
        JNode::Elem(e) => 1 + e.children.iter().map(count_elems).sum::<usize>(),
        JNode::Fragment(f) => f.iter().map(count_elems).sum(),
        JNode::Expr(JExpr::Map { body, .. }) => count_elems(body),
        JNode::Expr(JExpr::Cond { then, .. }) => count_elems(then),
        _ => 0,
    }
}

fn has_template(o: &Out) -> bool {
    match o {
        Out::Template(_) => true,
        Out::Elem { children, .. } | Out::Repeat { children, .. } | Out::Show { children, .. } => children.iter().any(has_template),
        _ => false,
    }
}

// ---- writing -------------------------------------------------------------------------

/// Is this output a block-level box (so white space around it does not show)?
fn is_block(o: &Out) -> bool {
    match o {
        Out::Elem { tag, display, .. } => match display.as_deref() {
            Some(d) => matches!(d, "block" | "flex" | "grid" | "list-item" | "table" | "none" | "flow-root") || d.starts_with("table"),
            None => BLOCK_TAGS.contains(&tag.as_str()),
        },
        Out::Repeat { children, .. } | Out::Show { children, .. } => children.iter().filter(|c| !is_space(c)).all(is_block),
        Out::Comment(_) => true,
        Out::Text(t) => t.trim().is_empty(),
        Out::Template(_) => false,
    }
}

fn is_space(o: &Out) -> bool {
    matches!(o, Out::Text(t) if t.trim().is_empty())
}

/// Can the children be written one a line? Only where the white space
/// that adds does not show: between blocks, or between the items of a
/// flex or grid container.
fn lines_ok(children: &[Out], parent_display: Option<&str>) -> bool {
    if children.iter().any(|c| matches!(c, Out::Template(_)) || matches!(c, Out::Text(t) if !t.trim().is_empty())) {
        return false;
    }
    let items = parent_display.is_some_and(|d| d.contains("flex") || d.contains("grid"));
    items || children.iter().all(is_block)
}

fn write_nodes(nodes: &[Out], indent: usize, lines: bool, _parent: Option<&str>, s: &mut String, bindings: bool) {
    let mut first = true;
    for n in nodes {
        if lines && is_space(n) {
            continue;
        }
        if lines {
            if !first {
                s.push('\n');
            }
            s.push_str(&"  ".repeat(indent));
        }
        first = false;
        write_node(n, indent, s, bindings);
    }
}

fn write_node(n: &Out, indent: usize, s: &mut String, bindings: bool) {
    match n {
        Out::Text(t) => s.push_str(&html::escape_text(t, bindings)),
        Out::Template(t) => s.push_str(t),
        Out::Comment(c) => {
            let _ = write!(s, "<!--{}-->", c.replace("--", "- -"));
        }
        Out::Elem { tag, attrs, children, display } => {
            s.push('<');
            s.push_str(tag);
            for (name, v) in attrs {
                match v {
                    Val::Bool => {
                        let _ = write!(s, " {name}");
                    }
                    Val::Str(v) => {
                        let _ = write!(s, " {name}=\"{}\"", html::escape_attr(v));
                    }
                    Val::Expr(e) => {
                        let _ = write!(s, " {name}={{{e}}}");
                    }
                }
            }
            s.push('>');
            if html::VOID.contains(&tag.as_str()) {
                return;
            }
            write_children(children, display.as_deref(), indent, s, bindings);
            let _ = write!(s, "</{tag}>");
        }
        Out::Repeat { each, children } => {
            let _ = write!(s, "<repeat each={{{each}}}>");
            write_children(children, None, indent, s, bindings);
            s.push_str("</repeat>");
        }
        Out::Show { when, children } => {
            let _ = write!(s, "<show when={{{when}}}>");
            write_children(children, None, indent, s, bindings);
            s.push_str("</show>");
        }
    }
}

fn write_children(children: &[Out], display: Option<&str>, indent: usize, s: &mut String, bindings: bool) {
    if children.is_empty() {
        return;
    }
    if lines_ok(children, display) && children.iter().any(|c| !is_space(c)) {
        s.push('\n');
        write_nodes(children, indent + 1, true, display, s, bindings);
        s.push('\n');
        s.push_str(&"  ".repeat(indent));
    } else {
        write_nodes(children, indent + 1, false, display, s, bindings);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(html_src: &str, jsx: &str) -> Output {
        let nodes = html::parse(html_src);
        let opts = Options { sources: vec![Source::read("app.jsx", jsx)], ..Options::default() };
        convert(&nodes, &opts)
    }

    #[test]
    fn a_static_capture_is_kept() {
        // blocks one a line; an input is inline: white space next to it would show
        let out = convert(&html::parse(r#"<div class="a"><p>Hi {there}</p><form><input disabled=""><button>Go</button></form></div>"#), &Options::default());
        assert_eq!(out.rfml, "<link rel=\"preset\" href=\"html\">\n<div class=\"a\">\n  <p>Hi {there}</p>\n  <form><input disabled><button>Go</button></form>\n</div>\n");
    }

    #[test]
    fn text_values_lists_and_conditions_come_from_the_source() {
        let jsx = r#"
function App() {
  return (
    <ul className="tasks">
      {tasks.map((t) => (
        <li key={t.id} className={t.done ? "task done" : "task"}>
          <span className="title">{t.title}</span>
          {t.late && <b className="late">late</b>}
        </li>
      ))}
    </ul>
  );
}"#;
        let html = r#"<ul class="tasks"><li class="task"><span class="title">Milk</span></li><li class="task done"><span class="title">Bread</span><b class="late">late</b></li></ul>"#;
        let out = run(html, jsx);
        assert!(out.rfml.contains("<repeat each={tasks}>"), "{}", out.rfml);
        assert!(out.rfml.contains(r#"<li class={item.done ? "task done" : "task"}>"#), "{}", out.rfml);
        assert!(out.rfml.contains("<span class=\"title\">{item.title}</span>"), "{}", out.rfml);
        assert!(out.rfml.contains("<show when={!!item.late}><b class=\"late\">late</b></show>"), "{}", out.rfml);
        assert!(out.rfml.starts_with("<link rel=\"preset\" href=\"html\" bindings>"));
        // one row only, not two
        assert_eq!(out.rfml.matches("<li ").count(), 1);
        assert!(out.notes.iter().any(|n| n.kind == "list" && n.text.contains("2 row(s)")), "{:?}", out.notes);
    }

    #[test]
    fn handlers_and_inputs() {
        let jsx = r#"
export default function Form() {
  const [draft, setDraft] = useState("");
  return (
    <form className="add" onSubmit={add}>
      <input type="text" value={draft} onChange={(e) => setDraft(e.target.value)} />
      <button onClick={() => save(draft)}>Add</button>
    </form>
  );
}"#;
        let html = r#"<form class="add"><input type="text" value="milk"><button>Add</button></form>"#;
        let out = run(html, jsx);
        assert!(out.rfml.contains("<form class=\"add\" on-submit=\"add\">"), "{}", out.rfml);
        assert!(out.rfml.contains("<input type=\"text\" text={bind draft}>"), "{}", out.rfml);
        assert!(out.rfml.contains("<button on-click=\"save\">Add</button>"), "{}", out.rfml);
    }

    #[test]
    fn a_false_branch_is_built_from_the_source() {
        let jsx = r#"function Card({ open }) { return <div className="card">{open ? <p className="body">Open</p> : <p className="closed">Closed</p>}</div>; }"#;
        let out = run(r#"<div class="card"><p class="closed">Closed</p></div>"#, jsx);
        let flat: String = out.rfml.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains("<show when={!!open}> <p class=\"body\">Open</p> </show>"), "{}", out.rfml);
        assert!(flat.contains("<show when={!open}> <p class=\"closed\">Closed</p> </show>"), "{}", out.rfml);
    }

    #[test]
    fn a_component_is_put_in_with_its_props() {
        let jsx = r#"
function Row({ task, onRemove }) {
  return <li className="row"><span className="t">{task.title}</span><button onClick={() => onRemove(task.id)}>x</button></li>;
}
function List() {
  return <ul className="list">{items.map((it) => <Row key={it.id} task={it} onRemove={remove} />)}</ul>;
}"#;
        let html = r#"<ul class="list"><li class="row"><span class="t">A</span><button>x</button></li></ul>"#;
        let out = run(html, jsx);
        assert!(out.rfml.contains("<span class=\"t\">{item.title}</span>"), "{}", out.rfml);
        assert!(out.rfml.contains("<button on-click=\"remove\">x</button>"), "{}", out.rfml);
    }

    #[test]
    fn a_component_of_its_own() {
        let jsx = r#"
export function Row({ task, onRemove }) {
  return <li className="row"><span className="t">{task.title}</span><button onClick={() => onRemove(task.id)}>x</button></li>;
}"#;
        let nodes = html::parse(r#"<li class="row"><span class="t">A</span><button>x</button></li>"#);
        let opts = Options { sources: vec![Source::read("row.jsx", jsx)], component: Some("row".into()), ..Options::default() };
        let out = convert(&nodes, &opts);
        assert!(out.rfml.contains("<component name=\"row\" props=\"task\" actions=\"@remove\">") || out.rfml.contains("actions=\"remove\""), "{}", out.rfml);
        assert!(out.rfml.contains("on-click=\"@remove\""), "{}", out.rfml);
    }

    #[test]
    fn javascript_that_renderfi_cannot_read_is_a_todo() {
        let jsx = r#"function A() { return <p className="n">{items.map((x) => x.name).join(", ")} on</p>; }"#;
        let out = run(r#"<p class="n">2 on</p>"#, jsx);
        assert!(out.rfml.contains("<p class=\"n\">{todo_1} on</p>"), "{}", out.rfml);
        assert!(out.notes.iter().any(|n| n.kind == "expression" && n.text.contains("todo_1")));
    }

    #[test]
    fn a_filtered_length_is_a_count() {
        assert_eq!(count_filters("tasks.filter((t) => t.done).length"), r#"count(tasks, "done")"#);
        assert_eq!(count_filters("n + list.filter(x => !x.on).length"), r#"n + (len(list) - count(list, "on"))"#);
        assert_eq!(count_filters("list.filter(x => x.n > 2).length"), "list.filter(x => x.n > 2).length");
    }

    #[test]
    fn constants_are_worked_out() {
        assert!(matches!(fold("null"), Some(renderfi::Value::Null)));
        assert!(matches!(fold(r#"["row", null && "on", null]"#), Some(renderfi::Value::String(s)) if &*s == "row"));
        assert!(fold("item.done").is_none());
        assert_eq!(boolean("item.due"), "!!item.due");
        assert_eq!(boolean("n > 0"), "n > 0");
        assert!(renderfi::expr::Expr::parse(&boolean("a.b || c"), false).is_ok());
    }

    #[test]
    fn children_of_a_use_are_matched_with_the_callers_names() {
        let jsx = r#"
function Group({ label, children }) {
  return <section className="group">{label && <h2 className="label">{label}</h2>}<div className="rows">{children}</div></section>;
}
function Page() {
  return <main className="page"><Group label="You"><p className="row">{user.name}</p></Group></main>;
}"#;
        let out = run(r#"<main class="page"><section class="group"><h2 class="label">You</h2><div class="rows"><p class="row">Ada</p></div></section></main>"#, jsx);
        let flat: String = out.rfml.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains(r#"<h2 class="label">You</h2>"#), "{}", out.rfml);
        assert!(!flat.contains("<show"), "{}", out.rfml);
        assert!(flat.contains(r#"<p class="row">{user.name}</p>"#), "{}", out.rfml);
    }

    #[test]
    fn local_constants_are_put_in() {
        let jsx = r#"function Row({ on }) { const cls = cx("row row--set", on && "row--on"); return <b className={cx(cls, "row--go")}>x</b>; }
function Page() { return <main className="p"><Row on={false} /></main>; }"#;
        let out = run(r#"<main class="p"><b class="row row--set row--go">x</b></main>"#, jsx);
        assert!(out.rfml.contains(r#"<b class="row row--set row--go">x</b>"#), "{}", out.rfml);
    }

    #[test]
    fn class_helpers_are_class_lists() {
        let jsx = r#"function A({ on }) { return <div className={cx("box", on && "box--on")}>x</div>; }"#;
        let out = run(r#"<div class="box box--on">x</div>"#, jsx);
        assert!(out.rfml.contains(r#"<div class={["box", on && "box--on"]}>x</div>"#), "{}", out.rfml);
    }

    #[test]
    fn likely_lists_without_a_source() {
        let out = convert(&html::parse(r#"<ul class="l"><li class="r">a</li><li class="r">b</li><li class="r">c</li></ul>"#), &Options::default());
        assert!(out.notes.iter().any(|n| n.kind == "likely-list"), "{:?}", out.notes);
    }

    #[test]
    fn braces_in_static_text_are_escaped_with_bindings() {
        let jsx = r#"function A() { return <div className="x"><p className="a">{n}</p><p className="b">{"{json}"}</p></div>; }"#;
        let out = run(r#"<div class="x"><p class="a">3</p><p class="b">{json}</p></div>"#, jsx);
        assert!(out.rfml.contains("<p class=\"b\">&#123;json&#125;</p>"), "{}", out.rfml);
    }
}
