//! `date-picker`: a date field with a popup calendar.
//!
//! ```text
//! <date-picker id="due" value="2026-11-26" min="2026-01-01" on-change="due" style="width: 150"/>
//! ```
//!
//! The value is an ISO 8601 date (`YYYY-MM-DD`), or empty. Type a date in
//! the field (a whole date in range is the value at once; Enter or leaving
//! the field keeps what is typed; text that is not a date in range goes
//! back), or click the calendar button (or press Down) for
//! the calendar: a month grid that starts on `week-start`, with today,
//! the chosen day, and days outside `min` and `max` disabled.
//!
//! Keys in the calendar: arrows move a day or a week, Page Up / Page Down
//! a month (with Shift a year), Home / End to the start or end of the
//! week, Enter or Space choose, Escape closes. Month and day names come
//! from the language keys `locale.months-standalone` and `locale.days-min`
//! (rf-intl's CLDR names of the language), the same as `{d:date}`
//! placeholders use (see [`crate::LANGUAGES`]).
//!
//! Parts: `date-input` and `date-button`. The popup has the classes
//! `calendar-popup` and `ui-font` (it shows the skin's font, not the
//! page's, as a browser's calendar), with `.calendar-header` (`calendar-nav` buttons and a
//! `.calendar-title`), `.calendar-grid` (`.calendar-weekday`,
//! `.calendar-week` and `calendar-day` cells: classes `outside`, `today`,
//! `selected`, `cursor`) and a `calendar-today` button.

use super::date::{Date, Weekday};
use super::{Anchor, Names, Popup, PopupBody, Widgets, action, lang, own_ui, parts};
use crate::tree::{add_type, flag, number, parent, prop, screen_rect, string, type_id};
use renderfi::{Atom, Context, Error, Key, Kind, Modifiers, NodeId, TypeId, Ui, Value, atoms};

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "date-picker", "box", "A date field (ISO 8601, YYYY-MM-DD) with a popup calendar.",
        &[("on-hover", action::TIP), ("flex-direction", "row"), ("align-items", "center")],
        vec![
            prop("focus-host", Kind::Bool, true, "The widget has :focus and :focus-visible while its field is typed in (CSS rules of a page, such as `.text-input:focus`, match it; its `date-input` part matches no :focus rule)."),
            s("value", "The date, as YYYY-MM-DD, or empty."),
            s("min", "The first date that can be chosen (YYYY-MM-DD), or empty."),
            s("max", "The last date that can be chosen (YYYY-MM-DD), or empty."),
            prop("week-start", Kind::Int, 1, "The first day of a calendar week: 1 Monday ... 7 (or 0) Sunday."),
            prop("week-numbers", Kind::Bool, false, "Show ISO week numbers in the calendar."),
            s("today", "The date the calendar marks as today (YYYY-MM-DD). Empty: the system date (UTC)."),
            prop("placeholder", Kind::String, "YYYY-MM-DD", "Shown while the field is empty."),
            s("on-change", "Action name sent when the date changes."),
            s("tooltip", "Text shown after the pointer rests on the node."),
            s("tooltip-key", "Language key of the tooltip."),
        ].into_iter().chain(crate::tree::rules("Form validation: a date must be set. In a form, min and max are rules too: a date outside them (set by code) is wrong.")).collect())?;
    add_type(ctx, "date-input", "input", "The text field of a date-picker. Made by the widget.",
        &[("on-submit", action::DATE_INPUT), ("on-change", action::DATE_INPUT), ("flex-grow", "1"), ("cursor", "text")], vec![])?;
    add_type(ctx, "date-button", "svg", "The button of a date-picker that opens the calendar. Made by the widget.",
        &[("on-click", action::DATE_BUTTON), ("focusable", "false"), ("cursor", "pointer"), ("role", "button"), ("label", "Calendar"), ("label-key", "rf.calendar")], vec![])?;
    let cell = [("on-click", action::CALENDAR), ("focusable", "false"), ("cursor", "pointer"), ("text-align", "center")];
    add_type(ctx, "calendar-day", "text", "A day in the calendar of a date-picker. Made by the widget.", &cell, vec![])?;
    add_type(ctx, "calendar-nav", "svg", "The previous / next month buttons of the calendar. Made by the widget.",
        &[("on-click", action::CALENDAR), ("focusable", "false"), ("cursor", "pointer"), ("role", "button")], vec![])?;
    add_type(ctx, "calendar-today", "text", "The button of the calendar that chooses today. Made by the widget.", &cell, vec![])?;
    Ok(())
}

