//! The undo stack from C: steps with a callback, merging, groups, the clean
//! state, labels, freeing the data of dropped steps, and failing callbacks.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

/// The "document" and what the callbacks did.
#[derive(Default)]
struct Doc {
    value: i32,
    freed: u32,
    calls: Vec<String>,
}

/// One step: add `delta` to the document's value.
struct Add {
    doc: *mut Doc,
    delta: i32,
}

unsafe extern "C" fn add(user: *mut c_void, redo: RfBool32) -> RfResult {
    let a = unsafe { &*(user as *mut Add) };
    let doc = unsafe { &mut *a.doc };
    doc.value += if redo != 0 { a.delta } else { -a.delta };
    doc.calls.push(format!("{}{}", if redo != 0 { "+" } else { "-" }, a.delta));
    if a.delta == 13 { -1 } else { RF_SUCCESS }
}

unsafe extern "C" fn free_add(user: *mut c_void) {
    let a = unsafe { Box::from_raw(user as *mut Add) };
    unsafe { (*a.doc).freed += 1 };
}

unsafe fn push(ctx: RfContext, doc: &mut Doc, label: &str, merge: u64, delta: i32) -> RfResult {
    let data = Box::into_raw(Box::new(Add { doc, delta })) as *mut c_void;
    unsafe { rfUndoPush(ctx, label.as_ptr() as *const c_char, label.len(), merge, Some(add), data, Some(free_add), 1) }
}

unsafe fn state(ctx: RfContext) -> (bool, bool, bool, String, String) {
    let mut s: RfUndoState = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfUndoGetState(ctx, &mut s) }, RF_SUCCESS);
    let text = |p: *const c_char, n: usize| if p.is_null() { String::new() } else { String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned() };
    (s.canUndo != 0, s.canRedo != 0, s.clean != 0, text(s.undoLabel, s.undoLabelLength), text(s.redoLabel, s.redoLabelLength))
}

#[test]
fn an_undo_stack_from_c() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let mut doc = Doc::default();
        assert_eq!(state(ctx), (false, false, true, String::new(), String::new()));
        assert_eq!(rfUndo(ctx), RF_EMPTY);

        // two steps; a drag of three moves with one merge key is one step
        assert_eq!(push(ctx, &mut doc, "Add", 0, 1), RF_SUCCESS);
        for _ in 0..3 {
            assert_eq!(push(ctx, &mut doc, "Move", 7, 10), RF_SUCCESS);
        }
        assert_eq!(rfUndoSeal(ctx), RF_SUCCESS);
        assert_eq!(doc.value, 31);
        assert_eq!(state(ctx), (true, false, false, "Move".into(), String::new()));
        assert_eq!(rfUndo(ctx), RF_SUCCESS);
        assert_eq!(doc.value, 1, "the merged step is undone at once");
        assert_eq!(state(ctx), (true, true, false, "Add".into(), "Move".into()));
        assert_eq!(rfRedo(ctx), RF_SUCCESS);
        assert_eq!(doc.value, 31);
        assert_eq!(rfRedo(ctx), RF_EMPTY);

        // clean after a save, and again when undo and redo come back to it
        assert_eq!(rfUndoSetClean(ctx), RF_SUCCESS);
        assert!(state(ctx).2);
        assert_eq!(rfUndo(ctx), RF_SUCCESS);
        assert!(!state(ctx).2);
        assert_eq!(rfRedo(ctx), RF_SUCCESS);
        assert!(state(ctx).2);

        // a new step after undo drops the redo step and frees its data
        assert_eq!(rfUndo(ctx), RF_SUCCESS);
        assert_eq!(doc.freed, 0);
        assert_eq!(push(ctx, &mut doc, "Add", 0, 100), RF_SUCCESS);
        assert_eq!(doc.freed, 3, "the three parts of the merged move");
        assert_eq!(doc.value, 101);

        // a group is one step; a cancelled group is taken back
        assert_eq!(rfUndoBeginGroup(ctx, "Both".as_ptr() as *const c_char, 4), RF_SUCCESS);
        assert_eq!(push(ctx, &mut doc, "a", 0, 2), RF_SUCCESS);
        assert_eq!(push(ctx, &mut doc, "b", 0, 3), RF_SUCCESS);
        assert_eq!(rfUndoEndGroup(ctx, 0), RF_SUCCESS);
        assert_eq!(state(ctx).3, "Both");
        assert_eq!(rfUndoBeginGroup(ctx, "Nope".as_ptr() as *const c_char, 4), RF_SUCCESS);
        assert_eq!(push(ctx, &mut doc, "c", 0, 1000), RF_SUCCESS);
        assert_eq!(rfUndoEndGroup(ctx, 1), RF_SUCCESS);
        assert_eq!(doc.value, 106);
        assert_eq!(rfUndoEndGroup(ctx, 0), RF_EMPTY);
        doc.calls.clear();
        assert_eq!(rfUndo(ctx), RF_SUCCESS);
        assert_eq!(doc.calls, ["-3", "-2"], "undo goes backwards");
        assert_eq!(doc.value, 101);

        // a failing callback is an error diagnostic, not a crash
        assert_eq!(push(ctx, &mut doc, "Bad", 0, 13), RF_SUCCESS);
        let mut d: RfDiagnostic = std::mem::zeroed();
        assert_eq!(rfNextDiagnostic(ctx, &mut d), RF_SUCCESS);
        assert_eq!(d.severity, RF_SEVERITY_ERROR);
        let msg = String::from_utf8_lossy(std::slice::from_raw_parts(d.message.cast::<u8>(), d.messageLength)).into_owned();
        assert!(msg.contains("'Bad'"), "{msg}");
        assert_eq!(rfUndo(ctx), RF_SUCCESS);
        assert_eq!(rfNextDiagnostic(ctx, &mut d), RF_SUCCESS);

        // a step whose change happened already is not applied again
        let data = Box::into_raw(Box::new(Add { doc: &mut doc, delta: 5 })) as *mut c_void;
        assert_eq!(rfUndoPush(ctx, "Typed".as_ptr() as *const c_char, 5, 0, Some(add), data, Some(free_add), 0), RF_SUCCESS);
        assert_eq!(doc.value, 101);
        assert_eq!(rfUndoPush(ctx, "x".as_ptr() as *const c_char, 1, 0, None, std::ptr::null_mut(), None, 1), RF_ERROR_INVALID_ARGUMENT);

        assert_eq!(rfUndoClear(ctx), RF_SUCCESS);
        assert_eq!(state(ctx), (false, false, true, String::new(), String::new()));
        let freed = doc.freed;
        assert_eq!(push(ctx, &mut doc, "Last", 0, 1), RF_SUCCESS);
        rfDestroyContext(ctx);
        assert_eq!(doc.freed, freed + 1, "the context frees what is left");
    }
}
