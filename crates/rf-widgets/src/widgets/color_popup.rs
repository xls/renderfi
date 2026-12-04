//! The popup of a color-picker: saturation/value square, hue strip, and a
//! text field that takes hex, `rgb()`, `hsl()`, `hsb()` and color names.

use super::color::{argb_to_hsv, hsv_to_argb, parse_typed, to_hex};
use super::{Anchor, Popup, PopupBody, Widgets};
use crate::tree::{local_point, screen_rect};
use renderfi::{Action, Error, Length, NodeId, Ui, Value, atoms};

/// Thin columns that make up the square. More look smoother, fewer are cheaper.
const COLUMNS: usize = 32;
const BLACK: Value = Value::Color(0xFF00_0000);

/// An open picker: the color as HSV (so the hue stays while the color is
/// gray) and the nodes that show it.
pub(crate) struct Picker {
    h: f32,
    s: f32,
    v: f32,
    hue: NodeId,
    columns: Vec<NodeId>,
    sv_cursor: NodeId,
    hue_cursor: NodeId,
    preview: NodeId,
    hex: NodeId,
}

impl Widgets {
    pub(crate) fn open_color(&mut self, ui: &mut Ui, picker: NodeId) -> Result<(), Error> {
        let anchor = Anchor::Below(screen_rect(ui, picker).ok_or(Error::InvalidHandle { node: picker })?);
        let color = super::color::value(ui, picker);
        self.open_color_at(ui, picker, anchor, color)
    }

    /// Open the picker for the color value a code editor edits (a click
    /// on a color square, `code::begin_color_edit`), under the square.
    /// Each pick is written over the value in the text (`code::recolor`).
    /// [`Widgets::input`] calls this by itself.
    #[cfg(feature = "code-editor")]
    pub fn open_code_color(&mut self, ui: &mut Ui, editor: NodeId) -> Result<(), Error> {
        let Some(edit) = crate::code::color_edit(ui, editor) else { return Ok(()) };
        let o = screen_rect(ui, editor).ok_or(Error::InvalidHandle { node: editor })?;
        let anchor = Anchor::Below(renderfi::Rect::new(o.x + edit.rect.x, o.y + edit.rect.y, edit.rect.width, edit.rect.height));
        self.open_color_at(ui, editor, anchor, edit.color)
    }

    /// The picker popup of `picker`, starting at `color`.
    fn open_color_at(&mut self, ui: &mut Ui, picker: NodeId, anchor: Anchor, color: u32) -> Result<(), Error> {
        let popup = self.new_popup(ui, picker, "color-popup", "dialog", anchor)?;
        super::own_ui(ui, popup)?;
        let main = ui.add(Some(popup), "box", "flex-direction: row")?;
        ui.set(main, atoms::CLASS, "color-main")?;
        let sv = ui.add(Some(main), "color-sv", "")?;
        let column = "flex-grow: 1; flex-basis: 0; pointer-events: none";
        let columns = (0..COLUMNS).map(|_| ui.add(Some(sv), "box", column)).collect::<Result<Vec<_>, _>>()?;
        let sv_cursor = ui.add(Some(sv), "color-cursor", "")?;
        ui.set(sv_cursor, atoms::CLASS, "sv")?;
        let hue = ui.add(Some(main), "color-hue", "")?;
        for i in 0..6 {
            let seg = ui.add(Some(hue), "box", column)?;
            ui.set(seg, atoms::BACKGROUND_COLOR, Value::Color(hsv_to_argb(i as f32 * 60.0, 1.0, 1.0)))?;
            ui.set(seg, atoms::BACKGROUND_GRADIENT_TO, Value::Color(hsv_to_argb((i + 1) as f32 * 60.0, 1.0, 1.0)))?;
        }
        let hue_cursor = ui.add(Some(hue), "color-cursor", "")?;
        ui.set_style(hue_cursor, "left: 0; right: 0; width: auto")?;
        ui.set(hue_cursor, atoms::CLASS, "hue")?;
        let bottom = ui.add(Some(popup), "box", "flex-direction: row; align-items: center")?;
        ui.set(bottom, atoms::CLASS, "color-bottom")?;
        let preview = ui.add(Some(bottom), "box", "")?;
        ui.set(preview, atoms::CLASS, "color-preview")?;
        let hex = ui.add(Some(bottom), "color-hex", "")?;
        let (h, s, v) = argb_to_hsv(color);
        let mut p = Picker { h, s, v, hue, columns, sv_cursor, hue_cursor, preview, hex };
        p.show(ui, true, true)?;
        self.show_popup(ui, popup, picker, anchor, PopupBody::Color(p));
        Ok(())
    }

