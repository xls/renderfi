//! rf-widgets calls that are Rust methods on `Widgets`, for C: the values
//! and events of property grids, context menus and toasts.

use crate::generated::*;
use crate::schema::field_value;
use crate::{CContext, fail, guard, owner_ui, str_arg, value_to_c};
use renderfi::schema::{PropValue, to_value};
use renderfi::{NodeId, Ui, Value};
use rf_util::FastMap;
use rf_widgets::Widgets;
use rf_widgets::property_grid::PropertyEvent;
use std::collections::VecDeque;
use std::ffi::c_char;

/// What a context keeps for the widget calls (owner thread only).
#[derive(Default)]
pub(crate) struct Kit {
    pub(crate) docks: crate::dock::Docks,
    /// Property grid events taken from the widgets but not read yet, by grid.
    events: FastMap<u64, VecDeque<PropertyEvent>>,
    /// The event last handed out and its values (they keep the strings alive).
    last: Option<(PropertyEvent, Value, Value)>,
}

#[allow(clippy::mut_from_ref)]
pub(crate) fn kit(c: &CContext) -> &mut Kit {
    unsafe { &mut *c.kit.get() }
}

/// The context, its UI and its widgets, or the error to return.
unsafe fn parts<'a>(context: RfContext) -> Result<(&'a CContext, &'a mut Ui, &'a mut Widgets), RfResult> {
    let (c, ui) = unsafe { owner_ui(context) }?;
    match unsafe { &mut *c.widgets.get() } {
        Some(w) => Ok((c, ui, &mut **w)),
        None => Err(fail(RF_ERROR_INVALID_ARGUMENT, "the context has no widgets: call rfEnableWidgets first")),
    }
}

