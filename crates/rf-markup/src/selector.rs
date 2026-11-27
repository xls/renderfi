//! Selector parsing, specificity, printing and matching.

use std::fmt;

use crate::cursor::{Cursor, diag};
use crate::{AttrMatch, Combinator, Compound, Diagnostic, Element, Pos, PseudoClass, Selector, state};

const SUPPORTED_PSEUDO: &str = ":hover, :active, :focus, :focus-visible, :disabled, :checked, :drop-target, :valid, :invalid, :user-invalid, :first-child, :last-child, :root, :loading, :host";

/// Parse a selector list. `base` is the position of the first char of `src`.
pub(crate) fn parse_selector_list(src: &str, base: Pos) -> Result<Vec<Selector>, Diagnostic> {
    let mut c = Cursor::new(src, base);
    let mut out = Vec::new();
    loop {
        out.push(parse_complex(&mut c)?);
        skip_ws_comments(&mut c)?;
        match c.peek() {
            None => return Ok(out),
            Some(',') => {
                c.bump();
            }
            Some(ch) => return Err(diag(c.pos(), format!("unexpected '{ch}' in selector"))),
        }
    }
}

fn skip_ws_comments(c: &mut Cursor) -> Result<bool, Diagnostic> {
    let mut any = false;
    loop {
        if c.skip_ws() {
            any = true;
        }
        match c.skip_comment() {
            Ok(true) => any = true,
            Ok(false) => return Ok(any),
            Err(pos) => return Err(diag(pos, "unclosed comment; add */")),
        }
    }
}

fn parse_complex(c: &mut Cursor) -> Result<Selector, Diagnostic> {
    skip_ws_comments(c)?;
    let mut parts = Vec::new();
    let mut combinators = Vec::new();
    loop {
        let pos = c.pos();
        match parse_compound(c)? {
            Some(compound) => parts.push(compound),
            None => return Err(missing_compound(c, pos, parts.is_empty())),
        }
        let had_ws = skip_ws_comments(c)?;
        match c.peek() {
            None | Some(',') => break,
            Some(_) if parts.last().is_some_and(|p: &Compound| p.part.is_some()) => {
                return Err(diag(c.pos(), "::part(name) must be the end of a selector"));
            }
            Some('>') => {
                c.bump();
                skip_ws_comments(c)?;
                combinators.push(Combinator::Child);
            }
            Some(ch @ ('+' | '~')) => return Err(unsupported_combinator(c.pos(), ch)),
            Some(_) if had_ws => combinators.push(Combinator::Descendant),
            Some(ch) => return Err(diag(c.pos(), format!("unexpected '{ch}' in selector"))),
        }
    }
    let specificity = specificity(&parts);
    Ok(Selector { parts, combinators, specificity })
}

fn unsupported_combinator(pos: Pos, ch: char) -> Diagnostic {
    let name = if ch == '+' { "next-sibling" } else { "subsequent-sibling" };
    diag(pos, format!("the '{ch}' ({name}) combinator is not supported; use a space (descendant) or '>' (child)"))
}

fn missing_compound(c: &Cursor, pos: Pos, first: bool) -> Diagnostic {
    match c.peek() {
        None | Some(',') if first => diag(pos, "expected a selector, found nothing"),
        None | Some(',') => diag(pos, "expected a selector after '>'"),
        Some(ch @ ('+' | '~')) => unsupported_combinator(pos, ch),
        Some('>') => diag(pos, "a selector cannot start with '>'"),
        Some('\\') => diag(pos, "CSS escapes are not supported in selectors"),
        Some(ch) => diag(
            pos,
            format!("unexpected '{ch}' in selector; expected a tag, '*', '#id', '.class', '[attr]' or ':pseudo'"),
        ),
    }
}

fn is_ident_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_' || !c.is_ascii()
}

fn is_ident_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-' || !c.is_ascii()
}