/// Type ids and property atoms of the date-picker.
#[derive(Clone, Copy)]
pub(crate) struct DateNames {
    pub picker: TypeId,
    pub input: TypeId,
    week_start: Atom,
    week_numbers: Atom,
    today: Atom,
}

impl DateNames {
    pub(crate) fn new(ui: &Ui) -> Result<DateNames, Error> {
        let a = |name| ui.context().intern(name);
        Ok(DateNames { picker: type_id(ui, "date-picker")?, input: type_id(ui, "date-input")?, week_start: a("week-start"), week_numbers: a("week-numbers"), today: a("today") })
    }
}

/// The date of a date-picker, if it has a valid one.
pub fn value(ui: &Ui, picker: NodeId) -> Option<Date> {
    Date::parse(&string(ui, picker, ui.context().intern("value")))
}

/// Set the date (None clears it) and show it. Sends no action.
pub fn set_value(ui: &mut Ui, picker: NodeId, date: Option<Date>) -> Result<(), Error> {
    ui.set(picker, "value", date.map_or_else(String::new, |d| d.to_string()))?;
    let n = Names::new(ui)?;
    sync(ui, &n, picker)
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, picker: NodeId) -> Result<(), Error> {
    if !parts::built(ui, picker, n.date.input) {
        parts::add(ui, picker, 0, "date-input", "")?;
        let b = parts::add(ui, picker, 1, "date-button", "")?;
        ui.set(b, atoms::SRC, "rf-calendar")?;
    }
    let input = parts::part(ui, picker, 0)?;
    crate::tree::copy_props(ui, picker, input, &[(n.placeholder, atoms::PLACEHOLDER)])?;
    // (while the field is typed in, a draft that is not a whole date
    // stays; a whole date gives way to a new value, from a bound signal)
    let typed = string(ui, input, atoms::TEXT);
    let draft = ui.editing() == Some(input) && Date::parse(&typed).is_none_or(|d| d.to_string() != typed.trim());
    let v = string(ui, picker, n.value);
    if !draft && typed != v {
        ui.set(input, atoms::TEXT, v)?;
    }
    Ok(())
}

/// An open calendar.
pub(crate) struct Calendar {
    /// The first day of the month shown.
    month: Date,
    /// The day the keys move (class `cursor`).
    cursor: Date,
    week_start: Weekday,
    min: Option<Date>,
    max: Option<Date>,
    value: Option<Date>,
    today: Date,
    title_month: NodeId,
    title_year: NodeId,
    prev: NodeId,
    next: NodeId,
    today_button: NodeId,
    /// The 42 day cells.
    days: Vec<NodeId>,
    /// The 6 week number cells (when shown).
    weeks: Vec<NodeId>,
}

impl Calendar {
    fn allowed(&self, d: Date) -> bool {
        self.min.is_none_or(|m| d >= m) && self.max.is_none_or(|m| d <= m)
    }

    fn clamp(&self, d: Date) -> Date {
        let d = self.min.map_or(d, |m| d.max(m));
        self.max.map_or(d, |m| d.min(m))
    }

