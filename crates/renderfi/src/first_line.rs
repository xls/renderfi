//! `::first-line` and `::first-letter`.
//!
//! No node is made for them. After the styles of an update, each node that
//! was styled is asked for the `::first-line` and `::first-letter` rules
//! that fit it (only when a sheet has such rules). Their declarations give
//! a text style, made as the style of a child of the node: the node's
//! *parts* ([`HostParts`]). Then each node with parts names the text node
//! whose first line it styles: itself when it is a text node, else the
//! first text in its flow (through `display: block` boxes), as the first
//! formatted line of CSS.
//!
//! The text node is laid out with the parts (`lay_parts`): first with the
//! first-line style on all its text, to find where the first line ends
//! with that style; then with the style on the text up to there. So the
//! line breaks where a browser breaks it. The text of the first line that
//! the parts style is drawn with their colors and backgrounds
//! ([`FirstPaint`]).
//!
//! Spans keep what they set themselves: a span takes a value of a part
//! where it has the value of the node above (it inherits it).
//!
//! Without such rules none of this runs and nothing is kept.

use crate::frame::{Piece, TextCache, Widths};
use crate::FontSet;
use rf_core::NodeId;
use rf_core::deco::TextShadows;
use rf_core::style::TextStyle;
use rf_text::{FontCollection, InlineBox, TextLayout};
use rf_util::FastMap;
use std::borrow::Cow;
use std::sync::Arc;

/// What a `::first-line` or `::first-letter` rule gives the text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TextPart {
    pub text: TextStyle,
    /// `background-color` (straight alpha); 0: none.
    pub background: u32,
}

/// The parts of one node that has `::first-line` or `::first-letter`
/// rules.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct HostParts {
    /// The node's own text style: what the parts are compared with.
    pub base: TextStyle,
    pub line: Option<TextPart>,
    /// Made as the style of a child of `line` when there is one (the
    /// first letter is in the first line), else of the node.
    pub letter: Option<TextPart>,
}

/// The parts of the nodes of one `Ui`.
#[derive(Default)]
pub(crate) struct FirstLines {
    /// Per node with a fitting rule.
    pub hosts: FastMap<NodeId, Arc<HostParts>>,
    /// Per text node: the parts that style its first line, the outer
    /// node's first.
    pub targets: FastMap<NodeId, Vec<Arc<HostParts>>>,
    /// `Context::structure_version` when the targets were found.
    pub structure: u64,
    /// `::placeholder` (placeholder.rs): per node with a fitting rule.
    pub placeholders: FastMap<NodeId, crate::placeholder::Part>,
}

impl FirstLines {
    /// The parts that style the text of `node` (none for most nodes).
    #[inline]
    pub fn of(&self, node: NodeId) -> Option<&[Arc<HostParts>]> {
        if self.targets.is_empty() {
            return None;
        }
        self.targets.get(&node).map(Vec::as_slice)
    }
}

/// How the first line and the first letter of a text are drawn: the
/// colors of the text the parts style (from byte 0 to `end`), and what is
/// behind it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct FirstPaint {
    /// The glyphs before this byte take their color from `colors`.
    pub end: usize,
    /// (end byte, color), from byte 0, up to `end`.
    pub colors: Vec<(usize, u32)>,
    /// Backgrounds: (start byte, end byte, color), drawn in this order.
    pub fills: Vec<(usize, usize, u32)>,
    /// The text shadows of the first line, when a part changes them.
    pub shadows: Option<TextShadows>,
}

impl FirstPaint {
    /// The color of the glyph at byte `at` (before `end`).
    pub fn color_at(&self, at: usize) -> u32 {
        let i = self.colors.partition_point(|&(end, _)| end <= at).min(self.colors.len().saturating_sub(1));
        self.colors.get(i).map_or(0, |c| c.1)
    }
}

/// The groups of the bits of a text style that a part can change.
const BIT_GROUPS: [u32; 7] = [
    TextStyle::DECORATION,
    7 << TextStyle::DECORATION_STYLE_SHIFT,
    TextStyle::TRANSFORM,
    TextStyle::TABULAR,
    TextStyle::CAPS,
    TextStyle::NO_KERNING,
    TextStyle::UNDERLINE_UNDER,
];

