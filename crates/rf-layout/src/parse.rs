//! Parsers that turn CSS grid strings into [`TrackSize`] lists and
//! [`GridPlacement`]s. Keywords are ASCII case-insensitive, as in CSS.

use crate::{AutoRepeat, GridAreas, GridLine, GridPlacement, MAX_TRACKS, TrackList, TrackSize, name_hash};

/// Parse a track list (`grid-template-columns` / `-rows`), for example
/// `100px 1fr auto`, `repeat(3, 1fr)`, `minmax(100px, 1fr) 20%`.
/// Plain numbers are pixels, `none` is the empty list, line names in
/// brackets (`[main-start]`) are skipped.
///
/// `repeat(auto-fill | auto-fit, ...)` is an error here: see
/// [`parse_track_list`], and so is `subgrid`. Not supported: `masonry`.
pub fn parse_tracks(s: &str) -> Result<Vec<TrackSize>, String> {
    let list = parse_track_list(s)?;
    if list.auto.is_some() {
        return Err("repeat(auto-fill | auto-fit, ...) needs a grid container".into());
    }
    if list.subgrid {
        return Err("subgrid needs a grid container".into());
    }
    Ok(list.tracks)
}

/// Parse a whole track list: the tracks, the line names in brackets and
/// one `repeat(auto-fill | auto-fit, tracks)`. Or `subgrid` with the names
/// of its lines: `subgrid [a] [b c] [d]` names lines 1, 2 and 3.
pub fn parse_track_list(s: &str) -> Result<TrackList, String> {
    let mut list = parse_track_list_with(s, &|_| None)?;
    match list.problems.pop() {
        Some(e) => Err(e),
        None => Ok(list),
    }
}

/// Reads a length the track parser does not know: `calc()`, `min()`,
/// `10em`, ... as a track size (`TrackSize::Len`). `None`: not a length.
pub type LenReader<'a> = &'a dyn Fn(&str) -> Option<TrackSize>;

/// [`parse_track_list`], where `len` reads the lengths that are not plain
/// (math, units of the style). A track that cannot be read is `auto` and
/// is named in [`TrackList::problems`]; the other tracks stay.
pub fn parse_track_list_with(s: &str, len: LenReader) -> Result<TrackList, String> {
    let s = s.trim().to_ascii_lowercase();
    let mut out = TrackList::default();
    if let Some(rest) = s.strip_prefix("subgrid").filter(|r| r.is_empty() || r.starts_with(|c: char| c.is_whitespace() || c == '[')) {
        out.subgrid = true;
        let mut rest = rest.trim_start();
        let mut line = 0;
        while !rest.is_empty() {
            let inner = rest.strip_prefix('[').and_then(|r| r.split_once(']'));
            let Some((names, after)) = inner.filter(|(n, _)| !n.contains('[')) else {
                return Err(format!("subgrid takes only line names in brackets, found `{rest}`"));
            };
            if line > MAX_TRACKS {
                return Err(format!("more than {MAX_TRACKS} tracks"));
            }
            for n in names.split_whitespace() {
                out.names.push((name_hash(n), line));
            }
            line += 1;
            rest = after.trim_start();
        }
        return Ok(out);
    }
    if s == "masonry" {
        return Err("masonry is not supported; place the items in rows or columns, or use flex columns".into());
    }
    if s != "none" {
        track_list(&s, &mut out, true, len)?;
    }
    Ok(out)
}

