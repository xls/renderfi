//! `@counter-style` (CSS Counter Styles 3) and `symbols()`: the counter
//! styles of a sheet, used by `list-style-type`, `::marker`, `counter()`
//! and `counters()`.
//!
//! Without a rule nothing here runs: the built-in styles keep their fast
//! path ([`crate::counter_text`]).

use crate::counters::counter_text;

/// The `system` of an `@counter-style` rule.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CounterSystem {
    Cyclic,
    Numeric,
    Alphabetic,
    Symbolic,
    Additive,
    /// `fixed` with the number of the first symbol (1 when not written).
    Fixed(i64),
    /// `extends name`: the system and symbols of another style.
    Extends(String),
}

/// One `@counter-style name { ... }` rule. A descriptor that is not
/// written is `None`: the default, or the value of the style it extends.
#[derive(Clone, Debug, PartialEq)]
pub struct CounterStyle {
    pub name: String,
    pub system: CounterSystem,
    pub symbols: Vec<String>,
    /// `additive-symbols`: (weight, symbol), the biggest weight first.
    pub additive: Vec<(i64, String)>,
    /// `negative`: the text before and after a negative number.
    pub negative: Option<(String, String)>,
    pub prefix: Option<String>,
    pub suffix: Option<String>,
    /// `range`: the ranges (both ends in) the style is used for.
    /// `Some(empty)`: `auto`.
    pub range: Option<Vec<(i64, i64)>>,
    /// `pad`: the least number of symbols, and the symbol that fills.
    pub pad: Option<(usize, String)>,
    pub fallback: Option<String>,
    pub pos: crate::Pos,
    /// The conditions of the `@import` that brought the rule ([`crate::Gate`]).
    pub when: Option<std::sync::Arc<crate::Gate>>,
}

/// A style with every descriptor known (an `extends` followed).
#[derive(Clone, Debug, PartialEq)]
struct Full {
    system: CounterSystem,
    symbols: Vec<String>,
    additive: Vec<(i64, String)>,
    negative: (String, String),
    prefix: String,
    suffix: String,
    /// Empty: the system's own range (`auto`).
    range: Vec<(i64, i64)>,
    pad: (usize, String),
    fallback: String,
}

impl Full {
    fn new(system: CounterSystem, symbols: Vec<String>, suffix: &str) -> Full {
        Full { system, symbols, additive: Vec::new(), negative: ("-".into(), String::new()), prefix: String::new(), suffix: suffix.into(), range: Vec::new(), pad: (0, String::new()), fallback: "decimal".into() }
    }
}

/// The most symbols a counter style writes for one number (`symbolic`
/// and `additive` repeat symbols, `pad` fills): a bigger number goes to
/// the fallback style.
const MAX_SYMBOLS: usize = 64;

/// The names an `@counter-style` rule cannot have.
const RESERVED: [&str; 13] = ["none", "inherit", "initial", "unset", "default", "revert", "revert-layer", "decimal", "disc", "square", "circle", "disclosure-open", "disclosure-closed"];

/// The `@counter-style` rules of the sheets, by name (a later rule of a
/// name wins). Without rules only the built-in styles are known.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CounterStyles {
    styles: rf_util::FastMap<String, Full>,
}

