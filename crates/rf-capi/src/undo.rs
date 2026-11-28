//! An undo stack per context from C: `rf_app_kit::undo::UndoStack` with
//! commands whose apply and revert are a C callback.
//!
//! The stack knows nothing about the app's data. A step is one or more
//! (callback, data) pairs: steps with the same merge key that merge keep
//! all their pairs, so redo calls them in order and undo in reverse. No
//! merge callback is needed. Each pair's data is freed (`RfUndoFreeFn`)
//! once, when the step is dropped.
//!
//! Undo steps do not belong to owners (rfCreateOwner): a plugin that pushes
//! steps should clear them itself when it goes away, if its data dies with it.

use crate::generated::*;
use crate::{CContext, ctx_ref, fail, guard, str_arg};
use rf_app_kit::undo::{Command, Context, UndoStack};
use std::any::Any;
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void};

/// The context the commands run in: the C context (for diagnostics).
pub(crate) struct CUndo;

impl Context for CUndo {
    type Of<'a> = &'a CContext;
}

/// One callback with its data.
struct Part {
    callback: unsafe extern "C" fn(*mut c_void, RfBool32) -> RfResult,
    data: *mut c_void,
    free: RfUndoFreeFn,
}

impl Part {
    fn call(&self, c: &CContext, redo: bool, label: &str) {
        let r = unsafe { (self.callback)(self.data, redo as RfBool32) };
        if r < 0 {
            let what = if redo { "redo" } else { "undo" };
            crate::owner::plugins(c).report(RF_SEVERITY_ERROR, 0, 0, 0, format!("{what} of '{label}' failed: the callback returned {r}"));
        }
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        if let Some(free) = self.free {
            unsafe { free(self.data) };
        }
    }
}

/// A step from C.
struct CCommand {
    label: String,
    merge_key: u64,
    /// In a cell, so a merge can move the parts out of the borrowed next step.
    parts: RefCell<Vec<Part>>,
}

impl Command<CUndo> for CCommand {
    fn apply(&mut self, c: &mut &CContext) {
        for p in self.parts.get_mut().iter() {
            p.call(c, true, &self.label);
        }
    }
    fn revert(&mut self, c: &mut &CContext) {
        for p in self.parts.get_mut().iter().rev() {
            p.call(c, false, &self.label);
        }
    }
    fn label(&self) -> &str {
        &self.label
    }
    fn merge_key(&self) -> Option<u64> {
        (self.merge_key != 0).then_some(self.merge_key)
    }
    fn merge(&mut self, next: &dyn Any) -> bool {
        // the stack drops `next` after a merge: its parts move here
        match next.downcast_ref::<CCommand>() {
            Some(n) => {
                self.parts.get_mut().append(&mut n.parts.borrow_mut());
                true
            }
            None => false,
        }
    }
    fn size(&self) -> usize {
        std::mem::size_of::<Self>() + self.label.len() + self.parts.borrow().len() * std::mem::size_of::<Part>()
    }
}

/// The undo stack of a context, and the labels last handed out.
#[derive(Default)]
pub(crate) struct Undo {
    stack: UndoStack<CUndo>,
    labels: (String, String),
    /// A callback of the stack runs: the rfUndo functions are refused.
    running: Cell<bool>,
}

/// The stack of a context, for an owner-thread call that is not inside a
/// callback of the stack. Err: the result to return.
unsafe fn undo<'a>(context: RfContext) -> Result<(&'a CContext, &'a mut Undo), RfResult> {
    let c = unsafe { ctx_ref(context) }.ok_or(RF_ERROR_INVALID_HANDLE)?;
    if !c.is_owner() {
        return Err(RF_ERROR_WRONG_THREAD);
    }
    let u = unsafe { &mut *c.undo.get() };
    if u.running.get() {
        return Err(fail(RF_ERROR_BUSY, "an undo callback may not call the rfUndo functions"));
    }
    Ok((c, u))
}

impl Undo {
    /// A callback of the stack runs now: the context is in use.
    pub(crate) fn is_running(&self) -> bool {
        self.running.get()
    }
}

