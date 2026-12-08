//! JSON data as signals that markup reads.
//!
//! - An object is a path per field: `{"name": "Ann"}` at `user.data` is
//!   `user.data.name`.
//! - An array is a list signal for `<repeat each={...}>`. Each item is a
//!   row: its key is the item's key field (`id` by default; else its
//!   place), its fields are the item's fields. A nested object is fields
//!   with dots (`item.author.name`), an array in an item is its length
//!   (`item.tags.length`), a plain value item is the field `value`.
//! - A plain value is one signal.
//!
//! A write compares with what was written before: a field that went away
//! is cleared, and equal values cost a compare.

use renderfi::{Row, Ui, Value};
use rf_util::Json;
use std::collections::{HashMap, HashSet};

/// The signal value of a plain JSON value.
pub fn value_of(j: &Json) -> Value {
    match j {
        Json::Null => Value::Null,
        Json::Bool(b) => Value::Bool(*b),
        Json::Int(i) => Value::Int(*i),
        Json::Num(n) => Value::Float(*n),
        Json::Str(s) => Value::from(s.as_str()),
        Json::Arr(a) => Value::Int(a.len() as i64),
        Json::Obj(_) => Value::Null,
    }
}

/// A JSON key as a part of a signal path: letters, digits, `_`, `-` and
/// `$`; anything else becomes `_`. None for an empty key.
pub fn path_part(key: &str) -> Option<String> {
    if key.is_empty() {
        return None;
    }
    let mut out: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '$' { c } else { '_' }).collect();
    if out.starts_with('-') {
        out.insert(0, '_');
    }
    Some(out)
}

/// Write `new` at `path`; `old` is what was written there before (None:
/// nothing). `row_key` is the key field of list items.
pub fn write_json(ui: &mut Ui, path: &str, new: &Json, old: Option<&Json>, row_key: &str) {
    match new {
        Json::Obj(pairs) => {
            if old.is_some_and(|o| !matches!(o, Json::Obj(_))) {
                clear_json(ui, path, old.unwrap());
            }
            let old_obj = old.filter(|o| matches!(o, Json::Obj(_)));
            let mut seen = HashSet::new();
            for (k, v) in pairs {
                let Some(part) = path_part(k) else { continue };
                let child = format!("{path}.{part}");
                let before = old_obj.and_then(|o| o.pairs().iter().find(|(ok, _)| ok == k)).map(|(_, v)| v);
                write_json(ui, &child, v, before, row_key);
                seen.insert(k.as_str());
            }
            if let Some(o) = old_obj {
                for (k, v) in o.pairs() {
                    if !seen.contains(k.as_str())
                        && let Some(part) = path_part(k)
                    {
                        clear_json(ui, &format!("{path}.{part}"), v);
                    }
                }
            }
        }
        Json::Arr(items) => {
            if old.is_some_and(|o| !matches!(o, Json::Arr(_))) {
                clear_json(ui, path, old.unwrap());
            }
            let old_rows: HashMap<String, Vec<String>> = match old {
                Some(Json::Arr(o)) => rows(o, row_key).into_iter().map(|r| (r.key, r.fields.into_iter().map(|(f, _)| f).collect())).collect(),
                _ => HashMap::new(),
            };
            let mut new_rows = rows(items, row_key);
            // a field that a row had and has no more is cleared
            for row in &mut new_rows {
                if let Some(before) = old_rows.get(&row.key) {
                    let now: HashSet<String> = row.fields.iter().map(|(f, _)| f.clone()).collect();
                    for f in before {
                        if !now.contains(f) {
                            row.fields.push((f.clone(), Value::Null));
                        }
                    }
                }
            }
            ui.set_list(path, new_rows);
        }
        plain => {
            if let Some(o @ (Json::Obj(_) | Json::Arr(_))) = old {
                clear_json(ui, path, o);
            }
            ui.set_data(path, value_of(plain));
        }
    }
}