/// Read a CSS identifier (`-?[a-zA-Z_][a-zA-Z0-9_-]*` or `--...`).
fn read_ident<'a>(c: &mut Cursor<'a>) -> Option<&'a str> {
    let rest = c.rest();
    let mut chars = rest.char_indices();
    let ok = match chars.next() {
        Some((_, '-')) => match chars.next() {
            Some((_, ch)) => ch == '-' || is_ident_start(ch),
            None => false,
        },
        Some((_, ch)) => is_ident_start(ch),
        None => false,
    };
    if !ok {
        return None;
    }
    let end = rest.char_indices().find(|&(_, ch)| !is_ident_char(ch)).map_or(rest.len(), |(i, _)| i);
    let s = &rest[..end];
    c.advance_to(c.i + end);
    Some(s)
}

fn expect_ident<'a>(c: &mut Cursor<'a>, what: &str) -> Result<&'a str, Diagnostic> {
    let pos = c.pos();
    if c.peek() == Some('\\') {
        return Err(diag(pos, "CSS escapes are not supported in selectors"));
    }
    read_ident(c).ok_or_else(|| match c.peek() {
        Some(ch) => diag(pos, format!("expected {what}, found '{ch}'")),
        None => diag(pos, format!("expected {what}, found the end of the selector")),
    })
}

fn parse_compound(c: &mut Cursor) -> Result<Option<Compound>, Diagnostic> {
    let mut comp = Compound::default();
    let mut any = false;
    if c.peek() == Some('*') {
        c.bump();
        any = true;
    } else if let Some(tag) = read_ident(c) {
        comp.tag = Some(tag.to_ascii_lowercase());
        any = true;
    }
    loop {
        let pos = c.pos();
        match c.peek() {
            Some('#') => {
                c.bump();
                let id = expect_ident_or_digits(c, "an id after '#'")?;
                if comp.id.is_some() {
                    return Err(diag(pos, "a compound selector can have only one #id"));
                }
                comp.id = Some(id.to_string());
            }
            Some('.') => {
                c.bump();
                let class = expect_ident(c, "a class name after '.'")?;
                comp.classes.push(class.to_string());
            }
            Some('[') => {
                c.bump();
                comp.attrs.push(parse_attr(c, pos)?);
            }
            Some(':') if c.rest().starts_with("::") => {
                c.advance_to(c.i + 2);
                comp.part = Some(parse_part(c, pos)?);
            }
            Some(':') => {
                c.bump();
                let save = c.clone();
                if read_ident(c).is_some_and(|n| n.eq_ignore_ascii_case("host")) {
                    host(c, &mut comp)?;
                } else {
                    *c = save;
                    comp.pseudo.push(parse_pseudo(c, pos)?);
                }
            }
            Some('*') if any => {
                return Err(diag(pos, "'*' must come first in a compound selector"));
            }
            _ => break,
        }
        any = true;
        if comp.part.is_some() && matches!(c.peek(), Some('#' | '.' | '[' | ':' | '*')) {
            return Err(diag(c.pos(), "::part(name) must be the end of a selector"));
        }
    }
    Ok(any.then_some(comp))
}

/// `::part(name)`, after the `::`.
fn parse_part(c: &mut Cursor, pos: Pos) -> Result<String, Diagnostic> {
    let name = read_ident(c).unwrap_or("").to_ascii_lowercase();
    if name != "part" || c.peek() != Some('(') {
        return Err(diag(pos, format!("pseudo-elements like '::{name}' are not supported (only ::part(name)); use a real child element")));
    }
    c.bump();
    skip_ws_comments(c)?;
    let part = expect_ident(c, "a part name in ::part()")?.to_string();
    skip_ws_comments(c)?;
    if !c.eat(")") {
        return Err(diag(c.pos(), "expected ')' to close ::part("));
    }
    Ok(part)
}

/// `:host` or `:host(compound)`, after the name: the argument's
/// conditions go into `comp`.
fn host(c: &mut Cursor, comp: &mut Compound) -> Result<(), Diagnostic> {
    comp.host = true;
    if c.peek() != Some('(') {
        return Ok(());
    }
    c.bump();
    skip_ws_comments(c)?;
    let pos = c.pos();
    let inner = parse_compound(c)?.ok_or_else(|| diag(pos, "expected a selector in :host()"))?;
    skip_ws_comments(c)?;
    if !c.eat(")") {
        return Err(diag(c.pos(), "expected ')' to close :host("));
    }
    if inner.host || inner.part.is_some() {
        return Err(diag(pos, ":host() takes a plain compound selector, like :host(.active)"));
    }
    if (inner.tag.is_some() && comp.tag.is_some()) || (inner.id.is_some() && comp.id.is_some()) {
        return Err(diag(pos, "a compound selector can have only one tag and one #id"));
    }
    comp.tag = comp.tag.take().or(inner.tag);
    comp.id = comp.id.take().or(inner.id);
    comp.classes.extend(inner.classes);
    comp.pseudo.extend(inner.pseudo);
    comp.attrs.extend(inner.attrs);
    Ok(())
}

