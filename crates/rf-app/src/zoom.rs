//! Zoom of a window's content, as a browser's zoom (Ctrl +, Ctrl -,
//! Ctrl 0): [`crate::AppWindow::set_zoom`].
//!
//! A zoom of 1.5 makes a CSS px 1.5 times as large: the layout gets the
//! window's size in CSS px divided by 1.5 (so `@media (width)` sees the
//! smaller width), and the frame is drawn at 1.5 times the window's device
//! scale (`@media (resolution)` sees that too). Text is laid out and
//! rasterized again at the new scale: it stays sharp. Pointer, touch, wheel
//! and drop positions are divided by the zoom before the UI sees them; the
//! input method's caret, the autofill fields and the screen reader's boxes
//! are multiplied by it before the window gets them.
//!
//! This module has the browser's steps ([`STEPS`], [`step_in`],
//! [`step_out`]) and its keys ([`shortcut`]), for apps that want them. An
//! app keeps the zoom itself if it wants it next time.

/// The zoom steps of the browsers, from 50 % to 200 %.
pub const STEPS: [f32; 11] = [0.5, 0.67, 0.75, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 1.75, 2.0];

/// The smallest and the largest zoom [`crate::AppWindow::set_zoom`] takes
/// (as in Chrome: 25 % to 500 %).
pub const RANGE: (f32, f32) = (0.25, 5.0);

/// The next step of [`STEPS`] above `zoom` (the last one at most).
pub fn step_in(zoom: f32) -> f32 {
    STEPS.iter().copied().find(|&s| s > zoom + 1e-3).unwrap_or(STEPS[STEPS.len() - 1].max(zoom))
}

/// The next step of [`STEPS`] below `zoom` (the first one at least).
pub fn step_out(zoom: f32) -> f32 {
    STEPS.iter().rev().copied().find(|&s| s < zoom - 1e-3).unwrap_or(STEPS[0].min(zoom))
}

/// What a zoom key asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    /// Ctrl and + (or =, the same key without Shift): the next step up.
    In,
    /// Ctrl and -: the next step down.
    Out,
    /// Ctrl and 0: 100 %.
    Reset,
}

impl Shortcut {
    /// The zoom after this key, from `zoom`.
    pub fn apply(self, zoom: f32) -> f32 {
        match self {
            Shortcut::In => step_in(zoom),
            Shortcut::Out => step_out(zoom),
            Shortcut::Reset => 1.0,
        }
    }
}

/// The browser's zoom keys: Ctrl + or Ctrl = (in), Ctrl - (out), Ctrl 0
/// (back to 100 %); Command instead of Ctrl on macOS and iOS
/// ([`crate::map_mods`]). The number pad's keys count too. `None` for
/// every other input.
pub fn shortcut(input: &renderfi::Input) -> Option<Shortcut> {
    let renderfi::Input::Key { key: renderfi::Key::Char(c), pressed: true, mods } = input else { return None };
    if !mods.ctrl || mods.alt {
        return None;
    }
    match c {
        '+' | '=' => Some(Shortcut::In),
        '-' | '_' => Some(Shortcut::Out),
        '0' => Some(Shortcut::Reset),
        _ => None,
    }
}

/// A zoom as [`crate::AppWindow::set_zoom`] keeps it: in [`RANGE`], 1 for
/// a value that is not a number.
pub(crate) fn clamp(zoom: f32) -> f32 {
    if zoom.is_finite() { zoom.clamp(RANGE.0, RANGE.1) } else { 1.0 }
}

/// A window event with its positions in the CSS px of a UI at `zoom`
/// (window units divided by the zoom). Events without a position, and every
/// event at zoom 1, are given back as they are.
pub(crate) fn event(event: &rf_platform::Event, zoom: f32) -> std::borrow::Cow<'_, rf_platform::Event> {
    use rf_platform::Event as E;
    use std::borrow::Cow;
    let has_position = matches!(event, E::PointerMoved { .. } | E::PointerButton { .. } | E::Pointer { .. } | E::Wheel { .. } | E::DragEnter { .. } | E::DragMove { .. } | E::Drop { .. } | E::Pinch { .. });
    if zoom == 1.0 || !has_position {
        return Cow::Borrowed(event);
    }
    let k = 1.0 / zoom;
    let mut e = event.clone();
    match &mut e {
        E::PointerMoved { x, y, .. } | E::PointerButton { x, y, .. } | E::Pointer { x, y, .. } | E::DragEnter { x, y, .. } | E::DragMove { x, y, .. } | E::Drop { x, y, .. } | E::Pinch { x, y, .. } => {
            (*x, *y) = (*x * k, *y * k);
        }
        // a touchpad's content follows the fingers, at any zoom
        E::Wheel { dx, dy, .. } => (*dx, *dy) = (*dx * k, *dy * k),
        _ => {}
    }
    Cow::Owned(e)
}