    /// Press or drag in the square or the hue strip.
    pub(crate) fn color_pick(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(Popup { owner, body: PopupBody::Color(p), .. }) = &mut self.popup else { return Ok(()) };
        let Some(((x, y), (width, height))) = local_point(ui, a.node, a.x, a.y) else { return Ok(()) };
        let fx = (x / width.max(1.0)).clamp(0.0, 1.0);
        let fy = (y / height.max(1.0)).clamp(0.0, 1.0);
        let hue_changed = a.node == p.hue;
        if hue_changed {
            p.h = fy * 360.0;
        } else {
            (p.s, p.v) = (fx, 1.0 - fy);
        }
        p.show(ui, hue_changed, true)?;
        let (owner, color) = (*owner, p.argb());
        self.set_color(ui, owner, color)
    }

    /// The hex field changed (typing or Enter).
    pub(crate) fn color_hex(&mut self, ui: &mut Ui, a: &Action) -> Result<(), Error> {
        let Some(Popup { owner, body: PopupBody::Color(p), .. }) = &mut self.popup else { return Ok(()) };
        let text = ui.get(a.node, atoms::TEXT)?;
        // hex, or a typed rgb(), hsl(), hsb(), a name
        let Some(color) = text.as_str().and_then(parse_typed) else { return Ok(()) };
        let (h, s, v) = argb_to_hsv(color);
        // a gray has no hue: keep the one shown
        if s > 0.0 {
            p.h = h;
        }
        (p.s, p.v) = (s, v);
        // do not rewrite the text while the user types it
        p.show(ui, true, false)?;
        let owner = *owner;
        self.set_color(ui, owner, color)
    }

    /// Set the picker's color from the user and send `on-change` if it changed.
    fn set_color(&mut self, ui: &mut Ui, picker: NodeId, color: u32) -> Result<(), Error> {
        // a color value in a code editor: the text changes
        #[cfg(feature = "code-editor")]
        if crate::code::color_edit(ui, picker).is_some() {
            if !crate::code::recolor(ui, picker, color) {
                self.close_popup(ui);
            }
            return Ok(());
        }
        if super::color::value(ui, picker) == color {
            return Ok(());
        }
        ui.set(picker, self.n.value, Value::Color(color))?;
        super::color::sync(ui, &self.n, picker)?;
        self.emit_change(ui, picker);
        Ok(())
    }
}

impl Picker {
    fn argb(&self) -> u32 {
        hsv_to_argb(self.h, self.s, self.v)
    }

    /// Show the current color: cursors and preview, the square's columns
    /// when the hue changed, the hex text when asked.
    fn show(&mut self, ui: &mut Ui, hue_changed: bool, hex: bool) -> Result<(), Error> {
        if hue_changed {
            for (i, &c) in self.columns.iter().enumerate() {
                let s = i as f32 / (COLUMNS - 1) as f32;
                // from the color at full value down to black: exactly v = 1 - y
                ui.set(c, atoms::BACKGROUND_COLOR, Value::Color(hsv_to_argb(self.h, s, 1.0)))?;
                ui.set(c, atoms::BACKGROUND_GRADIENT_TO, BLACK)?;
            }
        }
        let pct = |f: f32| Length::percent(f * 100.0);
        ui.set(self.sv_cursor, atoms::LEFT, pct(self.s))?;
        ui.set(self.sv_cursor, atoms::TOP, pct(1.0 - self.v))?;
        ui.set(self.hue_cursor, atoms::TOP, pct(self.h / 360.0))?;
        ui.set(self.preview, atoms::BACKGROUND_COLOR, Value::Color(self.argb()))?;
        if hex {
            ui.set(self.hex, atoms::TEXT, to_hex(self.argb()))?;
        }
        Ok(())
    }
}
