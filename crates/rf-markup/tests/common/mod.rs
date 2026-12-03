//! A small Vec-based element tree implementing `rf_markup::Element`.
#![allow(dead_code)]

use rf_markup::{AttrValue, Document, Element, NodeKind};

#[derive(Default)]
pub struct Node {
    pub tag: String,
    pub id: Option<String>,
    pub classes: Vec<String>,
    pub attrs: Vec<(String, String)>,
    pub parent: Option<usize>,
    pub children: Vec<usize>,
    pub state: u32,
    /// The component node this one is inside of (scoped styles).
    pub host: Option<usize>,
    /// Non-zero for component nodes: the scope of their inside.
    pub type_scope: u32,
    /// The element name it was written with, when not `tag` (`Element::tag_alias`).
    pub alias: Option<String>,
}

#[derive(Default)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub roots: Vec<usize>,
    /// When false, `attr("class")` returns None (tests the `has_class` path).
    pub expose_class_attr: bool,
    /// When true, the elements know which names the tree has
    /// (`Element::document_may_have`) and keep the rule states
    /// (`Element::rule_states`).
    pub knows_names: bool,
    pub rule_states: std::cell::RefCell<Vec<u8>>,
    /// How often an element was asked for a name.
    pub names_asked: std::cell::Cell<usize>,
}

impl Tree {
    pub fn new() -> Tree {
        Tree { expose_class_attr: true, ..Tree::default() }
    }

    /// Add an element. `classes` is space separated.
    pub fn add(&mut self, parent: Option<usize>, tag: &str, id: Option<&str>, classes: &str) -> usize {
        let i = self.nodes.len();
        self.nodes.push(Node {
            tag: tag.to_string(),
            id: id.map(str::to_string),
            classes: classes.split_whitespace().map(str::to_string).collect(),
            attrs: if classes.trim().is_empty() { vec![] } else { vec![("class".into(), classes.into())] },
            parent,
            ..Node::default()
        });
        match parent {
            Some(p) => self.nodes[p].children.push(i),
            None => self.roots.push(i),
        }
        i
    }

    pub fn set_attr(&mut self, i: usize, name: &str, value: &str) {
        self.nodes[i].attrs.push((name.to_string(), value.to_string()));
    }

    pub fn el(&self, i: usize) -> El<'_> {
        El { t: self, i }
    }

    /// Build from parsed markup (elements only). Returns the tree and a map
    /// from document node index to tree index.
    pub fn from_doc(doc: &Document) -> (Tree, Vec<Option<usize>>) {
        let mut t = Tree::new();
        let mut map = vec![None; doc.nodes.len()];
        for (i, n) in doc.nodes.iter().enumerate() {
            let NodeKind::Element { tag, attrs } = &n.kind else { continue };
            let parent = n.parent.and_then(|p| map[p]);
            let get = |name: &str| {
                attrs.iter().find(|a| a.name == name).map(|a| match &a.value {
                    AttrValue::String(s) => s.clone(),
                    AttrValue::Flag => String::new(),
                    AttrValue::Binding(b) => b.clone(),
                })
            };
            let id = get("id");
            let class = get("class").unwrap_or_default();
            let ti = t.add(parent, tag, id.as_deref(), &class);
            for a in attrs.iter().filter(|a| a.name != "id" && a.name != "class") {
                let v = match &a.value {
                    AttrValue::String(s) | AttrValue::Binding(s) => s.clone(),
                    AttrValue::Flag => String::new(),
                };
                t.set_attr(ti, &a.name, &v);
            }
            map[i] = Some(ti);
        }
        (t, map)
    }
}

#[derive(Clone, Copy)]
pub struct El<'a> {
    pub t: &'a Tree,
    pub i: usize,
}

impl El<'_> {
    fn node(&self) -> &Node {
        &self.t.nodes[self.i]
    }
    /// The element's siblings (itself included) and its place among them.
    fn siblings(&self) -> (&[usize], usize) {
        let sibs = match self.node().parent {
            Some(p) => &self.t.nodes[p].children,
            None => &self.t.roots,
        };
        (sibs, sibs.iter().position(|&s| s == self.i).unwrap_or(0))
    }
}

impl Element for El<'_> {
    fn tag(&self) -> &str {
        &self.node().tag
    }
    fn tag_alias(&self) -> Option<&str> {
        self.node().alias.as_deref()
    }
    fn id(&self) -> Option<&str> {
        self.node().id.as_deref()
    }
    fn has_class(&self, class: &str) -> bool {
        self.node().classes.iter().any(|c| c == class)
    }
    fn attr(&self, name: &str) -> Option<&str> {
        let n = self.node();
        match name {
            "id" => n.id.as_deref(),
            "class" if !self.t.expose_class_attr => None,
            _ => n.attrs.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str()),
        }
    }
    fn parent(&self) -> Option<Self> {
        self.node().parent.map(|p| El { t: self.t, i: p })
    }
    fn document_may_have(&self, kind: rf_markup::Name, name: &str) -> bool {
        if !self.t.knows_names {
            return true;
        }
        self.t.names_asked.set(self.t.names_asked.get() + 1);
        self.t.nodes.iter().any(|n| match kind {
            rf_markup::Name::Tag => n.tag.eq_ignore_ascii_case(name),
            rf_markup::Name::Id => n.id.as_deref() == Some(name),
            rf_markup::Name::Class => n.classes.iter().any(|c| c == name),
            rf_markup::Name::Attr => n.attrs.iter().any(|(k, _)| k == name),
        })
    }
    /// (the cascade asks for the names a rule needs by their hashes)
    fn document_may_have_hash(&self, hash: u32) -> bool {
        use rf_markup::{Name, name_hash};
        if !self.t.knows_names {
            return true;
        }
        self.t.names_asked.set(self.t.names_asked.get() + 1);
        self.t.nodes.iter().any(|n| {
            name_hash(Name::Tag, &n.tag) == hash
                || n.id.as_deref().is_some_and(|i| name_hash(Name::Id, i) == hash)
                || n.classes.iter().any(|c| name_hash(Name::Class, c) == hash)
                || n.attrs.iter().any(|(k, _)| name_hash(Name::Attr, k) == hash)
        })
    }
    fn rule_states(&self) -> Option<&std::cell::RefCell<Vec<u8>>> {
        self.t.knows_names.then_some(&self.t.rule_states)
    }
    fn sibling_position(&self) -> (usize, usize) {
        let sibs = match self.node().parent {
            Some(p) => &self.t.nodes[p].children,
            None => &self.t.roots,
        };
        // (as the trait asks: `::before` and `::after` nodes are no siblings)
        let el = |s: &&usize| !matches!(self.t.nodes[**s].tag.as_str(), "pseudo-before" | "pseudo-after");
        (sibs.iter().filter(el).position(|&s| s == self.i).unwrap_or(0), sibs.iter().filter(el).count())
    }
    fn prev_sibling(&self) -> Option<Self> {
        let (sibs, i) = self.siblings();
        Some(El { t: self.t, i: *sibs.get(i.checked_sub(1)?)? })
    }
    fn next_sibling(&self) -> Option<Self> {
        let (sibs, i) = self.siblings();
        Some(El { t: self.t, i: *sibs.get(i + 1)? })
    }
    fn first_child(&self) -> Option<Self> {
        self.node().children.first().map(|&c| El { t: self.t, i: c })
    }
    fn state(&self) -> u32 {
        self.node().state
    }
    fn host(&self) -> Option<Self> {
        self.node().host.map(|h| El { t: self.t, i: h })
    }
    fn type_scope(&self) -> u32 {
        self.node().type_scope
    }
}
