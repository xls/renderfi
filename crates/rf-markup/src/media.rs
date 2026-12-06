//! `@media` conditions: media query lists with `,`, `not`, `and`, `or`,
//! nested parentheses, the range form (`(400px <= width < 800px)`), and
//! the features a native app can answer.
//!
//! A condition is a tree ([`Media`]) of leaves ([`MediaQuery`], a list of
//! bounds that must all hold). Some features are about the viewport (its
//! size, orientation, aspect ratio): they are tested at every update. The
//! others are about the environment ([`MediaEnv`]: color scheme, contrast,
//! pointer, mode, ...): the style index decides them once when it is made
//! ([`Media::with_env`]) and keeps only the viewport part.

use crate::cursor::{Cursor, diag};
use crate::{Diagnostic, MaterialQuery, MediaEnv, MediaQuery, Mode, Pos};
use std::fmt;

/// A whole `@media` condition.
#[derive(Clone, Debug, PartialEq)]
pub enum Media {
    /// Bounds that must all hold.
    Query(MediaQuery),
    Not(Box<Media>),
    /// All must hold (empty: always).
    And(Vec<Media>),
    /// One must hold (empty: never). A comma list is one too.
    Or(Vec<Media>),
    /// `style(--name: value)` of `@container` (`None`: `style(--name)`,
    /// the property has a value). Never holds in `@media`.
    Style(String, Option<String>),
    /// `(--name)`: an `@custom-media` query, looked up when the sheets
    /// are indexed ([`Media::resolve_custom`]). Never holds before.
    Custom(String),
    /// `scroll-state(scrolled: bottom)` of `@container`: what the nearest
    /// `container-type: scroll-state` container did. Never holds in `@media`.
    ScrollState(ScrollQuery),
}

/// The features of `scroll-state()`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollFeature {
    /// `scrolled`: the direction of the last scroll.
    Scrolled,
    /// `scrollable`: the directions the container can still scroll to.
    Scrollable,
}

/// One `scroll-state(feature: value)` query.
#[derive(Clone, Debug, PartialEq)]
pub struct ScrollQuery {
    pub feature: ScrollFeature,
    /// The directions asked for ([`ScrollState::TOP`] and the others);
    /// `None`: the value `none`. `scroll-state(scrolled)` asks for any.
    pub dirs: Option<u8>,
    /// The value as written (for messages and `Display`).
    pub value: String,
}

/// The scroll state of a `container-type: scroll-state` container, as
/// bits of directions ([`ScrollState::TOP`], `RIGHT`, `BOTTOM`, `LEFT`).
/// The logical directions are the physical ones of a left-to-right,
/// top-to-bottom page: `block-end` is `bottom`, `inline-start` is `left`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ScrollState {
    /// The directions of the last scroll that moved the content: toward
    /// the bottom when the user scrolled down. 0: it never scrolled.
    pub scrolled: u8,
    /// The directions it can scroll to from where it is.
    pub scrollable: u8,
}

impl ScrollState {
    pub const TOP: u8 = 1;
    pub const RIGHT: u8 = 2;
    pub const BOTTOM: u8 = 4;
    pub const LEFT: u8 = 8;

    /// Does `query` hold for this state?
    pub fn fits(&self, query: &ScrollQuery) -> bool {
        let have = match query.feature {
            ScrollFeature::Scrolled => self.scrolled,
            ScrollFeature::Scrollable => self.scrollable,
        };
        match query.dirs {
            None => have == 0,
            Some(dirs) => have & dirs != 0,
        }
    }
}

/// `prefers-color-scheme`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColorScheme {
    #[default]
    Light,
    Dark,
}

/// `prefers-contrast`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Contrast {
    #[default]
    NoPreference,
    More,
    Less,
    Custom,
}

/// `pointer` and `any-pointer`: how exact a pointing device is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Pointer {
    None,
    /// A finger.
    Coarse,
    /// A mouse or a pen.
    #[default]
    Fine,
}

/// The pointing devices, as `@media` asks: `pointer` and `hover` are
/// about the main one, `any-pointer` and `any-hover` about all of them.
/// The default is a desktop with a mouse. A phone is
/// [`PointerDevices::TOUCH`]; a laptop with a touch screen has a fine main
/// pointer and `any_coarse` too.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PointerDevices {
    /// The main pointer: `(pointer: fine)`, `coarse` or `none`.
    pub pointer: Pointer,
    /// The main pointer can hover: `(hover: hover)`.
    pub hover: bool,
    /// Some pointer is exact (a mouse, a touchpad, a pen): `(any-pointer: fine)`.
    pub any_fine: bool,
    /// Some pointer is a finger (a touch screen): `(any-pointer: coarse)`.
    pub any_coarse: bool,
    /// Some pointer can hover: `(any-hover: hover)`.
    pub any_hover: bool,
}

impl PointerDevices {
    /// A mouse (the default).
    pub const MOUSE: PointerDevices = PointerDevices { pointer: Pointer::Fine, hover: true, any_fine: true, any_coarse: false, any_hover: true };
    /// A phone or a tablet: a finger only.
    pub const TOUCH: PointerDevices = PointerDevices { pointer: Pointer::Coarse, hover: false, any_fine: false, any_coarse: true, any_hover: false };

