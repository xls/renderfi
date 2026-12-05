//! RFML's template elements (`<text>`, `<show>`, `<repeat>` and a bound
//! value `{x}`) on a page of the HTML preset are no boxes of their own:
//! a page written with them lays out as the same HTML written out. A
//! random test makes small pages and for each a twin with template
//! elements, changes the lists, conditions and values of the twin, and
//! compares its boxes and styles with a new build of the written-out page.
//!
//! `RF_CASES` (cases), `RF_STEPS` (changes per case), `RF_SEED` (one
//! case: the seed a failure printed).
//! `RF_ALL=1` goes on after a failure and prints each reduced case,
//! `RF_FULL=1` prints the case as it failed too.
//!
//! Seams the pages leave out, still open:
//! - A template of only blocks, among text, is a block: it splits the line
//!   also while it shows nothing (`cd <show when={s}><p/></show><i/>`).
//!   One that holds inline content too is a piece of the line, and its
//!   blocks stand on lines of their own in it (gap 150); but their
//!   margins above and below do not collapse with the margins around the
//!   line as a block's do, so the blocks of the hardening cases have none.
//! - The parser joins the space at the end of an inline-block's text with
//!   a space after the box (`<span class="ib">cd </span> ab`), which CSS
//!   keeps apart: the written-out page has one space less than its twin
//!   (seeds 7873582877288490601, 908551879586247231 at `RF_CASES=300`).
//!   The hardening cases end the text of an inline-block with its word.
//! - The parser takes away spaces alone in a box, so `<div> </div>` is
//!   `:empty` here and not in a browser; the boxes of the hardening cases
//!   with spaces between templates have no `.e`.
//! - A box with no height whose only content is an absolute box in a
//!   template does not let the margins around it collapse through it, as
//!   the written-out box does (seed 12527631575903205630 at `RF_CASES=300`
//!   before the chip box of the hardening cases got padding).
//! - An absolute box in a template in a line: a space after it at the
//!   start of the line stays, and a `::after` paints over it (seeds
//!   306054952513236096, 12949839806637237410 of the hardening cases
//!   before they left them out).
//! - A link or a label alone among blocks is a block of its own (as wide
//!   as the block); beside a template it is in a line, also when the
//!   template shows nothing.
//! - Pieces of text beside an element in a flex or grid box are items
//!   each (the run of text should be one item: web probe
//!   flex-text-run-beside-box.rfml).
//! - The parser takes off a space next to an empty inline element, or
//!   before an inline `::after`, as at the end of a line; a browser keeps
//!   it when CSS makes the element a box (an inline-block, padding, a
//!   `::before`). So inline elements here are never empty and the
//!   pseudo-elements are blocks, on boxes that hold no text of their own
//!   (a block in a line: the space before it is counted in the box of
//!   the inline element before it).
//! - An empty value alone in a flex or grid box (the box's own text) is
//!   an empty text, and one alone between blocks keeps their margins
//!   apart. (Beside an element it is no item, gap 321.)
//! - A span alone among blocks whose words all come from templates is a
//!   line while they show words and a box (with the boxes of a span with
//!   no words) while they show none, as written out; the markup decides
//!   once, by the words the templates can show.
//! - Two pieces of text with no space between them make one word on the
//!   web (`{a}{b}`), but a line can break between them (a twin's lines
//!   differ from the written-out page's). So each text here ends with a
//!   space.

use crate::*;
use rf_core::atoms;
use std::fmt::Write as _;

pub(super) const W: f32 = 300.0;
pub(super) const H: f32 = 3000.0;

