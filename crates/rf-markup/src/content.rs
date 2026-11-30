//! The `content` of `::before`, `::after` and `::marker` (CSS Generated
//! Content 3): strings, `attr()`, `counter()`, `counters()`, the quote
//! keywords, images (`url()` and gradients) and the alternative text
//! after a `/`.

use crate::counter_style::CounterStyles;

/// One part of a `content` value.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentPart {
    /// A string, with its escapes read.
    Text(String),
    /// `attr(name)` or `attr(name, "fallback")`.
    Attr { name: String, fallback: Option<String> },
    /// `counter(name[, style])`.
    Counter { name: String, style: String },
    /// `counters(name, "separator"[, style])`.
    Counters { name: String, separator: String, style: String },
    OpenQuote,
    CloseQuote,
    NoOpenQuote,
    NoCloseQuote,
    /// `url(...)`: the address, without quotes.
    Url(String),
    /// `linear-gradient(...)` and the other gradients, as written.
    Gradient(String),
}

/// A `content` value that shows something.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Content {
    pub parts: Vec<ContentPart>,
    /// The text after `/`: what screen readers say in place of the
    /// content. `Some(empty)`: say nothing (a drawn mark).
    pub alt: Option<Vec<ContentPart>>,
}

/// What a part of shown content is.
#[derive(Clone, Debug, PartialEq)]
pub enum ContentItem {
    Text(String),
    /// A picture: a `url()` address.
    Url(String),
    /// A picture: a gradient, as written.
    Gradient(String),
}

/// What `counter()` and `counters()` in a `content` value read: the
/// values of the counter `name` in scope, the outer one first (empty when
/// none is).
pub type CounterValues<'a> = &'a dyn Fn(&str) -> Vec<i64>;

/// What a `content` value is read with.
#[derive(Clone, Copy)]
pub struct ContentEnv<'a> {
    /// The value of an attribute of the element.
    pub attr: &'a dyn Fn(&str) -> Option<String>,
    /// The counters in scope. `None`: a value with counters shows nothing.
    pub counters: Option<CounterValues<'a>>,
    /// The `@counter-style` rules (`None`: only the built-in styles).
    pub styles: Option<&'a CounterStyles>,
    /// The quotation marks (`quotes`), the outer pair first. `None`: a
    /// value with quotes shows nothing.
    pub quotes: Option<&'a [(String, String)]>,
    /// The quote depth before this value (see [`Content::quote_steps`]).
    pub depth: u32,
}

/// The pairs of quotation marks of `quotes: auto` for a language (`lang`,
/// as `en-US`): the outer pair first. English marks for an unknown one.
pub fn language_quotes(lang: &str) -> [(&'static str, &'static str); 2] {
    let lang = lang.trim().to_ascii_lowercase();
    let main = lang.split(['-', '_']).next().unwrap_or("");
    const EN: [(&str, &str); 2] = [("\u{201C}", "\u{201D}"), ("\u{2018}", "\u{2019}")];
    const GUILLEMETS: [(&str, &str); 2] = [("\u{AB}", "\u{BB}"), ("\u{201C}", "\u{201D}")];
    const LOW: [(&str, &str); 2] = [("\u{201E}", "\u{201C}"), ("\u{201A}", "\u{2018}")];
    const CORNER: [(&str, &str); 2] = [("\u{300C}", "\u{300D}"), ("\u{300E}", "\u{300F}")];
    match main {
        "de" | "cs" | "sk" | "sl" | "lt" | "is" | "bg" | "hr" | "et" => LOW,
        "fr" => [("\u{AB}", "\u{BB}"), ("\u{2039}", "\u{203A}")],
        "ru" | "uk" | "be" => [("\u{AB}", "\u{BB}"), ("\u{201E}", "\u{201C}")],
        "es" | "it" | "pt" | "ca" | "el" | "nb" | "no" | "nn" | "fa" | "ar" | "hy" => GUILLEMETS,
        "pl" | "ro" | "hu" => [("\u{201E}", "\u{201D}"), ("\u{AB}", "\u{BB}")],
        "sv" | "fi" => [("\u{201D}", "\u{201D}"), ("\u{2019}", "\u{2019}")],
        "da" => [("\u{BB}", "\u{AB}"), ("\u{203A}", "\u{2039}")],
        "he" => [("\u{201D}", "\u{201D}"), ("\u{2019}", "\u{2019}")],
        "ja" => CORNER,
        "zh" if lang.contains("tw") || lang.contains("hk") || lang.contains("hant") => CORNER,
        _ => EN,
    }
}