    /// The bit of a pointer kind in [`crate::MediaQuery::any_pointer`].
    pub const fn bit(p: Pointer) -> u8 {
        match p {
            Pointer::None => 1,
            Pointer::Coarse => 2,
            Pointer::Fine => 4,
        }
    }

    /// True when `(any-pointer: wanted)` holds.
    pub fn any(self, wanted: Pointer) -> bool {
        match wanted {
            Pointer::Fine => self.any_fine,
            Pointer::Coarse => self.any_coarse,
            Pointer::None => !self.any_fine && !self.any_coarse,
        }
    }
}

impl Default for PointerDevices {
    fn default() -> PointerDevices {
        PointerDevices::MOUSE
    }
}

const SUPPORTED: &str = "supported: width, height (min-/max- and the range form like (width >= 600px)), aspect-ratio, orientation, resolution (min-/max-, -webkit-device-pixel-ratio), prefers-color-scheme, prefers-contrast, prefers-reduced-motion, prefers-reduced-transparency, window-focus, forced-colors, hover, any-hover, pointer, any-pointer, color, scripting, update, dynamic-range, video-dynamic-range, renderfi-mode, window-material, (--name) of @custom-media; joined with and, or, not and commas";

impl Default for Media {
    fn default() -> Self {
        Media::ALWAYS
    }
}

impl Media {
    /// Always true.
    pub const ALWAYS: Media = Media::And(Vec::new());

    /// Does the condition hold for this environment and viewport?
    pub fn matches_env(&self, env: &MediaEnv, viewport: (f32, f32)) -> bool {
        match self {
            Media::Query(q) => env.fits(q) && q.matches(viewport),
            Media::Not(m) => !m.matches_env(env, viewport),
            Media::And(list) => list.iter().all(|m| m.matches_env(env, viewport)),
            Media::Or(list) => list.iter().any(|m| m.matches_env(env, viewport)),
            Media::Style(..) | Media::Custom(_) | Media::ScrollState(_) => false,
        }
    }

    /// Does the viewport part of the condition hold? (The environment
    /// features count as holding: see [`Media::with_env`].)
    pub fn matches(&self, viewport: (f32, f32)) -> bool {
        match self {
            Media::Query(q) => q.matches(viewport),
            Media::Not(m) => !m.matches(viewport),
            Media::And(list) => list.iter().all(|m| m.matches(viewport)),
            Media::Or(list) => list.iter().any(|m| m.matches(viewport)),
            Media::Style(..) | Media::Custom(_) | Media::ScrollState(_) => false,
        }
    }

    /// Does the condition of `@container` hold for a container of `size`
    /// (`None`: no size container; the size features do not hold) whose
    /// custom properties `style` reads: `style(name, value)` says whether
    /// the property `name` has `value` (`None`: any value)? `scroll` is
    /// the state of the nearest scroll-state container (`None`: there is
    /// none; no `scroll-state()` query holds).
    pub fn matches_container(&self, size: Option<(f32, f32)>, style: &dyn Fn(&str, Option<&str>) -> bool, scroll: Option<ScrollState>) -> bool {
        match self {
            Media::Query(q) => size.is_some_and(|s| q.matches(s)),
            Media::Not(m) => !m.matches_container(size, style, scroll),
            Media::And(list) => list.iter().all(|m| m.matches_container(size, style, scroll)),
            Media::Or(list) => list.iter().any(|m| m.matches_container(size, style, scroll)),
            Media::Style(name, value) => style(name, value.as_deref()),
            Media::ScrollState(q) => scroll.is_some_and(|s| s.fits(q)),
            Media::Custom(_) => false,
        }
    }

    /// Does the condition have a `scroll-state()` query?
    pub fn reads_scroll(&self) -> bool {
        match self {
            Media::ScrollState(_) => true,
            Media::Query(_) | Media::Custom(_) | Media::Style(..) => false,
            Media::Not(m) => m.reads_scroll(),
            Media::And(l) | Media::Or(l) => l.iter().any(Media::reads_scroll),
        }
    }

    /// Does the condition ask about a size (not only `style()`)?
    pub fn reads_size(&self) -> bool {
        !self.leaves().is_empty()
    }

    /// Does the condition have a `style()` query?
    pub fn reads_style(&self) -> bool {
        match self {
            Media::Style(..) => true,
            Media::Query(_) | Media::Custom(_) | Media::ScrollState(_) => false,
            Media::Not(m) => m.reads_style(),
            Media::And(l) | Media::Or(l) => l.iter().any(Media::reads_style),
        }
    }