    /// Show `month` and the cursor: day numbers, classes, titles.
    fn show(&mut self, ui: &mut Ui) -> Result<(), Error> {
        self.month = self.cursor.first_of_month();
        let grid = self.month.month_grid(self.week_start);
        for (i, (&cell, &d)) in self.days.iter().zip(grid.iter()).enumerate() {
            ui.set(cell, atoms::TEXT, d.day.to_string())?;
            ui.set_class(cell, "outside", d.month != self.month.month)?;
            ui.set_class(cell, "today", d == self.today)?;
            ui.set_class(cell, "selected", Some(d) == self.value)?;
            ui.set_class(cell, "cursor", d == self.cursor)?;
            ui.set(cell, atoms::SELECTED, if Some(d) == self.value { Value::Bool(true) } else { Value::Null })?;
            ui.set(cell, atoms::DISABLED, if self.allowed(d) { Value::Null } else { Value::Bool(true) })?;
            ui.set(cell, atoms::LABEL, d.to_string())?;
            if let Some(&w) = self.weeks.get(i / 7).filter(|_| i % 7 == 0) {
                // the week of the row's Thursday
                let thu = grid[i..i + 7].iter().find(|d| d.weekday() == Weekday::Thu).copied().unwrap_or(d);
                ui.set(w, atoms::TEXT, thu.iso_week().1.to_string())?;
            }
        }
        lang::set_date_text(ui, self.title_month, "LLLL", self.month)?;
        ui.set(self.title_year, atoms::TEXT, self.month.year.to_string())?;
        let first = self.month;
        let last = self.month.add_months(1).add_days(-1);
        ui.set(self.prev, atoms::DISABLED, if self.min.is_some_and(|m| m >= first) { Value::Bool(true) } else { Value::Null })?;
        ui.set(self.next, atoms::DISABLED, if self.max.is_some_and(|m| m <= last) { Value::Bool(true) } else { Value::Null })?;
        ui.set(self.today_button, atoms::DISABLED, if self.allowed(self.today) { Value::Null } else { Value::Bool(true) })
    }
}

impl Widgets {
    fn date_prop(&self, ui: &Ui, picker: NodeId, p: Atom) -> Option<Date> {
        Date::parse(&string(ui, picker, p))
    }

    /// Open the calendar under the picker, on the month of its date.
    pub(crate) fn open_calendar(&mut self, ui: &mut Ui, picker: NodeId) -> Result<(), Error> {
        let d = self.n.date;
        let anchor = Anchor::Below(screen_rect(ui, picker).ok_or(Error::InvalidHandle { node: picker })?);
        let popup = self.new_popup(ui, picker, "calendar-popup", "dialog", anchor)?;
        own_ui(ui, popup)?;
        ui.set(popup, atoms::LABEL, "Calendar")?;
        ui.set(popup, atoms::LABEL_KEY, "rf.calendar")?;
        let header = ui.add(Some(popup), "box", "flex-direction: row; align-items: center")?;
        ui.set(header, atoms::CLASS, "calendar-header")?;
        let prev = ui.add(Some(header), "calendar-nav", "")?;
        ui.set(prev, atoms::SRC, "rf-left")?;
        ui.set(prev, atoms::CLASS, "prev")?;
        let title = ui.add(Some(header), "box", "flex-direction: row; flex-grow: 1; justify-content: center")?;
        ui.set(title, atoms::CLASS, "calendar-title")?;
        let title_month = ui.add(Some(title), "text", "")?;
        let title_year = ui.add(Some(title), "text", "")?;
        let next = ui.add(Some(header), "calendar-nav", "")?;
        ui.set(next, atoms::SRC, "rf-right")?;
        ui.set(next, atoms::CLASS, "next")?;
        let week_numbers = flag(ui, picker, d.week_numbers);
        let grid = ui.add(Some(popup), "box", if week_numbers { "display: grid; grid-template-columns: repeat(8, auto)" } else { "display: grid; grid-template-columns: repeat(7, auto)" })?;
        ui.set(grid, atoms::CLASS, "calendar-grid")?;
        let week_start = Weekday::from_number(number(ui, picker, d.week_start) as u32);
        if week_numbers {
            let h = ui.add(Some(grid), "text", "")?;
            ui.set(h, atoms::CLASS, "calendar-weekday")?;
            lang::set_text(ui, h, "rf.week.short")?;
        }
        // the days of a week that starts on week_start: 2024-01-01 was a Monday
        let monday = Date::new(2024, 1, 1).ok_or(Error::InvalidArgument("date"))?;
        for i in 0..7 {
            let h = ui.add(Some(grid), "text", "")?;
            ui.set(h, atoms::CLASS, "calendar-weekday")?;
            lang::set_date_text(ui, h, "EEEEEE", monday.add_days(i64::from(week_start.number()) - 1 + i))?;
        }
        let (mut days, mut weeks) = (Vec::with_capacity(42), Vec::new());
        for i in 0..42 {
            if week_numbers && i % 7 == 0 {
                let w = ui.add(Some(grid), "text", "")?;
                ui.set(w, atoms::CLASS, "calendar-week")?;
                weeks.push(w);
            }
            days.push(ui.add(Some(grid), "calendar-day", "")?);
        }
        let today_button = ui.add(Some(popup), "calendar-today", "")?;
        lang::set_text(ui, today_button, "rf.today")?;
        let today = self.date_prop(ui, picker, d.today).unwrap_or_else(Date::today);
        let value = value(ui, picker);
        let mut cal = Calendar {
            month: today,
            cursor: value.unwrap_or(today),
            week_start,
            min: self.date_prop(ui, picker, self.n.min),
            max: self.date_prop(ui, picker, self.n.max),
            value,
            today,
            title_month,
            title_year,
            prev,
            next,
            today_button,
            days,
            weeks,
        };
        cal.cursor = cal.clamp(cal.cursor);
        cal.show(ui)?;
        self.show_popup(ui, popup, picker, anchor, PopupBody::Calendar(cal));
        // the focus goes back to the field, not to the picker around it
        let input = parts::part(ui, picker, 0)?;
        if let Some(p) = &mut self.popup {
            p.back = Some(input);
        }
        Ok(())
    }