/// Parse `grid-template-areas`: one quoted string per row, the cells
/// separated by spaces; `.` is a cell of no area. Every area must be a
/// rectangle.
pub fn parse_areas(s: &str) -> Result<GridAreas, String> {
    let s = s.trim();
    let mut out = GridAreas::default();
    if s.eq_ignore_ascii_case("none") || s.is_empty() {
        return Ok(out);
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut rest = s;
    while !rest.is_empty() {
        let q = rest.chars().next().filter(|c| *c == '"' || *c == '\'').ok_or_else(|| format!("grid-template-areas: write each row in quotes, found '{rest}'"))?;
        let end = rest[1..].find(q).ok_or_else(|| "grid-template-areas: unclosed quote".to_string())? + 1;
        // (dots next to each other are one empty cell)
        let cells = rest[1..end].split_whitespace().map(|c| if c.chars().all(|ch| ch == '.') { ".".to_string() } else { c.to_string() }).collect();
        rows.push(cells);
        rest = rest[end + 1..].trim_start();
    }
    let columns = rows.first().map_or(0, Vec::len);
    if columns == 0 || rows.iter().any(|r| r.len() != columns) {
        return Err("grid-template-areas: every row needs the same number of cells".into());
    }
    if rows.len() > MAX_TRACKS || columns > MAX_TRACKS {
        return Err(format!("more than {MAX_TRACKS} tracks"));
    }
    let mut seen: Vec<String> = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for (c, name) in row.iter().enumerate() {
            if name == "." || seen.contains(name) {
                continue;
            }
            seen.push(name.clone());
            let c1 = c + row[c..].iter().take_while(|n| *n == name).count();
            let r1 = r + rows[r..].iter().take_while(|row| row[c] == *name).count();
            // the area is a rectangle, and the name is nowhere else
            for (rr, row2) in rows.iter().enumerate() {
                for (cc, n2) in row2.iter().enumerate() {
                    let inside = (r..r1).contains(&rr) && (c..c1).contains(&cc);
                    if (n2 == name) != inside {
                        return Err(format!("grid-template-areas: the area '{name}' is not a rectangle"));
                    }
                }
            }
            out.areas.push(([name_hash(name), name_hash(&format!("{name}-start")), name_hash(&format!("{name}-end"))], (c, c1), (r, r1)));
        }
    }
    out.rows = rows.len();
    out.columns = columns;
    Ok(out)
}

/// Parse one track size (`grid-auto-rows` / `-columns`), for example
/// `100px`, `1fr`, `auto`, `minmax(50px, max-content)`.
pub fn parse_track(s: &str) -> Result<TrackSize, String> {
    parse_track_with(s, &|_| None)
}

/// [`parse_track`] with a reader for the lengths that are not plain.
pub fn parse_track_with(s: &str, len: LenReader) -> Result<TrackSize, String> {
    track(s.trim().to_ascii_lowercase().as_str(), len)
}

/// Parse `grid-column` / `grid-row`: `1 / 3`, `2`, `-1`, `span 2`,
/// `1 / span 2`, `span 2 / -1`, `auto`, and named lines: `main`,
/// `main 2`, `content-start / content-end`.
pub fn parse_placement(s: &str) -> Result<GridPlacement, String> {
    let s = s.trim().to_ascii_lowercase();
    let mut parts = s.split('/');
    let start = line(parts.next().unwrap_or(""))?;
    // `main` alone is `main / main`: the area called main
    let end = match parts.next() {
        Some(p) => line(p)?,
        None if matches!(start, GridLine::Named { .. }) => start,
        None => GridLine::Auto,
    };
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
            Err(_) if is_name(n) => Ok(named(n, 1)),
            Err(_) => Err(format!("invalid grid line `{n}`")),
        },
        [a, b] if is_name(a) || is_name(b) => {
            let (name, k) = if is_name(a) { (a, b) } else { (b, a) };
            match k.parse::<i16>() {
                Ok(k) if k != 0 => Ok(named(name, k)),
                _ => Err(format!("invalid grid line `{}`", p.trim())),
            }
        }
        _ => Err(format!("invalid grid line `{}`", p.trim())),
    }
}

/// A line name: an identifier that is no keyword.
fn is_name(t: &str) -> bool {
    t.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '-') && t.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-') && !matches!(t, "auto" | "span")
}

fn named(name: &str, nth: i16) -> GridLine {
    GridLine::Named { name: name_hash(name), start: name_hash(&format!("{name}-start")), end: name_hash(&format!("{name}-end")), nth }
}

