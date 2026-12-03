//! `<style>` sheets: rules with simple selectors, matched once before the
//! picture is built. The matching declarations go into `Element::css`.
//!
//! Selectors: a type (`rect`), `*`, `.class`, `#id`, `[attr]`, `[attr=v]`
//! and compounds of them (`path.a.b`), joined by a space (descendant) or
//! `>` (child). Lists with commas. A selector with anything else
//! (`:hover`, `+`, `~`) never matches. At-rules (`@media`, `@font-face`)
//! are skipped with their blocks.

use crate::style::parse_declarations;
use crate::xml::Element;

/// Most rules read from all sheets: a bound for hostile input.
const MAX_RULES: usize = 2_000;
/// Most compounds in one selector: matching a descendant chain tries
/// ancestors again and again.
const MAX_COMPOUNDS: usize = 8;
/// Most selector tests for one document; later elements match nothing.
const MAX_TESTS: usize = 20_000_000;

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Type(String),
    Class(String),
    Id(String),
    Attr(String, Option<String>),
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Combinator {
    Descendant,
    Child,
}

/// A compound selector and how it joins the one to its left.
#[derive(Clone, Debug, PartialEq)]
struct Compound {
    parts: Vec<Part>,
    left: Option<Combinator>,
}

#[derive(Debug)]
struct Rule {
    /// Compounds from left to right.
    selector: Vec<Compound>,
    specificity: (u32, u32, u32),
    order: usize,
    decls: Vec<(String, String, bool)>,
}

/// Remove `/* */` comments.
pub(crate) fn strip_comments(s: &str) -> String {
    let mut clean = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find("/*") {
        clean.push_str(&rest[..i]);
        match rest[i + 2..].find("*/") {
            Some(j) => rest = &rest[i + 2 + j + 2..],
            None => rest = "",
        }
    }
    clean.push_str(rest);
    clean
}

/// The end of the block that starts after the `{` at `open` (the index of
/// its `}`), or the end of the text.
fn block_end(s: &str, open: usize) -> usize {
    let mut depth = 0usize;
    for (i, b) in s.bytes().enumerate().skip(open) {
        match b {
            b'{' => depth += 1,
            b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return i;
                }
            }
            _ => {}
        }
    }
    s.len()
}

fn parse_sheet(text: &str, rules: &mut Vec<Rule>) {
    let s = strip_comments(text);
    let s = s.trim().trim_start_matches("<!--");
    let mut pos = 0;
    while pos < s.len() && rules.len() < MAX_RULES {
        let rest = &s[pos..];
        let skip = rest.len() - rest.trim_start().len();
        pos += skip;
        let rest = &s[pos..];
        if rest.is_empty() {
            break;
        }
        let Some(open) = rest.find('{') else { break };
        if rest.starts_with('@') {
            // `@import ...;` ends at a semicolon before any block
            if let Some(semi) = rest.find(';').filter(|&i| i < open) {
                pos += semi + 1;
                continue;
            }
            pos += block_end(rest, open) + 1;
            continue;
        }
        let end = block_end(rest, open);
        let head = &rest[..open];
        let body = &rest[(open + 1).min(end)..end];
        let decls = parse_declarations(body);
        for sel in head.split(',') {
            if let Some(selector) = parse_selector(sel) {
                let specificity = specificity(&selector);
                rules.push(Rule { selector, specificity, order: rules.len(), decls: decls.clone() });
            }
        }
        pos += end + 1;
    }
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '-' || c == '_' || !c.is_ascii()
}