/// Read a `quotes` value: `auto` (the marks of `lang`), `none` (no
/// marks), or pairs of strings. `None` for a value that is not one.
pub fn parse_quotes(value: &str, lang: &str) -> Option<Vec<(String, String)>> {
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("auto") || v.eq_ignore_ascii_case("match-parent") {
        return Some(language_quotes(lang).iter().map(|(a, b)| (a.to_string(), b.to_string())).collect());
    }
    if v.eq_ignore_ascii_case("none") {
        return Some(Vec::new());
    }
    let mut strings = Vec::new();
    let mut rest = v;
    while !rest.is_empty() {
        let (s, after) = string_at(rest)?;
        strings.push(s);
        rest = after.trim_start();
    }
    if strings.is_empty() || strings.len() % 2 != 0 {
        return None;
    }
    Some(strings.chunks(2).map(|p| (p[0].clone(), p[1].clone())).collect())
}

/// Read a `content` value. `None` for `none`, `normal` and what cannot be
/// read: no generated node.
pub fn parse_content(value: &str) -> Option<Content> {
    let v = value.trim();
    if v.is_empty() || v.eq_ignore_ascii_case("none") || v.eq_ignore_ascii_case("normal") {
        return None;
    }
    let (main, alt) = match split_slash(v) {
        Some(at) => (&v[..at], Some(&v[at + 1..])),
        None => (v, None),
    };
    let parts = parse_parts(main, true)?;
    if parts.is_empty() {
        return None;
    }
    let alt = match alt {
        Some(a) => Some(parse_parts(a, false)?),
        None => None,
    };
    Some(Content { parts, alt })
}

/// The byte place of a `/` outside strings and brackets.
fn split_slash(v: &str) -> Option<usize> {
    let (mut depth, mut quote) = (0u32, None);
    let mut chars = v.char_indices();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                chars.next();
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            (None, '/') if depth == 0 => return Some(i),
            _ => {}
        }
    }
    None
}

/// A quoted string at the start of `s` (escapes read) and the text after it.
pub(crate) fn string_at(s: &str) -> Option<(String, &str)> {
    let first = s.chars().next().filter(|c| *c == '"' || *c == '\'')?;
    let mut out = String::new();
    let mut chars = s[1..].char_indices();
    while let Some((i, ch)) = chars.next() {
        if ch == first {
            return Some((out, &s[1 + i + 1..]));
        }
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        // an escape: up to six hex digits (and one space), or the next char
        let tail = &s[1 + i + 1..];
        let hex = tail.chars().take(6).take_while(char::is_ascii_hexdigit).count();
        if hex == 0 {
            if let Some((_, c)) = chars.next().filter(|(_, c)| *c != '\n') {
                out.push(c);
            }
            continue;
        }
        out.push(u32::from_str_radix(&tail[..hex], 16).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}'));
        let space = tail[hex..].starts_with(' ') as usize;
        for _ in 0..hex + space {
            chars.next();
        }
    }
    None
}

/// The arguments of a function from just after its `(`: split at the
/// commas outside quotes and brackets, and the place of the `)`.
pub(crate) fn split_args(s: &str) -> Option<(Vec<&str>, usize)> {
    let (mut args, mut start, mut depth, mut quote) = (Vec::new(), 0, 0u32, None);
    let mut chars = s.char_indices();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some(_), '\\') => {
                chars.next();
            }
            (Some(q), c) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '(') => depth += 1,
            (None, ')') if depth == 0 => {
                args.push(&s[start..i]);
                return Some((args, i));
            }
            (None, ')') => depth -= 1,
            (None, ',') if depth == 0 => {
                args.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    None
}

