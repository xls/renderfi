//! An undo stack of commands.
//!
//! A [`Command`] is one change the user made: it can apply and revert
//! itself and has a label for the Edit menu ("Move Cube"). The
//! [`UndoStack`] keeps the commands that were done and the ones that were
//! undone.
//!
//! - **Merging**: commands with the same [`Command::merge_key`] that come
//!   within [`UndoStack::set_merge_window`] of each other become one step
//!   (a drag that sends a hundred changes undoes in one go). A step stops
//!   taking more after [`UndoStack::seal`] (call it when the drag ends).
//! - **Transactions**: [`UndoStack::begin`] ... [`UndoStack::commit`]
//!   groups commands into one step; [`UndoStack::cancel`] reverts them.
//! - **Limits**: [`Limit`] keeps a number of steps or bytes; the oldest go.
//! - **Clean state**: [`UndoStack::mark_clean`] when the document is saved;
//!   [`UndoStack::is_dirty`] says whether there are unsaved changes, also
//!   after undoing back to the saved state.
//!
//! The context is what commands change: your document, a `Ui`, or both.
//! The stack never looks inside it. [`Context`] names its type: for a
//! document you own, use `UndoStack<Owned<Doc>>` and commands get a
//! `&mut Doc`. When the parts live in different variables, a context can
//! be a struct of borrows made for each call (see [`Context`]).

use std::any::Any;
use std::marker::PhantomData;
// (renderfi's clock: `std::time::Instant::now()` panics in a browser)
use renderfi::time::Instant;
use std::time::Duration;

/// Names the type that commands change, given to them for each call as
/// `&mut C::Of<'_>`. It may borrow:
///
/// ```
/// # use rf_app_kit::undo::Context;
/// struct Scene { names: Vec<String> }
/// struct Selection { items: Vec<usize> }
/// /// The parts an editor's commands change, borrowed for one call.
/// struct Parts<'a> { scene: &'a mut Scene, selection: &'a mut Selection }
/// struct Editor;
/// impl Context for Editor {
///     type Of<'a> = Parts<'a>;
/// }
/// // stack.undo(&mut Parts { scene: &mut scene, selection: &mut selection });
/// ```
pub trait Context: 'static {
    type Of<'a>;
}

/// The context for a value you own: commands of `UndoStack<Owned<Doc>>`
/// get a `&mut Doc`.
pub struct Owned<T>(PhantomData<fn() -> T>);

impl<T: 'static> Context for Owned<T> {
    type Of<'a> = T;
}

/// One change that can be undone.
///
/// `Command<C>: Any`, so [`Command::merge`] can look at the concrete type
/// of the next command with `next.downcast_ref::<Self>()`.
pub trait Command<C: Context>: Any {
    /// Make the change (again, for redo).
    fn apply(&mut self, cx: &mut C::Of<'_>);
    /// Take the change back.
    fn revert(&mut self, cx: &mut C::Of<'_>);
    /// What the menu shows after "Undo": "Move Cube". It can be a language
    /// key instead (`undo.move`): a menu shows its translation when the
    /// active language has the key, with [`Command::label_args`] filled in.
    fn label(&self) -> &str;
    /// Placeholder values for a label that is a language key, like
    /// `text-args`: "name=Cube".
    fn label_args(&self) -> &str {
        ""
    }
    /// Commands with the same key may merge into one step (see
    /// [`Command::merge`]). None: never merge.
    fn merge_key(&self) -> Option<u64> {
        None
    }
    /// Take in `next`, a later command with the same merge key: keep your
    /// start state, take its end state, and return true. Return false to
    /// keep them as two steps.
    fn merge(&mut self, next: &dyn Any) -> bool {
        let _ = next;
        false
    }
    /// True if the command changes nothing (a drag that came back to where
    /// it started). The stack drops such steps.
    fn is_noop(&self) -> bool {
        false
    }
    /// About how many bytes the command keeps, for [`Limit::bytes`].
    fn size(&self) -> usize {
        std::mem::size_of_val(self)
    }
}

/// How much history to keep. The oldest steps go first; steps that can be
/// redone count too and go after them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limit {
    /// The most steps kept (done and undone together).
    pub steps: usize,
    /// About the most bytes kept, by [`Command::size`].
    pub bytes: usize,
}

impl Default for Limit {
    /// 1000 steps, 64 MiB.
    fn default() -> Limit {
        Limit { steps: 1000, bytes: 64 << 20 }
    }
}

/// Commands that are done and undone as one step: a transaction.
pub struct Group<C: Context> {
    pub label: String,
    pub commands: Vec<Box<dyn Command<C>>>,
}

impl<C: Context> Command<C> for Group<C> {
    fn apply(&mut self, cx: &mut C::Of<'_>) {
        for c in &mut self.commands {
            c.apply(cx);
        }
    }
    fn revert(&mut self, cx: &mut C::Of<'_>) {
        for c in self.commands.iter_mut().rev() {
            c.revert(cx);
        }
    }
    fn label(&self) -> &str {
        &self.label
    }
    fn is_noop(&self) -> bool {
        self.commands.iter().all(|c| c.is_noop())
    }
    fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.label.len() + self.commands.iter().map(|c| c.size()).sum::<usize>()
    }
}