impl CounterStyles {
    /// The styles of `rules`, in order. An `extends` of an unknown style,
    /// or a loop of them, extends `decimal`, as in CSS.
    pub fn new<'a>(rules: impl IntoIterator<Item = &'a CounterStyle>) -> CounterStyles {
        let mut by_name: rf_util::FastMap<&str, &CounterStyle> = rf_util::FastMap::default();
        for r in rules {
            by_name.insert(&r.name, r);
        }
        let mut styles = rf_util::FastMap::default();
        for (&name, &rule) in &by_name {
            // the extends chain, from this rule to the first that is no extends
            let mut chain = vec![rule];
            let mut base = None;
            while let CounterSystem::Extends(other) = &chain.last().expect("a rule").system {
                match by_name.get(other.as_str()) {
                    Some(r) if !chain.iter().any(|c| std::ptr::eq(*c, *r)) && chain.len() < 32 => chain.push(r),
                    // (a loop)
                    Some(_) => {
                        base = builtin("decimal");
                        break;
                    }
                    None => {
                        base = builtin(other).or_else(|| builtin(&other.to_ascii_lowercase())).or_else(|| builtin("decimal"));
                        break;
                    }
                }
            }
            let mut full = base.unwrap_or_else(|| Full::new(CounterSystem::Numeric, Vec::new(), ". "));
            for r in chain.iter().rev() {
                if !matches!(r.system, CounterSystem::Extends(_)) {
                    full = Full { additive: r.additive.clone(), ..Full::new(r.system.clone(), r.symbols.clone(), ". ") };
                }
                if let Some(n) = &r.negative {
                    full.negative = n.clone();
                }
                if let Some(p) = &r.prefix {
                    full.prefix = p.clone();
                }
                if let Some(x) = &r.suffix {
                    full.suffix = x.clone();
                }
                if let Some(range) = &r.range {
                    full.range = range.clone();
                }
                if let Some(p) = &r.pad {
                    full.pad = p.clone();
                }
                if let Some(f) = &r.fallback {
                    full.fallback = f.clone();
                }
            }
            styles.insert(name.to_string(), full);
        }
        CounterStyles { styles }
    }

    /// True when there are no rules.
    pub fn is_empty(&self) -> bool {
        self.styles.is_empty()
    }

    /// `n` in the counter style `style` (a name or `symbols()`), without
    /// its prefix and suffix: what `counter()` shows.
    pub fn text(&self, n: i64, style: &str) -> String {
        let style = style.trim();
        if self.styles.is_empty() && !is_symbols_fn(style) {
            return counter_text(n, style);
        }
        match self.find(style) {
            Some(full) => self.represent(n, &full, 0),
            None => counter_text(n, style),
        }
    }

    /// The marker of a list item numbered `n` with `list-style-type:
    /// style`: the prefix, the number and the suffix of the counter style
    /// (`3. `, `• `); a string as it is; None for `none`. An unknown style
    /// is `decimal`.
    pub fn marker(&self, n: i64, style: &str) -> Option<String> {
        let s = style.trim();
        if s.eq_ignore_ascii_case("none") {
            return None;
        }
        if s.starts_with(['"', '\'']) {
            return Some(crate::content::string_at(s).map_or_else(|| s.trim_matches(['"', '\'']).to_string(), |(t, _)| t));
        }
        let full = self.find(s).unwrap_or_else(|| builtin("decimal").expect("decimal is built in"));
        Some(format!("{}{}{}", full.prefix, self.represent(n, &full, 0), full.suffix))
    }

    /// The style named `name`: a rule first, then a built-in style, or an
    /// anonymous `symbols()` style.
    fn find(&self, name: &str) -> Option<Full> {
        if is_symbols_fn(name) {
            return symbols_fn(name);
        }
        if let Some(f) = self.styles.get(name) {
            return Some(f.clone());
        }
        // (the built-in names are not case sensitive)
        let lower = name.to_ascii_lowercase();
        builtin(&lower)
    }

    /// `n` in `style`, or in its fallback style when the style cannot show it.
    fn represent(&self, n: i64, style: &Full, depth: u32) -> String {
        let fall = || match self.find(&style.fallback).filter(|_| depth < 8) {
            Some(f) => self.represent(n, &f, depth + 1),
            None => n.to_string(),
        };
        if !in_range(n, style) {
            return fall();
        }
        let negative = n < 0 && matches!(style.system, CounterSystem::Symbolic | CounterSystem::Alphabetic | CounterSystem::Numeric | CounterSystem::Additive);
        let value = if negative { (n as i128).abs() } else { n as i128 };
        let Some(mut text) = initial(value, style) else { return fall() };
        // the pad counts the negative sign too
        let sign = if negative { style.negative.0.chars().count() + style.negative.1.chars().count() } else { 0 };
        let len = text.chars().count() + sign;
        if style.pad.0 > len && !style.pad.1.is_empty() {
            text.insert_str(0, &style.pad.1.repeat(style.pad.0 - len));
        }
        if negative {
            text = format!("{}{text}{}", style.negative.0, style.negative.1);
        }
        text
    }
}

