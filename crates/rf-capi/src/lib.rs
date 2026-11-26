//! The renderfi C ABI. Header: include/renderfi/renderfi.h (generated from spec/).
//!
//! Every function here is checked at compile time against the signature the
//! spec defines (`rf_check_signatures!`), so the header and the library can
//! never drift apart. Panics are caught at the boundary (RF_ERROR_INTERNAL).
//!
//! Threading (see the spec's thread annotations):
//! - owner-thread calls apply directly;
//! - calls from other threads are queued for the next `rfUpdate`;
//! - between rfBeginTransaction and rfCommitTransaction a thread's changes
//!   are collected and applied (owner) or queued (others) together.
#![allow(non_snake_case, clippy::missing_safety_doc)]

pub mod generated;

use generated::*;
use renderfi::{Atom, Error, Kind, Length, NodeId, Op, Remote, TypeId, Ui, Value};
use renderfi::{LengthUnit, Registry};
use std::cell::{RefCell, UnsafeCell};
use std::ffi::{CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread::ThreadId;

const MAGIC: u64 = 0x7266_6374_7830_3031; // "rfctx001"

struct PropC {
    doc: CString,
    enum_atoms: Vec<RfAtom>,
}

struct TypeC {
    doc: CString,
    props: Vec<PropC>,
}

struct CContext {
    magic: u64,
    owner: ThreadId,
    ui: UnsafeCell<Ui>,
    remote: Remote,
    registry: Arc<Registry>,
    types: Vec<TypeC>,
}

// Only the owner thread touches `ui`; everything else is thread safe.
unsafe impl Sync for CContext {}
unsafe impl Send for CContext {}

impl CContext {
    fn is_owner(&self) -> bool {
        std::thread::current().id() == self.owner
    }
    /// Only call after `is_owner()`.
    #[allow(clippy::mut_from_ref)]
    unsafe fn ui(&self) -> &mut Ui {
        unsafe { &mut *self.ui.get() }
    }
}

thread_local! {
    /// Open transactions of this thread, per context.
    static TX: RefCell<Vec<(usize, renderfi::Transaction)>> = const { RefCell::new(Vec::new()) };
}

fn err(e: &Error) -> RfResult {
    match e {
        Error::InvalidArgument(_) => RF_ERROR_INVALID_ARGUMENT,
        Error::InvalidHandle => RF_ERROR_INVALID_HANDLE,
        Error::WrongThread => RF_ERROR_WRONG_THREAD,
        Error::UnknownType => RF_ERROR_UNKNOWN_TYPE,
        Error::UnknownProperty => RF_ERROR_UNKNOWN_PROPERTY,
        Error::TypeMismatch { .. } => RF_ERROR_TYPE_MISMATCH,
        Error::ReadOnly => RF_ERROR_READ_ONLY,
        Error::Cycle => RF_ERROR_CYCLE,
    }
}

fn guard(f: impl FnOnce() -> RfResult) -> RfResult {
    catch_unwind(AssertUnwindSafe(f)).unwrap_or(RF_ERROR_INTERNAL)
}

unsafe fn ctx_ref<'a>(c: RfContext) -> Option<&'a CContext> {
    let p = c as *const CContext;
    if p.is_null() {
        return None;
    }
    let r = unsafe { &*p };
    (r.magic == MAGIC).then_some(r)
}

unsafe fn str_arg<'a>(p: *const c_char, len: usize) -> Option<&'a str> {
    if p.is_null() {
        return if len == 0 { Some("") } else { None };
    }
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(p as *const u8, len) }).ok()
}

