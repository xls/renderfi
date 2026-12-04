//! `combo-box`: a text field with a list of suggestions that follows what
//! is typed.
//!
//! ```text
//! <combo-box id="font" value="Noto Sans" on-change="font" style="width: 180">
//!   <option>Noto Sans</option><option>Noto Serif</option><option>Fira Code</option>
//! </combo-box>
//! ```
//!
//! Typing opens the list with the options that contain the text (`filter`
//! "prefix": that start with it), ignoring case. Keys while typing:
//! Up/Down move through the list (and open it), Enter takes the
//! highlighted option or the typed text, Escape closes the list (or puts
//! the old text back), Tab completes the text to the highlighted (or
//! first) suggestion, and moves on when there is nothing to complete. The
//! value is kept on Enter, Tab and when the field loses the focus; a
//! change sends `on-change`.
//!
//! With `restrict`, only the options are values: other text goes back.
//! Without it, any text is a value.
//!
//! Suggestions from the app (a search, a slow source): `on-input` is sent
//! with the event "input" for every change of the text; read the text with
//! [`text`] and give new options with [`Widgets::set_combo_options`].
//!
//! The field has the role `combobox`, `expanded` while the list shows,
//! and its `active-descendant` names the highlighted suggestion.
//!
//! Parts: `combo-input` (the text field) and `combo-arrow` (opens the list).

use super::list::ListSpec;
use super::select::{option_value, options_of};
use super::{Anchor, Names, Popup, PopupBody, Widgets, action, parts};
use crate::tree::{add_type, children, flag, is, parent, prop, screen_rect, string, type_id};
use renderfi::{Atom, Context, Error, Key, Kind, NodeId, TypeId, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "combo-box", "box", "A text field with a drop-down list of suggestions filtered as you type.",
        &[("on-hover", action::TIP), ("flex-direction", "row"), ("align-items", "center")],
        vec![
            prop("focus-host", Kind::Bool, true, "The widget has :focus and :focus-visible while its field is typed in (its `combo-input` part matches no :focus rule)."),
            s("value", "The value: the chosen option's value, or the typed text."),
            s("placeholder", "Shown while the field is empty."),
            prop("filter", Kind::String, "contains", "Which options a text suggests: 'contains' or 'prefix' (they start with it). Case is ignored."),
            prop("restrict", Kind::Bool, false, "Only the options are values; other text goes back to the last value."),
            s("on-change", "Action name sent when the value changes."),
            s("on-input", "Action name sent with the event 'input' when the typed text changes (for suggestions the app looks up)."),
            s("tooltip", "Text shown after the pointer rests on the node."),
            s("tooltip-key", "Language key of the tooltip."),
        ].into_iter().chain(crate::tree::rules("Form validation: the value must not be empty.")).collect())?;
    add_type(ctx, "combo-input", "input", "The text field of a combo-box. Made by the widget.",
        &[("on-change", action::COMBO_INPUT), ("role", "combobox"), ("expanded", "false"), ("flex-grow", "1"), ("cursor", "text")], vec![])?;
    add_type(ctx, "combo-arrow", "svg", "The arrow of a combo-box: a click opens the list. Made by the widget.",
        &[("on-click", action::COMBO_ARROW), ("focusable", "false"), ("cursor", "pointer"), ("role", "none")], vec![])?;
    Ok(())
}

/// Type ids and property atoms of the combo-box.
#[derive(Clone, Copy)]
pub(crate) struct ComboNames {
    pub combo: TypeId,
    pub input: TypeId,
    filter: Atom,
    restrict: Atom,
    on_input: Atom,
}

impl ComboNames {
    pub(crate) fn new(ui: &Ui) -> Result<ComboNames, Error> {
        let a = |name| ui.context().intern(name);
        Ok(ComboNames { combo: type_id(ui, "combo-box")?, input: type_id(ui, "combo-input")?, filter: a("filter"), restrict: a("restrict"), on_input: a("on-input") })
    }
}