fn is_symbols_fn(s: &str) -> bool {
    s.get(..8).is_some_and(|h| h.eq_ignore_ascii_case("symbols("))
}

/// `n` is in the range of `style` (its own, or the system's for `auto`).
fn in_range(n: i64, style: &Full) -> bool {
    if style.range.is_empty() {
        return match style.system {
            CounterSystem::Alphabetic | CounterSystem::Symbolic => n >= 1,
            CounterSystem::Additive => n >= 0,
            _ => true,
        };
    }
    style.range.iter().any(|&(a, b)| a <= n && n <= b)
}

/// The text of `n` in the system of `style` (`n` is 0 or more for the
/// systems with a negative sign). None when the system cannot show it.
fn initial(n: i128, style: &Full) -> Option<String> {
    let sym = &style.symbols;
    let len = sym.len() as i128;
    let digits = |mut n: i128, bijective: bool| {
        let mut out = Vec::new();
        while n > 0 {
            if bijective {
                n -= 1;
            }
            out.push(sym[(n % len) as usize].as_str());
            n /= len;
        }
        out.iter().rev().copied().collect::<String>()
    };
    match &style.system {
        CounterSystem::Cyclic => (len > 0).then(|| sym[(n - 1).rem_euclid(len) as usize].clone()),
        CounterSystem::Fixed(first) => {
            let at = n - *first as i128;
            (0..len).contains(&at).then(|| sym[at as usize].clone())
        }
        CounterSystem::Symbolic => {
            if n < 1 || len == 0 {
                return None;
            }
            let times = (n - 1) / len + 1;
            (times <= MAX_SYMBOLS as i128).then(|| sym[((n - 1) % len) as usize].repeat(times as usize))
        }
        CounterSystem::Alphabetic => (n >= 1 && len >= 2).then(|| digits(n, true)),
        CounterSystem::Numeric if len < 2 => None,
        CounterSystem::Numeric if n == 0 => Some(sym[0].clone()),
        CounterSystem::Numeric => Some(digits(n, false)),
        CounterSystem::Additive => {
            if n == 0 {
                return style.additive.iter().find(|(w, _)| *w == 0).map(|(_, s)| s.clone());
            }
            let (mut n, mut out, mut count) = (n, String::new(), 0i128);
            for (w, s) in style.additive.iter().filter(|(w, _)| *w > 0) {
                let times = n / *w as i128;
                if times > 0 {
                    count += times;
                    if count > MAX_SYMBOLS as i128 {
                        return None;
                    }
                    out.push_str(&s.repeat(times as usize));
                    n -= times * *w as i128;
                }
                if n == 0 {
                    break;
                }
            }
            (n == 0).then_some(out)
        }
        CounterSystem::Extends(_) => None,
    }
}

