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

mod app;
mod batch;
mod create;
mod credentials;
#[cfg(feature = "code-editor")]
mod code;
#[cfg(feature = "tools")]
mod check;
#[cfg(feature = "widgets")]
mod grid;
#[cfg(feature = "widgets")]
mod tree;
#[cfg(feature = "widgets")]
mod dock;
#[cfg(feature = "widgets")]
mod kit;
#[cfg(feature = "widgets")]
mod math;
#[cfg(feature = "widgets")]
mod terminal;
pub mod generated;
mod lifecycle;
#[cfg(feature = "net")]
mod net;
#[cfg(not(feature = "net"))]
#[path = "no_net.rs"]
mod net;
mod cancel;
mod intl;
mod observe;
#[cfg(feature = "router")]
mod router;
#[cfg(not(feature = "router"))]
#[path = "no_router.rs"]
mod router;
#[cfg(feature = "lsp")]
mod lsp;
#[cfg(not(feature = "lsp"))]
#[path = "no_lsp.rs"]
mod lsp;
mod defer;
mod native;
#[cfg(feature = "node-graph")]
mod nodegraph;
mod owner;
mod plugin;
mod providers;
mod reads;
mod scene;
mod schema;
mod signals;
mod script;
#[cfg(feature = "contenteditable")]
mod rich;
#[cfg(feature = "store")]
mod store;
mod undo;
#[cfg(test)]
mod panic_tests;
#[cfg(test)]
mod native_contract_tests;

use generated::*;
use renderfi::{Action, Atom, Error, Input, Key, Kind, Length, Modifiers, NodeId, Op, PointerButton, PointerEvent, PointerKind, PointerPhase, Remote, TypeId, Ui, Value};
use renderfi::{ScrollAlign, ScrollBehavior, ScrollIntoView, ScrollOptions, ScrollPhase, ScrollSource};
use renderfi::{MotionChannel, MotionInfo, MotionKind, PinchPhase};
use std::collections::VecDeque;
use renderfi::LengthUnit;
use std::cell::{Cell, RefCell, UnsafeCell};
use std::ffi::{CString, c_char, c_void};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::thread::ThreadId;

/// rf-widgets of a context (rfEnableWidgets).
#[cfg(feature = "widgets")]
type Widgets = rf_widgets::Widgets;
/// Without the `widgets` feature a context never has widgets.
#[cfg(not(feature = "widgets"))]
type Widgets = no_widgets::NoWidgets;
#[cfg(not(feature = "widgets"))]
mod no_widgets;

const MAGIC: u64 = 0x7266_6374_7830_3031; // "rfctx001"

struct PropC {
    doc: CString,
    enum_atoms: Vec<RfAtom>,
}

/// What the reflection functions hand out pointers into, per type.
struct TypeC {
    /// Keeps the default values (their strings) alive.
    info: Arc<renderfi::TypeInfo>,
    doc: CString,
    props: Vec<PropC>,
    /// The doc strings of the events.
    event_docs: Vec<CString>,
}

/// A doc string as C wants it (NUL terminated).
fn c_doc(s: &str) -> CString {
    CString::new(s.replace('\0', "")).unwrap()
}

impl TypeC {
    fn new(info: &Arc<renderfi::TypeInfo>) -> Box<TypeC> {
        Box::new(TypeC {
            info: info.clone(),
            doc: c_doc(&info.doc),
            event_docs: info.events.iter().map(|e| c_doc(&e.doc)).collect(),
            props: info
                .props
                .iter()
                .map(|p| PropC {
                    doc: c_doc(&p.doc),
                    enum_atoms: match &p.kind {
                        Kind::Enum(v) => v.iter().map(|a| a.0).collect(),
                        _ => Vec::new(),
                    },
                })
                .collect(),
        })
    }
}

/// The C view of the type registry, kept in step with the registry all
/// threads share (`Remote::registry`). Entries are boxed and never freed
/// while the context lives, so pointers handed out stay valid.
#[derive(Default)]
#[allow(clippy::vec_box)] // boxed so that the entries never move
struct TypeTable {
    /// By type id - 1.
    types: Vec<Box<TypeC>>,
    /// Entries of types that were registered again.
    retired: Vec<Box<TypeC>>,
}

struct CContext {
    magic: u64,
    owner: ThreadId,
    ui: UnsafeCell<Ui>,
    remote: Remote,
    types: std::sync::RwLock<TypeTable>,
    /// Owner thread only: actions waiting for rfNextAction, and the ones
    /// rfNextAction returned since the last input or update. The C side
    /// may still read their strings, so they are kept until then
    /// (`forget_returned_actions`).
    actions: UnsafeCell<(VecDeque<Action>, Vec<Action>)>,
    /// Owner thread only: the text returned by the last dump call.
    dump: UnsafeCell<String>,
    /// Owner thread only: the text returned by the last rfFormat.
    #[cfg_attr(not(feature = "intl"), allow(dead_code))]
    format: UnsafeCell<String>,
    /// Writes of signals from other threads (signals.rs).
    signal_sender: renderfi::SignalSender,
    /// Owner thread only: the change returned by the last rfNextSignalChange
    /// (it keeps the strings alive).
    signal_change: UnsafeCell<Option<renderfi::SignalChange>>,
    /// Owner thread only: the MIME type returned by the last rfAcceptDrop.
    drop_accept: UnsafeCell<String>,
    /// Owner thread only: the text returned by the last rfGetText or rfGetTextContent.
    text: UnsafeCell<String>,
    /// Owner thread only: the bytes of the last rfRenderToImage into memory.
    #[cfg_attr(not(feature = "cpu-renderer"), allow(dead_code))]
    image: UnsafeCell<Vec<u8>>,
    /// Owner thread only: the value of the last rfGetComputedValue (it keeps the string alive).
    computed: UnsafeCell<Value>,
    /// Node life-cycle for script hosts (lifecycle.rs). Owner thread only,
    /// and never touched through `ui`, so engine callbacks may use it.
    life: UnsafeCell<lifecycle::Life>,
    /// Engine callbacks running now (native widgets, the destroy callback).
    /// While it is not 0 the UI is in use: owner calls return RF_ERROR_BUSY
    /// and tree changes are queued.
    busy: Arc<std::sync::atomic::AtomicU32>,
    /// rf-widgets, after rfEnableWidgets. Owner thread only.
    widgets: UnsafeCell<Option<Box<Widgets>>>,
    /// rfDestroyContext was called. Inside a callback of the context the
    /// destroy waits until the context is free (defer.rs).
    dying: std::cell::Cell<bool>,
    /// The window that shows this context (app.rs), or null.
    window: std::cell::Cell<*mut app::CWindow>,
    /// Owners, diagnostics and timers (owner.rs). Owner thread only, and
    /// never touched through `ui`, so engine callbacks may use it.
    plugins: UnsafeCell<owner::Plugins>,
    /// Meshes and CPU-drawn 3D targets (scene.rs). Owner thread only.
    scenes: UnsafeCell<scene::Scenes>,
    /// Docks and property grid events (dock.rs, kit.rs). Owner thread only.
    #[cfg(feature = "widgets")]
    kit: UnsafeCell<kit::Kit>,
    /// The undo stack (undo.rs). Owner thread only.
    undo: UnsafeCell<undo::Undo>,
    /// Events and kept values of the data grids (grid.rs). Owner thread only.
    #[cfg(feature = "widgets")]
    grids: UnsafeCell<grid::Grids>,
    /// Script sections: their owners and diagnostics (script.rs). Owner
    /// thread only, and never touched through `ui`.
    scripts: UnsafeCell<script::Scripts>,
    /// Not null while a script host's callback runs: the `Ui` the engine
    /// handed to the host. Owner functions called from the callback use it
    /// (script.rs).
    ui_now: std::cell::Cell<*mut Ui>,
    /// Live queries shown in this context (store.rs). Owner thread only.
    #[cfg(feature = "store")]
    store_views: UnsafeCell<store::Views>,
}

// Only the owner thread touches `ui`; everything else is thread safe.
unsafe impl Sync for CContext {}
unsafe impl Send for CContext {}

impl CContext {
    fn is_owner(&self) -> bool {
        std::thread::current().id() == self.owner
    }
    /// Inside a native widget callback?
    fn is_busy(&self) -> bool {
        self.busy.load(std::sync::atomic::Ordering::Relaxed) != 0
    }
    /// Owner thread: does a library function on the stack work with the
    /// context now? True inside every callback that the context runs
    /// (native widgets, the destroy callback, undo steps) and while the
    /// window that shows it handles events or draws. Then the context must
    /// not be freed (defer.rs).
    fn in_use(&self) -> bool {
        // SAFETY: owner thread; `running` is a `Cell`, and a window clears
        // its pointer in the context before it goes away.
        self.is_busy() || unsafe { (*self.undo.get()).is_running() } || unsafe { self.window.get().as_ref() }.is_some_and(|w| w.in_use())
    }
    /// The strings of the actions that rfNextAction returned are no longer
    /// promised: the next input or update starts.
    fn forget_returned_actions(&self) {
        // SAFETY: owner thread; no reference into the list is alive in Rust.
        unsafe { (*self.actions.get()).1.clear() };
    }
    /// The entry of a type, for the reflection functions. Types registered
    /// since the last call (on the owner thread, in any way) are added
    /// first. The reference is valid as long as the context.
    fn type_c(&self, ty: RfTypeId) -> Option<&TypeC> {
        let registry = self.remote.registry();
        let info = registry.get(TypeId(ty))?;
        let i = ty as usize - 1;
        let fresh = |t: &TypeTable| t.types.get(i).is_some_and(|c| Arc::ptr_eq(&c.info, info));
        if !fresh(&self.types.read().unwrap_or_else(|e| e.into_inner())) {
            let mut t = self.types.write().unwrap_or_else(|e| e.into_inner());
            for id in registry.ids() {
                let (j, info) = (id.0 as usize - 1, registry.get(id)?);
                match t.types.get(j) {
                    Some(c) if Arc::ptr_eq(&c.info, info) => {}
                    Some(_) => {
                        let old = std::mem::replace(&mut t.types[j], TypeC::new(info));
                        t.retired.push(old);
                    }
                    None => t.types.push(TypeC::new(info)),
                }
            }
        }
        let t = self.types.read().unwrap_or_else(|e| e.into_inner());
        let c: *const TypeC = &**t.types.get(i)?;
        // SAFETY: the box is never freed or moved while `self` lives.
        Some(unsafe { &*c })
    }

    /// Only call after `is_owner()`.
    #[allow(clippy::mut_from_ref)]
    unsafe fn ui(&self) -> &mut Ui {
        let now = self.ui_now.get();
        unsafe { &mut *if now.is_null() { self.ui.get() } else { now } }
    }
}

thread_local! {
    /// Message of the last failed call on this thread (rfGetLastError).
    static LAST_ERROR: RefCell<String> = const { RefCell::new(String::new()) };
    /// The call that runs now stored a message (see [`guard`]).
    static ERROR_SET: Cell<bool> = const { Cell::new(false) };
    /// Open transactions of this thread, per context.
    static TX: RefCell<Vec<(usize, renderfi::Transaction)>> = const { RefCell::new(Vec::new()) };
}

/// The result code of a core error. Its text goes to rfGetLastError: it
/// names the node, the type or the property that was wrong.
fn err(e: &Error) -> RfResult {
    fail(error_code(e), e.to_string())
}

fn error_code(e: &Error) -> RfResult {
    match e {
        Error::InvalidArgument(_) => RF_ERROR_INVALID_ARGUMENT,
        Error::InvalidHandle { .. } => RF_ERROR_INVALID_HANDLE,
        Error::WrongThread => RF_ERROR_WRONG_THREAD,
        Error::UnknownType { .. } => RF_ERROR_UNKNOWN_TYPE,
        Error::UnknownProperty { .. } => RF_ERROR_UNKNOWN_PROPERTY,
        Error::TypeMismatch { .. } => RF_ERROR_TYPE_MISMATCH,
        Error::ReadOnly { .. } => RF_ERROR_READ_ONLY,
        Error::Cycle { .. } => RF_ERROR_CYCLE,
    }
}

/// Remember `msg` for rfGetLastError and return `code`.
///
/// The rule for the text: say what was wrong, name the value, say what
/// is allowed or what to do. A person or an agent that reads only this
/// text must be able to fix the call.
fn fail(code: RfResult, msg: impl Into<String>) -> RfResult {
    LAST_ERROR.with(|e| *e.borrow_mut() = msg.into());
    ERROR_SET.with(|s| s.set(true));
    code
}

/// The text of the last error of this thread (rfGetLastError).
fn last_error_text() -> String {
    LAST_ERROR.with(|e| e.borrow().clone())
}

/// The Rust `Ui` of a context, for Rust programs that host plugins through
/// the C API (the language server, tests): they make the context with
/// rfCreateContext, load plugins with rfLoadPlugins, and read the UI with
/// the Rust API. `None` for a handle that is not a live context, off its
/// owner thread, or while a callback of the context runs.
///
/// # Safety
///
/// The reference must not be used across a call of a C API function on
/// the same context (that function uses the `Ui` too).
#[allow(clippy::mut_from_ref)]
pub unsafe fn context_ui<'a>(context: RfContext) -> Option<&'a mut Ui> {
    let c = unsafe { ctx_ref(context) }?;
    (c.is_owner() && !c.is_busy()).then(|| unsafe { c.ui() })
}

/// A pointer argument is NULL (`what` names it: "pInfo", "pText or pLength").
fn null_arg(what: &str) -> RfResult {
    fail(RF_ERROR_INVALID_ARGUMENT, format!("{what} is NULL: pass a valid pointer"))
}

/// A text argument cannot be read.
fn bad_text(what: &str) -> RfResult {
    fail(RF_ERROR_INVALID_ARGUMENT, format!("{what} is not valid text: it is NULL with a length above 0, or it is not UTF-8"))
}