/// Ids in markup may start with a digit (`id="1"`), but CSS would need an
/// escape for that. We accept them directly to keep things simple.
fn expect_ident_or_digits<'a>(c: &mut Cursor<'a>, what: &str) -> Result<&'a str, Diagnostic> {
    if c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
        let rest = c.rest();
        let end = rest.char_indices().find(|&(_, ch)| !is_ident_char(ch)).map_or(rest.len(), |(i, _)| i);
        c.advance_to(c.i + end);
        return Ok(&rest[..end]);
    }
    expect_ident(c, what)
}

fn parse_attr(c: &mut Cursor, open: Pos) -> Result<AttrMatch, Diagnostic> {
    skip_ws_comments(c)?;
    let name = expect_ident(c, "an attribute name after '['")?.to_ascii_lowercase();
    skip_ws_comments(c)?;
    let pos = c.pos();
    match c.peek() {
        Some(']') => {
            c.bump();
            Ok(AttrMatch::Exists(name))
        }
        Some('=') => {
            c.bump();
            skip_ws_comments(c)?;
            let value = match c.peek() {
                Some(q @ ('"' | '\'')) => read_string(c, q)?,
                _ => expect_ident_or_digits(c, "an attribute value (an identifier or a quoted string)")?.to_string(),
            };
            skip_ws_comments(c)?;
            match c.peek() {
                Some(']') => {
                    c.bump();
                    Ok(AttrMatch::Equals(name, value))
                }
                Some(_) => Err(diag(
                    c.pos(),
                    "expected ']' to close the attribute selector (flags like 'i' are not supported)",
                )),
                None => Err(diag(open, "unclosed '['; add ']'")),
            }
        }
        Some(op @ ('~' | '|' | '^' | '$' | '*')) => {
            Err(diag(pos, format!("the '{op}=' attribute operator is not supported; use [attr] or [attr=value]")))
        }
        Some(ch) => Err(diag(pos, format!("unexpected '{ch}' in attribute selector; expected ']' or '='"))),
        None => Err(diag(open, "unclosed '['; add ']'")),
    }
}

fn read_string(c: &mut Cursor, q: char) -> Result<String, Diagnostic> {
    let pos = c.pos();
    c.bump();
    let mut s = String::new();
    loop {
        match c.bump() {
            None | Some('\n') => return Err(diag(pos, format!("unclosed string; add {q}"))),
            Some('\\') => match c.bump() {
                Some(ch) => s.push(ch),
                None => return Err(diag(pos, format!("unclosed string; add {q}"))),
            },
            Some(ch) if ch == q => return Ok(s),
            Some(ch) => s.push(ch),
        }
    }
}

fn parse_pseudo(c: &mut Cursor, pos: Pos) -> Result<PseudoClass, Diagnostic> {
    if c.peek() == Some(':') {
        c.bump();
        let name = read_ident(c).unwrap_or("");
        return Err(diag(pos, format!("pseudo-elements like '::{name}' are not supported; use a real child element")));
    }
    let name = expect_ident(c, "a pseudo-class name after ':'")?.to_ascii_lowercase();
    if c.peek() == Some('(') {
        return Err(diag(pos, format!("the pseudo-class ':{name}()' is not supported; supported: {SUPPORTED_PSEUDO}")));
    }
    Ok(match name.as_str() {
        "hover" => PseudoClass::Hover,
        "active" => PseudoClass::Active,
        "focus" => PseudoClass::Focus,
        "focus-visible" => PseudoClass::FocusVisible,
        "disabled" => PseudoClass::Disabled,
        "checked" => PseudoClass::Checked,
        "drop-target" => PseudoClass::DropTarget,
        "valid" => PseudoClass::Valid,
        "invalid" => PseudoClass::Invalid,
        "user-invalid" => PseudoClass::UserInvalid,
        "first-child" => PseudoClass::FirstChild,
        "last-child" => PseudoClass::LastChild,
        "root" => PseudoClass::Root,
        "loading" => PseudoClass::Loading,
        "before" | "after" | "first-line" | "first-letter" => {
            return Err(diag(
                pos,
                format!("pseudo-elements like ':{name}' are not supported; use a real child element"),
            ));
        }
        _ => {
            return Err(diag(pos, format!("unsupported pseudo-class ':{name}'; supported: {SUPPORTED_PSEUDO}")));
        }
    })
}

