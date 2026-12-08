//! The structural difference of two captures of the same component: what a
//! new version of the web app added, removed, moved, and which classes,
//! texts and attributes changed. Since a port keeps the web's class names,
//! each line names a place in the port's RFML, and the list is the list of
//! edits that brings the port to the new version.

use crate::html::{self, Element, Node};
use std::collections::BTreeMap;
use std::fmt::Write as _;

#[derive(Clone, Debug)]
pub struct DiffOptions {
    /// Report changes of text.
    pub text: bool,
    /// Report changes of text that are only digits (a count, a clock, a date).
    pub numbers: bool,
    /// Attributes whose changes are not reported.
    pub ignore_attrs: Vec<String>,
    /// Compare the first row of a run of siblings of the same classes and
    /// shape (the rows of a list) and report only the change of the number
    /// of rows.
    pub fold_lists: bool,
    /// Print the RFML of each added element.
    pub snippets: bool,
}

impl Default for DiffOptions {
    fn default() -> Self {
        DiffOptions { text: true, numbers: false, ignore_attrs: vec!["data-scroll".into()], fold_lists: true, snippets: true }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    Added { path: String, rfml: String, elements: usize },
    Removed { path: String, elements: usize },
    Moved { from: String, to: String },
    Tag { path: String, old: String, new: String },
    Classes { path: String, added: Vec<String>, removed: Vec<String> },
    Text { path: String, old: String, new: String },
    Attr { path: String, name: String, old: Option<String>, new: Option<String> },
    Rows { path: String, old: usize, new: usize },
    /// An `svg` whose drawing (its paths, their attributes) changed.
    Drawing { path: String },
}

/// A node prepared for the comparison.
#[derive(Clone, Debug)]
struct T {
    tag: String,
    /// Sorted, for the comparison.
    classes: Vec<String>,
    /// As written, for the path.
    written: Vec<String>,
    attrs: BTreeMap<String, String>,
    /// The node's own text (its text children), white space collapsed.
    text: String,
    kids: Vec<T>,
    /// The rows a folded run had (1: not folded).
    rows: usize,
    /// The shape: tag, classes and the shapes of the children.
    shape: u64,
    /// The key and the start of the text inside: it tells apart siblings of
    /// the same classes (the sections of a page, each with its heading).
    strong: String,
    /// An `svg` is one drawing: its inside is not compared node by node.
    drawing: u64,
    el: Element,
}

impl T {
    fn key(&self) -> String {
        let mut k = self.tag.clone();
        for c in &self.classes {
            k.push('.');
            k.push_str(c);
        }
        k
    }

    fn label(&self) -> String {
        let mut k = self.tag.clone();
        for c in self.written.iter().take(3) {
            k.push('.');
            k.push_str(c);
        }
        k
    }