    /// The condition with what `env` decides worked out: `Err(false)`
    /// never holds, `Err(true)` always holds, `Ok(m)`: `m` depends on the
    /// viewport only.
    pub fn with_env(&self, env: &MediaEnv) -> Result<Media, bool> {
        match self {
            Media::Query(q) => {
                if !env.fits(q) {
                    return Err(false);
                }
                let rest = q.viewport_part();
                if rest == MediaQuery::default() { Err(true) } else { Ok(Media::Query(rest)) }
            }
            Media::Not(m) => match m.with_env(env) {
                Err(b) => Err(!b),
                Ok(m) => Ok(Media::Not(Box::new(m))),
            },
            Media::And(list) => {
                let mut out = Vec::new();
                for m in list {
                    match m.with_env(env) {
                        Err(false) => return Err(false),
                        Err(true) => {}
                        Ok(m) => out.push(m),
                    }
                }
                if out.len() <= 1 { out.pop().ok_or(true) } else { Ok(Media::And(out)) }
            }
            Media::Or(list) => {
                let mut out = Vec::new();
                for m in list {
                    match m.with_env(env) {
                        Err(true) => return Err(true),
                        Err(false) => {}
                        Ok(m) => out.push(m),
                    }
                }
                if out.len() <= 1 { out.pop().ok_or(false) } else { Ok(Media::Or(out)) }
            }
            Media::Style(..) | Media::ScrollState(_) => Ok(self.clone()),
            // (a name no `@custom-media` gives)
            Media::Custom(_) => Err(false),
        }
    }

    /// Has the condition a `(--name)` of `@custom-media`?
    pub fn has_custom(&self) -> bool {
        match self {
            Media::Custom(_) => true,
            Media::Not(m) => m.has_custom(),
            Media::And(l) | Media::Or(l) => l.iter().any(Media::has_custom),
            Media::Query(_) | Media::Style(..) | Media::ScrollState(_) => false,
        }
    }

    /// The condition with each `(--name)` replaced by its `@custom-media`
    /// query from `custom` (one that names others too; 8 levels at most).
    /// A name that is not there never holds.
    pub fn resolve_custom<S: std::hash::BuildHasher>(&self, custom: &std::collections::HashMap<String, Media, S>, depth: u32) -> Media {
        match self {
            Media::Custom(name) => match custom.get(name) {
                Some(m) if depth < 8 => m.resolve_custom(custom, depth + 1),
                _ => Media::Or(Vec::new()),
            },
            Media::Not(m) => Media::Not(Box::new(m.resolve_custom(custom, depth))),
            Media::And(l) => Media::And(l.iter().map(|m| m.resolve_custom(custom, depth)).collect()),
            Media::Or(l) => Media::Or(l.iter().map(|m| m.resolve_custom(custom, depth)).collect()),
            Media::Query(_) | Media::Style(..) | Media::ScrollState(_) => self.clone(),
        }
    }

    /// Every leaf of the condition.
    pub fn leaves(&self) -> Vec<&MediaQuery> {
        let mut out = Vec::new();
        fn walk<'a>(m: &'a Media, out: &mut Vec<&'a MediaQuery>) {
            match m {
                Media::Query(q) => out.push(q),
                Media::Not(m) => walk(m, out),
                Media::And(l) | Media::Or(l) => l.iter().for_each(|m| walk(m, out)),
                Media::Style(..) | Media::Custom(_) | Media::ScrollState(_) => {}
            }
        }
        walk(self, &mut out);
        out
    }

    /// Does any leaf ask about the environment (color scheme, contrast,
    /// motion, pointer, mode, material, resolution)?
    pub fn reads_env(&self) -> bool {
        // (a `(--name)` can stand for any query)
        self.has_custom() || self.leaves().iter().any(|q| q.viewport_part() != **q)
    }

    /// Does any leaf ask about the resolution (the window's scale)?
    pub fn reads_resolution(&self) -> bool {
        self.leaves().iter().any(|q| q.min_resolution.is_some() || q.max_resolution.is_some())
    }

    /// Both conditions (`@media` inside `@media`).
    /// Leaves joined by `and` become one leaf (`(min-width: 1px) and
    /// (max-width: 9px)` is one list of bounds).
    pub fn and(self, other: Media) -> Media {
        let mut list = match self {
            Media::And(l) => l,
            m => vec![m],
        };
        let more = match other {
            Media::And(l) => l,
            m => vec![m],
        };
        for m in more {
            match (m, list.iter_mut().find(|x| matches!(x, Media::Query(_)))) {
                (Media::Query(b), Some(Media::Query(a))) => match a.and(&b) {
                    Some(q) => *a = q,
                    None => return Media::Or(Vec::new()),
                },
                (m, _) => list.push(m),
            }
        }
        if list.len() == 1 { list.pop().unwrap_or(Media::ALWAYS) } else { Media::And(list) }
    }
}

impl MediaQuery {
    /// Only the bounds about the viewport (size, orientation, aspect ratio).
    pub fn viewport_part(&self) -> MediaQuery {
        MediaQuery { min_width: self.min_width, max_width: self.max_width, min_height: self.min_height, max_height: self.max_height, orientation: self.orientation, min_aspect: self.min_aspect, max_aspect: self.max_aspect, ..MediaQuery::default() }
    }
}

