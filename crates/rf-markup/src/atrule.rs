//! The conditions of `@supports` and `@container`, and `@property`.

use crate::cursor::diag;
use crate::{ContainerQuery, Declaration, Diagnostic, Pos, PropertyRule, Supports};

/// The byte offset of the `)` that closes the `(` at `open`.
fn closing(s: &str, open: usize) -> Option<usize> {
    let (mut depth, mut quote) = (0u32, 0u8);
    for (i, &c) in s.as_bytes().iter().enumerate().skip(open) {
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
            continue;
        }
        match c {
            b'"' | b'\'' => quote = c,
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Parse the condition of `@supports`: `(display: grid)`, `not (...)`,
/// `(...) and (...)`, `(...) or (...)`, `selector(a > b)`. A part that
/// cannot be read is [`Supports::Unknown`] (false), as in CSS.
pub(crate) fn parse_supports(src: &str, pos: Pos) -> Result<Supports, Diagnostic> {
    let s = src.trim();
    if s.is_empty() {
        return Err(diag(pos, "@supports needs a condition: @supports (display: grid) { ... }"));
    }
    condition(s).ok_or_else(|| diag(pos, format!("'{s}' is not a condition of @supports; write (property: value), with not, and, or")))
}

fn word(s: &str, w: &str) -> Option<usize> {
    let t = s.trim_start();
    let rest = t.get(..w.len()).filter(|x| x.eq_ignore_ascii_case(w))?;
    let after = &t[rest.len()..];
    (after.starts_with(char::is_whitespace) || after.starts_with('(')).then(|| s.len() - after.len())
}

fn condition(s: &str) -> Option<Supports> {
    let s = s.trim();
    if let Some(n) = word(s, "not") {
        let (inner, rest) = in_parens(&s[n..])?;
        return rest.trim().is_empty().then(|| Supports::Not(Box::new(inner)));
    }
    let (first, mut rest) = in_parens(s)?;
    let mut list = vec![first];
    let mut joiner = None;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        let (is_and, n) = match (word(rest, "and"), word(rest, "or")) {
            (Some(n), _) => (true, n),
            (_, Some(n)) => (false, n),
            _ => return None,
        };
        // (and and or do not mix without parentheses)
        if joiner.is_some_and(|j| j != is_and) {
            return None;
        }
        joiner = Some(is_and);
        let (next, after) = in_parens(&rest[n..])?;
        list.push(next);
        rest = after;
    }
    Some(match joiner {
        None => list.pop()?,
        Some(true) => Supports::And(list),
        Some(false) => Supports::Or(list),
    })
}

/// One `( ... )` or `name( ... )` at the start of `s`, and the text after it.
fn in_parens(s: &str) -> Option<(Supports, &str)> {
    let s = s.trim_start();
    let open = s.find('(')?;
    let close = closing(s, open)?;
    let (name, inner, rest) = (s[..open].trim(), s[open + 1..close].trim(), &s[close + 1..]);
    if name.eq_ignore_ascii_case("selector") {
        return Some((Supports::Selector(inner.to_string()), rest));
    }
    if !name.is_empty() {
        return Some((Supports::Unknown, rest)); // a function this engine does not know
    }
    if inner.starts_with('(') || word(inner, "not").is_some() || inner.get(..9).is_some_and(|x| x.eq_ignore_ascii_case("selector(")) {
        return Some((condition(inner)?, rest));
    }
    let found = match inner.split_once(':') {
        Some((name, value)) if !name.trim().is_empty() && !value.trim().is_empty() => {
            let value = value.trim();
            let value = value.strip_suffix("!important").map_or(value, str::trim_end);
            Supports::Decl(name.trim().to_ascii_lowercase(), value.to_string())
        }
        _ => Supports::Unknown,
    };
    Some((found, rest))
}

impl Supports {
    /// Does the condition hold? `decl(name, value)` says if the engine
    /// takes the declaration, `selector(text)` if it reads the selector.
    pub fn eval(&self, decl: &dyn Fn(&str, &str) -> bool, selector: &dyn Fn(&str) -> bool) -> bool {
        match self {
            Supports::Decl(name, value) => decl(name, value),
            Supports::Selector(text) => selector(text),
            Supports::Not(c) => !c.eval(decl, selector),
            Supports::And(list) => list.iter().all(|c| c.eval(decl, selector)),
            Supports::Or(list) => list.iter().any(|c| c.eval(decl, selector)),
            Supports::Unknown => false,
        }
    }
}

/// Parse the prelude of `@container`: `[name] (min-width: 400px) [and (...)]`.
/// The sizes read like those of `@media` (also `width > 400px`,
/// `inline-size`, `block-size`).
pub(crate) fn parse_container(src: &str, pos: Pos) -> Result<ContainerQuery, Diagnostic> {
    let s = src.trim();
    let Some(open) = s.find('(') else {
        return Err(diag(pos, "@container needs a size condition: @container (min-width: 400px) { ... }"));
    };
    let name = s[..open].trim();
    if name.contains(char::is_whitespace) || name.eq_ignore_ascii_case("not") {
        return Err(diag(pos, format!("'{name}' is not a container name; write @container [name] (min-width: 400px)")));
    }
    let size = crate::css::parse_media(&s[open..], pos)?;
    if size.mode.is_some() {
        return Err(diag(pos, "(renderfi-mode: ...) belongs in @media, not in @container"));
    }
    Ok(ContainerQuery { name: (!name.is_empty()).then(|| name.to_string()), size })
}

impl ContainerQuery {
    /// True when a container of `size` (its content box) fits.
    pub fn matches(&self, size: (f32, f32)) -> bool {
        self.size.matches(size)
    }
}

/// `@property --name { syntax: "<length>"; inherits: false; initial-value: 0px }`
pub(crate) fn property_rule(name: &str, decls: &[Declaration], pos: Pos) -> Result<PropertyRule, Diagnostic> {
    if !name.starts_with("--") || name.len() < 3 || name.contains(char::is_whitespace) {
        return Err(diag(pos, format!("@property needs a custom property name: @property --size {{ ... }}, found '{name}'")));
    }
    let get = |n: &str| decls.iter().rev().find(|d| d.name == n).map(|d| d.value.trim());
    let unquote = |v: &str| v.trim_matches(['"', '\'']).trim().to_ascii_lowercase();
    let syntax = get("syntax").map(unquote).ok_or_else(|| diag(pos, "@property needs syntax: \"<length>\", \"<color>\", \"<number>\", \"<percentage>\", \"<length-percentage>\" or \"*\""))?;
    if !matches!(syntax.as_str(), "*" | "<length>" | "<color>" | "<number>" | "<percentage>" | "<length-percentage>" | "<integer>" | "<angle>" | "<time>") {
        return Err(diag(pos, format!("@property: the syntax '{syntax}' is not supported; use \"<length>\", \"<color>\", \"<number>\", \"<percentage>\", \"<length-percentage>\" or \"*\"")));
    }
    let inherits = match get("inherits") {
        Some("true") => true,
        Some("false") => false,
        _ => return Err(diag(pos, "@property needs inherits: true or inherits: false")),
    };
    let initial = get("initial-value").map(str::to_string);
    if initial.is_none() && syntax != "*" {
        return Err(diag(pos, "@property needs an initial-value (only the syntax \"*\" can go without)"));
    }
    Ok(PropertyRule { name: name.to_string(), syntax, inherits, initial, pos })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sup(s: &str) -> Supports {
        parse_supports(s, Pos::default()).unwrap()
    }

    #[test]
    fn supports_conditions() {
        let d = |n: &str, v: &str| Supports::Decl(n.to_string(), v.to_string());
        assert_eq!(sup("(display: grid)"), d("display", "grid"));
        assert_eq!(sup("not (display: grid)"), Supports::Not(Box::new(d("display", "grid"))));
        assert_eq!(sup("(display: grid) and (gap: 4px)"), Supports::And(vec![d("display", "grid"), d("gap", "4px")]));
        assert_eq!(sup("(a: b) or (not (c: calc(1px + 2px)))"), Supports::Or(vec![d("a", "b"), Supports::Not(Box::new(d("c", "calc(1px + 2px)")))]));
        assert_eq!(sup("selector(a > b)"), Supports::Selector("a > b".to_string()));
        assert_eq!(sup("font-tech(color-COLRv1)"), Supports::Unknown);
        assert_eq!(sup("((a: b))"), d("a", "b"));
        assert!(parse_supports("(a: b) and (c: d) or (e: f)", Pos::default()).is_err());
        assert!(parse_supports("display: grid", Pos::default()).is_err());
        assert!(parse_supports("", Pos::default()).is_err());
        let yes = |n: &str, _: &str| n == "display";
        assert!(sup("(display: grid)").eval(&yes, &|_| true));
        assert!(!sup("(float: left)").eval(&yes, &|_| true));
        assert!(sup("not (float: left)").eval(&yes, &|_| true));
        assert!(sup("(float: left) or (display: flex)").eval(&yes, &|_| true));
        assert!(!sup("(float: left) and (display: flex)").eval(&yes, &|_| true));
    }

    #[test]
    fn container_conditions() {
        let c = parse_container("card (min-width: 400px)", Pos::default()).unwrap();
        assert_eq!((c.name.as_deref(), c.size.min_width), (Some("card"), Some(400.0)));
        assert!(c.matches((400.0, 0.0)) && !c.matches((399.0, 0.0)));
        let c = parse_container("(width > 400px) and (max-height: 90px)", Pos::default()).unwrap();
        assert!(c.name.is_none());
        assert!(!c.matches((400.0, 10.0)) && c.matches((401.0, 10.0)) && !c.matches((500.0, 91.0)));
        let c = parse_container("(inline-size <= 300px)", Pos::default()).unwrap();
        assert!(c.matches((300.0, 0.0)) && !c.matches((300.5, 0.0)));
        assert!(parse_container("card", Pos::default()).is_err());
        assert!(parse_container("a b (min-width: 1px)", Pos::default()).is_err());
    }
}