/// Give `s` the values `part` changes in `base` (the style `part` was
/// made under), where `s` has the value of `base`: it inherits it. A
/// part's `vertical-align` raises the text.
pub(crate) fn apply(s: &mut TextStyle, base: &TextStyle, part: &TextStyle) {
    macro_rules! take {
        ($($f:ident),*) => {$(
            if part.$f != base.$f && s.$f == base.$f {
                s.$f = part.$f;
            }
        )*};
    }
    take!(color, font_size, weight, italic, family, line_height, letter_spacing, shadows, rare, smooth, rendering);
    for g in BIT_GROUPS {
        if (part.bits ^ base.bits) & g != 0 && (s.bits ^ base.bits) & g == 0 {
            s.bits = (s.bits & !g) | (part.bits & g);
        }
    }
    s.rise += part.rise;
}

/// Is `c` punctuation that goes with the first letter (the quote before
/// it, the stop after it)? The Unicode punctuation classes, near enough:
/// ASCII punctuation that is not a symbol, Latin-1 marks, the general
/// punctuation block and the CJK brackets.
fn is_punct(c: char) -> bool {
    (c.is_ascii_punctuation() && !"$+<=>^`|~".contains(c))
        || matches!(c, '\u{A1}' | '\u{A7}' | '\u{AB}' | '\u{B6}' | '\u{B7}' | '\u{BB}' | '\u{BF}' | '\u{2010}'..='\u{2027}' | '\u{2030}'..='\u{205E}' | '\u{3001}'..='\u{3003}' | '\u{3008}'..='\u{3011}')
}

/// The bytes of the first letter of `text`, as CSS `::first-letter` takes
/// it: the first letter, digit or other mark (a whole grapheme cluster)
/// after the spaces at the start, with the punctuation before and right
/// after it. None when there is none.
pub(crate) fn first_letter(text: &str) -> Option<(usize, usize)> {
    let start = text.len() - text.trim_start().len();
    let mut at = start;
    for (i, c) in text[start..].char_indices() {
        at = start + i;
        if !is_punct(c) {
            break;
        }
        at = text.len();
    }
    if at >= text.len() || text[at..].starts_with(char::is_whitespace) {
        return None;
    }
    let mut end = rf_text::grapheme::next_boundary(text, at);
    // the punctuation right after it
    while let Some(c) = text[end..].chars().next().filter(|&c| is_punct(c)) {
        end += c.len_utf8();
    }
    Some((start, end))
}

