//! The C API of the tree-view (`rf_widgets::tree_view`): its model, its
//! events and the selection.

use crate::generated::*;
use crate::native::write_array;
use crate::{CContext, fail, guard, owner_ui, str_arg, value_from_c};
use renderfi::{NodeId, Ui, Value};
use rf_widgets::Widgets;
use rf_widgets::tree_view::{DropPosition, ItemId, Toggle, TreeEvent, TreeModel, TreeSort};
use std::ffi::c_char;

/// "No item" in the C API.
const NO_ITEM: u32 = u32::MAX;

/// The UI and the widgets of a context, for the tree functions.
unsafe fn tree_parts<'a>(context: RfContext) -> Result<(&'a mut Ui, &'a mut Widgets), RfResult> {
    let (c, ui): (&CContext, &mut Ui) = unsafe { owner_ui(context) }?;
    match unsafe { &mut *c.widgets.get() } {
        Some(w) => Ok((ui, &mut **w)),
        None => Err(fail(RF_ERROR_INVALID_ARGUMENT, "the context has no widgets: call rfEnableWidgets first")),
    }
}

/// Run `f` with the model of tree-view `tree`, for a change.
unsafe fn with_model(context: RfContext, tree: RfNode, f: impl FnOnce(&mut TreeModel) -> RfResult) -> RfResult {
    guard(|| {
        let (_, w) = match unsafe { tree_parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        match w.tree_model_mut(NodeId(tree)) {
            Some(m) => f(m),
            None => fail(RF_ERROR_INVALID_HANDLE, "not a tree-view node"),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeClear(context: RfContext, tree: RfNode, toggleCount: u32) -> RfResult {
    guard(|| {
        let (ui, w) = match unsafe { tree_parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let toggles = [Toggle::visible(), Toggle::lock()].into_iter().take(toggleCount as usize).collect();
        match w.set_tree_model(ui, NodeId(tree), TreeModel::with_toggles(toggles)) {
            Ok(()) => RF_SUCCESS,
            Err(_) => fail(RF_ERROR_INVALID_HANDLE, "not a tree-view node"),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeAddItem(context: RfContext, tree: RfNode, parent: u32, label: *const c_char, labelLength: usize, pItem: *mut u32) -> RfResult {
    guard(|| {
        let Some(label) = (unsafe { str_arg(label, labelLength) }) else { return crate::bad_text("label") };
        unsafe {
            with_model(context, tree, |m| {
                let parent = (parent != NO_ITEM).then_some(ItemId(parent));
                if parent.is_some_and(|p| !m.contains(p)) {
                    return fail(RF_ERROR_INVALID_ARGUMENT, "rfTreeAddItem: no such parent item");
                }
                let id = m.add(parent, label);
                if let Some(out) = pItem.as_mut() {
                    *out = id.0;
                }
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeRemoveItem(context: RfContext, tree: RfNode, item: u32) -> RfResult {
    guard(|| {
        unsafe {
            with_model(context, tree, |m| {
                m.remove(ItemId(item));
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeSetItem(context: RfContext, tree: RfNode, item: u32, name: *const c_char, nameLength: usize, pValue: *const RfValue) -> RfResult {
    guard(|| {
        let (Some(name), Some(value)) = (unsafe { str_arg(name, nameLength) }, unsafe { pValue.as_ref() }.and_then(value_from_c)) else { return RF_ERROR_INVALID_ARGUMENT };
        unsafe {
            with_model(context, tree, |m| {
                let id = ItemId(item);
                if !m.contains(id) {
                    return fail(RF_ERROR_INVALID_ARGUMENT, "rfTreeSetItem: no such item");
                }
                let on = || matches!(value, Value::Bool(true)) || value.as_f32().is_some_and(|v| v != 0.0);
                let text = || value.as_str().unwrap_or_default().to_string();
                match name {
                    "label" => m.item_mut(id).label = text(),
                    "icon" => m.item_mut(id).icon = text().into(),
                    "kind" => m.item_mut(id).kind = text().into(),
                    "expanded" => m.set_expanded(id, on()),
                    "lazy" => m.item_mut(id).lazy = on(),
                    "selected" => drop(m.set_selected(id, on())),
                    "active" => m.set_active(on().then_some(id)),
                    "data" => m.item_mut(id).data = value.as_f32().map_or(0, |v| v as u64),
                    _ => match name.strip_prefix("toggle").and_then(|k| k.parse::<usize>().ok()).filter(|&k| k < 32) {
                        Some(k) => m.set_flag(id, k, on()),
                        None => m.set_field(id, name, value.clone()),
                    },
                }
                RF_SUCCESS
            })
        }
    })
}

fn event_to_c(e: Option<&TreeEvent>) -> RfTreeEvent {
    let mut out = RfTreeEvent { r#type: RF_TREE_EVENT_NONE, item: NO_ITEM, target: NO_ITEM, position: RF_TREE_DROP_BEFORE, index: 0, on: 0 };
    let Some(e) = e else { return out };
    let (ty, item) = match e {
        TreeEvent::Select => (RF_TREE_EVENT_SELECT, None),
        TreeEvent::Expand { item, open } => {
            out.on = *open as u32;
            (RF_TREE_EVENT_EXPAND, Some(*item))
        }
        TreeEvent::Activate { item } => (RF_TREE_EVENT_ACTIVATE, Some(*item)),
        TreeEvent::Toggle { item, toggle, on } => {
            (out.index, out.on) = (*toggle as u32, *on as u32);
            (RF_TREE_EVENT_TOGGLE, Some(*item))
        }
        TreeEvent::Rename { item, .. } => (RF_TREE_EVENT_RENAME, Some(*item)),
        TreeEvent::Move(m) => {
            out.target = m.target.0;
            out.position = match m.position {
                DropPosition::Before => RF_TREE_DROP_BEFORE,
                DropPosition::After => RF_TREE_DROP_AFTER,
                DropPosition::Into => RF_TREE_DROP_INTO,
            };
            (RF_TREE_EVENT_MOVE, m.items.first().copied())
        }
        TreeEvent::Load { item } => (RF_TREE_EVENT_LOAD, Some(*item)),
        TreeEvent::ContextMenu { item } => (RF_TREE_EVENT_CONTEXT_MENU, *item),
        TreeEvent::Edit { item, .. } => (RF_TREE_EVENT_EDIT, Some(*item)),
        TreeEvent::Sort { column, descending, .. } => {
            (out.index, out.on) = (*column as u32, *descending as u32);
            (RF_TREE_EVENT_SORT, None)
        }
    };
    out.r#type = ty;
    out.item = item.map_or(NO_ITEM, |i| i.0);
    out
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeGetEvent(context: RfContext, tree: RfNode, pEvent: *mut RfTreeEvent) -> RfResult {
    guard(|| {
        let (_, w) = match unsafe { tree_parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pEvent.as_mut() }) else { return crate::null_arg("pEvent") };
        if w.tree_model(NodeId(tree)).is_none() {
            return fail(RF_ERROR_INVALID_HANDLE, "not a tree-view node");
        }
        *out = event_to_c(w.tree_event(NodeId(tree)));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeGetSelection(context: RfContext, tree: RfNode, pCount: *mut u32, pItems: *mut u32) -> RfResult {
    guard(|| {
        let (_, w) = match unsafe { tree_parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        match w.tree_model(NodeId(tree)) {
            Some(m) => unsafe { write_array(m.selected().into_iter().map(|i| i.0), pCount, pItems) },
            None => fail(RF_ERROR_INVALID_HANDLE, "not a tree-view node"),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeGetMovedItems(context: RfContext, tree: RfNode, pCount: *mut u32, pItems: *mut u32) -> RfResult {
    guard(|| {
        let (_, w) = match unsafe { tree_parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let items = match w.tree_event(NodeId(tree)) {
            Some(TreeEvent::Move(m)) => m.items.iter().map(|i| i.0).collect(),
            _ => Vec::new(),
        };
        unsafe { write_array(items.into_iter(), pCount, pItems) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeApplyMove(context: RfContext, tree: RfNode) -> RfResult {
    guard(|| {
        let (_, w) = match unsafe { tree_parts(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(TreeEvent::Move(m)) = w.tree_event(NodeId(tree)).cloned() else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfTreeApplyMove: the last event is not a move") };
        match w.tree_model_mut(NodeId(tree)).map(|model| model.apply_move(&m)) {
            Some(true) => RF_SUCCESS,
            Some(false) => fail(RF_ERROR_INVALID_ARGUMENT, "rfTreeApplyMove: the move is not possible"),
            None => fail(RF_ERROR_INVALID_HANDLE, "not a tree-view node"),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTreeSetSort(context: RfContext, tree: RfNode, key: *const c_char, keyLength: usize, descending: RfBool32, foldersFirst: RfBool32) -> RfResult {
    guard(|| {
        let Some(key) = (unsafe { str_arg(key, keyLength) }) else { return crate::bad_text("key") };
        let key = key.trim();
        unsafe {
            with_model(context, tree, |m| {
                m.set_sort((!key.is_empty()).then(|| TreeSort { key: key.into(), descending: descending != 0, folders_first: foldersFirst != 0 }));
                RF_SUCCESS
            })
        }
    })
}