impl fmt::Display for Media {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fn inner(m: &Media, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            match m {
                Media::Query(q) => {
                    let text = q.to_string();
                    if text.contains(" and ") { write!(f, "({text})") } else { f.write_str(&text) }
                }
                Media::Style(..) | Media::Custom(_) | Media::ScrollState(_) => write!(f, "{m}"),
                _ => write!(f, "({m})"),
            }
        }
        match self {
            Media::Query(q) => write!(f, "{q}"),
            Media::Style(name, Some(value)) => write!(f, "style({name}: {value})"),
            Media::Style(name, None) => write!(f, "style({name})"),
            Media::Custom(name) => write!(f, "({name})"),
            Media::ScrollState(q) => {
                let feature = match q.feature {
                    ScrollFeature::Scrolled => "scrolled",
                    ScrollFeature::Scrollable => "scrollable",
                };
                if q.value.is_empty() { write!(f, "scroll-state({feature})") } else { write!(f, "scroll-state({feature}: {})", q.value) }
            }
            Media::Not(m) => {
                f.write_str("not ")?;
                inner(m, f)
            }
            Media::And(l) if l.is_empty() => f.write_str("all"),
            Media::Or(l) if l.is_empty() => f.write_str("not all"),
            Media::And(l) | Media::Or(l) => {
                let sep = if matches!(self, Media::And(_)) { " and " } else { " or " };
                for (i, m) in l.iter().enumerate() {
                    if i > 0 {
                        f.write_str(sep)?;
                    }
                    inner(m, f)?;
                }
                Ok(())
            }
        }
    }
}

// ---- parsing -----------------------------------------------------------------------

/// An error for a condition with brackets nested deeper than the limit:
/// the condition parsers call themselves once per level.
pub(crate) fn too_deep(src: &str, pos: Pos) -> Result<(), Diagnostic> {
    if rf_util::text::nested_deeper_than(src, rf_util::text::MAX_NESTING) {
        return Err(diag(pos, format!("the condition is nested more than {} deep", rf_util::text::MAX_NESTING)));
    }
    Ok(())
}

/// Parse an `@media` prelude: a comma list of media queries.
pub(crate) fn parse_media_list(src: &str, base: Pos) -> Result<Media, Diagnostic> {
    if src.trim().is_empty() {
        return Err(diag(base, format!("@media needs a condition; {SUPPORTED}")));
    }
    too_deep(src, base)?;
    let mut list = Vec::new();
    let mut c = Cursor::new(src, base);
    loop {
        list.push(query(&mut c)?);
        c.skip_ws();
        match c.peek() {
            None => break,
            Some(',') => {
                c.bump();
            }
            Some(ch) => return Err(diag(c.pos(), format!("unexpected '{ch}' in @media; {SUPPORTED}"))),
        }
    }
    let m = if list.len() == 1 { list.pop().unwrap_or(Media::ALWAYS) } else { Media::Or(list) };
    if m.reads_style() {
        return Err(diag(base, "style() goes in @container, not in @media"));
    }
    if m.reads_scroll() {
        return Err(diag(base, "scroll-state() goes in @container, not in @media"));
    }
    Ok(m)
}

/// Parse a condition without media types or commas (`@container`).
pub(crate) fn parse_condition(src: &str, base: Pos) -> Result<Media, Diagnostic> {
    too_deep(src, base)?;
    let mut c = Cursor::new(src, base);
    let m = condition(&mut c)?;
    c.skip_ws();
    match c.peek() {
        None => Ok(m),
        Some(ch) => Err(diag(c.pos(), format!("unexpected '{ch}' in the condition"))),
    }
}

/// The next word (letters, digits, `-`), lowercase, without moving.
fn peek_word(c: &Cursor) -> String {
    let rest = c.rest();
    let end = rest.find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-')).unwrap_or(rest.len());
    rest[..end].to_ascii_lowercase()
}

fn take_word(c: &mut Cursor) -> String {
    let w = peek_word(c);
    c.advance_to(c.i + w.len());
    w
}

/// One media query: `[not|only] type [and condition]`, or a condition.
fn query(c: &mut Cursor) -> Result<Media, Diagnostic> {
    c.skip_ws();
    let pos = c.pos();
    if c.peek() == Some('(') || peek_word(c) == "not" && {
        // `not (` is a condition; `not screen` a negated query
        let mut t = c.clone();
        take_word(&mut t);
        t.skip_ws();
        t.peek() == Some('(')
    } {
        return condition(c);
    }
    let mut negate = false;
    match peek_word(c).as_str() {
        "not" => {
            negate = true;
            take_word(c);
        }
        "only" => {
            take_word(c);
        }
        _ => {}
    }
    c.skip_ws();
    let tpos = c.pos();
    let ty = take_word(c);
    let holds = match ty.as_str() {
        "all" | "screen" => true,
        "print" | "speech" | "tty" | "tv" | "projection" | "handheld" | "braille" | "embossed" | "aural" => false,
        "" => {
            let ch = c.peek().unwrap_or(' ');
            return Err(diag(tpos, format!("unexpected '{ch}' in @media; {SUPPORTED}")));
        }
        "and" | "or" => return Err(diag(tpos, format!("'{ty}' needs a condition before it; {SUPPORTED}"))),
        _ => return Err(diag(tpos, format!("unsupported media type or keyword '{ty}'; use all or screen (print never holds); {SUPPORTED}"))),
    };
    let mut m = if holds { Media::ALWAYS } else { Media::Or(Vec::new()) };
    c.skip_ws();
    if peek_word(c) == "and" {
        take_word(c);
        c.skip_ws();
        m = m.and(condition_without_or(c)?);
    } else if !c.eof() && c.peek() != Some(',') {
        return Err(diag(c.pos(), format!("expected 'and' after the media type; {SUPPORTED}")));
    }
    let _ = pos;
    Ok(if negate { Media::Not(Box::new(m)) } else { m })
}

