//! Inline decorations: color squares before color values and numbers that
//! a drag changes. A [`LineDecorator`] finds them, one line at a time, for
//! the lines the editor shows. They are drawn only. The text, its columns
//! and the events stay as they are without decorations.
//!
//! An editor with no decorator pays one `None` check per line.

use super::services::{Inline, InlineKind, LineDecorator};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Longer lines get no decorations (minified files stay fast).
const MAX_LINE: usize = 2000;
/// Lines whose decorations are kept.
const KEPT: usize = 1024;

type Kept = HashMap<usize, (u64, Arc<[Inline]>)>;

/// The decorator of an editor and what it said about the lines shown.
#[derive(Default)]
pub(crate) struct Decos {
    pub decorator: Option<Arc<dyn LineDecorator>>,
    /// The room a color square takes in its line (0 before the first paint).
    pub sw: f32,
    /// By line: the hash of its text and its decorations.
    kept: Mutex<Kept>,
}

fn hash(text: &str) -> u64 {
    text.bytes().fold(0xCBF2_9CE4_8422_2325, |h, b| (h ^ b as u64).wrapping_mul(0x0100_0000_01B3))
}

impl Decos {
    pub fn set(&mut self, decorator: Option<Arc<dyn LineDecorator>>) {
        self.decorator = decorator;
        self.kept.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    /// The decorations of line `line`, whose text is `text`. None: it has none.
    pub fn of(&self, line: usize, text: &str) -> Option<Arc<[Inline]>> {
        let d = self.decorator.as_ref()?;
        if text.is_empty() || text.len() > MAX_LINE {
            return None;
        }
        let h = hash(text);
        let mut kept = self.kept.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((kh, v)) = kept.get(&line)
            && *kh == h
        {
            return (!v.is_empty()).then(|| v.clone());
        }
        let mut out = Vec::new();
        d.decorate(text, &mut out);
        // only what is sound: in order, inside the line, on character boundaries
        let mut end = 0;
        out.retain(|i| {
            let ok = i.start >= end && i.end > i.start && i.end <= text.len() && text.is_char_boundary(i.start) && text.is_char_boundary(i.end);
            if ok {
                end = i.end;
            }
            ok
        });
        if kept.len() >= KEPT {
            kept.clear();
        }
        let v: Arc<[Inline]> = out.into();
        kept.insert(line, (h, v.clone()));
        (!v.is_empty()).then_some(v)
    }

    /// The room the color squares up to column `col` take.
    pub fn shift(&self, line: usize, text: &str, col: usize) -> f32 {
        match self.of(line, text) {
            Some(v) => self.sw * colors(&v).take_while(|i| i.start <= col).count() as f32,
            None => 0.0,
        }
    }
}

/// The color values of a line's decorations.
pub(crate) fn colors(v: &[Inline]) -> impl Iterator<Item = &Inline> {
    v.iter().filter(|i| matches!(i.kind, InlineKind::Color(_)))
}

/// A number as the text has it: its value and the digits after the point.
pub(crate) fn parse_number(text: &str) -> Option<(f64, usize)> {
    let v: f64 = text.parse().ok().filter(|v: &f64| v.is_finite())?;
    if text.contains(['e', 'E']) {
        return None;
    }
    let decimals = text.split_once('.').map_or(0, |(_, d)| d.len());
    Some((v, decimals.min(6)))
}

/// `v` with `decimals` digits after the point (never "-0").
pub(crate) fn format_number(v: f64, decimals: usize) -> String {
    let s = format!("{v:.decimals$}");
    if s.trim_start_matches('-').bytes().all(|b| b == b'0' || b == b'.') { s.trim_start_matches('-').to_string() } else { s }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Hexes;
    impl LineDecorator for Hexes {
        fn decorate(&self, line: &str, out: &mut Vec<Inline>) {
            for (i, _) in line.match_indices('#') {
                out.push(Inline { start: i, end: (i + 4).min(line.len()), kind: InlineKind::Color(0xFF00_0000) });
            }
        }
    }

    #[test]
    fn numbers_keep_their_digits() {
        assert_eq!(parse_number("12"), Some((12.0, 0)));
        assert_eq!(parse_number("-0.50"), Some((-0.5, 2)));
        assert_eq!(parse_number("1e3"), None);
        assert_eq!(parse_number("px"), None);
        assert_eq!(format_number(12.0, 0), "12");
        assert_eq!(format_number(-0.04, 1), "0.0");
        assert_eq!(format_number(-1.25, 2), "-1.25");
    }

    #[test]
    fn decorations_are_kept_per_line_text() {
        let mut d = Decos { sw: 10.0, ..Decos::default() };
        assert!(d.of(0, "a #fff").is_none(), "no decorator, no decorations");
        d.set(Some(Arc::new(Hexes)));
        assert_eq!(d.of(0, "a #fff b #000").unwrap().len(), 2);
        assert_eq!(d.shift(0, "a #fff b #000", 1), 0.0);
        assert_eq!(d.shift(0, "a #fff b #000", 2), 10.0);
        assert_eq!(d.shift(0, "a #fff b #000", 12), 20.0);
        // the same line with another text is asked again
        assert!(d.of(0, "plain").is_none());
        assert_eq!(d.of(0, "x #abc").unwrap()[0].start, 2);
    }
}