/// `pieces` with the styles of the parts: the first line up to byte
/// `line_end`, the first letter in `letter`. A piece is cut where these
/// ranges start and end.
fn styled<'b>(pieces: &'b [Piece<'b>], parts: &[Arc<HostParts>], line_end: usize, letter: Option<(usize, usize)>) -> Vec<Piece<'b>> {
    let mut cuts = vec![line_end];
    if let Some((a, z)) = letter {
        cuts.extend([a, z]);
    }
    let mut out = Vec::with_capacity(pieces.len() + 3);
    let mut at = 0;
    for p in pieces {
        let (start, end) = (at, at + p.text.len());
        at = end;
        let mut from = start;
        let mut stops: Vec<usize> = cuts.iter().copied().filter(|&c| c > start && c < end && p.text.is_char_boundary(c - start)).collect();
        rf_util::sort::sort(&mut stops);
        stops.dedup();
        stops.push(end);
        for to in stops {
            if to <= from {
                continue;
            }
            let mut style = p.style;
            let in_line = from < line_end;
            let in_letter = letter.is_some_and(|(a, z)| from >= a && to <= z);
            for h in parts {
                let line = h.line.filter(|_| in_line);
                if let Some(l) = line {
                    apply(&mut style, &h.base, &l.text);
                }
                // (the letter's style is made under the first line's, when there is one)
                if let Some(l) = h.letter.filter(|_| in_letter) {
                    apply(&mut style, h.line.as_ref().map_or(&h.base, |l| &l.text), &l.text);
                }
            }
            let mut text = Cow::Borrowed(&p.text[from - start..to - start]);
            // a text-transform of a part, where it keeps the bytes in place
            let how = style.bits & TextStyle::TRANSFORM;
            if how != p.style.bits & TextStyle::TRANSFORM && how != 0 {
                let t = crate::frame::transform_text(text.clone(), how);
                if t.len() == text.len() {
                    text = t;
                }
            }
            out.push(Piece { text, style, node: p.node });
            from = to;
        }
    }
    out
}

/// `pieces` with the style of the first line on all of them (and of the
/// first letter): for the widest word, which can be on the first line.
pub(crate) fn all_styled<'b>(pieces: &'b [Piece<'b>], parts: &[Arc<HostParts>]) -> Vec<Piece<'b>> {
    styled(pieces, parts, usize::MAX, None)
}

/// A text laid out with the parts that style its first line and letter.
pub(crate) struct Laid<'b> {
    pub layout: Arc<TextLayout>,
    /// The pieces with the parts' styles.
    pub pieces: Vec<Piece<'b>>,
    /// The end of the first line, when a part styles it.
    pub line_end: usize,
    pub letter: Option<(usize, usize)>,
}

/// Lay out `pieces` with `parts` (see the module notes).
#[allow(clippy::too_many_arguments)]
pub(crate) fn lay_parts<'b>(cache: &mut TextCache, fonts: &FontCollection, set: &FontSet, pieces: &'b [Piece<'b>], boxes: &[InlineBox], para: &TextStyle, w: Widths, parts: &[Arc<HostParts>]) -> Laid<'b> {
    let total: usize = pieces.iter().map(|p| p.text.len()).sum();
    let letter = if parts.iter().any(|h| h.letter.is_some()) {
        // (the text of the first pieces, as far as a letter can reach)
        let mut head = String::new();
        for p in pieces {
            head.push_str(&p.text);
            if head.len() > 64 {
                break;
            }
        }
        // a box before the letter (a picture) has the first place: no letter
        first_letter(&head).filter(|&(a, _)| !boxes.iter().any(|b| b.offset <= a))
    } else {
        None
    };
    if !parts.iter().any(|h| h.line.is_some()) {
        let pieces = styled(pieces, parts, 0, letter);
        let layout = cache.layout(fonts, set, &pieces, boxes, para, w);
        return Laid { layout, pieces, line_end: 0, letter };
    }
    // the first line's style on all of the text: where does that line end?
    let all = styled(pieces, parts, usize::MAX, letter);
    let first = cache.layout(fonts, set, &all, boxes, para, w);
    let line_end = first.lines.first().map_or(total, |l| l.end).min(total);
    if line_end >= total || first.lines.len() < 2 {
        return Laid { layout: first, pieces: all, line_end: total, letter };
    }
    let pieces = styled(pieces, parts, line_end, letter);
    let layout = cache.layout(fonts, set, &pieces, boxes, para, w);
    Laid { layout, pieces, line_end, letter }
}

/// How `laid` is drawn: the colors of the pieces up to the end of the
/// first line and letter, and the backgrounds of the parts.
pub(crate) fn paint_of(laid: &Laid, parts: &[Arc<HostParts>]) -> FirstPaint {
    let end = laid.line_end.max(laid.letter.map_or(0, |l| l.1));
    let mut colors = Vec::new();
    let mut at = 0;
    for p in &laid.pieces {
        if at >= end {
            break;
        }
        at += p.text.len();
        colors.push((at.min(end), p.style.color));
    }
    let mut fills = Vec::new();
    let mut shadows = None;
    for h in parts {
        if let Some(l) = h.line {
            if l.background >> 24 != 0 && laid.line_end > 0 {
                fills.push((0, laid.line_end, l.background));
            }
            if l.text.shadows != h.base.shadows {
                shadows = Some(l.text.shadows);
            }
        }
    }
    for h in parts {
        if let (Some(l), Some((a, z))) = (h.letter, laid.letter)
            && l.background >> 24 != 0
        {
            fills.push((a, z, l.background));
        }
    }
    FirstPaint { end, colors, fills, shadows }
}

#[cfg(test)]
mod tests {
    use super::first_letter;

    #[test]
    fn the_first_letter_takes_its_punctuation() {
        fn at(t: &str) -> Option<&str> {
            first_letter(t).map(|(a, z)| &t[a..z])
        }
        assert_eq!(at("Hello"), Some("H"));
        assert_eq!(at("  \u{201C}Hi,\u{201D} she said"), Some("\u{201C}H"));
        assert_eq!(at("\"A.\" b"), Some("\"A.\""));
        assert_eq!(at("1999 was"), Some("1"));
        assert_eq!(at("e\u{301}t\u{e9}"), Some("e\u{301}"), "a whole grapheme cluster");
        assert_eq!(at("   "), None);
        assert_eq!(at("\u{201C} x"), None, "punctuation and then a space: no letter");
        assert_eq!(at(""), None);
    }
}