/// Parse one complex selector. `None` when it has a part we do not support.
fn parse_selector(s: &str) -> Option<Vec<Compound>> {
    let s = s.trim().trim_end_matches("-->").trim();
    if s.is_empty() {
        return None;
    }
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut out: Vec<Compound> = Vec::new();
    let mut pending: Option<Combinator> = None;
    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            if !out.is_empty() && pending.is_none() {
                pending = Some(Combinator::Descendant);
            }
            i += 1;
            continue;
        }
        if c == '>' {
            if out.is_empty() {
                return None;
            }
            pending = Some(Combinator::Child);
            i += 1;
            continue;
        }
        // one compound
        let mut parts = Vec::new();
        let read_name = |i: &mut usize| -> String {
            let start = *i;
            while *i < chars.len() && name_char(chars[*i]) {
                *i += 1;
            }
            chars[start..*i].iter().collect()
        };
        while i < chars.len() && !chars[i].is_whitespace() && chars[i] != '>' {
            match chars[i] {
                '*' => i += 1,
                '.' | '#' => {
                    let kind = chars[i];
                    i += 1;
                    let n = read_name(&mut i);
                    if n.is_empty() {
                        return None;
                    }
                    parts.push(if kind == '.' { Part::Class(n) } else { Part::Id(n) });
                }
                '[' => {
                    let close = chars[i..].iter().position(|&c| c == ']')? + i;
                    let inner: String = chars[i + 1..close].iter().collect();
                    i = close + 1;
                    match inner.split_once('=') {
                        None => parts.push(Part::Attr(inner.trim().to_string(), None)),
                        Some((k, v)) => {
                            if k.ends_with(['~', '|', '^', '$', '*']) {
                                return None;
                            }
                            let v = v.trim().trim_matches(['"', '\'']).to_string();
                            parts.push(Part::Attr(k.trim().to_string(), Some(v)));
                        }
                    }
                }
                c if name_char(c) && parts.is_empty() => {
                    let n = read_name(&mut i);
                    parts.push(Part::Type(n));
                }
                _ => return None,
            }
        }
        out.push(Compound { parts, left: if out.is_empty() { None } else { pending.take().or(Some(Combinator::Descendant)) } });
        pending = None;
    }
    if pending.is_some() || out.is_empty() || out.len() > MAX_COMPOUNDS {
        return None;
    }
    Some(out)
}

fn specificity(sel: &[Compound]) -> (u32, u32, u32) {
    let mut s = (0, 0, 0);
    for p in sel.iter().flat_map(|c| &c.parts) {
        match p {
            Part::Id(_) => s.0 += 1,
            Part::Class(_) | Part::Attr(..) => s.1 += 1,
            Part::Type(_) => s.2 += 1,
        }
    }
    s
}

fn matches_compound(c: &Compound, el: &Element) -> bool {
    c.parts.iter().all(|p| match p {
        Part::Type(n) => el.name == *n,
        Part::Id(n) => el.attr("id").map(str::trim) == Some(n.as_str()),
        Part::Class(n) => el.attr("class").is_some_and(|cl| cl.split_ascii_whitespace().any(|c| c == n)),
        Part::Attr(k, v) => match (el.attr(k), v) {
            (Some(_), None) => true,
            (Some(a), Some(v)) => a == v,
            (None, _) => false,
        },
    })
}

/// Does `sel[..=last]` match `el`, whose ancestors are `up` (nearest last)?
fn matches(sel: &[Compound], last: usize, el: &Element, up: &[&Element], budget: &mut usize) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    if !matches_compound(&sel[last], el) {
        return false;
    }
    let Some(comb) = sel[last].left else { return last == 0 };
    if last == 0 {
        return true;
    }
    match comb {
        Combinator::Child => match up.split_last() {
            Some((parent, rest)) => matches(sel, last - 1, parent, rest, budget),
            None => false,
        },
        Combinator::Descendant => (0..up.len()).rev().any(|i| matches(sel, last - 1, up[i], &up[..i], budget)),
    }
}

fn collect_sheets(el: &Element, rules: &mut Vec<Rule>) {
    if el.name == "style" {
        let ty = el.attr("type").map(str::trim).unwrap_or("text/css");
        if ty.is_empty() || ty.eq_ignore_ascii_case("text/css") {
            parse_sheet(&el.text_content(), rules);
        }
        return;
    }
    for c in &el.children {
        collect_sheets(c, rules);
    }
}

type Matched = (Vec<(String, String)>, Vec<(String, String)>);

fn match_all<'a>(el: &'a Element, up: &mut Vec<&'a Element>, rules: &[Rule], out: &mut Vec<Matched>, budget: &mut usize) {
    if el.name == "#text" {
        return;
    }
    let mut hits: Vec<&Rule> = rules.iter().filter(|r| matches(&r.selector, r.selector.len() - 1, el, up, budget)).collect();
    rf_util::sort::sort_by_key(&mut hits, |r| (r.specificity, r.order));
    let mut normal = Vec::new();
    let mut important = Vec::new();
    for r in hits {
        for (k, v, imp) in &r.decls {
            if *imp { &mut important } else { &mut normal }.push((k.clone(), v.clone()));
        }
    }
    out.push((normal, important));
    up.push(el);
    for c in &el.children {
        match_all(c, up, rules, out, budget);
    }
    up.pop();
}

fn assign(el: &mut Element, matched: &mut std::vec::IntoIter<Matched>) {
    if el.name == "#text" {
        return;
    }
    if let Some((normal, important)) = matched.next() {
        el.css = normal;
        el.css_important = important;
    }
    for c in &mut el.children {
        assign(c, matched);
    }
}