/// An `RfValue` argument cannot be read.
fn bad_value(what: &str) -> RfResult {
    fail(RF_ERROR_INVALID_ARGUMENT, format!("{what} is not a valid RfValue: it is NULL, its type is not an RfValueType, or its string is not UTF-8"))
}

/// The context handle is not a live context.
fn bad_context() -> RfResult {
    fail(RF_ERROR_INVALID_HANDLE, "the context handle is not valid: it is NULL, it was destroyed, or it is not from rfCreateContext")
}

/// A node handle is not a live node of the context.
fn no_node(node: RfNode) -> RfResult {
    err(&Error::InvalidHandle { node: NodeId(node) })
}

/// An owner-thread function was called from another thread.
fn wrong_thread() -> RfResult {
    fail(RF_ERROR_WRONG_THREAD, "this function must run on the thread that made the context (its owner thread); from other threads use the functions marked thread=any, which queue the change")
}

/// The UI is in use by a native widget callback.
fn busy() -> RfResult {
    fail(RF_ERROR_BUSY, describe(RF_ERROR_BUSY))
}

/// No type has this id.
fn no_type(ty: RfTypeId) -> RfResult {
    fail(RF_ERROR_UNKNOWN_TYPE, format!("no type has the id {ty}: use an id from rfFindType, rfGetNodeType or rfEnumerateTypes"))
}

/// No type has this name: the text names it, the closest registered
/// name, and the functions that add types.
#[cold]
fn unknown_type_name(c: &CContext, name: &str) -> RfResult {
    let registry = c.remote.registry();
    let known: Vec<Arc<str>> = registry.ids().filter_map(|t| registry.get(t).and_then(|i| c.remote.atom_name(i.name))).collect();
    let e = Error::unknown_type(name, known.iter().map(|n| &**n));
    fail(RF_ERROR_UNKNOWN_TYPE, format!("{e} (rfRegisterType, rfEnableWidgets and rfLoadComponents add types; rfEnumerateTypes lists them)"))
}

/// What a result code means, for a failure that stored no text of its own.
fn describe(code: RfResult) -> &'static str {
    match code {
        RF_ERROR_INVALID_ARGUMENT => "an argument is not valid: a pointer is NULL, a text is not UTF-8, or a value is out of range; see the function's text in renderfi.h",
        RF_ERROR_INVALID_HANDLE => "a handle is not valid: the context, node, window or object is NULL, was destroyed, or belongs to another context",
        RF_ERROR_WRONG_THREAD => "this function must run on the thread that made the context (its owner thread)",
        RF_ERROR_UNKNOWN_TYPE => "no type with that name or id is registered: check the name, or register the type first (rfRegisterType, rfEnableWidgets, rfLoadComponents)",
        RF_ERROR_UNKNOWN_PROPERTY => "the node's type has no property with that name: rfGetPropertyInfo lists the properties of a type",
        RF_ERROR_TYPE_MISMATCH => "the value does not fit the property's type: rfGetPropertyInfo gives the type of a property",
        RF_ERROR_INCOMPATIBLE_VERSION => "the library does not support the API version that was asked for: build against the header of this library (rfGetApiVersion)",
        RF_ERROR_IO => "a file could not be read or written: check the path and the access rights",
        RF_ERROR_CYCLE => "the operation would make a node its own ancestor: detach the node first, or pick another parent",
        RF_ERROR_READ_ONLY => "the property is set by the library and cannot be changed by the app",
        RF_ERROR_INTERNAL => "an internal error of the library (a bug): the call was stopped and the context may be in an unknown state",
        RF_ERROR_PARSE => "the text could not be parsed",
        RF_ERROR_BUSY => "called from inside a native widget callback: use the rfWidget functions there, or make the change after the callback returns",
        RF_ERROR_FEATURE_NOT_PRESENT => "the library was built without the feature this function needs: rfGetFeatures says what is in",
        _ => "the call failed",
    }
}

fn fail_diags(d: &[renderfi::Diagnostic]) -> RfResult {
    let msg: Vec<String> = d.iter().map(|d| format!("{}:{}: {}", d.pos.line, d.pos.col, d.message)).collect();
    fail(RF_ERROR_PARSE, msg.join("\n"))
}

/// The UI, for owner-thread functions. Err is the result code to return.
unsafe fn owner_ui<'a>(context: RfContext) -> Result<(&'a CContext, &'a mut Ui), RfResult> {
    let c = unsafe { ctx_ref(context) }.ok_or_else(bad_context)?;
    if !c.is_owner() {
        return Err(wrong_thread());
    }
    if c.is_busy() {
        return Err(fail(RF_ERROR_BUSY, "called from inside a native widget callback: use the rfWidget functions"));
    }
    Ok((c, unsafe { c.ui() }))
}

/// Run the body of an API function. This is the one place that keeps
/// the two rules of rfGetLastError, for every function that uses it:
///
/// - A call that fails always leaves a text. When the body stored none
///   (a bare `return RF_ERROR_...`), the text says what the code means.
///   So the text is never the one of an earlier call.
/// - A call that succeeds does not touch the text.
///
/// A panic in the body is caught: the call returns RF_ERROR_INTERNAL and
/// the text has the panic's message.
///
/// Every exported function starts with `guard` or [`guard_or`], so that
/// no panic crosses the C boundary (that ends the process). rf-gen checks
/// it.
///
/// When the call returns, the objects whose destroy call had to wait for
/// it are destroyed (defer.rs).
fn guard(f: impl FnOnce() -> RfResult) -> RfResult {
    let _call = defer::Call::enter();
    let outer = ERROR_SET.with(|s| s.replace(false));
    let result = guard_or(RF_ERROR_INTERNAL, f);
    if result < 0 && !ERROR_SET.with(Cell::get) {
        fail(result, describe(result));
    }
    // (an outer call that failed before this one keeps its mark)
    ERROR_SET.with(|s| s.set(outer || result < 0));
    result
}

/// [`guard`] for a function that returns no result code: it gives
/// `fallback` when the body panics, and the text has the panic's message.
/// It keeps no rule of the error text besides that.
fn guard_or<T>(fallback: T, f: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(|| {
        #[cfg(test)]
        panic_tests::maybe_panic();
        f()
    })) {
        Ok(v) => v,
        Err(panic) => {
            let why = panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str)).unwrap_or("unknown panic");
            fail(RF_ERROR_INTERNAL, format!("{}: {why}", describe(RF_ERROR_INTERNAL)));
            fallback
        }
    }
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
    std::str::from_utf8(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), len) }).ok()
}

