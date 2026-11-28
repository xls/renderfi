//! The parts inside native widgets and part hosts (renderfi::regions) in
//! the protocol: as virtual children in the DOM methods, and
//! `Renderfi.getParts`, `Renderfi.setPartProperty`, the `>>` selectors
//! of `Renderfi.find` and `Renderfi.click`.
//!
//! A part's id is the node id and the part's path: `4294967338/row:12/cell:3`.
//!
//! Real nodes that a part holds (`Region::nodes`: a dropdown in a timeline
//! row, the widget of a template cell) are shown under the part, not
//! under their parent node, so the tree has what is inside what as one
//! sees it. A pick and `DOM.getNodeForLocation` get the deepest thing at a
//! point by the same rule (`Ui::pick_at`).
//!
//! A part host (a widget made of nodes by app code, such as the timeline)
//! gives its parts in its own frame function. A remote call that needs
//! them waits for that frame ([`crate::Outcome::Wait`]), so it always sees
//! the parts as they are now; the inspector in the same process gets the
//! parts of the last frame and is told when new ones came
//! ([`crate::Versions::parts`]).

use crate::agent::{Agent, Error, Params, Waiting, node_id, rect_json};
use renderfi::{DeclState, NodeId, Region, RegionSelector, RegionSet, Picked, Ui, Value};
use rf_util::{FastSet, Json};
use std::sync::Arc;

/// A part's id: the node and the path.
pub(crate) fn part_id(node: NodeId, path: &str) -> String {
    format!("{}/{path}", node.0)
}

/// The node and the path of a part id.
pub(crate) fn split_id(ui: &Ui, id: &str) -> Result<(NodeId, String), Error> {
    let (n, path) = id.split_once('/').ok_or_else(|| Error::params(format!("'{id}' is not a part id (<nodeId>/<kind>:<id>/...)")))?;
    let node = NodeId(n.parse().map_err(|_| Error::params(format!("'{id}' is not a part id (<nodeId>/<kind>:<id>/...)")))?);
    if ui.context().node(node).is_none() {
        return Err(Error::failed(format!("no node with the id {n}")));
    }
    Ok((node, path.to_string()))
}

/// A value as JSON.
fn value_json(v: &Value) -> Json {
    match v {
        Value::Null => Json::Null,
        Value::Bool(b) => Json::Bool(*b),
        Value::Int(i) => Json::Int(*i),
        Value::Float(f) => Json::Num(*f),
        other => Json::Str(renderfi::regions::value_text(other)),
    }
}

/// The rules that set CSS variables at a node, by variable name: the
/// style id of the declaration in use (the node's own style, a rule, or
/// a rule of an ancestor).
fn var_rules(ui: &Ui, node: NodeId) -> Vec<(String, String)> {
    let styles = ui.matched_styles(node);
    let mut out: Vec<(String, String)> = Vec::new();
    let mut take = |rules: &mut dyn Iterator<Item = &renderfi::StyleRule>| {
        for r in rules {
            for d in r.declarations.iter().filter(|d| d.name.starts_with("--") && d.state == DeclState::Active) {
                if !out.iter().any(|(n, _)| *n == d.name) {
                    out.push((d.name.clone(), crate::agent::style_id(ui, &r.target)));
                }
            }
        }
    };
    take(&mut styles.own.iter());
    take(&mut styles.rules.iter().rev());
    for (_, rules) in &styles.inherited {
        // (the own values are the last of an ancestor's list and win)
        take(&mut rules.iter().rev());
    }
    out
}

impl Agent {
    /// The parts of `node` (see the module docs). A part host is asked
    /// for new ones, unless this call is the answer to a wait for them.
    pub(crate) fn parts_of(&mut self, ui: &Ui, node: NodeId) -> Option<Arc<Vec<Region>>> {
        if self.reuse_parts && !ui.is_native(node) {
            return ui.cached_regions(node);
        }
        let parts = ui.regions(node);
        if ui.regions_pending(node) && !self.asked.contains(&node) {
            self.asked.push(node);
        }
        parts
    }

    /// True when a part of a node around `node` holds it: it is shown
    /// under that part, not under its parent node.
    pub(crate) fn held(&mut self, ui: &Ui, node: NodeId) -> bool {
        let ctx = ui.context();
        let mut cur = ctx.node(node).and_then(|n| n.parent);
        while let Some(h) = cur {
            if ui.has_regions(h) && self.held_by(ui, h).contains(&node) {
                return true;
            }
            cur = ctx.node(h).and_then(|n| n.parent);
        }
        false
    }