/// The value of a combo-box.
pub fn value(ui: &Ui, combo: NodeId) -> String {
    string(ui, combo, ui.context().intern("value"))
}

/// The text in the field now (what is typed, before it is kept).
pub fn text(ui: &Ui, combo: NodeId) -> String {
    children(ui, combo).first().map_or_else(String::new, |&i| string(ui, i, atoms::TEXT))
}

/// Set the value and show it. Sends no action.
pub fn set_value(ui: &mut Ui, combo: NodeId, value: &str) -> Result<(), Error> {
    ui.set(combo, "value", value)?;
    let n = Names::new(ui)?;
    sync(ui, &n, combo)
}

/// True if `text` suggests an option with this text: it contains `query`,
/// or starts with it (`prefix`). Both lowercase.
pub fn matches(option: &str, query: &str, prefix: bool) -> bool {
    if prefix { option.starts_with(query) } else { option.contains(query) }
}

/// The text shown for a value: the text of the option with that value, or the value.
fn shown(ui: &Ui, n: &Names, combo: NodeId, value: &str) -> String {
    options_of(ui, combo, n.option).into_iter().find(|&o| option_value(ui, o) == value).map_or_else(|| value.to_string(), |o| string(ui, o, atoms::TEXT))
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, combo: NodeId) -> Result<(), Error> {
    if !parts::built(ui, combo, n.combo.input) {
        parts::add(ui, combo, 0, "combo-input", "")?;
        let arrow = parts::add(ui, combo, 1, "combo-arrow", "")?;
        ui.set(arrow, atoms::SRC, "rf-down")?;
    }
    let input = parts::part(ui, combo, 0)?;
    crate::tree::copy_props(ui, combo, input, &[(n.placeholder, atoms::PLACEHOLDER)])?;
    // the typed text stays while the user types
    if ui.editing() != Some(input) {
        let v = string(ui, combo, n.value);
        let t = shown(ui, n, combo, &v);
        if string(ui, input, atoms::TEXT) != t {
            ui.set(input, atoms::TEXT, t)?;
        }
    }
    Ok(())
}

impl Widgets {
    /// Replace the options of a combo-box with (value, text) pairs, and
    /// show them in its open list. For suggestions the app looks up when
    /// it gets `on-input`.
    pub fn set_combo_options(&mut self, ui: &mut Ui, combo: NodeId, options: &[(&str, &str)]) -> Result<(), Error> {
        for o in options_of(ui, combo, self.n.option) {
            ui.destroy(o)?;
        }
        for &(v, t) in options {
            let o = ui.add(Some(combo), "option", "")?;
            ui.set(o, self.n.value, v)?;
            ui.set(o, atoms::TEXT, t)?;
        }
        // show them while the list is open or the user types
        let typing = ui.editing().is_some() && ui.editing() == children(ui, combo).first().copied();
        if self.combo_open(combo) || typing {
            self.combo_suggest(ui, combo, true)?;
        }
        Ok(())
    }

    fn combo_open(&self, combo: NodeId) -> bool {
        self.popup.as_ref().is_some_and(|p| p.owner == combo)
    }

    /// The options the text suggests.
    fn suggestions(&self, ui: &Ui, combo: NodeId) -> Vec<NodeId> {
        let query = text(ui, combo).to_lowercase();
        let prefix = string(ui, combo, self.n.combo.filter) == "prefix";
        options_of(ui, combo, self.n.option)
            .into_iter()
            .filter(|&o| ui.get(o, atoms::DISABLED) != Ok(Value::Bool(true)) && matches(&string(ui, o, atoms::TEXT).to_lowercase(), &query, prefix))
            .collect()
    }

