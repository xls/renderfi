//! Docking from C (`rf_widgets::dock`): a `<dock>` from markup becomes a
//! live dock with `rfDockAttach`. Its actions (tab clicks and drags, the
//! handles, the maximize button) are handled inside rfInput and never
//! reach the app; panels are added, moved, removed and shown by function.

use crate::generated::*;
use crate::{CContext, fail, guard, owner_ui, str_arg};
use renderfi::{Action, NodeId, Ui};
use rf_widgets::dock::{Dock, Zone};
use std::ffi::c_char;

/// The live docks of a context, and the text of the last saved layout
/// (owner thread only).
#[derive(Default)]
pub(crate) struct Docks {
    list: Vec<Dock>,
    saved: String,
}

fn docks(c: &CContext) -> &mut Docks {
    &mut crate::kit::kit(c).docks
}

/// Input: the docks take their own actions out of `actions`.
pub(crate) fn handle(c: &CContext, ui: &mut Ui, actions: &mut Vec<Action>) {
    let list = &mut docks(c).list;
    if list.is_empty() {
        return;
    }
    actions.retain(|a| !list.iter_mut().any(|d| d.handle(ui, a)));
}

/// After an update: the size animations of new areas. True when something changed.
pub(crate) fn frame(c: &CContext, ui: &mut Ui) -> bool {
    let list = &mut docks(c).list;
    list.retain(|d| ui.context().node(d.root()).is_some()); // a dock destroyed meanwhile
    list.iter_mut().fold(false, |changed, d| d.frame(ui) | changed)
}

/// Before an owner destroys `node`: a panel leaves its dock first, so the tabs follow.
pub(crate) fn forget_panel(c: &CContext, ui: &mut Ui, node: NodeId) {
    for d in &mut docks(c).list {
        if d.area_of(ui, node).is_some() && d.tab_of(ui, node).is_some() {
            let _ = d.remove_panel(ui, node);
            return;
        }
    }
}

/// The context, its UI and the dock that holds `node` (a dock, an area or a panel).
unsafe fn with_dock(context: RfContext, node: RfNode, f: impl FnOnce(&mut Ui, &mut Dock, &mut String) -> RfResult) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Docks { list, saved } = docks(c);
        let node = NodeId(node);
        match list.iter_mut().find(|d| d.root() == node || d.area_of(ui, node).is_some()) {
            Some(d) => f(ui, d, saved),
            None => fail(RF_ERROR_INVALID_HANDLE, "not a node of a dock attached with rfDockAttach"),
        }
    })
}

fn result(r: Result<(), renderfi::Error>) -> RfResult {
    match r {
        Ok(()) => RF_SUCCESS,
        Err(e) => fail(crate::err(&e), e.to_string()),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDockAttach(context: RfContext, dock: RfNode) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if unsafe { &*c.widgets.get() }.is_none() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfDockAttach: call rfEnableWidgets first");
        }
        let list = &mut docks(c).list;
        if list.iter().any(|d| d.root() == NodeId(dock)) {
            return RF_SUCCESS;
        }
        match Dock::attach(ui, NodeId(dock)) {
            Ok(d) => {
                list.push(d);
                RF_SUCCESS
            }
            Err(e) => fail(crate::err(&e), format!("rfDockAttach: {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDockSaveLayout(context: RfContext, dock: RfNode, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        if pText.is_null() || pLength.is_null() {
            return crate::null_arg("pText or pLength");
        }
        unsafe {
            with_dock(context, dock, |ui, d, saved| {
                *saved = d.save(ui);
                *pText = saved.as_ptr() as *const c_char;
                *pLength = saved.len();
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDockRestoreLayout(context: RfContext, dock: RfNode, text: *const c_char, textLength: usize) -> RfResult {
    guard(|| {
        let Some(text) = (unsafe { str_arg(text, textLength) }) else { return crate::bad_text("text") };
        unsafe {
            with_dock(context, dock, |ui, d, _| match d.restore(ui, text) {
                Ok(()) => RF_SUCCESS,
                Err(why) => fail(RF_ERROR_PARSE, format!("rfDockRestoreLayout: {why}")),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDockMovePanel(context: RfContext, panel: RfNode, area: RfNode, zone: RfDockZone) -> RfResult {
    guard(|| {
        let zone = match zone {
            RF_DOCK_ZONE_CENTER => Zone::Center,
            RF_DOCK_ZONE_LEFT => Zone::Left,
            RF_DOCK_ZONE_RIGHT => Zone::Right,
            RF_DOCK_ZONE_TOP => Zone::Top,
            RF_DOCK_ZONE_BOTTOM => Zone::Bottom,
            _ => return RF_ERROR_INVALID_ARGUMENT,
        };
        unsafe { with_dock(context, area, |ui, d, _| result(d.move_panel(ui, NodeId(panel), NodeId(area), zone))) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDockRemovePanel(context: RfContext, panel: RfNode) -> RfResult {
    guard(|| {
        unsafe { with_dock(context, panel, |ui, d, _| result(d.remove_panel(ui, NodeId(panel)))) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDockActivatePanel(context: RfContext, panel: RfNode) -> RfResult {
    guard(|| {
        unsafe { with_dock(context, panel, |ui, d, _| result(d.activate(ui, NodeId(panel)))) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDockToggleMaximize(context: RfContext, area: RfNode) -> RfResult {
    guard(|| {
        unsafe {
            with_dock(context, area, |ui, d, _| match d.area_of(ui, NodeId(area)) {
                Some(a) => result(d.toggle_maximize(ui, a)),
                None => fail(RF_ERROR_INVALID_ARGUMENT, "rfDockToggleMaximize: not in an area"),
            })
        }
    })
}
