//! The C API of rf-router: rfNavigate, rfGetRoute. One router per context,
//! made at RF_NAVIGATE_START. From then on the context's links and its back
//! and forward input go to the router ([`input`], [`actions`]), and each new
//! page comes as an RF_ACTION_NAVIGATE action (event "navigate", name: the
//! URL, payload: the RfNavigateKind).

use crate::generated::*;
use crate::{fail, guard, owner_ui, str_arg};
use renderfi::{Action, Input, Ui, Value};
use rf_router::{NavKind, Router};
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};

struct CRouter {
    router: Router,
    /// What rfGetRoute gave last (its texts stay valid until the next move).
    url: String,
    pattern: String,
}

thread_local! {
    static ROUTERS: RefCell<HashMap<usize, CRouter>> = RefCell::new(HashMap::new());
}

/// The node types, for every new context (before its markup loads).
pub(crate) fn register(ui: &mut Ui) {
    let _ = rf_router::register(ui);
}

pub(crate) fn forget(context: RfContext) {
    ROUTERS.with(|r| r.borrow_mut().remove(&(context as usize)));
}

fn with<R>(context: RfContext, f: impl FnOnce(&mut CRouter) -> R) -> Option<R> {
    ROUTERS.with(|r| r.borrow_mut().get_mut(&(context as usize)).map(f))
}

/// The router's news as actions.
fn queue_navigations(r: &mut Router, out: &mut Vec<Action>) {
    for n in r.take_navigations() {
        let kind = match n.kind {
            NavKind::Push => RF_NAVIGATE_PUSH,
            NavKind::Replace => RF_NAVIGATE_REPLACE,
            NavKind::Pop => RF_NAVIGATE_GO,
        };
        out.push(Action { name: n.to.href().into(), event: "navigate", payload: Value::Int(kind as i64), ..Default::default() });
    }
}

/// rfInput: back and forward keys and mouse buttons. Some(actions) when
/// the input was the router's.
pub(crate) fn input(context: RfContext, ui: &mut Ui, input: &Input) -> Option<Vec<Action>> {
    with(context, |c| {
        if !c.router.input(ui, input) {
            return None;
        }
        let mut out = Vec::new();
        queue_navigations(&mut c.router, &mut out);
        Some(out)
    })
    .flatten()
}

/// The actions of an input: links become navigations.
pub(crate) fn actions(context: RfContext, ui: &mut Ui, actions: &mut Vec<Action>) {
    with(context, |c| {
        let mut out = Vec::with_capacity(actions.len());
        for a in actions.drain(..) {
            if c.router.handle(ui, &a) {
                queue_navigations(&mut c.router, &mut out);
            } else {
                out.push(a);
            }
        }
        *actions = out;
    });
}

/// After an update: late outlets, scroll places, a browser's moves.
pub(crate) fn update(context: RfContext, ui: &mut Ui, queue: &mut VecDeque<Action>) {
    with(context, |c| {
        c.router.poll(ui);
        let mut out = Vec::new();
        queue_navigations(&mut c.router, &mut out);
        queue.extend(out);
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNavigate(context: RfContext, pInfo: *const RfNavigateInfo) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_NAVIGATE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfNavigate: sType is not RF_STRUCTURE_TYPE_NAVIGATE_INFO");
        }
        let Some(url) = (unsafe { str_arg(info.url, info.urlLength) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfNavigate: url is not UTF-8") };
        let Some(scheme) = (unsafe { str_arg(info.scheme, info.schemeLength) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfNavigate: scheme is not UTF-8") };
        let url = if scheme.is_empty() {
            url.to_string()
        } else {
            match rf_router::app_path(url, scheme) {
                Some(p) => p,
                None => return RF_EMPTY,
            }
        };
        if info.kind == RF_NAVIGATE_START {
            ROUTERS.with(|r| r.borrow_mut().insert(context as usize, CRouter { router: Router::new(), url: String::new(), pattern: String::new() }));
        }
        let moved = with(context, |r| {
            let moved = match info.kind {
                RF_NAVIGATE_START => {
                    r.router.start(ui, &url);
                    true
                }
                RF_NAVIGATE_PUSH => {
                    r.router.navigate(ui, &url);
                    true
                }
                RF_NAVIGATE_REPLACE => {
                    r.router.replace(ui, &url);
                    true
                }
                RF_NAVIGATE_GO => r.router.go(ui, info.delta),
                _ => return Err(fail(RF_ERROR_INVALID_ARGUMENT, format!("rfNavigate: unknown kind {}", info.kind))),
            };
            let mut out = Vec::new();
            queue_navigations(&mut r.router, &mut out);
            Ok((moved, out))
        });
        match moved {
            None => fail(RF_ERROR_INVALID_ARGUMENT, "rfNavigate: start the router first (RF_NAVIGATE_START, after the markup is loaded)"),
            Some(Err(r)) => r,
            Some(Ok((moved, out))) => {
                unsafe { &mut (*c.actions.get()).0 }.extend(out);
                if moved { RF_SUCCESS } else { RF_EMPTY }
            }
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetRoute(context: RfContext, pInfo: *mut RfRouteInfo) -> RfResult {
    guard(|| {
        if let Err(r) = unsafe { owner_ui(context) } {
            return r;
        }
        let Some(out) = (unsafe { pInfo.as_mut() }) else { return crate::null_arg("pInfo") };
        let got = with(context, |r| {
            r.url = r.router.location().href();
            r.pattern = r.router.pattern().to_string();
            let h = r.router.history();
            *out = RfRouteInfo {
                sType: RF_STRUCTURE_TYPE_ROUTE_INFO,
                pNext: std::ptr::null(),
                url: r.url.as_ptr() as *const std::ffi::c_char,
                urlLength: r.url.len(),
                pattern: r.pattern.as_ptr() as *const std::ffi::c_char,
                patternLength: r.pattern.len(),
                found: r.router.current().is_some() as RfBool32,
                canGoBack: h.can_go_back() as RfBool32,
                canGoForward: h.can_go_forward() as RfBool32,
                historyIndex: h.index() as u32,
                historyLength: h.len() as u32,
            };
        });
        if got.is_some() { RF_SUCCESS } else { RF_EMPTY }
    })
}