/// Read every `<style>` element and store the matching declarations on
/// each element.
pub(crate) fn apply_style_sheets(root: &mut Element) {
    let mut rules = Vec::new();
    collect_sheets(root, &mut rules);
    if rules.is_empty() {
        return;
    }
    let mut matched = Vec::new();
    let mut budget = MAX_TESTS;
    match_all(root, &mut Vec::new(), &rules, &mut matched, &mut budget);
    assign(root, &mut matched.into_iter());
}

/// Add the declarations the page's CSS gives the elements (by their
/// number in document order, see `crate::shapes`) after the picture's own
/// `<style>` rules. A name that starts with `!` (an `!important` rule of
/// the page, a value that moves) wins over the element's `style`
/// attribute too.
pub(crate) fn apply_host_shapes(root: &mut Element, shapes: &[(u32, Vec<(String, String)>)]) {
    fn walk(el: &mut Element, n: &mut u32, shapes: &[(u32, Vec<(String, String)>)]) {
        if el.name == "#text" {
            return;
        }
        if let Ok(i) = shapes.binary_search_by_key(n, |s| s.0) {
            for (k, v) in &shapes[i].1 {
                // (`#text2`: the third text of the element that is not only
                // white space takes the value: a text with bindings)
                if let Some(at) = k.strip_prefix("#text").and_then(|k| k.parse::<usize>().ok()) {
                    if let Some(t) = el.children.iter_mut().filter(|c| c.name == "#text" && !c.text.trim().is_empty()).nth(at) {
                        t.text = v.clone();
                    }
                    continue;
                }
                if let Some(name) = k.strip_prefix('@') {
                    // (an attribute: in place of the written one)
                    match el.attrs.iter_mut().find(|(n, _)| n == name) {
                        Some(a) => a.1 = v.clone(),
                        None => el.attrs.push((name.to_string(), v.clone())),
                    }
                    continue;
                }
                match k.strip_prefix('!') {
                    Some(k) => el.css_important.push((k.to_string(), v.clone())),
                    None => el.css.push((k.clone(), v.clone())),
                }
            }
        }
        *n += 1;
        for c in &mut el.children {
            walk(c, n, shapes);
        }
    }
    walk(root, &mut 0, shapes);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_attributes_replace_the_written_ones() {
        // (an `@` name is an attribute: a bound id that a mask reference finds)
        let mut root = crate::xml::parse(r#"<svg xmlns="http://www.w3.org/2000/svg"><mask id="old"/><rect/></svg>"#).unwrap();
        apply_host_shapes(&mut root, &[(1, vec![("@id".into(), "new".into())]), (2, vec![("@mask".into(), "url(#new)".into()), ("fill".into(), "red".into())])]);
        assert_eq!(root.children[0].attr("id"), Some("new"));
        assert_eq!(root.children[1].attr("mask"), Some("url(#new)"));
        assert_eq!(root.children[1].css, vec![("fill".to_string(), "red".to_string())]);
    }

    #[test]
    fn selectors_parse() {
        assert_eq!(parse_selector("rect").unwrap().len(), 1);
        assert_eq!(parse_selector("g > .a #b").unwrap().len(), 3);
        assert_eq!(parse_selector("g>.a").unwrap()[1].left, Some(Combinator::Child));
        assert_eq!(parse_selector("path.st0.big").unwrap()[0].parts.len(), 3);
        assert_eq!(parse_selector("[fill=\"red\"]").unwrap()[0].parts, vec![Part::Attr("fill".into(), Some("red".into()))]);
        for bad in ["a:hover", "a + b", "a ~ b", "", ">", "a >", ".", "#", "[x", "[x^=y]"] {
            assert!(parse_selector(bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn sheets_skip_at_rules_and_comments() {
        let mut rules = Vec::new();
        parse_sheet("@import url(x.css); /* c { fill: red } */ @media (min-width: 1px) { .a { fill: red } } .b { fill: blue } @font-face { font-family: x }", &mut rules);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].decls, vec![("fill".into(), "blue".into(), false)]);
    }

    #[test]
    fn broken_sheets_do_not_panic() {
        for s in ["{", "}", "a{", "a{fill", "@media{", "@x;", "a,b,{}", "{{{}}}", "<!-- .a{fill:red} -->", "\u{e9}{x:y}", "[{]}"] {
            let mut rules = Vec::new();
            parse_sheet(s, &mut rules);
        }
    }
}