/// Take away what `old` wrote at `path`.
pub fn clear_json(ui: &mut Ui, path: &str, old: &Json) {
    match old {
        Json::Obj(pairs) => {
            for (k, v) in pairs {
                if let Some(part) = path_part(k) {
                    clear_json(ui, &format!("{path}.{part}"), v);
                }
            }
        }
        Json::Arr(_) => ui.set_list(path, Vec::new()),
        _ => ui.set_data(path, Value::Null),
    }
}

/// The rows of a list: keys from `row_key` (made unique), fields flat.
pub fn rows(items: &[Json], row_key: &str) -> Vec<Row> {
    let mut used: HashSet<String> = HashSet::with_capacity(items.len());
    let mut out = Vec::with_capacity(items.len());
    for (i, item) in items.iter().enumerate() {
        let from_field = match item.get(row_key) {
            Json::Str(s) => path_part(s),
            Json::Int(n) => Some(n.to_string()),
            Json::Num(n) if n.fract() == 0.0 => Some((*n as i64).to_string()),
            _ => None,
        };
        let mut key = from_field.unwrap_or_else(|| i.to_string()).replace('.', "_");
        if !used.insert(key.clone()) {
            key = format!("{key}-{i}");
            used.insert(key.clone());
        }
        let mut row = Row::new(key);
        match item {
            Json::Obj(_) => flatten(item, "", &mut row.fields),
            plain => row.fields.push(("value".into(), value_of(plain))),
        }
        out.push(row);
    }
    out
}

/// The fields of an object, nested objects with dots.
fn flatten(obj: &Json, prefix: &str, out: &mut Vec<(String, Value)>) {
    for (k, v) in obj.pairs() {
        let Some(part) = path_part(k) else { continue };
        let name = if prefix.is_empty() { part } else { format!("{prefix}.{part}") };
        match v {
            Json::Obj(_) => flatten(v, &name, out),
            Json::Arr(a) => out.push((format!("{name}.length"), Value::Int(a.len() as i64))),
            plain => out.push((name, value_of(plain))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn objects_lists_and_plain_values_become_signals() {
        let mut ui = Ui::new();
        let first = Json::parse(r#"{"user": {"name": "Ann", "age": 7}, "todos": [{"id": 1, "title": "a", "author": {"name": "Bo"}, "tags": ["x", "y"]}, {"id": "b.2", "title": "b", "done": true}], "n": 3}"#).unwrap();
        write_json(&mut ui, "q.data", &first, None, "id");
        assert_eq!(ui.data("q.data.user.name").and_then(|v| v.as_str()), Some("Ann"));
        assert_eq!(ui.data("q.data.n"), Some(&Value::Int(3)));
        assert_eq!(ui.list_keys("q.data.todos"), ["1", "b_2"]);
        assert_eq!(ui.data("q.data.todos.1.author.name").and_then(|v| v.as_str()), Some("Bo"));
        assert_eq!(ui.data("q.data.todos.1.tags.length"), Some(&Value::Int(2)));
        // a field that goes away is cleared, in an object and in a row
        let second = Json::parse(r#"{"user": {"name": "Ann"}, "todos": [{"id": "b.2", "title": "b"}]}"#).unwrap();
        write_json(&mut ui, "q.data", &second, Some(&first), "id");
        assert_eq!(ui.data("q.data.user.age"), None);
        assert_eq!(ui.data("q.data.n"), None);
        assert_eq!(ui.list_keys("q.data.todos"), ["b_2"]);
        assert_eq!(ui.data("q.data.todos.b_2.done"), None);
        // items without a key are keyed by their place; plain items are `value`
        write_json(&mut ui, "q.tags", &Json::parse(r#"["x", "y"]"#).unwrap(), None, "id");
        assert_eq!(ui.list_keys("q.tags"), ["0", "1"]);
        assert_eq!(ui.data("q.tags.1.value").and_then(|v| v.as_str()), Some("y"));
    }
}
