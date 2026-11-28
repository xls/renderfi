//! Orders that the sorting widgets share (the tree-view and the data
//! grid): text as people read it, and values by their type.

use renderfi::Value;
use std::cmp::Ordering;

/// Compare labels as people read them: any case, and runs of digits by
/// their value ("Item 9" before "Item 10").
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let number = |it: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = it.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        it.next();
                    }
                    digits
                };
                let (m, n) = (number(&mut x), number(&mut y));
                let (m, n) = (m.trim_start_matches('0'), n.trim_start_matches('0'));
                let o = m.len().cmp(&n.len()).then_with(|| m.cmp(n));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                let o = c.to_lowercase().cmp(d.to_lowercase());
                if o != Ordering::Equal {
                    return o;
                }
                x.next();
                y.next();
            }
        }
    }
}

/// Compare two numbers; NaN is equal to everything.
pub fn number_cmp(a: f64, b: f64) -> Ordering {
    a.partial_cmp(&b).unwrap_or(Ordering::Equal)
}

/// Compare two values by their type: numbers (ints and floats) by value,
/// text with [`natural_cmp`], false before true. Values of different
/// types: numbers, then booleans, then text, then the rest; no value
/// (`Null`) comes last.
pub fn value_cmp(a: &Value, b: &Value) -> Ordering {
    fn rank(v: &Value) -> u8 {
        match v {
            Value::Int(_) | Value::Float(_) => 0,
            Value::Bool(_) => 1,
            Value::String(_) => 2,
            Value::Null => 4,
            _ => 3,
        }
    }
    let number = |v: &Value| match *v {
        Value::Int(i) => Some(i as f64),
        Value::Float(f) => Some(f),
        _ => None,
    };
    match (a, b) {
        (Value::Int(x), Value::Int(y)) => x.cmp(y),
        (Value::String(x), Value::String(y)) => natural_cmp(x, y),
        (Value::Bool(x), Value::Bool(y)) => x.cmp(y),
        (Value::Color(x), Value::Color(y)) => x.cmp(y),
        _ => match (number(a), number(b)) {
            (Some(x), Some(y)) => number_cmp(x, y),
            _ => rank(a).cmp(&rank(b)),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["item 10", "Item 9", "apple", "Banana", "item 9b"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["apple", "Banana", "Item 9", "item 9b", "item 10"]);
    }

    #[test]
    fn values_by_type() {
        let mut v = vec![Value::Null, Value::from("b"), Value::Float(9.5), Value::Int(10), Value::from("a10"), Value::from("a9"), Value::Bool(true), Value::Int(2)];
        v.sort_by(value_cmp);
        assert_eq!(v, [Value::Int(2), Value::Float(9.5), Value::Int(10), Value::Bool(true), Value::from("a9"), Value::from("a10"), Value::from("b"), Value::Null]);
    }
}