/// `rest` starts with `name(` (any case): the length of `name(`.
fn starts_fn(rest: &str, name: &str) -> Option<usize> {
    let n = name.len();
    (rest.as_bytes().get(..n).is_some_and(|b| b.eq_ignore_ascii_case(name.as_bytes())) && rest.as_bytes().get(n) == Some(&b'(')).then_some(n + 1)
}

const GRADIENTS: [&str; 6] = ["linear-gradient", "radial-gradient", "conic-gradient", "repeating-linear-gradient", "repeating-radial-gradient", "repeating-conic-gradient"];

/// The parts of a content list. `images`: pictures and quotes may be in
/// it (not in the alternative text).
fn parse_parts(v: &str, images: bool) -> Option<Vec<ContentPart>> {
    let mut out = Vec::new();
    let mut rest = v.trim();
    while !rest.is_empty() {
        if rest.starts_with(['"', '\'']) {
            let (s, after) = string_at(rest)?;
            out.push(ContentPart::Text(s));
            rest = after.trim_start();
            continue;
        }
        if let Some(open) = starts_fn(rest, "attr") {
            let (args, close) = split_args(&rest[open..])?;
            let name = args.first()?.trim();
            if name.is_empty() || args.len() > 2 || name.contains(char::is_whitespace) {
                return None;
            }
            let fallback = match args.get(1).map(|f| f.trim()) {
                Some(f) if f.starts_with(['"', '\'']) => Some(string_at(f).filter(|(_, after)| after.trim().is_empty())?.0),
                Some(f) => Some(f.to_string()),
                None => None,
            };
            out.push(ContentPart::Attr { name: name.to_string(), fallback });
            rest = rest[open + close + 1..].trim_start();
            continue;
        }
        if let Some((all, open)) = [(true, "counters"), (false, "counter")].into_iter().find_map(|(all, n)| starts_fn(rest, n).map(|o| (all, o))) {
            let (args, close) = split_args(&rest[open..])?;
            let name = args.first()?.trim();
            if name.is_empty() || name.contains(char::is_whitespace) || args.len() > if all { 3 } else { 2 } {
                return None;
            }
            let style = |a: Option<&&str>| a.map_or("decimal", |s| s.trim()).to_string();
            out.push(if all {
                let sep = args.get(1)?.trim();
                let (separator, after) = string_at(sep)?;
                if !after.trim().is_empty() {
                    return None;
                }
                ContentPart::Counters { name: name.to_string(), separator, style: style(args.get(2)) }
            } else {
                ContentPart::Counter { name: name.to_string(), style: style(args.get(1)) }
            });
            rest = rest[open + close + 1..].trim_start();
            continue;
        }
        if images && let Some(open) = starts_fn(rest, "url") {
            let close = rest[open..].find(')')?;
            let inner = rest[open..open + close].trim();
            let url = match inner.chars().next() {
                Some('"' | '\'') => string_at(inner).filter(|(_, after)| after.trim().is_empty())?.0,
                _ => inner.to_string(),
            };
            if url.is_empty() {
                return None;
            }
            out.push(ContentPart::Url(url));
            rest = rest[open + close + 1..].trim_start();
            continue;
        }
        if images && let Some(open) = GRADIENTS.iter().find_map(|g| starts_fn(rest, g)) {
            let (_, close) = split_args(&rest[open..])?;
            out.push(ContentPart::Gradient(rest[..open + close + 1].to_string()));
            rest = rest[open + close + 1..].trim_start();
            continue;
        }
        // a keyword
        let end = rest.find(|c: char| c.is_whitespace() || c == '"' || c == '\'').unwrap_or(rest.len());
        let word = &rest[..end];
        let part = match word.to_ascii_lowercase().as_str() {
            "open-quote" if images => ContentPart::OpenQuote,
            "close-quote" if images => ContentPart::CloseQuote,
            "no-open-quote" if images => ContentPart::NoOpenQuote,
            "no-close-quote" if images => ContentPart::NoCloseQuote,
            _ => return None,
        };
        out.push(part);
        rest = rest[end..].trim_start();
    }
    Some(out)
}

