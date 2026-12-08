//! Locators: how a test names the elements it works with.
//!
//! A [`Locator`] is only a description (a CSS selector, a role and a name,
//! a text, an id). It is resolved each time it is used, so one locator
//! keeps working after the tree changes: a popup opens, a list scrolls and
//! makes new rows.

use renderfi::{AccessNode, NodeId, Rect, Ui, Value, atoms};
use std::cell::OnceCell;
use std::fmt;

/// Elements found by a CSS selector list: `css(".row > text")`, `css("#save")`.
/// State pseudo-classes see the current state (`css("menu-item:hover")`).
pub fn css(selectors: &str) -> Locator {
    Locator::new(Query::Css(selectors.into()))
}

/// Elements of an accessibility role: `role("button").name("Save")`. The
/// roles are the ones `Ui::dump_accessibility` shows (button, checkbox,
/// textbox, menuitem, tab, option, ...). Parts inside native widgets that
/// report their own accessibility nodes are found too.
pub fn role(role: &str) -> Locator {
    Locator::new(Query::Role(role.into()))
}

/// Text nodes whose text (translated, trimmed) is exactly `text`: the text
/// as it is shown, or as it is written before `text-transform` (like
/// Playwright's `getByText`, which reads the DOM text). So `text("Sign up")`
/// and `text("SIGN UP")` both find a node with `text-transform: uppercase`.
pub fn text(text: &str) -> Locator {
    Locator::new(Query::Text(Match::Exact(text.into())))
}

/// Text nodes whose text contains `text`: as shown, or as written (see [`text`]).
pub fn text_contains(text: &str) -> Locator {
    Locator::new(Query::Text(Match::Contains(text.into())))
}

/// The elements whose `id` property is `id` (any characters, no CSS escaping).
pub fn id(id: &str) -> Locator {
    Locator::new(Query::Id(id.into()))
}

/// One node the test already has.
pub fn node(node: NodeId) -> Locator {
    Locator::new(Query::Node(node))
}

