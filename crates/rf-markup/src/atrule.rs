//! The conditions of `@supports` and `@container`, and `@property`.

use crate::cursor::diag;
use crate::{ContainerQuery, Declaration, Diagnostic, FontFace, FontSrc, Pos, PropertyRule, Supports, Syntax, SyntaxKind, SyntaxList, SyntaxPart, ValueCheck};

/// The properties an `@position-try` rule may set (longhands, physical
/// and logical).
const POSITION_TRY_PROPERTIES: [&str; 32] = [
    "top", "right", "bottom", "left", "inset-inline-start", "inset-inline-end", "inset-block-start", "inset-block-end",
    "margin-top", "margin-right", "margin-bottom", "margin-left", "margin-inline-start", "margin-inline-end", "margin-block-start", "margin-block-end",
    "width", "height", "min-width", "min-height", "max-width", "max-height",
    "inline-size", "block-size", "min-inline-size", "min-block-size", "max-inline-size", "max-block-size",
    "align-self", "justify-self", "position-anchor", "position-area",
];

/// `@position-try --name { ... }`: the name and the declarations it may
/// have. Others are reported (`warn`) and left out; `margin` is split into
/// its sides.
pub(crate) fn position_try(prelude: &str, decls: Vec<Declaration>, pos: Pos, warn: &mut dyn FnMut(Pos, String)) -> Result<crate::PositionTry, Diagnostic> {
    let dashed = prelude.len() > 2 && prelude.starts_with("--") && prelude.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_');
    if !dashed {
        return Err(diag(pos, format!("'{prelude}' is not a name for @position-try; write @position-try --name {{ ... }}")));
    }
    let mut out = Vec::new();
    for d in decls {
        let mut parts = Vec::new();
        if matches!(d.name.as_str(), "margin" | "inset") {
            if crate::shorthand::expand(&d.name, &d.value, &mut |n, v| parts.push(Declaration { name: n.to_string(), value: v, ..d.clone() })) != crate::Expanded::Yes {
                warn(d.pos, format!("'{}' is not a value of '{}'; the declaration was skipped", d.value, d.name));
                continue;
            }
        } else {
            parts.push(d);
        }
        for p in parts {
            if p.important {
                warn(p.pos, format!("!important is not allowed in @position-try; '{}' was skipped", p.name));
            } else if POSITION_TRY_PROPERTIES.contains(&p.name.as_str()) {
                out.push(p);
            } else {
                warn(p.pos, format!("'{}' is not allowed in @position-try (only insets, margins, sizes, self-alignment, position-anchor and position-area); it was skipped", p.name));
            }
        }
    }
    Ok(crate::PositionTry { name: prelude.to_string(), declarations: out, pos, when: None })
}

/// The byte offset of the `)` that closes the `(` at `open`.
pub(crate) fn closing(s: &str, open: usize) -> Option<usize> {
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
    crate::media::too_deep(s, pos)?;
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
    crate::media::too_deep(s, pos)?;
    let Some(open) = s.find('(') else {
        return Err(diag(pos, "@container needs a condition: @container (min-width: 400px) { ... } or @container style(--x: 1) { ... }"));
    };
    // the name, unless the first word is `not` or a function (`style(`)
    let word_end = s.find(|c: char| c.is_whitespace() || c == '(').unwrap_or(s.len());
    let word = &s[..word_end];
    let named = word_end < open && !word.eq_ignore_ascii_case("not");
    let (name, rest) = if named { (word, s[word_end..].trim_start()) } else { ("", s) };
    let lower = rest.to_ascii_lowercase();
    let condition_next = rest.starts_with('(') || lower.starts_with("not") || lower.starts_with("style(") || lower.starts_with("scroll-state(");
    if name.contains(['(', ')', ':']) || (named && !condition_next) {
        return Err(diag(pos, format!("'{name}' is not a container name; write @container [name] (min-width: 400px)")));
    }
    let size = crate::media::parse_condition(rest, pos)?;
    if size.has_custom() {
        return Err(diag(pos, "a (--name) of @custom-media goes in @media, not in @container"));
    }
    if size.reads_env() {
        return Err(diag(pos, "only sizes, orientation, aspect-ratio and style() go in @container; (prefers-...), (hover), (pointer), (resolution), (renderfi-mode) and the like belong in @media"));
    }
    Ok(ContainerQuery { name: (!name.is_empty()).then(|| name.to_string()), size, outer: None })
}