impl Content {
    /// True when it shows counters (`counter()`, `counters()`), also in
    /// the alternative text.
    pub fn uses_counters(&self) -> bool {
        self.parts.iter().chain(self.alt.iter().flatten()).any(|p| matches!(p, ContentPart::Counter { .. } | ContentPart::Counters { .. }))
    }

    /// True when it has a quote keyword.
    pub fn uses_quotes(&self) -> bool {
        self.parts.iter().any(|p| matches!(p, ContentPart::OpenQuote | ContentPart::CloseQuote | ContentPart::NoOpenQuote | ContentPart::NoCloseQuote))
    }

    /// True when it shows a picture.
    pub fn has_images(&self) -> bool {
        self.parts.iter().any(|p| matches!(p, ContentPart::Url(_) | ContentPart::Gradient(_)))
    }

    /// What its quote keywords do to the quote depth, in order: 1 for
    /// `open-quote` and `no-open-quote`, -1 for `close-quote` and
    /// `no-close-quote`. A step down at depth 0 does nothing (see
    /// [`quote_step`]).
    pub fn quote_steps(&self) -> impl Iterator<Item = i8> + '_ {
        self.parts.iter().filter_map(|p| match p {
            ContentPart::OpenQuote | ContentPart::NoOpenQuote => Some(1),
            ContentPart::CloseQuote | ContentPart::NoCloseQuote => Some(-1),
            _ => None,
        })
    }

    /// What it shows: text and pictures, in order (text next to text is
    /// joined), and the alternative text. `None` when a part cannot be
    /// shown with `env` (counters or quotes without their values).
    pub fn eval(&self, env: &ContentEnv) -> Option<(Vec<ContentItem>, Option<String>)> {
        let mut depth = env.depth;
        let items = eval_parts(&self.parts, env, &mut depth)?;
        let alt = match &self.alt {
            Some(parts) => {
                let mut d = env.depth;
                let list = eval_parts(parts, env, &mut d)?;
                Some(list.into_iter().map(|i| if let ContentItem::Text(t) = i { t } else { String::new() }).collect())
            }
            None => None,
        };
        Some((items, alt))
    }
}

/// One quote step at `depth`: the new depth. A step down at 0 does nothing.
pub fn quote_step(depth: u32, step: i8) -> u32 {
    if step > 0 { depth.saturating_add(1) } else { depth.saturating_sub(1) }
}

