//! Tree reads: walk and query the tree that markup or code built (parent,
//! children, siblings, id and selector queries, hit tests, boxes, computed
//! values and text). All are owner-thread reads; a node that is not there
//! comes back as node 0 with RF_EMPTY.

use crate::generated::*;
use crate::native::{rect_to_c, write_array};
use crate::{fail, guard, owner_ui, str_arg, value_to_c};
use renderfi::{Atom, Node, NodeId, Ui};
use std::ffi::c_char;

/// Write a node that may not be there: RF_SUCCESS, or node 0 and RF_EMPTY.
fn node_out(out: &mut RfNode, n: Option<NodeId>) -> RfResult {
    *out = n.map_or(0, |n| n.0);
    if n.is_some() { RF_SUCCESS } else { RF_EMPTY }
}

/// Shared body of the reads about one node: `f` gets the UI and the node.
unsafe fn with_node(context: RfContext, node: RfNode, f: impl FnOnce(&Ui, &Node) -> RfResult) -> RfResult {
    guard(|| {
        let ui: &Ui = match unsafe { owner_ui(context) } {
            Ok((_, ui)) => ui,
            Err(r) => return r,
        };
        match ui.context().node(NodeId(node)) {
            Some(n) => f(ui, n),
            None => RF_ERROR_INVALID_HANDLE,
        }
    })
}

/// Shared body of the reads that answer with a node related to `node`.
unsafe fn related(context: RfContext, node: RfNode, pOut: *mut RfNode, f: impl FnOnce(&Ui, &Node) -> Option<NodeId>) -> RfResult {
    let Some(out) = (unsafe { pOut.as_mut() }) else { return crate::null_arg("pOut") };
    unsafe { with_node(context, node, |ui, n| node_out(out, f(ui, n))) }
}