const CSS: &str = "
.fx { display: flex; gap: 4px; flex-wrap: wrap }
.col { display: flex; flex-direction: column; gap: 2px }
.gr { display: grid; grid-template-columns: 1fr 1fr; gap: 3px }
.ib { display: inline-block; padding: 1px }
.w { width: 90px }
.pb::before { content: '>'; display: block }
.pa::after { content: '<'; display: block }
.e:first-child { padding-top: 1px }
.e:last-child { padding-bottom: 2px }
.e:nth-child(2n) { margin-left: 3px }
.e:nth-child(3) { color: rgb(200, 0, 0) }
.e:nth-last-child(2) { font-weight: bold }
.e:only-child { border-left: 1px solid }
.e:empty { padding-right: 5px }
.e + .e { margin-top: 1px }
.k ~ .e { letter-spacing: 1px }
.e:has(> .k) { background-color: #eee }
.e:first-of-type { text-decoration: underline }
.e:last-of-type { word-spacing: 2px }
.bk { display: block }
.fc { display: block; width: fit-content; margin: 0 auto }
.ab { position: absolute; left: 7px }
.bl { align-items: baseline }
.e > svg, .e > img { margin-right: 3px }
img { width: 12px; height: 12px }
.fr { position: relative }
.frp { position: relative; padding: 1px }
.sh { position: relative; height: 30px; background-color: #333 }
.ifx { display: inline-flex; align-items: center; height: 24px; padding: 0 3px }
";

pub(super) struct Rng(u64);
impl Rng {
    pub(super) fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub(super) fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    pub(super) fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    /// True with `p` percent.
    pub(super) fn chance(&mut self, p: usize) -> bool {
        self.below(100) < p
    }
}

/// A node of a page. The twin writes the template ones as template
/// elements; the written-out page writes what they show.
#[derive(Clone, Debug)]
pub(super) enum N {
    El(&'static str, String, Vec<N>),
    Txt(String),
    /// `<text>s</text>`, or `<text>{"s"}</text>` when true
    TextEl(String, bool),
    /// `pre{vK}post`: a text with a bound value
    Mix(String, usize, String),
    Show(usize, Vec<N>),
    Repeat(usize, Vec<N>),
    /// `{item.t}` in a repeat
    Item,
    /// `<show when={item.on}>` in a repeat
    ItemShow(Vec<N>),
    /// markup written as it is in both pages (an svg, an img)
    Raw(&'static str),
}

#[derive(Clone, Debug)]
pub(super) struct RowData {
    pub(super) key: String,
    pub(super) t: String,
    pub(super) on: bool,
}

#[derive(Clone, Debug, Default)]
pub(super) struct State {
    pub(super) vals: Vec<String>,
    /// Which values can be empty: those in a text (an empty value alone in
    /// a flex box is an item, see the module docs).
    pub(super) blank: Vec<bool>,
    pub(super) shows: Vec<bool>,
    pub(super) lists: Vec<Vec<RowData>>,
}

#[derive(Clone, Copy, PartialEq)]
enum Ctx {
    Block,
    /// blocks only (and templates of blocks)
    Blocks,
    Inline,
    /// text among blocks, in a template: no link (a link alone among
    /// blocks is a block, see the module docs)
    Run,
    /// texts only (the items of a flex or grid box)
    Texts,
    List,
}

struct Gen<'a> {
    r: &'a mut Rng,
    st: State,
    budget: usize,
    repeat_depth: usize,
    /// Also the nodes of [`Gen::hard_node`] (blocks and boxes in templates
    /// among text).
    hard: bool,
}

const WORDS: &[&str] = &["ab", "cd", "efg", "h i", "jk lm", "nopq", "r"];

impl Gen<'_> {
    fn words(&mut self) -> String {
        let mut s = String::new();
        if self.r.chance(25) {
            s.push(' ');
        }
        s.push_str(WORDS[self.r.below(WORDS.len())]);
        if self.r.chance(15) {
            s.push(' ');
            s.push_str(WORDS[self.r.below(WORDS.len())]);
        }
        // (a text ends with a space: two pieces never make one word, see
        // the module docs)
        s.push(' ');
        s
    }

    fn value(&mut self, blank: bool) -> String {
        if blank && self.r.chance(10) { String::new() } else { self.words() }
    }

    fn row(&mut self, key: usize) -> RowData {
        RowData { key: format!("k{key}"), t: self.words(), on: self.r.chance(60) }
    }

    fn class(&mut self, extra: &[&str]) -> String {
        let mut c = String::from("e");
        for x in extra {
            if self.r.chance(20) {
                c.push(' ');
                c.push_str(x);
            }
        }
        c
    }

    fn kids(&mut self, ctx: Ctx, depth: usize) -> Vec<N> {
        let n = self.r.below(if depth == 0 { 6 } else { 4 });
        // (blocks only, with templates of blocks, or blocks and text)
        let ctx = if ctx == Ctx::Block && self.r.chance(30) { Ctx::Blocks } else { ctx };
        let mut out = Vec::new();
        for _ in 0..n {
            if self.budget == 0 {
                break;
            }
            out.push(self.node(ctx, depth));
        }
        out
    }

    fn node(&mut self, ctx: Ctx, depth: usize) -> N {
        if self.hard
            && depth < 4
            && self.r.chance(20)
            && let Some(n) = self.hard_node(ctx, depth)
        {
            return n;
        }
        self.budget = self.budget.saturating_sub(1);
        let deep = depth >= 4;
        if ctx == Ctx::List {
            return match self.r.below(if deep { 1 } else { 4 }) {
                1 => self.show(ctx, depth),
                2 => self.repeat(ctx, depth),
                _ => {
                    let c = self.class(&["k", "pb", "pa", "fx"]);
                    let kids = self.box_kids(&c, depth);
                    N::El("li", c, kids)
                }
            };
        }
        let roll = match ctx {
            Ctx::Blocks if deep => 87,
            Ctx::Blocks => [38, 51, 77, 87, 94][self.r.below(5)],
            Ctx::Texts if self.repeat_depth > 0 => [0, 15, 23, 29, 34, 38, 51][self.r.below(7)],
            Ctx::Texts => [0, 15, 23, 38, 51][self.r.below(5)],
            _ => self.r.below(if deep { 5 } else { 100 }),
        };
        match roll {
            0..=1 => N::Txt(self.words()),
            2 => N::TextEl(self.words(), self.r.chance(50)),
            3 => {
                let k = self.st.vals.len();
                let blank = ctx == Ctx::Inline;
                let v = self.value(blank);
                self.st.vals.push(v);
                self.st.blank.push(blank);
                N::Mix(if self.r.chance(50) { self.words() } else { String::new() }, k, if self.r.chance(50) { self.words() } else { String::new() })
            }
            4 if self.repeat_depth > 0 => N::Item,
            4 => N::Txt(self.words()),
            5..=14 => N::Txt(self.words()),
            15..=22 => N::TextEl(self.words(), self.r.chance(50)),
            23..=28 => {
                let k = self.st.vals.len();
                let blank = ctx == Ctx::Inline;
                let v = self.value(blank);
                self.st.vals.push(v);
                self.st.blank.push(blank);
                N::Mix(if self.r.chance(50) { self.words() } else { String::new() }, k, if self.r.chance(50) { self.words() } else { String::new() })
            }
            29..=33 if self.repeat_depth > 0 => N::Item,
            34..=37 if self.repeat_depth > 0 => N::ItemShow(self.kids_in_template(ctx, depth)),
            38..=50 => self.show(ctx, depth),
            51..=62 => self.repeat(ctx, depth),
            63..=70 => {
                let tag = ["span", "b", "i", "em"][self.r.below(4)];
                let c = self.class(&["k"]);
                let kids = self.inline_kids(depth);
                N::El(tag, c, kids)
            }
            // (a link alone among blocks is a block: in text only, see the
            // module docs)
            71..=73 if ctx == Ctx::Inline => {
                let c = self.class(&["k"]);
                N::El("a", c, vec![N::Txt(self.words())])
            }
            74..=76 => {
                let c = format!("{} ib", self.class(&["k"]));
                let kids = self.inline_kids(depth);
                N::El("span", c, kids)
            }
            _ if matches!(ctx, Ctx::Inline | Ctx::Run) => N::Txt(self.words()),
            77..=86 => {
                let c = self.class(&["k", "pb", "pa", "fx", "col", "gr", "w"]);
                let tag = if self.r.chance(80) { "div" } else { "section" };
                let kids = self.box_kids(&c, depth);
                N::El(tag, c, kids)
            }
            87..=93 => {
                let c = self.class(&["k", "w"]);
                N::El("p", c, self.kids(Ctx::Inline, depth + 1))
            }
            _ => {
                let c = self.class(&["k", "w"]);
                let tag = if self.r.chance(50) { "ul" } else { "ol" };
                N::El(tag, c, self.kids(Ctx::List, depth + 1))
            }
        }
    }

    /// The children of an inline element: text first, so never none (the
    /// parser takes the space next to an empty inline element off as at
    /// the end of a line, where a browser keeps it when CSS makes the
    /// element a box: an inline-block, padding, a ::before), and words
    /// that are there whatever its templates show (see the module docs).
    fn inline_kids(&mut self, depth: usize) -> Vec<N> {
        let mut k = self.kids(Ctx::Inline, depth + 1);
        if !matches!(k.first(), Some(N::Txt(_))) {
            k.insert(0, N::Txt(self.words()));
        }
        k
    }

    /// The children of a box with the classes `c`: in a flex or grid box
    /// blocks only or text only (texts beside an element there are items
    /// each, see the module docs).
    fn box_kids(&mut self, c: &str, depth: usize) -> Vec<N> {
        let items = c.split(' ').any(|c| matches!(c, "fx" | "col" | "gr"));
        let ctx = match items {
            true if self.r.chance(30) => Ctx::Texts,
            true => Ctx::Blocks,
            false => Ctx::Block,
        };
        self.kids(ctx, depth + 1)
    }

    fn kids_in_template(&mut self, ctx: Ctx, depth: usize) -> Vec<N> {
        // (among blocks and text a template holds text: one that holds
        // blocks there splits a line or not as it shows them, which the
        // markup cannot know; see the module docs)
        let ctx = if ctx == Ctx::Block { Ctx::Run } else { ctx };
        let mut k = self.kids(ctx, depth + 1);
        if k.is_empty() {
            match ctx {
                Ctx::List => {}
                Ctx::Texts => k.push(N::Txt(self.words())),
                _ => k.push(N::El(if ctx == Ctx::Blocks { "div" } else { "b" }, "e".into(), vec![N::Txt(self.words())])),
            }
        }
        k
    }

    fn show(&mut self, ctx: Ctx, depth: usize) -> N {
        let k = self.st.shows.len();
        let on = self.r.chance(70);
        self.st.shows.push(on);
        N::Show(k, self.kids_in_template(ctx, depth))
    }

    fn repeat(&mut self, ctx: Ctx, depth: usize) -> N {
        let k = self.st.lists.len();
        let n = self.r.below(4);
        let rows = (0..n).map(|i| self.row(i)).collect();
        self.st.lists.push(rows);
        self.repeat_depth += 1;
        let kids = self.kids_in_template(ctx, depth);
        self.repeat_depth -= 1;
        N::Repeat(k, kids)
    }
}

pub(super) fn twin(kids: &[N], out: &mut String) {
    for n in kids {
        match n {
            N::El(tag, c, k) => {
                let _ = write!(out, "<{tag} class=\"{c}\">");
                twin(k, out);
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
                let _ = write!(out, "{a}{{v{k}}}{b}");
            }
            N::Show(k, c) => {
                let _ = write!(out, "<show when={{s{k}}}>");
                twin(c, out);
                out.push_str("</show>");
            }
            N::Repeat(k, c) => {
                let _ = write!(out, "<repeat each={{l{k}}}>");
                twin(c, out);
                out.push_str("</repeat>");
            }
            N::Item => out.push_str("{item.t}"),
            N::ItemShow(c) => {
                out.push_str("<show when={item.on}>");
                twin(c, out);
                out.push_str("</show>");
            }
            N::Raw(s) => out.push_str(s),
        }
    }
}

pub(super) fn plain(kids: &[N], st: &State, row: Option<&RowData>, out: &mut String) {
    for n in kids {
        match n {
            N::El(tag, c, k) => {
                let _ = write!(out, "<{tag} class=\"{c}\">");
                plain(k, st, row, out);
                let _ = write!(out, "</{tag}>");
            }
            N::Txt(s) | N::TextEl(s, _) => out.push_str(s),
            N::Mix(a, k, b) => {
                let _ = write!(out, "{a}{}{b}", st.vals[*k]);
            }
            N::Show(k, c) => {
                if st.shows[*k] {
                    plain(c, st, row, out);
                }
            }
            N::Repeat(k, c) => {
                for r in &st.lists[*k] {
                    plain(c, st, Some(r), out);
                }
            }
            N::Item => out.push_str(row.map_or("", |r| &r.t)),
            N::ItemShow(c) => {
                if row.is_some_and(|r| r.on) {
                    plain(c, st, row, out);
                }
            }
            N::Raw(s) => out.push_str(s),
        }
    }
}

const BODY: &str = "<body style=\"margin: 0; font: 16px sans-serif\">";

pub(super) fn page(body: &str) -> String {
    format!("<link rel=\"preset\" href=\"html\" bindings><style>{CSS}</style>{BODY}{body}</body>")
}

/// The body of a page, for a report.
pub(super) fn body(page: &str) -> &str {
    page.split_once(BODY).map_or(page, |(_, b)| b.trim_end_matches("</body>"))
}

pub(super) fn twin_page(kids: &[N]) -> String {
    let mut s = String::new();
    twin(kids, &mut s);
    page(&s)
}

pub(super) fn plain_page(kids: &[N], st: &State) -> String {
    let mut s = String::new();
    plain(kids, st, None, &mut s);
    page(&s)
}

pub(super) fn apply(ui: &mut Ui, st: &State) {
    for (k, v) in st.vals.iter().enumerate() {
        ui.set_data(&format!("v{k}"), v.clone());
    }
    for (k, v) in st.shows.iter().enumerate() {
        ui.set_data(&format!("s{k}"), *v);
    }
    for (k, rows) in st.lists.iter().enumerate() {
        ui.set_list(&format!("l{k}"), rows.iter().map(|r| Row::new(r.key.clone()).with("t", r.t.clone()).with("on", r.on)).collect());
    }
}

/// A UI for a page of these tests. (The names the page's own style
/// uses are atoms before anything else: a page that names other things
/// first, a component, has the same atoms in its styles.)
pub(super) fn new_ui() -> Ui {
    let ui = Ui::with_threads(1);
    for name in ["sans-serif", "light", "dark"] {
        ui.context().intern(name);
    }
    ui
}

pub(super) fn build(src: &str, st: Option<&State>) -> Result<Ui, String> {
    let mut ui = new_ui();
    if let Some(st) = st {
        apply(&mut ui, st);
    }
    // (the names of an svg and an img first, in both pages: a style
    // holds names by number, in the order they came)
    ui.load_markup(PRELUDE).map_err(|e| format!("load: {e:#?}"))?;
    let root = ui.load_markup(src).map_err(|e| format!("load: {e:#?}"))?;
    ui.set_root(root).map_err(|e| format!("load: {e:?}"))?;
    ui.update(W, H);
    Ok(ui)
}

/// Runs of white space as one space.
fn collapse(t: &str) -> String {
    let mut s = String::new();
    for (i, w) in t.split(|c: char| c.is_ascii_whitespace()).enumerate() {
        if i > 0 && !s.ends_with(' ') {
            s.push(' ');
        }
        s.push_str(w);
    }
    s
}

/// The boxes of a page as lines, without the template nodes and the
/// anonymous texts (their children one level up), and the styles of its
/// elements. A loose text, a `<text>` and an anonymous piece are all
/// "#t" (their own styles are not compared: a text is no element on the
/// web). Texts side by side are one (`a{x}` is one text written out and
/// two pieces in the twin), with their words; an empty text is none; the text of an
/// element is a text in it. The box of a text is not compared: a text
/// alone in a block is a text node as wide as the block, the same text in
/// a line a piece as wide as its words. Its words and the boxes around it
/// show where it is.
fn boxes(ui: &Ui) -> (Vec<String>, Vec<(usize, ComputedStyleBox)>) {
    struct Text {
        depth: usize,
        words: String,
    }
    fn flush(text: &mut Option<Text>, lines: &mut Vec<String>) {
        let Some(t) = text.take() else { return };
        // (space at the ends of a text can be space at the ends of a
        // line, which shows nothing: the boxes around show the rest)
        let words = collapse(&t.words);
        let words = words.trim();
        // (a text of only spaces shows nothing: no line, no item)
        if words.is_empty() {
            return;
        }
        lines.push(format!("{}#t {words:?}", "  ".repeat(t.depth)));
    }
    let ctx = ui.context();
    let mut lines = Vec::new();
    let mut styles = Vec::new();
    let mut text: Option<Text> = None;
    let Some(root) = ctx.root() else { return (lines, styles) };
    // (a node, or the own text of an element, with its depth)
    let mut todo: Vec<(NodeId, usize, Option<String>)> = vec![(root, 0, None)];
    let round = |v: f32| (v * 100.0).round() / 100.0;
    while let Some((id, depth, words)) = todo.pop() {
        if let Some(own) = words {
            match &mut text {
                Some(t) if t.depth == depth => t.words.push_str(&own),
                _ => {
                    flush(&mut text, &mut lines);
                    text = Some(Text { depth, words: own });
                }
            }
            continue;
        }
        let Some(n) = ctx.node(id) else { continue };
        let ty = ctx.registry().get(n.ty).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default();
        // (an anonymous box is no element either: what is in it counts)
        if &*ty == "repeat" || &*ty == "show" || (&*ty == "anonymous-text" && !n.children.is_empty()) {
            todo.extend(n.children.iter().rev().map(|&c| (c, depth, None)));
            continue;
        }
        let class = match n.get_set(atoms::CLASS) {
            Some(Value::String(s)) => s.to_string(),
            _ => String::new(),
        };
        let own = match n.get_set(atoms::TEXT) {
            Some(Value::String(t)) => t.to_string(),
            _ => String::new(),
        };
        if matches!(&*ty, "text" | "anonymous-span" | "anonymous-text" | "span") && class.is_empty() && n.children.is_empty() {
            if own.is_empty() {
                continue;
            }
            match &mut text {
                Some(t) if t.depth == depth => t.words.push_str(&own),
                _ => {
                    flush(&mut text, &mut lines);
                    text = Some(Text { depth, words: own });
                }
            }
            continue;
        }
        flush(&mut text, &mut lines);
        let mut line = format!("{}{}", "  ".repeat(depth), ty);
        for c in class.split_whitespace() {
            let _ = write!(line, " .{c}");
        }
        if let Some(l) = ui.layout(id) {
            let r = l.rect;
            let _ = write!(line, " [{} {} {}x{}]", round(r.x), round(r.y), round(r.width), round(r.height));
            styles.push((lines.len(), ComputedStyleBox((*l.style).clone())));
        }
        lines.push(line);
        // (the text of an element is a text in it, after its ::before)
        let mut kids: Vec<(NodeId, usize, Option<String>)> = n.children.iter().map(|&c| (c, depth + 1, None)).collect();
        if !own.is_empty() {
            let before = n.children.first().and_then(|&c| ctx.node(c)).and_then(|c| ctx.registry().get(c.ty)).and_then(|t| ctx.atom_name(t.name)).is_some_and(|t| &*t == "pseudo-before");
            kids.insert(before as usize, (NodeId::NULL, depth + 1, Some(own)));
        }
        todo.extend(kids.into_iter().rev());
    }
    flush(&mut text, &mut lines);
    (lines, styles)
}

#[derive(Clone, PartialEq)]
struct ComputedStyleBox(rf_core::style::ComputedStyle);

/// The first difference of the two pages, if any.
pub(super) fn differ(a: &Ui, b: &Ui) -> Option<String> {
    let ((la, sa), (lb, sb)) = (boxes(a), boxes(b));
    if la != lb {
        let at = la.iter().zip(&lb).position(|(x, y)| x != y).unwrap_or(la.len().min(lb.len()));
        return Some(format!("boxes differ at line {at}\n--- twin\n{}\n--- written out\n{}", la.join("\n"), lb.join("\n")));
    }
    if sa != sb {
        let (i, (x, y)) = sa.iter().zip(&sb).enumerate().find(|(_, (x, y))| x != y)?;
        let (dx, dy) = (format!("{:#?}", x.1.0), format!("{:#?}", y.1.0));
        // (with the line before: the name of the field a value is in)
        let (lx, ly): (Vec<&str>, Vec<&str>) = (dx.lines().collect(), dy.lines().collect());
        let fields: Vec<String> = (0..lx.len().min(ly.len())).filter(|&i| lx[i] != ly[i]).map(|i| format!("  twin {} / written out {} (after: {})", lx[i].trim(), ly[i].trim(), lx[i.saturating_sub(1)].trim())).take(8).collect();
        return Some(format!("style {i} of node at line {} ({}) differs:\n{}\n{}", x.0, la[x.0], fields.join("\n"), la.join("\n")));
    }
    None
}

/// Builds the twin with the first state, changes it to each next state,
/// and compares it each time with a new build of the written-out page.
fn check(kids: &[N], states: &[State]) -> Result<(), String> {
    let src = twin_page(kids);
    let mut ui = build(&src, Some(&states[0]))?;
    for (k, st) in states.iter().enumerate() {
        if k > 0 {
            apply(&mut ui, st);
            ui.update(W, H);
        }
        let flat = plain_page(kids, st);
        let fresh = build(&flat, None)?;
        // (and the hit tests and the text: the pages of this test have the
        // same handlers, a component's twin may not)
        if let Some(d) = differ(&ui, &fresh).or_else(|| differ_hits_and_text(&ui, &fresh).map(|d| format!("{d}\n--- twin\n{}", boxes(&ui).0.join("\n")))) {
            return Err(format!("step {k}: {d}\n--- twin body\n{}\n--- written-out body\n{}\n--- state\n{st:?}", body(&src), body(&flat)));
        }
    }
    Ok(())
}

/// A random change of the state: rows come, go, move or change their
/// text; a condition flips; a value changes.
pub(super) fn change(r: &mut Rng, st: &State, next_key: &mut usize) -> State {
    let mut s = st.clone();
    let mut g = Gen { r, st: State::default(), budget: 0, repeat_depth: 0, hard: false };
    for _ in 0..1 + g.r.below(3) {
        match g.r.below(3) {
            0 if !s.lists.is_empty() => {
                let l = g.r.below(s.lists.len());
                let rows = &mut s.lists[l];
                match g.r.below(6) {
                    0 | 1 => {
                        *next_key += 1;
                        let row = g.row(*next_key);
                        let at = g.r.below(rows.len() + 1);
                        rows.insert(at, row);
                    }
                    2 if !rows.is_empty() => {
                        let at = g.r.below(rows.len());
                        rows.remove(at);
                    }
                    3 if rows.len() > 1 => {
                        let (a, b) = (g.r.below(rows.len()), g.r.below(rows.len()));
                        rows.swap(a, b);
                    }
                    4 if !rows.is_empty() => {
                        let at = g.r.below(rows.len());
                        rows[at].t = g.words();
                    }
                    _ if !rows.is_empty() => {
                        let at = g.r.below(rows.len());
                        rows[at].on = !rows[at].on;
                    }
                    _ => {}
                }
            }
            1 if !s.shows.is_empty() => {
                let k = g.r.below(s.shows.len());
                s.shows[k] = !s.shows[k];
            }
            _ if !s.vals.is_empty() => {
                let k = g.r.below(s.vals.len());
                s.vals[k] = g.value(s.blank[k]);
            }
            _ => {}
        }
    }
    s
}

/// Every node of the tree by its path of child indices.
fn paths(kids: &[N], at: &mut Vec<usize>, out: &mut Vec<Vec<usize>>) {
    for (i, n) in kids.iter().enumerate() {
        at.push(i);
        out.push(at.clone());
        if let N::El(_, _, c) | N::Show(_, c) | N::Repeat(_, c) | N::ItemShow(c) = n {
            paths(c, at, out);
        }
        at.pop();
    }
}

fn kids_at<'a>(kids: &'a mut Vec<N>, path: &[usize]) -> &'a mut Vec<N> {
    let mut at = kids;
    for &i in path {
        at = match &mut at[i] {
            N::El(_, _, c) | N::Show(_, c) | N::Repeat(_, c) | N::ItemShow(c) => c,
            _ => unreachable!(),
        };
    }
    at
}

