//! Selector parsing, specificity, printing and matching.

use std::borrow::Cow;
use std::fmt;

use crate::cursor::{Cursor, diag};
use crate::{Generated, AttrMatch, AttrOp, Combinator, Compound, Diagnostic, Element, Nth, Pos, PseudoClass, Relative, Selector, state};

const SUPPORTED_PSEUDO: &str = ":hover, :active, :focus, :focus-within, :focus-visible, :disabled, :enabled, :read-only, :read-write, :checked, :placeholder-shown, :drop-target, :dragging, :valid, :invalid, :user-invalid, :first-child, :last-child, :only-child, :first-of-type, :last-of-type, :only-of-type, :nth-child(), :nth-last-child(), :nth-of-type(), :nth-last-of-type(), :empty, :root, :not(), :is(), :where(), :has(), :dir(), :lang(), :link, :any-link, :visited, :target, :exiting, :loading, :broken, :required, :optional, :indeterminate, :in-range, :out-of-range, :default, :user-valid, :popover-open, :modal, :fullscreen, :autofill, :glass-dark, :host";

/// The most compound selectors (the parts between combinators) of one selector.
const MAX_PARTS: usize = 256;

/// Parse a selector list. `base` is the position of the first char of `src`.
pub(crate) fn parse_selector_list(src: &str, base: Pos) -> Result<Vec<Selector>, Diagnostic> {
    // every bracket of a selector is one call deeper (`:is(`, `:host(`)
    if rf_util::text::nested_deeper_than(src, rf_util::text::MAX_NESTING) {
        return Err(diag(base, format!("the selector is nested more than {} deep", rf_util::text::MAX_NESTING)));
    }
    let mut c = Cursor::new(src, base);
    let mut out = Vec::new();
    loop {
        out.push(parse_complex(&mut c, false)?);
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

/// The selector list of `:name(a, b)`, after the `(`, through the `)`.
/// Each selector may start with a combinator when `relative` (`:has(> a)`).
fn parse_arguments(c: &mut Cursor, name: &str, relative: bool) -> Result<Vec<Relative>, Diagnostic> {
    let open = c.pos();
    // the parser and the matcher call themselves once per level
    if c.depth as usize >= rf_util::text::MAX_NESTING {
        return Err(diag(open, format!(":{name}() is nested more than {} deep", rf_util::text::MAX_NESTING)));
    }
    c.depth += 1;
    let mut out = Vec::new();
    loop {
        skip_ws_comments(c)?;
        let first = match c.peek() {
            Some(ch @ ('>' | '+' | '~')) if relative => {
                c.bump();
                combinator(ch)
            }
            _ => Combinator::Descendant,
        };
        let pos = c.pos();
        let selector = parse_complex(c, true)?;
        let mut plain = true;
        selector.visit(&mut |p| plain &= !p.host && p.part.is_none() && p.generated.is_none());
        if !plain {
            return Err(diag(pos, format!(":host, ::part(), ::before and ::after cannot be used inside :{name}()")));
        }
        out.push(Relative { first, selector });
        skip_ws_comments(c)?;
        match c.peek() {
            Some(',') => {
                c.bump();
            }
            Some(')') => {
                c.bump();
                c.depth -= 1;
                return Ok(out);
            }
            Some(ch) => return Err(diag(c.pos(), format!("unexpected '{ch}' in :{name}()"))),
            None => return Err(diag(open, format!("unclosed '(' of :{name}(; add ')'"))),
        }
    }
}

fn combinator(ch: char) -> Combinator {
    match ch {
        '>' => Combinator::Child,
        '+' => Combinator::NextSibling,
        _ => Combinator::SubsequentSibling,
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

/// One complex selector. `nested`: inside the `()` of a pseudo-class, so
/// a `)` ends it.
fn parse_complex(c: &mut Cursor, nested: bool) -> Result<Selector, Diagnostic> {
    skip_ws_comments(c)?;
    let mut parts = Vec::new();
    let mut combinators = Vec::new();
    loop {
        let pos = c.pos();
        match parse_compound(c)? {
            Some(compound) => parts.push(compound),
            None => return Err(missing_compound(c, pos, parts.is_empty())),
        }
        // (the matcher calls itself once per part along `+` and `~`)
        if parts.len() > MAX_PARTS {
            return Err(diag(pos, format!("a selector has at most {MAX_PARTS} parts")));
        }
        let had_ws = skip_ws_comments(c)?;
        match c.peek() {
            None | Some(',') => break,
            Some(')') if nested => break,
            Some(_) if parts.last().is_some_and(|p: &Compound| p.part.is_some()) => {
                return Err(diag(c.pos(), "::part(name) must be the end of a selector"));
            }
            Some(_) if parts.last().is_some_and(|p: &Compound| p.generated.is_some()) => {
                return Err(diag(c.pos(), "::before and ::after must be the end of a selector"));
            }
            Some(ch @ ('>' | '+' | '~')) => {
                c.bump();
                skip_ws_comments(c)?;
                combinators.push(combinator(ch));
            }
            Some(_) if had_ws => combinators.push(Combinator::Descendant),
            Some(ch) => return Err(diag(c.pos(), format!("unexpected '{ch}' in selector"))),
        }
    }
    let specificity = specificity(&parts);
    Ok(Selector { parts, combinators, specificity })
}

fn missing_compound(c: &Cursor, pos: Pos, first: bool) -> Diagnostic {
    match c.peek() {
        None | Some(',' | ')') if first => diag(pos, "expected a selector, found nothing"),
        None | Some(',' | ')') => diag(pos, "expected a selector after the combinator"),
        Some(ch @ ('>' | '+' | '~')) => diag(pos, format!("a selector cannot start with '{ch}'")),
        Some('\\') => diag(pos, "a backslash that escapes nothing in the selector"),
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

/// Read a CSS identifier (`-?[a-zA-Z_][a-zA-Z0-9_-]*` or `--...`), with
/// CSS escapes: `\:` is a `:` (any char but a line break after a
/// backslash stands for itself) and `\3A ` is the char with that hex code
/// (one space after it ends the code). So `mylib\:card` is the type
/// `mylib:card`.
fn read_ident<'a>(c: &mut Cursor<'a>) -> Option<Cow<'a, str>> {
    let rest = c.rest();
    let escape_at = |i: usize| rest[i..].starts_with('\\') && rest[i + 1..].chars().next().is_some_and(|ch| ch != '\n' && ch != '\r' && ch != '\x0c');
    let mut chars = rest.char_indices();
    let ok = match chars.next() {
        Some((_, '-')) => match chars.next() {
            Some((i, ch)) => ch == '-' || is_ident_start(ch) || (ch == '\\' && escape_at(i)),
            None => false,
        },
        Some((_, '\\')) => escape_at(0),
        Some((_, ch)) => is_ident_start(ch),
        None => false,
    };
    if !ok {
        return None;
    }
    let end = rest.char_indices().find(|&(_, ch)| !is_ident_char(ch)).map_or(rest.len(), |(i, _)| i);
    if !(end < rest.len() && escape_at(end)) {
        c.advance_to(c.i + end);
        return Some(Cow::Borrowed(&rest[..end]));
    }
    // with escapes: the name is built
    let mut out = String::from(&rest[..end]);
    let mut i = end;
    loop {
        if escape_at(i) {
            i += 1;
            let hex: String = rest[i..].chars().take_while(char::is_ascii_hexdigit).take(6).collect();
            if hex.is_empty() {
                let ch = rest[i..].chars().next().unwrap_or('\u{FFFD}');
                out.push(ch);
                i += ch.len_utf8();
            } else {
                i += hex.len();
                let code = u32::from_str_radix(&hex, 16).unwrap_or(0);
                out.push(char::from_u32(code).filter(|&ch| ch != '\0').unwrap_or('\u{FFFD}'));
                // one white space after the code belongs to it
                if rest[i..].starts_with([' ', '\t', '\n']) {
                    i += 1;
                }
            }
            continue;
        }
        match rest[i..].chars().next() {
            Some(ch) if is_ident_char(ch) => {
                out.push(ch);
                i += ch.len_utf8();
            }
            _ => break,
        }
    }
    c.advance_to(c.i + i);
    Some(Cow::Owned(out))
}

fn expect_ident<'a>(c: &mut Cursor<'a>, what: &str) -> Result<Cow<'a, str>, Diagnostic> {
    let pos = c.pos();
    read_ident(c).ok_or_else(|| match c.peek() {
        Some('\\') => diag(pos, format!("expected {what}, found a backslash that escapes nothing")),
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
                let save = c.clone();
                // the parts of a view transition: `::view-transition-group(card)`
                if let Some(mut vt) = view_transition_part(c, pos)? {
                    // The parts belong to the root: `html` and `:root` say
                    // nothing more. Other conditions (`.dark::view-transition-old(root)`)
                    // must hold for the node the parts are in.
                    comp.pseudo.retain(|p| *p != PseudoClass::Root);
                    if comp.tag.as_deref() == Some("html") {
                        comp.tag = None;
                    }
                    if comp != Compound::default() {
                        let parts = vec![comp, Compound { tag: vt.tag.clone(), attrs: vt.attrs.clone(), ..Compound::default() }];
                        let specificity = specificity(&parts[..1]);
                        vt.pseudo.push(PseudoClass::Is(vec![Selector { parts, combinators: vec![Combinator::Descendant], specificity }]));
                    }
                    return Ok(Some(vt));
                }
                *c = save.clone();
                if let Some(part) = element_part(c, pos, &comp)? {
                    return Ok(Some(part));
                }
                *c = save.clone();
                match read_ident(c).as_deref().and_then(generated) {
                    Some(g) if g.is_scrollbar() => comp.generated = Some(scrollbar_state(c, g)?),
                    Some(g) => comp.generated = Some(g),
                    None => {
                        *c = save;
                        comp.part = Some(parse_part(c, pos)?);
                    }
                }
            }
            Some(':') => {
                c.bump();
                let save = c.clone();
                let name = read_ident(c);
                let name = name.as_deref();
                // (the old form with one colon: `:before`, `:first-line`)
                if let Some(g) = name.and_then(generated).filter(|g| matches!(g, Generated::Before | Generated::After | Generated::FirstLine | Generated::FirstLetter)) {
                    comp.generated = Some(g);
                } else if name.is_some_and(|n| n.eq_ignore_ascii_case("host")) {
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
        if comp.generated.is_some() && (comp.part.is_some() || matches!(c.peek(), Some('#' | '.' | '[' | ':' | '*'))) {
            return Err(diag(c.pos(), "::before and ::after must be the end of a selector"));
        }
    }
    Ok(any.then_some(comp))
}

/// The parts of a view transition, after the `::`: `view-transition`,
/// and `view-transition-group`, `-image-pair`, `-old` and `-new` with a
/// name or `*`. The engine makes them as nodes of the type of that name
/// with the property `view-transition-name`. None (and the cursor moved):
/// another pseudo-element.
fn view_transition_part(c: &mut Cursor, pos: Pos) -> Result<Option<Compound>, Diagnostic> {
    let Some(name) = read_ident(c) else { return Ok(None) };
    let name = name.to_ascii_lowercase();
    let tag = match name.as_str() {
        "view-transition" => return Ok(Some(Compound { tag: Some(name), ..Compound::default() })),
        "view-transition-group" | "view-transition-image-pair" | "view-transition-old" | "view-transition-new" => name,
        _ => return Ok(None),
    };
    if !c.eat("(") {
        return Err(diag(pos, format!("::{tag} needs a name or *: ::{tag}(card)")));
    }
    skip_ws_comments(c)?;
    let arg = if c.eat("*") { None } else { Some(expect_ident(c, "a view transition name or *")?.to_string()) };
    skip_ws_comments(c)?;
    if !c.eat(")") {
        return Err(diag(c.pos(), format!("expected ')' to close ::{tag}(")));
    }
    // `:only-child` (and `:not(:only-child)`) may follow, as View
    // Transitions 1 allows: an old picture with no new one, say. The parts
    // are nodes, so it is matched as on any node.
    let mut pseudo = Vec::new();
    while c.peek() == Some(':') && !c.rest().starts_with("::") {
        let at = c.pos();
        c.bump();
        let p = parse_pseudo(c, at)?;
        let only = |p: &PseudoClass| *p == PseudoClass::OnlyChild;
        let fits = match &p {
            PseudoClass::Not(list) => list.iter().all(|s| s.parts.len() == 1 && s.parts[0] == Compound { pseudo: vec![PseudoClass::OnlyChild], ..Compound::default() }),
            p => only(p),
        };
        if !fits {
            return Err(diag(at, format!("'{p}' cannot follow ::{tag}(); it takes :only-child and :not(:only-child)")));
        }
        pseudo.push(p);
    }
    if matches!(c.peek(), Some('#' | '.' | '[' | ':' | '*')) {
        return Err(diag(c.pos(), format!("::{tag}() must be the end of a selector")));
    }
    let attrs = arg.map(|a| vec![AttrMatch::Equals("view-transition-name".to_string(), a)]).unwrap_or_default();
    Ok(Some(Compound { tag: Some(tag), attrs, pseudo, ..Compound::default() }))
}

/// `::details-content` and `::file-selector-button`, after the `::`, on
/// `comp` (the compound before them). They make no node: the first is
/// the children of a `details` but its first `summary` (`:is(X > *)`
/// and `:where(:not(summary:first-of-type))`), the second is the file
/// input itself, which is a button (`file-input`). None (and the cursor
/// moved): another pseudo-element.
fn element_part(c: &mut Cursor, pos: Pos, comp: &Compound) -> Result<Option<Compound>, Diagnostic> {
    let Some(name) = read_ident(c) else { return Ok(None) };
    let name = name.to_ascii_lowercase();
    if !matches!(name.as_str(), "details-content" | "file-selector-button") {
        return Ok(None);
    }
    // user action pseudo-classes may follow (Selectors 4): `::file-selector-button:hover`
    let mut user = Vec::new();
    while c.peek() == Some(':') && !c.rest().starts_with("::") {
        let at = c.pos();
        c.bump();
        match parse_pseudo(c, at)? {
            p @ (PseudoClass::Hover | PseudoClass::Active | PseudoClass::Focus | PseudoClass::FocusVisible | PseudoClass::FocusWithin) => user.push(p),
            p => return Err(diag(at, format!("'{p}' cannot follow ::{name}; it takes :hover, :active, :focus, :focus-visible and :focus-within"))),
        }
    }
    if matches!(c.peek(), Some('#' | '.' | '[' | ':' | '*')) {
        return Err(diag(c.pos(), format!("::{name} must be the end of a selector")));
    }
    if name == "file-selector-button" {
        // `input[type=file]::file-selector-button` is the `file-input` node
        let mut out = comp.clone();
        out.pseudo.extend(user);
        if out.tag.as_deref().is_none_or(|t| t == "input") {
            out.tag = Some("file-input".to_string());
        }
        out.attrs.retain(|a| a.name() != "type");
        return Ok(Some(out));
    }
    let parts = vec![comp.clone(), Compound::default()];
    let host = Selector { specificity: specificity(&parts[..1]), parts, combinators: vec![Combinator::Child] };
    let summary = Compound { tag: Some("summary".to_string()), pseudo: vec![PseudoClass::FirstOfType], ..Compound::default() };
    let not_summary = Compound { pseudo: vec![PseudoClass::Not(vec![Selector { parts: vec![summary], combinators: Vec::new(), specificity: (0, 1, 1) }])], ..Compound::default() };
    let _ = pos;
    let mut pseudo = vec![PseudoClass::Is(vec![host]), PseudoClass::Where(vec![Selector { parts: vec![not_summary], combinators: Vec::new(), specificity: (0, 1, 1) }])];
    pseudo.extend(user);
    Ok(Some(Compound { pseudo, ..Compound::default() }))
}

/// A pseudo-element by name (`before`, `after`, `marker`, `placeholder`,
/// `selection`, `backdrop`, `first-line`, `first-letter`).
fn generated(name: &str) -> Option<Generated> {
    Some(match name.to_ascii_lowercase().as_str() {
        "before" => Generated::Before,
        "after" => Generated::After,
        "marker" => Generated::Marker,
        // (Chromium's old name)
        "placeholder" | "-webkit-input-placeholder" => Generated::Placeholder,
        "selection" => Generated::Selection,
        "backdrop" => Generated::Backdrop,
        "first-line" => Generated::FirstLine,
        "first-letter" => Generated::FirstLetter,
        "-webkit-scrollbar" => Generated::Scrollbar,
        "-webkit-scrollbar-thumb" => Generated::ScrollbarThumb,
        "-webkit-scrollbar-track" => Generated::ScrollbarTrack,
        "-webkit-scrollbar-corner" | "-webkit-scrollbar-button" | "-webkit-scrollbar-track-piece" | "-webkit-resizer" => Generated::ScrollbarOther,
        _ => return None,
    })
}

/// The pseudo-classes after a scroll bar part (`::-webkit-scrollbar-thumb:hover`).
/// `:hover` or `:active` alone after `::-webkit-scrollbar-thumb` is the
/// thumb under the pointer, or held. The other states of the parts
/// (`:horizontal`, `:decrement`, `:window-inactive`, `:hover` on the
/// track ...) are valid in Chromium, but renderfi's bars cannot tell
/// them apart: such a rule takes nothing, quietly (`ScrollbarOther`), as
/// the rules of the parts renderfi's bars do not have.
fn scrollbar_state(c: &mut Cursor, g: Generated) -> Result<Generated, Diagnostic> {
    const STATES: &[&str] = &["hover", "active", "horizontal", "vertical", "decrement", "increment", "start", "end", "double-button", "single-button", "no-button", "corner-present", "window-inactive", "enabled", "disabled"];
    let mut states = Vec::new();
    while c.peek() == Some(':') && !c.rest().starts_with("::") {
        let pos = c.pos();
        c.bump();
        let state = read_ident(c).unwrap_or_default().to_ascii_lowercase();
        if !STATES.contains(&state.as_str()) {
            return Err(diag(pos, format!("':{state}' on a scroll bar part is not supported; ::-webkit-scrollbar-thumb takes :hover and :active")));
        }
        states.push(state);
    }
    Ok(match (g, states.as_slice()) {
        (_, []) => g,
        (Generated::ScrollbarThumb, [s]) if s == "hover" => Generated::ScrollbarThumbHover,
        (Generated::ScrollbarThumb, [s]) if s == "active" => Generated::ScrollbarThumbActive,
        _ => Generated::ScrollbarOther,
    })
}

/// `::part(name)`, after the `::`.
fn parse_part(c: &mut Cursor, pos: Pos) -> Result<String, Diagnostic> {
    let name = read_ident(c).unwrap_or_default().to_ascii_lowercase();
    if name != "part" || c.peek() != Some('(') {
        return Err(diag(pos, format!("the pseudo-element '::{name}' is not supported; supported: ::before, ::after, ::first-line, ::first-letter, ::marker, ::placeholder, ::selection, ::backdrop, ::details-content, ::file-selector-button, ::part(name), ::-webkit-scrollbar and its parts, ::view-transition-old(name) and the other view transition parts")));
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
fn expect_ident_or_digits<'a>(c: &mut Cursor<'a>, what: &str) -> Result<Cow<'a, str>, Diagnostic> {
    if c.peek().is_some_and(|ch| ch.is_ascii_digit()) {
        let rest = c.rest();
        let end = rest.char_indices().find(|&(_, ch)| !is_ident_char(ch)).map_or(rest.len(), |(i, _)| i);
        c.advance_to(c.i + end);
        return Ok(Cow::Borrowed(&rest[..end]));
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
            attr_value(c, open, name, AttrOp::Equals)
        }
        Some(op @ ('~' | '|' | '^' | '$' | '*')) => {
            c.bump();
            if !c.eat("=") {
                return Err(diag(pos, format!("expected '=' after '{op}' in the attribute selector")));
            }
            let op = match op {
                '~' => AttrOp::Word,
                '|' => AttrOp::Dash,
                '^' => AttrOp::Prefix,
                '$' => AttrOp::Suffix,
                _ => AttrOp::Substring,
            };
            attr_value(c, open, name, op)
        }
        Some(ch) => Err(diag(pos, format!("unexpected '{ch}' in attribute selector; expected ']' or '='"))),
        None => Err(diag(open, "unclosed '['; add ']'")),
    }
}

/// The value of an attribute selector, an optional `i` or `s` flag, and
/// the `]`.
fn attr_value(c: &mut Cursor, open: Pos, name: String, op: AttrOp) -> Result<AttrMatch, Diagnostic> {
    skip_ws_comments(c)?;
    let value = match c.peek() {
        Some(q @ ('"' | '\'')) => read_string(c, q)?,
        _ => expect_ident_or_digits(c, "an attribute value (an identifier or a quoted string)")?.to_string(),
    };
    skip_ws_comments(c)?;
    let any_case = match c.peek() {
        Some('i' | 'I') => true,
        Some('s' | 'S') => false,
        Some(']') => {
            c.bump();
            return Ok(if op == AttrOp::Equals { AttrMatch::Equals(name, value) } else { AttrMatch::Op(name, op, value, false) });
        }
        Some(_) => return Err(diag(c.pos(), "expected ']' to close the attribute selector (or the flag 'i' or 's')")),
        None => return Err(diag(open, "unclosed '['; add ']'")),
    };
    c.bump();
    skip_ws_comments(c)?;
    if !c.eat("]") {
        return Err(diag(open, "unclosed '['; add ']'"));
    }
    Ok(if op == AttrOp::Equals && !any_case { AttrMatch::Equals(name, value) } else { AttrMatch::Op(name, op, value, any_case) })
}

/// `an+b` of `:nth-child()`: `odd`, `even`, `3`, `2n`, `2n+1`, `-n + 3`.
fn parse_an_b(text: &str) -> Option<(i32, i32)> {
    let s: String = text.chars().filter(|c| !c.is_whitespace()).collect::<String>().to_ascii_lowercase();
    match s.as_str() {
        "odd" => return Some((2, 1)),
        "even" => return Some((2, 0)),
        _ => {}
    }
    let Some((a, b)) = s.split_once('n') else { return Some((0, s.parse().ok()?)) };
    let a = match a {
        "" | "+" => 1,
        "-" => -1,
        a => a.parse().ok()?,
    };
    let b = if b.is_empty() { 0 } else { b.strip_prefix('+').filter(|r| !r.starts_with(['+', '-'])).unwrap_or(b).parse().ok()? };
    Some((a, b))
}

/// The argument of `:nth-child(` and its relatives, through the `)`.
fn parse_nth(c: &mut Cursor, name: &str, pos: Pos) -> Result<Nth, Diagnostic> {
    let (last, of_type) = (name.contains("last"), name.ends_with("of-type"));
    let mut formula = String::new();
    let mut of = None;
    loop {
        match c.peek() {
            None => return Err(diag(pos, format!("unclosed '(' of :{name}(; add ')'"))),
            Some(')') => {
                c.bump();
                break;
            }
            // ` of S`
            Some('o' | 'O') if formula.ends_with(char::is_whitespace) && c.rest().as_bytes().get(..2).is_some_and(|b| b.eq_ignore_ascii_case(b"of")) && c.rest()[2..].starts_with(char::is_whitespace) => {
                if of_type {
                    return Err(diag(c.pos(), format!(":{name}() takes no 'of' selector")));
                }
                c.advance_to(c.i + 2);
                of = Some(parse_arguments(c, name, false)?.into_iter().map(|r| r.selector).collect());
                break;
            }
            Some(ch) => {
                formula.push(ch);
                c.bump();
            }
        }
    }
    let (a, b) = parse_an_b(&formula).ok_or_else(|| diag(pos, format!("':{name}({})' is not understood; write a number, odd, even or a form like 2n+1", formula.trim())))?;
    Ok(Nth { a, b, last, of_type, of })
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
        let name = read_ident(c).unwrap_or_default();
        return Err(diag(pos, format!("pseudo-elements like '::{name}' are not supported; use a real child element")));
    }
    let name = expect_ident(c, "a pseudo-class name after ':'")?.to_ascii_lowercase();
    if c.peek() == Some('(') {
        c.bump();
        let plain = |list: Vec<Relative>| list.into_iter().map(|r| r.selector).collect();
        return Ok(match name.as_str() {
            "not" => PseudoClass::Not(plain(parse_arguments(c, &name, false)?)),
            "is" => PseudoClass::Is(plain(parse_arguments(c, &name, false)?)),
            "where" => PseudoClass::Where(plain(parse_arguments(c, &name, false)?)),
            "has" => PseudoClass::Has(parse_arguments(c, &name, true)?),
            "nth-child" | "nth-last-child" | "nth-of-type" | "nth-last-of-type" => PseudoClass::Nth(Box::new(parse_nth(c, &name, pos)?)),
            "state" => {
                let close = c.rest().find(')').ok_or_else(|| diag(pos, "unclosed '(' of :state(; add ')'"))?;
                let arg = c.rest()[..close].trim().to_string();
                c.advance_to(c.i + close + 1);
                let ident = !arg.is_empty() && !arg.starts_with(|ch: char| ch.is_ascii_digit()) && arg.chars().all(|ch| ch.is_alphanumeric() || ch == '-' || ch == '_');
                if !ident {
                    return Err(diag(pos, format!("':state({arg})' needs a name, like :state(checked)")));
                }
                PseudoClass::State(arg)
            }
            "dir" | "lang" => {
                let close = c.rest().find(')').ok_or_else(|| diag(pos, format!("unclosed '(' of :{name}(; add ')'")))?;
                let arg = c.rest()[..close].to_string();
                c.advance_to(c.i + close + 1);
                let words: Vec<String> = arg.split(',').map(|w| w.trim().trim_matches(['"', '\'']).to_ascii_lowercase()).collect();
                if name == "dir" {
                    match words.as_slice() {
                        [w] if w == "rtl" || w == "ltr" => PseudoClass::Dir(w == "rtl"),
                        _ => return Err(diag(pos, format!("':dir({})' needs ltr or rtl", arg.trim()))),
                    }
                } else {
                    if words.iter().any(|w| w.is_empty()) {
                        return Err(diag(pos, format!("':lang({})' needs language codes, like :lang(en, fr-ca)", arg.trim())));
                    }
                    PseudoClass::Lang(words)
                }
            }
            _ => return Err(diag(pos, format!("the pseudo-class ':{name}()' is not supported; supported: {SUPPORTED_PSEUDO}"))),
        });
    }
    Ok(match name.as_str() {
        "focus-within" => PseudoClass::FocusWithin,
        "focus-visible" => PseudoClass::FocusVisible,
        "placeholder-shown" => PseudoClass::PlaceholderShown,
        "enabled" => PseudoClass::Enabled,
        "read-write" => PseudoClass::ReadWrite,
        "read-only" => PseudoClass::ReadOnly,
        "only-child" => PseudoClass::OnlyChild,
        "first-of-type" => PseudoClass::FirstOfType,
        "last-of-type" => PseudoClass::LastOfType,
        "only-of-type" => PseudoClass::OnlyOfType,
        "empty" => PseudoClass::Empty,
        "hover" => PseudoClass::Hover,
        "active" => PseudoClass::Active,
        "focus" => PseudoClass::Focus,
        "disabled" => PseudoClass::Disabled,
        "checked" => PseudoClass::Checked,
        "drop-target" => PseudoClass::DropTarget,
        "dragging" => PseudoClass::Dragging,
        "valid" => PseudoClass::Valid,
        "invalid" => PseudoClass::Invalid,
        "user-invalid" => PseudoClass::UserInvalid,
        "first-child" => PseudoClass::FirstChild,
        "last-child" => PseudoClass::LastChild,
        "root" => PseudoClass::Root,
        "loading" => PseudoClass::Loading,
        "link" | "any-link" => PseudoClass::AnyLink,
        "visited" => PseudoClass::Visited,
        "target" => PseudoClass::Target,
        "exiting" => PseudoClass::Exiting,
        "broken" => PseudoClass::Broken,
        // (the name the browsers had before `:autofill`)
        "-webkit-autofill" => PseudoClass::Form(crate::state::AUTOFILL),
        n if crate::FORM_PSEUDO.iter().any(|(x, _)| *x == n) => PseudoClass::Form(crate::FORM_PSEUDO.iter().find(|(x, _)| *x == n).map_or(0, |p| p.1)),
        _ => {
            return Err(diag(pos, format!("unsupported pseudo-class ':{name}'; supported: {SUPPORTED_PSEUDO}")));
        }
    })
}

fn specificity(parts: &[Compound]) -> (u16, u16, u16) {
    let mut s = (0u16, 0u16, 0u16);
    let add = |s: &mut (u16, u16, u16), x: (u16, u16, u16)| *s = (s.0.saturating_add(x.0), s.1.saturating_add(x.1), s.2.saturating_add(x.2));
    // the most specific selector of a list
    let most = |list: &mut dyn Iterator<Item = &Selector>| list.map(|x| x.specificity).max().unwrap_or_default();
    for p in parts {
        let b = p.classes.len() + p.attrs.len() + p.host as usize;
        add(&mut s, (p.id.is_some() as u16, b.min(u16::MAX as usize) as u16, p.tag.is_some() as u16 + p.part.is_some() as u16 + p.generated.is_some() as u16));
        for pseudo in &p.pseudo {
            // as in CSS: :is(), :not() and :has() count as their most
            // specific argument, :where() as nothing, the others as a class
            match pseudo {
                PseudoClass::Where(_) => {}
                PseudoClass::Not(list) | PseudoClass::Is(list) => add(&mut s, most(&mut list.iter())),
                PseudoClass::Has(list) => add(&mut s, most(&mut list.iter().map(|r| &r.selector))),
                PseudoClass::Nth(n) => {
                    add(&mut s, (0, 1, 0));
                    add(&mut s, most(&mut n.of.iter().flatten()));
                }
                _ => add(&mut s, (0, 1, 0)),
            }
        }
    }
    s
}

// ---- printing ------------------------------------------------------------------

/// A name as CSS writes it: chars that cannot be in a name are escaped
/// (`mylib:card` is `mylib\:card`).
fn escaped(name: &str) -> Cow<'_, str> {
    if name.chars().all(is_ident_char) {
        return Cow::Borrowed(name);
    }
    let mut out = String::with_capacity(name.len() + 4);
    for ch in name.chars() {
        match ch {
            _ if is_ident_char(ch) => out.push(ch),
            ' ' | '\t' | '\n' | '\r' | '\x0c' => out.push_str(&format!("\\{:x} ", ch as u32)),
            _ => {
                out.push('\\');
                out.push(ch);
            }
        }
    }
    Cow::Owned(out)
}

/// `a, b` for the arguments of a pseudo-class.
fn list(selectors: &[Selector]) -> String {
    selectors.iter().map(|s| s.to_string()).collect::<Vec<_>>().join(", ")
}

fn combinator_text(c: Combinator) -> &'static str {
    match c {
        Combinator::Descendant => " ",
        Combinator::Child => " > ",
        Combinator::NextSibling => " + ",
        Combinator::SubsequentSibling => " ~ ",
    }
}

