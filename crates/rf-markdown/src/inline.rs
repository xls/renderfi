//! Inline markup: emphasis, strong, strikethrough, code spans, links,
//! images, autolinks, hard breaks, backslash escapes and entities. The
//! emphasis rules are CommonMark's (delimiter runs, left and right
//! flanking, the rule of three).
//!
//! Math is not CommonMark: `$x^2$` is a formula in the line and
//! `$$x^2$$` one in display style, with the rules of pandoc that keep
//! prices like "$5 and $6" as text. Write `\$` for a dollar sign.

/// A piece of inline content.
#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String),
    Code(String),
    Emph(Vec<Inline>),
    Strong(Vec<Inline>),
    Strike(Vec<Inline>),
    Link { href: String, title: String, children: Vec<Inline> },
    Image { src: String, alt: String, title: String },
    /// TeX math: `$...$`, or `$$...$$` (`display`).
    Math { tex: String, display: bool },
    /// A hard line break (two spaces or `\` at the end of a line).
    Break,
    /// A line end inside a paragraph: shown as a space.
    SoftBreak,
}

/// The text of inlines without markup (an image's alt text, a heading's id).
pub fn plain(inlines: &[Inline]) -> String {
    let mut out = String::new();
    fn walk(list: &[Inline], out: &mut String) {
        for i in list {
            match i {
                Inline::Text(t) | Inline::Code(t) | Inline::Math { tex: t, .. } => out.push_str(t),
                Inline::Emph(c) | Inline::Strong(c) | Inline::Strike(c) | Inline::Link { children: c, .. } => walk(c, out),
                Inline::Image { alt, .. } => out.push_str(alt),
                Inline::Break | Inline::SoftBreak => out.push(' '),
            }
        }
    }
    walk(inlines, &mut out);
    out
}

#[derive(Debug)]
enum Tok {
    Text(String),
    /// A run of `*`, `_` or `~`: what is left of it, whether it can open
    /// and close, and its first length (for the rule of three).
    Delim { ch: u8, n: usize, open: bool, close: bool, orig: usize },
    Node(Inline),
    /// `[` or `![`; inactive inside a link (links do not nest).
    Bracket { image: bool, active: bool },
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_ascii() && !c.is_alphanumeric() && !c.is_whitespace())
}