/// A smaller case that still fails: nodes go, shows give their place to
/// their children, states go.
fn reduce(mut kids: Vec<N>, mut states: Vec<State>) -> (Vec<N>, Vec<State>, String) {
    let mut err = check(&kids, &states).err().unwrap_or_default();
    loop {
        let mut less = false;
        let mut all = Vec::new();
        paths(&kids, &mut Vec::new(), &mut all);
        for p in all.iter().rev() {
            for unwrap in [false, true] {
                let mut k = kids.clone();
                let (last, parent) = p.split_last().unwrap();
                let list = kids_at(&mut k, parent);
                if *last >= list.len() {
                    continue;
                }
                let node = list.remove(*last);
                if unwrap {
                    // (only templates: an element that gives its place to its
                    // children moves them to another context, a block's
                    // text to the page, which can fail in another way)
                    match node {
                        N::Show(_, c) | N::ItemShow(c) => {
                            for (j, n) in c.into_iter().enumerate() {
                                list.insert(*last + j, n);
                            }
                        }
                        _ => continue,
                    }
                }
                // (an inline element with nothing in it is a seam the pages
                // leave out, see the module docs)
                if empty_inline(&k) {
                    continue;
                }
                if let Err(e) = check(&k, &states)
                    && !e.starts_with("load")
                {
                    kids = k;
                    err = e;
                    less = true;
                    break;
                }
            }
        }
        for i in (0..states.len()).rev() {
            if states.len() > 1 {
                let mut s = states.clone();
                s.remove(i);
                if let Err(e) = check(&kids, &s)
                    && !e.starts_with("load")
                {
                    states = s;
                    err = e;
                    less = true;
                }
            }
        }
        if !less {
            return (kids, states, err);
        }
    }
}

