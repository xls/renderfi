//! The popups of native widgets as nodes in the top layer (see
//! [`crate::overlay`]): made from the specs a widget gives, placed at its
//! anchor, never cut by the widget's box or a scroll container.

use super::Widgets;
use crate::overlay::{OverlaySource, OverlaySpec};
use crate::tree::{add_type, inside, root_rect, screen_rect};
use renderfi::{Context, Error, NodeId, Rect, TypeId, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let text = |name: &str, doc: &str, ctx: &mut Context| add_type(ctx, name, "text", doc, &[("pointer-events", "none"), ("white-space", "pre")], vec![]);
    add_type(ctx, "native-popup", "box", "A popup of a native widget (a code editor's completion list, a tooltip) in the top layer. Made by the widgets.",
        &[("position", "absolute"), ("top-layer", "true"), ("flex-direction", "row"), ("align-items", "flex-start"), ("user-select", "none")], vec![])?;
    add_type(ctx, "native-popup-body", "box", "The column of a native popup: its list, its line, its picture. Made by the widgets.", &[("flex-direction", "column"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "native-popup-row", "box", "A row of a native popup's list. Made by the widgets.", &[("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0"), ("cursor", "pointer"), ("role", "option")], vec![])?;
    add_type(ctx, "native-popup-swatch", "box", "A color square in a row of a native popup. Made by the widgets.", &[("flex-shrink", "0"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "native-popup-line", "box", "A line of text pieces in a native popup (a signature). Made by the widgets.", &[("flex-direction", "row"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "native-popup-picture", "box", "The picture of a native popup (an image preview). Made by the widgets.", &[("flex-shrink", "0"), ("pointer-events", "none")], vec![])?;
    text("native-popup-icon", "The mark at the left of a row of a native popup. Made by the widgets.", ctx)?;
    text("native-popup-label", "The text of a row of a native popup. Made by the widgets.", ctx)?;
    text("native-popup-detail", "The text at the right of a row of a native popup. Made by the widgets.", ctx)?;
    text("native-popup-text", "A piece of text in a native popup. Made by the widgets.", ctx)?;
    add_type(ctx, "native-popup-doc", "text", "More text of a native popup: a doc beside a list, a tooltip's text. Made by the widgets.", &[("pointer-events", "none"), ("white-space", "pre-wrap")], vec![])?;
    Ok(())
}

/// One popup on screen.
pub(crate) struct Shown {
    owner: NodeId,
    spec: OverlaySpec,
    node: NodeId,
    /// The rows of its list, in order.
    rows: Vec<NodeId>,
    placed: bool,
}

/// The sources of the native widget types, and what they show.
#[derive(Default)]
pub(crate) struct Overlays {
    pub sources: Vec<(TypeId, OverlaySource)>,
    pub shown: Vec<Shown>,
}

impl Overlays {
    pub(crate) fn source(&self, ty: TypeId) -> Option<OverlaySource> {
        self.sources.iter().find(|s| s.0 == ty).map(|s| s.1)
    }
}

/// `0xAARRGGBB` as a CSS color.
fn css_color(c: u32) -> String {
    format!("#{:06x}{:02x}", c & 0x00FF_FFFF, c >> 24)
}

/// Make the nodes of `spec` for `owner`.
fn build(ui: &mut Ui, w: &Widgets, owner: NodeId, spec: &OverlaySpec) -> Result<(NodeId, Vec<NodeId>), Error> {
    let node = w.add_overlay(ui, owner, "native-popup")?;
    ui.set(node, atoms::CLASS, if spec.class.is_empty() { spec.key.to_string() } else { format!("{} {}", spec.key, spec.class) })?;
    if !spec.role.is_empty() {
        ui.set(node, atoms::ROLE, spec.role)?;
    }
    // a popup with no list (a tooltip) lets the pointer through to the text
    if spec.rows.is_empty() {
        ui.set(node, atoms::POINTER_EVENTS, "none")?;
    }
    let body = ui.add(Some(node), "native-popup-body", "")?;
    let mut rows = Vec::new();
    for (i, r) in spec.rows.iter().enumerate() {
        let row = ui.add(Some(body), "native-popup-row", "")?;
        if spec.selected == Some(i) {
            ui.set(row, atoms::CLASS, "selected")?;
            ui.set(row, atoms::SELECTED, true)?;
        }
        ui.set(row, atoms::LABEL, r.label.as_str())?;
        match r.swatch {
            Some(c) => {
                let s = ui.add(Some(row), "native-popup-swatch", "")?;
                ui.set(s, atoms::BACKGROUND_COLOR, Value::Color(c))?;
            }
            None => {
                let ic = ui.add(Some(row), "native-popup-icon", "")?;
                ui.set(ic, atoms::TEXT, r.icon.as_str())?;
                if r.icon_color != 0 {
                    ui.set(ic, atoms::COLOR, css_color(r.icon_color))?;
                }
            }
        }
        let l = ui.add(Some(row), "native-popup-label", "")?;
        ui.set(l, atoms::TEXT, r.label.as_str())?;
        if !r.detail.is_empty() {
            let d = ui.add(Some(row), "native-popup-detail", "")?;
            ui.set(d, atoms::TEXT, r.detail.as_str())?;
        }
        rows.push(row);
    }
    if !spec.text.is_empty() {
        let line = ui.add(Some(body), "native-popup-line", "")?;
        for (t, class) in &spec.text {
            let n = ui.add(Some(line), "native-popup-text", "")?;
            ui.set(n, atoms::TEXT, t.as_str())?;
            if !class.is_empty() {
                ui.set(n, atoms::CLASS, *class)?;
            }
        }
    }
    if let Some(p) = &spec.picture {
        let pic = ui.add(Some(body), "native-popup-picture", "")?;
        ui.set(pic, atoms::WIDTH, p.width)?;
        ui.set(pic, atoms::HEIGHT, p.height)?;
        let img = ui.add(Some(pic), if p.vector { "svg" } else { "image" }, "")?;
        ui.set(img, atoms::SRC, p.src.as_str())?;
        ui.set(img, atoms::WIDTH, p.width)?;
        ui.set(img, atoms::HEIGHT, p.height)?;
    }
    if !spec.doc.is_empty() {
        // beside a list, under anything else
        let at = if spec.rows.is_empty() { body } else { node };
        let d = ui.add(Some(at), "native-popup-doc", "")?;
        ui.set(d, atoms::TEXT, spec.doc.as_str())?;
        if at == node {
            ui.set(d, atoms::CLASS, "side")?;
        }
    }
    // the nodes are the owner's parts: `code-editor::part(popup-row)`
    crate::tree::mark_part(ui, node, owner, "native-popup", ui.get(node, atoms::CLASS).ok().and_then(|v| v.as_str().map(str::to_string)).as_deref().unwrap_or(""))?;
    crate::tree::adopt_parts(ui, owner, node, &|_, _| false)?;
    Ok((node, rows))
}

/// Put `node` at `anchor` (window coordinates): below it, or above it when
/// `above` is set or there is no room below; inside the window.
fn place(ui: &mut Ui, node: NodeId, anchor: Rect, above: bool) -> Option<()> {
    let (_, view) = root_rect(ui)?;
    let size = ui.layout(node)?.rect;
    let (w, h) = (size.width, size.height);
    let below = anchor.y + anchor.height;
    let fits_below = below + h <= view.y + view.height;
    let fits_above = anchor.y - h >= view.y;
    let up = if above { fits_above || !fits_below } else { !fits_below && fits_above };
    let y = if up { anchor.y - h } else { below };
    let x = anchor.x.min(view.x + view.width - w).max(view.x);
    let y = y.min(view.y + view.height - h).max(view.y);
    crate::tree::place_at(ui, node, x, y).ok()
}

impl Widgets {
    /// Give the native widgets of type `ty_name` popups in the top layer
    /// (see [`crate::overlay`]). Done for the code editor by itself.
    pub fn register_overlays(&mut self, ui: &mut Ui, ty_name: &str, source: OverlaySource) -> Result<(), Error> {
        let ty = crate::tree::type_id(ui, ty_name)?;
        self.overlays.sources.retain(|s| s.0 != ty);
        self.overlays.sources.push((ty, source));
        // the nodes of the type that are there already
        self.sync_all(ui);
        Ok(())
    }

    /// After each update: ask the owners for their popups, make the
    /// changed ones again and place them. Returns (changed, placed: lay
    /// out again).
    pub(crate) fn overlays_frame(&mut self, ui: &mut Ui) -> (bool, bool) {
        let owners = self.known.overlays.clone();
        // popups of owners that are gone
        let before = self.overlays.shown.len();
        self.overlays.shown.retain(|s| {
            let alive = ui.context().node(s.owner).is_some() && owners.contains(&s.owner);
            if !alive {
                let _ = ui.destroy(s.node);
            }
            alive
        });
        let mut changed = before != self.overlays.shown.len();
        let mut moved = false;
        for owner in owners {
            let Some(src) = crate::tree::type_of(ui, owner).and_then(|t| self.overlays.source(t)) else { continue };
            let specs = (src.fetch)(ui, owner);
            let old: Vec<&OverlaySpec> = self.overlays.shown.iter().filter(|s| s.owner == owner).map(|s| &s.spec).collect();
            if old.len() == specs.len() && old.iter().zip(&specs).all(|(a, b)| **a == *b) {
                continue;
            }
            // make them again (a list is ten rows: cheap)
            self.overlays.shown.retain(|s| {
                if s.owner == owner {
                    let _ = ui.destroy(s.node);
                }
                s.owner != owner
            });
            for spec in specs {
                match build(ui, self, owner, &spec) {
                    Ok((node, rows)) => self.overlays.shown.push(Shown { owner, spec, node, rows, placed: false }),
                    Err(e) => debug_assert!(false, "native popup: {e:?}"),
                }
            }
            changed = true;
        }
        // placed once their size is known (the next layout)
        for s in &mut self.overlays.shown {
            if s.placed || ui.layout(s.node).is_none_or(|l| l.rect.width <= 0.0) {
                moved |= !s.placed;
                continue;
            }
            let Some(at) = screen_rect(ui, s.owner) else { continue };
            let a = s.spec.anchor;
            if place(ui, s.node, Rect::new(at.x + a.x, at.y + a.y, a.width, a.height), s.spec.above).is_some() {
                s.placed = true;
                moved = true;
                changed = true;
            }
        }
        (changed, moved)
    }

    /// A press at (x, y) on a row of a native popup: its source picks it.
    /// True if the press was on a popup (it goes no further, so the
    /// owner keeps the focus).
    pub(crate) fn overlay_press(&mut self, ui: &mut Ui, x: f32, y: f32) -> bool {
        let Some(hit) = ui.hit_test(x, y) else { return false };
        let Some(s) = self.overlays.shown.iter().find(|s| inside(ui, hit, s.node)) else { return false };
        let (owner, key) = (s.owner, s.spec.key);
        let row = s.rows.iter().position(|&r| inside(ui, hit, r));
        if let (Some(row), Some(src)) = (row, crate::tree::type_of(ui, owner).and_then(|t| self.overlays.source(t))) {
            (src.pick)(ui, owner, key, row);
        }
        true
    }

    /// The popup nodes a native widget shows now (for tests and tools).
    pub fn overlays_of(&self, owner: NodeId) -> Vec<NodeId> {
        self.overlays.shown.iter().filter(|s| s.owner == owner).map(|s| s.node).collect()
    }
}