struct Step<C: Context> {
    cmd: Box<dyn Command<C>>,
    /// When it last took a command (merging is measured from here).
    at: Instant,
    /// No more merging into it.
    sealed: bool,
}

/// Done and undone commands. See the [module docs](self).
pub struct UndoStack<C: Context> {
    done: Vec<Step<C>>,
    /// The next one to redo is last.
    undone: Vec<Step<C>>,
    /// Transactions being built, the innermost last.
    open: Vec<Group<C>>,
    limit: Limit,
    merge_window: Duration,
    /// `done.len()` when the document was saved; None when that state is
    /// gone (dropped by a limit, or replaced by a new change after undo).
    clean: Option<usize>,
    version: u64,
}

impl<C: Context> Default for UndoStack<C> {
    fn default() -> Self {
        UndoStack::new()
    }
}

impl<C: Context> UndoStack<C> {
    /// An empty stack: [`Limit::default`], a merge window of one second,
    /// and clean (nothing to save).
    pub fn new() -> UndoStack<C> {
        UndoStack { done: Vec::new(), undone: Vec::new(), open: Vec::new(), limit: Limit::default(), merge_window: Duration::from_secs(1), clean: Some(0), version: 0 }
    }

    pub fn set_limit(&mut self, limit: Limit) {
        self.limit = limit;
        self.trim();
    }

    pub fn limit(&self) -> Limit {
        self.limit
    }

    /// Commands with the same merge key merge when the gap between them is
    /// at most this long. Zero turns merging off.
    pub fn set_merge_window(&mut self, window: Duration) {
        self.merge_window = window;
    }

    // ---- adding ---------------------------------------------------------------

    /// Apply a command and keep it.
    pub fn push(&mut self, cx: &mut C::Of<'_>, cmd: impl Command<C>) {
        self.push_boxed(cx, Box::new(cmd));
    }

    /// Like [`UndoStack::push`] for a boxed command.
    pub fn push_boxed(&mut self, cx: &mut C::Of<'_>, mut cmd: Box<dyn Command<C>>) {
        cmd.apply(cx);
        self.record_at(cmd, Instant::now());
    }

    /// Keep a command whose change already happened (a widget changed its
    /// value itself). It is not applied again.
    pub fn record(&mut self, cmd: impl Command<C>) {
        self.record_at(Box::new(cmd), Instant::now());
    }

    /// Like [`UndoStack::record`] with the time it happened (for tests and
    /// replays: merging is measured with this time).
    pub fn record_at(&mut self, cmd: Box<dyn Command<C>>, at: Instant) {
        if let Some(group) = self.open.last_mut() {
            if !merge_into(group.commands.last_mut(), &*cmd) {
                group.commands.push(cmd);
            }
            return;
        }
        // a new change: what was undone cannot be redone any more
        self.undone.clear();
        if self.clean.is_some_and(|c| c > self.done.len()) {
            self.clean = None;
        }
        self.version += 1;
        let window = self.merge_window;
        let len = self.done.len();
        if let Some(last) = self.done.last_mut()
            && !last.sealed
            && at.saturating_duration_since(last.at) <= window
            && !window.is_zero()
            && merge_into(Some(&mut last.cmd), &*cmd)
        {
            last.at = at;
            let noop = last.cmd.is_noop();
            // the saved state was the one before the merge: it is gone
            if self.clean == Some(len) {
                self.clean = None;
            }
            if noop {
                self.done.pop();
            }
            return;
        }
        if cmd.is_noop() {
            return;
        }
        self.done.push(Step { cmd, at, sealed: false });
        self.trim();
    }

    /// The newest step takes no more merges (a drag ended, a field lost
    /// the focus).
    pub fn seal(&mut self) {
        if let Some(last) = self.done.last_mut() {
            last.sealed = true;
        }
    }