    /// A click on a day, a month button or the today button.
    pub(crate) fn calendar_click(&mut self, ui: &mut Ui, node: NodeId) -> Result<(), Error> {
        let Some(Popup { body: PopupBody::Calendar(cal), .. }) = &mut self.popup else { return Ok(()) };
        if let Some(i) = cal.days.iter().position(|&c| c == node) {
            let d = cal.month.month_grid(cal.week_start)[i];
            return if cal.allowed(d) { self.calendar_choose(ui, d) } else { Ok(()) };
        }
        if node == cal.today_button {
            let t = cal.today;
            return self.calendar_choose(ui, t);
        }
        let months = if node == cal.prev { -1 } else if node == cal.next { 1 } else { return Ok(()) };
        cal.cursor = cal.clamp(cal.cursor.add_months(months));
        cal.show(ui)
    }

    /// Keys in the open calendar. Returns true if used.
    pub(crate) fn calendar_key(&mut self, ui: &mut Ui, key: &Key, mods: Modifiers) -> bool {
        let Some(Popup { body: PopupBody::Calendar(cal), .. }) = &mut self.popup else { return false };
        let c = cal.cursor;
        let back = (c.weekday().number() + 7 - cal.week_start.number()) % 7;
        let to = match key {
            Key::Left => c.add_days(-1),
            Key::Right => c.add_days(1),
            Key::Up => c.add_days(-7),
            Key::Down => c.add_days(7),
            Key::PageUp => c.add_months(if mods.shift { -12 } else { -1 }),
            Key::PageDown => c.add_months(if mods.shift { 12 } else { 1 }),
            Key::Home => c.add_days(-(back as i64)),
            Key::End => c.add_days(6 - back as i64),
            Key::Enter | Key::Char(' ') => {
                let r = if cal.allowed(c) { self.calendar_choose(ui, c) } else { Ok(()) };
                debug_assert!(r.is_ok(), "calendar choose: {r:?}");
                return true;
            }
            _ => return false,
        };
        cal.cursor = cal.clamp(to);
        let r = cal.show(ui);
        debug_assert!(r.is_ok(), "calendar: {r:?}");
        true
    }