/// The length units after `calc`, with their C values (in the order of the C enum).
const RELATIVE_UNITS: [(LengthUnit, RfLengthUnit); 22] = [
    (LengthUnit::Em, RF_LENGTH_UNIT_EM),
    (LengthUnit::Rem, RF_LENGTH_UNIT_REM),
    (LengthUnit::Vw, RF_LENGTH_UNIT_VW),
    (LengthUnit::Vh, RF_LENGTH_UNIT_VH),
    (LengthUnit::Vmin, RF_LENGTH_UNIT_VMIN),
    (LengthUnit::Vmax, RF_LENGTH_UNIT_VMAX),
    (LengthUnit::Ch, RF_LENGTH_UNIT_CH),
    (LengthUnit::Ex, RF_LENGTH_UNIT_EX),
    (LengthUnit::Expr, RF_LENGTH_UNIT_EXPR),
    (LengthUnit::MinContent, RF_LENGTH_UNIT_MIN_CONTENT),
    (LengthUnit::MaxContent, RF_LENGTH_UNIT_MAX_CONTENT),
    (LengthUnit::FitContent, RF_LENGTH_UNIT_FIT_CONTENT),
    (LengthUnit::Cqw, RF_LENGTH_UNIT_CQW),
    (LengthUnit::Cqh, RF_LENGTH_UNIT_CQH),
    (LengthUnit::Cqi, RF_LENGTH_UNIT_CQI),
    (LengthUnit::Cqb, RF_LENGTH_UNIT_CQB),
    (LengthUnit::Cqmin, RF_LENGTH_UNIT_CQMIN),
    (LengthUnit::Cqmax, RF_LENGTH_UNIT_CQMAX),
    (LengthUnit::Lh, RF_LENGTH_UNIT_LH),
    (LengthUnit::Rlh, RF_LENGTH_UNIT_RLH),
    (LengthUnit::Cap, RF_LENGTH_UNIT_CAP),
    (LengthUnit::Ic, RF_LENGTH_UNIT_IC),
];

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
            RF_LENGTH_UNIT_CALC => Length::calc(v.number[0] as f32, v.number[1] as f32),
            unit @ RF_LENGTH_UNIT_EM..=RF_LENGTH_UNIT_IC => Length { value: v.number[0] as f32, unit: RELATIVE_UNITS[(unit - RF_LENGTH_UNIT_EM) as usize].0, offset: 0.0 },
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
            o.number[1] = l.offset as f64;
            o.unit = match l.unit {
                LengthUnit::Px => RF_LENGTH_UNIT_PX,
                LengthUnit::Percent => RF_LENGTH_UNIT_PERCENT,
                LengthUnit::Auto => RF_LENGTH_UNIT_AUTO,
                LengthUnit::Calc => RF_LENGTH_UNIT_CALC,
                unit => RELATIVE_UNITS.iter().find(|(u, _)| *u == unit).map_or(RF_LENGTH_UNIT_AUTO, |(_, c)| *c),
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

/// The kind of a value type, for all but ATOM (an enum needs its keywords) and NULL.
fn kind_from_c(t: RfValueType) -> Option<Kind> {
    Some(match t {
        RF_VALUE_TYPE_BOOL => Kind::Bool,
        RF_VALUE_TYPE_INT => Kind::Int,
        RF_VALUE_TYPE_FLOAT => Kind::Float,
        RF_VALUE_TYPE_STRING => Kind::String,
        RF_VALUE_TYPE_COLOR => Kind::Color,
        RF_VALUE_TYPE_LENGTH => Kind::Length,
        RF_VALUE_TYPE_EDGES => Kind::Edges,
        _ => return None,
    })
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
    submit_ops(c, std::iter::once(op)).unwrap_or_else(|e| err(&e.error))
}

/// Route changes as one transaction, like `submit`. Err: the op that
/// failed on the owner thread (the ones before it stay applied).
fn submit_ops(c: &CContext, ops: impl IntoIterator<Item = Op>) -> Result<RfResult, renderfi::OpError> {
    let key = c as *const CContext as usize;
    let mut ops = Some(ops);
    let in_tx = TX.with(|t| {
        if let Some((_, tx)) = t.borrow_mut().iter_mut().find(|(k, _)| *k == key) {
            ops.take().unwrap().into_iter().for_each(|op| tx.push(op));
            true
        } else {
            false
        }
    });
    if in_tx {
        return Ok(RF_SUCCESS);
    }
    let ops = ops.unwrap();
    // inside a widget callback the tree is in use: queue, like another thread
    if c.is_owner() && !c.is_busy() {
        // in order, stopping at the first failure, like a committed transaction
        let ctx = unsafe { c.ui() }.context_mut();
        for (index, op) in ops.into_iter().enumerate() {
            if let Err(error) = ctx.apply_op(&op) {
                return Err(renderfi::OpError { op, error, index });
            }
        }
        Ok(RF_SUCCESS)
    } else {
        let mut tx = c.remote.transaction();
        ops.into_iter().for_each(|op| tx.push(op));
        tx.commit();
        Ok(RF_QUEUED)
    }
}

/// One input event for a context: through rf-widgets when they are on
/// (rfEnableWidgets), else straight to the UI. Returns the app's actions.
fn ui_input(c: &CContext, ui: &mut Ui, input: Input) -> Vec<Action> {
    c.forget_returned_actions();
    let context = c as *const CContext as RfContext;
    // back and forward (Alt+Left, the mouse's side buttons) are the router's
    if let Some(navigated) = router::input(context, ui, &input) {
        return navigated;
    }
    let mut actions = ui_input_actions(c, ui, input);
    router::actions(context, ui, &mut actions); // links navigate
    actions
}

fn ui_input_actions(c: &CContext, ui: &mut Ui, input: Input) -> Vec<Action> {
    match unsafe { &mut *c.widgets.get() } {
        Some(w) => {
            #[allow(unused_mut)]
            let mut actions = w.input(ui, input);
            #[cfg(feature = "widgets")]
            dock::handle(c, ui, &mut actions); // the docks take their own actions
            actions
        }
        None => ui.input(input),
    }
}

/// Before every update of a context (rfUpdate, a window's draw): what the
/// language servers sent goes into their editors.
fn before_update(c: &CContext, ui: &mut Ui) {
    c.forget_returned_actions();
    lsp::update(c as *const CContext as RfContext, ui);
    #[cfg(feature = "store")]
    store::sync_views(c, ui);
}

/// After every update of a context (rfUpdate, a window's draw): the widgets
/// follow the tree, the actions the update made are queued, and the host
/// hears of destroyed nodes. True when the widgets changed something.
fn after_update(c: &CContext, ui: &mut Ui) -> bool {
    let queue = unsafe { &mut (*c.actions.get()).0 };
    let changed = match unsafe { &mut *c.widgets.get() } {
        Some(w) => {
            let changed = w.frame(ui);
            queue.extend(w.take_actions()); // a search field's late change
            #[cfg(feature = "widgets")]
            let changed = dock::frame(c, ui) | changed;
            changed
        }
        None => false,
    };
    // actions made by the update (on-load / on-error of asset files)
    queue.extend(ui.take_actions());
    owner::plugins(c).fire_timers(ui.now(), queue);
    // finished requests and socket messages (rf-net)
    net::update(c as *const CContext as RfContext, ui, queue);
    // late outlets, scroll places, browser moves (rf-router)
    router::update(c as *const CContext as RfContext, ui, queue);
    lifecycle::deliver(c, ui);
    changed
}

// ---- exported functions ----------------------------------------------------

#[unsafe(no_mangle)]
pub extern "C" fn rfGetApiVersion() -> u32 {
    guard_or(0, || {
        RF_HEADER_VERSION
    })
}

/// Can a caller written for `version` use this library? The same major
/// version and an older or equal minor version; while the major version is
/// 0 a minor version may break, so it must be the same.
fn version_supported(version: u32) -> bool {
    let (major, minor) = (version >> 22, (version >> 12) & 0x3FF);
    let (our_major, our_minor) = (RF_HEADER_VERSION >> 22, (RF_HEADER_VERSION >> 12) & 0x3FF);
    major == our_major && if major == 0 { minor == our_minor } else { minor <= our_minor }
}

fn version_text(v: u32) -> String {
    format!("{}.{}.{}", v >> 22, (v >> 12) & 0x3FF, v & 0xFFF)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateContext(pCreateInfo: *const RfContextCreateInfo, pContext: *mut RfContext) -> RfResult {
    guard(|| {
        if pCreateInfo.is_null() || pContext.is_null() {
            return crate::null_arg("pCreateInfo or pContext");
        }
        let info = unsafe { &*pCreateInfo };
        if info.sType != RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        if !version_supported(info.apiVersion) {
            return fail(RF_ERROR_INCOMPATIBLE_VERSION, format!("rfCreateContext: this library is version {}, not compatible with {}", version_text(RF_HEADER_VERSION), version_text(info.apiVersion)));
        }
        let mut ui = Ui::with_threads(info.workerThreads);
        if info.loadDefaultFonts == 0 {
            *ui.fonts_mut() = renderfi::FontCollection::new();
        }
        ui.context_mut().track_destroyed(true); // for the destroy callback (lifecycle.rs)
        router::register(&mut ui); // <routes>, <route>, <outlet>, <nav-link> (rf-router)
        let remote = ui.remote();
        let signal_sender = ui.signal_sender();
        let c = Box::new(CContext {
            magic: MAGIC,
            owner: std::thread::current().id(),
            ui: UnsafeCell::new(ui),
            remote,
            types: Default::default(),
            actions: UnsafeCell::new((VecDeque::new(), Vec::new())),
            dump: UnsafeCell::new(String::new()),
            format: UnsafeCell::new(String::new()),
            signal_sender,
            signal_change: UnsafeCell::new(None),
            drop_accept: UnsafeCell::new(String::new()),
            text: UnsafeCell::new(String::new()),
            image: UnsafeCell::new(Vec::new()),
            computed: UnsafeCell::new(Value::Null),
            life: Default::default(),
            busy: Default::default(),
            widgets: UnsafeCell::new(None),
            dying: std::cell::Cell::new(false),
            window: std::cell::Cell::new(std::ptr::null_mut()),
            plugins: Default::default(),
            scenes: Default::default(),
            #[cfg(feature = "widgets")]
            kit: Default::default(),
            undo: Default::default(),
            #[cfg(feature = "widgets")]
            grids: Default::default(),
            scripts: Default::default(),
            ui_now: std::cell::Cell::new(std::ptr::null_mut()),
            #[cfg(feature = "store")]
            store_views: Default::default(),
        });
        unsafe { *pContext = Box::into_raw(c) as RfContext };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyContext(context: RfContext) {
    let _ = guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        if c.dying.replace(true) {
            return RF_SUCCESS; // asked for already: it is on its way
        }
        let p = context as *mut CContext;
        if c.in_use() {
            // Called from a callback of this context (a native widget, an
            // undo step, the destroy callback) or while its window draws:
            // a function on the stack still works with the context. It is
            // destroyed when that function returns.
            defer::later(defer::Dead::Context(p));
            return RF_SUCCESS;
        }
        // SAFETY: made by rfCreateContext, on its owner thread, not in use.
        unsafe { destroy_context(p) };
        RF_SUCCESS
    });
}

/// Free a context. Owner thread; nothing on the stack uses it.
unsafe fn destroy_context(p: *mut CContext) {
    // SAFETY: see the caller.
    let c = unsafe { &*p };
    c.dying.set(true);
    app::context_destroyed(c); // its window closes
    lifecycle::deliver_all(c, unsafe { c.ui() }); // hosts drop what they keep for the nodes
    lsp::forget(p as RfContext);
    net::forget(p as RfContext);
    router::forget(p as RfContext);
    cancel::forget(p as RfContext);
    #[cfg(feature = "code-editor")]
    code::forget(p as RfContext);
    #[cfg(feature = "widgets")]
    terminal::forget(p as RfContext);
    // an open transaction of this thread dies with the context: a later
    // context at the same address must not get it
    let key = p as usize;
    let _ = TX.try_with(|t| t.borrow_mut().retain(|(k, _)| *k != key));
    unsafe {
        (*p).magic = 0;
        drop(Box::from_raw(p));
    }
}

static SCHEMA: &str = include_str!("../../../docs/api.json");

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetSchemaJson(_context: RfContext, pJson: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        if pJson.is_null() || pLength.is_null() {
            return crate::null_arg("pJson or pLength");
        }
        unsafe {
            *pJson = SCHEMA.as_ptr() as *const c_char;
            *pLength = SCHEMA.len();
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfIntern(context: RfContext, name: *const c_char, nameLength: usize) -> RfAtom {
    guard_or(0, || {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return 0 };
        let Some(s) = (unsafe { str_arg(name, nameLength) }) else { return 0 };
        c.remote.intern(s).0
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetAtomName(context: RfContext, atom: RfAtom, pName: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if pName.is_null() || pLength.is_null() {
            return crate::null_arg("pName or pLength");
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
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        let total = c.remote.registry().len() as u32;
        unsafe { native::write_array(1..total + 1, pCount, pTypes) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRegisterType(context: RfContext, pCreateInfo: *const RfTypeCreateInfo, pType: *mut RfTypeId) -> RfResult {
    guard(|| {
        use renderfi::{Kind, PropDesc};
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(ci) = (unsafe { pCreateInfo.as_ref() }) else { return crate::null_arg("pCreateInfo") };
        if ci.sType != RF_STRUCTURE_TYPE_TYPE_CREATE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: sType must be RF_STRUCTURE_TYPE_TYPE_CREATE_INFO");
        }
        let text = |p: *const c_char, n: usize| unsafe { str_arg(p, n) };
        let slice = |p: *const RfPropertyDesc, n: u32| if n == 0 || p.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(p, n as usize) } };
        let (Some(name), Some(base), Some(doc)) = (text(ci.name, ci.nameLength), text(ci.base, ci.baseLength), text(ci.doc, ci.docLength)) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: name, base and doc must be UTF-8");
        };
        if name.is_empty() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: a type needs a name");
        }
        let mut props = Vec::new();
        for d in slice(ci.pProperties, ci.propertyCount) {
            if d.sType != RF_STRUCTURE_TYPE_PROPERTY_DESC {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: RfPropertyDesc.sType must be RF_STRUCTURE_TYPE_PROPERTY_DESC");
            }
            let (Some(pname), Some(pdoc), Some(words), Some(category)) = (text(d.name, d.nameLength), text(d.doc, d.docLength), text(d.keywords, d.keywordsLength), text(d.category, d.categoryLength)) else {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: property strings must be UTF-8");
            };
            let kind = match (d.valueType, kind_from_c(d.valueType)) {
                (RF_VALUE_TYPE_ATOM, _) => Kind::Enum(words.split('|').map(|w| ui.context().intern(w.trim())).collect()),
                (_, Some(k)) => k,
                _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: unsupported property value type"),
            };
            let Some(default) = value_from_c(&d.defaultValue) else {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: bad default value");
            };
            props.push(PropDesc { name: pname.into(), kind, default, flags: d.flags, doc: pdoc.into(), category: category.into() });
        }
        let fields = if ci.defaultCount == 0 || ci.pDefaults.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(ci.pDefaults, ci.defaultCount as usize) } };
        let mut defaults = Vec::with_capacity(fields.len());
        for f in fields {
            let (Some(fname), Some(v)) = (text(f.name, f.nameLength), value_from_c(&f.value)) else {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: bad default");
            };
            defaults.push((fname, v));
        }
        let descs = if ci.eventCount == 0 || ci.pEvents.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(ci.pEvents, ci.eventCount as usize) } };
        let mut events = Vec::with_capacity(descs.len());
        for e in descs {
            if e.sType != RF_STRUCTURE_TYPE_EVENT_DESC {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: RfEventDesc.sType must be RF_STRUCTURE_TYPE_EVENT_DESC");
            }
            let (Some(ename), Some(handler), Some(edoc)) = (text(e.name, e.nameLength), text(e.handler, e.handlerLength), text(e.doc, e.docLength)) else {
                return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: event strings must be UTF-8");
            };
            let payload = match e.payloadType {
                RF_VALUE_TYPE_NULL => None,
                t => match kind_from_c(t) {
                    Some(k) => Some(k),
                    None => return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: unsupported event payload type"),
                },
            };
            events.push(renderfi::EventDesc { name: ename.into(), handler: handler.into(), payload, doc: edoc.into() });
        }
        let base = if base.is_empty() { "node" } else { base };
        match ui.context_mut().add_type_with_events(name, base, doc, &defaults, props, events) {
            Ok(t) => {
                if let Some(out) = unsafe { pType.as_mut() } {
                    *out = t.0 as RfTypeId;
                }
                owner::track(c, || owner::Reg::Type(t));
                // callbacks chained to pNext: a native widget
                match unsafe { native::find_in_chain::<RfNativeWidgetInfo>(ci.pNext, RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO) } {
                    Some(info) => native::make_native(c, ui, t, name, info),
                    None => RF_SUCCESS,
                }
            }
            Err(e) => fail(err(&e), format!("rfRegisterType '{name}': {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFindType(context: RfContext, name: RfAtom, pType: *mut RfTypeId) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if pType.is_null() {
            return crate::null_arg("pType");
        }
        match c.remote.find_type(Atom(name)) {
            Some(t) => {
                unsafe { *pType = t.0 };
                RF_SUCCESS
            }
            None => unknown_type_name(c, &c.remote.atom_name(Atom(name)).unwrap_or_default()),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetTypeInfo(context: RfContext, r#type: RfTypeId, pInfo: *mut RfTypeInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if pInfo.is_null() {
            return crate::null_arg("pInfo");
        }
        let Some(tc) = c.type_c(r#type) else { return no_type(r#type) };
        let t = &tc.info;
        unsafe {
            *pInfo = RfTypeInfo {
                sType: RF_STRUCTURE_TYPE_TYPE_INFO,
                pNext: std::ptr::null(),
                name: t.name.0,
                base: t.base.map_or(0, |b| b.0),
                propertyCount: t.props.len() as u32,
                doc: tc.doc.as_ptr(),
                eventCount: t.events.len() as u32,
            };
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetPropertyInfo(context: RfContext, r#type: RfTypeId, index: u32, pInfo: *mut RfPropertyInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if pInfo.is_null() {
            return crate::null_arg("pInfo");
        }
        let Some(tc) = c.type_c(r#type) else { return no_type(r#type) };
        let Some(p) = tc.info.props.get(index as usize) else { return RF_ERROR_INVALID_ARGUMENT };
        let pc = &tc.props[index as usize];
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
                category: p.category.0,
            };
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetEventInfo(context: RfContext, r#type: RfTypeId, index: u32, pInfo: *mut RfEventInfo) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        let Some(out) = (unsafe { pInfo.as_mut() }) else { return crate::null_arg("pInfo") };
        let Some(tc) = c.type_c(r#type) else { return no_type(r#type) };
        let Some(e) = tc.info.events.get(index as usize) else { return RF_ERROR_INVALID_ARGUMENT };
        let name = c.remote.atom_name(e.name).unwrap_or_default();
        *out = RfEventInfo {
            sType: RF_STRUCTURE_TYPE_EVENT_INFO,
            pNext: std::ptr::null(),
            name: e.name.0,
            event: action_event_to_c(&name),
            handler: e.handler.0,
            payloadType: e.payload.as_ref().map_or(RF_VALUE_TYPE_NULL, kind_to_c),
            doc: tc.event_docs[index as usize].as_ptr(),
        };
        RF_SUCCESS
    })
}

/// The RfActionEvent of an action event name ("drag-start"); names the
/// engine does not send itself come from native widgets (RF_ACTION_EMIT).
fn action_event_to_c(name: &str) -> RfActionEvent {
    match name {
        "click" => RF_ACTION_CLICK,
        "press" => RF_ACTION_PRESS,
        "release" => RF_ACTION_RELEASE,
        "cancel" => RF_ACTION_CANCEL,
        "change" => RF_ACTION_CHANGE,
        "submit" => RF_ACTION_SUBMIT,
        "drag-start" => RF_ACTION_DRAG_START,
        "drag" => RF_ACTION_DRAG,
        "drag-end" => RF_ACTION_DRAG_END,
        "dismiss" => RF_ACTION_DISMISS,
        "double-click" => RF_ACTION_DOUBLE_CLICK,
        "drag-cancel" => RF_ACTION_DRAG_CANCEL,
        "key" => RF_ACTION_KEY,
        "enter" => RF_ACTION_ENTER,
        "leave" => RF_ACTION_LEAVE,
        "load" => RF_ACTION_LOAD,
        "error" => RF_ACTION_ERROR,
        "drop-enter" => RF_ACTION_DROP_ENTER,
        "drop-leave" => RF_ACTION_DROP_LEAVE,
        "drop" => RF_ACTION_DROP,
        "timer" => RF_ACTION_TIMER,
        "net" => RF_ACTION_NET,
        "navigate" => RF_ACTION_NAVIGATE,
        "pan-start" => RF_ACTION_PAN_START,
        "pan" => RF_ACTION_PAN,
        "pan-end" => RF_ACTION_PAN_END,
        "pan-cancel" => RF_ACTION_PAN_CANCEL,
        "swipe" => RF_ACTION_SWIPE,
        "tap" => RF_ACTION_TAP,
        "double-tap" => RF_ACTION_DOUBLE_TAP,
        "long-press" => RF_ACTION_LONG_PRESS,
        "pinch-start" => RF_ACTION_PINCH_START,
        "pinch" => RF_ACTION_PINCH,
        "pinch-end" => RF_ACTION_PINCH_END,
        "rotate-start" => RF_ACTION_ROTATE_START,
        "rotate" => RF_ACTION_ROTATE,
        "rotate-end" => RF_ACTION_ROTATE_END,
        "motion-end" => RF_ACTION_MOTION_END,
        "resize" => RF_ACTION_RESIZE,
        "intersect" => RF_ACTION_INTERSECT,
        "end-reached" => RF_ACTION_END_REACHED,
        "start-reached" => RF_ACTION_START_REACHED,
        "range" => RF_ACTION_RANGE,
        "beforeinput" => RF_ACTION_BEFORE_INPUT,
        "input" => RF_ACTION_INPUT,
        "selectionchange" => RF_ACTION_SELECTION_CHANGE,
        "animationstart" => RF_ACTION_ANIMATION_START,
        "animationiteration" => RF_ACTION_ANIMATION_ITERATION,
        "animationend" => RF_ACTION_ANIMATION_END,
        "animationcancel" => RF_ACTION_ANIMATION_CANCEL,
        "transitionrun" => RF_ACTION_TRANSITION_RUN,
        "transitionstart" => RF_ACTION_TRANSITION_START,
        "transitionend" => RF_ACTION_TRANSITION_END,
        "transitioncancel" => RF_ACTION_TRANSITION_CANCEL,
        _ => RF_ACTION_EMIT,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfBeginTransaction(context: RfContext) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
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
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        let key = c as *const CContext as usize;
        let tx = TX.with(|t| {
            let mut t = t.borrow_mut();
            let i = t.iter().position(|(k, _)| *k == key)?;
            Some(t.swap_remove(i).1)
        });
        let Some(tx) = tx else { return RF_ERROR_INVALID_ARGUMENT };
        if c.is_owner() && !c.is_busy() {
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
pub unsafe extern "C" fn rfInsertChild(context: RfContext, parent: RfNode, index: u32, child: RfNode) -> RfResult {
    guard(|| match unsafe { ctx_ref(context) } {
        Some(c) => submit(c, Op::Insert { parent: NodeId(parent), index: index as usize, child: NodeId(child) }),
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
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if pValue.is_null() {
            return crate::null_arg("pValue");
        }
        let Some(value) = value_from_c(unsafe { &*pValue }) else { return crate::bad_value("pValue") };
        submit(c, Op::Set { node: NodeId(node), prop: Atom(property), value })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetProperty(context: RfContext, node: RfNode, property: RfAtom, pValue: *mut RfValue) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        if c.is_busy() {
            return busy(); // inside a native widget callback
        }
        if pValue.is_null() {
            return crate::null_arg("pValue");
        }
        let ui = unsafe { c.ui() };
        let ctx = ui.context();
        let id = NodeId(node);
        let found = ctx.node(id).and_then(|n| Some((n, ctx.registry().get(n.ty)?.property(Atom(property))?)));
        let Some((n, p)) = found else {
            // (the core's own read makes the error that names the node or the property)
            return match ctx.get(id, Atom(property)) {
                Err(e) => err(&e),
                Ok(_) => fail(RF_ERROR_UNKNOWN_PROPERTY, "the property is a free attribute (data-*, aria-*): it is kept as text and no type declares it, and rfGetProperty reads only declared properties"),
            };
        };
        // borrow from the node (or the registry default) so string pointers stay valid
        let v = n.get_set(Atom(property)).unwrap_or(&p.default);
        unsafe { *pValue = value_to_c(v) };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUpdate(context: RfContext, width: f32, height: f32) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        if c.is_busy() {
            return busy(); // inside a native widget callback
        }
        if !(width.is_finite() && height.is_finite() && width >= 0.0 && height >= 0.0) {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        if !c.ui_now.get().is_null() {
            return fail(RF_ERROR_BUSY, "rfUpdate was called from inside a callback of the update (a watch, a script host): the update that runs applies the changes");
        }
        let ui = unsafe { c.ui() };
        before_update(c, ui);
        ui.update(width, height);
        after_update(c, ui);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetLayout(context: RfContext, node: RfNode, pRect: *mut RfRect) -> RfResult {
    guard(|| {
        let Some(c) = (unsafe { ctx_ref(context) }) else { return crate::bad_context() };
        if !c.is_owner() {
            return crate::wrong_thread();
        }
        if c.is_busy() {
            return busy(); // inside a native widget callback
        }
        if pRect.is_null() {
            return crate::null_arg("pRect");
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

#[cfg(feature = "cpu-renderer")]
/// The format of the C enum as the Rust one.
fn image_format(f: RfImageFormat) -> Option<renderfi::ImageFormat> {
    use renderfi::ImageFormat as F;
    Some(match f {
        RF_IMAGE_FORMAT_AUTO => F::Auto,
        RF_IMAGE_FORMAT_PNG => F::Png,
        RF_IMAGE_FORMAT_JPEG => F::Jpeg,
        RF_IMAGE_FORMAT_BMP => F::Bmp,
        RF_IMAGE_FORMAT_RAW_RGBA8 => F::RawRgba8,
        _ => return None,
    })
}

#[cfg(feature = "cpu-renderer")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRenderToImage(context: RfContext, pInfo: *const RfRenderToImageInfo, ppData: *mut *const u8, pSize: *mut usize) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pInfo.is_null() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRenderToImage: pInfo is NULL");
        }
        let info = unsafe { &*pInfo };
        if info.sType != RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRenderToImage: sType is not RF_STRUCTURE_TYPE_RENDER_TO_IMAGE_INFO");
        }
        let Some(path) = (unsafe { str_arg(info.path, info.pathLength) }) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRenderToImage: the path is not UTF-8");
        };
        let Some(format) = image_format(info.format) else {
            return fail(RF_ERROR_FEATURE_NOT_PRESENT, format!("rfRenderToImage: {} is not an RfImageFormat this library knows", info.format));
        };
        if path.is_empty() && (ppData.is_null() || pSize.is_null()) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRenderToImage: no path, and ppData or pSize is NULL");
        }
        let options = renderfi::ImageOptions {
            width: info.width,
            height: info.height,
            scale: if info.scale == 0.0 { 1.0 } else { info.scale },
            format,
            quality: if info.quality == 0 { 90 } else { info.quality.min(100) as u8 },
            node: (info.node != 0).then_some(NodeId(info.node)),
            background: (info.useBackground != 0).then_some(info.background),
        };
        let result = if path.is_empty() {
            let bytes = unsafe { &mut *c.image.get() };
            ui.render_to_image(&mut *bytes, &options).map(|_| unsafe {
                *ppData = bytes.as_ptr();
                *pSize = bytes.len();
            })
        } else {
            ui.render_to_image(path, &options).map(|_| ())
        };
        match result {
            Ok(()) => RF_SUCCESS,
            Err(e) => {
                let code = match e.kind() {
                    std::io::ErrorKind::InvalidInput => RF_ERROR_INVALID_ARGUMENT,
                    std::io::ErrorKind::Unsupported => RF_ERROR_FEATURE_NOT_PRESENT,
                    _ => RF_ERROR_IO,
                };
                fail(code, format!("rfRenderToImage: {e}"))
            }
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetLastError(_context: RfContext, pMessage: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard_or(RF_ERROR_INTERNAL, || {
        if pMessage.is_null() || pLength.is_null() {
            return crate::null_arg("pMessage or pLength");
        }
        LAST_ERROR.with(|e| {
            let e = e.borrow();
            unsafe {
                *pMessage = e.as_ptr() as *const c_char;
                *pLength = e.len();
            }
        });
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadMarkup(context: RfContext, source: *const c_char, sourceLength: usize, pRoot: *mut RfNode) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(src), false) = (unsafe { str_arg(source, sourceLength) }, pRoot.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        match ui.load_markup(src) {
            Ok(root) => {
                unsafe { *pRoot = root.0 };
                owner::track(c, || owner::Reg::Node(root));
                RF_SUCCESS
            }
            Err(d) => fail_diags(&d),
        }
    })
}

// ---- asset files ----------------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetAssetBundle(context: RfContext, pBytes: *const u8, byteCount: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pBytes.is_null() {
            return crate::null_arg("pBytes");
        }
        let bytes = unsafe { std::slice::from_raw_parts(pBytes, byteCount) }.to_vec();
        match renderfi::BundleAssets::from_rfb(bytes) {
            Ok(b) => {
                ui.set_assets_or_env(b);
                RF_SUCCESS
            }
            Err(e) => fail(RF_ERROR_PARSE, format!("rfSetAssetBundle: {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetAssetBundleSigned(context: RfContext, pBytes: *const u8, byteCount: usize, pPublicKey: *const u8) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pBytes.is_null() || pPublicKey.is_null() {
            return crate::null_arg("pBytes or pPublicKey");
        }
        let bytes = unsafe { std::slice::from_raw_parts(pBytes, byteCount) }.to_vec();
        let key: [u8; 32] = unsafe { std::slice::from_raw_parts(pPublicKey, 32) }.try_into().expect("32 bytes");
        match renderfi::BundleAssets::from_signed_rfb(bytes, &key) {
            Ok(b) => {
                // (not `set_assets_or_env`: a folder named by the
                // environment has no signature)
                ui.set_assets(b);
                RF_SUCCESS
            }
            Err(e) => fail(RF_ERROR_PARSE, format!("rfSetAssetBundleSigned: {e}")),
        }
    })
}

/// The policy of an `RfDocumentPolicy` (None: the strict default).
#[cfg(feature = "sandbox")]
unsafe fn document_policy(p: *const RfDocumentPolicy) -> Result<renderfi::DocumentPolicy, &'static str> {
    use renderfi::{DocumentPolicy, OriginPolicy, PayloadKind};
    let mut policy = DocumentPolicy::untrusted();
    if p.is_null() {
        return Ok(policy);
    }
    let c = unsafe { &*p };
    if c.sType != RF_STRUCTURE_TYPE_DOCUMENT_POLICY {
        return Err("rfLoadDocument: RfDocumentPolicy.sType must be RF_STRUCTURE_TYPE_DOCUMENT_POLICY");
    }
    let list = |p: *const c_char, n: usize| unsafe { str_arg(p, n) }.map(|s| s.split_whitespace().map(str::to_string).collect::<Vec<_>>()).ok_or("rfLoadDocument: a list of RfDocumentPolicy is not UTF-8");
    policy.elements = list(c.elements, c.elementsLength)?;
    policy.data = list(c.dataPaths, c.dataPathsLength)?;
    policy.write = list(c.writePaths, c.writePathsLength)?;
    policy.capabilities = list(c.capabilities, c.capabilitiesLength)?;
    policy.scripts = list(c.scripts, c.scriptsLength)?.iter().map(|s| s.to_ascii_lowercase()).collect();
    for item in list(c.actions, c.actionsLength)? {
        let (name, kind) = match item.rsplit_once(':') {
            Some((n, "text")) => (n, PayloadKind::Text(4096)),
            Some((n, "number")) => (n, PayloadKind::Number),
            Some((n, "any")) => (n, PayloadKind::Any),
            // (a colon can be part of a name: 'nav:home')
            _ => (item.as_str(), PayloadKind::None),
        };
        policy = policy.allow_action(name, kind);
    }
    let has = |bit: u32| c.flags & bit != 0;
    policy.popups = has(RF_DOCUMENT_POPUPS_BIT);
    policy.app_styles = has(RF_DOCUMENT_APP_STYLES_BIT);
    policy.attribute_selectors = has(RF_DOCUMENT_ATTRIBUTE_SELECTORS_BIT);
    if has(RF_DOCUMENT_ORIGIN_POLICY_BIT) {
        let mut origins = OriginPolicy::same_origin();
        origins.origins = list(c.origins, c.originsLength)?.iter().map(|o| o.trim_end_matches('/').to_string()).collect();
        let schemes = list(c.schemes, c.schemesLength)?;
        if !schemes.is_empty() {
            origins.schemes = schemes.iter().map(|s| s.to_ascii_lowercase()).collect();
        }
        origins.private_hosts = has(RF_DOCUMENT_PRIVATE_HOSTS_BIT);
        origins.cross_origin_includes = has(RF_DOCUMENT_CROSS_ORIGIN_INCLUDES_BIT);
        policy.origins = Some(origins);
    }
    let badge = unsafe { str_arg(c.badge, c.badgeLength) }.ok_or("rfLoadDocument: RfDocumentPolicy.badge is not UTF-8")?;
    policy.badge = (!badge.is_empty()).then(|| badge.to_string());
    if !c.pSignerKey.is_null() {
        policy.signer = Some(unsafe { std::slice::from_raw_parts(c.pSignerKey, 32) }.try_into().expect("32 bytes"));
    }
    let l = &mut policy.limits;
    let set = |to: &mut usize, v: u64| {
        if v != 0 {
            *to = usize::try_from(v).unwrap_or(usize::MAX);
        }
    };
    set(&mut l.markup_bytes, c.maxMarkupBytes);
    set(&mut l.stylesheet_bytes, c.maxStylesheetBytes);
    set(&mut l.nodes, c.maxNodes.into());
    set(&mut l.depth, c.maxDepth.into());
    set(&mut l.includes, c.maxIncludes.into());
    set(&mut l.include_depth, c.maxIncludeDepth.into());
    set(&mut l.selector_parts, c.maxSelectorParts.into());
    if c.maxImagePixels != 0 {
        l.image_pixels = c.maxImagePixels;
    }
    if c.maxDecodedBytes != 0 {
        l.decoded_bytes = c.maxDecodedBytes;
    }
    Ok(policy)
}

#[cfg(feature = "sandbox")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadDocument(context: RfContext, container: RfNode, pInfo: *const RfDocumentInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pInfo.is_null() {
            return crate::null_arg("pInfo");
        }
        let info = unsafe { &*pInfo };
        if info.sType != RF_STRUCTURE_TYPE_DOCUMENT_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfLoadDocument: sType must be RF_STRUCTURE_TYPE_DOCUMENT_INFO");
        }
        if info.pData.is_null() && info.dataLength > 0 {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let policy = match unsafe { document_policy(info.pPolicy) } {
            Ok(p) => p,
            Err(e) => return fail(RF_ERROR_INVALID_ARGUMENT, e),
        };
        let data = if info.dataLength == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(info.pData, info.dataLength) } };
        let Some(base) = (unsafe { str_arg(info.base, info.baseLength) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfLoadDocument: base is not UTF-8") };
        let text = || std::str::from_utf8(data).map_err(|_| fail(RF_ERROR_INVALID_ARGUMENT, "rfLoadDocument: pData is not UTF-8"));
        let source = match info.sourceType {
            RF_DOCUMENT_SOURCE_MARKUP => match text() {
                Ok(t) => renderfi::DocumentSource::Markup { text: t, base: (!base.is_empty()).then_some(base) },
                Err(r) => return r,
            },
            RF_DOCUMENT_SOURCE_FILE => match text() {
                Ok(t) => renderfi::DocumentSource::File(t),
                Err(r) => return r,
            },
            RF_DOCUMENT_SOURCE_BUNDLE => renderfi::DocumentSource::Bundle { bytes: data, entry: base },
            _ => return fail(RF_ERROR_INVALID_ARGUMENT, "rfLoadDocument: unknown sourceType"),
        };
        let container = NodeId(container);
        if ui.context().node(container).is_none() {
            return RF_ERROR_INVALID_HANDLE;
        }
        match ui.load_document(container, source, &policy) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_PARSE, e),
        }
    })
}

#[cfg(feature = "sandbox")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUnloadDocument(context: RfContext, container: RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.document_policy(NodeId(container)).is_none() {
            return RF_EMPTY;
        }
        ui.unload_document(NodeId(container));
        RF_SUCCESS
    })
}

#[cfg(feature = "sandbox")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetDocument(context: RfContext, node: RfNode, pContainer: *mut RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pContainer.is_null() {
            return crate::null_arg("pContainer");
        }
        let found = ui.document_of(NodeId(node));
        unsafe { *pContainer = found.map_or(0, |n| n.0) };
        if found.is_some() { RF_SUCCESS } else { RF_EMPTY }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetAssetDirectory(context: RfContext, path: *const c_char, pathLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (path, pathLength), (path, pathLength), |ui, p, _| {
                if !std::path::Path::new(p).is_dir() {
                    return fail(RF_ERROR_IO, format!("rfSetAssetDirectory: '{p}' is not a folder"));
                }
                ui.set_assets_or_env(renderfi::DirAssets::new(p));
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadMarkupFile(context: RfContext, path: *const c_char, pathLength: usize, pRoot: *mut RfNode) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(p), false) = (unsafe { str_arg(path, pathLength) }, pRoot.is_null()) else { return RF_ERROR_INVALID_ARGUMENT };
        match ui.load_markup_file(p) {
            Ok(root) => {
                unsafe { *pRoot = root.0 };
                owner::track(c, || owner::Reg::Node(root));
                RF_SUCCESS
            }
            Err(d) if d.len() == 1 && d[0].message.ends_with("not found in the assets") => fail(RF_ERROR_IO, d[0].message.clone()),
            Err(d) => fail_diags(&d),
        }
    })
}