/// Run `f` (which may call the app's callbacks) with the stack marked
/// running. The mark is taken off on every way out, also a panic.
fn run<R>(c: &CContext, u: &mut Undo, f: impl FnOnce(&mut UndoStack<CUndo>, &mut &CContext) -> R) -> R {
    struct Running<'a>(&'a Cell<bool>);
    impl Drop for Running<'_> {
        fn drop(&mut self) {
            self.0.set(false);
        }
    }
    u.running.set(true);
    let _running = Running(&u.running);
    let mut cx = c;
    f(&mut u.stack, &mut cx)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndoPush(
    context: RfContext,
    label: *const c_char,
    labelLength: usize,
    mergeKey: u64,
    callback: RfUndoFn,
    userData: *mut c_void,
    freeData: RfUndoFreeFn,
    applyNow: RfBool32,
) -> RfResult {
    guard(|| {
        let (c, u) = match unsafe { undo(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(label), Some(callback)) = (unsafe { str_arg(label, labelLength) }, callback) else { return RF_ERROR_INVALID_ARGUMENT };
        let cmd = CCommand { label: label.to_string(), merge_key: mergeKey, parts: RefCell::new(vec![Part { callback, data: userData, free: freeData }]) };
        run(c, u, |stack, cx| if applyNow != 0 { stack.push(cx, cmd) } else { stack.record(cmd) });
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndo(context: RfContext) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((c, u)) => {
            if run(c, u, |stack, cx| stack.undo(cx)) { RF_SUCCESS } else { RF_EMPTY }
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRedo(context: RfContext) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((c, u)) => {
            if run(c, u, |stack, cx| stack.redo(cx)) { RF_SUCCESS } else { RF_EMPTY }
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndoSeal(context: RfContext) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((_, u)) => {
            u.stack.seal();
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndoBeginGroup(context: RfContext, label: *const c_char, labelLength: usize) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((_, u)) => {
            let Some(label) = (unsafe { str_arg(label, labelLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
            u.stack.begin(label);
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndoEndGroup(context: RfContext, cancel: RfBool32) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((c, u)) => {
            if !u.stack.in_transaction() {
                return RF_EMPTY;
            }
            if cancel != 0 {
                run(c, u, |stack, cx| stack.cancel(cx));
            } else {
                // the free callbacks of dropped redo steps run here: app code too
                run(c, u, |stack, _| stack.commit());
            }
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndoSetClean(context: RfContext) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((_, u)) => {
            u.stack.mark_clean();
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndoClear(context: RfContext) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((c, u)) => {
            // the free callbacks run here: they are app code too
            run(c, u, |stack, _| stack.clear());
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUndoGetState(context: RfContext, pState: *mut RfUndoState) -> RfResult {
    guard(|| match unsafe { undo(context) } {
        Ok((_, u)) => {
            let Some(out) = (unsafe { pState.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
            let s = &u.stack;
            let (can_undo, can_redo) = (s.undo_label().is_some(), s.redo_label().is_some());
            u.labels = (s.undo_label().unwrap_or("").to_string(), s.redo_label().unwrap_or("").to_string());
            let text = |t: &String, there: bool| if there { (t.as_ptr() as *const c_char, t.len()) } else { (std::ptr::null(), 0) };
            let ((ul, ull), (rl, rll)) = (text(&u.labels.0, can_undo), text(&u.labels.1, can_redo));
            *out = RfUndoState {
                sType: RF_STRUCTURE_TYPE_UNDO_STATE,
                pNext: std::ptr::null(),
                canUndo: u.stack.can_undo() as RfBool32,
                canRedo: u.stack.can_redo() as RfBool32,
                clean: !u.stack.is_dirty() as RfBool32,
                undoLabel: ul,
                undoLabelLength: ull,
                redoLabel: rl,
                redoLabelLength: rll,
                undoCount: u.stack.undo_count() as u32,
                redoCount: u.stack.redo_count() as u32,
            };
            RF_SUCCESS
        }
        Err(r) => r,
    })
}