    fn size(&self) -> usize {
        1 + self.kids.iter().map(T::size).sum::<usize>()
    }
}

/// Generated ids (React's `useId`: `_r_1_`, `:r1:`) change from run to
/// run: they are written as `#`.
fn normalize_ids(v: &str) -> String {
    let mut out = String::new();
    let mut rest = v;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("_r_") {
            let end = r.find('_').map(|e| e + 1).unwrap_or(r.len());
            out.push('#');
            rest = &r[end..];
        } else if let Some(r) = rest.strip_prefix(":r").filter(|r| r.contains(':')) {
            let end = r.find(':').unwrap() + 1;
            out.push('#');
            rest = &r[end..];
        } else {
            let c = rest.chars().next().unwrap();
            out.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}

fn prepare(e: &Element, opts: &DiffOptions) -> T {
    let written: Vec<String> = e.classes().iter().map(|c| c.to_string()).collect();
    let mut classes = written.clone();
    classes.sort();
    classes.dedup();
    let attrs = e.attrs.iter().filter(|(n, _)| n != "class" && !opts.ignore_attrs.contains(n)).map(|(n, v)| (n.clone(), normalize_ids(v))).collect();
    let text = html::collapse(&e.children.iter().filter_map(|n| if let Node::Text(t) = n { Some(t.as_str()) } else { None }).collect::<Vec<_>>().join(" "));
    let svg = e.tag == "svg";
    let mut kids: Vec<T> = if svg { Vec::new() } else { e.elements().map(|k| prepare(k, opts)).collect() };
    let drawing = if svg {
        let mut h = Fnv::new();
        hash_nodes(&e.children, &mut h);
        h.finish()
    } else {
        0
    };
    if opts.fold_lists {
        let mut folded: Vec<T> = Vec::new();
        for k in kids {
            match folded.last_mut() {
                // rows of a list have the same shape; sections with other contents do not
                Some(last) if last.key() == k.key() && last.shape == k.shape => last.rows += 1,
                _ => folded.push(k),
            }
        }
        kids = folded;
    }
    let mut h = Fnv::new();
    h.write(e.tag.as_bytes());
    for c in &classes {
        h.write(b".");
        h.write(c.as_bytes());
    }
    for k in &kids {
        h.write(&k.shape.to_le_bytes());
    }
    // the first text inside: a section's heading, a row's label
    let inside: String = squash_digits(&first_text(&e.children)).chars().take(40).collect();
    let mut t = T { tag: e.tag.clone(), classes, written, attrs, text, kids, rows: 1, shape: h.finish(), strong: String::new(), drawing, el: e.clone() };
    t.strong = format!("{}|{inside}", t.key());
    t
}

/// The first text that is not white space, inside the nodes.
fn first_text(nodes: &[Node]) -> String {
    for n in nodes {
        match n {
            Node::Text(t) if !t.trim().is_empty() => return html::collapse(t),
            Node::Element(e) => {
                let t = first_text(&e.children);
                if !t.is_empty() {
                    return t;
                }
            }
            _ => {}
        }
    }
    String::new()
}

fn hash_nodes(nodes: &[Node], h: &mut Fnv) {
    for n in nodes {
        match n {
            Node::Element(e) => {
                h.write(e.tag.as_bytes());
                for (k, v) in &e.attrs {
                    h.write(k.as_bytes());
                    h.write(v.as_bytes());
                }
                hash_nodes(&e.children, h);
                h.write(b"/");
            }
            Node::Text(t) => h.write(t.trim().as_bytes()),
            Node::Comment(_) => {}
        }
    }
}

/// Digits as one `0` a run: "3 of 12" is "0 of 0".
fn squash_digits(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        let c = if c.is_ascii_digit() { '0' } else { c };
        if c == '0' && out.ends_with('0') {
            continue;
        }
        out.push(c);
    }
    out
}

struct Fnv(u64);

impl Fnv {
    fn new() -> Fnv {
        Fnv(0xcbf29ce484222325)
    }
    fn write(&mut self, b: &[u8]) {
        for x in b {
            self.0 ^= *x as u64;
            self.0 = self.0.wrapping_mul(0x100000001b3);
        }
    }
    fn finish(&self) -> u64 {
        self.0
    }
}

/// The changes from `old` to `new`.
pub fn diff(old: &[Node], new: &[Node], opts: &DiffOptions) -> Vec<Change> {
    let roots = |nodes: &[Node]| -> Vec<T> { nodes.iter().filter_map(|n| if let Node::Element(e) = n { Some(prepare(e, opts)) } else { None }).collect() };
    let (a, b) = (roots(old), roots(new));
    let mut d = Differ { opts, changes: Vec::new(), removed: Vec::new(), added: Vec::new(), inside_removed: Vec::new() };
    d.children(&a, &b, "");
    d.moves();
    d.changes
}

struct Differ<'a> {
    opts: &'a DiffOptions,
    changes: Vec<Change>,
    /// (index into changes, shape) of removed and added subtrees.
    removed: Vec<(usize, u64)>,
    added: Vec<(usize, u64)>,
    /// The subtrees inside removed ones: (path, shape).
    inside_removed: Vec<(String, u64)>,
}

/// The paths and shapes of the subtrees inside `t`.
fn subtrees(t: &T, path: &str, out: &mut Vec<(String, u64)>) {
    let labels = labels(&t.kids);
    for (k, l) in t.kids.iter().zip(labels) {
        let p = join(path, &l);
        out.push((p.clone(), k.shape));
        subtrees(k, &p, out);
    }
}

fn join(parent: &str, label: &str) -> String {
    if parent.is_empty() { label.to_string() } else { format!("{parent} > {label}") }
}