pub(super) fn case(seed: u64, steps: usize) -> (Vec<N>, Vec<State>) {
    case_of(seed, steps, false)
}

/// [`case`]; `hard`: with the nodes of [`Gen::hard_node`].
fn case_of(seed: u64, steps: usize, hard: bool) -> (Vec<N>, Vec<State>) {
    let mut r = Rng::new(seed);
    let (kids, first) = {
        let mut g = Gen { r: &mut r, st: State::default(), budget: 24, repeat_depth: 0, hard };
        let mut kids = g.kids(Ctx::Block, 0);
        if hard {
            inline_blocks_end_in_words(&mut kids);
        }
        (kids, g.st)
    };
    let mut states = vec![first];
    let mut key = 100;
    for _ in 0..steps {
        let s = change(&mut r, states.last().unwrap(), &mut key);
        states.push(s);
    }
    (kids, states)
}

#[test]
fn template_elements_lay_out_as_the_html_written_out() {
    run_cases(0x7E3A_11CE_5EED_0001, false);
}

/// The cases of the random test from seed `first`; `hard`: with the nodes
/// of [`Gen::hard_node`].
fn run_cases(first: u64, hard: bool) {
    let steps = rf_util::env::number("RF_STEPS").unwrap_or(12) as usize;
    let seeds: Vec<u64> = match rf_util::env::number("RF_SEED") {
        Some(s) => vec![s],
        None => {
            let mut r = Rng::new(first);
            (0..rf_util::env::number("RF_CASES").unwrap_or(60)).map(|_| r.next()).collect()
        }
    };
    // (`RF_ALL=1`: go on after a failure, print each reduced case)
    let all = rf_util::env::on("RF_ALL");
    let mut failed = 0;
    for seed in seeds {
        let (kids, states) = case_of(seed, steps, hard);
        if let Err(first) = check(&kids, &states) {
            // (`RF_FULL=1`: the case as it failed, before the reduction)
            let full = if rf_util::env::on("RF_FULL") { format!("\n--- before the reduction\n{first}") } else { String::new() };
            let (_, states, err) = reduce(kids, states);
            let msg = format!("RF_SEED={seed} RF_STEPS={steps} fails ({} states after reduction):\n{err}{full}", states.len());
            if !all {
                panic!("{msg}");
            }
            eprintln!("{msg}\n");
            failed += 1;
        }
    }
    assert_eq!(failed, 0, "cases failed");
}

