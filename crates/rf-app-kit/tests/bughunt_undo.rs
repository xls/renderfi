//! Bug hunt: the undo stack. A fixed-seed fuzzer (pushes, merges,
//! transactions, undo, redo, limits, clean marks) against a small
//! document, and single tests. Each `#[ignore]`d test fails because of a
//! real bug.

use rf_app_kit::undo::{Command, Limit, Owned, UndoStack};
use std::any::Any;
use std::time::Duration;

/// The document: eight numbers.
type Doc = [i32; 8];

struct Set {
    at: usize,
    before: i32,
    after: i32,
}

impl Set {
    fn new(doc: &Doc, at: usize, after: i32) -> Set {
        Set { at, before: doc[at], after }
    }
}

impl Command<Owned<Doc>> for Set {
    fn apply(&mut self, d: &mut Doc) {
        d[self.at] = self.after;
    }
    fn revert(&mut self, d: &mut Doc) {
        d[self.at] = self.before;
    }
    fn label(&self) -> &str {
        "Set"
    }
    fn merge_key(&self) -> Option<u64> {
        Some(self.at as u64)
    }
    fn merge(&mut self, next: &dyn Any) -> bool {
        match next.downcast_ref::<Set>() {
            Some(n) if n.at == self.at => {
                self.after = n.after;
                true
            }
            _ => false,
        }
    }
    fn is_noop(&self) -> bool {
        self.before == self.after
    }
}

type Stack = UndoStack<Owned<Doc>>;

/// BUG: `undo` commits the open transactions first, `redo` does not look
/// at them. With a transaction open (a drag that sent its first change),
/// `redo` applies the step that was undone before ON TOP of the open
/// change, and the commit then files the transaction AFTER it. The stack
/// now tells another story than what happened: undo all and redo all
/// does not bring the document back.
#[test]
#[ignore = "bug: redo while a transaction is open applies an old step over the new change"]
fn redo_while_a_transaction_is_open() {
    let mut doc: Doc = [0; 8];
    let mut s = Stack::new();
    let c = Set::new(&doc, 0, 1);
    s.push(&mut doc, c);
    s.seal();
    assert!(s.undo(&mut doc));
    assert_eq!(doc[0], 0);
    // a drag starts: a transaction with its first change
    s.begin("drag");
    let c = Set::new(&doc, 0, 5);
    s.push(&mut doc, c);
    assert_eq!(doc[0], 5);
    // Ctrl+Y during the drag: the new change made the undone step stale
    let redone = s.redo(&mut doc);
    s.commit();
    let now = doc;
    let mut steps = 0;
    while s.undo(&mut doc) {
        steps += 1;
    }
    while s.redo(&mut doc) {}
    assert_eq!(doc, now, "undo all ({steps} steps) and redo all changes the document; redo during the transaction returned {redone}");
    assert!(!redone, "a new change was made: there is nothing to redo");
}

/// A tiny random number generator (xorshift), so runs repeat.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

/// Random operations. `redo_in_transactions`: also redo while a
/// transaction is open (the bug above).
fn fuzz(seed: u64, steps: usize, redo_in_transactions: bool) -> Result<(), String> {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut doc: Doc = [0; 8];
    let mut s = Stack::new();
    // the document when it was last marked clean
    let mut saved: Option<Doc> = Some(doc);
    let mut log: Vec<String> = Vec::new();
    for n in 0..steps {
        let op = rng.below(20);
        match op {
            0..=7 => {
                let (at, v) = (rng.below(8), rng.below(4) as i32);
                log.push(format!("push {at}={v}"));
                let cmd = Set::new(&doc, at, v);
                s.push(&mut doc, cmd);
            }
            8 => {
                log.push("seal".into());
                s.seal();
            }
            9 => {
                log.push("begin".into());
                s.begin("group");
            }
            10 => {
                log.push("commit".into());
                s.commit();
            }
            11 => {
                log.push("cancel".into());
                s.cancel(&mut doc);
            }
            12 | 13 => {
                log.push("undo".into());
                s.undo(&mut doc);
            }
            14 | 15 => {
                if redo_in_transactions || !s.in_transaction() {
                    log.push("redo".into());
                    s.redo(&mut doc);
                }
            }
            16 => {
                let limit = Limit { steps: rng.below(6), bytes: [0, 64, 4096, usize::MAX][rng.below(4)] };
                log.push(format!("limit {limit:?}"));
                s.set_limit(limit);
            }
            17 => {
                if !s.in_transaction() {
                    log.push("mark clean".into());
                    s.mark_clean();
                    saved = Some(doc);
                }
            }
            18 => {
                let w = [0, 1000][rng.below(2)];
                log.push(format!("merge window {w} ms"));
                s.set_merge_window(Duration::from_millis(w));
            }
            _ => {
                if rng.below(4) == 0 && !s.in_transaction() {
                    log.push("clear".into());
                    s.clear();
                    saved = Some(doc);
                }
            }
        }
        let tail = || log[log.len().saturating_sub(25)..].join(", ");
        if s.undo_count() + s.redo_count() > s.limit().steps.max(1) {
            return Err(format!("step {n}: {} steps kept, the limit is {}: {}", s.undo_count() + s.redo_count(), s.limit().steps, tail()));
        }
        // not dirty means: the document is the saved one
        if !s.in_transaction()
            && !s.is_dirty()
            && let Some(saved) = saved
            && doc != saved
        {
            return Err(format!("step {n}: is_dirty() is false, but the document {doc:?} is not the saved one {saved:?}: {}", tail()));
        }
        // undo all and redo all brings the document back (on a copy of
        // the walk: do it for real, then come back)
        if !s.in_transaction() && n % 7 == 0 {
            let now = doc;
            let dirty = s.is_dirty();
            let (mut undone, mut redone) = (0, 0);
            while s.undo(&mut doc) {
                undone += 1;
            }
            while s.redo(&mut doc) {
                redone += 1;
            }
            // the redo steps that were there before come too: undo back to where we were
            for _ in 0..redone - undone {
                s.undo(&mut doc);
            }
            if doc != now {
                return Err(format!("step {n}: undo all and redo all gives {doc:?}, it was {now:?}: {}", tail()));
            }
            if s.is_dirty() != dirty {
                return Err(format!("step {n}: is_dirty() was {dirty} and is {} after undo all and redo all: {}", s.is_dirty(), tail()));
            }
        }
    }
    Ok(())
}

#[test]
fn fuzz_undo_stack() {
    let failed: Vec<String> = (1..300).filter_map(|seed| fuzz(seed, 400, false).err().map(|e| format!("seed {seed}: {e}"))).collect();
    assert!(failed.is_empty(), "{} seeds fail:\n{}", failed.len(), failed[..failed.len().min(5)].join("\n"));
}

/// The fuzzer with redo during transactions: it finds the bug above.
#[test]
#[ignore = "bug: redo while a transaction is open applies an old step over the new change"]
fn fuzz_undo_stack_with_redo_in_transactions() {
    let failed: Vec<String> = (1..300).filter_map(|seed| fuzz(seed, 400, true).err().map(|e| format!("seed {seed}: {e}"))).collect();
    assert!(failed.is_empty(), "{} seeds fail:\n{}", failed.len(), failed[..failed.len().min(3)].join("\n"));
}