fn specificity(parts: &[Compound]) -> (u16, u16, u16) {
    let mut s = (0u16, 0u16, 0u16);
    for p in parts {
        s.0 = s.0.saturating_add(p.id.is_some() as u16);
        let b = p.classes.len() + p.attrs.len() + p.pseudo.len() + p.host as usize;
        s.1 = s.1.saturating_add(b.min(u16::MAX as usize) as u16);
        s.2 = s.2.saturating_add(p.tag.is_some() as u16 + p.part.is_some() as u16);
    }
    s
}

// ---- printing ------------------------------------------------------------------

impl fmt::Display for PseudoClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PseudoClass::Hover => ":hover",
            PseudoClass::Active => ":active",
            PseudoClass::Focus => ":focus",
            PseudoClass::FocusVisible => ":focus-visible",
            PseudoClass::Disabled => ":disabled",
            PseudoClass::Checked => ":checked",
            PseudoClass::DropTarget => ":drop-target",
            PseudoClass::Valid => ":valid",
            PseudoClass::Invalid => ":invalid",
            PseudoClass::UserInvalid => ":user-invalid",
            PseudoClass::FirstChild => ":first-child",
            PseudoClass::LastChild => ":last-child",
            PseudoClass::Root => ":root",
            PseudoClass::Loading => ":loading",
        })
    }
}

impl fmt::Display for Compound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let empty = self.id.is_none() && self.classes.is_empty() && self.pseudo.is_empty() && self.attrs.is_empty() && !self.host;
        match &self.tag {
            Some(t) => f.write_str(t)?,
            None if empty => f.write_str("*")?,
            None => {}
        }
        if let Some(id) = &self.id {
            write!(f, "#{id}")?;
        }
        for c in &self.classes {
            write!(f, ".{c}")?;
        }
        for a in &self.attrs {
            match a {
                AttrMatch::Exists(n) => write!(f, "[{n}]")?,
                AttrMatch::Equals(n, v) => write!(f, "[{n}=\"{}\"]", v.replace('\\', "\\\\").replace('"', "\\\""))?,
            }
        }
        for p in &self.pseudo {
            write!(f, "{p}")?;
        }
        if self.host {
            f.write_str(":host")?;
        }
        if let Some(part) = &self.part {
            write!(f, "::part({part})")?;
        }
        Ok(())
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                f.write_str(match self.combinators.get(i - 1) {
                    Some(Combinator::Child) => " > ",
                    _ => " ",
                })?;
            }
            write!(f, "{part}")?;
        }
        Ok(())
    }
}

// ---- matching ------------------------------------------------------------------

pub(crate) fn matches<E: Element>(sel: &Selector, el: E, scope: Option<u32>) -> bool {
    let Some(last) = sel.parts.last() else { return false };
    let n = sel.parts.len() - 1;
    match &last.part {
        // `x::part(name)`: `el` is the part, the compound matches its component
        Some(name) => {
            if !el.attr("part").is_some_and(|p| p.split_ascii_whitespace().any(|x| x == name)) {
                return false;
            }
            match el.host() {
                Some(host) if scope.is_none_or(|s| host.scope() == s) => match_from(sel, n, host, scope) == Match::Yes,
                _ => false,
            }
        }
        None => match_from(sel, n, el, scope) == Match::Yes,
    }
}

/// What matching the left part of a selector at one element found.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Match {
    Yes,
    /// Not here, but an element higher up may do.
    Higher,
    /// Not here and not with any element higher up: stop looking.
    Never,
}

