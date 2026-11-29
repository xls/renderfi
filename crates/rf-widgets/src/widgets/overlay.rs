//! The popups of native widgets as nodes in the top layer (see
//! [`crate::overlay`]): made from the specs a widget gives, placed at its
//! anchor, never cut by the widget's box or a scroll container.
//!
//! The nodes of a popup are made once and then changed in place: typing
//! that filters a list changes the texts of its rows, an arrow key moves
//! the `selected` class. So nothing flickers, and a list of a few hundred
//! items costs little per key.

use super::Widgets;
use super::rich_doc;
use crate::overlay::{OverlayRow, OverlaySource, OverlaySpec};
use crate::tree::{add_type, children, inside, root_rect, screen_rect};
use renderfi::{Context, Error, NodeId, Rect, ScrollAlign, ScrollBehavior, ScrollIntoView, TypeId, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let text = |name: &str, doc: &str, ctx: &mut Context| add_type(ctx, name, "text", doc, &[("pointer-events", "none"), ("white-space", "pre")], vec![]);
    let window = [("position", "absolute"), ("top-layer", "true"), ("flex-direction", "column"), ("user-select", "none")];
    add_type(ctx, "native-popup", "box", "A popup of a native widget (a code editor's completion list, a tooltip) in the top layer. Made by the widgets.", &window, vec![])?;
    add_type(ctx, "native-popup-details", "box", "The window beside a native popup with the doc of its selected row. Made by the widgets.",
        &[&window[..], &[("overflow", "auto"), ("role", "tooltip")]].concat(), vec![])?;
    add_type(ctx, "native-popup-list", "box", "The rows of a native popup: a scroll container. Made by the widgets.",
        &[("flex-direction", "column"), ("overflow", "auto"), ("flex-shrink", "1"), ("min-height", "0")], vec![])?;
    add_type(ctx, "native-popup-row", "box", "A row of a native popup's list. Made by the widgets.", &[("flex-direction", "row"), ("align-items", "center"), ("flex-shrink", "0"), ("cursor", "pointer"), ("role", "option")], vec![])?;
    add_type(ctx, "native-popup-swatch", "box", "A color square in a row of a native popup. Made by the widgets.", &[("flex-shrink", "0"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "native-popup-line", "box", "A line of text pieces in a native popup (a signature). Made by the widgets.", &[("flex-direction", "row"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "native-popup-picture", "box", "The picture of a native popup (an image preview). Made by the widgets.", &[("flex-shrink", "0"), ("pointer-events", "none")], vec![])?;
    add_type(ctx, "native-popup-doc", "box", "The doc text of a native popup: rich text blocks. Made by the widgets.", &[("flex-direction", "column"), ("flex-shrink", "0"), ("pointer-events", "none")], vec![])?;
    text("native-popup-icon", "The mark at the left of a row of a native popup. Made by the widgets.", ctx)?;
    text("native-popup-label", "The text of a row of a native popup. Made by the widgets.", ctx)?;
    text("native-popup-detail", "The text at the right of a row of a native popup. Made by the widgets.", ctx)?;
    text("native-popup-text", "A piece of text in a native popup. Made by the widgets.", ctx)?;
    add_type(ctx, "native-popup-para", "text", "A paragraph, heading or list item of a native popup's doc (Markdown-like). Made by the widgets.", &[("pointer-events", "none"), ("flex-shrink", "0")], vec![])?;
    add_type(ctx, "native-popup-code", "text", "A code block of a native popup's doc. Made by the widgets.", &[("pointer-events", "none"), ("font-family", "mono"), ("white-space", "pre"), ("flex-shrink", "0")], vec![])?;
    Ok(())
}

/// The nodes of one popup on screen.
struct Parts {
    node: NodeId,
    list: NodeId,
    line: NodeId,
    doc: NodeId,
    picture: NodeId,
    /// The rows of its list, in order (more than the spec's when rows
    /// went: those are hidden).
    rows: Vec<NodeId>,
    /// The window beside it with the details, while there are some.
    details: Option<NodeId>,
}

/// One popup on screen.
pub(crate) struct Shown {
    owner: NodeId,
    spec: OverlaySpec,
    parts: Parts,
    placed: bool,
    /// It went above its anchor: it stays there while it fits (no jumps).
    up: Option<bool>,
    /// Bring the selected row into view after the next layout.
    reveal: bool,
}

/// The sources of the native widget types, and what they show.
#[derive(Default)]
pub(crate) struct Overlays {
    pub sources: Vec<(TypeId, OverlaySource)>,
    pub shown: Vec<Shown>,
    /// A press on a popup's scroll bar or details went to the UI: the
    /// focus goes back to this owner after it.
    pub refocus: Option<NodeId>,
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

fn show(ui: &mut Ui, node: NodeId, on: bool) -> Result<(), Error> {
    let want = if on { "flex" } else { "none" };
    if ui.get(node, atoms::DISPLAY).ok().and_then(|v| v.as_str().map(str::to_string)).as_deref() != Some(want) {
        ui.set(node, atoms::DISPLAY, want)?;
    }
    Ok(())
}

/// Set a text property only when it changed.
fn set_text(ui: &mut Ui, node: NodeId, prop: renderfi::Atom, text: &str) -> Result<(), Error> {
    if ui.get(node, prop).ok().and_then(|v| v.as_str().map(str::to_string)).as_deref() != Some(text) {
        ui.set(node, prop, text)?;
    }
    Ok(())
}

/// The empty nodes of a popup for `owner`.
fn build(ui: &mut Ui, w: &Widgets, owner: NodeId, spec: &OverlaySpec) -> Result<Parts, Error> {
    let node = w.add_overlay(ui, owner, "native-popup")?;
    let class = if spec.class.is_empty() { spec.key.to_string() } else { format!("{} {}", spec.key, spec.class) };
    ui.set(node, atoms::CLASS, class.as_str())?;
    if !spec.role.is_empty() {
        ui.set(node, atoms::ROLE, spec.role)?;
    }
    // a popup with no list (a tooltip) lets the pointer through to the text
    if spec.rows.is_empty() {
        ui.set(node, atoms::POINTER_EVENTS, "none")?;
    }
    let list = ui.add(Some(node), "native-popup-list", "")?;
    let line = ui.add(Some(node), "native-popup-line", "")?;
    let picture = ui.add(Some(node), "native-popup-picture", "")?;
    let doc = ui.add(Some(node), "native-popup-doc", "")?;
    for n in [list, line, picture, doc] {
        ui.set(n, atoms::DISPLAY, "none")?;
    }
    Ok(Parts { node, list, line, doc, picture, rows: Vec::new(), details: None })
}

/// A new row of a list.
fn add_row(ui: &mut Ui, list: NodeId) -> Result<NodeId, Error> {
    let row = ui.add(Some(list), "native-popup-row", "")?;
    ui.add(Some(row), "native-popup-swatch", "")?;
    ui.add(Some(row), "native-popup-icon", "")?;
    ui.add(Some(row), "native-popup-label", "")?;
    ui.add(Some(row), "native-popup-detail", "")?;
    Ok(row)
}

/// Show `r` in `row`.
fn fill_row(ui: &mut Ui, row: NodeId, r: &OverlayRow, selected: bool) -> Result<(), Error> {
    let k = children(ui, row).to_vec();
    let [swatch, icon, label, detail] = k[..] else { return Ok(()) };
    show(ui, swatch, r.swatch.is_some())?;
    show(ui, icon, r.swatch.is_none())?;
    if let Some(c) = r.swatch {
        ui.set(swatch, atoms::BACKGROUND_COLOR, Value::Color(c))?;
    }
    set_text(ui, icon, atoms::TEXT, &r.icon)?;
    if r.icon_color != 0 {
        set_text(ui, icon, atoms::COLOR, &css_color(r.icon_color))?;
    }
    set_text(ui, label, atoms::TEXT, &r.label)?;
    set_text(ui, row, atoms::LABEL, &r.label)?;
    set_text(ui, detail, atoms::TEXT, &r.detail)?;
    show(ui, detail, !r.detail.is_empty())?;
    select_row(ui, row, selected)
}

fn select_row(ui: &mut Ui, row: NodeId, on: bool) -> Result<(), Error> {
    if ui.get(row, atoms::SELECTED) != Ok(Value::Bool(on)) {
        ui.set(row, atoms::SELECTED, on)?;
        ui.set(row, atoms::CLASS, if on { "selected" } else { "" })?;
    }
    Ok(())
}

/// Bring the nodes of `old` in line with `new`. Returns (the size may
/// have changed, the selected row moved).
fn update(ui: &mut Ui, w: &Widgets, owner: NodeId, p: &mut Parts, old: Option<&OverlaySpec>, new: &OverlaySpec) -> Result<(bool, bool), Error> {
    let mut resized = old.is_none();
    let mut reveal = false;
    let old_w = old.map_or(0.0, |o| o.width);
    if old_w != new.width {
        if new.width > 0.0 {
            ui.set(p.node, atoms::WIDTH, new.width)?;
        } else {
            ui.set(p.node, atoms::WIDTH, "auto")?;
        }
        resized = true;
    }
    if old.is_none_or(|o| o.rows != new.rows) {
        while p.rows.len() < new.rows.len() {
            let row = add_row(ui, p.list)?;
            p.rows.push(row);
        }
        for (i, &row) in p.rows.iter().enumerate() {
            match new.rows.get(i) {
                Some(r) => {
                    show(ui, row, true)?;
                    fill_row(ui, row, r, new.selected == Some(i))?;
                }
                None => show(ui, row, false)?,
            }
        }
        show(ui, p.list, !new.rows.is_empty())?;
        resized = true;
        reveal = true;
    } else if old.is_some_and(|o| o.selected != new.selected) {
        for (i, &row) in p.rows.iter().enumerate().take(new.rows.len()) {
            select_row(ui, row, new.selected == Some(i))?;
        }
        reveal = true;
    }
    if old.is_none_or(|o| o.text != new.text) {
        for c in children(ui, p.line).to_vec() {
            ui.destroy(c)?;
        }
        for (t, class) in &new.text {
            let n = ui.add(Some(p.line), "native-popup-text", "")?;
            ui.set(n, atoms::TEXT, t.as_str())?;
            if !class.is_empty() {
                ui.set(n, atoms::CLASS, *class)?;
            }
        }
        show(ui, p.line, !new.text.is_empty())?;
        resized = true;
    }
    if old.is_none_or(|o| o.picture != new.picture) {
        for c in children(ui, p.picture).to_vec() {
            ui.destroy(c)?;
        }
        if let Some(pic) = &new.picture {
            ui.set(p.picture, atoms::WIDTH, pic.width)?;
            ui.set(p.picture, atoms::HEIGHT, pic.height)?;
            let img = ui.add(Some(p.picture), if pic.vector { "svg" } else { "image" }, "")?;
            ui.set(img, atoms::SRC, pic.src.as_str())?;
            ui.set(img, atoms::WIDTH, pic.width)?;
            ui.set(img, atoms::HEIGHT, pic.height)?;
        }
        show(ui, p.picture, new.picture.is_some())?;
        resized = true;
    }
    if old.is_none_or(|o| o.doc != new.doc) {
        rich_doc::fill(ui, p.doc, &new.doc)?;
        show(ui, p.doc, !new.doc.is_empty())?;
        resized = true;
    }
    if old.is_none_or(|o| o.details != new.details) {
        match (&mut p.details, new.details.is_empty()) {
            (Some(d), true) => {
                ui.destroy(*d)?;
                p.details = None;
            }
            (None, true) => {}
            (d, false) => {
                let node = match *d {
                    Some(n) => n,
                    None => {
                        let n = w.add_overlay(ui, owner, "native-popup-details")?;
                        ui.set(n, atoms::CLASS, ui.get(p.node, atoms::CLASS).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default())?;
                        crate::tree::mark_part(ui, n, owner, "native-popup-details", "")?;
                        *d = Some(n);
                        n
                    }
                };
                rich_doc::fill(ui, node, &new.details)?;
                crate::tree::adopt_parts(ui, owner, node, &|_, _| false)?;
            }
        }
        resized = true;
    }
    // the nodes are the owner's parts: `code-editor::part(popup-row)`
    if resized {
        let class = ui.get(p.node, atoms::CLASS).ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
        crate::tree::mark_part(ui, p.node, owner, "native-popup", &class)?;
        crate::tree::adopt_parts(ui, owner, p.node, &|_, _| false)?;
    }
    Ok((resized, reveal))
}

/// Where a popup of size (w, h) goes at `anchor` (window coordinates):
/// below it, or above it when `up` (or there is no room below); inside
/// the window. Returns the place and whether it went up.
fn spot(view: Rect, anchor: Rect, w: f32, h: f32, up: Option<bool>, above: bool) -> (f32, f32, bool) {
    let below = anchor.y + anchor.height;
    let fits_below = below + h <= view.y + view.height;
    let fits_above = anchor.y - h >= view.y;
    let up = match up {
        // (stay where it was while it fits: no jumps while typing)
        Some(true) if fits_above => true,
        Some(false) if fits_below => false,
        _ if above => fits_above || !fits_below,
        _ => !fits_below && fits_above,
    };
    let y = if up { anchor.y - h } else { below };
    let x = anchor.x.min(view.x + view.width - w).max(view.x);
    let y = y.min(view.y + view.height - h).max(view.y);
    (x, y, up)
}

/// Where the details window of size (w, h) goes beside the popup `r`:
/// right of it, else left of it, else below it (above it when the popup
/// went up); inside the window.
fn beside(view: Rect, r: Rect, w: f32, h: f32, up: bool) -> (f32, f32) {
    const GAP: f32 = 2.0;
    let (x, y) = if r.x + r.width + GAP + w <= view.x + view.width {
        (r.x + r.width + GAP, r.y)
    } else if r.x - GAP - w >= view.x {
        (r.x - GAP - w, r.y)
    } else if up {
        (r.x, r.y - GAP - h)
    } else {
        (r.x, r.y + r.height + GAP)
    };
    (x.min(view.x + view.width - w).max(view.x), y.min(view.y + view.height - h).max(view.y))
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

    /// After each update: ask the owners for their popups, change the
    /// changed ones in place and place them. Returns (changed, placed: lay
    /// out again).
    pub(crate) fn overlays_frame(&mut self, ui: &mut Ui) -> (bool, bool) {
        let owners = self.known.overlays.clone();
        let mut changed = false;
        let mut shown = std::mem::take(&mut self.overlays.shown);
        // popups of owners that are gone
        shown.retain(|s| {
            let alive = ui.context().node(s.owner).is_some() && owners.contains(&s.owner);
            if !alive {
                drop_parts(ui, &s.parts);
                changed = true;
            }
            alive
        });
        for owner in owners {
            let Some(src) = crate::tree::type_of(ui, owner).and_then(|t| self.overlays.source(t)) else { continue };
            let specs = (src.fetch)(ui, owner);
            // popups that went
            shown.retain(|s| {
                let keep = s.owner != owner || specs.iter().any(|n| n.key == s.spec.key);
                if !keep {
                    drop_parts(ui, &s.parts);
                    changed = true;
                }
                keep
            });
            for spec in specs {
                let i = shown.iter().position(|s| s.owner == owner && s.spec.key == spec.key);
                if let Some(i) = i {
                    let s = &mut shown[i];
                    if s.spec == spec {
                        continue;
                    }
                    match update(ui, self, owner, &mut s.parts, Some(&s.spec), &spec) {
                        Ok((resized, reveal)) => {
                            s.placed &= !resized && s.spec.anchor == spec.anchor;
                            s.reveal |= reveal;
                        }
                        Err(e) => debug_assert!(false, "native popup: {e:?}"),
                    }
                    s.spec = spec;
                } else {
                    let made = build(ui, self, owner, &spec).and_then(|mut parts| update(ui, self, owner, &mut parts, None, &spec).map(|_| parts));
                    match made {
                        Ok(parts) => shown.push(Shown { owner, spec, parts, placed: false, up: None, reveal: true }),
                        Err(e) => debug_assert!(false, "native popup: {e:?}"),
                    }
                }
                changed = true;
            }
        }
        // placed once their size is known (the next layout)
        let mut moved = false;
        let view = root_rect(ui).map(|r| r.1);
        for s in &mut shown {
            if s.placed {
                continue;
            }
            let (Some(view), Some(at), Some(size)) = (view, screen_rect(ui, s.owner), ui.layout(s.parts.node).map(|l| l.rect)) else {
                moved = true;
                continue;
            };
            let a = s.spec.anchor;
            let (x, y, up) = spot(view, Rect::new(at.x + a.x, at.y + a.y, a.width, a.height), size.width, size.height, s.up, s.spec.above);
            let _ = crate::tree::place_at(ui, s.parts.node, x, y);
            s.up = Some(up);
            if let Some(d) = s.parts.details {
                let Some(ds) = ui.layout(d).map(|l| l.rect) else {
                    moved = true;
                    continue;
                };
                let (dx, dy) = beside(view, Rect::new(x, y, size.width, size.height), ds.width, ds.height, up);
                let _ = crate::tree::place_at(ui, d, dx, dy);
            }
            s.placed = true;
            moved = true;
            changed = true;
        }
        // the selected row in view (its list scrolls)
        for s in &mut shown {
            if !std::mem::take(&mut s.reveal) {
                continue;
            }
            if let Some(&row) = s.spec.selected.and_then(|i| s.parts.rows.get(i)) {
                if ui.layout(row).is_some() {
                    ui.scroll_into_view(row, ScrollIntoView { block: ScrollAlign::Nearest, inline: ScrollAlign::Nearest, behavior: ScrollBehavior::Instant });
                } else {
                    s.reveal = true;
                    moved = true;
                }
            }
        }
        self.overlays.shown = shown;
        (changed, moved)
    }

    /// A press at (x, y) on a native popup. A press on a row picks it and
    /// goes no further (true), so the owner keeps the focus. A press on
    /// the scroll bar of a list or on the details goes on (false); the
    /// owner gets the focus back after it.
    pub(crate) fn overlay_press(&mut self, ui: &mut Ui, x: f32, y: f32) -> bool {
        let Some(hit) = ui.hit_test(x, y) else { return false };
        let Some(s) = self.overlays.shown.iter().find(|s| inside(ui, hit, s.parts.node) || s.parts.details.is_some_and(|d| inside(ui, hit, d))) else { return false };
        let (owner, key) = (s.owner, s.spec.key);
        let row = s.parts.rows.iter().take(s.spec.rows.len()).position(|&r| inside(ui, hit, r));
        let Some(row) = row else {
            // the scroll bar of the list, the details: the press goes on to
            // them, and then the owner gets the focus back (it keeps the keys)
            self.overlays.refocus = Some(owner);
            return false;
        };
        if let Some(src) = crate::tree::type_of(ui, owner).and_then(|t| self.overlays.source(t)) {
            (src.pick)(ui, owner, key, row);
        }
        true
    }

    /// The popup nodes a native widget shows now (for tests and tools):
    /// each popup, then its details window if it has one.
    pub fn overlays_of(&self, owner: NodeId) -> Vec<NodeId> {
        self.overlays.shown.iter().filter(|s| s.owner == owner).flat_map(|s| std::iter::once(s.parts.node).chain(s.parts.details)).collect()
    }
}

fn drop_parts(ui: &mut Ui, p: &Parts) {
    let _ = ui.destroy(p.node);
    if let Some(d) = p.details {
        let _ = ui.destroy(d);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_stay_and_flip() {
        let view = Rect::new(0.0, 0.0, 800.0, 600.0);
        // room below: below
        assert_eq!(spot(view, Rect::new(10.0, 100.0, 1.0, 20.0), 300.0, 200.0, None, false), (10.0, 120.0, false));
        // no room below: above
        assert_eq!(spot(view, Rect::new(10.0, 500.0, 1.0, 20.0), 300.0, 200.0, None, false), (10.0, 300.0, true));
        // it went up before and still fits there: it stays up
        assert!(spot(view, Rect::new(10.0, 300.0, 1.0, 20.0), 300.0, 100.0, Some(true), false).2);
        // the details: right, else left, else under
        assert_eq!(beside(view, Rect::new(10.0, 10.0, 300.0, 200.0), 300.0, 100.0, false), (312.0, 10.0));
        assert_eq!(beside(view, Rect::new(450.0, 10.0, 300.0, 200.0), 300.0, 100.0, false), (148.0, 10.0));
        assert_eq!(beside(view, Rect::new(250.0, 10.0, 300.0, 200.0), 300.0, 100.0, false), (250.0, 212.0));
    }
}
