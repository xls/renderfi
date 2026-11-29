//! CSS counters (CSS Lists 3): the values of `counter-reset`,
//! `counter-increment` and `counter-set`, and the counter styles that
//! `counter()`, `counters()` and list markers write numbers in.

/// One entry of a `counter-reset`, `counter-increment` or `counter-set`
/// value: a counter name and its number.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CounterOp {
    pub name: String,
    /// The number; `None` when not written (the property's default: 0 for
    /// a reset and a set, 1 for an increment; a reversed reset counts its
    /// items).
    pub value: Option<i64>,
    /// `reversed(name)` in `counter-reset`: the counter counts down.
    pub reversed: bool,
}

/// Read a `counter-reset`, `counter-increment` or `counter-set` value:
/// `none`, or names each followed by an optional integer (`a 2 b`).
/// `reversed(name)` is read for any of them; only `counter-reset` uses
/// it. `None` when the value cannot be read.
pub fn parse_counter_ops(value: &str) -> Option<Vec<CounterOp>> {
    let v = value.trim();
    let mut out = Vec::new();
    if v.is_empty() || v.eq_ignore_ascii_case("none") {
        return Some(out);
    }
    let mut rest = v;
    while !rest.is_empty() {
        let (name, reversed, after) = match rest.get(..9) {
            Some(head) if head.eq_ignore_ascii_case("reversed(") => {
                let close = rest.find(')')?;
                (rest[9..close].trim(), true, &rest[close + 1..])
            }
            _ => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                (&rest[..end], false, &rest[end..])
            }
        };
        let ident = |s: &str| !s.is_empty() && !s.starts_with(|c: char| c.is_ascii_digit() || c == '+') && s.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
        if !ident(name) || name.eq_ignore_ascii_case("none") {
            return None;
        }
        rest = after.trim_start();
        let num_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let value = match rest[..num_end].parse::<i64>() {
            Ok(n) => {
                rest = rest[num_end..].trim_start();
                Some(n)
            }
            Err(_) => None,
        };
        out.push(CounterOp { name: name.to_string(), value, reversed });
    }
    Some(out)
}

/// `n` in a counter style: `decimal`, `decimal-leading-zero`,
/// `lower-alpha` (`lower-latin`), `upper-alpha` (`upper-latin`),
/// `lower-roman`, `upper-roman`, `lower-greek`, `disc`, `circle`,
/// `square` or `none`. An unknown style is `decimal`. Alphabetic and
/// roman styles fall back to decimal outside their range (0 and below,
/// and 4000 and above for roman), as CSS says.
pub fn counter_text(n: i64, style: &str) -> String {
    let style = style.trim();
    let is = |s: &str| style.eq_ignore_ascii_case(s);
    if is("none") {
        String::new()
    } else if is("disc") {
        "\u{2022}".into()
    } else if is("circle") {
        "\u{25E6}".into()
    } else if is("square") {
        "\u{25AA}".into()
    } else if is("decimal-leading-zero") {
        if (0..10).contains(&n) { format!("0{n}") } else if (-9..0).contains(&n) { format!("-0{}", -n) } else { n.to_string() }
    } else if is("lower-alpha") || is("lower-latin") {
        alphabetic(n, &LATIN).unwrap_or_else(|| n.to_string())
    } else if is("upper-alpha") || is("upper-latin") {
        alphabetic(n, &LATIN).map(|s| s.to_uppercase()).unwrap_or_else(|| n.to_string())
    } else if is("lower-greek") {
        alphabetic(n, &GREEK).unwrap_or_else(|| n.to_string())
    } else if is("lower-roman") {
        roman(n).map(|s| s.to_lowercase()).unwrap_or_else(|| n.to_string())
    } else if is("upper-roman") {
        roman(n).unwrap_or_else(|| n.to_string())
    } else {
        n.to_string()
    }
}

/// The marker of a list item numbered `n` with `list-style-type: style`:
/// a bullet for `disc`, `circle` and `square`, the number and a dot for
/// the number styles, nothing for `none` (None), and a string (in quotes)
/// as it is.
pub fn marker_text(n: i64, style: &str) -> Option<String> {
    let s = style.trim();
    if s.eq_ignore_ascii_case("none") {
        return None;
    }
    if s.starts_with(['"', '\'']) {
        return Some(s.trim_matches(['"', '\'']).to_string());
    }
    if ["disc", "circle", "square"].iter().any(|b| s.eq_ignore_ascii_case(b)) {
        return Some(counter_text(n, s));
    }
    let known = ["decimal", "decimal-leading-zero", "lower-alpha", "lower-latin", "upper-alpha", "upper-latin", "lower-roman", "upper-roman", "lower-greek"];
    if known.iter().any(|k| s.eq_ignore_ascii_case(k)) {
        return Some(format!("{}.", counter_text(n, s)));
    }
    // any other text is the marker itself
    Some(s.to_string())
}

