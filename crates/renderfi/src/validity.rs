//! The rules of a form field, as HTML has them: `required`, `min-length`,
//! `max-length`, `pattern` (see [`crate::pattern`]), `min`, `max` and
//! `step` (numbers, or dates in the ISO form). [`Ui::field_rule`] finds the
//! first rule a value breaks. The HTML preset uses it for the `validity`
//! of a page's fields (`:valid`, `:invalid`, `:user-invalid`, see
//! html_validity.rs); rf-app-kit's forms use it and add their messages.

use crate::locale::Date;
use crate::pattern::Pattern;
use crate::{NodeId, Ui, Value};
use rf_util::FastMap;

/// A rule a field's value breaks (see [`Ui::field_rule`]).
#[derive(Clone, Debug, PartialEq)]
pub enum FieldRule {
    /// The field is `required` and empty (a checkbox: not checked).
    Required,
    /// Shorter than `min-length` (the number).
    MinLength(usize),
    /// Longer than `max-length` (the number).
    MaxLength(usize),
    /// The whole text does not match `pattern`.
    Pattern,
    /// `min`, `max` or `step` ask for a number, and the text is none.
    Number,
    /// Smaller than `min`.
    Min(f64),
    /// Larger than `max`.
    Max(f64),
    /// Not `min` (or 0) plus a whole number of `step`s.
    Step(f64),
    /// `min` or `max` is a date, and the value is none.
    Date,
    /// Before the date `min`.
    DateMin(Date),
    /// After the date `max`.
    DateMax(Date),
}

/// Compiled `pattern`s, by their text (a pattern that does not compile:
/// why).
#[derive(Default)]
pub struct Patterns(FastMap<String, Result<Pattern, String>>);

/// What [`Ui::field_rule`] checks.
#[derive(Clone, Copy, Debug)]
pub struct RuleInfo {
    /// Check `min-length` and `max-length`. HTML checks them only after
    /// the user changed the text (a page may set a longer text itself).
    pub lengths: bool,
    /// Check `min`, `max` and `step`. HTML checks them only for numbers
    /// and dates (`type="number"`, `"date"` ...), not for a text field.
    pub ranges: bool,
}

impl Default for RuleInfo {
    fn default() -> Self {
        RuleInfo { lengths: true, ranges: true }
    }
}

impl Ui {
    /// The first rule of field `node` that `value` breaks, or None. An
    /// empty field breaks only `required`. A pattern that does not compile
    /// is left out; why is pushed to `warnings`.
    pub fn field_rule(&self, node: NodeId, value: &Value, info: RuleInfo, patterns: &mut Patterns, warnings: &mut Vec<String>) -> Option<FieldRule> {
        let ctx = &self.ctx;
        let get = |name: &str| ctx.lookup_atom(name).and_then(|a| ctx.get_set(node, a)).cloned();
        let empty = match value {
            Value::String(s) => s.is_empty(),
            Value::Bool(b) => !b,
            Value::Null => true,
            _ => false,
        };
        if empty {
            return matches!(get("required"), Some(Value::Bool(true))).then_some(FieldRule::Required);
        }
        if let Value::String(text) = value {
            let len = text.chars().count();
            let int = |name| match get(name) {
                Some(Value::Int(n)) if n > 0 => Some(n as usize),
                _ => None,
            };
            if info.lengths {
                if let Some(min) = int("min-length").filter(|&m| len < m) {
                    return Some(FieldRule::MinLength(min));
                }
                if let Some(max) = int("max-length").filter(|&m| len > m) {
                    return Some(FieldRule::MaxLength(max));
                }
            }
            if let Some(Value::String(p)) = get("pattern").filter(|p| p.as_str().is_some_and(|s| !s.is_empty())) {
                let compiled = patterns.0.entry(p.to_string()).or_insert_with(|| Pattern::new(&p).map_err(|e| e.to_string()));
                match compiled {
                    Ok(pat) if !pat.matches(text) => return Some(FieldRule::Pattern),
                    Ok(_) => {}
                    Err(e) => warnings.push(e.clone()),
                }
            }
        }
        if !info.ranges {
            return None;
        }
        // min and max as dates (a date-picker, or an input for dates)
        let date = |v: &Option<Value>| v.as_ref().and_then(Value::as_str).and_then(Date::parse);
        let (dmin, dmax) = (date(&get("min")), date(&get("max")));
        if dmin.is_some() || dmax.is_some() {
            let Some(d) = value.as_str().and_then(Date::parse) else { return Some(FieldRule::Date) };
            if let Some(m) = dmin.filter(|&m| d < m) {
                return Some(FieldRule::DateMin(m));
            }
            return dmax.filter(|&m| d > m).map(FieldRule::DateMax);
        }
        // min and max: numbers given as text (input) or numbers (number-field)
        let bound = |name| match get(name) {
            Some(Value::String(s)) if !s.trim().is_empty() => s.trim().parse::<f64>().ok(),
            Some(Value::Float(v)) => Some(v),
            Some(Value::Int(v)) => Some(v as f64),
            _ => None,
        };
        let (min, max) = (bound("min"), bound("max"));
        // (`step` of a text field: "any" or empty is no step)
        let step = match get("step") {
            Some(Value::String(s)) => s.trim().parse::<f64>().ok().filter(|&s| s > 0.0),
            _ => None,
        };
        if min.is_none() && max.is_none() && step.is_none() {
            return None;
        }
        let number = match value {
            Value::String(s) => self.locale().parse_number(s).or_else(|| s.trim().parse::<f64>().ok()),
            Value::Float(v) => Some(*v),
            Value::Int(v) => Some(*v as f64),
            _ => None,
        };
        let Some(number) = number else { return Some(FieldRule::Number) };
        if let Some(min) = min.filter(|&m| number < m) {
            return Some(FieldRule::Min(min));
        }
        if let Some(max) = max.filter(|&m| number > m) {
            return Some(FieldRule::Max(max));
        }
        // a whole number of steps from min (or 0)
        let step = step?;
        let k = (number - min.unwrap_or(0.0)) / step;
        ((k - k.round()).abs() > 1e-9 * k.abs().max(1.0)).then_some(FieldRule::Step(step))
    }
}
