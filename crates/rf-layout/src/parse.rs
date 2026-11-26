//! Parsers that turn CSS grid strings into [`TrackSize`] lists and
//! [`GridPlacement`]s. Keywords are ASCII case-insensitive, as in CSS.

use crate::{GridLine, GridPlacement, MAX_TRACKS, TrackSize};

/// Parse a track list (`grid-template-columns` / `-rows`), for example
/// `100px 1fr auto`, `repeat(3, 1fr)`, `minmax(100px, 1fr) 20%`.
/// Plain numbers are pixels, `none` is the empty list, line names in
/// brackets (`[main-start]`) are skipped.
///
/// Not supported (returns an error): `repeat(auto-fill | auto-fit, ...)`,
/// `fit-content()`, `subgrid`, `masonry`.
pub fn parse_tracks(s: &str) -> Result<Vec<TrackSize>, String> {
    let s = s.trim().to_ascii_lowercase();
    let mut out = Vec::new();
    if s != "none" {
        track_list(&s, &mut out)?;
    }
    Ok(out)
}

/// Parse one track size (`grid-auto-rows` / `-columns`), for example
/// `100px`, `1fr`, `auto`, `minmax(50px, max-content)`.
pub fn parse_track(s: &str) -> Result<TrackSize, String> {
    track(s.trim().to_ascii_lowercase().as_str())
}

/// Parse `grid-column` / `grid-row`: `1 / 3`, `2`, `-1`, `span 2`,
/// `1 / span 2`, `span 2 / -1`, `auto`. Named lines are not supported.
pub fn parse_placement(s: &str) -> Result<GridPlacement, String> {
    let s = s.trim().to_ascii_lowercase();
    let mut parts = s.split('/');
    let start = line(parts.next().unwrap_or(""))?;
    let end = parts.next().map_or(Ok(GridLine::Auto), line)?;
    if parts.next().is_some() {
        return Err(format!("too many `/` in `{s}`"));
    }
    Ok(GridPlacement { start, end })
}

fn line(p: &str) -> Result<GridLine, String> {
    let words: Vec<&str> = p.split_whitespace().collect();
    match words[..] {
        ["auto"] => Ok(GridLine::Auto),
        ["span", n] | [n, "span"] => match n.parse::<u32>() {
            Ok(n) if n > 0 => Ok(GridLine::Span(n)),
            _ => Err(format!("`span` needs a positive integer, got `{n}`")),
        },
        [n] => match n.parse::<i32>() {
            Ok(n) if n != 0 => Ok(GridLine::Line(n)),
            Ok(_) => Err("grid line 0 does not exist".into()),
            Err(_) => Err(format!("unsupported grid line `{n}` (named lines are not supported)")),
        },
        _ => Err(format!("invalid grid line `{}`", p.trim())),
    }
}

fn track_list(s: &str, out: &mut Vec<TrackSize>) -> Result<(), String> {
    for tok in tokens(s)? {
        if tok.starts_with('[') {
            continue; // line names are ignored
        }
        let Some(args) = call(tok, "repeat")? else {
            out.push(track(tok)?);
            continue;
        };
        let (n, list) = args.split_once(',').ok_or_else(|| format!("missing `,` in `{tok}`"))?;
        let n = n.trim();
        let count: usize = n.parse().map_err(|_| {
            format!("repeat count must be a positive integer, got `{n}` (auto-fill / auto-fit are not supported)")
        })?;
        let mut one = Vec::new();
        track_list(list, &mut one)?;
        if count == 0 || one.is_empty() {
            return Err(format!("empty repeat in `{tok}`"));
        }
        if out.len() + count * one.len() > MAX_TRACKS {
            return Err(format!("more than {MAX_TRACKS} tracks"));
        }
        for _ in 0..count {
            out.extend(one.iter().cloned());
        }
    }
    Ok(())
}

/// Split at top-level whitespace (not inside `()` or `[]`).
fn tokens(s: &str) -> Result<Vec<&str>, String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut start = None;
    for (i, c) in s.char_indices() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth -= 1,
            _ => {}
        }
        if depth < 0 {
            return Err(format!("unbalanced `{c}` in `{s}`"));
        }
        if c.is_whitespace() && depth == 0 {
            if let Some(st) = start.take() {
                out.push(&s[st..i]);
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if depth != 0 {
        return Err(format!("unbalanced brackets in `{s}`"));
    }
    if let Some(st) = start {
        out.push(&s[st..]);
    }
    Ok(out)
}

/// The arguments of `name(...)`, or `None` if `t` is not that function.
fn call<'a>(t: &'a str, name: &str) -> Result<Option<&'a str>, String> {
    match t.strip_prefix(name).and_then(|r| r.strip_prefix('(')) {
        Some(rest) => rest.strip_suffix(')').map(Some).ok_or_else(|| format!("missing `)` in `{t}`")),
        None => Ok(None),
    }
}

fn track(t: &str) -> Result<TrackSize, String> {
    let Some(args) = call(t, "minmax")? else { return breadth(t) };
    let (a, b) = args.split_once(',').ok_or_else(|| format!("minmax() needs two values: `{t}`"))?;
    let (min, max) = (breadth(a.trim())?, breadth(b.trim())?);
    if let TrackSize::Fr(_) = min {
        return Err(format!("the minimum in `{t}` cannot be fr"));
    }
    Ok(TrackSize::minmax(min, max))
}

/// One plain track breadth: a keyword, length, percentage or fr.
fn breadth(t: &str) -> Result<TrackSize, String> {
    let num = |v: &str| match v.trim().parse::<f32>() {
        Ok(n) if n.is_finite() && n >= 0.0 => Ok(n),
        _ => Err(format!("invalid track size `{t}`")),
    };
    Ok(match t {
        "auto" => TrackSize::Auto,
        "min-content" => TrackSize::MinContent,
        "max-content" => TrackSize::MaxContent,
        _ => {
            if let Some(v) = t.strip_suffix("px") {
                TrackSize::Px(num(v)?)
            } else if let Some(v) = t.strip_suffix("fr") {
                TrackSize::Fr(num(v)?)
            } else if let Some(v) = t.strip_suffix('%') {
                TrackSize::Percent(num(v)?)
            } else {
                TrackSize::Px(num(t)?)
            }
        }
    })
}