    /// The day under the cursor of the open calendar (for tests and tools).
    pub fn calendar_cursor(&self) -> Option<Date> {
        match &self.popup {
            Some(Popup { body: PopupBody::Calendar(cal), .. }) => Some(cal.cursor),
            _ => None,
        }
    }

    /// Choose `d`: close the calendar and set the date.
    fn calendar_choose(&mut self, ui: &mut Ui, d: Date) -> Result<(), Error> {
        let Some(p) = &self.popup else { return Ok(()) };
        let picker = p.owner;
        self.close_popup(ui);
        self.set_date(ui, picker, Some(d))
    }

    /// Set the date from the user: show it, send `on-change` if it changed.
    fn set_date(&mut self, ui: &mut Ui, picker: NodeId, d: Option<Date>) -> Result<(), Error> {
        let v = d.map_or_else(String::new, |d| d.to_string());
        let changed = string(ui, picker, self.n.value) != v;
        ui.set(picker, self.n.value, v.as_str())?;
        let input = parts::part(ui, picker, 0)?;
        ui.set(input, atoms::TEXT, v.as_str())?;
        if ui.editing() == Some(input) {
            ui.start_edit(input);
        }
        if changed {
            self.emit_change(ui, picker);
        }
        Ok(())
    }

    /// Keep the typed date (Enter, or the field lost the focus). Text that
    /// is not a date in range goes back; empty text clears the date.
    pub(crate) fn date_commit(&mut self, ui: &mut Ui, picker: NodeId) -> Result<(), Error> {
        let input = parts::part(ui, picker, 0)?;
        let typed = string(ui, input, atoms::TEXT);
        let (min, max) = (self.date_prop(ui, picker, self.n.min), self.date_prop(ui, picker, self.n.max));
        let ok = |d: Date| min.is_none_or(|m| d >= m) && max.is_none_or(|m| d <= m);
        match Date::parse(&typed) {
            Some(d) if ok(d) => self.set_date(ui, picker, Some(d)),
            None if typed.trim().is_empty() => self.set_date(ui, picker, None),
            _ => {
                let v = string(ui, picker, self.n.value);
                ui.set(input, atoms::TEXT, v)
            }
        }
    }

    /// Typing in the field ("change") or Enter ("submit": keep it now).
    /// While typing, a whole date in range (`YYYY-MM-DD`) is the value at
    /// once, as in a browser's date input, and the field keeps what is
    /// typed; other text is kept or put back when the field loses the focus.
    pub(crate) fn date_typed(&mut self, ui: &mut Ui, input: NodeId, submit: bool) -> Result<(), Error> {
        let Some(picker) = parent(ui, input) else { return Ok(()) };
        self.field = Some(picker);
        if submit {
            return self.date_commit(ui, picker);
        }
        let typed = string(ui, input, atoms::TEXT);
        let (min, max) = (self.date_prop(ui, picker, self.n.min), self.date_prop(ui, picker, self.n.max));
        let whole = Date::parse(&typed).filter(|d| d.to_string() == typed.trim() && min.is_none_or(|m| *d >= m) && max.is_none_or(|m| *d <= m));
        if let Some(d) = whole
            && string(ui, picker, self.n.value) != d.to_string()
        {
            ui.set(picker, self.n.value, d.to_string())?;
            self.emit_change(ui, picker);
        }
        Ok(())
    }

    /// Keys while the field is typed in: Down opens the calendar.
    pub(crate) fn date_key(&mut self, ui: &mut Ui, input: NodeId, key: &Key) -> bool {
        let Some(picker) = parent(ui, input) else { return false };
        self.field = Some(picker);
        if *key != Key::Down {
            return false;
        }
        let r = self.date_commit(ui, picker).and_then(|_| self.open_calendar(ui, picker));
        debug_assert!(r.is_ok(), "date key: {r:?}");
        true
    }

    /// A click on the calendar button.
    pub(crate) fn date_button(&mut self, ui: &mut Ui, button: NodeId) -> Result<(), Error> {
        match parent(ui, button) {
            Some(picker) => self.open_calendar(ui, picker),
            None => Ok(()),
        }
    }
}