/// `not (a)`, `(a) and (b) ...`, `(a) or (b) ...`.
fn condition(c: &mut Cursor) -> Result<Media, Diagnostic> {
    c.skip_ws();
    if peek_word(c) == "not" {
        take_word(c);
        c.skip_ws();
        return Ok(Media::Not(Box::new(in_parens(c)?)));
    }
    let first = in_parens(c)?;
    c.skip_ws();
    let joiner = peek_word(c);
    if joiner != "and" && joiner != "or" {
        return Ok(first);
    }
    let mut list = vec![first];
    loop {
        c.skip_ws();
        let w = peek_word(c);
        if w != "and" && w != "or" {
            break;
        }
        if w != joiner {
            return Err(diag(c.pos(), "'and' and 'or' cannot be mixed at one level; add parentheses: (a) and ((b) or (c))"));
        }
        take_word(c);
        c.skip_ws();
        list.push(in_parens(c)?);
    }
    Ok(if joiner == "and" { list.into_iter().fold(Media::ALWAYS, Media::and) } else { Media::Or(list) })
}

/// After `screen and`: conditions joined with `and` only.
fn condition_without_or(c: &mut Cursor) -> Result<Media, Diagnostic> {
    let m = condition(c)?;
    if matches!(m, Media::Or(_)) {
        return Err(diag(c.pos(), "after 'screen and' write 'and', or put the 'or' in parentheses"));
    }
    Ok(m)
}

/// `( condition )`, `( feature )` or `style( query )`.
fn in_parens(c: &mut Cursor) -> Result<Media, Diagnostic> {
    c.skip_ws();
    let pos = c.pos();
    if peek_word(c) == "style" && c.rest()[5..].starts_with('(') {
        return style_query(c);
    }
    if is_scroll_state(c) {
        return scroll_state_query(c);
    }
    if c.peek() != Some('(') {
        let found = c.peek().map_or("the end".to_string(), |ch| format!("'{ch}'"));
        return Err(diag(pos, format!("expected '(' in @media, found {found}; {SUPPORTED}")));
    }
    c.bump();
    c.skip_ws();
    // (a condition inside: `((a) and (b))`, `(not (a))`, `(style(--x))`)
    let is_style = |c: &Cursor| peek_word(c) == "style" && c.rest()[5..].starts_with('(') || is_scroll_state(c);
    let inner = c.peek() == Some('(') || is_style(c) || peek_word(c) == "not" && {
        let mut t = c.clone();
        take_word(&mut t);
        t.skip_ws();
        t.peek() == Some('(') || is_style(&t)
    };
    let m = if inner {
        condition(c)?
    } else {
        // the feature, up to the `)`
        let start = c.i;
        let mut depth = 0;
        while let Some(ch) = c.peek() {
            match ch {
                '(' => depth += 1,
                ')' if depth == 0 => break,
                ')' => depth -= 1,
                _ => {}
            }
            c.bump();
        }
        let text = c.src[start..c.i].to_string();
        feature(text.trim(), pos)?
    };
    c.skip_ws();
    if c.peek() != Some(')') {
        return Err(diag(pos, "unclosed '(' in @media; add ')'"));
    }
    c.bump();
    Ok(m)
}

/// At `scroll-state(`?
fn is_scroll_state(c: &Cursor) -> bool {
    peek_word(c) == "scroll-state" && c.rest()[12..].starts_with('(')
}

/// `scroll-state(scrolled: bottom)`, `scroll-state(scrollable: y)` or
/// `scroll-state(scrolled)`, at `scroll-state`.
fn scroll_state_query(c: &mut Cursor) -> Result<Media, Diagnostic> {
    let pos = c.pos();
    take_word(c);
    c.bump(); // (
    let start = c.i;
    while let Some(ch) = c.peek() {
        if ch == ')' {
            break;
        }
        c.bump();
    }
    if c.peek() != Some(')') {
        return Err(diag(pos, "unclosed 'scroll-state(' in @container; add ')'"));
    }
    let text = c.src[start..c.i].trim().to_ascii_lowercase();
    c.bump();
    let (name, value) = match text.split_once(':') {
        Some((n, v)) => (n.trim(), v.trim()),
        None => (text.as_str(), ""),
    };
    let feature = match name {
        "scrolled" => ScrollFeature::Scrolled,
        "scrollable" => ScrollFeature::Scrollable,
        "stuck" | "snapped" => return Err(diag(pos, format!("scroll-state({name}) is not supported yet; scrolled and scrollable are"))),
        _ => return Err(diag(pos, format!("'scroll-state({text})' is not a scroll state query; write scroll-state(scrolled: bottom) or scroll-state(scrollable: top)"))),
    };
    let (t, r, b, l) = (ScrollState::TOP, ScrollState::RIGHT, ScrollState::BOTTOM, ScrollState::LEFT);
    let dirs = match value {
        "" => Some(t | r | b | l),
        "none" => None,
        "top" | "block-start" => Some(t),
        "bottom" | "block-end" => Some(b),
        "left" | "inline-start" => Some(l),
        "right" | "inline-end" => Some(r),
        "y" | "block" => Some(t | b),
        "x" | "inline" => Some(l | r),
        _ => return Err(diag(pos, format!("'{value}' is not a direction of scroll-state({name}); use none, top, right, bottom, left, x, y, block, inline, block-start, block-end, inline-start or inline-end"))),
    };
    Ok(Media::ScrollState(ScrollQuery { feature, dirs, value: value.to_string() }))
}