/// A state with these values, conditions and lists (rows `0`, `1` ... of
/// these texts, `item.on` true).
pub(super) fn state(vals: &[&str], shows: &[bool], lists: &[&[&str]]) -> State {
    State {
        vals: vals.iter().map(|v| v.to_string()).collect(),
        blank: vals.iter().map(|v| v.is_empty()).collect(),
        shows: shows.to_vec(),
        lists: lists.iter().map(|l| l.iter().enumerate().map(|(i, t)| RowData { key: i.to_string(), t: t.to_string(), on: true }).collect()).collect(),
    }
}

/// The twin body `twin` with the state `st` gives the boxes and styles of
/// the written-out body `written`.
pub(super) fn same(twin: &str, st: &State, written: &str) {
    let a = build(&page(twin), Some(st)).unwrap();
    let b = build(&page(written), None).unwrap();
    if let Some(d) = differ(&a, &b) {
        panic!("{twin}\n{d}");
    }
}

/// The layout box of the node `sel` selects (exactly one).
pub(super) fn rect_of(ui: &Ui, sel: &str) -> rf_render::Rect {
    let nodes = ui.select(sel).unwrap();
    assert_eq!(nodes.len(), 1, "{sel}");
    ui.layout(nodes[0]).unwrap().rect
}

/// A `<text>`, a link, a span and the rows of a bare template share the
/// line of the block they are in with the text around them, as on the
/// web; each had a line of its own when no loose text was beside them.
#[test]
fn texts_and_rows_share_the_line_of_a_block() {
    let none = state(&[], &[], &[]);
    same("<div><text>Hello </text><b class=\"e\">big</b><text>{\" world\"}</text></div>", &none, "<div>Hello <b class=\"e\">big</b> world</div>");
    same("<div>A<repeat each={l0}><i class=\"e\">{item.t}</i></repeat>B</div>", &state(&[], &[], &[&["x", "y"]]), "<div>A<i class=\"e\">x</i><i class=\"e\">y</i>B</div>");
    same("<div><repeat each={l0}><span class=\"e\">{item.t}</span></repeat></div>", &state(&[], &[], &[&["x", "y"]]), "<div><span class=\"e\">x</span><span class=\"e\">y</span></div>");
    // written out: two spans, two links in a block share a line
    let ui = build(&page("<div><span id=\"s1\">a</span><span id=\"s2\">b</span></div><div><a id=\"a1\">x</a> <a id=\"a2\">y</a></div>"), None).unwrap();
    assert_eq!(rect_of(&ui, "#s1").y, rect_of(&ui, "#s2").y);
    assert_eq!(rect_of(&ui, "#a1").y, rect_of(&ui, "#a2").y);
    assert!(rect_of(&ui, "#a1").width < 50.0, "a link in a line is as wide as its words");
    // texts side by side in a flex or grid box are one item (gap 81)
    same("<div class=\"fx\"><text>+</text><text>120</text></div>", &none, "<div class=\"fx\">+120</div>");
    same("<div class=\"gr\">+{v0}</div>", &state(&["120"], &[], &[]), "<div class=\"gr\">+120</div>");
}