/// The labels of a list of siblings, with `:nth(k)` where a label repeats.
fn labels(kids: &[T]) -> Vec<String> {
    let mut count: BTreeMap<String, usize> = BTreeMap::new();
    for k in kids {
        *count.entry(k.label()).or_default() += 1;
    }
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    kids.iter()
        .map(|k| {
            let l = k.label();
            if count[&l] > 1 {
                let n = seen.entry(l.clone()).or_default();
                *n += 1;
                format!("{l}:nth({n})")
            } else {
                l
            }
        })
        .collect()
}

impl Differ<'_> {
    fn children(&mut self, a: &[T], b: &[T], path: &str) {
        let la = labels(a);
        let lb = labels(b);
        let ia: Vec<usize> = (0..a.len()).collect();
        let ib: Vec<usize> = (0..b.len()).collect();
        self.align(a, b, &ia, &ib, &la, &lb, path, true);
    }

    /// Lines up siblings: first by their classes and the text inside (so
    /// sections that changed places still meet), then what is left by
    /// their classes alone, then the rest in [`Differ::gap`].
    #[allow(clippy::too_many_arguments)]
    fn align(&mut self, a: &[T], b: &[T], ia: &[usize], ib: &[usize], la: &[String], lb: &[String], path: &str, strong: bool) {
        let key = |t: &T| if strong { t.strong.clone() } else { t.key() };
        let ka: Vec<String> = ia.iter().map(|&i| key(&a[i])).collect();
        let kb: Vec<String> = ib.iter().map(|&j| key(&b[j])).collect();
        let (n, m) = (ia.len(), ib.len());
        let mut lcs = vec![vec![0u32; m + 1]; n + 1];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                lcs[i][j] = if ka[i] == kb[j] { lcs[i + 1][j + 1] + 1 } else { lcs[i + 1][j].max(lcs[i][j + 1]) };
            }
        }
        let (mut i, mut j) = (0, 0);
        let mut gap_a: Vec<usize> = Vec::new();
        let mut gap_b: Vec<usize> = Vec::new();
        let flush = |d: &mut Self, ga: &mut Vec<usize>, gb: &mut Vec<usize>| {
            if strong {
                d.align(a, b, ga, gb, la, lb, path, false);
            } else {
                d.gap(a, b, ga, gb, la, lb, path);
            }
            ga.clear();
            gb.clear();
        };
        while i < n || j < m {
            if i < n && j < m && ka[i] == kb[j] {
                flush(self, &mut gap_a, &mut gap_b);
                let (x, y) = (ia[i], ib[j]);
                self.node(&a[x], &b[y], &join(path, &lb[y]));
                i += 1;
                j += 1;
            } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
                gap_b.push(ib[j]);
                j += 1;
            } else {
                gap_a.push(ia[i]);
                i += 1;
            }
        }
        flush(self, &mut gap_a, &mut gap_b);
    }

    /// Nodes between two matched pairs: pairs of the same tag whose classes
    /// overlap are one node that changed; the rest was removed or added.
    #[allow(clippy::too_many_arguments)]
    fn gap(&mut self, a: &[T], b: &[T], ga: &[usize], gb: &[usize], la: &[String], lb: &[String], path: &str) {
        let mut used = vec![false; gb.len()];
        let mut left = Vec::new();
        for &x in ga {
            let best = gb.iter().enumerate().filter(|(k, _)| !used[*k]).filter(|(_, y)| b[**y].tag == a[x].tag).map(|(k, &y)| (k, y, jaccard(&a[x].classes, &b[y].classes))).max_by(|p, q| p.2.total_cmp(&q.2));
            match best {
                Some((k, y, s)) if s >= 0.34 || (ga.len() == 1 && gb.len() == 1) => {
                    used[k] = true;
                    self.node(&a[x], &b[y], &join(path, &lb[y]));
                }
                _ => left.push(x),
            }
        }
        // a lone pair of different tags with the same classes: the tag changed
        let free_b: Vec<usize> = gb.iter().enumerate().filter(|(k, _)| !used[*k]).map(|(_, &y)| y).collect();
        if left.len() == 1 && free_b.len() == 1 && !a[left[0]].classes.is_empty() && a[left[0]].classes == b[free_b[0]].classes {
            let (x, y) = (left[0], free_b[0]);
            let p = join(path, &lb[y]);
            self.changes.push(Change::Tag { path: p.clone(), old: a[x].tag.clone(), new: b[y].tag.clone() });
            self.node(&a[x], &b[y], &p);
            return;
        }
        for x in left {
            self.removed.push((self.changes.len(), a[x].shape));
            subtrees(&a[x], &join(path, &la[x]), &mut self.inside_removed);
            self.changes.push(Change::Removed { path: join(path, &la[x]), elements: a[x].size() * a[x].rows });
        }
        for y in free_b {
            let rfml = if self.opts.snippets { snippet(&b[y].el) } else { String::new() };
            self.added.push((self.changes.len(), b[y].shape));
            self.changes.push(Change::Added { path: join(path, &lb[y]), rfml, elements: b[y].size() * b[y].rows });
        }
    }

    fn node(&mut self, a: &T, b: &T, path: &str) {
        if a.classes != b.classes {
            let added: Vec<String> = b.classes.iter().filter(|c| !a.classes.contains(c)).cloned().collect();
            let removed: Vec<String> = a.classes.iter().filter(|c| !b.classes.contains(c)).cloned().collect();
            self.changes.push(Change::Classes { path: path.to_string(), added, removed });
        }
        let names: std::collections::BTreeSet<&String> = a.attrs.keys().chain(b.attrs.keys()).collect();
        for name in names {
            let (x, y) = (a.attrs.get(name), b.attrs.get(name));
            if x != y {
                self.changes.push(Change::Attr { path: path.to_string(), name: name.clone(), old: x.cloned(), new: y.cloned() });
            }
        }
        if self.opts.text && a.text != b.text && (self.opts.numbers || !only_numbers_differ(&a.text, &b.text)) {
            self.changes.push(Change::Text { path: path.to_string(), old: a.text.clone(), new: b.text.clone() });
        }
        if a.drawing != b.drawing {
            self.changes.push(Change::Drawing { path: path.to_string() });
        }
        if a.rows != b.rows {
            self.changes.push(Change::Rows { path: path.to_string(), old: a.rows, new: b.rows });
        }
        self.children(&a.kids, &b.kids, path);
    }

    /// A removed subtree and an added one of the same shape: it moved.
    fn moves(&mut self) {
        let mut gone = Vec::new();
        for &(ri, shape) in &self.removed {
            if let Some(pos) = self.added.iter().position(|&(_, s)| s == shape) {
                let (ai, _) = self.added.remove(pos);
                let (Change::Removed { path: from, .. }, Change::Added { path: to, .. }) = (&self.changes[ri], &self.changes[ai]) else { continue };
                let moved = Change::Moved { from: from.clone(), to: to.clone() };
                self.changes[ri] = moved;
                gone.push(ai);
            }
        }
        // a piece of a removed subtree that is added elsewhere: it moved
        // out before its old parent went
        for &(ai, shape) in &self.added {
            if let Some((from, _)) = self.inside_removed.iter().find(|(_, s)| *s == shape)
                && let Change::Added { path: to, .. } = &self.changes[ai]
            {
                self.changes[ai] = Change::Moved { from: from.clone(), to: to.clone() };
            }
        }
        gone.sort_unstable();
        for i in gone.into_iter().rev() {
            self.changes.remove(i);
        }
    }
}