    /// Show the suggestions for the text: open, refill or close the list.
    /// `filtered` false: every option (the arrow, or Down before typing).
    fn combo_suggest(&mut self, ui: &mut Ui, combo: NodeId, filtered: bool) -> Result<(), Error> {
        let sources = if filtered { self.suggestions(ui, combo) } else { options_of(ui, combo, self.n.option) };
        let input = parts::part(ui, combo, 0)?;
        if sources.is_empty() {
            if self.combo_open(combo) {
                self.close_popup(ui);
            }
            return ui.set(input, atoms::EXPANDED, "false");
        }
        // the option of the value is marked
        let v = string(ui, combo, self.n.value);
        let current = sources.iter().position(|&o| option_value(ui, o) == v);
        let spec = ListSpec { sources: &sources, class: "select-popup combo-popup ui-font", role: "listbox", item_role: "option", current, keep_focus: true };
        match self.popup.take() {
            Some(mut p) if p.owner == combo => {
                if let PopupBody::List(list) = &mut p.body {
                    self.fill_list(ui, p.node, list, &spec)?;
                }
                self.popup = Some(p);
            }
            other => {
                self.popup = other;
                let anchor = Anchor::Below(screen_rect(ui, combo).ok_or(Error::InvalidHandle { node: combo })?);
                self.open_list(ui, combo, anchor, spec)?;
            }
        }
        // with restrict, the first suggestion is what Enter takes
        if flag(ui, combo, self.n.combo.restrict)
            && let Some(Popup { body: PopupBody::List(list), .. }) = &mut self.popup
            && list.highlight.is_none()
        {
            list.set_highlight(ui, Some(0))?;
        }
        self.field = Some(combo);
        ui.set(input, atoms::EXPANDED, "true")
    }

    /// The text changed (the input's on-change).
    pub(crate) fn combo_typed(&mut self, ui: &mut Ui, input: NodeId) -> Result<(), Error> {
        let Some(combo) = parent(ui, input).filter(|&c| is(ui, c, self.n.combo.combo)) else { return Ok(()) };
        self.combo_suggest(ui, combo, true)?;
        self.field = Some(combo);
        self.emit(ui, combo, self.n.combo.on_input, "input");
        Ok(())
    }

    /// A click on the arrow: show every option, or close the list.
    pub(crate) fn combo_arrow(&mut self, ui: &mut Ui, arrow: NodeId) -> Result<(), Error> {
        let Some(combo) = parent(ui, arrow) else { return Ok(()) };
        let input = parts::part(ui, combo, 0)?;
        if ui.editing() != Some(input) {
            ui.focus(Some(input));
        }
        self.combo_suggest(ui, combo, false)
    }

    /// A row of the list was chosen (click, Enter).
    pub(crate) fn combo_choose(&mut self, ui: &mut Ui, combo: NodeId, option: NodeId) -> Result<(), Error> {
        let input = parts::part(ui, combo, 0)?;
        ui.set(input, atoms::TEXT, string(ui, option, atoms::TEXT))?;
        if ui.editing() == Some(input) {
            ui.start_edit(input); // the caret after the new text
        }
        ui.set(input, atoms::EXPANDED, "false")?;
        ui.set(input, atoms::ACTIVE_DESCENDANT, Value::Null)?;
        let v = option_value(ui, option);
        self.set_combo(ui, combo, &v)
    }

    /// Set the value from the user: show it, send `on-change` if it changed.
    fn set_combo(&mut self, ui: &mut Ui, combo: NodeId, v: &str) -> Result<(), Error> {
        let changed = value(ui, combo) != v;
        if changed {
            ui.set(combo, self.n.value, v)?;
        }
        if ui.editing() != parts::part(ui, combo, 0).ok() {
            sync(ui, &self.n, combo)?;
        }
        if changed {
            self.emit_change(ui, combo);
        }
        Ok(())
    }