impl ContainerQuery {
    /// True when a container of `size` (its content box) fits the size
    /// features (a `style()` query does not hold here: see
    /// the cascade's `container_fits`).
    pub fn matches(&self, size: (f32, f32)) -> bool {
        self.size.matches_container(Some(size), &|_, _| false, None)
    }

    /// This query and the ones of the `@container` blocks around it,
    /// inside out.
    pub fn parts(&self) -> impl Iterator<Item = &ContainerQuery> {
        std::iter::successors(Some(self), |q| q.outer.as_deref())
    }
}

/// The types `@property` takes, as written in `syntax`.
const SYNTAX_KINDS: [(&str, SyntaxKind); 8] = [
    ("<length>", SyntaxKind::Length),
    ("<number>", SyntaxKind::Number),
    ("<integer>", SyntaxKind::Integer),
    ("<percentage>", SyntaxKind::Percentage),
    ("<length-percentage>", SyntaxKind::LengthPercentage),
    ("<color>", SyntaxKind::Color),
    ("<angle>", SyntaxKind::Angle),
    ("<time>", SyntaxKind::Time),
];

/// Read the `syntax` of `@property` (lowercase, without quotes): `*`, or
/// types joined with `|`, each with an optional `+` (a list separated by
/// spaces) or `#` (separated by commas).
pub(crate) fn parse_syntax(s: &str) -> Result<Syntax, String> {
    if s.trim() == "*" {
        return Ok(Syntax::default());
    }
    let mut types = Vec::new();
    for part in s.split('|').map(str::trim) {
        let (name, list) = match part.as_bytes().last() {
            Some(b'+') => (&part[..part.len() - 1], SyntaxList::Spaces),
            Some(b'#') => (&part[..part.len() - 1], SyntaxList::Commas),
            _ => (part, SyntaxList::One),
        };
        let Some(&(_, kind)) = SYNTAX_KINDS.iter().find(|(n, _)| *n == name) else {
            let names: Vec<&str> = SYNTAX_KINDS.iter().map(|(n, _)| *n).collect();
            return Err(format!("@property: the syntax '{s}' is not supported; use \"*\" or one of {} (a + or # after a type makes a list; | joins types)", names.join(", ")));
        };
        types.push(SyntaxPart { kind, list });
    }
    Ok(Syntax { types })
}

/// `@property --name { syntax: "<length>"; inherits: false; initial-value: 0px }`.
/// `check` (from the engine) says if the initial value fits the syntax.
pub(crate) fn property_rule(name: &str, decls: &[Declaration], pos: Pos, check: Option<ValueCheck>) -> Result<PropertyRule, Diagnostic> {
    if !name.starts_with("--") || name.len() < 3 || name.contains(char::is_whitespace) {
        return Err(diag(pos, format!("@property needs a custom property name: @property --size {{ ... }}, found '{name}'")));
    }
    let get = |n: &str| decls.iter().rev().find(|d| d.name == n).map(|d| d.value.trim());
    let unquote = |v: &str| v.trim_matches(['"', '\'']).trim().to_ascii_lowercase();
    let syntax = get("syntax").map(unquote).ok_or_else(|| diag(pos, "@property needs syntax: \"<length>\", \"<color>\", \"<number>\", \"<percentage>\", \"<length-percentage>\" or \"*\""))?;
    let types = parse_syntax(&syntax).map_err(|m| diag(pos, m))?;
    let inherits = match get("inherits") {
        Some("true") => true,
        Some("false") => false,
        _ => return Err(diag(pos, "@property needs inherits: true or inherits: false")),
    };
    let initial = get("initial-value").map(str::to_string);
    match &initial {
        None if !types.is_universal() => return Err(diag(pos, "@property needs an initial-value (only the syntax \"*\" can go without)")),
        // (the initial value is the same for every node: it cannot depend on one)
        Some(v) if crate::cascade::has_var(v) => return Err(diag(pos, format!("@property {name}: the initial-value '{v}' cannot use var()"))),
        Some(v) if !types.is_universal() && check.is_some_and(|fits| !fits(&types, v)) => {
            return Err(diag(pos, format!("@property {name}: the initial-value '{v}' does not fit the syntax '{syntax}'")));
        }
        _ => {}
    }
    Ok(PropertyRule { name: name.to_string(), syntax, types, inherits, initial, pos, when: None })
}