fn jaccard(a: &[String], b: &[String]) -> f32 {
    if a.is_empty() && b.is_empty() {
        return 1.0;
    }
    let both = a.iter().filter(|c| b.contains(c)).count();
    let any = a.len() + b.len() - both;
    both as f32 / any as f32
}

/// "3 of 5 done" and "4 of 6 done": the same words, other numbers.
fn only_numbers_differ(a: &str, b: &str) -> bool {
    let strip = |s: &str| s.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect::<String>();
    let squash = |s: String| {
        let mut out = String::new();
        for c in s.chars() {
            if c == '0' && out.ends_with('0') {
                continue;
            }
            out.push(c);
        }
        out
    };
    squash(strip(a)) == squash(strip(b))
}

/// The RFML of an added element, as captured.
fn snippet(e: &Element) -> String {
    let out = crate::convert::convert(&[Node::Element(e.clone())], &crate::convert::Options::default());
    out.rfml.lines().skip(1).collect::<Vec<_>>().join("\n")
}

/// A value cut to `n` characters.
fn cut(t: &str, n: usize) -> String {
    if t.chars().count() > n { format!("{}...", t.chars().take(n.saturating_sub(3)).collect::<String>()) } else { t.to_string() }
}

/// A path by the tag and the first class of each step, without `:nth(k)`:
/// the same place in each row of a list, or each icon of a kind
/// (`svg.icon.icon-Bell` and `svg.icon.icon-Mail` are both `svg.icon`).
fn place(path: &str) -> String {
    path.split(" > ")
        .map(|step| {
            let step = step.split(":nth(").next().unwrap_or(step);
            let mut parts = step.split('.');
            let tag = parts.next().unwrap_or("");
            match parts.next() {
                Some(class) => format!("{tag}.{class}"),
                None => tag.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" > ")
}

fn line(c: &Change, path_of: &dyn Fn(&str) -> String, max_lines: usize) -> String {
    let mut s = String::new();
    let q = |t: &str| format!("\"{}\"", cut(t, 80));
    let opt = |t: &Option<String>| t.as_deref().map(q).unwrap_or_else(|| "(none)".into());
    let plural = |n: usize| if n == 1 { "" } else { "s" };
    match c {
        Change::Added { path, rfml, elements } => {
            let _ = writeln!(s, "+ {}  added ({elements} element{})", path_of(path), plural(*elements));
            let lines: Vec<&str> = rfml.lines().collect();
            for l in lines.iter().take(max_lines) {
                let _ = writeln!(s, "      {}", cut(l, 160));
            }
            if lines.len() > max_lines {
                let _ = writeln!(s, "      ... ({} more lines)", lines.len() - max_lines);
            }
        }
        Change::Removed { path, elements } => {
            let _ = writeln!(s, "- {}  removed ({elements} element{})", path_of(path), plural(*elements));
        }
        Change::Moved { from, to } => {
            let _ = writeln!(s, "> {}  moved to  {}", path_of(from), path_of(to));
        }
        Change::Tag { path, old, new } => {
            let _ = writeln!(s, "~ {}  tag <{old}> is now <{new}>", path_of(path));
        }
        Change::Classes { path, added, removed } => {
            let mut parts = Vec::new();
            parts.extend(added.iter().map(|c| format!("+{c}")));
            parts.extend(removed.iter().map(|c| format!("-{c}")));
            let _ = writeln!(s, "~ {}  class {}", path_of(path), parts.join(" "));
        }
        Change::Text { path, old, new } => {
            let _ = writeln!(s, "~ {}  text {} is now {}", path_of(path), q(old), q(new));
        }
        Change::Attr { path, name, old, new } => {
            let _ = writeln!(s, "~ {}  [{name}] {} is now {}", path_of(path), opt(old), opt(new));
        }
        Change::Rows { path, old, new } => {
            let _ = writeln!(s, "# {}  rows {old} -> {new} (data, not design: not an edit)", path_of(path));
        }
        Change::Drawing { path } => {
            let _ = writeln!(s, "~ {}  the drawing changed (its paths)", path_of(path));
        }
    }
    s
}

/// The changes as text, one a line (and the RFML of added elements, cut
/// to `max_lines` lines each). The same change in several rows of a list
/// is one line, with the number of places.
pub fn print(changes: &[Change], max_lines: usize) -> String {
    let mut groups: Vec<(String, String, usize)> = Vec::new();
    for c in changes {
        let key = line(c, &place, max_lines);
        match groups.iter_mut().find(|g| g.0 == key) {
            Some(g) => g.2 += 1,
            None => groups.push((key, line(c, &|p: &str| p.to_string(), max_lines), 1)),
        }
    }
    let mut s = String::new();
    for (_, text, n) in &groups {
        if *n > 1 {
            let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
            let _ = writeln!(s, "{first}  (and {} more place{} like it)", n - 1, if *n == 2 { "" } else { "s" });
            s.push_str(rest);
        } else {
            s.push_str(text);
        }
    }
    let count = |f: fn(&Change) -> bool| changes.iter().filter(|c| f(c)).count();
    let _ = writeln!(
        s,
        "{} added, {} removed, {} moved, {} changed",
        count(|c| matches!(c, Change::Added { .. })),
        count(|c| matches!(c, Change::Removed { .. })),
        count(|c| matches!(c, Change::Moved { .. })),
        count(|c| matches!(c, Change::Tag { .. } | Change::Classes { .. } | Change::Text { .. } | Change::Attr { .. } | Change::Drawing { .. })),
    );
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(a: &str, b: &str) -> Vec<Change> {
        diff(&html::parse(a), &html::parse(b), &DiffOptions { snippets: false, ..DiffOptions::default() })
    }

    #[test]
    fn the_same_capture_has_no_change() {
        let a = r#"<div class="app"><h1>Tasks</h1><ul class="tasks"><li class="task">a</li></ul></div>"#;
        assert!(run(a, a).is_empty());
    }

    #[test]
    fn added_removed_and_changed() {
        let a = r#"<div class="app"><h1 class="title">Tasks</h1><p class="count">1 of 2</p><form class="add"><button>Add</button></form></div>"#;
        let b = r#"<div class="app"><h1 class="title big">Tasks</h1><form class="add"><button aria-label="Add a task">Add task</button></form><footer class="foot"><a>Help</a></footer></div>"#;
        let c = run(a, b);
        assert!(c.contains(&Change::Classes { path: "div.app > h1.title.big".into(), added: vec!["big".into()], removed: vec![] }), "{c:#?}");
        assert!(c.contains(&Change::Removed { path: "div.app > p.count".into(), elements: 1 }), "{c:#?}");
        assert!(c.contains(&Change::Text { path: "div.app > form.add > button".into(), old: "Add".into(), new: "Add task".into() }), "{c:#?}");
        assert!(c.contains(&Change::Attr { path: "div.app > form.add > button".into(), name: "aria-label".into(), old: None, new: Some("Add a task".into()) }), "{c:#?}");
        assert!(matches!(c.iter().find(|x| matches!(x, Change::Added { .. })), Some(Change::Added { path, elements: 2, .. }) if path == "div.app > footer.foot"), "{c:#?}");
    }

    #[test]
    fn a_moved_subtree() {
        let a = r#"<div class="app"><p class="count">3</p><main class="body"><i></i></main></div>"#;
        let b = r#"<div class="app"><main class="body"><i></i><p class="count">3</p></main></div>"#;
        let c = run(a, b);
        assert_eq!(c, vec![Change::Moved { from: "div.app > p.count".into(), to: "div.app > main.body > p.count".into() }]);
    }

    #[test]
    fn rows_of_a_list_are_data() {
        let a = r#"<ul class="l"><li class="r">a</li><li class="r">b</li></ul>"#;
        let b = r#"<ul class="l"><li class="r">a</li><li class="r">b</li><li class="r">c</li></ul>"#;
        assert_eq!(run(a, b), vec![Change::Rows { path: "ul.l > li.r".into(), old: 2, new: 3 }]);
    }

    #[test]
    fn sections_that_changed_places_still_meet() {
        let a = r#"<main><section class="s"><h2>Look</h2><p class="x">a</p></section><section class="s"><h2>Help</h2><p class="y">b</p></section></main>"#;
        let b = r#"<main><section class="s"><h2>Help</h2><p class="y">b</p></section><section class="s"><h2>Look</h2><p class="x">a</p></section></main>"#;
        let c = run(a, b);
        assert!(c.iter().all(|x| !matches!(x, Change::Text { .. })), "{c:#?}");
    }

    #[test]
    fn an_svg_is_one_drawing_and_repeats_are_grouped() {
        let a = r#"<ul class="l"><li class="r"><b>1</b><svg class="i"><path d="M0"></path></svg></li><li class="r"><i>2</i><svg class="i"><path d="M0"></path></svg></li></ul>"#;
        let b = r#"<ul class="l"><li class="r"><b>1</b><svg class="i"><path d="M1"></path></svg></li><li class="r"><i>2</i><svg class="i"><path d="M1"></path></svg></li></ul>"#;
        let c = run(a, b);
        assert_eq!(c.len(), 2, "{c:#?}");
        assert!(matches!(&c[0], Change::Drawing { .. }));
        let text = print(&c, 4);
        assert!(text.contains("the drawing changed (its paths)  (and 1 more place like it)"), "{text}");
    }

    #[test]
    fn generated_ids_and_numbers_are_noise() {
        let a = r#"<label id="_r_1_-l">2 left</label>"#;
        let b = r#"<label id="_r_7_-l">5 left</label>"#;
        assert!(run(a, b).is_empty());
    }
}