/// Parse inline markup.
pub fn parse(text: &str) -> Vec<Inline> {
    let mut toks: Vec<Tok> = Vec::new();
    let mut buf = String::new();
    let flush = |buf: &mut String, toks: &mut Vec<Tok>| {
        if !buf.is_empty() {
            toks.push(Tok::Text(std::mem::take(buf)));
        }
    };
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        match c {
            b'\\' => {
                match b.get(i + 1) {
                    Some(b'\n') => {
                        flush(&mut buf, &mut toks);
                        toks.push(Tok::Node(Inline::Break));
                        i += 2;
                        while i < b.len() && b[i] == b' ' {
                            i += 1;
                        }
                    }
                    Some(&n) if n.is_ascii_punctuation() => {
                        buf.push(n as char);
                        i += 2;
                    }
                    _ => {
                        buf.push('\\');
                        i += 1;
                    }
                }
            }
            b'`' => {
                let run = b[i..].iter().take_while(|&&x| x == b'`').count();
                match find_code_end(b, i + run, run) {
                    Some(end) => {
                        flush(&mut buf, &mut toks);
                        toks.push(Tok::Node(Inline::Code(code_text(&text[i + run..end]))));
                        i = end + run;
                    }
                    None => {
                        buf.push_str(&text[i..i + run]);
                        i += run;
                    }
                }
            }
            b'$' => {
                let run = if b.get(i + 1) == Some(&b'$') { 2 } else { 1 };
                match find_math_end(b, i + run, run) {
                    Some(end) => {
                        flush(&mut buf, &mut toks);
                        toks.push(Tok::Node(Inline::Math { tex: text[i + run..end].trim().to_string(), display: run == 2 }));
                        i = end + run;
                    }
                    None => {
                        buf.push_str(&text[i..i + run]);
                        i += run;
                    }
                }
            }
            b'*' | b'_' | b'~' => {
                let run = b[i..].iter().take_while(|&&x| x == c).count();
                let before = text[..i].chars().next_back();
                let after = text[i + run..].chars().next();
                let space = |c: Option<char>| c.is_none_or(char::is_whitespace);
                let punct = |c: Option<char>| c.is_some_and(is_punct);
                let left = !space(after) && (!punct(after) || space(before) || punct(before));
                let right = !space(before) && (!punct(before) || space(after) || punct(after));
                let (open, close) = match c {
                    b'_' => (left && (!right || punct(before)), right && (!left || punct(after))),
                    b'~' if run > 2 => (false, false),
                    _ => (left, right),
                };
                flush(&mut buf, &mut toks);
                toks.push(Tok::Delim { ch: c, n: run, open, close, orig: run });
                i += run;
            }
            b'!' if b.get(i + 1) == Some(&b'[') => {
                flush(&mut buf, &mut toks);
                toks.push(Tok::Bracket { image: true, active: true });
                i += 2;
            }
            b'[' => {
                flush(&mut buf, &mut toks);
                toks.push(Tok::Bracket { image: false, active: true });
                i += 1;
            }
            b']' => {
                flush(&mut buf, &mut toks);
                i += 1;
                close_bracket(&mut toks, text, &mut i);
            }
            b'<' => match autolink(&text[i..]) {
                Some((href, shown, len)) => {
                    flush(&mut buf, &mut toks);
                    toks.push(Tok::Node(Inline::Link { href, title: String::new(), children: vec![Inline::Text(shown)] }));
                    i += len;
                }
                None => {
                    buf.push('<');
                    i += 1;
                }
            },
            b'&' => match entity(&text[i..]) {
                Some((s, len)) => {
                    buf.push_str(&s);
                    i += len;
                }
                None => {
                    buf.push('&');
                    i += 1;
                }
            },
            b'\n' => {
                // two spaces before a line end: a hard break; else a soft one
                let hard = buf.ends_with("  ");
                let trimmed = buf.trim_end_matches(' ').len();
                buf.truncate(trimmed);
                flush(&mut buf, &mut toks);
                toks.push(Tok::Node(if hard { Inline::Break } else { Inline::SoftBreak }));
                i += 1;
                while i < b.len() && b[i] == b' ' {
                    i += 1;
                }
            }
            _ => {
                let ch = text[i..].chars().next().unwrap();
                buf.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    flush(&mut buf, &mut toks);
    let mut out = emphasis(toks);
    // spaces at the end of the block are not shown
    if let Some(Inline::Text(t)) = out.last_mut() {
        let n = t.trim_end().len();
        t.truncate(n);
    }
    out
}

/// The end of a code span opened by `run` backticks: a run of exactly as many.
fn find_code_end(b: &[u8], from: usize, run: usize) -> Option<usize> {
    let mut j = from;
    while j < b.len() {
        if b[j] == b'`' {
            let n = b[j..].iter().take_while(|&&x| x == b'`').count();
            if n == run {
                return Some(j);
            }
            j += n;
        } else {
            j += 1;
        }
    }
    None
}

/// The end of math opened by `run` dollar signs at `from - run`. One
/// dollar: the formula starts and ends with a character that is not a
/// space, and no digit follows it (so "$5 and $6" is text). A backslash
/// keeps the next character (`\$` inside a formula).
fn find_math_end(b: &[u8], from: usize, run: usize) -> Option<usize> {
    if run == 1 && b.get(from).is_none_or(|c| c.is_ascii_whitespace()) {
        return None;
    }
    let mut j = from;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 1,
            b'$' if run == 2 && b.get(j + 1) == Some(&b'$') && j > from => return Some(j),
            b'$' if run == 1 => {
                let closes = !b[j - 1].is_ascii_whitespace() && !b.get(j + 1).is_some_and(u8::is_ascii_digit);
                return closes.then_some(j);
            }
            _ => {}
        }
        j += 1;
    }
    None
}