/// The boxes of the autofill fields in window units, for a UI at `zoom`.
pub(crate) fn form(mut state: rf_util::autofill::FormState, zoom: f32) -> rf_util::autofill::FormState {
    if zoom != 1.0
        && let Some(form) = &mut state.form
    {
        for f in &mut form.fields {
            f.rect = f.rect.map(|v| v * zoom);
        }
    }
    state
}

/// What stays in its place when the zoom changes, as in a browser: the
/// focused node when it shows, else the content at the top of the scroll
/// container under the middle of the window. A point of the node (a part
/// of its height) stays at the same part of its scroll container's height.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Anchor {
    node: renderfi::NodeId,
    scroller: renderfi::NodeId,
    /// The point as a part of the node's height (0: its top).
    in_node: f32,
    /// The point as a part of the scroll container's height.
    in_view: f32,
}

impl Anchor {
    /// The anchor in the last layout of `ui`. `view`: the size of the
    /// window in the CSS px of that layout.
    pub(crate) fn capture(ui: &renderfi::Ui, view: (f32, f32)) -> Option<Anchor> {
        let (vw, vh) = view;
        let shows = |r: renderfi::Rect| r.width > 0.0 && r.height > 0.0 && r.x < vw && r.y < vh && r.x + r.width > 0.0 && r.y + r.height > 0.0;
        // the focused node, when it shows: its top (or the part that shows)
        if let Some(f) = ui.focused()
            && let Some(r) = ui.screen_rect(f).filter(|&r| shows(r))
            && let Some(s) = scroller_above(ui, f)
            && let Some(sr) = ui.screen_rect(s)
        {
            return Anchor::at(f, r, s, sr, r.y.max(sr.y));
        }
        // the content of a scrolled container: the first one down the
        // middle of the window. (A container at offset 0 needs nothing: its
        // top stays at its top. A bar over it is in none that scrolled.)
        const SAMPLES: usize = 8;
        for i in 0..SAMPLES {
            let (x, y) = (vw / 2.0, vh * (i as f32 + 0.5) / SAMPLES as f32);
            let Some(hit) = ui.hit_test(x, y) else { continue };
            let mut scrolled = scroller_above(ui, hit);
            while let Some(s) = scrolled
                && ui.scroll_offset(s).1 == 0.0
            {
                scrolled = scroller_above(ui, s);
            }
            let Some(s) = scrolled else { continue };
            let Some(sr) = ui.screen_rect(s) else { continue };
            // what is at the top of that container (its first line): the
            // point at its top edge stays there
            let top = sr.y.max(0.0);
            let (node, py) = match ui.hit_test(x, top + 1.0).filter(|&n| n != s && inside(ui, n, s)) {
                Some(n) => (n, top),
                None => (hit, y),
            };
            let Some(r) = ui.screen_rect(node) else { continue };
            return Anchor::at(node, r, s, sr, py);
        }
        None
    }

    fn at(node: renderfi::NodeId, r: renderfi::Rect, scroller: renderfi::NodeId, sr: renderfi::Rect, py: f32) -> Option<Anchor> {
        let part = |v: f32, len: f32| if len > 0.0 { v / len } else { 0.0 };
        Some(Anchor { node, scroller, in_node: part(py - r.y, r.height), in_view: part(py - sr.y, sr.height) })
    }

    /// After the layout at the new zoom: scroll the containers so the
    /// anchor is where it was. True when an offset changed.
    pub(crate) fn restore(&self, ui: &mut renderfi::Ui) -> bool {
        let (Some(r), Some(sr)) = (ui.screen_rect(self.node), ui.screen_rect(self.scroller)) else { return false };
        let mut rest = (r.y + self.in_node * r.height) - (sr.y + self.in_view * sr.height);
        let mut moved = false;
        // the anchor's container first; what it cannot take goes to the
        // ones around it
        let mut at = Some(self.scroller);
        while let Some(s) = at
            && rest.abs() >= 0.5
        {
            let (x, y) = ui.scroll_offset(s);
            ui.set_scroll_offset(s, x, y + rest);
            let now = ui.scroll_offset(s).1;
            moved |= now != y;
            rest -= now - y;
            at = scroller_above(ui, s);
        }
        moved
    }
}

/// The nearest scroll container above `node` (not `node` itself).
fn scroller_above(ui: &renderfi::Ui, node: renderfi::NodeId) -> Option<renderfi::NodeId> {
    let parent = ui.context().node(node)?.parent?;
    ui.scroll_container(parent)
}

/// `node` is inside `outer` (below it in the tree).
fn inside(ui: &renderfi::Ui, node: renderfi::NodeId, outer: renderfi::NodeId) -> bool {
    let mut at = ui.context().node(node).and_then(|n| n.parent);
    while let Some(n) = at {
        if n == outer {
            return true;
        }
        at = ui.context().node(n).and_then(|n| n.parent);
    }
    false
}
