//! Incremental highlighting of a document by line.
//!
//! The tokenizer is a line-state machine: a line's tokens depend only on
//! its text and the state stack at its start. [`Highlighter`] keeps the
//! state at the end of every line (interned to a `u32`). After an edit
//! only the changed lines are tokenized again, and the lines after them
//! only until a line ends in the same state as before: from there on the
//! old states are right again. Typing in a million lines costs one line.
//!
//! Lines are tokenized on demand: [`Highlighter::update`] brings the
//! states up to a line within a budget of lines, so the first screen of a
//! huge file shows at once and a background pass (the editor runs it on
//! idle frames) does the rest. Lines past what is known are tokenized from
//! a guessed state ([`Highlighter::tokens`] says so) until it gets there.

use crate::grammar::{Grammar, Token};
use crate::regex::Cache;
use rf_util::FastMap;
use std::sync::Arc;

/// No state known for the line.
const UNKNOWN: u32 = u32::MAX;
/// Deepest state stack kept (deeper nesting keeps its innermost states).
const MAX_DEPTH: usize = 32;

/// A vector with a gap at the last edit, so edits near each other (typing,
/// Enter) move few items even in a million lines.
#[derive(Clone, Debug, Default)]
pub struct GapVec<T: Copy> {
    buf: Vec<T>,
    gap: usize,
    gap_len: usize,
}

impl<T: Copy + Default> GapVec<T> {
    pub fn new(len: usize, value: T) -> GapVec<T> {
        GapVec { buf: vec![value; len], gap: len, gap_len: 0 }
    }

    pub fn len(&self) -> usize {
        self.buf.len() - self.gap_len
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn raw(&self, i: usize) -> usize {
        if i < self.gap { i } else { i + self.gap_len }
    }

    #[inline]
    pub fn get(&self, i: usize) -> T {
        self.buf[self.raw(i)]
    }

    #[inline]
    pub fn set(&mut self, i: usize, v: T) {
        let r = self.raw(i);
        self.buf[r] = v;
    }

    fn move_gap(&mut self, to: usize) {
        if to < self.gap {
            self.buf.copy_within(to..self.gap, to + self.gap_len);
        } else if to > self.gap {
            self.buf.copy_within(self.gap + self.gap_len..to + self.gap_len, self.gap);
        }
        self.gap = to;
    }

    /// Replace `remove` items at `at` with `insert` copies of `value`.
    pub fn splice(&mut self, at: usize, remove: usize, insert: usize, value: T) {
        self.move_gap(at);
        // the removed items join the gap
        self.gap_len += remove;
        if insert > self.gap_len {
            // grow the gap: a quarter of the length more, so growth is amortized
            let more = insert - self.gap_len + self.len() / 4 + 16;
            let tail = self.gap + self.gap_len;
            self.buf.splice(tail..tail, std::iter::repeat_n(T::default(), more));
            self.gap_len += more;
        }
        for i in 0..insert {
            self.buf[self.gap + i] = value;
        }
        self.gap += insert;
        self.gap_len -= insert;
    }
}

/// The highlighting state of one document.
pub struct Highlighter {
    grammar: Arc<Grammar>,
    /// Interned state stacks; id 0 is the empty stack (the first state).
    stacks: Vec<Box<[u16]>>,
    ids: FastMap<Box<[u16]>, u32>,
    /// The state at the end of each line.
    ends: GapVec<u32>,
    /// Lines before this have the right end states.
    valid: usize,
    /// Lines before this were tokenized at some time; their stored states
    /// are right again once the line before them is (unless edited).
    frontier: usize,
    /// First lines of edits between `valid` and `frontier`, sorted.
    dirty: Vec<usize>,
    caches: Vec<Cache>,
    stack: Vec<u16>,
    scratch: Vec<Token>,
    /// Lines tokenized again since the last `take_restyled`.
    restyled: Option<(usize, usize)>,
    /// Lines tokenized (for tests and timings).
    pub lines_tokenized: u64,
}

impl Highlighter {
    /// A highlighter for a document of `lines` lines, nothing tokenized yet.
    pub fn new(grammar: Arc<Grammar>, lines: usize) -> Highlighter {
        let mut ids = FastMap::default();
        ids.insert(Box::from([] as [u16; 0]), 0);
        Highlighter {
            grammar,
            stacks: vec![Box::from([] as [u16; 0])],
            ids,
            ends: GapVec::new(lines, UNKNOWN),
            valid: 0,
            frontier: 0,
            dirty: Vec::new(),
            caches: Vec::new(),
            stack: Vec::new(),
            scratch: Vec::new(),
            restyled: None,
            lines_tokenized: 0,
        }
    }

    pub fn grammar(&self) -> &Arc<Grammar> {
        &self.grammar
    }