/// Code span content: line ends are spaces; one space at both ends is removed.
fn code_text(s: &str) -> String {
    let s = s.replace('\n', " ");
    if s.len() >= 2 && s.starts_with(' ') && s.ends_with(' ') && !s.trim().is_empty() { s[1..s.len() - 1].to_string() } else { s }
}

/// `]` was read at `*i - 1`: make a link or image if an inline
/// destination follows, else plain text.
fn close_bracket(toks: &mut Vec<Tok>, text: &str, i: &mut usize) {
    let Some(at) = toks.iter().rposition(|t| matches!(t, Tok::Bracket { .. })) else {
        toks.push(Tok::Text("]".into()));
        return;
    };
    let Tok::Bracket { image, active } = toks[at] else { unreachable!() };
    let target = if active { destination(&text[*i..]) } else { None };
    let Some((href, title, len)) = target else {
        toks[at] = Tok::Text(if image { "![" } else { "[" }.into());
        toks.push(Tok::Text("]".into()));
        return;
    };
    *i += len;
    let inner: Vec<Tok> = toks.drain(at + 1..).collect();
    toks.pop(); // the bracket
    let children = emphasis(inner);
    if image {
        toks.push(Tok::Node(Inline::Image { src: href, alt: plain(&children), title }));
    } else {
        toks.push(Tok::Node(Inline::Link { href, title, children }));
        // no links inside links
        for t in toks.iter_mut() {
            if let Tok::Bracket { image: false, active } = t {
                *active = false;
            }
        }
    }
}

/// `(dest "title")` at the start of `s`: (destination, title, bytes used).
fn destination(s: &str) -> Option<(String, String, usize)> {
    let b = s.as_bytes();
    if b.first() != Some(&b'(') {
        return None;
    }
    let mut i = 1;
    let skip = |i: &mut usize| {
        while *i < b.len() && b[*i].is_ascii_whitespace() {
            *i += 1;
        }
    };
    skip(&mut i);
    let dest;
    if b.get(i) == Some(&b'<') {
        let end = s[i + 1..].find(['>', '\n'])? + i + 1;
        if b[end] != b'>' {
            return None;
        }
        dest = unescape(&s[i + 1..end]);
        i = end + 1;
    } else {
        let start = i;
        let mut depth = 0;
        while i < b.len() && !b[i].is_ascii_whitespace() && !b[i].is_ascii_control() {
            match b[i] {
                b'\\' if i + 1 < b.len() => i += 1,
                b'(' => depth += 1,
                b')' if depth == 0 => break,
                b')' => depth -= 1,
                _ => {}
            }
            i += 1;
        }
        if depth != 0 {
            return None;
        }
        dest = unescape(&s[start..i]);
    }
    let before_title = i;
    skip(&mut i);
    let mut title = String::new();
    if i > before_title && let Some(&q) = b.get(i).filter(|&&q| q == b'"' || q == b'\'' || q == b'(') {
        let close = if q == b'(' { b')' } else { q };
        let mut j = i + 1;
        while j < b.len() && b[j] != close {
            if b[j] == b'\\' {
                j += 1;
            }
            j += 1;
        }
        if j >= b.len() {
            return None;
        }
        title = unescape(&s[i + 1..j]);
        i = j + 1;
        skip(&mut i);
    }
    if b.get(i) != Some(&b')') {
        return None;
    }
    Some((dest, title, i + 1))
}

/// Backslash escapes and entities in a destination or title.
fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && b.get(i + 1).is_some_and(u8::is_ascii_punctuation) {
            out.push(b[i + 1] as char);
            i += 2;
        } else if b[i] == b'&'
            && let Some((e, len)) = entity(&s[i..])
        {
            out.push_str(&e);
            i += len;
        } else {
            let ch = s[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
        }
    }
    out
}