/// A description of some elements, resolved when used. Build one with
/// [`css`], [`role`], [`text`], [`id`] or [`node`], then narrow it down.
#[derive(Clone, Debug, PartialEq)]
pub struct Locator {
    steps: Vec<Step>,
    offset: Option<(f32, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
struct Step {
    query: Query,
    filters: Vec<Filter>,
    pick: Option<Pick>,
}

#[derive(Clone, Debug, PartialEq)]
enum Query {
    Css(String),
    Role(String),
    Text(Match),
    Id(String),
    Node(NodeId),
}

#[derive(Clone, Debug, PartialEq)]
enum Match {
    Exact(String),
    Contains(String),
}

impl Match {
    fn test(&self, s: &str) -> bool {
        match self {
            Match::Exact(t) => s.trim() == t,
            Match::Contains(t) => s.contains(t.as_str()),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Filter {
    Name(Match),
    HasText(Match),
    Visible,
    Enabled,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Pick {
    Nth(usize),
    Last,
}

/// One element a locator found.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub node: NodeId,
    /// A part inside a native widget (see `AccessNode::virtual_id`), else 0.
    pub virtual_id: u64,
    /// The layout rect (before scrolling and transforms); for a part, its
    /// accessibility bounds (where it was on screen when it was found).
    pub rect: Rect,
}

impl Locator {
    fn new(query: Query) -> Locator {
        Locator { steps: vec![Step { query, filters: Vec::new(), pick: None }], offset: None }
    }

    fn last_step(&mut self) -> &mut Step {
        self.steps.last_mut().expect("a locator has a step")
    }

    fn filter(mut self, f: Filter) -> Locator {
        self.last_step().filters.push(f);
        self
    }

    /// Only elements whose accessible name is exactly `name`.
    pub fn name(self, name: &str) -> Locator {
        self.filter(Filter::Name(Match::Exact(name.into())))
    }

    /// Only elements whose accessible name contains `name`.
    pub fn name_contains(self, name: &str) -> Locator {
        self.filter(Filter::Name(Match::Contains(name.into())))
    }

    /// Only elements whose text (their own and their children's) contains `text`.
    pub fn has_text(self, text: &str) -> Locator {
        self.filter(Filter::HasText(Match::Contains(text.into())))
    }

    /// Only elements a user could see: shown, not of size 0, not scrolled
    /// or clipped out of view (`opacity: 0` still counts as visible).
    pub fn visible(self) -> Locator {
        self.filter(Filter::Visible)
    }

    /// Only elements that are not disabled (themselves or by a parent).
    pub fn enabled(self) -> Locator {
        self.filter(Filter::Enabled)
    }

    /// The `n`th element (from 0), after the filters.
    pub fn nth(mut self, n: usize) -> Locator {
        self.last_step().pick = Some(Pick::Nth(n));
        self
    }

    pub fn first(self) -> Locator {
        self.nth(0)
    }

    pub fn last(mut self) -> Locator {
        self.last_step().pick = Some(Pick::Last);
        self
    }

    /// Elements of `inner` inside the elements of this locator:
    /// `css(".menu").find(text("Save"))`.
    pub fn find(mut self, inner: Locator) -> Locator {
        self.steps.extend(inner.steps);
        self.offset = inner.offset;
        self
    }

    /// The same as `outer.find(self)`: `text("Save").within(css(".menu"))`.
    pub fn within(self, outer: Locator) -> Locator {
        outer.find(self)
    }

    /// Point at `(x, y)` from the element's top left corner instead of its
    /// centre (for clicks, drags and hovers).
    pub fn offset(mut self, x: f32, y: f32) -> Locator {
        self.offset = Some((x, y));
        self
    }

    /// The point `offset` gave, from the element's top left corner.
    pub fn point_offset(&self) -> Option<(f32, f32)> {
        self.offset
    }

    /// All elements it finds now, in tree order.
    pub fn resolve(&self, ui: &Ui) -> Vec<Found> {
        let scene = Scene::new(ui);
        let mut scope: Option<Vec<Found>> = None;
        for step in &self.steps {
            let mut found = scene.candidates(&step.query);
            if let Some(outer) = &scope {
                found.retain(|f| outer.iter().any(|o| scene.inside(o, f)));
            }
            found.retain(|f| step.filters.iter().all(|flt| scene.passes(flt, f)));
            found = match step.pick {
                Some(Pick::Nth(n)) => found.get(n).copied().into_iter().collect(),
                Some(Pick::Last) => found.last().copied().into_iter().collect(),
                None => found,
            };
            scope = Some(found);
        }
        scope.unwrap_or_default()
    }
}

impl From<&Locator> for Locator {
    fn from(l: &Locator) -> Locator {
        l.clone()
    }
}

/// `css(".row").nth(2) >> role("button").name("Save")`
impl fmt::Display for Locator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, s) in self.steps.iter().enumerate() {
            if i > 0 {
                f.write_str(" >> ")?;
            }
            match &s.query {
                Query::Css(c) => write!(f, "css({c:?})")?,
                Query::Role(r) => write!(f, "role({r:?})")?,
                Query::Text(Match::Exact(t)) => write!(f, "text({t:?})")?,
                Query::Text(Match::Contains(t)) => write!(f, "text_contains({t:?})")?,
                Query::Id(i) => write!(f, "id({i:?})")?,
                Query::Node(n) => write!(f, "node({n:?})")?,
            }
            for flt in &s.filters {
                match flt {
                    Filter::Name(Match::Exact(n)) => write!(f, ".name({n:?})")?,
                    Filter::Name(Match::Contains(n)) => write!(f, ".name_contains({n:?})")?,
                    Filter::HasText(m) => write!(f, ".has_text({:?})", match m {
                        Match::Exact(t) | Match::Contains(t) => t,
                    })?,
                    Filter::Visible => f.write_str(".visible()")?,
                    Filter::Enabled => f.write_str(".enabled()")?,
                }
            }
            match s.pick {
                Some(Pick::Nth(n)) => write!(f, ".nth({n})")?,
                Some(Pick::Last) => f.write_str(".last()")?,
                None => {}
            }
        }
        if let Some((x, y)) = self.offset {
            write!(f, ".offset({x}, {y})")?;
        }
        Ok(())
    }
}

// ---- resolving --------------------------------------------------------------------

/// The UI while one locator resolves; the accessibility tree is built once,
/// and only when a step needs it.
pub(crate) struct Scene<'a> {
    pub ui: &'a Ui,
    access: OnceCell<Vec<AccessNode>>,
}

impl<'a> Scene<'a> {
    pub fn new(ui: &'a Ui) -> Scene<'a> {
        Scene { ui, access: OnceCell::new() }
    }

    /// The accessibility nodes in tree order, without their children.
    pub fn access(&self) -> &[AccessNode] {
        self.access.get_or_init(|| {
            fn flatten(mut n: AccessNode, out: &mut Vec<AccessNode>) {
                let kids = std::mem::take(&mut n.children);
                out.push(n);
                for k in kids {
                    flatten(k, out);
                }
            }
            let mut out = Vec::new();
            if let Some(t) = self.ui.accessibility_tree() {
                flatten(t, &mut out);
            }
            out
        })
    }

    /// The accessibility node of a found element.
    pub fn access_of(&self, f: &Found) -> Option<&AccessNode> {
        self.access().iter().find(|a| a.node == f.node && a.virtual_id == f.virtual_id)
    }

    fn found(&self, node: NodeId) -> Found {
        Found { node, virtual_id: 0, rect: self.ui.layout(node).map_or_else(Rect::default, |l| l.rect) }
    }

    #[track_caller]
    fn candidates(&self, q: &Query) -> Vec<Found> {
        let ui = self.ui;
        match q {
            Query::Css(sel) => match ui.select(sel) {
                Ok(nodes) => nodes.into_iter().map(|n| self.found(n)).collect(),
                Err(e) => panic!("css({sel:?}): bad selector: {e}"),
            },
            Query::Role(r) => self.access().iter().filter(|a| a.role == *r).map(|a| Found { node: a.node, virtual_id: a.virtual_id, rect: a.bounds }).collect(),
            Query::Id(want) => tree_order(ui).into_iter().filter(|&n| ui.context().get_set(n, atoms::ID).and_then(Value::as_str) == Some(want)).map(|n| self.found(n)).collect(),
            Query::Node(n) => ui.context().node(*n).map(|_| self.found(*n)).into_iter().collect(),
            Query::Text(m) => {
                let ctx = ui.context();
                let reg = ctx.registry();
                let Some(text_ty) = reg.find(atoms::TEXT) else { return Vec::new() };
                let input_ty = reg.find(atoms::INPUT);
                // text and the types made from it (widget labels), not fields
                let is_text = |n: NodeId| ctx.node(n).is_some_and(|x| reg.is_a(x.ty, text_ty) && !input_ty.is_some_and(|i| reg.is_a(x.ty, i)));
                // a span is part of its paragraph: only whole text nodes count
                tree_order(ui)
                    .into_iter()
                    .filter(|&n| is_text(n) && !ctx.node(n).and_then(|x| x.parent).is_some_and(is_text))
                    .filter(|&n| m.test(&ui.text_content(n)) || m.test(&ui.written_text_content(n)))
                    .map(|n| self.found(n))
                    .collect()
            }
        }
    }

    /// Is `f` inside `outer` (and not `outer` itself)?
    fn inside(&self, outer: &Found, f: &Found) -> bool {
        if outer.node == f.node {
            return outer.virtual_id == 0 && f.virtual_id != 0;
        }
        self.ui.context().tree().is_ancestor(outer.node, f.node)
    }

    fn passes(&self, filter: &Filter, f: &Found) -> bool {
        match filter {
            Filter::Name(m) => self.access_of(f).is_some_and(|a| m.test(&a.name)),
            Filter::HasText(m) => m.test(&self.text_of(f)),
            Filter::Visible => visible_rect(self.ui, f).is_ok(),
            Filter::Enabled => !self.disabled(f),
        }
    }

    /// The shown text of an element (a part's accessible name).
    pub fn text_of(&self, f: &Found) -> String {
        if f.virtual_id != 0 {
            return self.access_of(f).map(|a| a.name.clone()).unwrap_or_default();
        }
        self.ui.text_content(f.node)
    }

    /// Disabled itself or by a parent.
    pub fn disabled(&self, f: &Found) -> bool {
        let ctx = self.ui.context();
        let mut cur = Some(f.node);
        while let Some(n) = cur {
            if ctx.get_set(n, atoms::DISABLED) == Some(&Value::Bool(true)) {
                return true;
            }
            cur = ctx.node(n).and_then(|x| x.parent);
        }
        f.virtual_id != 0 && self.access_of(f).is_some_and(|a| a.disabled)
    }
}

/// Every node of the tree, parents before children.
pub(crate) fn tree_order(ui: &Ui) -> Vec<NodeId> {
    let ctx = ui.context();
    let mut out = Vec::new();
    let mut stack: Vec<NodeId> = ctx.root().into_iter().collect();
    while let Some(n) = stack.pop() {
        let Some(node) = ctx.node(n) else { continue };
        out.push(n);
        stack.extend(node.children.iter().rev());
    }
    out
}

/// `node` and its parents, the root last.
pub(crate) fn ancestors(ui: &Ui, node: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    let mut cur = Some(node);
    while let Some(n) = cur {
        out.push(n);
        cur = ui.context().node(n).and_then(|x| x.parent);
    }
    out
}

/// Where an element is on screen now: scrolled and transformed like the
/// picture, not clipped.
pub(crate) fn screen_rect(ui: &Ui, f: &Found) -> Rect {
    if f.virtual_id == 0 {
        return ui.screen_rect(f.node).unwrap_or(f.rect);
    }
    // a part of a native widget: its accessibility bounds, as they are now
    Scene::new(ui).access_of(f).map_or(f.rect, |a| a.bounds)
}

/// The part of an element a user can see, or why there is none. Like in
/// browser test tools, `opacity: 0` does not hide (a popup fading in can
/// be clicked).
pub(crate) fn visible_rect(ui: &Ui, f: &Found) -> Result<Rect, String> {
    let (vw, vh) = ui.viewport();
    let mut clip = Rect::new(0.0, 0.0, vw, vh);
    for a in ancestors(ui, f.node).into_iter().rev() {
        let Some(l) = ui.layout(a) else { return Err(format!("{} is not laid out", crate::report::describe(ui, a))) };
        if l.style.layout.display == rf_layout::Display::None {
            return Err(format!("display: none on {}", crate::report::describe(ui, a)));
        }
        // the element's own clip only cuts its parts
        if l.style.paint.clip && (a != f.node || f.virtual_id != 0) {
            clip = clip.intersect(&screen_rect(ui, &Found { node: a, virtual_id: 0, rect: l.rect }));
        }
    }
    let r = screen_rect(ui, f);
    if r.is_empty() {
        return Err(format!("its size is {}x{}", r.width, r.height));
    }
    let v = r.intersect(&clip);
    if v.is_empty() {
        return Err(format!("it is at [{} {} {}x{}], outside the window or scrolled out of view", r.x, r.y, r.width, r.height));
    }
    Ok(v)
}

/// True when a user can see some part of the element.
pub fn is_visible(ui: &Ui, f: &Found) -> bool {
    visible_rect(ui, f).is_ok()
}

/// True when the element or something above it is disabled.
pub fn is_disabled(ui: &Ui, f: &Found) -> bool {
    Scene::new(ui).disabled(f)
}

/// What must be true of an element before a pointer action uses it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Visible, enabled and not covered: clicks, presses.
    Act,
    /// Visible and not covered: hovers, wheels.
    Reach,
    /// Visible: where a drag ends (the dragged thing may cover it).
    See,
}

/// The window point a pointer action on an element goes to: the centre of
/// what shows of it, or `offset` from its top left corner. `Err` says why
/// a user could not do the action there (hidden, disabled, covered).
pub fn aim(ui: &Ui, f: &Found, offset: Option<(f32, f32)>, need: Need) -> Result<(f32, f32), String> {
    let seen = visible_rect(ui, f).map_err(|why| format!("the element is hidden: {why}"))?;
    if need == Need::Act && is_disabled(ui, f) {
        return Err("the element is disabled".into());
    }
    let (x, y) = match offset {
        Some((ox, oy)) => {
            let r = screen_rect(ui, f);
            (r.x + ox, r.y + oy)
        }
        None => (seen.x + seen.width / 2.0, seen.y + seen.height / 2.0),
    };
    if need != Need::See {
        let hit = ui.hit_test(x, y);
        let tree = ui.context().tree();
        let through = ui.layout(f.node).is_some_and(|l| l.ignores_pointer);
        let ok = hit.is_some_and(|h| tree.is_ancestor(f.node, h) || (through && tree.is_ancestor(h, f.node)));
        if !ok {
            let by = hit.map_or_else(|| "nothing (no node takes the pointer there)".to_string(), |h| crate::report::describe(ui, h));
            return Err(format!("the point ({x}, {y}) hits {by}, not the element (is it covered?)"));
        }
    }
    Ok((x, y))
}

/// Scroll the scroll containers around an element so that it shows. False
/// if nothing could move. The new places hold after the next update.
pub fn scroll_into_view(ui: &mut Ui, f: &Found) -> bool {
    let mut moved = false;
    for a in ancestors(ui, f.node).into_iter().skip(1) {
        let Some(l) = ui.layout(a) else { continue };
        if l.style.layout.overflow != rf_layout::Overflow::Scroll {
            continue;
        }
        let outer = screen_rect(ui, &Found { node: a, virtual_id: 0, rect: l.rect });
        let r = screen_rect(ui, f);
        let need = |lo: f32, len: f32, olo: f32, olen: f32| {
            if lo < olo {
                lo - olo
            } else if lo + len > olo + olen {
                (lo + len - olo - olen).min(lo - olo)
            } else {
                0.0
            }
        };
        let (dx, dy) = (need(r.x, r.width, outer.x, outer.width), need(r.y, r.height, outer.y, outer.height));
        if dx != 0.0 || dy != 0.0 {
            let (sx, sy) = ui.scroll_offset(a);
            ui.set_scroll_offset(a, sx + dx, sy + dy);
            moved |= ui.scroll_offset(a) != (sx, sy);
        }
    }
    moved
}