impl fmt::Display for PseudoClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            PseudoClass::Not(l) => return write!(f, ":not({})", list(l)),
            PseudoClass::Is(l) => return write!(f, ":is({})", list(l)),
            PseudoClass::Where(l) => return write!(f, ":where({})", list(l)),
            PseudoClass::Has(l) => {
                let items: Vec<String> = l.iter().map(|r| format!("{}{}", combinator_text(r.first).trim_start(), r.selector)).collect();
                return write!(f, ":has({})", items.join(", "));
            }
            PseudoClass::Nth(n) => {
                let name = match (n.last, n.of_type) {
                    (false, false) => "nth-child",
                    (true, false) => "nth-last-child",
                    (false, true) => "nth-of-type",
                    (true, true) => "nth-last-of-type",
                };
                write!(f, ":{name}({}n{:+}", n.a, n.b)?;
                if let Some(of) = &n.of {
                    write!(f, " of {}", list(of))?;
                }
                return f.write_str(")");
            }
            PseudoClass::FocusWithin => ":focus-within",
            PseudoClass::FocusVisible => ":focus-visible",
            PseudoClass::PlaceholderShown => ":placeholder-shown",
            PseudoClass::Enabled => ":enabled",
            PseudoClass::ReadWrite => ":read-write",
            PseudoClass::ReadOnly => ":read-only",
            PseudoClass::OnlyChild => ":only-child",
            PseudoClass::FirstOfType => ":first-of-type",
            PseudoClass::LastOfType => ":last-of-type",
            PseudoClass::OnlyOfType => ":only-of-type",
            PseudoClass::Empty => ":empty",
            PseudoClass::Dir(rtl) => return write!(f, ":dir({})", if *rtl { "rtl" } else { "ltr" }),
            PseudoClass::Lang(l) => return write!(f, ":lang({})", l.join(", ")),
            PseudoClass::AnyLink => ":any-link",
            PseudoClass::Visited => ":visited",
            PseudoClass::Target => ":target",
            PseudoClass::Exiting => ":exiting",
            // (the rule is in an `@starting-style` block)
            PseudoClass::Starting => "",
            PseudoClass::Hover => ":hover",
            PseudoClass::Active => ":active",
            PseudoClass::Focus => ":focus",
            PseudoClass::Disabled => ":disabled",
            PseudoClass::Checked => ":checked",
            PseudoClass::DropTarget => ":drop-target",
            PseudoClass::Dragging => ":dragging",
            PseudoClass::Valid => ":valid",
            PseudoClass::Invalid => ":invalid",
            PseudoClass::UserInvalid => ":user-invalid",
            PseudoClass::FirstChild => ":first-child",
            PseudoClass::LastChild => ":last-child",
            PseudoClass::Root => ":root",
            PseudoClass::Loading => ":loading",
            PseudoClass::Broken => ":broken",
            PseudoClass::Form(bit) => return write!(f, ":{}", crate::FORM_PSEUDO.iter().find(|p| p.1 == *bit).map_or("", |p| p.0)),
            PseudoClass::State(name) => return write!(f, ":state({name})"),
            // (the rule is in an `@scope` block with a lower limit)
            PseudoClass::InScope(_) => "",
        })
    }
}