/// The built-in counter styles as `@counter-style` rules write them
/// (for `extends`, `fallback` and markers).
fn builtin(name: &str) -> Option<Full> {
    let chars = |s: &str| s.chars().map(String::from).collect::<Vec<_>>();
    let roman = |upper: bool| {
        const PARTS: [(i64, &str); 13] = [(1000, "M"), (900, "CM"), (500, "D"), (400, "CD"), (100, "C"), (90, "XC"), (50, "L"), (40, "XL"), (10, "X"), (9, "IX"), (5, "V"), (4, "IV"), (1, "I")];
        let additive = PARTS.iter().map(|(w, s)| (*w, if upper { s.to_string() } else { s.to_lowercase() })).collect();
        Full { additive, range: vec![(1, 3999)], ..Full::new(CounterSystem::Additive, Vec::new(), ". ") }
    };
    Some(match name {
        "decimal" => Full::new(CounterSystem::Numeric, chars("0123456789"), ". "),
        "decimal-leading-zero" => Full { pad: (2, "0".into()), ..Full::new(CounterSystem::Numeric, chars("0123456789"), ". ") },
        "lower-alpha" | "lower-latin" => Full::new(CounterSystem::Alphabetic, chars("abcdefghijklmnopqrstuvwxyz"), ". "),
        "upper-alpha" | "upper-latin" => Full::new(CounterSystem::Alphabetic, chars("ABCDEFGHIJKLMNOPQRSTUVWXYZ"), ". "),
        "lower-greek" => Full::new(CounterSystem::Alphabetic, chars("αβγδεζηθικλμνξοπρστυφχψω"), ". "),
        "lower-roman" => roman(false),
        "upper-roman" => roman(true),
        "disc" => Full::new(CounterSystem::Cyclic, chars("\u{2022}"), " "),
        "circle" => Full::new(CounterSystem::Cyclic, chars("\u{25E6}"), " "),
        "square" => Full::new(CounterSystem::Cyclic, chars("\u{25AA}"), " "),
        "disclosure-open" => Full::new(CounterSystem::Cyclic, chars("\u{25BE}"), " "),
        "disclosure-closed" => Full::new(CounterSystem::Cyclic, chars("\u{25B8}"), " "),
        _ => return None,
    })
}

/// `symbols([cyclic | numeric | alphabetic | symbolic | fixed] <string>+)`:
/// an anonymous style. Its suffix is a space.
fn symbols_fn(s: &str) -> Option<Full> {
    let inner = s.get(8..)?.trim_end().strip_suffix(')')?.trim();
    let (system, rest) = match inner.split_once(char::is_whitespace) {
        Some((w, rest)) if !w.starts_with(['"', '\'']) => {
            let system = match w.to_ascii_lowercase().as_str() {
                "cyclic" => CounterSystem::Cyclic,
                "numeric" => CounterSystem::Numeric,
                "alphabetic" => CounterSystem::Alphabetic,
                "symbolic" => CounterSystem::Symbolic,
                "fixed" => CounterSystem::Fixed(1),
                _ => return None,
            };
            (system, rest)
        }
        _ => (CounterSystem::Symbolic, inner),
    };
    let symbols = symbol_list(rest, false)?;
    let need = if matches!(system, CounterSystem::Numeric | CounterSystem::Alphabetic) { 2 } else { 1 };
    (symbols.len() >= need).then(|| Full::new(system, symbols, " "))
}

/// Symbols separated by spaces: strings, and names too when `idents`.
fn symbol_list(v: &str, idents: bool) -> Option<Vec<String>> {
    let mut out = Vec::new();
    let mut rest = v.trim();
    while !rest.is_empty() {
        if rest.starts_with(['"', '\'']) {
            let (s, after) = crate::content::string_at(rest)?;
            out.push(s);
            rest = after.trim_start();
        } else {
            let end = rest.find(|c: char| c.is_whitespace() || c == '"' || c == '\'').unwrap_or(rest.len());
            let word = &rest[..end];
            if !idents || !is_ident(word) {
                return None;
            }
            out.push(word.to_string());
            rest = rest[end..].trim_start();
        }
    }
    Some(out)
}

fn is_ident(s: &str) -> bool {
    !s.is_empty() && !s.starts_with(|c: char| c.is_ascii_digit()) && !s.starts_with("--") && s.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii())
}

/// One symbol: a string or a name.
fn one_symbol(v: &str) -> Option<String> {
    match symbol_list(v, true)?.as_slice() {
        [one] => Some(one.clone()),
        _ => None,
    }
}

