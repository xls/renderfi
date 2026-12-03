//! `time-picker`: a time of day in fields for hours, minutes, optional
//! seconds and, on a 12-hour clock, AM/PM.
//!
//! ```text
//! <time-picker id="alarm" value="07:30" hour12 on-change="alarm"/>
//! ```
//!
//! The value is an ISO 8601 time with 24 hours (`HH:MM`, or `HH:MM:SS`
//! with `seconds`), or empty. Click a field or Tab to it; Up/Down change
//! it (going round), digits type it (two digits, or one that cannot start
//! two, move to the next field), Left/Right go to the field before or
//! after, and on the AM/PM field A and P choose. Every change sends
//! `on-change`. AM and PM come from the language keys `locale.am` and
//! `locale.pm` (see `renderfi::locale`).
//!
//! Parts: `time-segment`s (classes `hour`, `minute`, `second`, `ampm`)
//! with `time-separator`s between them.

use super::date::Time;
use super::{Names, Widgets, action};
use crate::tree::{add_type, children, flag, is, prop, string, type_id};
use renderfi::{Atom, Context, Error, Key, Kind, NodeId, TypeId, Ui, Value, atoms};

/// Seconds between two typed digits that make one number.
const TYPE_TIME: f64 = 1.0;

pub(crate) fn register(ctx: &mut Context) -> Result<(), Error> {
    let s = |name: &str, doc: &str| prop(name, Kind::String, "", doc);
    add_type(ctx, "time-picker", "box", "A time of day (ISO 8601, HH:MM or HH:MM:SS) in fields for hours, minutes, seconds and AM/PM.",
        &[("on-key", action::KEY), ("on-hover", action::TIP), ("focusable", "false"), ("role", "group"), ("flex-direction", "row"), ("align-items", "center")],
        vec![
            prop("focus-host", Kind::Bool, true, "The widget has :focus and :focus-visible while one of its segments has the focus (the focused `time-segment` has the class `focused`, and matches no :focus rule)."),
            s("value", "The time, as HH:MM (or HH:MM:SS with seconds), 24 hours, or empty."),
            prop("seconds", Kind::Bool, false, "Show and keep seconds."),
            prop("hour12", Kind::Bool, false, "A 12-hour clock with an AM/PM field (the value stays 24 hours)."),
            s("on-change", "Action name sent when the time changes."),
            s("tooltip", "Text shown after the pointer rests on the node."),
            s("tooltip-key", "Language key of the tooltip."),
        ].into_iter().chain(crate::tree::rules("Form validation: a time must be set.")).collect())?;
    add_type(ctx, "time-segment", "text", "One field of a time-picker (hour, minute, second or AM/PM). Made by the widget.",
        &[("focusable", "true"), ("role", "spinbutton"), ("text-align", "center"), ("white-space", "nowrap")], vec![])?;
    add_type(ctx, "time-separator", "text", "The ':' between the fields of a time-picker. Made by the widget.", &[("pointer-events", "none"), ("role", "none")], vec![])?;
    Ok(())
}

/// Type ids and property atoms of the time-picker.
#[derive(Clone, Copy)]
pub(crate) struct TimeNames {
    pub picker: TypeId,
    pub(crate) segment: TypeId,
    seconds: Atom,
    hour12: Atom,
}

impl TimeNames {
    pub(crate) fn new(ui: &Ui) -> Result<TimeNames, Error> {
        let a = |name| ui.context().intern(name);
        Ok(TimeNames { picker: type_id(ui, "time-picker")?, segment: type_id(ui, "time-segment")?, seconds: a("seconds"), hour12: a("hour12") })
    }
}

/// The fields of a time-picker.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    Hour,
    Minute,
    Second,
    AmPm,
}

impl Field {
    fn class(self) -> &'static str {
        match self {
            Field::Hour => "hour",
            Field::Minute => "minute",
            Field::Second => "second",
            Field::AmPm => "ampm",
        }
    }
}

/// The fields a picker shows, in order.
fn fields(ui: &Ui, t: &TimeNames, picker: NodeId) -> Vec<Field> {
    let mut f = vec![Field::Hour, Field::Minute];
    if flag(ui, picker, t.seconds) {
        f.push(Field::Second);
    }
    if flag(ui, picker, t.hour12) {
        f.push(Field::AmPm);
    }
    f
}

/// The time of a time-picker, if it has a valid one.
pub fn value(ui: &Ui, picker: NodeId) -> Option<Time> {
    Time::parse(&string(ui, picker, ui.context().intern("value")))
}

/// Set the time (None clears it) and show it. Sends no action.
pub fn set_value(ui: &mut Ui, picker: NodeId, time: Option<Time>) -> Result<(), Error> {
    let n = Names::new(ui)?;
    let secs = flag(ui, picker, n.time.seconds);
    ui.set(picker, "value", time.map_or_else(String::new, |t| t.format(secs)))?;
    sync(ui, &n, picker)
}

/// The segment nodes, one per field (the separators skipped).
fn segments(ui: &Ui, t: &TimeNames, picker: NodeId) -> Vec<NodeId> {
    children(ui, picker).iter().copied().filter(|&c| is(ui, c, t.segment)).collect()
}