    /// The real nodes the parts of `host` hold (kept for one call).
    fn held_by(&mut self, ui: &Ui, host: NodeId) -> Arc<FastSet<NodeId>> {
        if let Some(set) = self.held.get(&host) {
            return set.clone();
        }
        let mut set = FastSet::default();
        if let Some(parts) = self.parts_of(ui, host) {
            Region::walk(&parts, "", &mut |_, p| set.extend(part_nodes(ui, host, p)));
        }
        let set = Arc::new(set);
        self.held.insert(host, set.clone());
        set
    }

    /// True while a part host this call asked has not given its parts.
    pub(crate) fn regions_pending(&self, ui: &Ui) -> bool {
        self.asked.iter().any(|n| ui.regions_pending(*n))
    }

    /// A part as the DOM methods give it, with children down to `depth`:
    /// its own parts, then the real nodes it holds.
    pub(crate) fn part_json(&mut self, ui: &Ui, node: NodeId, path: &str, p: &Region, depth: i64, rules: &[(String, String)]) -> Json {
        let id = part_id(node, path);
        let props = p.props.iter().map(|q| {
            let mut j = Json::obj([("name", q.name.as_str().into()), ("value", value_json(&q.value)), ("type", q.type_name().into()), ("editable", q.editable.into())]);
            if !q.choices.is_empty() {
                j.set("choices", Json::arr(q.choices.iter().map(String::as_str)));
            }
            j
        });
        let vars = p.vars.iter().map(|(name, value)| {
            let style = rules.iter().find(|(n, _)| n == name).map_or_else(|| format!("node:{}", node.0), |(_, s)| s.clone());
            Json::obj([("name", name.as_str().into()), ("value", value.as_str().into()), ("styleId", style.into())])
        });
        let mut attrs = vec![Json::from("id"), Json::from(p.id.as_str())];
        if !p.label.is_empty() {
            attrs.extend([Json::from("text"), Json::from(p.label.as_str())]);
        }
        let mut j = Json::obj([
            ("nodeId", id.as_str().into()),
            ("partId", id.as_str().into()),
            ("virtual", true.into()),
            ("ownerNodeId", node_id(node)),
            ("nodeType", 1u32.into()),
            ("nodeName", p.kind.as_str().into()),
            ("localName", p.kind.as_str().into()),
            ("kind", p.kind.as_str().into()),
            ("id", p.id.as_str().into()),
            ("label", p.label.as_str().into()),
            ("attributes", Json::Arr(attrs)),
            ("bounds", rect_json(p.rect)),
            ("states", Json::arr(p.state.words())),
            ("properties", Json::arr(props)),
            ("vars", Json::arr(vars)),
        ]);
        let held: Vec<NodeId> = part_nodes(ui, node, p).collect();
        j.set("childNodeCount", p.children.len() + held.len());
        if !held.is_empty() {
            j.set("heldNodeIds", Json::arr(held.iter().map(|&n| node_id(n))));
        }
        if p.access != 0 {
            j.set("axId", format!("{}.{}", node.0, p.access));
        }
        if depth != 0 {
            let mut kids: Vec<Json> = p.children.iter().map(|c| self.part_json(ui, node, &format!("{path}/{}", c.key()), c, depth - 1, rules)).collect();
            kids.extend(held.into_iter().map(|n| self.node_json(ui, n, depth - 1, true)));
            j.set("children", Json::Arr(kids));
        }
        j
    }

    /// The top parts of `node` as DOM children (none when it has none).
    pub(crate) fn part_children(&mut self, ui: &Ui, node: NodeId, depth: i64) -> Vec<Json> {
        if !ui.has_regions(node) {
            return Vec::new();
        }
        let Some(parts) = self.parts_of(ui, node) else { return Vec::new() };
        // (the style ids of the variables only when someone looks at them)
        let rules = if depth != 0 && parts.iter().any(|p| !p.vars.is_empty()) { var_rules(ui, node) } else { Vec::new() };
        parts.iter().map(|p| self.part_json(ui, node, &p.key(), p, depth, &rules)).collect()
    }