/// Match `parts[..=idx]` with `parts[idx]` on `el`, walking right to left.
/// With a scope, only elements of that scope take part, and the walk ends
/// at the component node (which only `:host` matches).
///
/// A descendant combinator tries the ancestors one after the other. It
/// stops at the first `Never`: when the parts further left found no place
/// above one ancestor, they find none above a higher one either (it has
/// fewer ancestors). Without that, `.a b b b b b x` on a deep tree tries
/// every way to spread the parts over the ancestors, which takes seconds
/// for a selector of 60 bytes.
fn match_from<E: Element>(sel: &Selector, idx: usize, el: E, scope: Option<u32>) -> Match {
    let c = &sel.parts[idx];
    if c.host {
        let ok = match scope {
            Some(s) => s != 0 && el.type_scope() == s,
            None => el.type_scope() != 0,
        };
        // for its scoped rules, nothing is outside a component node
        return if ok && idx == 0 && compound_matches(c, el) { Match::Yes } else { Match::Higher };
    }
    if scope.is_some_and(|s| el.scope() != s) || !compound_matches(c, el) {
        return Match::Higher;
    }
    if idx == 0 {
        return Match::Yes;
    }
    match sel.combinators[idx - 1] {
        Combinator::Child => match parent_in(el, scope) {
            Some(p) => match_from(sel, idx - 1, p, scope),
            None => Match::Never,
        },
        Combinator::Descendant => {
            let mut cur = parent_in(el, scope);
            while let Some(a) = cur {
                match match_from(sel, idx - 1, a, scope) {
                    Match::Higher => {}
                    found => return found,
                }
                if scope.is_some_and(|s| s != 0 && a.type_scope() == s && a.scope() != s) {
                    break; // the component node: its scope ends here
                }
                cur = parent_in(a, scope);
            }
            Match::Never
        }
    }
}

/// The parent as rules of `scope` see it: elements of other scopes are
/// skipped (a child put in a slot sees the node around the component, not
/// the component's inside), and the component node of the scope counts.
fn parent_in<E: Element>(el: E, scope: Option<u32>) -> Option<E> {
    let Some(s) = scope else { return el.parent() };
    let mut cur = el.parent();
    while let Some(p) = cur {
        if p.scope() == s || (s != 0 && p.type_scope() == s) {
            return Some(p);
        }
        cur = p.parent();
    }
    None
}

pub(crate) fn compound_matches<E: Element>(c: &Compound, el: E) -> bool {
    if let Some(id) = &c.id
        && el.id() != Some(id.as_str())
    {
        return false;
    }
    if let Some(tag) = &c.tag
        && !el.tag().eq_ignore_ascii_case(tag)
    {
        return false;
    }
    if !c.classes.iter().all(|cl| el.has_class(cl)) {
        return false;
    }
    for a in &c.attrs {
        let (name, want) = match a {
            AttrMatch::Exists(n) => (n, None),
            AttrMatch::Equals(n, v) => (n, Some(v)),
        };
        let have = if name == "id" { el.id().or_else(|| el.attr("id")) } else { el.attr(name) };
        match (have, want) {
            (None, _) => return false,
            (Some(h), Some(w)) if h != w.as_str() => return false,
            _ => {}
        }
    }
    if !c.pseudo.is_empty() {
        let st = el.state();
        for p in &c.pseudo {
            let ok = match p {
                PseudoClass::Hover => st & state::HOVER != 0,
                PseudoClass::Active => st & state::ACTIVE != 0,
                PseudoClass::Focus => st & state::FOCUS != 0,
                PseudoClass::FocusVisible => st & state::FOCUS_VISIBLE != 0,
                PseudoClass::Disabled => st & state::DISABLED != 0,
                PseudoClass::Checked => st & state::CHECKED != 0,
                PseudoClass::DropTarget => st & state::DROP_TARGET != 0,
                PseudoClass::Valid => st & state::VALID != 0,
                PseudoClass::Invalid => st & state::INVALID != 0,
                PseudoClass::UserInvalid => st & state::USER_INVALID != 0,
                PseudoClass::FirstChild => el.sibling_position().0 == 0,
                PseudoClass::LastChild => {
                    let (i, n) = el.sibling_position();
                    i + 1 == n
                }
                PseudoClass::Root => el.parent().is_none(),
                PseudoClass::Loading => st & state::LOADING != 0,
            };
            if !ok {
                return false;
            }
        }
    }
    true
}