impl fmt::Display for Compound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let empty = self.id.is_none() && self.classes.is_empty() && self.pseudo.is_empty() && self.attrs.is_empty() && !self.host;
        match &self.tag {
            Some(t) => f.write_str(&escaped(t))?,
            None if empty => f.write_str("*")?,
            None => {}
        }
        if let Some(id) = &self.id {
            write!(f, "#{}", escaped(id))?;
        }
        for c in &self.classes {
            write!(f, ".{}", escaped(c))?;
        }
        for a in &self.attrs {
            let quoted = |v: &str| v.replace('\\', "\\\\").replace('"', "\\\"");
            match a {
                AttrMatch::Exists(n) => write!(f, "[{n}]")?,
                AttrMatch::Equals(n, v) => write!(f, "[{n}=\"{}\"]", quoted(v))?,
                AttrMatch::Op(n, op, v, any_case) => {
                    let op = match op {
                        AttrOp::Equals => "=",
                        AttrOp::Prefix => "^=",
                        AttrOp::Suffix => "$=",
                        AttrOp::Substring => "*=",
                        AttrOp::Word => "~=",
                        AttrOp::Dash => "|=",
                    };
                    write!(f, "[{n}{op}\"{}\"{}]", quoted(v), if *any_case { " i" } else { "" })?
                }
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
        match self.generated {
            Some(Generated::Before) => f.write_str("::before")?,
            Some(Generated::After) => f.write_str("::after")?,
            Some(Generated::Marker) => f.write_str("::marker")?,
            Some(Generated::Placeholder) => f.write_str("::placeholder")?,
            Some(Generated::Selection) => f.write_str("::selection")?,
            Some(Generated::Scrollbar) => f.write_str("::-webkit-scrollbar")?,
            Some(Generated::ScrollbarThumb) => f.write_str("::-webkit-scrollbar-thumb")?,
            Some(Generated::ScrollbarThumbHover) => f.write_str("::-webkit-scrollbar-thumb:hover")?,
            Some(Generated::ScrollbarThumbActive) => f.write_str("::-webkit-scrollbar-thumb:active")?,
            Some(Generated::ScrollbarTrack) => f.write_str("::-webkit-scrollbar-track")?,
            Some(Generated::ScrollbarOther) => f.write_str("::-webkit-scrollbar-corner")?,
            Some(Generated::Backdrop) => f.write_str("::backdrop")?,
            Some(Generated::FirstLine) => f.write_str("::first-line")?,
            Some(Generated::FirstLetter) => f.write_str("::first-letter")?,
            None => {}
        }
        Ok(())
    }
}