/// `style(--name: value)` or `style(--name)`, at `style`.
fn style_query(c: &mut Cursor) -> Result<Media, Diagnostic> {
    let pos = c.pos();
    take_word(c);
    c.bump(); // (
    let start = c.i;
    let mut depth = 0;
    while let Some(ch) = c.peek() {
        match ch {
            '(' => depth += 1,
            ')' if depth == 0 => break,
            ')' => depth -= 1,
            _ => {}
        }
        c.bump();
    }
    if c.peek() != Some(')') {
        return Err(diag(pos, "unclosed 'style(' in @container; add ')'"));
    }
    let text = c.src[start..c.i].trim().to_string();
    c.bump();
    let (name, value) = match text.split_once(':') {
        Some((n, v)) => (n.trim(), Some(v.trim())),
        None => (text.as_str(), None),
    };
    if !name.starts_with("--") || name.len() < 3 || name.contains(|ch: char| ch.is_whitespace() || ch == '(') {
        return Err(diag(pos, format!("'style({text})' is not a style query; write style(--name: value) or style(--name) (only custom properties)")));
    }
    if value == Some("") {
        return Err(diag(pos, format!("'style({text})' has no value; write style({name}: value) or style({name})")));
    }
    Ok(Media::Style(name.to_string(), value.map(str::to_string)))
}

fn px(v: &str) -> Option<f32> {
    let v = v.trim();
    let (num, scale) = if let Some(n) = v.strip_suffix("px").or_else(|| v.strip_suffix("PX")) {
        (n, 1.0)
    } else if let Some(n) = v.strip_suffix("rem").or_else(|| v.strip_suffix("em")) {
        // (media queries measure em in the default font size, 16px)
        (n, 16.0)
    } else if v.parse::<f32>().ok() == Some(0.0) {
        (v, 1.0)
    } else {
        return None;
    };
    num.trim().parse::<f32>().ok().filter(|n| n.is_finite()).map(|n| n * scale)
}

/// A resolution in dppx: `2dppx`, `2x`, `192dpi`, `75.6dpcm`.
fn dppx(v: &str) -> Option<f32> {
    let v = v.trim().to_ascii_lowercase();
    let (num, per) = [("dppx", 1.0), ("dpcm", 2.54 / 96.0), ("dpi", 1.0 / 96.0), ("x", 1.0)].iter().find_map(|(unit, k)| v.strip_suffix(unit).map(|n| (n, *k)))?;
    num.trim().parse::<f32>().ok().filter(|n| n.is_finite() && *n >= 0.0).map(|n| n * per)
}

fn ratio(v: &str) -> Option<f32> {
    let (a, b) = match v.split_once('/') {
        Some((a, b)) => (a.trim().parse::<f32>().ok()?, b.trim().parse::<f32>().ok()?),
        None => (v.trim().parse::<f32>().ok()?, 1.0),
    };
    (a > 0.0 && b > 0.0 && a.is_finite() && b.is_finite()).then_some(a / b)
}

