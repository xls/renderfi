//! Signals from C: `rfWriteSignals`, `rfGetSignal`, `rfBindProperty` and
//! the watches (`rfCreateWatch`, `rfDestroyWatch`, `rfNextSignalChange`).
//!
//! Everything here is a thin layer on `renderfi::Ui`: the signal table,
//! the flush and the watches are the core's (renderfi/src/signals.rs).
//! Every binding builds its sugar (typed handles, descriptors, property
//! wrappers) on these few functions.

use crate::generated::*;
use crate::{CContext, ctx_ref, fail, guard, owner_ui, str_arg, value_from_c, value_to_c};
use renderfi::{Atom, NodeId, Row, SignalChange, SignalOp, Ui, Value, Watch, WatchId};
use std::ffi::{c_char, c_void};

/// The fields of a C array. Err: a NULL array with a count, or a field
/// that is not UTF-8 or has a value of an unknown type.
unsafe fn fields_from_c(p: *const RfField, count: u32) -> Result<Vec<(String, Value)>, &'static str> {
    if p.is_null() && count > 0 {
        return Err("pFields is NULL but fieldCount is not 0");
    }
    let fields = if count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(p, count as usize) } };
    let mut out = Vec::with_capacity(fields.len());
    for f in fields {
        let name = unsafe { str_arg(f.name, f.nameLength) }.ok_or("the name of a field is not UTF-8")?;
        let value = value_from_c(&f.value).ok_or("the value of a field has an unknown type or a string that is not UTF-8")?;
        out.push((name.to_string(), value));
    }
    Ok(out)
}

/// The rows of a C array.
unsafe fn rows_from_c(p: *const RfRow, count: u32) -> Result<Vec<Row>, &'static str> {
    if p.is_null() && count > 0 {
        return Err("pRows is NULL but rowCount is not 0");
    }
    let rows = if count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(p, count as usize) } };
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        let key = unsafe { str_arg(r.key, r.keyLength) }.ok_or("the key of a row is not UTF-8")?;
        out.push(Row { key: key.to_string(), fields: unsafe { fields_from_c(r.pFields, r.fieldCount) }? });
    }
    Ok(out)
}