// ---- markup components ----------------------------------------------------------

#[cfg(feature = "components")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadComponents(context: RfContext, source: *const c_char, sourceLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (source, sourceLength), (source, sourceLength), |ui, src, _| match ui.load_components(src) {
                Ok(types) => {
                    types.into_iter().for_each(|t| owner::track_in(context, || owner::Reg::Type(t)));
                    RF_SUCCESS
                }
                Err(d) => fail_diags(&d),
            })
        }
    })
}

#[cfg(feature = "components")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadComponentsFile(context: RfContext, path: *const c_char, pathLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (path, pathLength), (path, pathLength), |ui, p, _| match ui.load_components_file(p) {
                Ok(types) => {
                    types.into_iter().for_each(|t| owner::track_in(context, || owner::Reg::Type(t)));
                    RF_SUCCESS
                }
                Err(d) if d.len() == 1 && d[0].message.ends_with("not found in the assets") => fail(RF_ERROR_IO, d[0].message.clone()),
                Err(d) => fail_diags(&d),
            })
        }
    })
}

#[cfg(feature = "components")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnumerateComponents(context: RfContext, pCount: *mut u32, pTypes: *mut RfTypeId) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let mut types: Vec<RfTypeId> = ui.components().iter().map(|t| t.0).collect();
        types.sort_unstable();
        unsafe { native::write_array(types.into_iter(), pCount, pTypes) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetStylesheetFile(context: RfContext, name: *const c_char, nameLength: usize, path: *const c_char, pathLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (name, nameLength), (path, pathLength), |ui, n, p| match ui.set_stylesheet_file(n, p) {
                Ok(()) => {
                    owner::track_in(context, || owner::Reg::Sheet(n.to_string()));
                    RF_SUCCESS
                }
                Err(e) => fail(RF_ERROR_IO, e),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadLanguageFile(context: RfContext, code: *const c_char, codeLength: usize, path: *const c_char, pathLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (code, codeLength), (path, pathLength), |ui, c, p| match ui.load_language_file(c, p) {
                Ok(()) => RF_SUCCESS,
                Err(e) => fail(RF_ERROR_IO, e),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAssetsPending(context: RfContext, pCount: *mut u32) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pCount.is_null() {
            return crate::null_arg("pCount");
        }
        unsafe { *pCount = ui.assets_pending() as u32 };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetImageBudget(context: RfContext, bytes: u64) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        ui.set_image_budget(usize::try_from(bytes).unwrap_or(usize::MAX));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWarmImage(context: RfContext, src: *const c_char, srcLength: usize, width: f32, height: f32) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(src) = (unsafe { str_arg(src, srcLength) }) else { return crate::bad_text("src") };
        if src.is_empty() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfWarmImage: an empty src");
        }
        let size = (width > 0.0 || height > 0.0).then_some((width.max(0.0), height.max(0.0)));
        match ui.warm_image(src, size) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_IO, e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetImageState(context: RfContext, src: *const c_char, srcLength: usize, pState: *mut RfImageState) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(src) = (unsafe { str_arg(src, srcLength) }) else { return crate::bad_text("src") };
        let Some(out) = (unsafe { pState.as_mut() }) else { return crate::null_arg("pState") };
        if src.is_empty() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfGetImageState: an empty src");
        }
        *out = match ui.image_state(src) {
            renderfi::ImageState::Missing => RF_IMAGE_STATE_MISSING,
            renderfi::ImageState::Loading => RF_IMAGE_STATE_LOADING,
            renderfi::ImageState::Dropped => RF_IMAGE_STATE_DROPPED,
            renderfi::ImageState::Decoded => RF_IMAGE_STATE_DECODED,
            renderfi::ImageState::Failed => RF_IMAGE_STATE_FAILED,
        };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfKeepImage(context: RfContext, src: *const c_char, srcLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(src) = (unsafe { str_arg(src, srcLength) }) else { return crate::bad_text("src") };
        if src.is_empty() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfKeepImage: an empty src");
        }
        ui.keep_image(src);
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfReleaseImage(context: RfContext, src: *const c_char, srcLength: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(src) = (unsafe { str_arg(src, srcLength) }) else { return crate::bad_text("src") };
        if ui.release_image(src) { RF_SUCCESS } else { fail(RF_ERROR_INVALID_ARGUMENT, format!("rfReleaseImage: '{src}' has no hold (rfKeepImage)")) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetImageStats(context: RfContext, pBytes: *mut u64, pPeakBytes: *mut u64, pDecodes: *mut u64, pEvictions: *mut u64) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let s = ui.image_stats();
        for (p, v) in [(pBytes, s.bytes as u64), (pPeakBytes, s.peak_bytes as u64), (pDecodes, s.decodes), (pEvictions, s.evictions)] {
            if !p.is_null() {
                unsafe { *p = v };
            }
        }
        RF_SUCCESS
    })
}

/// Shared body of the functions that take two strings.
unsafe fn two_strings(context: RfContext, a: (*const c_char, usize), b: (*const c_char, usize), f: impl FnOnce(&mut Ui, &str, &str) -> RfResult) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        match (unsafe { str_arg(a.0, a.1) }, unsafe { str_arg(b.0, b.1) }) {
            (Some(x), Some(y)) => f(ui, x, y),
            _ => RF_ERROR_INVALID_ARGUMENT,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetStylesheet(context: RfContext, name: *const c_char, nameLength: usize, css: *const c_char, cssLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (name, nameLength), (css, cssLength), |ui, n, c| match ui.set_stylesheet(n, c) {
                Ok(()) => {
                    owner::track_in(context, || owner::Reg::Sheet(n.to_string()));
                    RF_SUCCESS
                }
                Err(d) => fail_diags(&d),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetLanguageText(context: RfContext, code: *const c_char, codeLength: usize, table: *const c_char, tableLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (code, codeLength), (table, tableLength), |ui, c, t| {
                ui.set_language_text(c, t);
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUseLanguage(context: RfContext, code: *const c_char, codeLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (code, codeLength), (code, codeLength), |ui, code, _| match ui.use_language(code) {
                Ok(()) => RF_SUCCESS,
                Err(why) => fail(RF_ERROR_INVALID_ARGUMENT, format!("rfUseLanguage: {why}")),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAddSvg(context: RfContext, name: *const c_char, nameLength: usize, source: *const c_char, sourceLength: usize) -> RfResult {
    guard(|| {
        unsafe {
            two_strings(context, (name, nameLength), (source, sourceLength), |ui, n, src| match ui.add_svg(n, src) {
                Ok(()) => RF_SUCCESS,
                Err(e) => fail(RF_ERROR_PARSE, format!("{}:{}: {}", e.line, e.col, e.message)),
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetImage(
    context: RfContext,
    name: *const c_char,
    nameLength: usize,
    width: u32,
    height: u32,
    pPixels: *const u32,
    pixelCount: usize,
) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(n) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        if pixelCount != width as usize * height as usize || (pPixels.is_null() && pixelCount > 0) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetImage: pixelCount must be width * height");
        }
        let px = if pixelCount == 0 { Vec::new() } else { unsafe { std::slice::from_raw_parts(pPixels, pixelCount) }.to_vec() };
        ui.set_image(n, width, height, px);
        owner::track_in(context, || owner::Reg::Image(n.to_string()));
        RF_SUCCESS
    })
}

/// The UI and the name of a render target function, or the result to return.
unsafe fn target_args<'a>(context: RfContext, name: *const c_char, name_length: usize) -> Result<(&'a mut Ui, &'a str), RfResult> {
    let (_, ui) = unsafe { owner_ui(context) }?;
    let name = unsafe { str_arg(name, name_length) }.ok_or(RF_ERROR_INVALID_ARGUMENT)?;
    Ok((ui, name))
}

/// Shared by rfCreateTarget and rfResizeTarget (`must_exist`).
unsafe fn size_target(context: RfContext, name: *const c_char, name_length: usize, width: u32, height: u32, must_exist: bool) -> RfResult {
    guard(|| {
        let (ui, name) = match unsafe { target_args(context, name, name_length) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if width == 0 || height == 0 {
            return fail(RF_ERROR_INVALID_ARGUMENT, "a render target is at least 1 x 1 pixels");
        }
        if must_exist && ui.target_size(name).is_none() {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("no render target named '{name}'"));
        }
        ui.create_target(name, width, height);
        owner::track_in(context, || owner::Reg::Target(name.to_string()));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateTarget(context: RfContext, name: *const c_char, nameLength: usize, width: u32, height: u32) -> RfResult {
    guard(|| {
        unsafe { size_target(context, name, nameLength, width, height, false) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfResizeTarget(context: RfContext, name: *const c_char, nameLength: usize, width: u32, height: u32) -> RfResult {
    guard(|| {
        unsafe { size_target(context, name, nameLength, width, height, true) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyTarget(context: RfContext, name: *const c_char, nameLength: usize) -> RfResult {
    guard(|| {
        let (ui, name) = match unsafe { target_args(context, name, nameLength) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        // (a target whose 3D scene the CPU drew is a plain image by now)
        let cpu_drawn = unsafe { ctx_ref(context) }.is_some_and(|c| scene::remove_target(c, name));
        if ui.target_size(name).is_some() {
            ui.destroy_target(name);
        } else if cpu_drawn {
            ui.remove_image(name);
        } else {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("no render target named '{name}'"));
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRenderNodeToTarget(
    context: RfContext,
    name: *const c_char,
    nameLength: usize,
    node: RfNode,
    scale: f32,
    clearColor: u32,
) -> RfResult {
    guard(|| {
        let (ui, name) = match unsafe { target_args(context, name, nameLength) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if scale.is_nan() || scale <= 0.0 {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfRenderNodeToTarget: scale must be above 0");
        }
        if ui.layout(NodeId(node)).is_none() {
            return fail(RF_ERROR_INVALID_HANDLE, "rfRenderNodeToTarget: the node has no layout (call rfUpdate first)");
        }
        match ui.render_node_to_target(name, NodeId(node), scale, clearColor) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e.to_string()),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfLoadImage(context: RfContext, name: *const c_char, nameLength: usize, pBytes: *const u8, byteCount: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(n) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        if pBytes.is_null() && byteCount > 0 {
            return RF_ERROR_INVALID_ARGUMENT;
        }
        let bytes = if byteCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pBytes, byteCount) } };
        match ui.load_image(n, bytes) {
            Ok(()) => {
                owner::track_in(context, || owner::Reg::Image(n.to_string()));
                RF_SUCCESS
            }
            Err(e) => fail(RF_ERROR_PARSE, format!("rfLoadImage: {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetDrawing(context: RfContext, name: *const c_char, nameLength: usize, pCommands: *const RfDrawCommand, commandCount: usize) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(n) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        let Some(drawing) = (unsafe { drawing_from_c(pCommands, commandCount) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetDrawing: bad commands") };
        ui.set_drawing(n, &drawing);
        owner::track_in(context, || owner::Reg::Drawing(n.to_string()));
        RF_SUCCESS
    })
}

/// Canvas commands from C (rfSetDrawing, rfPaintPath). None: a NULL array or an unknown verb.
unsafe fn drawing_from_c(pCommands: *const RfDrawCommand, commandCount: usize) -> Option<renderfi::canvas::Drawing> {
    use renderfi::canvas::{DrawCommand as D, Drawing};
    if pCommands.is_null() && commandCount > 0 {
        return None;
    }
    let cmds = if commandCount == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(pCommands, commandCount) } };
    let mut out = Vec::with_capacity(cmds.len());
    for c in cmds {
        let v = c.v;
        out.push(match c.verb {
            RF_DRAW_VERB_MOVE_TO => D::MoveTo(v[0], v[1]),
            RF_DRAW_VERB_LINE_TO => D::LineTo(v[0], v[1]),
            RF_DRAW_VERB_QUAD_TO => D::QuadTo(v[0], v[1], v[2], v[3]),
            RF_DRAW_VERB_CUBIC_TO => D::CubicTo(v[0], v[1], v[2], v[3], v[4], v[5]),
            RF_DRAW_VERB_CLOSE => D::Close,
            RF_DRAW_VERB_FILL => D::Fill(c.color),
            RF_DRAW_VERB_STROKE => D::Stroke(c.color, v[0]),
            RF_DRAW_VERB_FILL_RECT => D::FillRect(v[0], v[1], v[2], v[3], v[4], c.color),
            _ => return None,
        });
    }
    Some(Drawing::from_commands(out))
}

fn input_from_c(e: &RfInputEvent) -> Option<Input> {
    let mods = Modifiers {
        shift: e.modifiers & RF_MODIFIER_SHIFT_BIT != 0,
        ctrl: e.modifiers & RF_MODIFIER_CTRL_BIT != 0,
        alt: e.modifiers & RF_MODIFIER_ALT_BIT != 0,
        logo: e.modifiers & RF_MODIFIER_LOGO_BIT != 0,
    };
    let button = PointerButton::from_index(e.button.max(0) as u32);
    // a finger or a pen goes through the touch model (renderfi's touch.rs)
    let kind = match e.pointerKind {
        RF_POINTER_KIND_PEN => Some(PointerKind::Pen),
        RF_POINTER_KIND_TOUCH => Some(PointerKind::Touch),
        _ => None,
    };
    let phase = match e.r#type {
        RF_INPUT_POINTER_MOVE => Some(PointerPhase::Move),
        RF_INPUT_POINTER_DOWN => Some(PointerPhase::Down),
        RF_INPUT_POINTER_UP => Some(PointerPhase::Up),
        RF_INPUT_POINTER_LEAVE => Some(PointerPhase::Leave),
        RF_INPUT_POINTER_CANCEL => Some(PointerPhase::Cancel),
        _ => None,
    };
    if let (Some(kind), Some(phase)) = (kind, phase) {
        return Some(Input::Pointer(PointerEvent { phase, x: e.x, y: e.y, button, mods, kind, id: e.pointerId }));
    }
    let key = || -> Option<Key> {
        Some(match e.key {
            RF_KEY_CHARACTER => Key::Char(char::from_u32(e.character)?),
            RF_KEY_ENTER => Key::Enter,
            RF_KEY_TAB => Key::Tab,
            RF_KEY_BACKSPACE => Key::Backspace,
            RF_KEY_DELETE => Key::Delete,
            RF_KEY_ESCAPE => Key::Escape,
            RF_KEY_LEFT => Key::Left,
            RF_KEY_RIGHT => Key::Right,
            RF_KEY_UP => Key::Up,
            RF_KEY_DOWN => Key::Down,
            RF_KEY_HOME => Key::Home,
            RF_KEY_END => Key::End,
            RF_KEY_PAGE_UP => Key::PageUp,
            RF_KEY_PAGE_DOWN => Key::PageDown,
            RF_KEY_INSERT => Key::Insert,
            RF_KEY_FUNCTION => Key::F(u8::try_from(e.character).ok()?),
            other => Key::Other(other as u32),
        })
    };
    Some(match e.r#type {
        RF_INPUT_POINTER_MOVE => Input::PointerMove { x: e.x, y: e.y },
        RF_INPUT_POINTER_DOWN => Input::PointerDown { x: e.x, y: e.y, button, mods },
        RF_INPUT_POINTER_UP => Input::PointerUp { x: e.x, y: e.y, button },
        RF_INPUT_POINTER_LEAVE => Input::PointerLeave,
        RF_INPUT_WHEEL => Input::Wheel { dx: e.dx, dy: e.dy },
        RF_INPUT_KEY_DOWN => Input::Key { key: key()?, pressed: true, mods },
        RF_INPUT_KEY_UP => Input::Key { key: key()?, pressed: false, mods },
        RF_INPUT_TEXT => Input::Text(unsafe { str_arg(e.text, e.textLength) }?.to_string()),
        RF_INPUT_IME_PREEDIT => Input::ImePreedit(unsafe { str_arg(e.text, e.textLength) }?.to_string()),
        RF_INPUT_IME_FINISH => Input::ImeFinish,
        RF_INPUT_DROP_ENTER => {
            let mimes = unsafe { str_arg(e.text, e.textLength) }?;
            Input::DropEnter { x: e.x, y: e.y, mimes: mimes.lines().map(str::trim).filter(|m| !m.is_empty()).map(String::from).collect() }
        }
        RF_INPUT_DROP_MOVE => Input::DropMove { x: e.x, y: e.y },
        RF_INPUT_DROP_LEAVE => Input::DropLeave,
        RF_INPUT_DROP => {
            let mime = unsafe { str_arg(e.text, e.textLength) }?.trim().to_string();
            let data = match (e.data.is_null(), e.dataLength) {
                (_, 0) => Vec::new(),
                (true, _) => return None,
                (false, n) => unsafe { std::slice::from_raw_parts(e.data.cast::<u8>(), n) }.to_vec(),
            };
            Input::Drop { x: e.x, y: e.y, mime, data }
        }
        RF_INPUT_POINTER_CANCEL => Input::PointerCancel,
        RF_INPUT_SCROLL_WHEEL => Input::Scroll { dx: e.dx, dy: e.dy, source: ScrollSource::Wheel },
        RF_INPUT_SCROLL_TOUCH => Input::Scroll { dx: e.dx, dy: e.dy, source: ScrollSource::Touch },
        RF_INPUT_SCROLL_BEGIN => Input::ScrollPhase(ScrollPhase::Began),
        RF_INPUT_SCROLL_END => Input::ScrollPhase(ScrollPhase::Ended),
        RF_INPUT_MOMENTUM_BEGIN => Input::ScrollPhase(ScrollPhase::MomentumBegan),
        RF_INPUT_MOMENTUM_END => Input::ScrollPhase(ScrollPhase::MomentumEnded),
        RF_INPUT_PINCH_BEGIN => Input::Pinch { x: e.x, y: e.y, scale: 1.0, rotation: 0.0, phase: PinchPhase::Begin },
        RF_INPUT_PINCH => Input::Pinch { x: e.x, y: e.y, scale: if e.dx > 0.0 { e.dx } else { 1.0 }, rotation: e.dy, phase: PinchPhase::Change },
        RF_INPUT_PINCH_END => Input::Pinch { x: e.x, y: e.y, scale: 1.0, rotation: 0.0, phase: PinchPhase::End },
        _ => return None,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInput(context: RfContext, pEvent: *const RfInputEvent) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(e) = (unsafe { pEvent.as_ref() }) else { return crate::null_arg("pEvent") };
        if e.sType != RF_STRUCTURE_TYPE_INPUT_EVENT {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfInput: RfInputEvent.sType must be RF_STRUCTURE_TYPE_INPUT_EVENT");
        }
        let Some(input) = input_from_c(e) else { return RF_ERROR_INVALID_ARGUMENT };
        let actions = ui_input(c, ui, input);
        unsafe { (*c.actions.get()).0.extend(actions) };
        RF_SUCCESS
    })
}

fn motion_channel(c: RfMotionChannel) -> Option<MotionChannel> {
    Some(match c {
        RF_MOTION_CHANNEL_TRANSLATE_X => MotionChannel::TranslateX,
        RF_MOTION_CHANNEL_TRANSLATE_Y => MotionChannel::TranslateY,
        RF_MOTION_CHANNEL_SCALE => MotionChannel::Scale,
        RF_MOTION_CHANNEL_ROTATE => MotionChannel::Rotate,
        RF_MOTION_CHANNEL_OPACITY => MotionChannel::Opacity,
        _ => return None,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetMotion(context: RfContext, pInfo: *const RfMotionInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_MOTION_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetMotion: RfMotionInfo.sType must be RF_STRUCTURE_TYPE_MOTION_INFO");
        }
        let Some(channel) = motion_channel(info.channel) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetMotion: channel {} is not an RfMotionChannel (0 to 4)", info.channel));
        };
        let kind = match info.kind {
            RF_MOTION_KIND_SET => MotionKind::Set,
            RF_MOTION_KIND_SPRING => MotionKind::Spring,
            RF_MOTION_KIND_DECAY => MotionKind::Decay,
            RF_MOTION_KIND_SNAP => MotionKind::Snap,
            k => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetMotion: kind {k} is not an RfMotionKind (0 to 3)")),
        };
        let points = match (info.pPoints.is_null(), info.pointCount) {
            (_, 0) => &[][..],
            (true, _) => return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetMotion: pPoints is NULL but pointCount is not 0"),
            (false, n) => unsafe { std::slice::from_raw_parts(info.pPoints, n as usize) },
        };
        if kind == MotionKind::Snap && points.is_empty() {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetMotion: RF_MOTION_KIND_SNAP needs points (pPoints and pointCount)");
        }
        let action = if info.actionName.is_null() || info.actionNameLength == 0 {
            ""
        } else {
            match unsafe { str_arg(info.actionName, info.actionNameLength) } {
                Some(s) => s,
                None => return crate::bad_text("actionName"),
            }
        };
        let m = MotionInfo {
            node: NodeId(info.node),
            channel,
            kind,
            to: info.to,
            velocity: info.velocity,
            stiffness: info.stiffness,
            damping: info.damping,
            from: (info.hasFrom != 0).then_some(info.from),
            points,
            action,
        };
        match ui.set_motion(&m) {
            Ok(()) => RF_SUCCESS,
            Err(e) => fail(err(&e), e.to_string()),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetMotionValue(context: RfContext, node: RfNode, channel: RfMotionChannel, pValue: *mut f32, pMoving: *mut RfBool32) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pValue.is_null() {
            return crate::null_arg("pValue");
        }
        let Some(channel) = motion_channel(channel) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfGetMotionValue: channel {channel} is not an RfMotionChannel (0 to 4)"));
        };
        if ui.context().node(NodeId(node)).is_none() {
            return RF_ERROR_INVALID_HANDLE;
        }
        let (value, moving) = ui.motion_value(NodeId(node), channel);
        unsafe {
            *pValue = value;
            if !pMoving.is_null() {
                *pMoving = moving as RfBool32;
            }
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetPointerCapture(context: RfContext, node: RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if node != 0 && ui.context().node(NodeId(node)).is_none() {
            return RF_ERROR_INVALID_HANDLE;
        }
        ui.set_pointer_capture((node != 0).then_some(NodeId(node)));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAcceptDrop(context: RfContext, pMime: *mut *const c_char, pMimeLength: *mut usize) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pMime.is_null() || pMimeLength.is_null() {
            return crate::null_arg("pMime or pMimeLength");
        }
        let Some(mime) = ui.drop_accept() else { return RF_EMPTY };
        let kept = unsafe { &mut *c.drop_accept.get() };
        *kept = mime;
        unsafe {
            *pMime = kept.as_ptr() as *const c_char;
            *pMimeLength = kept.len();
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTakeImeReset(context: RfContext) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.take_ime_reset() { RF_SUCCESS } else { RF_EMPTY }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetImeArea(context: RfContext, pRect: *mut RfRect) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pRect.is_null() {
            return crate::null_arg("pRect");
        }
        match ui.ime_area() {
            Some(r) => {
                unsafe { *pRect = RfRect { x: r.x, y: r.y, width: r.width, height: r.height } };
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}

/// Shared body of the dump functions: keep the text in the context and hand out a pointer.
unsafe fn dump(context: RfContext, pText: *mut *const c_char, pLength: *mut usize, f: impl FnOnce(&Ui) -> String) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pText.is_null() || pLength.is_null() {
            return crate::null_arg("pText or pLength");
        }
        let text = unsafe { &mut *c.dump.get() };
        *text = f(ui);
        unsafe {
            *pText = text.as_ptr() as *const c_char;
            *pLength = text.len();
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDumpSignals(context: RfContext, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        unsafe { dump(context, pText, pLength, Ui::dump_signals) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDumpTree(context: RfContext, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        unsafe { dump(context, pText, pLength, Ui::dump_tree) }
    })
}

#[cfg(feature = "accessibility")]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDumpAccessibility(context: RfContext, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        unsafe { dump(context, pText, pLength, Ui::dump_accessibility) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDumpRegions(context: RfContext, node: RfNode, pText: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        let mut found = false;
        let r = unsafe {
            dump(context, pText, pLength, |ui| match ui.regions(NodeId(node)) {
                Some(parts) => {
                    found = true;
                    renderfi::regions::regions_text(&parts)
                }
                None => String::new(),
            })
        };
        if r == RF_SUCCESS && !found { RF_EMPTY } else { r }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetRegionProperty(context: RfContext, node: RfNode, path: *const c_char, pathLength: usize, name: *const c_char, nameLength: usize, pValue: *const RfValue) -> RfResult {
    guard(|| {
        let ui = match unsafe { owner_ui(context) } {
            Ok((_, ui)) => ui,
            Err(r) => return r,
        };
        let (Some(path), Some(name)) = (unsafe { str_arg(path, pathLength) }, unsafe { str_arg(name, nameLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        let Some(value) = unsafe { pValue.as_ref() }.and_then(value_from_c) else { return crate::bad_value("pValue") };
        match ui.set_region_property(NodeId(node), path, name, value) {
            Ok(renderfi::RegionSet::Done) => RF_SUCCESS,
            Ok(renderfi::RegionSet::Queued) => RF_QUEUED,
            Err(e) => fail(RF_ERROR_INVALID_ARGUMENT, e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetDebugOverlay(context: RfContext, enabled: RfBool32) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        Ok((_, ui)) => {
            ui.set_debug_overlay(enabled != 0);
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetMode(context: RfContext, pMode: *mut RfMode) -> RfResult {
    guard(|| match (unsafe { owner_ui(context) }, unsafe { pMode.as_mut() }) {
        (Ok((_, ui)), Some(out)) => {
            *out = ui.mode() as RfMode;
            RF_SUCCESS
        }
        (Ok(_), None) => RF_ERROR_INVALID_ARGUMENT,
        (Err(r), _) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetMode(context: RfContext, mode: RfMode) -> RfResult {
    guard(|| match (unsafe { owner_ui(context) }, mode_from_c(mode)) {
        (Ok((_, ui)), Some(mode)) => {
            ui.set_mode(mode);
            RF_SUCCESS
        }
        (Ok(_), None) => RF_ERROR_INVALID_ARGUMENT,
        (Err(r), _) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetPreferredColorScheme(context: RfContext, scheme: RfPreferredColorScheme) -> RfResult {
    guard(|| {
        let choice = match scheme {
            RF_PREFERRED_COLOR_SCHEME_SYSTEM => None,
            RF_PREFERRED_COLOR_SCHEME_LIGHT => Some(renderfi::ColorScheme::Light),
            RF_PREFERRED_COLOR_SCHEME_DARK => Some(renderfi::ColorScheme::Dark),
            _ => return RF_ERROR_INVALID_ARGUMENT,
        };
        match unsafe { owner_ui(context) } {
            Ok((_, ui)) => {
                ui.set_preferred_color_scheme(choice);
                RF_SUCCESS
            }
            Err(r) => r,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfMeasureText(context: RfContext, pInfo: *const RfMeasureTextInfo, pMetrics: *mut RfTextMetrics) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_MEASURE_TEXT_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfMeasureText: RfMeasureTextInfo.sType must be RF_STRUCTURE_TYPE_MEASURE_TEXT_INFO");
        }
        if pMetrics.is_null() {
            return null_arg("pMetrics");
        }
        let Some(text) = (unsafe { str_arg(info.pText, info.pTextLength) }) else { return bad_text("RfMeasureTextInfo.pText") };
        let style = match info.pStyle.is_null() {
            true => "",
            false => match unsafe { str_arg(info.pStyle, info.pStyleLength) } {
                Some(s) => s,
                None => return bad_text("RfMeasureTextInfo.pStyle"),
            },
        };
        let white_space = match info.whiteSpace {
            RF_WHITE_SPACE_INHERIT => renderfi::WhiteSpace::Inherit,
            RF_WHITE_SPACE_NORMAL => renderfi::WhiteSpace::Normal,
            RF_WHITE_SPACE_NOWRAP => renderfi::WhiteSpace::Nowrap,
            RF_WHITE_SPACE_PRE => renderfi::WhiteSpace::Pre,
            RF_WHITE_SPACE_PRE_WRAP => renderfi::WhiteSpace::PreWrap,
            RF_WHITE_SPACE_PRE_LINE => renderfi::WhiteSpace::PreLine,
            RF_WHITE_SPACE_BREAK_SPACES => renderfi::WhiteSpace::BreakSpaces,
            other => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfMeasureText: whiteSpace {other} is not an RfWhiteSpace (0 to 6)")),
        };
        let measure = renderfi::MeasureTextInfo { text, style, max_width: (info.maxWidth > 0.0).then_some(info.maxWidth), white_space, parent: (info.parent != 0).then_some(NodeId(info.parent)) };
        match ui.measure_text(&measure) {
            Ok(m) => {
                unsafe { *pMetrics = RfTextMetrics { sType: RF_STRUCTURE_TYPE_TEXT_METRICS, pNext: std::ptr::null(), width: m.width, height: m.height, lineCount: m.line_count, textLength: text.len(), baseline: m.baseline } };
                RF_SUCCESS
            }
            Err(e) => fail(error_code(&e), format!("rfMeasureText: {e}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfMatchMedia(context: RfContext, query: *const c_char, queryLength: usize, pMatches: *mut RfBool32) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(q) = (unsafe { str_arg(query, queryLength) }) else { return bad_text("query") };
        if pMatches.is_null() {
            return null_arg("pMatches");
        }
        match ui.match_media(q) {
            Ok(list) => {
                unsafe { *pMatches = list.matches(ui) as RfBool32 };
                RF_SUCCESS
            }
            Err(d) => fail(RF_ERROR_PARSE, format!("rfMatchMedia: {d}")),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetMediaSignal(context: RfContext, pInfo: *const RfMediaSignalInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pInfo.is_null() {
            return null_arg("pInfo");
        }
        let info = unsafe { &*pInfo };
        if info.sType != RF_STRUCTURE_TYPE_MEDIA_SIGNAL_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetMediaSignal: RfMediaSignalInfo.sType must be RF_STRUCTURE_TYPE_MEDIA_SIGNAL_INFO");
        }
        let Some(name) = (unsafe { str_arg(info.name, info.nameLength) }) else { return bad_text("RfMediaSignalInfo.name") };
        let Some(query) = (unsafe { str_arg(info.query, info.queryLength) }) else { return bad_text("RfMediaSignalInfo.query") };
        if query.trim().is_empty() {
            ui.remove_media_signal(name);
            return RF_SUCCESS;
        }
        // (the query first: one that does not parse is RF_ERROR_PARSE)
        if let Err(why) = ui.match_media(query) {
            return fail(RF_ERROR_PARSE, format!("rfSetMediaSignal: media signal '{name}': {why}"));
        }
        match ui.set_media_signal(name, query) {
            Ok(_) => RF_SUCCESS,
            Err(why) => fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetMediaSignal: {why}")),
        }
    })
}

/// The mode of an `RfMode` value. `None`: not one of the three.
fn mode_from_c(mode: RfMode) -> Option<renderfi::Mode> {
    [renderfi::Mode::Release, renderfi::Mode::Debug, renderfi::Mode::Editor].into_iter().find(|m| *m as RfMode == mode)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetCssEnv(context: RfContext, pInfo: *const RfCssEnvInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_CSS_ENV_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetCssEnv: RfCssEnvInfo.sType must be RF_STRUCTURE_TYPE_CSS_ENV_INFO");
        }
        let safe_area = [info.safeAreaInsetTop, info.safeAreaInsetRight, info.safeAreaInsetBottom, info.safeAreaInsetLeft];
        let r = &info.titlebarArea;
        let titlebar = [r.x, r.y, r.width, r.height];
        let k = &info.keyboardArea;
        let keyboard = [k.x, k.y, k.width, k.height];
        let slide = renderfi::KeyboardSlide { seconds: info.keyboardSlideSeconds, curve: info.keyboardSlideCurve };
        let tilt = [info.deviceTiltX, info.deviceTiltY];
        if !safe_area.iter().chain(&titlebar).chain(&keyboard).chain(&slide.curve).chain([&slide.seconds]).chain(&tilt).all(|v| v.is_finite()) {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetCssEnv: the insets, the title bar area, the keyboard area and its slide, and the device's tilt must be finite numbers");
        }
        let keyboard_slide = renderfi::KeyboardSlide { seconds: slide.seconds.max(0.0), ..slide };
        let device_tilt = (info.hasDeviceTilt != 0).then_some(tilt);
        ui.set_css_env(renderfi::CssEnv { safe_area, titlebar_area: (info.hasTitlebarArea != 0).then_some(titlebar), keyboard: (info.hasKeyboardArea != 0).then_some(keyboard), keyboard_slide, device_tilt });
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetDeviceTiltWanted(context: RfContext, pWanted: *mut RfBool32) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pWanted.is_null() {
            return crate::null_arg("pWanted");
        }
        unsafe { *pWanted = ui.device_tilt_wanted() as RfBool32 };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetSubpixelOrder(context: RfContext, order: RfSubpixelOrder) -> RfResult {
    guard(|| {
        use renderfi::SubpixelOrder;
        let order = match order {
            RF_SUBPIXEL_ORDER_UNKNOWN | RF_SUBPIXEL_ORDER_NONE => None,
            RF_SUBPIXEL_ORDER_RGB => Some(SubpixelOrder::Rgb),
            RF_SUBPIXEL_ORDER_BGR => Some(SubpixelOrder::Bgr),
            RF_SUBPIXEL_ORDER_VERTICAL_RGB => Some(SubpixelOrder::VRgb),
            RF_SUBPIXEL_ORDER_VERTICAL_BGR => Some(SubpixelOrder::VBgr),
            _ => return RF_ERROR_INVALID_ARGUMENT,
        };
        guard(|| match unsafe { owner_ui(context) } {
            Ok((_, ui)) => {
                ui.set_subpixel_order(order);
                RF_SUCCESS
            }
            Err(r) => r,
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetTextContrast(context: RfContext, contrast: f32) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        Ok((_, ui)) => {
            ui.set_text_contrast(contrast);
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetClipboardKeys(context: RfContext, enabled: RfBool32) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        Ok((_, ui)) => {
            ui.set_clipboard_keys(enabled != 0);
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

fn mods_to_c(m: &Modifiers) -> RfModifierFlags {
    (m.shift as u32 * RF_MODIFIER_SHIFT_BIT) | (m.ctrl as u32 * RF_MODIFIER_CTRL_BIT) | (m.alt as u32 * RF_MODIFIER_ALT_BIT) | (m.logo as u32 * RF_MODIFIER_LOGO_BIT)
}

fn key_to_c(k: &Key) -> RfKey {
    match k {
        Key::Char(_) => RF_KEY_CHARACTER,
        Key::Enter => RF_KEY_ENTER,
        Key::Tab => RF_KEY_TAB,
        Key::Backspace => RF_KEY_BACKSPACE,
        Key::Delete => RF_KEY_DELETE,
        Key::Escape => RF_KEY_ESCAPE,
        Key::Left => RF_KEY_LEFT,
        Key::Right => RF_KEY_RIGHT,
        Key::Up => RF_KEY_UP,
        Key::Down => RF_KEY_DOWN,
        Key::Home => RF_KEY_HOME,
        Key::End => RF_KEY_END,
        Key::PageUp => RF_KEY_PAGE_UP,
        Key::PageDown => RF_KEY_PAGE_DOWN,
        Key::Insert => RF_KEY_INSERT,
        Key::F(_) => RF_KEY_FUNCTION,
        Key::Other(_) => RF_KEY_UNKNOWN,
    }
}

fn scroll_behavior(b: RfScrollBehavior) -> Option<ScrollBehavior> {
    Some(match b {
        RF_SCROLL_BEHAVIOR_AUTO => ScrollBehavior::Auto,
        RF_SCROLL_BEHAVIOR_SMOOTH => ScrollBehavior::Smooth,
        RF_SCROLL_BEHAVIOR_INSTANT => ScrollBehavior::Instant,
        _ => return None,
    })
}

fn scroll_align(a: RfScrollAlign) -> Option<ScrollAlign> {
    Some(match a {
        RF_SCROLL_ALIGN_NEAREST => ScrollAlign::Nearest,
        RF_SCROLL_ALIGN_START => ScrollAlign::Start,
        RF_SCROLL_ALIGN_CENTER => ScrollAlign::Center,
        RF_SCROLL_ALIGN_END => ScrollAlign::End,
        _ => return None,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfScrollTo(context: RfContext, node: RfNode, pInfo: *const RfScrollToInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_SCROLL_TO_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfScrollTo: RfScrollToInfo.sType must be RF_STRUCTURE_TYPE_SCROLL_TO_INFO");
        }
        let Some(behavior) = scroll_behavior(info.behavior) else { return RF_ERROR_INVALID_ARGUMENT };
        let options = ScrollOptions { x: (info.setX != 0).then_some(info.x), y: (info.setY != 0).then_some(info.y), behavior };
        if ui.scroll_to(NodeId(node), options) { RF_SUCCESS } else { RF_ERROR_INVALID_ARGUMENT }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfScrollToIndex(context: RfContext, node: RfNode, index: u32, pInfo: *const RfScrollToIndexInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_SCROLL_TO_INDEX_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfScrollToIndex: RfScrollToIndexInfo.sType must be RF_STRUCTURE_TYPE_SCROLL_TO_INDEX_INFO");
        }
        let (Some(align), Some(behavior)) = (scroll_align(info.align), scroll_behavior(info.behavior)) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfScrollToIndex: align must be an RfScrollAlign and behavior an RfScrollBehavior");
        };
        if ui.context().node(NodeId(node)).is_none() {
            return crate::no_node(node);
        }
        let options = renderfi::ScrollToIndex { align, behavior, focus: info.focus != 0 };
        if ui.scroll_to_index(NodeId(node), index as usize, options) {
            RF_SUCCESS
        } else {
            fail(RF_ERROR_INVALID_ARGUMENT, format!("rfScrollToIndex: node {node} is not a virtual repeat (item-size, virtual or estimate-size), or index {index} is past its last row"))
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetVirtualRange(context: RfContext, node: RfNode, pRange: *mut RfVirtualRange) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pRange.as_mut() }) else { return crate::null_arg("pRange") };
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.context().node(NodeId(node)).is_none() {
            return crate::no_node(node);
        }
        let Some(r) = ui.virtual_range(NodeId(node)) else { return RF_EMPTY };
        let n = |v: usize| v.min(u32::MAX as usize) as u32;
        *out = RfVirtualRange {
            sType: RF_STRUCTURE_TYPE_VIRTUAL_RANGE,
            pNext: std::ptr::null(),
            count: n(r.count),
            first: n(r.first),
            last: n(r.last),
            builtFirst: n(r.built_first),
            builtLast: n(r.built_last),
            offset: r.offset,
            totalSize: r.total_size,
        };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfScrollIntoView(context: RfContext, node: RfNode, block: RfScrollAlign, inlineAlign: RfScrollAlign, behavior: RfScrollBehavior) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(block), Some(inline), Some(behavior)) = (scroll_align(block), scroll_align(inlineAlign), scroll_behavior(behavior)) else {
            return RF_ERROR_INVALID_ARGUMENT;
        };
        if ui.context().node(NodeId(node)).is_none() {
            return RF_ERROR_INVALID_HANDLE;
        }
        ui.scroll_into_view(NodeId(node), ScrollIntoView { block, inline, behavior });
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfStartViewTransition(context: RfContext) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        ui.capture_view_transition();
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSkipViewTransition(context: RfContext) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.skip_view_transition() { RF_SUCCESS } else { RF_EMPTY }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfRemoveNode(context: RfContext, node: RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        match ui.remove(NodeId(node)) {
            Ok(()) => RF_SUCCESS,
            Err(_) => RF_ERROR_INVALID_HANDLE,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFinishTransitions(context: RfContext, node: RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.context().node(NodeId(node)).is_none() {
            return RF_ERROR_INVALID_HANDLE;
        }
        ui.finish_transitions(NodeId(node));
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFocus(context: RfContext, node: RfNode) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        Ok((_, ui)) => {
            ui.focus((node != 0).then_some(NodeId(node)));
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfSetCustomValidity(context: RfContext, node: RfNode, pInfo: *const RfCustomValidityInfo) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return crate::null_arg("pInfo") };
        if info.sType != RF_STRUCTURE_TYPE_CUSTOM_VALIDITY_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetCustomValidity: RfCustomValidityInfo.sType must be RF_STRUCTURE_TYPE_CUSTOM_VALIDITY_INFO");
        }
        let Some(message) = (unsafe { str_arg(info.message, info.messageLength) }) else {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfSetCustomValidity: message is not UTF-8 text of messageLength bytes");
        };
        if ui.set_custom_validity(NodeId(node), &renderfi::validity::CustomValidity { message }) {
            RF_SUCCESS
        } else {
            fail(RF_ERROR_INVALID_ARGUMENT, format!("rfSetCustomValidity: node {node} is no field of a page with the HTML preset (an input, textarea or select, or the widget made of one)"))
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfFinishAutofill(context: RfContext, save: RfBool32) -> RfResult {
    guard(|| match unsafe { owner_ui(context) } {
        Ok((_, ui)) => {
            ui.finish_autofill(save != 0);
            RF_SUCCESS
        }
        Err(r) => r,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNextAction(context: RfContext, pAction: *mut RfAction) -> RfResult {
    guard(|| {
        let (c, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if pAction.is_null() {
            return crate::null_arg("pAction");
        }
        script::route_actions(c, ui); // script sections take their actions first
        let q = unsafe { &mut *c.actions.get() };
        let Some(a) = q.0.pop_front() else { return RF_EMPTY };
        unsafe { *pAction = action_to_c(&a) };
        // The strings stay alive until the next input or update: the app
        // may take all actions first and read them after.
        q.1.push(a);
        RF_SUCCESS
    })
}

/// The C view of an action. Its strings live as long as `a`.
fn action_to_c(a: &Action) -> RfAction {
    RfAction {
        sType: RF_STRUCTURE_TYPE_ACTION,
        pNext: std::ptr::null(),
        event: action_event_to_c(a.event),
        name: a.name.as_ptr() as *const c_char,
        nameLength: a.name.len(),
        node: a.node.0,
        target: a.target.0,
        x: a.x,
        y: a.y,
        dx: a.dx,
        dy: a.dy,
        button: a.button.index() as RfPointerButton,
        key: a.key.as_ref().map_or(RF_KEY_UNKNOWN, key_to_c),
        character: match a.key {
            Some(Key::Char(c)) => c as u32,
            Some(Key::F(n)) => n as u32,
            _ => 0,
        },
        modifiers: mods_to_c(&a.mods),
        payload: value_to_c(&a.payload),
        eventName: a.event.as_ptr() as *const c_char,
        eventNameLength: a.event.len(),
        vx: a.vx,
        vy: a.vy,
        composing: a.composing as RfBool32,
    }
}

// ---- profiling (rf-trace) ----------------------------------------------------

/// Gathers what the threads record while tracing is on.
static TRACE: std::sync::Mutex<Option<rf_trace::Collector>> = std::sync::Mutex::new(None);
/// Seconds of trace kept for rfTraceSave.
const TRACE_SECONDS: f64 = 30.0;

fn with_trace<R>(f: impl FnOnce(&mut rf_trace::Collector) -> R) -> Option<R> {
    TRACE.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(f)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTraceSetEnabled(enabled: u32) {
    guard_or((), || {
        rf_trace::set_enabled(enabled != 0);
        if enabled != 0 {
            TRACE.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(|| rf_trace::Collector::new(TRACE_SECONDS));
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTraceName(name: *const c_char, nameLength: usize) -> u32 {
    guard_or(0, || unsafe { str_arg(name, nameLength) }.map_or(0, rf_trace::intern))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTraceBegin(name: u32) {
    guard_or((), || {
        rf_trace::begin(name);
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTraceEnd() {
    guard_or((), || {
        rf_trace::end();
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTraceCounter(name: u32, value: f64) {
    guard_or((), || {
        rf_trace::counter_id(name, value);
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTraceFrameMark() {
    guard_or((), || {
        rf_trace::frame_mark();
        with_trace(|c| c.collect());
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTraceSave(path: *const c_char, pathLength: usize) -> RfResult {
    guard(|| {
        let Some(path) = (unsafe { str_arg(path, pathLength) }) else { return crate::bad_text("path") };
        let saved = with_trace(|c| {
            c.collect();
            if path.ends_with(".json") { c.capture().export_chrome_json(path) } else { c.capture().save(path) }
        });
        match saved {
            Some(Ok(())) => RF_SUCCESS,
            Some(Err(e)) => fail(RF_ERROR_INVALID_ARGUMENT, format!("rfTraceSave: {e}")),
            None => fail(RF_ERROR_INVALID_ARGUMENT, "rfTraceSave: nothing was recorded (call rfTraceSetEnabled first)"),
        }
    })
}

// ---- loaders and extensions -----------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetProcAddress(name: *const c_char, nameLength: usize) -> RfVoidFunction {
    guard_or(None, || {
        let name = unsafe { str_arg(name, nameLength) }?;
        PROC_TABLE.binary_search_by_key(&name, |(n, _)| n).ok().and_then(|i| PROC_TABLE[i].1)
    })
}

/// The parts of this build (see RfFeatureFlags): the library's own
/// features, renderfi's, and the image decoders that are in.
fn features() -> RfFeatureFlags {
    let own = [
        (cfg!(feature = "widgets"), RF_FEATURE_WIDGETS_BIT),
        (cfg!(feature = "store"), RF_FEATURE_STORE_BIT),
        (cfg!(feature = "node-graph"), RF_FEATURE_NODE_GRAPH_BIT),
        (cfg!(feature = "code-editor"), RF_FEATURE_CODE_EDITOR_BIT),
        (cfg!(feature = "lsp"), RF_FEATURE_LANGUAGE_SERVER_BIT),
        (cfg!(feature = "net"), RF_FEATURE_NET_BIT),
        (cfg!(feature = "router"), RF_FEATURE_ROUTER_BIT),
        (cfg!(feature = "intl"), RF_FEATURE_INTL_BIT),
        (cfg!(feature = "contenteditable"), RF_FEATURE_CONTENTEDITABLE_BIT),
        (cfg!(feature = "tools"), RF_FEATURE_TOOLS_BIT),
        // (these gate functions of the library, so its own features count)
        (cfg!(feature = "accessibility"), RF_FEATURE_ACCESSIBILITY_BIT),
        (cfg!(feature = "sandbox"), RF_FEATURE_SANDBOX_BIT),
        (cfg!(feature = "components"), RF_FEATURE_COMPONENTS_BIT),
        (cfg!(feature = "cpu-renderer"), RF_FEATURE_CPU_RENDERER_BIT),
    ];
    let core = [
        ("html-preset", RF_FEATURE_HTML_PRESET_BIT),
        ("inspect", RF_FEATURE_INSPECT_BIT),
        ("animations", RF_FEATURE_ANIMATIONS_BIT),
        ("bidi", RF_FEATURE_BIDI_BIT),
        ("color-emoji", RF_FEATURE_COLOR_EMOJI_BIT),
        ("system-fonts", RF_FEATURE_SYSTEM_FONTS_BIT),
        ("font-sans", RF_FEATURE_DEFAULT_FONTS_BIT),
    ];
    let images = [
        ("jpeg", RF_FEATURE_JPEG_BIT),
        ("webp", RF_FEATURE_WEBP_BIT),
        ("gif", RF_FEATURE_GIF_BIT),
        ("tiff", RF_FEATURE_TIFF_BIT),
        ("bmp", RF_FEATURE_BMP_BIT),
        ("ico", RF_FEATURE_ICO_BIT),
        ("tga", RF_FEATURE_TGA_BIT),
        ("qoi", RF_FEATURE_QOI_BIT),
        ("psd", RF_FEATURE_PSD_BIT),
        ("hdr", RF_FEATURE_HDR_BIT),
        ("dds", RF_FEATURE_DDS_BIT),
    ];
    let decoders = renderfi::rf_image::Registry::standard();
    let own = own.into_iter().filter(|(on, _)| *on).map(|(_, bit)| bit);
    let core = core.into_iter().filter(|(name, _)| renderfi::has_feature(name)).map(|(_, bit)| bit);
    let images = images.into_iter().filter(|(id, _)| decoders.decoder_by_id(id).is_some()).map(|(_, bit)| bit);
    own.chain(core).chain(images).fold(0, |all, bit| all | bit)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfGetFeatures(pFeatures: *mut RfFeatureFlags) -> RfResult {
    guard(|| {
        match unsafe { pFeatures.as_mut() } {
            Some(f) => {
                *f = features();
                RF_SUCCESS
            }
            None => RF_ERROR_INVALID_ARGUMENT,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfEnumerateExtensions(pCount: *mut u32, _pProperties: *mut RfExtensionProperties) -> RfResult {
    guard(|| {
        // no extensions yet: the count is always 0
        match unsafe { pCount.as_mut() } {
            Some(n) => {
                *n = 0;
                RF_SUCCESS
            }
            None => RF_ERROR_INVALID_ARGUMENT,
        }
    })
}

// The compiler rejects the build if any function differs from the spec.
pub use batch::*;
#[cfg(feature = "tools")]
pub use check::*;
pub use create::*;
pub use credentials::{rfGetCredential, rfListCredentials, rfRemoveCredential, rfSetCredential};
pub use lifecycle::*;
#[cfg(feature = "code-editor")]
pub use code::*;
#[cfg(feature = "widgets")]
pub use grid::*;
#[cfg(feature = "node-graph")]
pub use nodegraph::*;
#[cfg(feature = "widgets")]
pub use tree::*;
#[cfg(feature = "net")]
pub use net::{
    rfFetch, rfFetchCancel, rfFetchGetBody, rfFetchGetData, rfFetchGetHeader, rfFetchGetState, rfFetchRelease, rfSocketClose, rfSocketGetData, rfSocketGetState, rfSocketNextEvent, rfSocketOpen, rfSocketPing,
    rfSocketRelease, rfSocketSend, rfStorageClear, rfStorageGetCount, rfStorageGetItem, rfStorageGetKey, rfStorageOpen, rfStorageRemoveItem, rfStorageSetItem,
};
pub use cancel::{rfCancel, rfCreateCancelGroup, rfDestroyCancelGroup, rfGetCancelReason};
pub use intl::rfSetLocale;
#[cfg(feature = "intl")]
pub use intl::rfFormat;
pub use observe::{rfCreateObserver, rfDestroyObserver, rfDisconnectObserver, rfNextObserverEntry, rfObserve, rfUnobserve};
#[cfg(feature = "router")]
pub use router::{rfGetRoute, rfNavigate};
#[cfg(feature = "lsp")]
pub use lsp::{rfCodeEditorGetLanguageServerStatus, rfCodeEditorStartLanguageServer, rfCodeEditorStopLanguageServer, rfLanguageServerConfigure, rfLanguageServerSetWakeCallback, rfRunLanguageServer};
pub use native::*;
pub use reads::*;
pub use app::*;
pub use schema::*;
pub use signals::*;
#[cfg(feature = "widgets")]
pub use dock::*;
#[cfg(feature = "widgets")]
pub use kit::*;
#[cfg(feature = "widgets")]
pub use math::*;
#[cfg(feature = "widgets")]
pub use terminal::*;
pub use owner::*;
pub use plugin::*;
pub use providers::*;
pub use scene::*;
pub use script::*;
pub use undo::*;
#[cfg(feature = "store")]
pub use store::*;
#[cfg(feature = "contenteditable")]
pub use rich::*;
crate::rf_check_signatures!();
crate::rf_proc_table!();

// Keep `c_void` referenced for the generated module on all configurations.
#[allow(dead_code)]
fn _unused(_: *const c_void) {}