fn eval_parts(parts: &[ContentPart], env: &ContentEnv, depth: &mut u32) -> Option<Vec<ContentItem>> {
    let mut out: Vec<ContentItem> = Vec::new();
    let mut text = String::new();
    let style_text = |n: i64, style: &str| match env.styles {
        Some(s) => s.text(n, style),
        None => CounterStyles::default().text(n, style),
    };
    for p in parts {
        match p {
            ContentPart::Text(s) => text.push_str(s),
            ContentPart::Attr { name, fallback } => text.push_str(&(env.attr)(name).or_else(|| fallback.clone()).unwrap_or_default()),
            ContentPart::Counter { name, style } => {
                let values = (env.counters?)(name);
                text.push_str(&style_text(values.last().copied().unwrap_or(0), style));
            }
            ContentPart::Counters { name, separator, style } => {
                let values = (env.counters?)(name);
                let list: Vec<String> = if values.is_empty() { vec![style_text(0, style)] } else { values.iter().map(|&n| style_text(n, style)).collect() };
                text.push_str(&list.join(separator));
            }
            ContentPart::OpenQuote | ContentPart::CloseQuote | ContentPart::NoOpenQuote | ContentPart::NoCloseQuote => {
                let quotes = env.quotes?;
                let open = matches!(p, ContentPart::OpenQuote | ContentPart::NoOpenQuote);
                if !open && *depth == 0 {
                    continue;
                }
                let before = *depth;
                *depth = quote_step(*depth, if open { 1 } else { -1 });
                // (an open quote uses the pair of the depth before it, a close
                // quote the pair of the depth after it: the same pair)
                let level = if open { before } else { *depth } as usize;
                if matches!(p, ContentPart::OpenQuote | ContentPart::CloseQuote)
                    && let Some(pair) = quotes.get(level.min(quotes.len().saturating_sub(1)))
                {
                    text.push_str(if open { &pair.0 } else { &pair.1 });
                }
            }
            ContentPart::Url(u) | ContentPart::Gradient(u) => {
                if !text.is_empty() {
                    out.push(ContentItem::Text(std::mem::take(&mut text)));
                }
                out.push(if matches!(p, ContentPart::Url(_)) { ContentItem::Url(u.clone()) } else { ContentItem::Gradient(u.clone()) });
            }
        }
    }
    if !text.is_empty() || out.is_empty() {
        out.push(ContentItem::Text(text));
    }
    Some(out)
}

/// The text a `content` value shows: strings (with `\201C` style escapes)
/// and `attr(name)` joined together. `attr` gives the value of an
/// attribute of the element. `None` for `none`, `normal`, a value with
/// counters, quotes or pictures, and anything that cannot be read. See
/// [`content_text_with`] for counters and [`parse_content`] for all of it.
pub fn content_text(value: &str, attr: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    content_text_with(value, attr, None)
}

/// True when a `content` value uses `counter()` or `counters()`.
pub fn content_uses_counters(value: &str) -> bool {
    value.as_bytes().windows(8).any(|w| w.eq_ignore_ascii_case(b"counter("))
        || value.as_bytes().windows(9).any(|w| w.eq_ignore_ascii_case(b"counters("))
}

/// True when a `content` value may use a quote keyword (`open-quote` and
/// the others).
pub fn content_uses_quotes(value: &str) -> bool {
    value.as_bytes().windows(6).any(|w| w.eq_ignore_ascii_case(b"-quote"))
}