/// `<https://...>` or `<name@host>`: (destination, shown text, bytes used).
fn autolink(s: &str) -> Option<(String, String, usize)> {
    let end = s.find('>')?;
    let inner = &s[1..end];
    if inner.is_empty() || inner.contains([' ', '<', '\n']) {
        return None;
    }
    if let Some(colon) = inner.find(':') {
        let scheme = &inner[..colon];
        if (2..=32).contains(&scheme.len()) && scheme.as_bytes()[0].is_ascii_alphabetic() && scheme.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'.' | b'-')) {
            return Some((inner.to_string(), inner.to_string(), end + 1));
        }
    }
    let at = inner.find('@')?;
    let (user, host) = (&inner[..at], &inner[at + 1..]);
    let ok_user = !user.is_empty() && user.bytes().all(|c| c.is_ascii_alphanumeric() || b".!#$%&'*+/=?^_`{|}~-".contains(&c));
    let ok_host = !host.is_empty() && host.split('.').all(|p| !p.is_empty() && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'));
    (ok_user && ok_host).then(|| (format!("mailto:{inner}"), inner.to_string(), end + 1))
}

/// An entity at the start of `s`: (text, bytes used). Numeric entities
/// and the common named ones.
fn entity(s: &str) -> Option<(String, usize)> {
    // bytes, not a slice: byte 34 can be inside a character
    let end = s.bytes().take(34).position(|b| b == b';')?;
    let name = &s[1..end];
    let text = if let Some(num) = name.strip_prefix('#') {
        let code = match num.strip_prefix(['x', 'X']) {
            Some(hex) if (1..=6).contains(&hex.len()) => u32::from_str_radix(hex, 16).ok()?,
            None if (1..=7).contains(&num.len()) && num.bytes().all(|c| c.is_ascii_digit()) => num.parse().ok()?,
            _ => return None,
        };
        char::from_u32(code).filter(|&c| c != '\0').unwrap_or('\u{FFFD}').to_string()
    } else {
        let named = [
            ("amp", "&"), ("lt", "<"), ("gt", ">"), ("quot", "\""), ("apos", "'"), ("nbsp", "\u{a0}"), ("copy", "©"), ("reg", "®"),
            ("trade", "™"), ("hellip", "…"), ("mdash", "—"), ("ndash", "–"), ("laquo", "«"), ("raquo", "»"), ("times", "×"), ("middot", "·"),
            ("larr", "←"), ("rarr", "→"), ("uarr", "↑"), ("darr", "↓"), ("deg", "°"), ("euro", "€"), ("frac12", "½"),
        ];
        named.iter().find(|(n, _)| *n == name)?.1.to_string()
    };
    Some((text, end + 1))
}

