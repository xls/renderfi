//! Bulk changes of one node: `rfCreateNode` (a node with its place, id,
//! classes, CSS, text and properties in one call), `rfSetProperties` and
//! `rfSetStyle`. Everything is checked before anything changes, so a bad
//! part leaves nothing behind.

use crate::generated::*;
use crate::{CContext, ctx_ref, err, fail, guard, owner_ui, str_arg, submit_ops, value_from_c};
use renderfi::{Atom, DeclTarget, Error, NodeId, Op, Remote, TypeId, Value, atoms, plan_style};
use std::ffi::c_char;

/// What the type of a node takes, for the CSS plans.
struct TypeDecls<'a>(&'a Remote, TypeId);

impl DeclTarget for TypeDecls<'_> {
    fn property(&self, name: &str) -> Option<Atom> {
        self.0.lookup_atom(name)
    }
    fn takes(&self, prop: Atom, value: &Value) -> Result<(), Error> {
        self.0.check_value(self.1, prop, value)
    }
}

/// The property changes of CSS text for a node of type `ty`. Err: the
/// result code, with the bad declaration named for rfGetLastError.
pub(crate) fn style_plan(c: &CContext, ty: TypeId, css: &str, who: &str) -> Result<Vec<(Atom, Value)>, RfResult> {
    plan_style(&TypeDecls(&c.remote, ty), css).map_err(|e| fail(RF_ERROR_INVALID_ARGUMENT, format!("{who}: bad declaration `{}`: {}", e.declaration, e.error)))
}