    pub fn line_count(&self) -> usize {
        self.ends.len()
    }

    /// Lines before this one have their final tokens.
    pub fn valid_lines(&self) -> usize {
        self.valid
    }

    /// All lines have their final tokens.
    pub fn is_done(&self) -> bool {
        self.valid >= self.ends.len()
    }

    /// Lines `first..first + removed` became `inserted` new lines.
    pub fn edit(&mut self, first: usize, removed: usize, inserted: usize) {
        let removed = removed.min(self.ends.len().saturating_sub(first));
        // the line after the edit depends on the end state of its last line:
        // keep the old one, so a retokenized line that ends the same way
        // shows the rest is still right
        let last_end = if removed > 0 { self.ends.get(first + removed - 1) } else { UNKNOWN };
        self.ends.splice(first, removed, inserted, UNKNOWN);
        if inserted > 0 {
            self.ends.set(first + inserted - 1, last_end);
        }
        let shift = |d: usize| if d >= first + removed { d + inserted - removed } else { d.min(first) };
        for d in &mut self.dirty {
            *d = shift(*d);
        }
        // A pass that is not done stops at `valid`: the lines from there to
        // the frontier still wait. An edit before that point moves `valid`
        // back, so keep the old stop as a dirty line. Else the pass jumps
        // from the edit to the frontier and never does those lines.
        let stop = (self.valid > first).then(|| shift(self.valid));
        self.frontier = if self.frontier > first { shift(self.frontier).max(first) } else { self.frontier };
        let before = self.dirty.len();
        self.dirty.extend([Some(first), stop].into_iter().flatten().filter(|&d| d < self.frontier));
        if self.dirty.len() > before {
            self.dirty.sort_unstable();
            self.dirty.dedup();
        }
        self.valid = self.valid.min(first);
    }

    /// Forget every state (a new text with `lines` lines).
    pub fn reset(&mut self, lines: usize) {
        self.ends = GapVec::new(lines, UNKNOWN);
        self.valid = 0;
        self.frontier = 0;
        self.dirty.clear();
    }

    fn intern(&mut self, stack: &[u16]) -> u32 {
        let stack = &stack[stack.len().saturating_sub(MAX_DEPTH)..];
        if let Some(&id) = self.ids.get(stack) {
            return id;
        }
        let id = self.stacks.len() as u32;
        self.stacks.push(stack.into());
        self.ids.insert(stack.into(), id);
        id
    }

    fn state_before(&self, line: usize) -> u32 {
        match line.checked_sub(1).map(|l| self.ends.get(l)) {
            Some(UNKNOWN) | None => 0,
            Some(s) => s,
        }
    }

    /// Tokenize lines until the first `upto` lines are final, at most
    /// `budget` lines. `lines(i)` gives the text of the lines from line
    /// `i` on (without their `\n`). Returns true when all `upto` are done.
    pub fn update<'t, I: Iterator<Item = &'t str>>(&mut self, upto: usize, budget: usize, mut lines: impl FnMut(usize) -> I) -> bool {
        let upto = upto.min(self.ends.len());
        let mut done = 0;
        let mut toks = std::mem::take(&mut self.scratch);
        let mut stack = std::mem::take(&mut self.stack);
        'outer: while self.valid < upto && done < budget {
            let start = self.valid;
            stack.clear();
            stack.extend_from_slice(&self.stacks[self.state_before(start) as usize]);
            for text in lines(start) {
                let i = self.valid;
                toks.clear();
                self.grammar.tokenize_line(text, &mut stack, &mut self.caches, &mut toks);
                let id = self.intern(&stack);
                let old = self.ends.get(i);
                self.ends.set(i, id);
                self.restyled = Some(self.restyled.map_or((i, i), |(a, b)| (a.min(i), b.max(i))));
                self.valid = i + 1;
                done += 1;
                while self.dirty.first().is_some_and(|&d| d <= i) {
                    self.dirty.remove(0);
                }
                if old == id && self.valid < self.frontier {
                    // the rest is as before, up to the next edit
                    self.valid = self.dirty.first().copied().unwrap_or(self.frontier).min(self.frontier);
                    continue 'outer;
                }
                if self.valid >= upto || done >= budget {
                    break 'outer;
                }
            }
            break;
        }
        self.frontier = self.frontier.max(self.valid);
        self.lines_tokenized += done as u64;
        self.scratch = toks;
        self.stack = stack;
        self.valid >= upto
    }

    /// The lines tokenized by [`Highlighter::update`] since the last call
    /// (first, last): their colors may have changed (a view that keeps
    /// colored lines, such as a minimap, draws them again).
    pub fn take_restyled(&mut self) -> Option<(usize, usize)> {
        self.restyled.take()
    }