/// A bare `<text>`, loose text in a `p` and the marker of a list item are
/// no elements for selectors: `:first-child`, `:only-child`, `+` and
/// `:empty` see past them, as a browser does past text.
#[test]
fn text_is_no_element_for_selectors() {
    let none = state(&[], &[], &[]);
    same("<i class=\"e\"></i><text>{\"efg\"}</text>", &none, "<i class=\"e\"></i>efg");
    same("<p><text>a</text><b class=\"e\">x</b></p>", &none, "<p>a<b class=\"e\">x</b></p>");
    same("<ul><li class=\"e\"><repeat each={l0}><p class=\"e\">{item.t}</p></repeat></li></ul>", &state(&[], &[], &[&["x"]]), "<ul><li class=\"e\"><p class=\"e\">x</p></li></ul>");
    same("<p><span class=\"e\"><text>{v0}</text></span></p>", &state(&[""], &[], &[]), "<p><span class=\"e\"></span></p>");
    same("<p><span class=\"e\"><text>{v0}</text></span></p>", &state(&["x"], &[], &[]), "<p><span class=\"e\">x</span></p>");
    // the browser's view: loose text before it, `b` is the first child
    let ui = build(&page("<p>a<b id=\"b\" class=\"e\">x</b></p><ul><li><p id=\"p\" class=\"e\">y</p></li></ul>"), None).unwrap();
    for sel in ["#b", "#p"] {
        let n = ui.select(sel).unwrap()[0];
        assert_eq!(ui.layout(n).unwrap().style.layout.padding.top, rf_layout::Dimension::Px(1.0), "{sel} is :first-child");
    }
}

/// The rows of a `<repeat>` keep the loose text of its template.
#[test]
fn rows_keep_their_loose_text() {
    same("<repeat each={l0}><i class=\"e\">a</i>, {item.t}<i class=\"e\">b</i></repeat>", &state(&[], &[], &[&["x", "y"]]), "<i class=\"e\">a</i>, x<i class=\"e\">b</i><i class=\"e\">a</i>, y<i class=\"e\">b</i>");
}

/// A value that comes in while the page runs has its spaces collapsed as
/// text written in the page has: runs of spaces are one, and a space at
/// the start or the end of a line shows nothing.
#[test]
fn values_collapse_their_spaces() {
    same("<div>pre {v0} post</div>", &state(&[" a  b "], &[], &[]), "<div>pre a b post</div>");
    same("<b class=\"e\"><repeat each={l0}>{item.t}</repeat></b>", &state(&[], &[], &[&["cd ", "ef "]]), "<b class=\"e\">cd ef </b>");
    same("<span class=\"e ib\"><show when={s0}> h i </show></span>", &state(&[], &[true], &[]), "<span class=\"e ib\"> h i </span>");
    same("<repeat each={l0}> jk</repeat>", &state(&[], &[], &[&["", ""]]), " jk jk");
}

/// A `<show>` or a `<repeat>` that shows nothing is nothing: an element
/// with it is empty, no line is made for it, the margins around it
/// collapse, and in a grid it takes no cell.
#[test]
fn templates_that_show_nothing_are_nothing() {
    let empty = state(&[], &[false], &[&[]]);
    same("<b class=\"e\"><repeat each={l0}></repeat></b>", &empty, "<b class=\"e\"></b>");
    same("<ul class=\"e\"></ul><show when={s0}>ab</show><p class=\"e\"></p>", &empty, "<ul class=\"e\"></ul><p class=\"e\"></p>");
    same("<div class=\"gr\"><repeat each={l0}><b class=\"e\">x</b></repeat><i class=\"e\">y</i></div>", &empty, "<div class=\"gr\"><i class=\"e\">y</i></div>");
    // the white space next to it makes no line: the block after it starts
    // at the top (gap 608), in a span made a block and in a div, also with
    // the empty template in another one
    let some = state(&[], &[false, true], &[&[]]);
    for (twin, plain) in [
        ("<span class=\"bk\">\n  <show when={s0}><div class=\"w\">ab</div></show>\n  <show when={s1}><div class=\"w\">cd</div></show>\n</span>", "<span class=\"bk\"><div class=\"w\">cd</div></span>"),
        ("<span class=\"bk\"><repeat each={l0}><div class=\"w\">ab</div></repeat> <div class=\"w\">cd</div></span>", "<span class=\"bk\"><div class=\"w\">cd</div></span>"),
        ("<span class=\"bk\"><show when={s1}><show when={s0}><b>x</b></show> <repeat each={l0}><i>y</i></repeat></show> <show when={s1}><div class=\"w\">cd</div></show></span>", "<span class=\"bk\"><div class=\"w\">cd</div></span>"),
        ("<div class=\"k\"> <show when={s0}><b>x</b></show> <show when={s1}><div class=\"w\">cd</div></show> </div>", "<div class=\"k\"><div class=\"w\">cd</div></div>"),
        ("<span class=\"bk\"><show when={s1}><div class=\"w\">cd</div></show> <show when={s0}><div class=\"w\">ab</div></show></span>", "<span class=\"bk\"><div class=\"w\">cd</div></span>"),
    ] {
        same(twin, &some, plain);
    }
}