pub(crate) fn sync(ui: &mut Ui, n: &Names, picker: NodeId) -> Result<(), Error> {
    let t = &n.time;
    let want = fields(ui, t, picker);
    let mut segs = segments(ui, t, picker);
    if segs.len() != want.len() {
        // build (or rebuild after seconds or hour12 changed)
        for c in children(ui, picker).to_vec() {
            ui.destroy(c)?;
        }
        segs.clear();
        for (i, f) in want.iter().enumerate() {
            if i > 0 {
                let sep = ui.add(Some(picker), "time-separator", "")?;
                ui.set(sep, atoms::TEXT, if *f == Field::AmPm { " " } else { ":" })?;
            }
            let s = ui.add(Some(picker), "time-segment", "")?;
            ui.set(s, atoms::CLASS, f.class())?;
            ui.set(s, atoms::LABEL, f.class())?;
            segs.push(s);
        }
        crate::tree::adopt_parts(ui, picker, picker, &|_, _| false)?; // `time-picker::part(segment)`, `part(hour)`...
    }
    let time = value(ui, picker);
    for (&s, f) in segs.iter().zip(&want) {
        let text = match (time, f) {
            (None, _) => "--".to_string(),
            (Some(v), Field::Hour) if flag(ui, picker, t.hour12) => format!("{:02}", v.hour12().0),
            (Some(v), Field::Hour) => format!("{:02}", v.hour),
            (Some(v), Field::Minute) => format!("{:02}", v.minute),
            (Some(v), Field::Second) => format!("{:02}", v.second),
            // the widgets sync again when the language changes
            (Some(v), Field::AmPm) => ui.locale().am_pm(v.hour12().1).to_string(),
        };
        ui.set(s, atoms::TEXT_KEY, Value::Null)?;
        ui.set(s, atoms::VALUE_TEXT, text.as_str())?;
        ui.set(s, atoms::TEXT, text)?;
    }
    Ok(())
}

impl Widgets {
    /// Keys on a focused field of a time-picker. Returns true if used.
    pub(crate) fn time_key(&mut self, ui: &mut Ui, picker: NodeId, key: &Key) -> Result<bool, Error> {
        let t = self.n.time;
        let segs = segments(ui, &t, picker);
        let want = fields(ui, &t, picker);
        let Some(i) = ui.focused().and_then(|f| segs.iter().position(|&s| s == f)) else { return Ok(false) };
        let field = want[i];
        let cur = value(ui, picker).unwrap_or_default();
        let (h, m, s) = (cur.hour, cur.minute, cur.second);
        let wrap = |v: u32, d: i32, n: u32| (v as i32 + d).rem_euclid(n as i32) as u32;
        let next = match key {
            Key::Left | Key::Right => {
                let j = if *key == Key::Left { i.checked_sub(1) } else { Some(i + 1).filter(|&j| j < segs.len()) };
                if let Some(j) = j {
                    ui.focus(Some(segs[j]));
                }
                self.time_typed = None;
                return Ok(true);
            }
            Key::Up | Key::Down => {
                let d = if *key == Key::Up { 1 } else { -1 };
                self.time_typed = None;
                match field {
                    Field::Hour => Time { hour: wrap(h, d, 24), ..cur },
                    Field::Minute => Time { minute: wrap(m, d, 60), ..cur },
                    Field::Second => Time { second: wrap(s, d, 60), ..cur },
                    Field::AmPm => Time { hour: (h + 12) % 24, ..cur },
                }
            }
            Key::Char(c) if field == Field::AmPm && matches!(c.to_ascii_lowercase(), 'a' | 'p') => {
                let pm = c.eq_ignore_ascii_case(&'p');
                Time { hour: h % 12 + if pm { 12 } else { 0 }, ..cur }
            }
            Key::Char(c) if c.is_ascii_digit() && field != Field::AmPm => {
                let digit = c.to_digit(10).unwrap_or(0);
                let now = ui.now();
                let hour12 = flag(ui, picker, t.hour12);
                // (largest value, first digit that can start two digits)
                let (max, two) = match field {
                    Field::Hour if hour12 => (12, 1),
                    Field::Hour => (23, 2),
                    _ => (59, 5),
                };
                let typed = self.time_typed.filter(|&(seg, _, at)| seg == segs[i] && now - at <= TYPE_TIME);
                let (v, done) = match typed {
                    Some((_, first, _)) => {
                        let v = first * 10 + digit;
                        (if v <= max { v } else { digit }, true)
                    }
                    None => (digit, digit > two),
                };
                self.time_typed = (!done).then_some((segs[i], digit, now));
                if done && i + 1 < segs.len() {
                    ui.focus(Some(segs[i + 1]));
                }
                match field {
                    Field::Hour if hour12 => {
                        // keep AM or PM; 12 is the first hour of the half
                        let v = if v == 0 { 12 } else { v.min(12) };
                        Time { hour: v % 12 + if h >= 12 { 12 } else { 0 }, ..cur }
                    }
                    Field::Hour => Time { hour: v.min(23), ..cur },
                    Field::Minute => Time { minute: v.min(59), ..cur },
                    _ => Time { second: v.min(59), ..cur },
                }
            }
            _ => return Ok(false),
        };
        self.set_time(ui, picker, next)?;
        Ok(true)
    }

    /// Set the time from the user: show it, send `on-change` if it changed.
    fn set_time(&mut self, ui: &mut Ui, picker: NodeId, time: Time) -> Result<(), Error> {
        let secs = flag(ui, picker, self.n.time.seconds);
        let time = if secs { time } else { Time { second: 0, ..time } };
        let v = time.format(secs);
        if string(ui, picker, self.n.value) == v {
            return Ok(());
        }
        ui.set(picker, self.n.value, v)?;
        sync(ui, &self.n, picker)?;
        self.emit_change(ui, picker);
        Ok(())
    }
}