const LATIN: [char; 26] = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'h', 'i', 'j', 'k', 'l', 'm', 'n', 'o', 'p', 'q', 'r', 's', 't', 'u', 'v', 'w', 'x', 'y', 'z'];
const GREEK: [char; 24] = ['α', 'β', 'γ', 'δ', 'ε', 'ζ', 'η', 'θ', 'ι', 'κ', 'λ', 'μ', 'ν', 'ξ', 'ο', 'π', 'ρ', 'σ', 'τ', 'υ', 'φ', 'χ', 'ψ', 'ω'];

/// `n` (1 or more) in a bijective base of `symbols`: a, b, ..., z, aa, ab.
fn alphabetic(n: i64, symbols: &[char]) -> Option<String> {
    if n < 1 {
        return None;
    }
    let (mut n, base) = (n as u64, symbols.len() as u64);
    let mut out = Vec::new();
    while n > 0 {
        n -= 1;
        out.push(symbols[(n % base) as usize]);
        n /= base;
    }
    Some(out.iter().rev().collect())
}

fn roman(n: i64) -> Option<String> {
    if !(1..4000).contains(&n) {
        return None;
    }
    const PARTS: [(i64, &str); 13] = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
    let (mut n, mut out) = (n, String::new());
    for (v, s) in PARTS {
        while n >= v {
            out.push_str(s);
            n -= v;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counter_values_are_read() {
        let op = |name: &str, value: Option<i64>, reversed: bool| CounterOp { name: name.into(), value, reversed };
        assert_eq!(parse_counter_ops("none"), Some(vec![]));
        assert_eq!(parse_counter_ops("a"), Some(vec![op("a", None, false)]));
        assert_eq!(parse_counter_ops("a 2 b  -3 c"), Some(vec![op("a", Some(2), false), op("b", Some(-3), false), op("c", None, false)]));
        assert_eq!(parse_counter_ops("reversed(list-item) 5"), Some(vec![op("list-item", Some(5), true)]));
        assert_eq!(parse_counter_ops("2 a"), None);
        assert_eq!(parse_counter_ops("a none"), None);
    }

    #[test]
    fn counter_styles() {
        let all = |style: &str| [1, 2, 26, 27, 0, -1].map(|n| counter_text(n, style)).join(" ");
        assert_eq!(all("decimal"), "1 2 26 27 0 -1");
        assert_eq!(all("decimal-leading-zero"), "01 02 26 27 00 -01");
        assert_eq!(all("lower-alpha"), "a b z aa 0 -1");
        assert_eq!(all("UPPER-LATIN"), "A B Z AA 0 -1");
        assert_eq!(all("lower-greek"), "α β αβ αγ 0 -1");
        assert_eq!(counter_text(24, "lower-greek"), "ω");
        assert_eq!(counter_text(25, "lower-greek"), "αα");
        assert_eq!(all("upper-roman"), "I II XXVI XXVII 0 -1");
        assert_eq!(counter_text(1994, "lower-roman"), "mcmxciv");
        assert_eq!(counter_text(4000, "upper-roman"), "4000");
        assert_eq!(counter_text(3, "disc"), "\u{2022}");
        assert_eq!(counter_text(3, "none"), "");
        assert_eq!(counter_text(3, "unknown-style"), "3");
    }

    #[test]
    fn content_with_counters() {
        let values = |name: &str| if name == "a" { vec![1, 2, 3] } else { Vec::new() };
        let text = |v: &str| crate::content_text_with(v, &|_| None, Some(&values));
        assert_eq!(text("counter(a) '. '").as_deref(), Some("3. "));
        assert_eq!(text("counters(a, '.')").as_deref(), Some("1.2.3"));
        assert_eq!(text("counters(a, \" (,) \", upper-roman)").as_deref(), Some("I (,) II (,) III"));
        assert_eq!(text("COUNTER(a, lower-alpha)").as_deref(), Some("c"));
        assert_eq!(text("counter(none-here) counters(none-here, '-')").as_deref(), Some("00"));
        assert_eq!(text("counter(a, decimal, x)"), None);
        assert_eq!(text("counters(a)"), None);
        assert_eq!(text("counter(a"), None);
        assert!(crate::content_uses_counters("'x' Counters(a, '.')"));
        assert!(!crate::content_uses_counters("'counter' attr(x)"));
        assert_eq!(crate::content_text("counter(a)", &|_| None), None, "without counters: no text");
    }

    #[test]
    fn markers() {
        assert_eq!(marker_text(3, "decimal").as_deref(), Some("3."));
        assert_eq!(marker_text(3, "lower-roman").as_deref(), Some("iii."));
        assert_eq!(marker_text(3, "square").as_deref(), Some("\u{25AA}"));
        assert_eq!(marker_text(3, "none"), None);
        assert_eq!(marker_text(3, "'> '").as_deref(), Some("> "));
    }
}