    /// The part a part id names, as JSON with children down to `depth`.
    pub(crate) fn describe_part(&mut self, ui: &Ui, id: &str, depth: i64) -> Result<Json, Error> {
        let (node, path) = split_id(ui, id)?;
        let parts = self.parts_of(ui, node).ok_or_else(|| Error::failed(no_parts(ui, node)))?;
        let part = Region::find(&parts, &path).ok_or_else(|| Error::failed(format!("no part '{path}' in node {} (parts come and go with what is in view)", node.0)))?;
        Ok(self.part_json(ui, node, &path, part, depth, &var_rules(ui, node)))
    }

    /// The parts a `node selector >> part selector` finds, with their rects.
    pub(crate) fn find_parts(&mut self, ui: &Ui, selector: &str) -> Result<Vec<(NodeId, String, Region)>, Error> {
        let (nodes, parts) = selector.split_once(">>").map_or((None, selector), |(n, p)| (Some(n.trim()), p));
        let sel = RegionSelector::parse(parts).map_err(Error::params)?;
        let hosts: Vec<NodeId> = match nodes {
            Some(n) => ui.select(n).map_err(|d| Error::params(format!("selector '{n}': {}", d.message)))?,
            None => ui.context().tree().iter().map(|n| n.id).collect(),
        };
        let mut out = Vec::new();
        for node in hosts.into_iter().filter(|n| ui.has_regions(*n)) {
            let Some(list) = self.parts_of(ui, node) else { continue };
            for path in sel.select(&list) {
                if let Some(p) = Region::find(&list, &path) {
                    out.push((node, path, Region { children: Vec::new(), ..p.clone() }));
                }
            }
        }
        Ok(out)
    }

    /// The part methods: `Renderfi.getParts`, `Renderfi.setPartProperty`.
    pub(crate) fn parts_call(&mut self, ui: &mut Ui, method: &str, params: &Json) -> Option<Result<Json, Error>> {
        let p = Params(params);
        Some(match method {
            "Renderfi.getParts" => (|| {
                if let Some(id) = p.opt_str("partId") {
                    return Ok(Json::obj([("part", self.describe_part(ui, id, -1)?)]));
                }
                let node = p.node(ui)?;
                if !ui.has_regions(node) {
                    return Err(Error::failed(no_parts(ui, node)));
                }
                let parts = self.part_children(ui, node, -1);
                let mut j = Json::obj([("nodeId", node_id(node)), ("parts", Json::Arr(parts))]);
                if ui.regions_pending(node) && ui.cached_regions(node).is_none() {
                    j.set("pending", true);
                }
                Ok(j)
            })(),
            "Renderfi.setPartProperty" => (|| {
                let (node, path) = split_id(ui, p.str("partId")?)?;
                let name = p.str("name")?;
                let value = match params.get("value") {
                    Json::Null => Value::Null,
                    Json::Bool(b) => Value::Bool(*b),
                    Json::Int(i) => Value::Int(*i),
                    Json::Num(n) => Value::Float(*n),
                    Json::Str(s) => Value::from(s.as_str()),
                    _ => return Err(Error::params("a value is text, a number or a boolean")),
                };
                let done = ui.set_region_property(node, &path, name, value).map_err(Error::failed)?;
                Ok(Json::obj([("queued", (done == RegionSet::Queued).into())]))
            })(),
            _ => return None,
        })
    }

    /// Wait for the part hosts a call asked, when it needs their parts now.
    pub(crate) fn wait_for_parts(&self, ui: &Ui, method: &str, params: &Json) -> Option<Waiting> {
        let needs = matches!(method, "Renderfi.getParts" | "Renderfi.find" | "DOM.getNodeForLocation" | "Renderfi.click" | "Renderfi.hover" | "Renderfi.scroll" | "DOM.describeNode" | "DOM.getDocument" | "DOM.requestChildNodes");
        (needs && self.regions_pending(ui)).then(|| Waiting::Parts { method: method.to_string(), params: params.clone() })
    }

    /// Mark a part in the app (`Overlay.highlightNode` with a part id).
    pub(crate) fn highlight_region(&mut self, ui: &mut Ui, id: &str) -> Result<(), Error> {
        let (node, path) = split_id(ui, id)?;
        let parts = self.parts_of(ui, node).ok_or_else(|| Error::failed(no_parts(ui, node)))?;
        let part = Region::find(&parts, &path).ok_or_else(|| Error::failed(format!("no part '{path}'")))?;
        let label = if part.label.is_empty() { part.key() } else { format!("{} {:?}", part.key(), part.label) };
        let rect = part.rect;
        ui.highlight_region(node, rect, &label);
        Ok(())
    }