fn value_from_c(v: &RfValue) -> Option<Value> {
    Some(match v.r#type {
        RF_VALUE_TYPE_NULL => Value::Null,
        RF_VALUE_TYPE_BOOL => Value::Bool(v.integer != 0),
        RF_VALUE_TYPE_INT => Value::Int(v.integer),
        RF_VALUE_TYPE_FLOAT => Value::Float(v.number[0]),
        RF_VALUE_TYPE_STRING => Value::from(unsafe { str_arg(v.string, v.stringLength) }?),
        RF_VALUE_TYPE_COLOR => Value::Color(v.integer as u32),
        RF_VALUE_TYPE_LENGTH => Value::Length(match v.unit {
            RF_LENGTH_UNIT_PX => Length::px(v.number[0] as f32),
            RF_LENGTH_UNIT_PERCENT => Length::percent(v.number[0] as f32),
            RF_LENGTH_UNIT_AUTO => Length::AUTO,
            _ => return None,
        }),
        RF_VALUE_TYPE_EDGES => Value::Edges([v.number[0] as f32, v.number[1] as f32, v.number[2] as f32, v.number[3] as f32]),
        RF_VALUE_TYPE_ATOM => Value::Atom(Atom(v.integer as u32)),
        RF_VALUE_TYPE_NODE => Value::Node(NodeId(v.integer as u64)),
        _ => return None,
    })
}

fn empty_value() -> RfValue {
    RfValue {
        r#type: RF_VALUE_TYPE_NULL,
        unit: RF_LENGTH_UNIT_PX,
        integer: 0,
        number: [0.0; 4],
        string: std::ptr::null(),
        stringLength: 0,
    }
}

/// The string pointer borrows from `v`'s Arc, which must be kept alive by its owner (node or registry).
fn value_to_c(v: &Value) -> RfValue {
    let mut o = empty_value();
    match v {
        Value::Null => {}
        Value::Bool(b) => {
            o.r#type = RF_VALUE_TYPE_BOOL;
            o.integer = *b as i64;
        }
        Value::Int(i) => {
            o.r#type = RF_VALUE_TYPE_INT;
            o.integer = *i;
        }
        Value::Float(f) => {
            o.r#type = RF_VALUE_TYPE_FLOAT;
            o.number[0] = *f;
        }
        Value::String(s) => {
            o.r#type = RF_VALUE_TYPE_STRING;
            o.string = s.as_ptr() as *const c_char;
            o.stringLength = s.len();
        }
        Value::Color(c) => {
            o.r#type = RF_VALUE_TYPE_COLOR;
            o.integer = *c as i64;
        }
        Value::Length(l) => {
            o.r#type = RF_VALUE_TYPE_LENGTH;
            o.number[0] = l.value as f64;
            o.unit = match l.unit {
                LengthUnit::Px => RF_LENGTH_UNIT_PX,
                LengthUnit::Percent => RF_LENGTH_UNIT_PERCENT,
                LengthUnit::Auto => RF_LENGTH_UNIT_AUTO,
            };
        }
        Value::Edges(e) => {
            o.r#type = RF_VALUE_TYPE_EDGES;
            for (n, v) in o.number.iter_mut().zip(e) {
                *n = *v as f64;
            }
        }
        Value::Atom(a) => {
            o.r#type = RF_VALUE_TYPE_ATOM;
            o.integer = a.0 as i64;
        }
        Value::Node(n) => {
            o.r#type = RF_VALUE_TYPE_NODE;
            o.integer = n.0 as i64;
        }
    }
    o
}

fn kind_to_c(k: &Kind) -> RfValueType {
    match k {
        Kind::Bool => RF_VALUE_TYPE_BOOL,
        Kind::Int => RF_VALUE_TYPE_INT,
        Kind::Float => RF_VALUE_TYPE_FLOAT,
        Kind::String => RF_VALUE_TYPE_STRING,
        Kind::Color => RF_VALUE_TYPE_COLOR,
        Kind::Length => RF_VALUE_TYPE_LENGTH,
        Kind::Edges => RF_VALUE_TYPE_EDGES,
        Kind::Enum(_) => RF_VALUE_TYPE_ATOM,
    }
}