/// The descriptors of an `@font-face` block. Problems that do not stop the
/// face (an unknown descriptor) go to `warn`.
pub(crate) fn font_face(decls: &[Declaration], pos: Pos, warn: &mut dyn FnMut(Pos, String)) -> Result<FontFace, Diagnostic> {
    let mut face = FontFace { weight: (400, 400), pos, ..FontFace::default() };
    for d in decls {
        let v = d.value.trim();
        let bad = || diag(d.pos, format!("'{v}' is not a value of the @font-face descriptor '{}'", d.name));
        match d.name.as_str() {
            "font-family" => face.family = unquote(v).to_string(),
            "src" => face.src = font_sources(v).ok_or_else(bad)?,
            "font-weight" => {
                let w: Vec<u16> = v.split_whitespace().map(|w| font_weight(w).ok_or_else(bad)).collect::<Result<_, _>>()?;
                face.weight = match w.as_slice() {
                    [one] => (*one, *one),
                    [a, b] => ((*a).min(*b), (*a).max(*b)),
                    _ => return Err(bad()),
                };
            }
            "font-style" => {
                let first = v.split_whitespace().next().unwrap_or("").to_ascii_lowercase();
                face.italic = match first.as_str() {
                    "normal" => false,
                    "italic" | "oblique" => true,
                    _ => return Err(bad()),
                };
            }
            "unicode-range" => face.ranges = unicode_ranges(v).ok_or_else(bad)?,
            "font-display" => match v.to_ascii_lowercase().as_str() {
                "auto" | "block" | "swap" | "fallback" | "optional" => face.display = v.to_ascii_lowercase(),
                _ => return Err(bad()),
            },
            "font-variation-settings" => face.variation_settings = v.to_string(),
            "font-feature-settings" => face.feature_settings = v.to_string(),
            "font-stretch" | "font-width" => {
                let w: Vec<f32> = v.split_whitespace().map(|w| rf_util::text::font_stretch(w).ok_or_else(bad)).collect::<Result<_, _>>()?;
                face.stretch = match w.as_slice() {
                    [one] => Some((*one, *one)),
                    [a, b] => Some((a.min(*b), a.max(*b))),
                    _ => return Err(bad()),
                };
            }
            "size-adjust" => face.size_adjust = Some(percent(v).ok_or_else(bad)?),
            "ascent-override" | "descent-override" | "line-gap-override" => {
                let value = if v.eq_ignore_ascii_case("normal") { None } else { Some(percent(v).ok_or_else(bad)?) };
                match d.name.as_str() {
                    "ascent-override" => face.ascent_override = value,
                    "descent-override" => face.descent_override = value,
                    _ => face.line_gap_override = value,
                }
            }
            // read, and without effect
            "font-named-instance" => {}
            other => warn(d.pos, format!("unknown @font-face descriptor '{other}' was skipped; known: font-family, src, font-weight, font-style, font-stretch, unicode-range, font-display, font-variation-settings, size-adjust, ascent-override, descent-override, line-gap-override")),
        }
    }
    if face.family.is_empty() {
        return Err(diag(pos, "@font-face needs font-family: @font-face { font-family: Inter; src: url(fonts/Inter.ttf) }"));
    }
    if face.src.is_empty() {
        return Err(diag(pos, format!("@font-face '{}' needs src: url(file.ttf) or local(Name)", face.family)));
    }
    Ok(face)
}

/// A percentage of 0 or more (`92.3%`), as a factor (0.923).
fn percent(v: &str) -> Option<f32> {
    let n: f32 = v.trim().strip_suffix('%')?.trim_end().parse().ok()?;
    (n.is_finite() && n >= 0.0).then_some(n / 100.0)
}

fn unquote(v: &str) -> &str {
    let v = v.trim();
    for q in ['"', '\''] {
        if let Some(inner) = v.strip_prefix(q).and_then(|r| r.strip_suffix(q)) {
            return inner;
        }
    }
    v
}

/// A CSS font weight: `normal`, `bold` or 1 to 1000.
pub(crate) fn font_weight(w: &str) -> Option<u16> {
    match w.to_ascii_lowercase().as_str() {
        "normal" => Some(400),
        "bold" => Some(700),
        n => n.parse::<f32>().ok().filter(|n| (1.0..=1000.0).contains(n)).map(|n| n.round() as u16),
    }
}