    /// The deepest thing at a window point (see `Ui::pick_at`): the node, and
    /// the part id when it is a part (the node is then the one with the parts).
    pub(crate) fn pick_at(&mut self, ui: &Ui, x: f32, y: f32) -> (Option<NodeId>, Option<String>) {
        match ui.pick_at_with(x, y, &mut |n| self.parts_of(ui, n)) {
            Some(Picked::Region(node, path)) => (Some(node), Some(part_id(node, &path))),
            Some(Picked::Node(node)) => (Some(node), None),
            None => (None, None),
        }
    }

    /// A part found by `Renderfi.find`: its id, owner, kind, bounds...
    pub(crate) fn found_part_json(ui: &Ui, node: NodeId, path: &str, part: &Region) -> Json {
        let (w, h) = ui.viewport();
        let id = part_id(node, path);
        let r = part.rect;
        let visible = r.width > 0.0 && r.height > 0.0 && r.x < w && r.y < h && r.x + r.width > 0.0 && r.y + r.height > 0.0;
        let label = if part.label.is_empty() { part.key() } else { format!("{} {:?}", part.key(), part.label) };
        let mut j = Json::obj([
            ("nodeId", id.as_str().into()),
            ("partId", id.as_str().into()),
            ("ownerNodeId", node_id(node)),
            ("description", format!("{} >> {label}", ui.describe(node)).into()),
            ("kind", part.kind.as_str().into()),
            ("role", part.kind.as_str().into()),
            ("name", part.label.as_str().into()),
            ("bounds", rect_json(r)),
            ("visible", visible.into()),
            ("enabled", (!part.state.disabled).into()),
        ]);
        let held: Vec<NodeId> = part_nodes(ui, node, part).collect();
        if !held.is_empty() {
            j.set("heldNodeIds", Json::arr(held.into_iter().map(node_id)));
        }
        j
    }

    /// The point of a pointer method that names a part (`partId`, or a
    /// selector with `>>`): its middle, when it is in view and not
    /// covered. `None` when no part is named.
    pub(crate) fn aim_part(&mut self, ui: &Ui, p: &Params, need: rf_testkit::Need) -> Result<Option<(f32, f32, String)>, Error> {
        let (node, path, rect) = match (p.opt_str("partId"), p.opt_str("selector").filter(|s| s.contains(">>"))) {
            (Some(id), _) => {
                let (node, path) = split_id(ui, id)?;
                let parts = self.parts_of(ui, node).ok_or_else(|| Error::failed(no_parts(ui, node)))?;
                let rect = Region::find(&parts, &path).ok_or_else(|| Error::failed(format!("no part '{path}'")))?.rect;
                (node, path, rect)
            }
            (None, Some(sel)) => {
                let nth = p.0.get("nth").as_u64().unwrap_or(0) as usize;
                let (node, path, part) = self.find_parts(ui, sel)?.into_iter().nth(nth).ok_or_else(|| Error::failed(format!("'{sel}' finds no part")))?;
                (node, path, part.rect)
            }
            _ => return Ok(None),
        };
        let (x, y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        let (w, h) = ui.viewport();
        if rect.width <= 0.0 || rect.height <= 0.0 || x < 0.0 || y < 0.0 || x >= w || y >= h {
            return Err(Error::failed(format!("the part {path} is not in view (bounds {} {} {}x{})", rect.x, rect.y, rect.width, rect.height)));
        }
        let tree = ui.context().tree();
        if need == rf_testkit::Need::Act && !ui.hit_test(x, y).is_some_and(|hit| hit == node || tree.is_ancestor(node, hit)) {
            return Err(Error::failed(format!("the part {path} is covered at ({x}, {y})")));
        }
        Ok(Some((x, y, format!("{} >> {path}", ui.describe(node)))))
    }
}

/// The real nodes `p` holds that are there and inside `host`.
fn part_nodes<'a>(ui: &'a Ui, host: NodeId, p: &'a Region) -> impl Iterator<Item = NodeId> + 'a {
    let ctx = ui.context();
    p.nodes.iter().copied().filter(move |&n| n != host && ctx.node(n).is_some() && ctx.tree().is_ancestor(host, n))
}

/// Why a node has no parts.
fn no_parts(ui: &Ui, node: NodeId) -> String {
    if ui.has_regions(node) {
        format!("node {} gave no parts yet (a part host gives them in its frame; is the app's loop running?)", node.0)
    } else {
        format!("node {} has no parts: it is not a native widget or a part host", node.0)
    }
}