/// The leaf of one feature: `name: value`, a range, or `name` alone.
fn feature(text: &str, pos: Pos) -> Result<Media, Diagnostic> {
    let leaf = |q: MediaQuery| Ok(Media::Query(q));
    let never = || Ok(Media::Or(Vec::new()));
    if text.contains(['<', '>', '=']) {
        return range(text, pos).map(Media::Query);
    }
    let (name, value) = match text.split_once(':') {
        Some((n, v)) => (n.trim().to_ascii_lowercase(), Some(v.trim().to_ascii_lowercase())),
        None => (text.trim().to_ascii_lowercase(), None),
    };
    let bad = |what: &str| Err(diag(pos, format!("'{}' is not a value of {name}; write {what}", value.as_deref().unwrap_or(""))));
    let mut q = MediaQuery::default();
    let Some(v) = value.clone() else {
        // the boolean form: the feature is not none / not 0
        return match name.as_str() {
            "width" | "height" | "color" | "orientation" | "aspect-ratio" | "update" | "grid" | "resolution" => match name.as_str() {
                "grid" => never(),
                _ => Ok(Media::ALWAYS),
            },
            "hover" => leaf(MediaQuery { hover: Some(true), ..q }),
            "any-hover" => leaf(MediaQuery { any_hover: Some(true), ..q }),
            "pointer" => Ok(Media::Not(Box::new(Media::Query(MediaQuery { pointer: Some(Pointer::None), ..q })))),
            "any-pointer" => Ok(Media::Not(Box::new(Media::Query(MediaQuery { any_pointer: PointerDevices::bit(Pointer::None), ..q })))),
            "prefers-reduced-motion" => leaf(MediaQuery { reduced_motion: Some(true), ..q }),
            "prefers-reduced-transparency" => leaf(MediaQuery { reduced_transparency: Some(true), ..q }),
            "window-focus" => Ok(Media::ALWAYS),
            "prefers-contrast" => Ok(Media::Not(Box::new(Media::Query(MediaQuery { contrast: Some(Contrast::NoPreference), ..q })))),
            "monochrome" | "inverted-colors" | "forced-colors" | "prefers-reduced-data" | "scripting" => never(),
            "prefers-color-scheme" | "dynamic-range" | "video-dynamic-range" => Ok(Media::ALWAYS),
            n if n.len() > 2 && n.starts_with("--") => Ok(Media::Custom(text.trim().to_string())),
            _ => Err(diag(pos, format!("unsupported media feature '({name})'; {SUPPORTED}"))),
        };
    };
    match name.as_str() {
        "min-width" | "max-width" | "min-height" | "max-height" => {
            let n = px(&v).ok_or_else(|| diag(pos, format!("'{v}' is not a valid length for '{name}'; write a number with 'px' (e.g. 600px)")))?;
            let slot = match name.as_str() {
                "min-width" => &mut q.min_width,
                "max-width" => &mut q.max_width,
                "min-height" => &mut q.min_height,
                _ => &mut q.max_height,
            };
            *slot = Some(n);
            leaf(q)
        }
        "width" | "height" => range(&format!("{name} = {v}"), pos).map(Media::Query),
        "min-aspect-ratio" | "max-aspect-ratio" | "aspect-ratio" => {
            let r = ratio(&v).ok_or_else(|| diag(pos, format!("'{v}' is not a ratio for '{name}'; write 16/9")))?;
            if name != "max-aspect-ratio" {
                q.min_aspect = Some(r);
            }
            if name != "min-aspect-ratio" {
                q.max_aspect = Some(r);
            }
            leaf(q)
        }
        "orientation" => match v.as_str() {
            "landscape" => leaf(MediaQuery { orientation: Some(true), ..q }),
            "portrait" => leaf(MediaQuery { orientation: Some(false), ..q }),
            _ => bad("portrait or landscape"),
        },
        "prefers-color-scheme" => match v.as_str() {
            "light" => leaf(MediaQuery { color_scheme: Some(ColorScheme::Light), ..q }),
            "dark" => leaf(MediaQuery { color_scheme: Some(ColorScheme::Dark), ..q }),
            _ => bad("light or dark"),
        },
        "prefers-contrast" => match v.as_str() {
            "no-preference" => leaf(MediaQuery { contrast: Some(Contrast::NoPreference), ..q }),
            "more" | "high" => leaf(MediaQuery { contrast: Some(Contrast::More), ..q }),
            "less" | "low" => leaf(MediaQuery { contrast: Some(Contrast::Less), ..q }),
            "custom" => leaf(MediaQuery { contrast: Some(Contrast::Custom), ..q }),
            _ => bad("no-preference, more, less or custom"),
        },
        "prefers-reduced-motion" => match v.as_str() {
            "reduce" => leaf(MediaQuery { reduced_motion: Some(true), ..q }),
            "no-preference" => leaf(MediaQuery { reduced_motion: Some(false), ..q }),
            _ => bad("reduce or no-preference"),
        },
        "hover" | "any-hover" => {
            let on = match v.as_str() {
                "hover" => true,
                "none" => false,
                _ => return bad("hover or none"),
            };
            leaf(if name == "hover" { MediaQuery { hover: Some(on), ..q } } else { MediaQuery { any_hover: Some(on), ..q } })
        }
        "pointer" | "any-pointer" => {
            let p = match v.as_str() {
                "fine" => Pointer::Fine,
                "coarse" => Pointer::Coarse,
                "none" => Pointer::None,
                _ => return bad("fine, coarse or none"),
            };
            leaf(if name == "pointer" { MediaQuery { pointer: Some(p), ..q } } else { MediaQuery { any_pointer: PointerDevices::bit(p), ..q } })
        }
        // what a native app always is
        "forced-colors" => match v.as_str() {
            "none" => Ok(Media::ALWAYS),
            "active" => never(),
            _ => bad("none or active"),
        },
        "prefers-reduced-transparency" => match v.as_str() {
            "reduce" => leaf(MediaQuery { reduced_transparency: Some(true), ..q }),
            "no-preference" => leaf(MediaQuery { reduced_transparency: Some(false), ..q }),
            _ => bad("reduce or no-preference"),
        },
        // renderfi's: the window has the focus (Ui::set_page_state)
        "window-focus" => match v.as_str() {
            "inactive" => leaf(MediaQuery { window_inactive: Some(true), ..q }),
            "active" => leaf(MediaQuery { window_inactive: Some(false), ..q }),
            _ => bad("active or inactive"),
        },
        "prefers-reduced-data" => match v.as_str() {
            "no-preference" => Ok(Media::ALWAYS),
            "reduce" => never(),
            _ => bad("no-preference or reduce"),
        },
        "inverted-colors" => match v.as_str() {
            "none" => Ok(Media::ALWAYS),
            "inverted" => never(),
            _ => bad("none or inverted"),
        },
        "scripting" => match v.as_str() {
            "none" => Ok(Media::ALWAYS),
            "enabled" | "initial-only" => never(),
            _ => bad("none, enabled or initial-only"),
        },
        "update" => match v.as_str() {
            "fast" => Ok(Media::ALWAYS),
            "slow" | "none" => never(),
            _ => bad("fast, slow or none"),
        },
        // every screen shows the standard range; a high one when the platform says so
        "dynamic-range" | "video-dynamic-range" => match v.as_str() {
            "standard" => Ok(Media::ALWAYS),
            "high" => leaf(MediaQuery { high_range: Some(true), ..q }),
            _ => bad("standard or high"),
        },
        "color-gamut" => match v.as_str() {
            "srgb" => Ok(Media::ALWAYS),
            "p3" | "rec2020" => never(),
            _ => bad("srgb, p3 or rec2020"),
        },
        "display-mode" => match v.as_str() {
            "standalone" | "fullscreen" | "minimal-ui" | "window-controls-overlay" => Ok(Media::ALWAYS),
            "browser" | "picture-in-picture" => never(),
            _ => bad("standalone, fullscreen, minimal-ui or browser"),
        },
        "renderfi-mode" => {
            let mode = Mode::parse(&v).ok_or_else(|| diag(pos, format!("'{v}' is not a mode; write release, debug or editor")))?;
            leaf(MediaQuery { mode: Some(mode), ..q })
        }
        "window-material" => {
            let material = MaterialQuery::parse(&v).ok_or_else(|| diag(pos, format!("'{v}' is not a window material; write none, blur, mica, acrylic, vibrancy or any")))?;
            leaf(MediaQuery { material: Some(material), ..q })
        }
        "resolution" | "min-resolution" | "max-resolution" | "-webkit-device-pixel-ratio" | "-webkit-min-device-pixel-ratio" | "-webkit-max-device-pixel-ratio" => {
            // (the -webkit- forms take a plain number: device pixels per CSS pixel)
            let r = if name.starts_with("-webkit-") { v.parse::<f32>().ok().filter(|r| r.is_finite() && *r >= 0.0) } else { dppx(&v) };
            let r = r.ok_or_else(|| diag(pos, format!("'{v}' is not a resolution for '{name}'; write 2dppx, 2x, 192dpi or 75.6dpcm")))?;
            if !name.contains("max-") {
                q.min_resolution = Some(r);
            }
            if !name.contains("min-") {
                q.max_resolution = Some(r);
            }
            leaf(q)
        }
        _ => Err(diag(pos, format!("unsupported media feature '({name})'; {SUPPORTED}"))),
    }
}