impl fmt::Display for Selector {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, part) in self.parts.iter().enumerate() {
            if i > 0 {
                f.write_str(combinator_text(self.combinators.get(i - 1).copied().unwrap_or(Combinator::Descendant)))?;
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
    // `x::before`: `el` is the generated node, the compound matches its parent
    if let Some(g) = last.generated {
        // (the element of a backdrop is inside it, the others' outside)
        let owner = if g == Generated::Backdrop { el.first_child() } else { el.parent() };
        return el.tag() == g.tag() && owner.is_some_and(|p| match_from(sel, n, p, scope) == Match::Yes);
    }
    // (a `::before` or `::after` node is no element for a selector that
    // does not name it: `.x > :not(.y)`, `.x *`)
    if el.is_pseudo_element() {
        return false;
    }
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

/// The value of attribute `name` on `el` or the nearest element above it
/// that has one (`dir`, `lang`); `auto` does not count for `dir`.
fn inherited_attr<E: Element>(el: E, name: &str) -> Option<String> {
    let mut at = Some(el);
    while let Some(e) = at {
        if let Some(v) = e.attr(name).filter(|v| !v.is_empty() && !(name == "dir" && v.eq_ignore_ascii_case("auto"))) {
            return Some(v.to_string());
        }
        at = e.parent();
    }
    None
}

/// Does `host` fit a `::before` or `::after` selector (the generated node
/// itself not looked at)?
pub(crate) fn matches_host<E: Element>(sel: &Selector, host: E, scope: Option<u32>) -> bool {
    !sel.parts.is_empty() && match_from(sel, sel.parts.len() - 1, host, scope) == Match::Yes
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
        return if ok && idx == 0 && compound_matches_in(c, el, scope) { Match::Yes } else { Match::Higher };
    }
    // A `:has()` in the compound looks at the elements below `el`: it is
    // looked at last, when the rest of the selector fits (`html[data-x]
    // body *:not(:has(.a))` walks below no element outside such a page).
    let costly = c.pseudo.iter().any(costly);
    let part = if costly { Part::Cheap } else { Part::All };
    if scope.is_some_and(|s| el.scope() != s) || !compound_part(c, el, scope, part) {
        return Match::Higher;
    }
    let left = match_left(sel, idx, el, scope);
    if costly && left == Match::Yes && !compound_part(c, el, scope, Part::Costly) {
        return Match::Higher;
    }
    left
}

/// Match `parts[..idx]`, left of the combinator before `parts[idx]`,
/// which fits `el`.
fn match_left<E: Element>(sel: &Selector, idx: usize, el: E, scope: Option<u32>) -> Match {
    if idx == 0 {
        return Match::Yes;
    }
    match sel.combinators[idx - 1] {
        Combinator::Child => match parent_in(el, scope) {
            Some(p) => match_from(sel, idx - 1, p, scope),
            None => Match::Never,
        },
        // (a sibling that does not fit says nothing about the elements
        // higher up: they have other siblings)
        Combinator::NextSibling => match prev_el(el) {
            Some(p) if match_from(sel, idx - 1, p, scope) == Match::Yes => Match::Yes,
            _ => Match::Higher,
        },
        Combinator::SubsequentSibling => {
            let mut cur = prev_el(el);
            while let Some(p) = cur {
                if match_from(sel, idx - 1, p, scope) == Match::Yes {
                    return Match::Yes;
                }
                cur = prev_el(p);
            }
            Match::Higher
        }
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

/// One of `list` matches `el` (as the last compound of the selector).
fn any_matches<E: Element>(list: &[Selector], el: E, scope: Option<u32>) -> bool {
    list.iter().any(|s| !s.parts.is_empty() && match_from(s, s.parts.len() - 1, el, scope) == Match::Yes)
}

/// False when some compound of `sel` names a tag, an id or a class that
/// no element of the document of `el` has: then nothing matches `sel`.
/// (`:has(.empty)` on a page without such an element costs no walk.)
fn may_be_there<E: Element>(sel: &Selector, el: E) -> bool {
    use crate::Name;
    sel.parts.iter().all(|c| {
        c.id.as_ref().is_none_or(|id| el.document_may_have(Name::Id, id))
            && c.classes.iter().all(|class| el.document_may_have(Name::Class, class))
            && c.tag.as_ref().is_none_or(|tag| el.document_may_have(Name::Tag, tag))
    })
}

/// Is there an element for `parts[idx..]` when `parts[idx]` stands to
/// `from` as `how` says? Searches forward: below `from`, or after it.
fn find_forward<E: Element>(sel: &Selector, idx: usize, from: E, how: Combinator, scope: Option<u32>) -> bool {
    let fits = |x: E| {
        scope.is_none_or(|s| x.scope() == s)
            && compound_matches_in(&sel.parts[idx], x, scope)
            && (idx + 1 == sel.parts.len() || find_forward(sel, idx + 1, x, sel.combinators[idx], scope))
    };
    match how {
        Combinator::NextSibling => next_el(from).is_some_and(fits),
        Combinator::SubsequentSibling => std::iter::successors(next_el(from), |&x| next_el(x)).any(fits),
        Combinator::Child => std::iter::successors(first_el(from), |&x| next_el(x)).any(fits),
        Combinator::Descendant => from.any_below(&mut |x| fits(x)),
    }
}

/// The sibling before `el` that selectors see: `::before` and `::after`
/// nodes are no siblings (the engine's list may hold them).
fn prev_el<E: Element>(el: E) -> Option<E> {
    std::iter::successors(el.prev_sibling(), |x| x.prev_sibling()).find(|x| !x.is_pseudo_element())
}

/// The sibling after `el` that selectors see (see [`prev_el`]).
fn next_el<E: Element>(el: E) -> Option<E> {
    std::iter::successors(el.next_sibling(), |x| x.next_sibling()).find(|x| !x.is_pseudo_element())
}

/// The first child of `el` that selectors see (see [`prev_el`]).
fn first_el<E: Element>(el: E) -> Option<E> {
    el.first_child().and_then(|c| if c.is_pseudo_element() { next_el(c) } else { Some(c) })
}

/// Is the element number `a*n + b` among the siblings `nth` counts?
fn nth_matches<E: Element>(nth: &Nth, el: E, scope: Option<u32>) -> bool {
    let pos = if !nth.of_type && nth.of.is_none() {
        let (i, n) = el.sibling_position();
        if nth.last { n - i.min(n) } else { i + 1 }
    } else {
        let counts = |x: E| match &nth.of {
            Some(of) => any_matches(of, x, scope),
            None => x.element_name().eq_ignore_ascii_case(el.element_name()),
        };
        if !counts(el) {
            return false;
        }
        let step = |x: &E| if nth.last { next_el(*x) } else { prev_el(*x) };
        1 + std::iter::successors(step(&el), step).filter(|x| counts(*x)).count()
    };
    let (pos, a, b) = (pos as i64, nth.a as i64, nth.b as i64);
    if a == 0 { pos == b } else { (pos - b) % a == 0 && (pos - b) / a >= 0 }
}

/// A sibling of the same type before (`back`) or after the element.
fn has_type_sibling<E: Element>(el: E, back: bool) -> bool {
    let step = |x: &E| if back { prev_el(*x) } else { next_el(*x) };
    std::iter::successors(step(&el), step).any(|x| x.element_name().eq_ignore_ascii_case(el.element_name()))
}

fn attr_op_matches(op: AttrOp, have: &str, want: &str, any_case: bool) -> bool {
    if any_case {
        return attr_op_matches(op, &have.to_ascii_lowercase(), &want.to_ascii_lowercase(), false);
    }
    match op {
        AttrOp::Equals => have == want,
        // (as in CSS: an empty value matches nothing)
        AttrOp::Prefix => !want.is_empty() && have.starts_with(want),
        AttrOp::Suffix => !want.is_empty() && have.ends_with(want),
        AttrOp::Substring => !want.is_empty() && have.contains(want),
        AttrOp::Word => !want.is_empty() && have.split_ascii_whitespace().any(|w| w == want),
        AttrOp::Dash => have == want || have.strip_prefix(want).is_some_and(|r| r.starts_with('-')),
    }
}

/// Match one compound, with no scope rules for the selectors inside its
/// pseudo-classes.
/// `el` is inside the scope of `@scope (root) to (limit)`: going up from
/// it (it too), a root comes before a limit.
fn in_scope<E: Element>(s: &crate::ScopeLimit, el: E, scope: Option<u32>) -> bool {
    let mut at = Some(el);
    while let Some(n) = at {
        if any_matches(&s.root, n, scope) {
            return true;
        }
        if any_matches(&s.limit, n, scope) {
            return false;
        }
        at = parent_in(n, scope);
    }
    false
}

pub(crate) fn compound_matches<E: Element>(c: &Compound, el: E) -> bool {
    compound_matches_in(c, el, None)
}

fn compound_matches_in<E: Element>(c: &Compound, el: E, scope: Option<u32>) -> bool {
    compound_part(c, el, scope, Part::All)
}

/// Which part of a compound [`compound_part`] matches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Part {
    All,
    /// All but the pseudo-classes that look below the element (`costly`).
    Cheap,
    /// Only those.
    Costly,
}

/// The pseudo-class looks at the elements below the element: a `:has()`,
/// also inside `:not()`, `:is()` or `:where()`.
fn costly(p: &PseudoClass) -> bool {
    match p {
        PseudoClass::Has(_) => true,
        PseudoClass::Not(list) | PseudoClass::Is(list) | PseudoClass::Where(list) => list.iter().any(|s| s.parts.iter().any(|c| c.pseudo.iter().any(costly))),
        _ => false,
    }
}

fn compound_part<E: Element>(c: &Compound, el: E, scope: Option<u32>, part: Part) -> bool {
    if part == Part::Costly {
        return c.pseudo.iter().filter(|p| costly(p)).all(|p| pseudo_matches(p, el, scope, el.state()));
    }
    if let Some(id) = &c.id
        && el.id() != Some(id.as_str())
    {
        return false;
    }
    if let Some(tag) = &c.tag
        && !el.tag().eq_ignore_ascii_case(tag)
        && (c.types_only || !el.tag_alias().is_some_and(|a| a.eq_ignore_ascii_case(tag)))
    {
        return false;
    }
    if !c.classes.iter().all(|cl| el.has_class(cl)) {
        return false;
    }
    for a in &c.attrs {
        let name = a.name();
        let have = if name == "id" { el.id().or_else(|| el.attr("id")) } else { el.attr(name) };
        let ok = match (have, a) {
            (None, _) => false,
            (Some(_), AttrMatch::Exists(_)) => true,
            (Some(h), AttrMatch::Equals(_, w)) => h == w.as_str(),
            (Some(h), AttrMatch::Op(_, op, w, any_case)) => attr_op_matches(*op, h, w, *any_case),
        };
        if !ok {
            return false;
        }
    }
    if !c.pseudo.is_empty() {
        let st = el.state();
        for p in &c.pseudo {
            if part == Part::Cheap && costly(p) {
                continue;
            }
            if !pseudo_matches(p, el, scope, st) {
                return false;
            }
        }
    }
    true
}

/// Does `el` (with the state bits `st`) have the pseudo-class `p`?
fn pseudo_matches<E: Element>(p: &PseudoClass, el: E, scope: Option<u32>, st: u32) -> bool {
    match p {
        PseudoClass::Hover => st & state::HOVER != 0,
        PseudoClass::Active => st & state::ACTIVE != 0,
        PseudoClass::Focus => st & state::FOCUS != 0,
        PseudoClass::FocusVisible => st & state::FOCUS_VISIBLE != 0,
        PseudoClass::Disabled => st & state::DISABLED != 0,
        PseudoClass::Checked => st & state::CHECKED != 0,
        PseudoClass::DropTarget => st & state::DROP_TARGET != 0,
        PseudoClass::Dragging => st & state::DRAGGING != 0,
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
        PseudoClass::Broken => st & state::BROKEN != 0,
        PseudoClass::FocusWithin => st & state::FOCUS_WITHIN != 0,
        PseudoClass::PlaceholderShown => el.placeholder_shown(),
        PseudoClass::Enabled => st & state::DISABLED == 0,
        PseudoClass::ReadWrite => st & state::READ_WRITE != 0,
        PseudoClass::ReadOnly => st & state::READ_WRITE == 0,
        PseudoClass::OnlyChild => el.sibling_position().1 == 1,
        PseudoClass::FirstOfType => !has_type_sibling(el, true),
        PseudoClass::LastOfType => !has_type_sibling(el, false),
        PseudoClass::OnlyOfType => !has_type_sibling(el, true) && !has_type_sibling(el, false),
        PseudoClass::Empty => first_el(el).is_none() && !el.has_text(),
        PseudoClass::Dir(rtl) => inherited_attr(el, "dir").is_some_and(|d| d.eq_ignore_ascii_case("rtl")) == *rtl,
        PseudoClass::Lang(list) => inherited_attr(el, "lang").is_some_and(|l| list.iter().any(|w| l.as_bytes().get(..w.len()).is_some_and(|b| b.eq_ignore_ascii_case(w.as_bytes())) && (l.len() == w.len() || l.as_bytes()[w.len()] == b'-'))),
        PseudoClass::AnyLink => el.attr("href").is_some_and(|h| !h.is_empty()),
        PseudoClass::Visited => false,
        PseudoClass::Target => st & state::TARGET != 0,
        PseudoClass::Exiting => st & state::EXITING != 0,
        PseudoClass::Starting => st & state::STARTING != 0,
        PseudoClass::Form(bit) => el.form_state() & bit != 0,
        PseudoClass::Nth(n) => nth_matches(n, el, scope),
        PseudoClass::Not(list) => !any_matches(list, el, scope),
        PseudoClass::Is(list) | PseudoClass::Where(list) => any_matches(list, el, scope),
        PseudoClass::Has(list) => list.iter().any(|r| !r.selector.parts.is_empty() && may_be_there(&r.selector, el) && find_forward(&r.selector, 0, el, r.first, scope)),
        PseudoClass::State(name) => el.attr("states").is_some_and(|s| s.split_ascii_whitespace().any(|w| w == name)),
        PseudoClass::InScope(s) => in_scope(s, el, scope),
    }
}