    // ---- transactions -----------------------------------------------------------

    /// Start a transaction: the commands until [`UndoStack::commit`] are one
    /// step with this label. Transactions can nest; only the outermost one
    /// makes a step.
    pub fn begin(&mut self, label: impl Into<String>) {
        self.open.push(Group { label: label.into(), commands: Vec::new() });
    }

    /// End the innermost transaction. An empty one leaves nothing.
    pub fn commit(&mut self) {
        let Some(group) = self.open.pop() else { return };
        if group.commands.is_empty() {
            return;
        }
        // a group has no merge key; the step after it does not merge into it either
        self.record_at(Box::new(group), Instant::now());
        if self.open.is_empty() {
            self.seal();
        }
    }

    /// End the innermost transaction and revert its commands.
    pub fn cancel(&mut self, cx: &mut C::Of<'_>) {
        if let Some(mut group) = self.open.pop() {
            group.revert(cx);
        }
    }

    /// True while a transaction is open.
    pub fn in_transaction(&self) -> bool {
        !self.open.is_empty()
    }

    // ---- undo and redo ------------------------------------------------------------

    /// Revert the newest step. Open transactions are committed first.
    /// Returns false when there is nothing to undo.
    pub fn undo(&mut self, cx: &mut C::Of<'_>) -> bool {
        while self.in_transaction() {
            self.commit();
        }
        let Some(mut step) = self.done.pop() else { return false };
        step.cmd.revert(cx);
        step.sealed = true;
        self.undone.push(step);
        self.version += 1;
        true
    }

    /// Apply the step undone last. Returns false when there is nothing to redo.
    pub fn redo(&mut self, cx: &mut C::Of<'_>) -> bool {
        let Some(mut step) = self.undone.pop() else { return false };
        step.cmd.apply(cx);
        self.done.push(step);
        self.version += 1;
        true
    }

    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// The label of the step [`UndoStack::undo`] would revert.
    pub fn undo_label(&self) -> Option<&str> {
        self.done.last().map(|s| s.cmd.label())
    }

    /// The label of the step [`UndoStack::redo`] would apply.
    pub fn redo_label(&self) -> Option<&str> {
        self.undone.last().map(|s| s.cmd.label())
    }

    /// The step [`UndoStack::undo`] would revert.
    pub fn undo_command(&self) -> Option<&dyn Command<C>> {
        self.done.last().map(|s| &*s.cmd)
    }

    /// The step [`UndoStack::redo`] would apply.
    pub fn redo_command(&self) -> Option<&dyn Command<C>> {
        self.undone.last().map(|s| &*s.cmd)
    }

    /// Labels of the done steps, oldest first (for a history panel).
    pub fn done_labels(&self) -> impl Iterator<Item = &str> {
        self.done.iter().map(|s| s.cmd.label())
    }

    /// Labels of the undone steps, the next to redo first.
    pub fn undone_labels(&self) -> impl Iterator<Item = &str> {
        self.undone.iter().rev().map(|s| s.cmd.label())
    }

    /// Steps that can be undone.
    pub fn undo_count(&self) -> usize {
        self.done.len()
    }

    /// Steps that can be redone.
    pub fn redo_count(&self) -> usize {
        self.undone.len()
    }

    // ---- saved state ---------------------------------------------------------------

    /// The document was saved: this state is clean.
    pub fn mark_clean(&mut self) {
        self.clean = Some(self.done.len());
        self.seal();
        self.version += 1;
    }

    /// True if the state differs from the last [`UndoStack::mark_clean`]
    /// ("unsaved changes"). Undoing back to the saved state makes it clean
    /// again.
    pub fn is_dirty(&self) -> bool {
        self.clean != Some(self.done.len())
    }

    /// Forget all steps. The current state counts as clean.
    pub fn clear(&mut self) {
        self.done.clear();
        self.undone.clear();
        self.open.clear();
        self.clean = Some(0);
        self.version += 1;
    }

    /// Grows by one with every change of the stack, so an Edit menu needs
    /// an update only when it changed.
    pub fn version(&self) -> u64 {
        self.version
    }

    /// About how many bytes the steps keep.
    pub fn bytes(&self) -> usize {
        self.done.iter().chain(&self.undone).map(|s| s.cmd.size()).sum()
    }