/// Route one change: into this thread's open transaction, directly (owner), or queued.
fn submit(c: &CContext, op: Op) -> RfResult {
    let key = c as *const CContext as usize;
    let mut op = Some(op);
    let in_tx = TX.with(|t| {
        if let Some((_, tx)) = t.borrow_mut().iter_mut().find(|(k, _)| *k == key) {
            tx.push(op.take().unwrap());
            true
        } else {
            false
        }
    });
    if in_tx {
        return RF_SUCCESS;
    }
    let op = op.unwrap();
    if c.is_owner() {
        let ui = unsafe { c.ui() };
        let mut tx = ui.context().transaction();
        tx.push(op);
        match ui.context_mut().commit(tx) {
            Ok(()) => RF_SUCCESS,
            Err(e) => err(&e.error),
        }
    } else {
        c.remote.submit(op);
        RF_QUEUED
    }
}

// ---- exported functions ----------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn rfGetApiVersion() -> u32 {
    RF_HEADER_VERSION
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateContext(pCreateInfo: *const RfContextCreateInfo, pContext: *mut RfContext) -> RfResult {
    guard(|| {
        if pCreateInfo.is_null() || pContext.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let info = unsafe { &*pCreateInfo };
        if info.sType != RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        // same major version; minor versions are backwards compatible
        if info.apiVersion >> 22 != RF_HEADER_VERSION >> 22 || info.apiVersion > RF_HEADER_VERSION {
            return RF_ERROR_INCOMPATIBLE_VERSION;
        }
        let mut ui = Ui::with_threads(info.workerThreads);
        if info.loadDefaultFonts == 0 {
            *ui.fonts_mut() = renderfi::FontCollection::new();
        }
        let registry = ui.context().registry_snapshot();
        let types = registry
            .ids()
            .map(|id| {
                let t = registry.get(id).unwrap();
                TypeC {
                    doc: CString::new(t.doc.replace('\0', "")).unwrap(),
                    props: t
                        .props
                        .iter()
                        .map(|p| PropC {
                            doc: CString::new(p.doc.replace('\0', "")).unwrap(),
                            enum_atoms: match &p.kind {
                                Kind::Enum(v) => v.iter().map(|a| a.0).collect(),
                                _ => Vec::new(),
                            },
                        })
                        .collect(),
                }
            })
            .collect();
        let remote = ui.remote();
        let c = Box::new(CContext {
            magic: MAGIC,
            owner: std::thread::current().id(),
            ui: UnsafeCell::new(ui),
            remote,
            registry,
            types,
        });
        unsafe { *pContext = Box::into_raw(c) as RfContext };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyContext(context: RfContext) {
    let _ = guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if !c.is_owner() {
            return RF_ERROR_WRONG_THREAD;
        }
        let p = context as *mut CContext;
        unsafe {
            (*p).magic = 0;
            drop(Box::from_raw(p));
        }
        RF_SUCCESS
    });
}

static SCHEMA: &str = include_str!("../../../docs/api.json");

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetSchemaJson(_context: RfContext, pJson: *mut *const c_char, pLength: *mut usize) -> RfResult {
    if pJson.is_null() || pLength.is_null() {
        return RF_ERROR_INVALID_ARGUMENT;
    }
    unsafe {
        *pJson = SCHEMA.as_ptr() as *const c_char;
        *pLength = SCHEMA.len();
    }
    RF_SUCCESS
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfIntern(context: RfContext, name: *const c_char, nameLength: usize) -> RfAtom {
    let r = catch_unwind(AssertUnwindSafe(|| {
        let c = unsafe { ctx_ref(context) }?;
        let s = unsafe { str_arg(name, nameLength) }?;
        Some(c.remote.intern(s).0)
    }));
    r.ok().flatten().unwrap_or(0)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetAtomName(context: RfContext, atom: RfAtom, pName: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pName.is_null() || pLength.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        match c.remote.atom_name(Atom(atom)) {
            // Interned strings are never freed, so the pointer outlives this Arc clone.
            Some(s) => unsafe {
                *pName = s.as_ptr() as *const c_char;
                *pLength = s.len();
                RF_SUCCESS
            },
            None => RF_ERROR_INVALID_ARGUMENT,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnumerateTypes(context: RfContext, pCount: *mut u32, pTypes: *mut RfTypeId) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pCount.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let total = c.registry.len() as u32;
        if pTypes.is_null() {
            unsafe { *pCount = total };
            return RF_SUCCESS;
        }
        let cap = unsafe { *pCount };
        let n = cap.min(total);
        for i in 0..n {
            unsafe { *pTypes.add(i as usize) = i + 1 };
        }
        unsafe { *pCount = n };
        if n < total { RF_INCOMPLETE } else { RF_SUCCESS }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFindType(context: RfContext, name: RfAtom, pType: *mut RfTypeId) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pType.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        match c.registry.find(Atom(name)) {
            Some(t) => {
                unsafe { *pType = t.0 };
                RF_SUCCESS
            }
            None => RF_ERROR_UNKNOWN_TYPE,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetTypeInfo(context: RfContext, r#type: RfTypeId, pInfo: *mut RfTypeInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pInfo.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let Some(t) = c.registry.get(TypeId(r#type)) else { return RF_ERROR_UNKNOWN_TYPE };
        let tc = &c.types[r#type as usize - 1];
        unsafe {
            *pInfo = RfTypeInfo {
                sType: RF_STRUCTURE_TYPE_TYPE_INFO,
                pNext: std::ptr::null(),
                name: t.name.0,
                base: t.base.map_or(0, |b| b.0),
                propertyCount: t.props.len() as u32,
                doc: tc.doc.as_ptr(),
            };
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetPropertyInfo(context: RfContext, r#type: RfTypeId, index: u32, pInfo: *mut RfPropertyInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pInfo.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let Some(t) = c.registry.get(TypeId(r#type)) else { return RF_ERROR_UNKNOWN_TYPE };
        let Some(p) = t.props.get(index as usize) else { return RF_ERROR_INVALID_ARGUMENT };
        let pc = &c.types[r#type as usize - 1].props[index as usize];
        unsafe {
            *pInfo = RfPropertyInfo {
                sType: RF_STRUCTURE_TYPE_PROPERTY_INFO,
                pNext: std::ptr::null(),
                name: p.name.0,
                valueType: kind_to_c(&p.kind),
                flags: p.flags,
                defaultValue: value_to_c(&p.default),
                pEnumValues: if pc.enum_atoms.is_empty() { std::ptr::null() } else { pc.enum_atoms.as_ptr() },
                enumValueCount: pc.enum_atoms.len() as u32,
                doc: pc.doc.as_ptr(),
            };
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfBeginTransaction(context: RfContext) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        let key = c as *const CContext as usize;
        TX.with(|t| {
            let mut t = t.borrow_mut();
            if t.iter().any(|(k, _)| *k == key) {
                return RF_ERROR_INVALID_ARGUMENT; // already open (no nesting)
            }
            t.push((key, c.remote.transaction()));
            RF_SUCCESS
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCommitTransaction(context: RfContext) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        let key = c as *const CContext as usize;
        let tx = TX.with(|t| {
            let mut t = t.borrow_mut();
            let i = t.iter().position(|(k, _)| *k == key)?;
            Some(t.swap_remove(i).1)
        });
        let Some(tx) = tx else { return RF_ERROR_INVALID_ARGUMENT };
        if c.is_owner() {
            match unsafe { c.ui() }.context_mut().commit(tx) {
                Ok(()) => RF_SUCCESS,
                Err(e) => err(&e.error),
            }
        } else {
            tx.commit();
            RF_QUEUED
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateNode(context: RfContext, typeName: RfAtom, pNode: *mut RfNode) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pNode.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        if c.registry.find(Atom(typeName)).is_none() {
            return RF_ERROR_UNKNOWN_TYPE;
        }
        // reserve the id now so it is usable immediately, wherever the op goes
        let mut tmp = c.remote.transaction();
        let id = tmp.create(Atom(typeName));
        let op = tmp.into_ops().pop().unwrap();
        unsafe { *pNode = id.0 };
        submit(c, op)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyNode(context: RfContext, node: RfNode) -> RfResult {
    guard(|| match unsafe { ctx_ref(context) } {
        Some(c) => submit(c, Op::Destroy(NodeId(node))),
        None => RF_ERROR_INVALID_HANDLE,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAppendChild(context: RfContext, parent: RfNode, child: RfNode) -> RfResult {
    guard(|| match unsafe { ctx_ref(context) } {
        Some(c) => submit(c, Op::Append { parent: NodeId(parent), child: NodeId(child) }),
        None => RF_ERROR_INVALID_HANDLE,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDetachNode(context: RfContext, node: RfNode) -> RfResult {
    guard(|| match unsafe { ctx_ref(context) } {
        Some(c) => submit(c, Op::Detach(NodeId(node))),
        None => RF_ERROR_INVALID_HANDLE,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetRoot(context: RfContext, node: RfNode) -> RfResult {
    guard(|| match unsafe { ctx_ref(context) } {
        Some(c) => submit(c, Op::SetRoot(NodeId(node))),
        None => RF_ERROR_INVALID_HANDLE,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetProperty(context: RfContext, node: RfNode, property: RfAtom, pValue: *const RfValue) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if pValue.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let Some(value) = value_from_c(unsafe { &*pValue }) else { return RF_ERROR_INVALID_ARGUMENT };
        submit(c, Op::Set { node: NodeId(node), prop: Atom(property), value })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetProperty(context: RfContext, node: RfNode, property: RfAtom, pValue: *mut RfValue) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if !c.is_owner() {
            return RF_ERROR_WRONG_THREAD;
        }
        if pValue.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let ui = unsafe { c.ui() };
        let ctx = ui.context();
        let id = NodeId(node);
        let Some(n) = ctx.node(id) else { return RF_ERROR_INVALID_HANDLE };
        let Some(t) = ctx.registry().get(n.ty) else { return RF_ERROR_UNKNOWN_TYPE };
        let Some(p) = t.property(Atom(property)) else { return RF_ERROR_UNKNOWN_PROPERTY };
        // borrow from the node (or the registry default) so string pointers stay valid
        let v = n.get_set(Atom(property)).unwrap_or(&p.default);
        unsafe { *pValue = value_to_c(v) };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUpdate(context: RfContext, width: f32, height: f32) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if !c.is_owner() {
            return RF_ERROR_WRONG_THREAD;
        }
        if !(width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0) {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        unsafe { c.ui() }.update(width, height);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetLayout(context: RfContext, node: RfNode, pRect: *mut RfRect) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if !c.is_owner() {
            return RF_ERROR_WRONG_THREAD;
        }
        if pRect.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        match unsafe { c.ui() }.layout(NodeId(node)) {
            Some(l) => {
                unsafe { *pRect = RfRect { x: l.rect.x, y: l.rect.y, width: l.rect.width, height: l.rect.height } };
                RF_SUCCESS
            }
            None => RF_ERROR_INVALID_HANDLE,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRenderToPng(context: RfContext, pInfo: *const RfRenderToPngInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return RF_ERROR_INVALID_HANDLE };
        if !c.is_owner() {
            return RF_ERROR_WRONG_THREAD;
        }
        if pInfo.is_null() {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let info = unsafe { &*pInfo };
        if info.sType != RF_STRUCTURE_TYPE_RENDER_TO_PNG_INFO
            || info.width == 0
            || info.height == 0
            || info.width > 16384
            || info.height > 16384
            || !(info.scale > 0.0 && info.scale <= 8.0)
        {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let Some(path) = (unsafe { str_arg(info.path, info.pathLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        match unsafe { c.ui() }.render_to_png(path.as_ref(), info.width, info.height, info.scale) {
            Ok(_) => RF_SUCCESS,
            Err(_) => RF_ERROR_IO,
        }
    })
}

// The compiler rejects the build if any function above differs from the spec.
crate::rf_check_signatures!();

// Keep `c_void` referenced for the generated module on all configurations.
#[allow(dead_code)]
fn _unused(_: *const c_void) {}