/// `width > 400px`, `400px <= width < 800px`, `height = 90px`.
fn range(text: &str, pos: Pos) -> Result<MediaQuery, Diagnostic> {
    // split into values and operators
    let mut parts: Vec<String> = Vec::new();
    let mut ops: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if matches!(ch, '<' | '>' | '=') {
            let mut op = ch.to_string();
            if ch != '=' && chars.peek() == Some(&'=') {
                op.push('=');
                chars.next();
            }
            parts.push(std::mem::take(&mut cur).trim().to_ascii_lowercase());
            ops.push(op);
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur.trim().to_ascii_lowercase());
    let bad = || diag(pos, format!("'({text})' is not a range; write (width >= 600px) or (400px <= width < 800px)"));
    let mut q = MediaQuery::default();
    // each comparison: a value against the name
    let name_at = parts.iter().position(|p| matches!(p.as_str(), "width" | "height" | "inline-size" | "block-size" | "aspect-ratio" | "resolution")).ok_or_else(bad)?;
    let name = parts[name_at].clone();
    if parts.len() > 3 || ops.is_empty() || (parts.len() == 3 && name_at != 1) {
        return Err(bad());
    }
    for (i, op) in ops.iter().enumerate() {
        // `value op name` is `name (flipped op) value`
        let (value, op) = if i < name_at { (&parts[i], flip(op)) } else { (&parts[i + 1], op.clone()) };
        if name == "aspect-ratio" {
            let r = ratio(value).ok_or_else(bad)?;
            apply(&mut q.min_aspect, &mut q.max_aspect, &op, r).ok_or_else(bad)?;
            continue;
        }
        if name == "resolution" {
            let r = dppx(value).ok_or_else(bad)?;
            apply(&mut q.min_resolution, &mut q.max_resolution, &op, r).ok_or_else(bad)?;
            continue;
        }
        let n = px(value).ok_or_else(|| diag(pos, format!("'{value}' is not a valid length for '{name}'; write a number with 'px' (e.g. 600px)")))?;
        let (min, max) = if matches!(name.as_str(), "width" | "inline-size") { (&mut q.min_width, &mut q.max_width) } else { (&mut q.min_height, &mut q.max_height) };
        apply(min, max, &op, n).ok_or_else(bad)?;
    }
    Ok(q)
}

fn flip(op: &str) -> String {
    match op {
        "<" => ">".into(),
        "<=" => ">=".into(),
        ">" => "<".into(),
        ">=" => "<=".into(),
        o => o.into(),
    }
}

/// Narrow `min..max` by `name op v`.
fn apply(min: &mut Option<f32>, max: &mut Option<f32>, op: &str, v: f32) -> Option<()> {
    let (low, high) = match op {
        ">=" => (Some(v), None),
        ">" => (Some(v.next_up()), None),
        "<=" => (None, Some(v)),
        "<" => (None, Some(v.next_down())),
        "=" => (Some(v), Some(v)),
        _ => return None,
    };
    if let Some(l) = low {
        *min = Some(min.map_or(l, |old: f32| old.max(l)));
    }
    if let Some(h) = high {
        *max = Some(max.map_or(h, |old: f32| old.min(h)));
    }
    Some(())
}