// Hardening for gaps 150 and 151: blocks and boxes in templates among
// text. Kept apart from the generator above: [`Gen::hard_node`] adds
// nodes only when `Gen::hard` is set, and its own test runs them.

const SVG_BOX: &str = "<svg width=\"12\" height=\"12\" viewBox=\"0 0 12 12\"><rect width=\"12\" height=\"12\"/></svg>";
const IMG_BOX: &str = "<img src=\"none.png\" alt=\"\">";
/// Nodes that are not shown: in a line they take no room and make none.
const HIDDEN: &[&str] = &["<input type=\"text\" hidden>", "<span class=\"e\" hidden>gone </span>", "<b class=\"e\" style=\"display: none\">gone </b>", "<span class=\"e\" hidden=\"until-found\">gone </span>"];

impl Gen<'_> {
    /// A node of the hardening cases for the context `ctx`, if it has one:
    /// a bare show or repeat of blocks (a div, a span made a block or a
    /// centred fit-content block) and words among text, a span in a show
    /// with an svg, an img or an inline-block at
    /// its start, middle or end, a node that is hidden (the `hidden`
    /// attribute, `display: none`; gap 200), a flex row with baseline
    /// alignment and templates that may show nothing as its first and
    /// last children.
    fn hard_node(&mut self, ctx: Ctx, depth: usize) -> Option<N> {
        let inline = match ctx {
            Ctx::Block | Ctx::Run => false,
            Ctx::Inline => true,
            _ => return None,
        };
        self.budget = self.budget.saturating_sub(1);
        // (a flex row only among blocks and text, not in a template: a
        // template of only it is a block, see the module docs)
        Some(match self.r.below(if ctx == Ctx::Block { 10 } else { 3 }) {
            0 => {
                // (with inline content beside the blocks: a template of
                // only blocks among text is a block, see the module docs)
                let mut kids: Vec<N> = (0..1 + self.r.below(2)).map(|_| self.block_kid(inline)).collect();
                let at = self.r.below(kids.len() + 1);
                let words = if self.r.chance(50) { N::Txt(self.words()) } else { N::El("b", self.class(&["k"]), vec![N::Txt(self.words())]) };
                kids.insert(at, words);
                self.hard_template(kids)
            }
            1 => {
                let span = self.boxed_span();
                self.hard_template(vec![span])
            }
            2 => N::Raw(HIDDEN[self.r.below(HIDDEN.len())]),
            3 => self.baseline_row(depth),
            4 => self.blank_between_row(),
            5 => self.empty_value_row(),
            6 => self.chip_after_block(),
            7 => self.lone_chip(),
            8 => self.blank_between_blocks(),
            _ => self.blocks_then_inline_rows(),
        })
    }

    /// A box with a repeat (or a show) alone in it whose rows are a block
    /// and inline content: the blocks stay blocks, the inline content is a
    /// line of its own after them (gap 400).
    fn blocks_then_inline_rows(&mut self) -> N {
        let block = N::El("div", "w".into(), vec![N::Txt(self.words())]);
        let words = N::El("b", self.class(&["k"]), vec![N::Txt(self.words().trim_start().to_string())]);
        let kids = if self.r.chance(70) { vec![block, words] } else { vec![words, block] };
        let template = self.hard_template(kids);
        N::El("div", "k".into(), vec![template])
    }

    /// A positioned box with an absolute span in a template that holds only
    /// an inline-flex chip centring its words: as high as the chip (gap 360).
    fn lone_chip(&mut self) -> N {
        let chip = N::El("span", "ifx".into(), vec![N::Txt(self.words().trim().to_string())]);
        let span = N::El("span", "e ab".into(), vec![chip]);
        let template = self.hard_template(vec![span]);
        // (padding: an empty box whose only content is an absolute box in a
        // template does not let margins through as the written-out one does,
        // see the module docs)
        N::El("div", "frp".into(), vec![template])
    }

    /// A positioned box with a positioned block, then an absolute span and
    /// a template: the span is painted over the block (gap 361; the hit
    /// tests see it).
    fn chip_after_block(&mut self) -> N {
        let chip = N::El("span", "e ab".into(), vec![N::Txt(self.words())]);
        // (no space at the start of the line after the absolute box: see the
        // module docs)
        let kid = N::El("b", self.class(&["k"]), vec![N::Txt(self.words().trim_start().to_string())]);
        let template = self.hard_template(vec![kid]);
        N::El("div", "fr".into(), vec![N::El("div", "sh".into(), Vec::new()), chip, template])
    }

    /// A flex or grid box of an element between two values that are often
    /// "": an empty value is no item (gap 321).
    fn empty_value_row(&mut self) -> N {
        let value = |g: &mut Self| {
            let k = g.st.vals.len();
            let v = if g.r.chance(50) { String::new() } else { g.words() };
            g.st.vals.push(v);
            g.st.blank.push(true);
            N::Mix(String::new(), k, String::new())
        };
        let first = value(self);
        let kid = N::El("span", self.class(&["k"]), vec![N::Txt(self.words())]);
        let last = value(self);
        N::El("div", if self.r.chance(50) { "fx" } else { "gr" }.into(), vec![first, kid, last])
    }

    /// A flex or grid box of templates of one element each with a space
    /// between them: while they show nothing the space is no item (gap 291).
    fn blank_between_row(&mut self) -> N {
        let mut kids = Vec::new();
        for i in 0..2 + self.r.below(2) {
            if i > 0 {
                kids.push(N::Txt(" ".into()));
            }
            let kid = N::El("span", self.class(&["k"]), vec![N::Txt(self.words())]);
            kids.push(self.hard_template(vec![kid]));
        }
        // (no `.e`: the parser takes the spaces alone in a box away, so the
        // written-out box would be `:empty`, which a browser's is not)
        N::El("div", if self.r.chance(50) { "fx" } else { "gr" }.into(), kids)
    }

    /// A block (a span with `display: block` or a div) of templates of one
    /// block each with white space between them: while a template shows
    /// nothing, the space next to it makes no line, and the next block
    /// starts at the top (gap 608).
    fn blank_between_blocks(&mut self) -> N {
        let mut kids = Vec::new();
        for i in 0..2 + self.r.below(2) {
            if i > 0 || self.r.chance(50) {
                kids.push(N::Txt(if self.r.chance(50) { " " } else { "\n  " }.into()));
            }
            let kid = N::El("div", "w".into(), vec![N::Txt(self.words())]);
            kids.push(self.hard_template(vec![kid]));
        }
        if self.r.chance(50) {
            kids.push(N::Txt(" ".into()));
        }
        // (no `.e`: the parser takes the spaces alone in a box away, so the
        // written-out box would be `:empty`, which a browser's is not)
        let (tag, c) = if self.r.chance(60) { ("span", "bk") } else { ("div", "k") };
        N::El(tag, c.into(), kids)
    }

    /// A show or a repeat of `kids`.
    fn hard_template(&mut self, kids: Vec<N>) -> N {
        if self.r.chance(60) {
            let k = self.st.shows.len();
            let on = self.r.chance(70);
            self.st.shows.push(on);
            N::Show(k, kids)
        } else {
            let k = self.st.lists.len();
            let n = self.r.below(4);
            let rows = (0..n).map(|i| self.row(i)).collect();
            self.st.lists.push(rows);
            N::Repeat(k, kids)
        }
    }

    /// A block-level child: a div (not in an inline), a span with
    /// `display: block`, or one that is a centred fit-content block. (With
    /// no margins above and below: see the module docs.)
    fn block_kid(&mut self, inline: bool) -> N {
        let words = vec![N::Txt(self.words())];
        match self.r.below(if inline { 2 } else { 3 }) {
            0 => N::El("span", "bk".into(), words),
            1 => N::El("span", "fc".into(), words),
            _ => N::El("div", if self.r.chance(50) { "w" } else { "k" }.into(), words),
        }
    }

    /// A span with words and a box (an svg, an img, an inline-block) at
    /// its start, in its middle or at its end.
    fn boxed_span(&mut self) -> N {
        let bx = match self.r.below(3) {
            0 => N::Raw(SVG_BOX),
            1 => N::Raw(IMG_BOX),
            _ => N::El("span", "e ib".into(), vec![N::Txt(self.words())]),
        };
        let kids = match self.r.below(3) {
            0 => vec![bx, N::Txt(self.words())],
            1 => vec![N::Txt(self.words()), bx, N::Txt(self.words())],
            _ => vec![N::Txt(self.words()), bx],
        };
        N::El("span", self.class(&["k"]), kids)
    }

    /// A flex row with `align-items: baseline` whose first and last
    /// children are templates that may show nothing.
    fn baseline_row(&mut self, depth: usize) -> N {
        let edge = |g: &mut Self| {
            let kid = N::El("b", g.class(&["k"]), vec![N::Txt(g.words())]);
            g.hard_template(vec![kid])
        };
        let mut kids = vec![edge(self)];
        for _ in 0..1 + self.r.below(2) {
            let c = self.class(&["k", "ib"]);
            let tag = if self.r.chance(50) { "span" } else { "div" };
            let words = if depth < 3 && self.r.chance(30) { self.inline_kids(depth) } else { vec![N::Txt(self.words())] };
            kids.push(N::El(tag, c, words));
        }
        kids.push(edge(self));
        N::El("div", self.class(&["k"]) + " fx bl", kids)
    }
}