/// Match emphasis delimiters (CommonMark's "process emphasis") and build
/// the inline tree. Unmatched delimiters and brackets become text.
fn emphasis(mut toks: Vec<Tok>) -> Vec<Inline> {
    // how deep the node of each token is (0: no node), kept in step with
    // `toks`. Every user of the tree calls itself once per level, so the
    // text must not choose the depth: a closer that would make a node
    // deeper than the block limit stays text.
    let mut deep: Vec<usize> = vec![0; toks.len()];
    let mut c = 0;
    while c < toks.len() {
        let Tok::Delim { ch, n: cn, open: c_open, close: true, orig: c_orig } = toks[c] else {
            c += 1;
            continue;
        };
        // the nearest opener of the same kind before it
        let found = (0..c).rev().find(|&o| match toks[o] {
            Tok::Delim { ch: oc, n: on, open: true, close: o_close, orig: o_orig } if oc == ch && on > 0 => {
                if ch == b'~' {
                    return on == cn;
                }
                // the rule of three
                !((o_close || c_open) && (o_orig + c_orig) % 3 == 0 && !(o_orig % 3 == 0 && c_orig % 3 == 0))
            }
            _ => false,
        });
        let Some(o) = found else {
            if !c_open && let Tok::Delim { close, .. } = &mut toks[c] {
                *close = false;
            }
            c += 1;
            continue;
        };
        let depth = 1 + deep[o + 1..c].iter().copied().max().unwrap_or(0);
        if depth > crate::block::MAX_NESTING {
            if let Tok::Delim { close, .. } = &mut toks[c] {
                *close = false;
            }
            c += 1;
            continue;
        }
        let Tok::Delim { n: on, .. } = toks[o] else { unreachable!() };
        let used = if ch == b'~' { cn } else if on >= 2 && cn >= 2 { 2 } else { 1 };
        deep.drain(o + 1..c);
        deep.insert(o + 1, depth);
        let inner: Vec<Tok> = toks.drain(o + 1..c).collect();
        let children = to_inlines(inner);
        let node = match (ch, used) {
            (b'~', _) => Inline::Strike(children),
            (_, 2) => Inline::Strong(children),
            _ => Inline::Emph(children),
        };
        toks.insert(o + 1, Tok::Node(node));
        // the closer is now right after the new node
        c = o + 2;
        for k in [o, c] {
            if let Tok::Delim { n, .. } = &mut toks[k] {
                *n -= used;
            }
        }
        if matches!(toks[c], Tok::Delim { n: 0, .. }) {
            toks.remove(c);
            deep.remove(c);
        }
        if matches!(toks[o], Tok::Delim { n: 0, .. }) {
            toks.remove(o);
            deep.remove(o);
            c -= 1;
        }
        // go on at the closer (a closer with more left may close again)
    }
    to_inlines(toks)
}

/// Tokens to inlines: text is merged, leftover delimiters and brackets are text.
fn to_inlines(toks: Vec<Tok>) -> Vec<Inline> {
    let mut out: Vec<Inline> = Vec::with_capacity(toks.len());
    let push_text = |out: &mut Vec<Inline>, s: &str| match out.last_mut() {
        Some(Inline::Text(t)) => t.push_str(s),
        _ => out.push(Inline::Text(s.to_string())),
    };
    for t in toks {
        match t {
            Tok::Text(s) => push_text(&mut out, &s),
            Tok::Delim { ch, n, .. } => push_text(&mut out, &(ch as char).to_string().repeat(n)),
            Tok::Bracket { image, .. } => push_text(&mut out, if image { "![" } else { "[" }),
            Tok::Node(node) => out.push(node),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Inline::*;

    fn t(s: &str) -> Inline {
        Text(s.into())
    }

    #[test]
    fn emphasis_strong_and_nesting() {
        assert_eq!(parse("*a* **b**"), vec![Emph(vec![t("a")]), t(" "), Strong(vec![t("b")])]);
        assert_eq!(parse("***a***"), vec![Emph(vec![Strong(vec![t("a")])])]);
        assert_eq!(parse("*a **b** c*"), vec![Emph(vec![t("a "), Strong(vec![t("b")]), t(" c")])]);
        assert_eq!(parse("snake_case_name"), vec![t("snake_case_name")]);
        assert_eq!(parse("a * b *"), vec![t("a * b *")]);
        assert_eq!(parse("~~gone~~"), vec![Strike(vec![t("gone")])]);
    }

    #[test]
    fn links_code_and_breaks() {
        assert_eq!(
            parse("[a *b*](/u \"T\") `x`"),
            vec![Link { href: "/u".into(), title: "T".into(), children: vec![t("a "), Emph(vec![t("b")])] }, t(" "), Code("x".into())]
        );
        assert_eq!(parse("![alt *x*](p.png)"), vec![Image { src: "p.png".into(), alt: "alt x".into(), title: String::new() }]);
        assert_eq!(parse("[no link]"), vec![t("[no link]")]);
        assert_eq!(parse("a  \nb\nc"), vec![t("a"), Break, t("b"), SoftBreak, t("c")]);
        assert_eq!(parse("\\*not\\* &amp; &#65;"), vec![t("*not* & A")]);
        assert_eq!(parse("<https://x.org>"), vec![Link { href: "https://x.org".into(), title: String::new(), children: vec![t("https://x.org")] }]);
    }
}
