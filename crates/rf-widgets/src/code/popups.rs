//! The popups of the code editor: the completion list (with the doc of
//! the selected item), signature help and the hover tooltip (with its
//! picture). The editor does not draw them: it describes them, and the
//! widgets make nodes in the top layer (`crate::overlay`), so no box and
//! no scroll container cuts them. The editor keeps the keys.

use super::super::model::Pos;
use super::CodeEditor;

/// The rows a completion list has at most (it scrolls; more items than
/// this are left out: type more to find them).
const LIST_MAX_ROWS: usize = 500;
/// The width of a completion list: from its longest item, within these.
const LIST_MIN_W: f32 = 220.0;
const LIST_MAX_W: f32 = 560.0;
use crate::overlay::{OverlayPicture, OverlayRow, OverlaySource, OverlaySpec};
use renderfi::native::{Rect, WidgetCx};
use renderfi::{NodeId, Ui};

/// The code editor as a source of top-layer popups.
pub(crate) const SOURCE: OverlaySource = OverlaySource { fetch, pick };

fn fetch(ui: &mut Ui, node: NodeId) -> Vec<OverlaySpec> {
    ui.with_native::<CodeEditor, _>(node, |e, cx| {
        let now = e.overlays(cx);
        e.popups_fetched.clone_from(&now);
        now
    })
    .unwrap_or_default()
}

fn pick(ui: &mut Ui, node: NodeId, key: &str, row: usize) {
    if key != "completion" {
        return;
    }
    super::super::with(ui, node, |e, cx| {
        if let Some(c) = &mut e.completion {
            c.selected = (c.top + row).min(c.shown.len().saturating_sub(1));
        }
        e.accept_completion(cx);
    });
}

impl CodeEditor {
    /// The x of the place `p` in the editor (local), about.
    fn popup_x(&self, p: Pos) -> f32 {
        self.text_x() + self.col_x_estimate(p) - self.scroll_x
    }

    /// The popups to show now. A completion list or signature help whose
    /// line is out of view closes.
    pub(crate) fn overlays(&mut self, cx: &mut WidgetCx) -> Vec<OverlaySpec> {
        if self.completion.is_none() && self.signature.is_none() && self.tooltip.is_none() {
            return Vec::new();
        }
        // the focus went away (and did not come back in the same input):
        // the list and signature help close, as in other editors
        if !cx.is_focused() {
            self.completion = None;
            self.signature = None;
        }
        self.measure_now(cx);
        let mut out = Vec::new();
        let in_view = |e: &CodeEditor, row: usize| {
            let y = e.row_y(row);
            y + e.lh > 0.0 && y < e.size.height
        };
        if let Some(c) = &self.completion {
            let p = self.doc.pos(c.list.start.min(self.doc.len()));
            let row = self.place(p).0;
            if !in_view(self, row) {
                self.completion = None;
            }
        }
        if let Some(c) = &self.completion {
            let p = self.doc.pos(c.list.start.min(self.doc.len()));
            let row = self.place(p).0;
            // one width for the whole list, from all its items: it stays
            // the same while the user types (the list filters) and scrolls
            let chars = |t: &str| t.chars().count() as f32;
            let label = c.list.items.iter().map(|i| chars(&i.label)).fold(0.0, f32::max);
            let detail = c.list.items.iter().map(|i| chars(&i.detail)).fold(0.0, f32::max);
            let width = ((label + detail + 3.0) * self.cw + 48.0).clamp(LIST_MIN_W, LIST_MAX_W);
            let rows = c
                .shown
                .iter()
                .take(LIST_MAX_ROWS)
                .map(|&i| {
                    let item = &c.list.items[i];
                    let (letter, var) = item.kind.icon();
                    OverlayRow {
                        icon: letter.to_string(),
                        icon_color: cx.color_var(var, rf_syntax::theme::DARK.get(var).unwrap_or(0)),
                        swatch: item.color,
                        label: item.label.clone(),
                        detail: item.detail.clone(),
                    }
                })
                .collect();
            out.push(OverlaySpec {
                key: "completion",
                anchor: Rect::new((self.popup_x(p) - 24.0).max(0.0), self.row_y(row), 1.0, self.lh),
                role: "listbox",
                rows,
                selected: Some(c.selected).filter(|&s| s < LIST_MAX_ROWS),
                // the doc of the selected item: its own window beside the list
                details: if self.show_details { c.current().map(|i| i.doc.clone()).unwrap_or_default() } else { String::new() },
                width,
                class: "code",
                ..OverlaySpec::default()
            });
        }
        let prim = self.doc.pos(self.doc.primary_sel().head);
        let prim_row = self.place(prim).0;
        if self.signature.is_some() && !in_view(self, prim_row) {
            self.signature = None;
        }
        if let Some(sig) = &self.signature {
            let mut text = vec![(sig.label.clone(), "")];
            if let Some(&(a, b)) = sig.params.get(sig.active).filter(|&&(a, b)| a <= b && b <= sig.label.len() && sig.label.is_char_boundary(a) && sig.label.is_char_boundary(b)) {
                text = vec![(sig.label[..a].to_string(), ""), (sig.label[a..b].to_string(), "active"), (sig.label[b..].to_string(), "")];
                text.retain(|t| !t.0.is_empty());
            }
            out.push(OverlaySpec {
                key: "signature",
                anchor: Rect::new(self.popup_x(prim), self.row_y(prim_row), 1.0, self.lh),
                above: true,
                role: "tooltip",
                text,
                doc: sig.doc.clone(),
                class: "code",
                ..OverlaySpec::default()
            });
        }
        if let Some((x, y, text, picture)) = &self.tooltip {
            let row = ((*y as f64 + self.scroll_y) / self.lh as f64).max(0.0) as usize;
            out.push(OverlaySpec {
                key: "hover",
                anchor: Rect::new(*x, self.row_y(row), 1.0, self.lh),
                above: true,
                role: "tooltip",
                doc: text.clone(),
                picture: picture.as_ref().map(|q| OverlayPicture { src: q.src.clone(), width: q.width, height: q.height, vector: q.vector }),
                class: "code",
                ..OverlaySpec::default()
            });
        }
        out
    }
}