/// `<integer> <symbol>` in either order.
fn number_and_symbol(v: &str) -> Option<(i64, String)> {
    let v = v.trim();
    let (a, b) = v.split_once(char::is_whitespace)?;
    if let Ok(n) = a.parse::<i64>() {
        return Some((n, one_symbol(b)?));
    }
    let (sym, n) = v.rsplit_once(char::is_whitespace)?;
    Some((n.parse().ok()?, one_symbol(sym)?))
}

/// `@counter-style name { ... }`: check the name and read the
/// descriptors. An unknown descriptor goes to `warn`; a rule that cannot
/// be used is an error (the text).
pub(crate) fn counter_style_rule(prelude: &str, decls: &[crate::Declaration], pos: crate::Pos, warn: &mut dyn FnMut(crate::Pos, String)) -> Result<CounterStyle, String> {
    let name = prelude.trim();
    if !is_ident(name) {
        return Err(format!("'{name}' is not a name for @counter-style; write @counter-style name {{ system: cyclic; symbols: \"*\" }}"));
    }
    if RESERVED.iter().any(|r| name.eq_ignore_ascii_case(r)) {
        return Err(format!("@counter-style cannot be named '{name}': the name is a keyword or a style that cannot be changed; the rule was skipped"));
    }
    let mut style = CounterStyle { name: name.to_string(), system: CounterSystem::Symbolic, symbols: Vec::new(), additive: Vec::new(), negative: None, prefix: None, suffix: None, range: None, pad: None, fallback: None, pos, when: None };
    for d in decls {
        let v = d.value.trim();
        let bad = || format!("'{v}' is not a value of the @counter-style descriptor '{}'; the rule was skipped", d.name);
        match d.name.as_str() {
            "system" => {
                let words: Vec<&str> = v.split_whitespace().collect();
                let first = words.first().map(|w| w.to_ascii_lowercase()).unwrap_or_default();
                style.system = match (first.as_str(), &words[1..]) {
                    ("cyclic", []) => CounterSystem::Cyclic,
                    ("numeric", []) => CounterSystem::Numeric,
                    ("alphabetic", []) => CounterSystem::Alphabetic,
                    ("symbolic", []) => CounterSystem::Symbolic,
                    ("additive", []) => CounterSystem::Additive,
                    ("fixed", []) => CounterSystem::Fixed(1),
                    ("fixed", [n]) => CounterSystem::Fixed(n.parse().map_err(|_| bad())?),
                    ("extends", [n]) if is_ident(n) => CounterSystem::Extends(n.to_string()),
                    _ => return Err(bad()),
                };
            }
            "symbols" => style.symbols = symbol_list(v, true).filter(|s| !s.is_empty()).ok_or_else(bad)?,
            "additive-symbols" => {
                let list = crate::css::split_top_level(v, ',').into_iter().map(number_and_symbol).collect::<Option<Vec<_>>>().ok_or_else(bad)?;
                if list.is_empty() || list.iter().any(|(w, _)| *w < 0) || list.windows(2).any(|p| p[0].0 <= p[1].0) {
                    return Err(format!("'{v}' is not a value of 'additive-symbols': the weights are 0 or more and go down (10 X, 5 V, 1 I); the rule was skipped"));
                }
                style.additive = list;
            }
            "negative" => {
                style.negative = Some(match symbol_list(v, true).ok_or_else(bad)?.as_slice() {
                    [a] => (a.clone(), String::new()),
                    [a, b] => (a.clone(), b.clone()),
                    _ => return Err(bad()),
                });
            }
            "prefix" => style.prefix = Some(one_symbol(v).ok_or_else(bad)?),
            "suffix" => style.suffix = Some(one_symbol(v).ok_or_else(bad)?),
            "range" if v.eq_ignore_ascii_case("auto") => style.range = Some(Vec::new()),
            "range" => {
                let end = |s: &str, low: bool| if s.eq_ignore_ascii_case("infinite") { Some(if low { i64::MIN } else { i64::MAX }) } else { s.parse().ok() };
                let mut list = Vec::new();
                for item in v.split(',') {
                    match item.split_whitespace().collect::<Vec<_>>().as_slice() {
                        [a, b] => match (end(a, true), end(b, false)) {
                            (Some(a), Some(b)) if a <= b => list.push((a, b)),
                            _ => return Err(bad()),
                        },
                        _ => return Err(bad()),
                    }
                }
                style.range = Some(list);
            }
            "pad" => {
                let (n, sym) = number_and_symbol(v).filter(|(n, _)| *n >= 0).ok_or_else(bad)?;
                style.pad = Some(((n as usize).min(MAX_SYMBOLS), sym));
            }
            "fallback" if is_ident(v) => style.fallback = Some(v.to_string()),
            "fallback" => return Err(bad()),
            // (how a screen reader says the marker: renderfi gives it the text)
            "speak-as" => {}
            other => warn(d.pos, format!("unknown @counter-style descriptor '{other}' was skipped; known: system, symbols, additive-symbols, negative, prefix, suffix, range, pad, fallback, speak-as")),
        }
    }
    let n = style.symbols.len();
    let problem = match &style.system {
        CounterSystem::Cyclic | CounterSystem::Fixed(_) | CounterSystem::Symbolic if n == 0 => Some("needs symbols"),
        CounterSystem::Alphabetic | CounterSystem::Numeric if n < 2 => Some("needs two symbols or more"),
        CounterSystem::Additive if style.additive.is_empty() => Some("needs additive-symbols"),
        CounterSystem::Extends(_) if n > 0 || !style.additive.is_empty() => Some("'extends' takes no symbols and no additive-symbols"),
        _ => None,
    };
    match problem {
        Some(p) => Err(format!("@counter-style {name}: the system {p}; the rule was skipped")),
        None => Ok(style),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Declaration, Pos};

    fn rule(name: &str, decls: &[(&str, &str)]) -> Result<CounterStyle, String> {
        let decls: Vec<Declaration> = decls.iter().map(|(n, v)| Declaration { name: n.to_string(), value: v.to_string(), important: false, pos: Pos::default() }).collect();
        counter_style_rule(name, &decls, Pos::default(), &mut |_, m| panic!("{m}"))
    }

    fn styles(rules: &[CounterStyle]) -> CounterStyles {
        CounterStyles::new(rules)
    }

    fn all(s: &CounterStyles, style: &str, list: &[i64]) -> String {
        list.iter().map(|&n| s.text(n, style)).collect::<Vec<_>>().join(" ")
    }

    #[test]
    fn the_systems() {
        let s = styles(&[
            rule("cyc", &[("system", "cyclic"), ("symbols", "'*' '+'")]).unwrap(),
            rule("num", &[("system", "numeric"), ("symbols", "'0' '1'")]).unwrap(),
            rule("alpha", &[("system", "alphabetic"), ("symbols", "a b")]).unwrap(),
            rule("sym", &[("system", "symbolic"), ("symbols", "'*' '\u{2020}'")]).unwrap(),
            rule("fix", &[("system", "fixed 3"), ("symbols", "c d e")]).unwrap(),
            rule("add", &[("system", "additive"), ("additive-symbols", "10 X, 5 V, 1 I, 0 '-'")]).unwrap(),
        ]);
        assert_eq!(all(&s, "cyc", &[1, 2, 3, 0, -1]), "* + * + *");
        assert_eq!(all(&s, "num", &[0, 1, 2, 5, -3]), "0 1 10 101 -11");
        assert_eq!(all(&s, "alpha", &[1, 2, 3, 6, 0]), "a b aa bb 0", "0 is out of range: decimal");
        assert_eq!(all(&s, "sym", &[1, 2, 3, 4, 5]), "* \u{2020} ** \u{2020}\u{2020} ***");
        assert_eq!(all(&s, "fix", &[3, 5, 6, 2]), "c e 6 2");
        assert_eq!(all(&s, "add", &[0, 4, 27, -3]), "- IIII XXVII -3", "negative: out of the range of additive");
        assert_eq!(s.text(1_000_000, "sym"), "1000000", "too many symbols: the fallback");
    }

    #[test]
    fn the_descriptors() {
        let s = styles(&[
            rule("paren", &[("system", "extends decimal"), ("prefix", "'('"), ("suffix", "') '"), ("negative", "'(' ')'"), ("pad", "3 '0'")]).unwrap(),
            rule("small", &[("system", "cyclic"), ("symbols", "x"), ("range", "1 2, 5 infinite"), ("fallback", "upper-roman")]).unwrap(),
            rule("roman-x", &[("system", "extends lower-roman"), ("suffix", "'] '")]).unwrap(),
            rule("loop-a", &[("system", "extends loop-b")]).unwrap(),
            rule("loop-b", &[("system", "extends loop-a")]).unwrap(),
        ]);
        assert_eq!(s.text(7, "paren"), "007");
        assert_eq!(s.text(-7, "paren"), "(7)", "the pad counts the sign");
        assert_eq!(s.text(-75, "paren"), "(75)");
        assert_eq!(s.marker(7, "paren").as_deref(), Some("(007) "));
        assert_eq!(all(&s, "small", &[1, 2, 3, 4, 5, 9]), "x x III IV x x");
        assert_eq!(s.marker(4, "roman-x").as_deref(), Some("iv] "));
        assert_eq!(s.text(5000, "roman-x"), "5000", "the range of lower-roman");
        assert_eq!(s.text(12, "loop-a"), "12", "a loop extends decimal");
        assert_eq!(s.marker(3, "unknown").as_deref(), Some("3. "));
        assert_eq!(s.marker(3, "DISC").as_deref(), Some("\u{2022} "));
        assert_eq!(s.marker(3, "'> '").as_deref(), Some("> "));
        assert_eq!(s.marker(3, "none"), None);
    }

    #[test]
    fn symbols_function() {
        let s = CounterStyles::default();
        assert_eq!(s.text(2, "symbols(cyclic '*' '+')"), "+");
        assert_eq!(s.text(3, "symbols('a' 'b')"), "aa", "symbolic by default");
        assert_eq!(s.marker(2, "symbols(alphabetic 'x' 'y')").as_deref(), Some("y "));
        assert_eq!(s.text(2, "symbols(numeric 'x')"), "2", "numeric needs two symbols: decimal");
    }

    #[test]
    fn bad_rules() {
        assert!(rule("decimal", &[("system", "cyclic"), ("symbols", "x")]).is_err());
        assert!(rule("none", &[("system", "cyclic"), ("symbols", "x")]).is_err());
        assert!(rule("a", &[("system", "cyclic")]).unwrap_err().contains("needs symbols"));
        assert!(rule("a", &[("system", "numeric"), ("symbols", "x")]).is_err());
        assert!(rule("a", &[("system", "additive"), ("additive-symbols", "1 I, 5 V")]).is_err(), "the weights go down");
        assert!(rule("a", &[("system", "extends decimal"), ("symbols", "x")]).is_err());
        assert!(rule("a", &[("system", "cyclic"), ("symbols", "x"), ("range", "5 1")]).is_err());
        assert!(rule("a", &[("system", "cyclic"), ("symbols", "x"), ("pad", "-1 '0'")]).is_err());
        assert!(rule("2a", &[("system", "cyclic"), ("symbols", "x")]).is_err());
        assert_eq!(rule("a", &[("symbols", "x")]).unwrap().system, CounterSystem::Symbolic);
    }
}