/// One C write as the core's writes (a record is one write per field).
unsafe fn write_from_c(w: &RfSignalWrite, out: &mut Vec<SignalOp>) -> Result<(), String> {
    if w.sType != RF_STRUCTURE_TYPE_SIGNAL_WRITE {
        return Err("RfSignalWrite.sType must be RF_STRUCTURE_TYPE_SIGNAL_WRITE".into());
    }
    let path = unsafe { str_arg(w.path, w.pathLength) }.ok_or("RfSignalWrite.path is not UTF-8")?.to_string();
    let value = || value_from_c(&w.value).ok_or("RfSignalWrite.value has an unknown type or a string that is not UTF-8");
    let text = |what: &str| match value()? {
        Value::String(s) => Ok(s.to_string()),
        _ => Err(format!("RfSignalWrite.value must be a string ({what})")),
    };
    match w.op {
        RF_SIGNAL_OP_SET => out.push(SignalOp::Set(path, value()?)),
        RF_SIGNAL_OP_SET_RECORD => {
            for (name, v) in unsafe { fields_from_c(w.pFields, w.fieldCount) }? {
                out.push(SignalOp::Set(format!("{path}.{name}"), v));
            }
        }
        RF_SIGNAL_OP_SET_LIST => out.push(SignalOp::SetList(path, unsafe { rows_from_c(w.pRows, w.rowCount) }?)),
        RF_SIGNAL_OP_SPLICE_LIST => out.push(SignalOp::SpliceList { path, index: w.index as usize, remove: w.removeCount as usize, rows: unsafe { rows_from_c(w.pRows, w.rowCount) }? }),
        RF_SIGNAL_OP_MOVE_ROW => out.push(SignalOp::MoveRow { path, from: w.index as usize, to: w.toIndex as usize }),
        RF_SIGNAL_OP_PATCH_ROW => out.push(SignalOp::PatchRow { path, key: text("the key of the row")?, fields: unsafe { fields_from_c(w.pFields, w.fieldCount) }? }),
        RF_SIGNAL_OP_DEFINE_COMPUTED => out.push(SignalOp::Computed(path, text("the expression")?)),
        other => return Err(format!("RfSignalWrite.op {other} is not an RfSignalOp")),
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWriteSignals(context: RfContext, pWrites: *const RfSignalWrite, writeCount: u32) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if pWrites.is_null() && writeCount > 0 {
            return crate::null_arg("pWrites");
        }
        let writes = if writeCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pWrites, writeCount as usize) } };
        let mut ops = Vec::with_capacity(writes.len());
        for (i, w) in writes.iter().enumerate() {
            if let Err(why) = unsafe { write_from_c(w, &mut ops) } {
                return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfWriteSignals: write {i}: {why}"));
            }
        }
        // another thread, or inside a native widget callback (the UI is in
        // use): the writes wait for the next update, as one step
        if !c.is_owner() || c.is_busy() {
            c.signal_sender.write(ops);
            return RF_QUEUED;
        }
        match unsafe { c.ui() }.write_signals_from(renderfi::WriteSource::CApi, ops) {
            Ok(()) => RF_SUCCESS,
            Err(why) => fail(RF_ERROR_INVALID_ARGUMENT, format!("rfWriteSignals: {why}; nothing was written")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetSignal(context: RfContext, path: *const c_char, pathLength: usize, pValue: *mut RfValue) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(p) = (unsafe { str_arg(path, pathLength) }) else { return crate::bad_text("path") };
        if pValue.is_null() {
            return crate::null_arg("pValue");
        }
        // the number of rows of a list
        if let Some(list) = p.strip_suffix(".length")
            && ui.data(p).is_none()
            && ui.is_list(list)
        {
            unsafe { *pValue = value_to_c(&Value::Int(ui.list_keys(list).len() as i64)) };
            return RF_SUCCESS;
        }
        match ui.data(p) {
            Some(v) => {
                // (the string is the signal's: valid until it changes)
                unsafe { *pValue = value_to_c(v) };
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfBindProperty(context: RfContext, node: RfNode, property: RfAtom, binding: *const c_char, bindingLength: usize) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(text) = (unsafe { str_arg(binding, bindingLength) }) else { return crate::bad_text("binding") };
        let Some(prop) = c.remote.atom_name(Atom(property)) else { return RF_ERROR_UNKNOWN_PROPERTY };
        match ui.bind(NodeId(node), &prop, text) {
            Ok(()) => RF_SUCCESS,
            Err(e) => {
                // (an expression that does not parse left its place as a warning)
                let why = ui.take_binding_error().unwrap_or_else(|| e.to_string());
                fail(crate::err(&e), format!("rfBindProperty: {why}"))
            }
        }
    })
}

/// The user data of a C callback, to keep in a closure the `Ui` owns.
/// The callback runs on the owner thread only.
struct User(*mut c_void);
unsafe impl Send for User {}

/// The C view of a change. Its strings live as long as `change`.
fn change_to_c(change: &SignalChange) -> RfSignalChange {
    RfSignalChange {
        sType: RF_STRUCTURE_TYPE_SIGNAL_CHANGE,
        pNext: std::ptr::null(),
        watch: change.watch.0,
        path: change.path.as_ptr() as *const c_char,
        pathLength: change.path.len(),
        value: value_to_c(&change.value),
        list: change.list as RfBool32,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateWatch(context: RfContext, pInfo: *const RfWatchInfo, callback: RfWatchFn, userData: *mut c_void, pWatch: *mut RfWatch) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pInfo.is_null() || pWatch.is_null() {
            return crate::null_arg("pInfo or pWatch");
        }
        let info = unsafe { &*pInfo };
        if info.sType != RF_STRUCTURE_TYPE_WATCH_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateWatch: RfWatchInfo.sType must be RF_STRUCTURE_TYPE_WATCH_INFO");
        }
        let Some(text) = (unsafe { str_arg(info.text, info.textLength) }) else { return crate::bad_text("RfWatchInfo.text") };
        let what = match info.kind {
            RF_WATCH_KIND_PATH => Watch::path(text),
            RF_WATCH_KIND_PREFIX => Watch::prefix(text),
            RF_WATCH_KIND_EXPRESSION => Watch::expr(text),
            other => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfCreateWatch: RfWatchInfo.kind {other} is not an RfWatchKind")),
        };
        let made = match callback {
            None => ui.watch_queued(what),
            Some(f) => {
                let (user, ctx) = (User(userData), User(context as *mut c_void));
                ui.watch(what, move |ui: &mut Ui, change: &SignalChange| {
                    let (user, ctx) = (&user, &ctx);
                    // SAFETY: the context outlives its Ui, and the watch is the Ui's
                    let c = unsafe { &*(ctx.0 as *const CContext) };
                    // owner functions called from the callback use the Ui that
                    // the update holds, not a second borrow (as script hosts do)
                    let outer = c.ui_now.replace(ui as *mut Ui);
                    let change = change_to_c(change);
                    unsafe { f(user.0, &change) };
                    c.ui_now.set(outer);
                })
            }
        };
        match made {
            Ok(WatchId(id)) => {
                crate::owner::track(c, || crate::owner::Reg::Watch(id));
                unsafe { *pWatch = id };
                RF_SUCCESS
            }
            Err(why) => fail(RF_ERROR_INVALID_ARGUMENT, format!("rfCreateWatch: {why}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyWatch(context: RfContext, watch: RfWatch) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.unwatch(WatchId(watch)) { RF_SUCCESS } else { fail(RF_ERROR_INVALID_HANDLE, "rfDestroyWatch: there is no such watch (it was destroyed, or its owner was)") }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNextSignalChange(context: RfContext, pChange: *mut RfSignalChange) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pChange.is_null() {
            return crate::null_arg("pChange");
        }
        let kept = unsafe { &mut *c.signal_change.get() };
        *kept = ui.next_signal_change();
        match kept {
            Some(change) => {
                unsafe { *pChange = change_to_c(change) };
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}