/// The sibling of `n` at `step` (1 next, -1 previous) in its parent's children.
fn sibling(ui: &Ui, n: &Node, step: isize) -> Option<NodeId> {
    let siblings = &ui.context().node(n.parent?)?.children;
    let i = siblings.iter().position(|&c| c == n.id)?;
    siblings.get(i.checked_add_signed(step)?).copied()
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetRoot(context: RfContext, pNode: *mut RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        match unsafe { pNode.as_mut() } {
            Some(out) => node_out(out, ui.context().root()),
            None => RF_ERROR_INVALID_ARGUMENT,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetParent(context: RfContext, node: RfNode, pParent: *mut RfNode) -> RfResult {
    guard(|| {
        unsafe { related(context, node, pParent, |_, n| n.parent) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetFirstChild(context: RfContext, node: RfNode, pChild: *mut RfNode) -> RfResult {
    guard(|| {
        unsafe { related(context, node, pChild, |_, n| n.children.first().copied()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetLastChild(context: RfContext, node: RfNode, pChild: *mut RfNode) -> RfResult {
    guard(|| {
        unsafe { related(context, node, pChild, |_, n| n.children.last().copied()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetNextSibling(context: RfContext, node: RfNode, pSibling: *mut RfNode) -> RfResult {
    guard(|| {
        unsafe { related(context, node, pSibling, |ui, n| sibling(ui, n, 1)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetPreviousSibling(context: RfContext, node: RfNode, pSibling: *mut RfNode) -> RfResult {
    guard(|| {
        unsafe { related(context, node, pSibling, |ui, n| sibling(ui, n, -1)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetChildCount(context: RfContext, node: RfNode, pCount: *mut u32) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pCount.as_mut() }) else { return crate::null_arg("pCount") };
        unsafe {
            with_node(context, node, |_, n| {
                *out = n.children.len() as u32;
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetChildren(context: RfContext, node: RfNode, pCount: *mut u32, pChildren: *mut RfNode) -> RfResult {
    guard(|| {
        unsafe { with_node(context, node, |_, n| write_array(n.children.iter().map(|c| c.0), pCount, pChildren)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetNodeType(context: RfContext, node: RfNode, pType: *mut RfTypeId) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pType.as_mut() }) else { return crate::null_arg("pType") };
        unsafe {
            with_node(context, node, |_, n| {
                *out = n.ty.0;
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetNodeById(context: RfContext, id: *const c_char, idLength: usize, pNode: *mut RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(id), Some(out)) = (unsafe { str_arg(id, idLength) }, unsafe { pNode.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        node_out(out, ui.find(id))
    })
}

/// Shared body of the selector queries: the matches, at most `limit`.
unsafe fn select(context: RfContext, scope: RfNode, selectors: *const c_char, length: usize, limit: usize, f: impl FnOnce(Vec<NodeId>) -> RfResult) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(selectors) = (unsafe { str_arg(selectors, length) }) else { return crate::bad_text("selectors") };
        let scope = (scope != 0).then_some(NodeId(scope));
        if scope.is_some_and(|s| ui.context().node(s).is_none()) {
            return RF_ERROR_INVALID_HANDLE;
        }
        match ui.select_in(scope, selectors, limit) {
            Ok(found) => f(found),
            Err(d) => fail(RF_ERROR_PARSE, format!("{}:{}: {}", d.pos.line, d.pos.col, d.message)),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfQuerySelector(context: RfContext, scope: RfNode, selectors: *const c_char, selectorsLength: usize, pNode: *mut RfNode) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pNode.as_mut() }) else { return crate::null_arg("pNode") };
        unsafe { select(context, scope, selectors, selectorsLength, 1, |found| node_out(out, found.first().copied())) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfQuerySelectorAll(context: RfContext, scope: RfNode, selectors: *const c_char, selectorsLength: usize, pCount: *mut u32, pNodes: *mut RfNode) -> RfResult {
    guard(|| {
        if pCount.is_null() {
            return crate::null_arg("pCount");
        }
        // with an array, matching stops when it is full plus one (to tell RF_INCOMPLETE)
        let limit = if pNodes.is_null() { usize::MAX } else { (unsafe { *pCount }) as usize + 1 };
        unsafe { select(context, scope, selectors, selectorsLength, limit, |found| write_array(found.into_iter().map(|n| n.0), pCount, pNodes)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfHitTest(context: RfContext, x: f32, y: f32, pNode: *mut RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        match unsafe { pNode.as_mut() } {
            Some(out) if x.is_finite() && y.is_finite() => node_out(out, ui.hit_test(x, y)),
            _ => RF_ERROR_INVALID_ARGUMENT,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetNodeBox(context: RfContext, node: RfNode, pBox: *mut RfNodeBox) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pBox.as_mut() }) else { return crate::null_arg("pBox") };
        unsafe {
            with_node(context, node, |ui, n| {
                let (Some(l), Some(screen), Some(to_screen)) = (ui.layout(n.id), ui.screen_rect(n.id), ui.node_to_screen(n.id)) else { return RF_EMPTY };
                *out = RfNodeBox {
                    screenBox: rect_to_c(screen),
                    toScreen: to_screen,
                    sType: RF_STRUCTURE_TYPE_NODE_BOX,
                    pNext: std::ptr::null(),
                    borderBox: rect_to_c(l.rect),
                    contentBox: rect_to_c(l.content),
                    scrollSize: RfSize { width: l.content_size.0, height: l.content_size.1 },
                };
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetComputedValue(context: RfContext, node: RfNode, property: RfAtom, pValue: *mut RfValue) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pValue.as_mut() }) else { return crate::null_arg("pValue") };
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let id = NodeId(node);
        let Some(info) = ui.context().type_info(id) else { return crate::no_node(node) };
        if info.property(Atom(property)).is_none() {
            // (the core's own read makes the error that names the property)
            return match ui.context().get(id, Atom(property)) {
                Err(e) => crate::err(&e),
                Ok(_) => RF_ERROR_UNKNOWN_PROPERTY,
            };
        }
        let Some(name) = c.remote.atom_name(Atom(property)) else { return RF_ERROR_UNKNOWN_PROPERTY };
        let Some(v) = ui.computed(id, &name) else { return RF_EMPTY };
        // kept in the context so that string data stays valid
        let kept = unsafe { &mut *c.computed.get() };
        *kept = v;
        *out = value_to_c(kept);
        RF_SUCCESS
    })
}

/// Shared body of the text reads: keep the text in the context and hand out a pointer.
unsafe fn text(context: RfContext, node: RfNode, pText: *mut *const c_char, pLength: *mut usize, f: fn(&Ui, NodeId) -> String) -> RfResult {
    let (Some(out), Some(len)) = (unsafe { pText.as_mut() }, unsafe { pLength.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.context().node(NodeId(node)).is_none() {
            return RF_ERROR_INVALID_HANDLE;
        }
        let kept = unsafe { &mut *c.text.get() };
        *kept = f(ui, NodeId(node));
        *out = kept.as_ptr() as *const c_char;
        *len = kept.len();
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetText(context: RfContext, node: RfNode, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        unsafe { text(context, node, pText, pLength, Ui::shown_text) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetTextContent(context: RfContext, node: RfNode, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        unsafe { text(context, node, pText, pLength, Ui::text_content) }
    })
}