/// The topmost node at points of the window (a grid over the page), each
/// as the element it is in (a template, an anonymous box, a text are no
/// elements): its type, classes and box; and the text of the page.
fn hits_and_text(ui: &Ui) -> (Vec<String>, String) {
    let ctx = ui.context();
    let skip = ["show", "repeat", "anonymous-text", "anonymous-span", "text"];
    let name = |n: NodeId| ctx.node(n).and_then(|n| ctx.registry().get(n.ty)).and_then(|t| ctx.atom_name(t.name)).unwrap_or_default();
    let element = |mut at: Option<NodeId>| {
        while let Some(n) = at {
            if !skip.contains(&&*name(n)) {
                break;
            }
            at = ctx.node(n).and_then(|n| n.parent);
        }
        let Some(n) = at else { return "nothing".to_string() };
        let class = match ctx.node(n).and_then(|k| k.get_set(atoms::CLASS)) {
            Some(Value::String(s)) => s.to_string(),
            _ => String::new(),
        };
        let r = ui.layout(n).map_or(rf_render::Rect::new(0.0, 0.0, 0.0, 0.0), |l| l.rect);
        let round = |v: f32| (v * 100.0).round() / 100.0;
        format!("{} {class:?} [{} {} {}x{}]", name(n), round(r.x), round(r.y), round(r.width), round(r.height))
    };
    let bottom = ctx.root().and_then(|r| ui.layout(r)).map_or(0.0, |l| l.rect.height).min(H);
    let mut hits = Vec::new();
    let mut y = 2.0;
    while y < bottom {
        let mut x = 3.0;
        while x < W {
            hits.push(format!("{x} {y}: {}", element(ui.node_at(x, y))));
            x += 11.0;
        }
        y += 6.0;
    }
    let text = ctx.root().map(|r| collapse(&ui.text_content(r)).trim().to_string()).unwrap_or_default();
    (hits, text)
}

/// The first difference of the hit tests or the text of the two pages.
fn differ_hits_and_text(a: &Ui, b: &Ui) -> Option<String> {
    let ((ha, ta), (hb, tb)) = (hits_and_text(a), hits_and_text(b));
    if ta != tb {
        return Some(format!("the text differs:\n  twin {ta:?}\n  written out {tb:?}"));
    }
    let (x, y) = ha.iter().zip(&hb).find(|(x, y)| x != y)?;
    Some(format!("hit tests differ:\n  twin {x}\n  written out {y}"))
}

/// The text at the end of each inline-block ends with its word, not a
/// space (see the module docs: the parser joins that space with one
/// after the box).
fn inline_blocks_end_in_words(kids: &mut [N]) {
    for n in kids {
        match n {
            N::El(_, c, k) => {
                if c.split(' ').any(|c| c == "ib")
                    && let Some(N::Txt(t)) = k.last_mut()
                {
                    t.truncate(t.trim_end().len());
                }
                inline_blocks_end_in_words(k);
            }
            N::Show(_, k) | N::Repeat(_, k) | N::ItemShow(k) => inline_blocks_end_in_words(k),
            _ => {}
        }
    }
}

/// Markup with the names of [`SVG_BOX`] and [`IMG_BOX`], loaded before
/// each page.
const PRELUDE: &str = "<link rel=\"preset\" href=\"html\" bindings><div><svg width=\"12\" height=\"12\" viewBox=\"0 0 12 12\"><rect width=\"12\" height=\"12\"/></svg><img src=\"none.png\" alt=\"\"/></div>";

/// Is there an inline element with nothing of its own in it, only
/// templates or nothing (as a reduced case can have)?
fn empty_inline(kids: &[N]) -> bool {
    kids.iter().any(|n| match n {
        N::El(tag, _, k) => (matches!(*tag, "span" | "b" | "i" | "em" | "a") && !k.iter().any(|c| matches!(c, N::Txt(_) | N::El(..) | N::Raw(_)))) || empty_inline(k),
        N::Show(_, k) | N::Repeat(_, k) | N::ItemShow(k) => empty_inline(k),
        _ => false,
    })
}

/// Blocks and boxes in templates among text (gaps 150, 151): the cases
/// of the random test with the nodes of [`Gen::hard_node`].
#[test]
fn blocks_and_boxes_in_templates_lay_out_as_the_html_written_out() {
    run_cases(0x0B10_C4B0_0E5E_0150, true);
}
