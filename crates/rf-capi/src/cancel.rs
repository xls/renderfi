//! Cancel groups (rfCreateCancelGroup, rfCancel): rf-util's cancel tokens
//! for C. One table of groups per context, owner thread only.

use crate::generated::*;
use crate::{fail, guard, owner_ui};
use renderfi::{CancelReason, CancelToken, NodeId};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Duration;

#[derive(Default)]
struct Groups {
    map: HashMap<u64, CancelToken>,
    next: u64,
}

thread_local! {
    static GROUPS: RefCell<HashMap<usize, Groups>> = RefCell::new(HashMap::new());
}

/// The token of a group (for rfFetch and the other work that takes one).
pub(crate) fn token(context: RfContext, group: RfCancelGroup) -> Option<CancelToken> {
    GROUPS.with(|g| g.borrow().get(&(context as usize)).and_then(|x| x.map.get(&group).cloned()))
}

/// rfDestroyContext: the handles go (the tokens live on in the work that
/// holds them).
pub(crate) fn forget(context: RfContext) {
    GROUPS.with(|g| g.borrow_mut().remove(&(context as usize)));
}

fn reason_to_c(r: Option<CancelReason>) -> RfCancelReason {
    match r {
        None => RF_CANCEL_REASON_NONE,
        Some(CancelReason::Cancelled) => RF_CANCEL_REASON_CANCELLED,
        Some(CancelReason::Timeout) => RF_CANCEL_REASON_TIMEOUT,
        Some(CancelReason::Gone) => RF_CANCEL_REASON_GONE,
    }
}

fn unknown(group: RfCancelGroup) -> RfResult {
    fail(RF_ERROR_INVALID_HANDLE, format!("the cancel group {group} does not exist (it was destroyed, or it is from another context)"))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateCancelGroup(context: RfContext, pInfo: *const RfCancelGroupInfo, pGroup: *mut RfCancelGroup) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(info), Some(out)) = (unsafe { pInfo.as_ref() }, unsafe { pGroup.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        if info.sType != RF_STRUCTURE_TYPE_CANCEL_GROUP_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateCancelGroup: sType is not RF_STRUCTURE_TYPE_CANCEL_GROUP_INFO");
        }
        let mut parents = Vec::new();
        if info.parent != 0 {
            match token(context, info.parent) {
                Some(t) => parents.push(t),
                None => return unknown(info.parent),
            }
        }
        if info.node != 0 {
            if ui.context().node(NodeId(info.node)).is_none() {
                return fail(RF_ERROR_INVALID_HANDLE, format!("rfCreateCancelGroup: node {} does not exist", info.node));
            }
            parents.push(ui.scope(NodeId(info.node)));
        }
        let limit = (info.timeoutMs != 0).then(|| Duration::from_millis(info.timeoutMs as u64));
        let t = match (parents.is_empty(), limit) {
            (true, None) => CancelToken::new(),
            (true, Some(d)) => CancelToken::with_timeout(d),
            (false, None) => CancelToken::any(&parents),
            (false, Some(d)) => CancelToken::any(&parents).child_with_timeout(d),
        };
        GROUPS.with(|g| {
            let mut g = g.borrow_mut();
            let groups = g.entry(context as usize).or_default();
            groups.next += 1;
            let id = groups.next;
            groups.map.insert(id, t);
            *out = id;
        });
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCancel(context: RfContext, group: RfCancelGroup) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        match token(context, group) {
            Some(t) => {
                t.cancel();
                RF_SUCCESS
            }
            None => unknown(group),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetCancelReason(context: RfContext, group: RfCancelGroup, pReason: *mut RfCancelReason) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let Some(out) = (unsafe { pReason.as_mut() }) else { return crate::null_arg("pReason") };
        match token(context, group) {
            Some(t) => {
                *out = reason_to_c(t.reason());
                RF_SUCCESS
            }
            None => unknown(group),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyCancelGroup(context: RfContext, group: RfCancelGroup) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let gone = GROUPS.with(|g| g.borrow_mut().get_mut(&(context as usize)).and_then(|x| x.map.remove(&group)));
        if gone.is_some() { RF_SUCCESS } else { unknown(group) }
    })
}
