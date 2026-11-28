//! Node life-cycle for script hosts: one pointer of user data per node,
//! and a callback that tells which nodes were destroyed, in batches.
//!
//! The user data lives here, not in the `Ui`, so the engine's callbacks
//! (native widgets, the destroy callback itself) may read and set it while
//! the `Ui` is in use. It is keyed by the whole generational handle, so a
//! reused slot never meets the data of the node that had it before.
//! Destroyed nodes are collected by the core (`Context::track_destroyed`,
//! on for every C context: a push per destroyed node) and handed over at
//! the end of `rfUpdate`.

use crate::generated::*;
use crate::native::Busy;
use crate::{CContext, ctx_ref, fail, guard};
use renderfi::{NodeId, Ui};
use rf_util::FastMap;
use std::ffi::c_void;

/// What a context keeps for the node life-cycle (owner thread only).
#[derive(Default)]
pub(crate) struct Life {
    user_data: FastMap<u64, usize>,
    callback: RfNodesDestroyedFn,
    callback_data: usize,
}

/// The life-cycle data, for owner-thread code that is not inside a borrow of it.
#[allow(clippy::mut_from_ref)]
fn life(c: &CContext) -> &mut Life {
    unsafe { &mut *c.life.get() }
}

/// Call the destroy callback, marked busy (the engine is in use).
fn call(c: &CContext, nodes: &[RfDestroyedNode]) {
    let Life { callback: Some(f), callback_data, .. } = *life(c) else { return };
    if nodes.is_empty() {
        return;
    }
    let _busy = Busy::enter(&c.busy);
    unsafe { f(callback_data as *mut c_void, nodes.as_ptr(), nodes.len() as u32) };
}

/// The nodes destroyed since the last call, with their user data taken out.
fn take_destroyed(c: &CContext, ui: &mut Ui) -> Vec<RfDestroyedNode> {
    let dead = ui.context_mut().take_destroyed();
    let map = &mut life(c).user_data;
    dead.iter().map(|n| RfDestroyedNode { node: n.0, userData: map.remove(&n.0).unwrap_or(0) as *mut c_void }).collect()
}

/// End of `rfUpdate`: tell the host about the nodes destroyed since the last frame.
pub(crate) fn deliver(c: &CContext, ui: &mut Ui) {
    let nodes = take_destroyed(c, ui);
    call(c, &nodes);
}

/// `rfDestroyContext`: the destroyed nodes, then every node that still has user data.
pub(crate) fn deliver_all(c: &CContext, ui: &mut Ui) {
    let mut nodes = take_destroyed(c, ui);
    nodes.extend(life(c).user_data.drain().map(|(node, data)| RfDestroyedNode { node, userData: data as *mut c_void }));
    call(c, &nodes);
}

/// The context of an owner-thread life-cycle call. Allowed inside engine callbacks.
unsafe fn owner(context: RfContext) -> Result<&'static CContext, RfResult> {
    let c = unsafe { ctx_ref(context) }.ok_or_else(crate::bad_context)?;
    if !c.is_owner() {
        return Err(crate::wrong_thread());
    }
    Ok(c)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetNodesDestroyedCallback(context: RfContext, callback: RfNodesDestroyedFn, userData: *mut c_void) -> RfResult {
    guard(|| {
        let c = match unsafe { owner(context) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        if c.is_busy() {
            return fail(RF_ERROR_BUSY, "rfSetNodesDestroyedCallback: not inside a callback");
        }
        let l = life(c);
        l.callback = callback;
        l.callback_data = userData as usize;
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetNodeUserData(context: RfContext, node: RfNode, userData: *mut c_void) -> RfResult {
    guard(|| {
        let c = match unsafe { owner(context) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        if !c.remote.is_live(NodeId(node)) {
            return RF_ERROR_INVALID_HANDLE;
        }
        set_user_data(c, node, userData);
        RF_SUCCESS
    })
}

/// Keep `userData` for a node (NULL: forget it).
pub(crate) fn set_user_data(c: &CContext, node: RfNode, userData: *mut c_void) {
    let map = &mut life(c).user_data;
    if userData.is_null() {
        map.remove(&node);
    } else {
        map.insert(node, userData as usize);
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetNodeUserData(context: RfContext, node: RfNode, ppUserData: *mut *mut c_void) -> RfResult {
    guard(|| {
        let c = match unsafe { owner(context) } {
            Ok(c) => c,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { ppUserData.as_mut() }) else { return crate::null_arg("ppUserData") };
        if !c.remote.is_live(NodeId(node)) {
            *out = std::ptr::null_mut();
            return RF_ERROR_INVALID_HANDLE;
        }
        *out = life(c).user_data.get(&node).copied().unwrap_or(0) as *mut c_void;
        RF_SUCCESS
    })
}