/// `url(a.woff) format("woff"), local("Inter")`.
fn font_sources(v: &str) -> Option<Vec<FontSrc>> {
    let mut out = Vec::new();
    for item in crate::css::split_top_level(v, ',') {
        let item = item.trim();
        let lower = item.to_ascii_lowercase();
        if lower.starts_with("local(") {
            let close = closing(item, 5)?;
            out.push(FontSrc::Local(unquote(&item[6..close]).to_string()));
        } else if lower.starts_with("url(") {
            let close = closing(item, 3)?;
            let url = unquote(&item[4..close]).to_string();
            let rest = item[close + 1..].trim();
            let format = match rest.to_ascii_lowercase().find("format(") {
                Some(at) => {
                    let close = closing(rest, at + 6)?;
                    Some(unquote(&rest[at + 7..close]).to_ascii_lowercase())
                }
                None => None,
            };
            out.push(FontSrc::Url { url, format });
        } else {
            return None;
        }
    }
    (!out.is_empty()).then_some(out)
}

/// `U+0000-00FF, U+0131, U+4??`.
fn unicode_ranges(v: &str) -> Option<Vec<(u32, u32)>> {
    v.split(',')
        .map(|r| {
            let r = r.trim();
            let hex = r.strip_prefix("U+").or_else(|| r.strip_prefix("u+"))?;
            let range = match hex.split_once('-') {
                Some((a, b)) => (u32::from_str_radix(a, 16).ok()?, u32::from_str_radix(b, 16).ok()?),
                None if hex.contains('?') => (u32::from_str_radix(&hex.replace('?', "0"), 16).ok()?, u32::from_str_radix(&hex.replace('?', "F"), 16).ok()?),
                None => {
                    let c = u32::from_str_radix(hex, 16).ok()?;
                    (c, c)
                }
            };
            (range.0 <= range.1 && range.1 <= 0x10FFFF).then_some(range)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn font_face_descriptors() {
        let d = |n: &str, v: &str| Declaration { name: n.into(), value: v.into(), important: false, pos: Pos::default() };
        let decls = [
            d("font-family", "\"Inter Var\""),
            d("src", "local(\"Inter\"), url(fonts/inter.woff2) format(\"woff2\"), url('fonts/inter.ttf')"),
            d("font-weight", "100 900"),
            d("font-style", "oblique 0deg 10deg"),
            d("unicode-range", "U+0000-00FF, U+0131, U+4??"),
            d("font-display", "swap"),
            d("font-stretch", "125% condensed"),
        ];
        let f = font_face(&decls, Pos::default(), &mut |_, m| panic!("{m}")).unwrap();
        assert_eq!(f.family, "Inter Var");
        assert_eq!(f.src, vec![FontSrc::Local("Inter".into()), FontSrc::Url { url: "fonts/inter.woff2".into(), format: Some("woff2".into()) }, FontSrc::Url { url: "fonts/inter.ttf".into(), format: None }]);
        assert_eq!(f.weight, (100, 900));
        assert!(f.italic);
        assert_eq!(f.ranges, vec![(0, 0xFF), (0x131, 0x131), (0x400, 0x4FF)]);
        assert_eq!(f.display, "swap");
        assert_eq!(f.stretch, Some((75.0, 125.0)));
        let f = font_face(&[d("font-family", "x"), d("src", "url(a.ttf)"), d("font-width", "semi-condensed")], Pos::default(), &mut |_, m| panic!("{m}")).unwrap();
        assert_eq!(f.stretch, Some((87.5, 87.5)));
        assert!(font_face(&[d("font-family", "x"), d("src", "url(a.ttf)"), d("font-stretch", "wide")], Pos::default(), &mut |_, _| {}).is_err());
        assert!(font_face(&[d("src", "url(a.ttf)")], Pos::default(), &mut |_, _| {}).is_err());
        assert!(font_face(&[d("font-family", "x"), d("src", "nonsense")], Pos::default(), &mut |_, _| {}).is_err());
    }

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
        assert_eq!(c.name.as_deref(), Some("card"));
        assert!(matches!(&c.size, crate::Media::Query(q) if q.min_width == Some(400.0)));
        assert!(c.matches((400.0, 0.0)) && !c.matches((399.0, 0.0)));
        let c = parse_container("(width > 400px) and (max-height: 90px)", Pos::default()).unwrap();
        assert!(c.name.is_none());
        assert!(!c.matches((400.0, 10.0)) && c.matches((401.0, 10.0)) && !c.matches((500.0, 91.0)));
        let c = parse_container("(inline-size <= 300px)", Pos::default()).unwrap();
        assert!(c.matches((300.0, 0.0)) && !c.matches((300.5, 0.0)));
        assert!(parse_container("card", Pos::default()).is_err());
        assert!(parse_container("a b (min-width: 1px)", Pos::default()).is_err());
        // a style query; a name before it
        let c = parse_container("style(--x: 1)", Pos::default()).unwrap();
        assert_eq!((c.name.as_deref(), c.size.to_string()), (None, "style(--x: 1)".to_string()));
        let c = parse_container("card style(--x) and (min-width: 10px)", Pos::default()).unwrap();
        assert_eq!(c.name.as_deref(), Some("card"));
        assert!(c.size.reads_style() && c.size.reads_size());
        let c = parse_container("not style(--x: a b)", Pos::default()).unwrap();
        assert!(!c.size.matches_container(None, &|n, v| n == "--x" && v == Some("a b"), None));
        assert!(parse_container("style(color: red)", Pos::default()).is_err(), "only custom properties");
        assert!(parse_container("style(--x:)", Pos::default()).is_err());
        assert!(crate::media::parse_media_list("style(--x: 1)", Pos::default()).is_err(), "not in @media");
        let c = parse_container("(orientation: portrait) or (not (min-width: 500px))", Pos::default()).unwrap();
        assert!(c.matches((600.0, 700.0)) && c.matches((400.0, 100.0)) && !c.matches((600.0, 100.0)));
    }

    #[test]
    fn scroll_state_conditions() {
        use crate::ScrollState as S;
        let down = S { scrolled: S::BOTTOM, scrollable: S::TOP | S::BOTTOM };
        let fits = |q: &str, s: Option<S>| parse_container(q, Pos::default()).unwrap().size.matches_container(None, &|_, _| false, s);
        assert!(fits("scroll-state(scrolled: bottom)", Some(down)));
        assert!(fits("scroll-state(scrolled: block-end)", Some(down)));
        assert!(fits("scroll-state(scrolled: y)", Some(down)) && !fits("scroll-state(scrolled: x)", Some(down)));
        assert!(!fits("scroll-state(scrolled: top)", Some(down)));
        assert!(fits("scroll-state(scrolled)", Some(down)) && !fits("scroll-state(scrolled)", Some(S::default())));
        assert!(fits("scroll-state(scrolled: none)", Some(S::default())));
        assert!(fits("scroll-state(scrollable: top) and scroll-state(scrollable: bottom)", Some(down)));
        assert!(fits("not scroll-state(scrollable: left)", Some(down)));
        // no scroll-state container: no query holds
        assert!(!fits("scroll-state(scrolled: none)", None));
        // a name; the text again
        let c = parse_container("page scroll-state(scrolled: bottom)", Pos::default()).unwrap();
        assert_eq!((c.name.as_deref(), c.size.to_string()), (Some("page"), "scroll-state(scrolled: bottom)".to_string()));
        assert!(c.size.reads_scroll() && !c.size.reads_size());
        assert!(parse_container("scroll-state(scrolled: sideways)", Pos::default()).is_err());
        assert!(parse_container("scroll-state(stuck: top)", Pos::default()).is_err(), "not there yet");
        assert!(crate::media::parse_media_list("scroll-state(scrolled)", Pos::default()).is_err(), "not in @media");
    }

    #[test]
    fn property_syntax() {
        let one = |kind| SyntaxPart { kind, list: SyntaxList::One };
        assert!(parse_syntax("*").unwrap().is_universal());
        assert_eq!(parse_syntax("<length>").unwrap().types, [one(SyntaxKind::Length)]);
        assert_eq!(
            parse_syntax("<color># | <length>+ | <angle>").unwrap().types,
            [SyntaxPart { kind: SyntaxKind::Color, list: SyntaxList::Commas }, SyntaxPart { kind: SyntaxKind::Length, list: SyntaxList::Spaces }, one(SyntaxKind::Angle)]
        );
        assert!(parse_syntax("<image>").is_err());
        assert!(parse_syntax("auto | <length>").is_err(), "keywords are not supported");
        assert!(parse_syntax("<length> <color>").is_err());
        let d = |name: &str, value: &str| Declaration { name: name.to_string(), value: value.to_string(), important: false, pos: Pos::default() };
        let px = |_: &Syntax, v: &str| v.ends_with("px");
        let rule = |init: &str, check| property_rule("--x", &[d("syntax", "'<length>'"), d("inherits", "false"), d("initial-value", init)], Pos::default(), check);
        assert!(rule("4px", Some(px)).is_ok());
        assert!(rule("red", Some(px)).unwrap_err().message.contains("does not fit"));
        assert!(rule("red", None).is_ok(), "without the engine's check the value is not read");
        assert!(rule("var(--y)", None).unwrap_err().message.contains("var()"));
    }
}