    /// Drop the oldest steps (then the farthest redo steps) until the limit holds.
    fn trim(&mut self) {
        let mut bytes = self.bytes();
        while self.done.len() + self.undone.len() > self.limit.steps.max(1) || (bytes > self.limit.bytes && self.done.len() + self.undone.len() > 1) {
            let gone = if !self.done.is_empty() {
                self.clean = self.clean.and_then(|c| c.checked_sub(1));
                self.done.remove(0)
            } else {
                self.undone.remove(0)
            };
            bytes -= gone.cmd.size();
        }
    }
}

/// Merge `next` into `last` if they have the same key and `last` agrees.
fn merge_into<C: Context>(last: Option<&mut Box<dyn Command<C>>>, next: &dyn Command<C>) -> bool {
    let Some(last) = last else { return false };
    match (last.merge_key(), next.merge_key()) {
        (Some(a), Some(b)) if a == b => last.merge(next as &dyn Any),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test document: named numbers.
    #[derive(Default)]
    struct Doc {
        values: std::collections::HashMap<&'static str, i32>,
    }

    /// Set one number.
    struct Set {
        key: &'static str,
        before: i32,
        after: i32,
        label: String,
    }

    impl Set {
        fn new(doc: &Doc, key: &'static str, after: i32) -> Set {
            Set { key, before: doc.values.get(key).copied().unwrap_or(0), after, label: format!("Set {key}") }
        }
    }

    impl Command<Owned<Doc>> for Set {
        fn apply(&mut self, d: &mut Doc) {
            d.values.insert(self.key, self.after);
        }
        fn revert(&mut self, d: &mut Doc) {
            d.values.insert(self.key, self.before);
        }
        fn label(&self) -> &str {
            &self.label
        }
        fn merge_key(&self) -> Option<u64> {
            Some(self.key.len() as u64 * 31 + self.key.as_bytes()[0] as u64)
        }
        fn merge(&mut self, next: &dyn Any) -> bool {
            match next.downcast_ref::<Set>() {
                Some(n) if n.key == self.key => {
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

    /// Push (apply and keep) a change now.
    fn p(stack: &mut UndoStack<Owned<Doc>>, doc: &mut Doc, key: &'static str, v: i32) {
        let c = Set::new(doc, key, v);
        stack.push(doc, c);
    }

    /// Apply and record a change made at `at`.
    fn set(stack: &mut UndoStack<Owned<Doc>>, doc: &mut Doc, key: &'static str, v: i32, at: Instant) {
        let mut c = Set::new(doc, key, v);
        c.apply(doc);
        stack.record_at(Box::new(c), at);
    }

    #[test]
    fn undo_redo_and_labels() {
        let (mut s, mut d) = (UndoStack::<Owned<Doc>>::new(), Doc::default());
        assert!(!s.can_undo() && !s.undo(&mut d) && !s.redo(&mut d));
        p(&mut s, &mut d, "x", 1);
        s.seal();
        p(&mut s, &mut d, "y", 2);
        assert_eq!(s.undo_label(), Some("Set y"));
        assert!(s.undo(&mut d));
        assert_eq!(d.values["y"], 0);
        assert_eq!((s.undo_label(), s.redo_label()), (Some("Set x"), Some("Set y")));
        assert!(s.redo(&mut d));
        assert_eq!(d.values["y"], 2);
        // a new change after undo drops the redo steps
        s.undo(&mut d);
        p(&mut s, &mut d, "z", 3);
        assert!(!s.can_redo());
        assert_eq!(s.done_labels().collect::<Vec<_>>(), ["Set x", "Set z"]);
    }

    #[test]
    fn merging_in_a_time_window() {
        let (mut s, mut d) = (UndoStack::<Owned<Doc>>::new(), Doc::default());
        let t0 = Instant::now();
        let ms = |n| t0 + Duration::from_millis(n);
        // a drag: many changes of x, each soon after the last
        for (i, v) in [1, 2, 3, 4].into_iter().enumerate() {
            set(&mut s, &mut d, "x", v, ms(i as u64 * 400));
        }
        assert_eq!(s.undo_count(), 1);
        // another key does not merge, nor does x after a long pause
        set(&mut s, &mut d, "y", 9, ms(1300));
        set(&mut s, &mut d, "x", 5, ms(1400));
        set(&mut s, &mut d, "x", 6, ms(5000));
        assert_eq!(s.undo_count(), 4);
        s.undo(&mut d);
        assert_eq!(d.values["x"], 5);
        s.undo(&mut d);
        s.undo(&mut d);
        s.undo(&mut d);
        assert_eq!(d.values["x"], 0, "the merged drag undoes in one step");
        // seal stops merging
        set(&mut s, &mut d, "x", 1, ms(6000));
        s.seal();
        set(&mut s, &mut d, "x", 2, ms(6001));
        assert_eq!(s.undo_count(), 2);
        // a merge that comes back to the start is dropped
        set(&mut s, &mut d, "y", 7, ms(7000));
        set(&mut s, &mut d, "y", 0, ms(7001));
        assert_eq!(s.undo_count(), 2);
    }

    #[test]
    fn transactions() {
        let (mut s, mut d) = (UndoStack::<Owned<Doc>>::new(), Doc::default());
        s.begin("Move Cube");
        p(&mut s, &mut d, "x", 1);
        p(&mut s, &mut d, "y", 2);
        s.begin("inner");
        p(&mut s, &mut d, "z", 3);
        s.commit();
        assert!(s.in_transaction() && !s.can_undo());
        s.commit();
        assert_eq!(s.undo_count(), 1);
        assert_eq!(s.undo_label(), Some("Move Cube"));
        s.undo(&mut d);
        assert_eq!((d.values["x"], d.values["y"], d.values["z"]), (0, 0, 0));
        s.redo(&mut d);
        assert_eq!((d.values["x"], d.values["y"], d.values["z"]), (1, 2, 3));
        // cancel reverts; an empty transaction leaves nothing
        s.begin("Scale");
        p(&mut s, &mut d, "x", 10);
        s.cancel(&mut d);
        assert_eq!(d.values["x"], 1);
        s.begin("Nothing");
        s.commit();
        assert_eq!(s.undo_count(), 1);
        // a step after a transaction does not merge into it
        p(&mut s, &mut d, "x", 4);
        assert_eq!(s.undo_count(), 2);
    }

    #[test]
    fn limits() {
        let (mut s, mut d) = (UndoStack::<Owned<Doc>>::new(), Doc::default());
        s.set_merge_window(Duration::ZERO);
        s.set_limit(Limit { steps: 3, bytes: usize::MAX });
        for v in 1..=5 {
            p(&mut s, &mut d, "x", v);
        }
        assert_eq!(s.undo_count(), 3);
        while s.undo(&mut d) {}
        assert_eq!(d.values["x"], 2, "the two oldest steps are gone");
        // by memory: each Set is about size_of::<Set>()
        let one = std::mem::size_of::<Set>();
        s.clear();
        s.set_limit(Limit { steps: 100, bytes: one * 2 });
        for v in 1..=5 {
            p(&mut s, &mut d, "x", v);
        }
        assert_eq!(s.undo_count(), 2);
        assert!(s.bytes() <= one * 2);
    }

    #[test]
    fn clean_and_dirty() {
        let (mut s, mut d) = (UndoStack::<Owned<Doc>>::new(), Doc::default());
        s.set_merge_window(Duration::ZERO);
        assert!(!s.is_dirty());
        p(&mut s, &mut d, "x", 1);
        assert!(s.is_dirty());
        s.mark_clean();
        assert!(!s.is_dirty());
        p(&mut s, &mut d, "x", 2);
        assert!(s.is_dirty());
        s.undo(&mut d);
        assert!(!s.is_dirty(), "back at the saved state");
        s.undo(&mut d);
        assert!(s.is_dirty());
        s.redo(&mut d);
        assert!(!s.is_dirty());
        // undo past the save, then change: the saved state is gone
        s.undo(&mut d);
        p(&mut s, &mut d, "y", 1);
        assert!(s.is_dirty());
        s.undo(&mut d);
        assert!(s.is_dirty());
        // merging into the saved step makes it dirty too
        s.clear();
        s.set_merge_window(Duration::from_secs(1));
        let t = Instant::now();
        set(&mut s, &mut d, "x", 7, t);
        s.mark_clean();
        let v = s.version();
        set(&mut s, &mut d, "z", 1, t);
        assert!(s.is_dirty() && s.version() > v);
        // the limit drops the saved state
        s.clear();
        s.set_merge_window(Duration::ZERO);
        s.set_limit(Limit { steps: 2, bytes: usize::MAX });
        p(&mut s, &mut d, "x", 1);
        s.mark_clean();
        p(&mut s, &mut d, "x", 2);
        p(&mut s, &mut d, "x", 3);
        p(&mut s, &mut d, "x", 4);
        while s.undo(&mut d) {}
        assert!(s.is_dirty());
    }
}