    /// The tokens of line `line` (its text without the `\n`), added to
    /// `out`. True when they are final; false when the line is past the
    /// lines done and was tokenized from a guessed state.
    pub fn tokens(&mut self, line: usize, text: &str, out: &mut Vec<Token>) -> bool {
        let exact = line <= self.valid;
        // past the known lines the stored state of the line before (from an
        // earlier pass) is the best guess
        let mut stack = std::mem::take(&mut self.stack);
        stack.clear();
        stack.extend_from_slice(&self.stacks[self.state_before(line) as usize]);
        self.grammar.tokenize_line(text, &mut stack, &mut self.caches, out);
        self.stack = stack;
        exact
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gap_vec_splices() {
        let mut g = GapVec::new(5, 0u32);
        for i in 0..5 {
            g.set(i, i as u32);
        }
        g.splice(2, 1, 3, 9);
        assert_eq!((0..g.len()).map(|i| g.get(i)).collect::<Vec<_>>(), vec![0, 1, 9, 9, 9, 3, 4]);
        g.splice(0, 2, 0, 0);
        g.splice(5, 0, 2, 7);
        assert_eq!((0..g.len()).map(|i| g.get(i)).collect::<Vec<_>>(), vec![9, 9, 9, 3, 4, 7, 7]);
        g.splice(1, 6, 0, 0);
        assert_eq!((0..g.len()).map(|i| g.get(i)).collect::<Vec<_>>(), vec![9]);
    }

    type Lines<'a> = std::iter::Map<std::slice::Iter<'a, String>, fn(&String) -> &str>;

    fn doc<'a>(lines: &'a [String]) -> impl FnMut(usize) -> Lines<'a> + 'a {
        move |i| lines[i..].iter().map(String::as_str as fn(&String) -> &str)
    }

    #[test]
    fn an_edit_retokenizes_until_the_state_matches() {
        let g = crate::grammar("rust").unwrap();
        let mut lines: Vec<String> = (0..1000).map(|i| format!("let x{i} = {i}; // line")).collect();
        let mut h = Highlighter::new(g, lines.len());
        assert!(h.update(1000, usize::MAX, doc(&lines)));
        assert_eq!(h.lines_tokenized, 1000);
        // typing in line 500 that keeps its end state: one line
        lines[500].push('x');
        h.edit(500, 1, 1);
        let before = h.lines_tokenized;
        assert!(h.update(1000, usize::MAX, doc(&lines)));
        assert_eq!(h.lines_tokenized - before, 1);
        // opening a block comment changes every line after it
        lines[500] = "/* open".into();
        h.edit(500, 1, 1);
        let before = h.lines_tokenized;
        h.update(1000, usize::MAX, doc(&lines));
        assert_eq!(h.lines_tokenized - before, 500);
        let mut t = Vec::new();
        h.tokens(900, &lines[900], &mut t);
        assert_eq!(t, vec![Token { end: lines[900].len() as u32, kind: crate::Kind::Comment }]);
        // closing it again: the lines after the close match their old state
        lines[700] = "*/".into();
        h.edit(700, 1, 1);
        let before = h.lines_tokenized;
        h.update(1000, usize::MAX, doc(&lines));
        assert!(h.lines_tokenized - before < 400, "{}", h.lines_tokenized - before);
        // Enter splits a line; two edits far apart both get done
        lines.insert(10, "fn f() {".into());
        h.edit(10, 0, 1);
        lines[800].push_str(" /*");
        h.edit(800, 1, 1);
        h.update(1001, usize::MAX, doc(&lines));
        let mut fresh = Highlighter::new(crate::grammar("rust").unwrap(), lines.len());
        fresh.update(1001, usize::MAX, doc(&lines));
        for i in 0..lines.len() {
            assert_ne!(h.ends.get(i), UNKNOWN);
            assert_eq!(h.stacks[h.ends.get(i) as usize], fresh.stacks[fresh.ends.get(i) as usize], "line {i}");
        }
    }

    #[test]
    fn budgets_and_guesses() {
        let g = crate::grammar("rust").unwrap();
        let lines: Vec<String> = (0..100).map(|i| if i == 0 { "/*".into() } else { format!("x{i}") }).collect();
        let mut h = Highlighter::new(g, lines.len());
        assert!(!h.update(100, 10, doc(&lines)));
        assert_eq!(h.valid_lines(), 10);
        let mut t = Vec::new();
        // line 50 is past the done lines: tokenized from a guess (plain code)
        assert!(!h.tokens(50, &lines[50], &mut t));
        assert_ne!(t[0].kind, crate::Kind::Comment);
        while !h.update(100, 10, doc(&lines)) {}
        t.clear();
        assert!(h.tokens(50, &lines[50], &mut t));
        assert_eq!(t[0].kind, crate::Kind::Comment);
    }
}