/// The tracks of `s` into `out`; `top`: not inside a repeat (names and
/// an automatic repeat are kept only there).
fn track_list(s: &str, out: &mut TrackList, top: bool, len: LenReader) -> Result<(), String> {
    for tok in tokens(s)? {
        if let Some(names) = tok.strip_prefix('[') {
            if top && out.auto.as_ref().is_none_or(|a| a.at != out.tracks.len()) {
                for n in names.trim_end_matches(']').split_whitespace() {
                    out.names.push((name_hash(n), out.tracks.len()));
                }
            }
            continue;
        }
        let Some(args) = call(tok, "repeat")? else {
            match track(tok, len) {
                Ok(t) => out.tracks.push(t),
                Err(e) => {
                    out.problems.push(e);
                    out.tracks.push(TrackSize::Auto);
                }
            }
            continue;
        };
        // (as in CSS: no repeat inside a repeat, so the depth is 2 at most)
        if !top {
            return Err(format!("`{tok}`: a repeat cannot hold a repeat"));
        }
        let (n, list) = split_comma(args).ok_or_else(|| format!("missing `,` in `{tok}`"))?;
        let n = n.trim();
        let mut one = TrackList::default();
        track_list(list, &mut one, false, len)?;
        out.problems.append(&mut one.problems);
        if one.tracks.is_empty() {
            return Err(format!("empty repeat in `{tok}`"));
        }
        if n == "auto-fill" || n == "auto-fit" {
            if !top || out.auto.is_some() {
                return Err(format!("one repeat(auto-fill | auto-fit, ...) per track list: `{s}`"));
            }
            out.auto = Some(AutoRepeat { at: out.tracks.len(), fit: n == "auto-fit", tracks: one.tracks });
            continue;
        }
        // (a count that is math: `repeat(calc(1 + 1), 1fr)`, rounded)
        let count: usize = match n.parse() {
            Ok(c) => c,
            Err(_) => match len(n) {
                Some(TrackSize::Len(crate::Dimension::Px(v))) if v.is_finite() && v >= 0.5 => v.round() as usize,
                Some(TrackSize::Px(v)) if v.is_finite() && v >= 0.5 => v.round() as usize,
                _ => return Err(format!("repeat count must be a positive integer, auto-fill or auto-fit, got `{n}`")),
            },
        };
        if count == 0 {
            return Err(format!("empty repeat in `{tok}`"));
        }
        if out.tracks.len() + count * one.tracks.len() > MAX_TRACKS {
            return Err(format!("more than {MAX_TRACKS} tracks"));
        }
        for _ in 0..count {
            out.tracks.extend(one.tracks.iter().cloned());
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

/// Split at the first `,` that is not inside `()`.
fn split_comma(s: &str) -> Option<(&str, &str)> {
    let mut depth = 0i32;
    for (i, c) in s.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth == 0 => return Some((&s[..i], &s[i + 1..])),
            _ => {}
        }
    }
    None
}

/// The arguments of `name(...)`, or `None` if `t` is not that function.
fn call<'a>(t: &'a str, name: &str) -> Result<Option<&'a str>, String> {
    match t.strip_prefix(name).and_then(|r| r.strip_prefix('(')) {
        Some(rest) => rest.strip_suffix(')').map(Some).ok_or_else(|| format!("missing `)` in `{t}`")),
        None => Ok(None),
    }
}

fn track(t: &str, len: LenReader) -> Result<TrackSize, String> {
    if let Some(arg) = call(t, "fit-content")? {
        return match breadth(arg.trim(), len)? {
            l @ (TrackSize::Px(_) | TrackSize::Percent(_) | TrackSize::Len(_)) => Ok(TrackSize::FitContent(Box::new(l))),
            _ => Err(format!("fit-content() takes a length or a percentage: `{t}`")),
        };
    }
    let Some(args) = call(t, "minmax")? else { return breadth(t, len) };
    let (a, b) = split_comma(args).ok_or_else(|| format!("minmax() needs two values: `{t}`"))?;
    let (min, max) = (breadth(a.trim(), len)?, breadth(b.trim(), len)?);
    if let TrackSize::Fr(_) = min {
        return Err(format!("the minimum in `{t}` cannot be fr"));
    }
    Ok(TrackSize::minmax(min, max))
}

/// One plain track breadth: a keyword, length, percentage or fr.
fn breadth(t: &str, len: LenReader) -> Result<TrackSize, String> {
    let num = |v: &str| match v.trim().parse::<f32>() {
        Ok(n) if n.is_finite() && n >= 0.0 => Ok(n),
        _ => Err(format!("invalid track size `{t}`")),
    };
    // math and units of the style: read by the caller
    if t.contains('(') || t.ends_with(|c: char| c.is_ascii_alphabetic()) && !t.ends_with("px") && !t.ends_with("fr") && !matches!(t, "auto" | "min-content" | "max-content") {
        return len(t).ok_or_else(|| format!("invalid track size `{t}`"));
    }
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