/// [`content_text`] with counters: `counter(name[, style])` writes the
/// innermost value of the counter in a counter style (see
/// [`crate::counter_text`]; no counter in scope is 0), and
/// `counters(name, "separator"[, style])` all values, outer first, joined
/// by the separator. Without `counters` a value with them shows nothing
/// (None). A value with a picture or a quote shows nothing either.
pub fn content_text_with(value: &str, attr: &dyn Fn(&str) -> Option<String>, counters: Option<CounterValues>) -> Option<String> {
    let content = parse_content(value)?;
    let env = ContentEnv { attr, counters, styles: None, quotes: None, depth: 0 };
    match content.eval(&env)?.0.as_slice() {
        [ContentItem::Text(t)] => Some(t.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(v: &str, depth: u32, quotes: &[(String, String)]) -> Option<String> {
        let c = parse_content(v)?;
        let env = ContentEnv { attr: &|_| None, counters: Some(&|_| vec![2]), styles: None, quotes: Some(quotes), depth };
        match c.eval(&env)?.0.as_slice() {
            [ContentItem::Text(t)] => Some(t.clone()),
            _ => None,
        }
    }

    #[test]
    fn quotes_follow_the_depth() {
        let q = parse_quotes("'<<' '>>' '<' '>'", "").unwrap();
        assert_eq!(text("open-quote", 0, &q).as_deref(), Some("<<"));
        assert_eq!(text("open-quote", 1, &q).as_deref(), Some("<"));
        assert_eq!(text("open-quote", 5, &q).as_deref(), Some("<"), "deeper: the last pair");
        assert_eq!(text("close-quote", 1, &q).as_deref(), Some(">>"));
        assert_eq!(text("close-quote", 2, &q).as_deref(), Some(">"));
        assert_eq!(text("close-quote", 0, &q).as_deref(), Some(""), "nothing to close");
        assert_eq!(text("open-quote 'a' open-quote 'b' close-quote close-quote", 0, &q).as_deref(), Some("<<a<b>>>"));
        assert_eq!(text("no-open-quote open-quote", 0, &q).as_deref(), Some("<"));
        assert_eq!(text("open-quote", 0, &[]).as_deref(), Some(""), "quotes: none");
        let c = parse_content("open-quote no-close-quote close-quote").unwrap();
        assert_eq!(c.quote_steps().collect::<Vec<_>>(), [1, -1, -1]);
        assert_eq!(content_text("open-quote", &|_| None), None, "without quotes: no text");
    }

    #[test]
    fn quotes_values() {
        assert_eq!(parse_quotes("none", "en"), Some(vec![]));
        assert_eq!(parse_quotes("auto", "de-AT").unwrap()[0], ("\u{201E}".to_string(), "\u{201C}".to_string()));
        assert_eq!(parse_quotes("auto", "").unwrap()[0], ("\u{201C}".to_string(), "\u{201D}".to_string()));
        assert_eq!(parse_quotes("auto", "zh-Hant").unwrap()[0].0, "\u{300C}");
        assert_eq!(parse_quotes("'a' 'b' \"c\" 'd'", "").unwrap(), vec![("a".into(), "b".into()), ("c".into(), "d".into())]);
        assert_eq!(parse_quotes("'a'", ""), None, "pairs only");
        assert_eq!(parse_quotes("a b", ""), None);
    }

    #[test]
    fn pictures_and_alternative_text() {
        let c = parse_content("url(\"a b.png\") 'x' linear-gradient(red, rgb(0 0 255)) / 'Note: ' attr(t)").unwrap();
        assert_eq!(c.parts, vec![ContentPart::Url("a b.png".into()), ContentPart::Text("x".into()), ContentPart::Gradient("linear-gradient(red, rgb(0 0 255))".into())]);
        assert!(c.has_images());
        let env = ContentEnv { attr: &|n| (n == "t").then(|| "hi".to_string()), counters: None, styles: None, quotes: None, depth: 0 };
        let (items, alt) = c.eval(&env).unwrap();
        assert_eq!(items, vec![ContentItem::Url("a b.png".into()), ContentItem::Text("x".into()), ContentItem::Gradient("linear-gradient(red, rgb(0 0 255))".into())]);
        assert_eq!(alt.as_deref(), Some("Note: hi"));
        assert_eq!(parse_content("url(a/b.png)").unwrap().alt, None, "a slash in url() is part of it");
        assert_eq!(parse_content("'\u{2605}' / ''").unwrap().alt, Some(vec![ContentPart::Text(String::new())]));
        assert!(parse_content("'a' / url(x.png)").is_none(), "no picture in the alternative text");
        assert!(parse_content("image-set(a.png 1x)").is_none());
        assert!(parse_content("url()").is_none());
        assert!(parse_content("'a' /").is_none() || parse_content("'a' /").unwrap().alt == Some(vec![]));
    }

    #[test]
    fn counters_and_text() {
        let values = |name: &str| if name == "a" { vec![1, 2, 3] } else { Vec::new() };
        let text = |v: &str| content_text_with(v, &|_| None, Some(&values));
        assert_eq!(text("counter(a) '. '").as_deref(), Some("3. "));
        assert_eq!(text("counters(a, '.', upper-roman)").as_deref(), Some("I.II.III"));
        assert_eq!(text("counter(a, symbols(cyclic '*' '+'))").as_deref(), Some("*"));
        assert_eq!(text("counter(a"), None);
        assert_eq!(text("url(x.png)"), None, "a picture is no text");
        assert!(content_uses_quotes("'x' close-quote"));
        assert!(!content_uses_quotes("'x' counter(a)"));
    }
}