    /// Keep the typed text: an option with that text (any case) gives its
    /// value; other text is the value, or goes back with `restrict`.
    fn combo_commit(&mut self, ui: &mut Ui, combo: NodeId) -> Result<(), Error> {
        if self.combo_open(combo) {
            self.close_popup(ui);
        }
        let input = parts::part(ui, combo, 0)?;
        ui.set(input, atoms::EXPANDED, "false")?;
        ui.set(input, atoms::ACTIVE_DESCENDANT, Value::Null)?;
        let typed = text(ui, combo);
        let low = typed.to_lowercase();
        let hit = options_of(ui, combo, self.n.option).into_iter().find(|&o| string(ui, o, atoms::TEXT).to_lowercase() == low);
        match hit {
            Some(o) => {
                let v = option_value(ui, o);
                ui.set(input, atoms::TEXT, string(ui, o, atoms::TEXT))?;
                self.set_combo(ui, combo, &v)
            }
            None if flag(ui, combo, self.n.combo.restrict) && !typed.is_empty() => sync_shown(ui, &self.n, combo),
            None => self.set_combo(ui, combo, &typed),
        }
    }

    /// Keys while the combo-box's field is typed in. Returns true if used.
    pub(crate) fn combo_key(&mut self, ui: &mut Ui, input: NodeId, key: &Key) -> bool {
        let Some(combo) = parent(ui, input) else { return false };
        let open = self.combo_open(combo);
        let highlighted = match &self.popup {
            Some(Popup { body: PopupBody::List(list), .. }) if open => list.highlighted(),
            _ => None,
        };
        let r = match key {
            Key::Down | Key::Up if !open => {
                // before typing, every option; after, the suggestions
                let typed = text(ui, combo) != shown(ui, &self.n, combo, &value(ui, combo));
                self.combo_suggest(ui, combo, typed).map(|_| {
                    self.popup_key(ui, key, renderfi::Modifiers::default());
                })
            }
            Key::Down | Key::Up | Key::Home | Key::End if open => {
                self.popup_key(ui, key, renderfi::Modifiers::default());
                Ok(())
            }
            Key::Enter => match highlighted {
                Some(o) => {
                    self.close_popup(ui);
                    self.combo_choose(ui, combo, o)
                }
                None => self.combo_commit(ui, combo),
            },
            Key::Escape if open => {
                self.close_popup(ui);
                ui.set(input, atoms::EXPANDED, "false")
            }
            Key::Escape => sync_shown(ui, &self.n, combo).map(|_| ui.start_edit(input)),
            Key::Tab => {
                // complete to the highlighted or first suggestion
                let first = match &self.popup {
                    Some(Popup { body: PopupBody::List(list), .. }) if open => highlighted.or(list.rows.first().map(|r| r.1)),
                    _ => None,
                };
                match first.filter(|&o| string(ui, o, atoms::TEXT) != text(ui, combo)) {
                    Some(o) => {
                        self.close_popup(ui);
                        self.combo_choose(ui, combo, o)
                    }
                    None => {
                        let r = self.combo_commit(ui, combo);
                        debug_assert!(r.is_ok(), "combo commit: {r:?}");
                        return false; // Tab moves the focus on
                    }
                }
            }
            _ => return false,
        };
        debug_assert!(r.is_ok(), "combo key: {r:?}");
        true
    }

    /// The field lost the focus: keep the text.
    pub(crate) fn combo_left(&mut self, ui: &mut Ui, combo: NodeId) -> Result<(), Error> {
        self.combo_commit(ui, combo)
    }
}

/// Show the value's text in the field (after the typed text was dropped).
fn sync_shown(ui: &mut Ui, n: &Names, combo: NodeId) -> Result<(), Error> {
    let input = parts::part(ui, combo, 0)?;
    let t = shown(ui, n, combo, &string(ui, combo, n.value));
    ui.set(input, atoms::TEXT, t)
}

#[cfg(test)]
mod tests {
    use super::matches;

    #[test]
    fn filters() {
        assert!(matches("noto sans", "sans", false));
        assert!(!matches("noto sans", "sans", true));
        assert!(matches("noto sans", "noto", true));
        assert!(matches("anything", "", true));
    }
}