/// The type of a node that exists on the owner thread.
fn node_type(c: &CContext, node: NodeId) -> Option<TypeId> {
    unsafe { c.ui() }.context().node(node).map(|n| n.ty)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetStyle(context: RfContext, node: RfNode, pCss: *const c_char, cssLength: usize) -> RfResult {
    guard(|| {
        let (c, _) = match unsafe { owner_ui(context) } {
            Ok(x) => x,
            Err(r) => return r,
        };
        let Some(css) = (unsafe { str_arg(pCss, cssLength) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetStyle: the CSS must be UTF-8") };
        let id = NodeId(node);
        let Some(ty) = node_type(c, id) else { return RF_ERROR_INVALID_HANDLE };
        let plan = match style_plan(c, ty, css, "rfSetStyle") {
            Ok(p) => p,
            Err(r) => return r,
        };
        submit_ops(c, plan.into_iter().map(|(prop, value)| Op::Set { node: id, prop, value })).unwrap_or_else(|e| err(&e.error))
    })
}

/// The properties of an array, as changes of `node`. Err: the result code.
fn property_sets(c: &CContext, values: &[RfPropertyValue], who: &str) -> Result<Vec<(Atom, Value)>, RfResult> {
    let mut out = Vec::with_capacity(values.len());
    for (i, v) in values.iter().enumerate() {
        let bad = |what: &str| fail(RF_ERROR_INVALID_ARGUMENT, format!("{who}: property {i}: {what}"));
        if v.sType != RF_STRUCTURE_TYPE_PROPERTY_VALUE {
            return Err(bad("sType must be RF_STRUCTURE_TYPE_PROPERTY_VALUE"));
        }
        let prop = if v.property != 0 {
            Atom(v.property)
        } else {
            match unsafe { str_arg(v.name, v.nameLength) } {
                Some(name) if !name.is_empty() => c.remote.intern(name),
                _ => return Err(bad("set `property` or `name`")),
            }
        };
        let Some(value) = value_from_c(&v.value) else { return Err(bad("bad value")) };
        out.push((prop, value));
    }
    Ok(out)
}

/// Check every change against the type, so one that cannot work stops all.
fn check_sets(c: &CContext, ty: TypeId, sets: &[(Atom, Value)], who: &str) -> Result<(), RfResult> {
    for (prop, value) in sets {
        let name = c.remote.atom_name(*prop).unwrap_or_default();
        c.remote.check_value(ty, *prop, value).map_err(|e| fail(err(&e), format!("{who}: property `{name}`: {e}")))?;
    }
    Ok(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetProperties(context: RfContext, node: RfNode, pValues: *const RfPropertyValue, count: u32) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pValues.is_null() && count > 0 {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let values = if count == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pValues, count as usize) } };
        let sets = match property_sets(c, values, "rfSetProperties") {
            Ok(s) => s,
            Err(r) => return r,
        };
        let id = NodeId(node);
        // the node's type is known here, so a bad value is found before any change
        if c.is_owner() && !c.is_busy() {
            let Some(ty) = node_type(c, id) else { return RF_ERROR_INVALID_HANDLE };
            if let Err(r) = check_sets(c, ty, &sets, "rfSetProperties") {
                return r;
            }
        }
        submit_ops(c, sets.into_iter().map(|(prop, value)| Op::Set { node: id, prop, value })).unwrap_or_else(|e| err(&e.error))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateNode(context: RfContext, pCreateInfo: *const RfNodeCreateInfo, pNode: *mut RfNode) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        let (Some(ci), false) = (unsafe { pCreateInfo.as_ref() }, pNode.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        let bad = |what: &str| fail(RF_ERROR_INVALID_ARGUMENT, format!("rfCreateNode: {what}"));
        if ci.sType != RF_STRUCTURE_TYPE_NODE_CREATE_INFO {
            return bad("sType must be RF_STRUCTURE_TYPE_NODE_CREATE_INFO");
        }
        let text = |p: *const c_char, n: usize, what: &str| match unsafe { str_arg(p, n) } {
            Some(s) => Ok((!p.is_null()).then_some(s)),
            None => Err(bad(&format!("{what} must be UTF-8"))),
        };
        let (name, id, classes, css, content) = match (
            text(ci.typeName, ci.typeNameLength, "typeName"),
            text(ci.id, ci.idLength, "id"),
            text(ci.classes, ci.classesLength, "classes"),
            text(ci.style, ci.styleLength, "style"),
            text(ci.text, ci.textLength, "text"),
        ) {
            (Ok(a), Ok(b), Ok(d), Ok(e), Ok(f)) => (a, b, d, e, f),
            (Err(r), ..) | (_, Err(r), ..) | (_, _, Err(r), ..) | (_, _, _, Err(r), _) | (.., Err(r)) => return r,
        };
        let Some(name) = name.filter(|n| !n.is_empty()) else { return bad("typeName is missing") };
        // every thread sees the types registered so far (rfRegisterType itself is an owner call)
        let ty_atom = c.remote.intern(name);
        let Some(ty) = c.remote.find_type(ty_atom) else { return fail(RF_ERROR_UNKNOWN_TYPE, format!("rfCreateNode: no type named `{name}`")) };
        if ci.parent != 0 && !c.remote.is_live(NodeId(ci.parent)) {
            return fail(RF_ERROR_INVALID_HANDLE, "rfCreateNode: the parent is not a node");
        }
        if !ci.userData.is_null() && !c.is_owner() {
            return fail(RF_ERROR_WRONG_THREAD, "rfCreateNode: userData needs the owner thread");
        }
        if ci.pProperties.is_null() && ci.propertyCount > 0 {
            return bad("pProperties is NULL");
        }

        // all the changes, in order: classes, id, CSS, text, then the properties
        let mut sets: Vec<(Atom, Value)> = Vec::new();
        sets.extend(classes.map(|s| (atoms::CLASS, Value::from(s))));
        sets.extend(id.map(|s| (atoms::ID, Value::from(s))));
        if let Some(css) = css {
            match style_plan(c, ty, css, "rfCreateNode") {
                Ok(p) => sets.extend(p),
                Err(r) => return r,
            }
        }
        sets.extend(content.map(|s| (atoms::TEXT, Value::from(s))));
        let values = if ci.propertyCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(ci.pProperties, ci.propertyCount as usize) } };
        match property_sets(c, values, "rfCreateNode") {
            Ok(p) => sets.extend(p),
            Err(r) => return r,
        }
        if let Err(r) = check_sets(c, ty, &sets, "rfCreateNode") {
            return r;
        }

        // only now reserve the id: nothing above leaves anything behind
        let mut tx = c.remote.transaction();
        let node = tx.create(ty_atom);
        sets.into_iter().for_each(|(prop, value)| tx.push(Op::Set { node, prop, value }));
        if ci.parent != 0 {
            let parent = NodeId(ci.parent);
            tx.push(if ci.hasInsertIndex != 0 { Op::Insert { parent, index: ci.insertIndex as usize, child: node } } else { Op::Append { parent, child: node } });
        }
        match submit_ops(c, tx.into_ops()) {
            Ok(r) => {
                unsafe { *pNode = node.0 };
                crate::owner::track(c, || crate::owner::Reg::Node(node));
                if !ci.userData.is_null() {
                    crate::lifecycle::set_user_data(c, node.0, ci.userData);
                }
                r
            }
            Err(e) => {
                // a change failed on the owner thread: take the node back
                // (one that was not made yet freed its id already)
                let ui = unsafe { c.ui() };
                if ui.context().node(node).is_some() {
                    let _ = ui.destroy(node);
                }
                unsafe { *pNode = 0 };
                fail(err(&e.error), format!("rfCreateNode: {}", e.error))
            }
        }
    })
}