/// A field value as C sees it (vectors as edges).
fn prop_to_value(v: &PropValue) -> Value {
    match v {
        PropValue::Vec2(_) | PropValue::Vec3(_) | PropValue::Vec4(_) => {
            let mut e = [0.0f32; 4];
            v.components().iter().zip(&mut e).for_each(|(c, out)| *out = *c as f32);
            Value::Edges(e)
        }
        v => to_value(v),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPropertyGridSetValues(context: RfContext, grid: RfNode, field: *const c_char, fieldLength: usize, pValues: *const RfValue, valueCount: u32) -> RfResult {
    guard(|| {
        let (_, _, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(field) = (unsafe { str_arg(field, fieldLength) }) else { return crate::bad_text("field") };
        if pValues.is_null() && valueCount > 0 {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let Some(g) = w.property_grid_mut(NodeId(grid)) else { return fail(RF_ERROR_INVALID_HANDLE, "not a property-grid with a schema (call rfUpdate after loading it)") };
        let Some(kind) = g.field(field).map(|f| f.kind) else { return fail(RF_ERROR_INVALID_ARGUMENT, format!("the grid has no field '{field}'")) };
        let given = if valueCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pValues, valueCount as usize) } };
        let mut values = Vec::with_capacity(given.len());
        for v in given {
            match field_value(kind, v) {
                Ok(Some(v)) => values.push(v),
                Ok(None) => {}
                Err(()) => return fail(RF_ERROR_TYPE_MISMATCH, format!("rfPropertyGridSetValues: a value does not fit the field '{field}'")),
            }
        }
        g.set_values(field, &values);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPropertyGridNextEvent(context: RfContext, grid: RfNode, pEvent: *mut RfPropertyEvent) -> RfResult {
    guard(|| {
        let (c, _, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pEvent.as_mut() }) else { return crate::null_arg("pEvent") };
        let k = kit(c);
        let queue = k.events.entry(grid).or_default();
        queue.extend(w.property_events(NodeId(grid)));
        let Some(e) = queue.pop_front() else {
            k.events.remove(&grid);
            return RF_EMPTY;
        };
        let (mut value, mut old) = (Value::Null, Value::Null);
        let (ty, field, text, component, commit) = match &e {
            PropertyEvent::Change(ch) => {
                value = prop_to_value(&ch.value);
                old = ch.old.as_ref().map_or(Value::Null, prop_to_value);
                (RF_PROPERTY_EVENT_CHANGE, ch.field.as_str(), "", ch.component.map_or(-1, |i| i as i32), ch.commit)
            }
            PropertyEvent::Browse { field } => (RF_PROPERTY_EVENT_BROWSE, field.as_str(), "", -1, false),
            PropertyEvent::Copy { field, text } => (RF_PROPERTY_EVENT_COPY, field.as_str(), text.as_str(), -1, false),
            PropertyEvent::Paste { field } => (RF_PROPERTY_EVENT_PASTE, field.as_str(), "", -1, false),
        };
        *out = RfPropertyEvent {
            sType: RF_STRUCTURE_TYPE_PROPERTY_EVENT,
            pNext: std::ptr::null(),
            r#type: ty,
            field: field.as_ptr() as *const c_char,
            fieldLength: field.len(),
            component,
            commit: commit as RfBool32,
            value: value_to_c(&value),
            oldValue: value_to_c(&old),
            text: text.as_ptr() as *const c_char,
            textLength: text.len(),
        };
        // the strings point into the event and the values: keep them until the next call
        k.last = Some((e, value, old));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPropertyGridPaste(context: RfContext, grid: RfNode, field: *const c_char, fieldLength: usize, text: *const c_char, textLength: usize) -> RfResult {
    guard(|| {
        let (_, ui, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(field), Some(text)) = (unsafe { str_arg(field, fieldLength) }, unsafe { str_arg(text, textLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        if w.property_grid(NodeId(grid)).is_none() {
            return fail(RF_ERROR_INVALID_HANDLE, "not a property-grid");
        }
        if w.paste_property(ui, NodeId(grid), field, text) { RF_SUCCESS } else { RF_EMPTY }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfOpenContextMenu(context: RfContext, menu: RfNode, x: f32, y: f32) -> RfResult {
    guard(|| {
        let (_, ui, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        match w.open_context_menu(ui, NodeId(menu), x, y) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(crate::err(&e), format!("rfOpenContextMenu: {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfShowToast(context: RfContext, pInfo: *const RfToastInfo, pToast: *mut RfNode) -> RfResult {
    guard(|| {
        use rf_widgets::toast::{ToastKind, ToastSpec};
        let (_, ui, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_TOAST_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfShowToast: RfToastInfo.sType must be RF_STRUCTURE_TYPE_TOAST_INFO");
        }
        let texts = unsafe {
            [
                str_arg(info.text, info.textLength),
                str_arg(info.title, info.titleLength),
                str_arg(info.group, info.groupLength),
                str_arg(info.icon, info.iconLength),
                str_arg(info.actionLabel, info.actionLabelLength),
                str_arg(info.actionName, info.actionNameLength),
                str_arg(info.onEvent, info.onEventLength),
            ]
        };
        let [Some(text), Some(title), Some(group), Some(icon), Some(action_label), Some(action), Some(on_event)] = texts else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfShowToast: a text of RfToastInfo is NULL with a length above 0, or it is not UTF-8");
        };
        let kind = match info.kind {
            RF_TOAST_INFO => ToastKind::Info,
            RF_TOAST_SUCCESS => ToastKind::Success,
            RF_TOAST_WARNING => ToastKind::Warning,
            RF_TOAST_ERROR => ToastKind::Error,
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfShowToast: kind is not an RfToastKind"),
        };
        let spec = ToastSpec { text, title, kind, timeout: f64::from(info.timeoutMs) / 1000.0, sticky: info.sticky != 0, group, icon, action_label, action, on_event };
        let toast = match w.show_toast(ui, &spec) {
            Ok(t) => t,
            Err(e) => return fail(crate::err(&e), format!("rfShowToast: {e} (the context needs a root node)")),
        };
        if let Some(out) = unsafe { pToast.as_mut() } {
            *out = toast.0;
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfClearToasts(context: RfContext, group: *const c_char, groupLength: usize) -> RfResult {
    guard(|| {
        let (_, ui, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let key = if group.is_null() {
            None
        } else {
            match unsafe { str_arg(group, groupLength) } {
                Some(k) => Some(k),
                None => return crate::bad_text("rfClearToasts: group"),
            }
        };
        w.clear_toasts(ui, key);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetToastPlacement(context: RfContext, placement: RfToastPlacement) -> RfResult {
    guard(|| {
        use rf_widgets::toast::ToastPlacement;
        let (_, ui, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let p = match placement {
            RF_TOAST_PLACEMENT_DEFAULT => None,
            RF_TOAST_PLACEMENT_TOP_LEFT => Some(ToastPlacement::TopLeft),
            RF_TOAST_PLACEMENT_TOP_CENTER => Some(ToastPlacement::TopCenter),
            RF_TOAST_PLACEMENT_TOP_RIGHT => Some(ToastPlacement::TopRight),
            RF_TOAST_PLACEMENT_BOTTOM_LEFT => Some(ToastPlacement::BottomLeft),
            RF_TOAST_PLACEMENT_BOTTOM_CENTER => Some(ToastPlacement::BottomCenter),
            RF_TOAST_PLACEMENT_BOTTOM_RIGHT => Some(ToastPlacement::BottomRight),
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetToastPlacement: placement is not an RfToastPlacement"),
        };
        match w.set_toast_placement(ui, p) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(crate::err(&e), format!("rfSetToastPlacement: {e} (the context needs a root node)")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetDrawerOpen(context: RfContext, drawer: RfNode, open: RfBool32) -> RfResult {
    guard(|| {
        let (_, ui, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.context().node(NodeId(drawer)).is_none() {
            return fail(RF_ERROR_INVALID_HANDLE, "rfSetDrawerOpen: no such node");
        }
        match w.set_drawer_open(ui, NodeId(drawer), open != 0) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(crate::err(&e), format!("rfSetDrawerOpen: {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDismissToast(context: RfContext, toast: RfNode) -> RfResult {
    guard(|| {
        let (_, ui, w) = match unsafe { parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if !w.toasts().contains(&NodeId(toast)) {
            return fail(RF_ERROR_INVALID_HANDLE, "rfDismissToast: not an open toast");
        }
        w.dismiss_toast(ui, NodeId(toast));
        RF_SUCCESS
    })
}
