//! Native widgets from C: a table of callbacks (`RfNativeWidgetInfo`,
//! chained to `RfTypeCreateInfo.pNext`) becomes a `renderfi::NativeWidget`,
//! and the `rfWidget*`, `rfPaint*`, `rfAccess*`, `rfInspect*`, `rfChildren*`
//! and `rfTextLayout*` functions are the C side of `WidgetCx`, `Painter`,
//! `AccessBuilder`, `InspectBuilder`, `Children` and `TextLayout`. The
//! callbacks for tools (`RfNativeWidgetInspectInfo`) are chained to
//! `RfNativeWidgetInfo.pNext`.
//!
//! The handles given to a callback point at values on the stack of the
//! call. They are valid only until the callback returns; a magic number
//! catches handles of the wrong kind. Text layouts (`RfTextLayout`) are
//! owned by the `RfWidget` handle that made them and end with it: nothing
//! to release, nothing to leak, and no handle outlives the fonts.

use crate::generated::*;
use crate::{drawing_from_c, fail, guard, key_to_c, mods_to_c, str_arg, value_from_c, value_to_c};
use renderfi::native::{AccessBuilder, Children, Event, Handled, InspectBuilder, NativeWidget, Painter, RegionPath, Rect, Selectable, Size, TextLayout, WidgetCx};
use renderfi::style::{FontFamily, TextStyle};
use renderfi::{Atom, Clip, EditCommand, PointerButton, TypeId, Ui, Value};
use std::ffi::{c_char, c_void};
use std::sync::Arc;
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};

const WIDGET_MAGIC: u64 = 0x7266_7769_6467_3031; // "rfwidg01"
const PAINTER_MAGIC: u64 = 0x7266_7061_696e_3031; // "rfpain01"
const ACCESS_MAGIC: u64 = 0x7266_6163_6373_3031; // "rfaccs01"
const CHILDREN_MAGIC: u64 = 0x7266_6b69_6473_3031; // "rfkids01"
const TEXT_MAGIC: u64 = 0x7266_7465_7874_3031; // "rftext01"
const INSPECT_MAGIC: u64 = 0x7266_696e_7370_3031; // "rfinsp01"

/// What an `RfWidget` handle points at.
struct WidgetHandle {
    magic: u64,
    /// The context of the running callback (lifetime erased).
    cx: *mut WidgetCx<'static>,
    /// False in callbacks that may only read (access).
    writable: bool,
    context: usize,
    /// Values handed out by rfWidgetGetProperty: their strings live as long
    /// as the callback.
    kept: Vec<Value>,
    /// Text layouts made by rfWidgetLayoutText: they live as long as the
    /// callback. Boxed, so the handles stay valid when the list grows.
    #[allow(clippy::vec_box)]
    layouts: Vec<Box<TextHandle>>,
    /// What rfWidgetSetRegionError said (the setRegion callback).
    error: Option<String>,
    /// What rfWidgetFail said.
    failed: Option<String>,
    /// What rfWidgetSetClipboard gave in a callback that only reads (copy).
    clip: Option<Clip>,
}

/// What an `RfTextLayout` handle points at.
struct TextHandle {
    magic: u64,
    layout: TextLayout,
}

impl Drop for TextHandle {
    fn drop(&mut self) {
        self.magic = 0; // a handle used after its callback is refused, if the memory is still there
    }
}

/// What an `RfChildren` handle points at.
struct ChildrenHandle {
    magic: u64,
    children: *mut Children<'static>,
}

/// What an `RfPainter` handle points at.
struct PainterHandle {
    magic: u64,
    painter: *mut Painter<'static>,
    /// The node's computed text style, for a NULL `RfTextStyle`.
    text: TextStyle,
}

/// What an `RfAccessBuilder` handle points at.
struct AccessHandle {
    magic: u64,
    builder: *mut AccessBuilder,
}

/// What an `RfInspectBuilder` handle points at.
struct InspectHandle {
    magic: u64,
    builder: *mut InspectBuilder<'static>,
}

/// The callback tables of a type. The pointers in them are the app's; it
/// promised (by registering) that they may be called on the owner thread.
/// The second is all NULL when the app chained no `RfNativeWidgetInspectInfo`,
/// the third says "nothing to select" when it chained no `RfNativeWidgetSelectInfo`.
#[derive(Clone, Copy)]
struct Table(RfNativeWidgetInfo, RfNativeWidgetInspectInfo, RfNativeWidgetSelectInfo);
unsafe impl Send for Table {}
unsafe impl Sync for Table {}

/// The callbacks of one C native widget type, shared by its instances.
/// Registering the type again replaces the table for every instance
/// (hot reload); a removed owner retires it. Instances look at the
/// generation (one atomic load per callback) and copy the table when it moved.
pub(crate) struct TypeCell {
    table: std::sync::Mutex<Table>,
    generation: AtomicU32,
    retired: AtomicBool,
    budget_us: AtomicU32,
    owner: AtomicU64,
    name: String,
}

impl TypeCell {
    pub(crate) fn retire(&self) {
        self.retired.store(true, Ordering::Relaxed);
    }
    pub(crate) fn owner(&self) -> RfOwner {
        self.owner.load(Ordering::Relaxed)
    }
    pub(crate) fn set_budget(&self, microseconds: u32) {
        self.budget_us.store(microseconds, Ordering::Relaxed);
    }
}

/// One C widget instance.
struct CWidget {
    /// A copy of the type's table, as of generation `seen`.
    table: Cell<Table>,
    cell: Arc<TypeCell>,
    seen: Cell<u32>,
    /// rfWidgetFail was called: no more callbacks until the type is registered again.
    failed: Cell<bool>,
    instance: *mut c_void,
    /// Counts running callbacks of the context (see `CContext::busy`).
    busy: Arc<AtomicU32>,
    /// The cursor keywords returned so far (atom, name). Only added to, so
    /// a name handed out stays valid while the widget lives.
    cursors: std::cell::RefCell<Vec<(RfAtom, Arc<str>)>>,
    /// Names of atoms, to turn the cursor atom into its keyword.
    remote: renderfi::Remote,
    /// The `RfContext` the widget belongs to (as a number: it is only handed back).
    context: usize,
}

// The instance pointer belongs to the app; callbacks run on the owner thread only.
unsafe impl Send for CWidget {}

/// Marks "inside a callback" while it lives.
pub(crate) struct Busy<'a>(&'a AtomicU32);

impl<'a> Busy<'a> {
    pub(crate) fn enter(counter: &'a AtomicU32) -> Busy<'a> {
        counter.fetch_add(1, Ordering::Relaxed);
        Busy(counter)
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::Relaxed);
    }
}

impl CWidget {
    /// The callbacks to call, or None when the widget failed or its type
    /// was retired (then it gets no callbacks).
    fn table(&self) -> Option<Table> {
        let generation = self.cell.generation.load(Ordering::Acquire);
        if generation != self.seen.get() {
            self.table.set(*self.cell.table.lock().unwrap_or_else(|e| e.into_inner()));
            self.seen.set(generation);
            self.failed.set(false); // registered again: another try
        }
        (!self.failed.get() && !self.cell.retired.load(Ordering::Relaxed)).then(|| self.table.get())
    }

    /// Run `f` with an `RfWidget` handle for `cx`. `what` names the callback in diagnostics.
    fn with_handle<R>(&self, cx: &WidgetCx, writable: bool, what: &str, f: impl FnOnce(RfWidget) -> R) -> R {
        self.with_handle_all(cx, writable, what, f).0
    }

    /// Like `with_handle`, and what the callback gave rfWidgetSetRegionError.
    fn with_handle_error<R>(&self, cx: &WidgetCx, writable: bool, what: &str, f: impl FnOnce(RfWidget) -> R) -> (R, Option<String>) {
        let (r, error, _) = self.with_handle_all(cx, writable, what, f);
        (r, error)
    }

    /// Like `with_handle`, with what the callback gave rfWidgetSetRegionError
    /// and, in a callback that only reads, rfWidgetSetClipboard.
    /// A failure (rfWidgetFail) and a callback over its owner's time budget
    /// become diagnostics.
    fn with_handle_all<R>(&self, cx: &WidgetCx, writable: bool, what: &str, f: impl FnOnce(RfWidget) -> R) -> (R, Option<String>, Option<Clip>) {
        let budget = self.cell.budget_us.load(Ordering::Relaxed);
        let start = (budget != 0).then(renderfi::time::Instant::now);
        let mut h = WidgetHandle { magic: WIDGET_MAGIC, cx: cx as *const WidgetCx as *mut WidgetCx<'static>, writable, context: self.context, kept: Vec::new(), layouts: Vec::new(), error: None, failed: None, clip: None };
        let r = {
            let _busy = Busy::enter(&self.busy);
            f(&mut h as *mut WidgetHandle as RfWidget)
        };
        let late = start.map(|s| s.elapsed()).filter(|t| t.as_micros() > budget as u128);
        if h.failed.is_some() || late.is_some() {
            let c = unsafe { crate::ctx_ref(self.context as RfContext) }.expect("the context outlives its widgets");
            let p = crate::owner::plugins(c);
            let (owner, node) = (self.cell.owner(), cx.node().0);
            let ty = cx.context().node(cx.node()).map_or(0, |n| n.ty.0);
            if let Some(why) = h.failed.take() {
                self.failed.set(true);
                p.report(RF_SEVERITY_ERROR, owner, node, ty, format!("{} {what} failed: {why}", self.cell.name));
            }
            if let Some(t) = late {
                p.report(RF_SEVERITY_WARNING, owner, node, ty, format!("{} {what} took {} us (budget {budget} us)", self.cell.name, t.as_micros()));
            }
        }
        (r, h.error.take(), h.clip.take())
    }
}

/// The style a C caller gave (NULL: `base`). Err: the result for a wrong sType.
unsafe fn style_arg(p: *const RfTextStyle, base: TextStyle) -> Result<TextStyle, RfResult> {
    let Some(s) = (unsafe { p.as_ref() }) else { return Ok(base) };
    if s.sType != RF_STRUCTURE_TYPE_TEXT_STYLE {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, "RfTextStyle.sType must be RF_STRUCTURE_TYPE_TEXT_STYLE"));
    }
    Ok(TextStyle { color: s.color, font_size: if s.fontSize > 0.0 { s.fontSize } else { base.font_size }, weight: if s.bold != 0 { 700 } else { 400 }, family: if s.monospace != 0 { FontFamily::MONO } else { FontFamily::SANS }, ..base })
}

fn empty_event(ty: RfWidgetEventType) -> RfWidgetEvent {
    RfWidgetEvent { sType: RF_STRUCTURE_TYPE_WIDGET_EVENT, pNext: std::ptr::null(), r#type: ty, x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, button: 0, buttons: 0, key: RF_KEY_UNKNOWN, character: 0, modifiers: 0, text: std::ptr::null(), textLength: 0, time: 0.0, accessId: 0, command: RF_EDIT_COMMAND_COPY, pData: std::ptr::null(), dataLength: 0 }
}

fn button_to_c(b: PointerButton) -> RfPointerButton {
    b.index() as RfPointerButton
}

impl NativeWidget for CWidget {
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let f = self.table()?.0.measure?;
        let (mut w, mut h) = (0.0f32, 0.0f32);
        let has = self.with_handle(cx, true, "measure", |handle| unsafe { f(self.instance, handle, available.width, available.height, &mut w, &mut h) });
        (has != 0).then_some(Size::new(w, h))
    }

    fn paint(&mut self, cx: &mut WidgetCx, painter: &mut Painter) {
        let Some(f) = self.table().and_then(|t| t.0.paint) else { return };
        let mut p = PainterHandle { magic: PAINTER_MAGIC, painter: std::ptr::from_mut(painter).cast::<Painter<'static>>(), text: cx.text_style() };
        self.with_handle(cx, true, "paint", |handle| unsafe { f(self.instance, handle, &mut p as *mut PainterHandle as RfPainter) });
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let Some(f) = self.table().and_then(|t| t.0.event) else { return Handled::No };
        let text = |ty, t: &str| RfWidgetEvent { text: t.as_ptr() as *const c_char, textLength: t.len(), ..empty_event(ty) };
        let e = match event {
            Event::PointerDown { x, y, button, mods } => RfWidgetEvent { x: *x, y: *y, button: button_to_c(*button), modifiers: mods_to_c(mods), ..empty_event(RF_WIDGET_EVENT_POINTER_DOWN) },
            Event::PointerMove { x, y, buttons, mods } => RfWidgetEvent { x: *x, y: *y, buttons: *buttons, modifiers: mods_to_c(mods), ..empty_event(RF_WIDGET_EVENT_POINTER_MOVE) },
            Event::PointerUp { x, y, button, mods } => RfWidgetEvent { x: *x, y: *y, button: button_to_c(*button), modifiers: mods_to_c(mods), ..empty_event(RF_WIDGET_EVENT_POINTER_UP) },
            Event::PointerEnter => empty_event(RF_WIDGET_EVENT_POINTER_ENTER),
            Event::PointerLeave => empty_event(RF_WIDGET_EVENT_POINTER_LEAVE),
            Event::Wheel { x, y, dx, dy, mods } => RfWidgetEvent { x: *x, y: *y, dx: *dx, dy: *dy, modifiers: mods_to_c(mods), ..empty_event(RF_WIDGET_EVENT_WHEEL) },
            Event::Key { key, pressed, mods } => RfWidgetEvent {
                key: key_to_c(key),
                character: match key {
                    renderfi::Key::Char(c) => *c as u32,
                    renderfi::Key::F(n) => *n as u32,
                    _ => 0,
                },
                modifiers: mods_to_c(mods),
                ..empty_event(if *pressed { RF_WIDGET_EVENT_KEY_DOWN } else { RF_WIDGET_EVENT_KEY_UP })
            },
            Event::Text(t) => text(RF_WIDGET_EVENT_TEXT, t),
            Event::ImePreedit(t) => text(RF_WIDGET_EVENT_IME_PREEDIT, t),
            Event::FocusIn => empty_event(RF_WIDGET_EVENT_FOCUS_IN),
            Event::FocusOut => empty_event(RF_WIDGET_EVENT_FOCUS_OUT),
            Event::DropOver { x, y } => RfWidgetEvent { x: *x, y: *y, ..empty_event(RF_WIDGET_EVENT_DROP_OVER) },
            Event::DropLeave => empty_event(RF_WIDGET_EVENT_DROP_LEAVE),
            Event::Drop { x, y, mime, data } => RfWidgetEvent { x: *x, y: *y, pData: data.as_ptr(), dataLength: data.len(), ..text(RF_WIDGET_EVENT_DROP, mime) },
            Event::Frame { time } => RfWidgetEvent { time: *time, ..empty_event(RF_WIDGET_EVENT_FRAME) },
            Event::AccessAction { id, action } => RfWidgetEvent { accessId: *id, ..text(RF_WIDGET_EVENT_ACCESS_ACTION, action) },
            // (C widgets cannot describe parts with a number yet: no part has one)
            Event::AccessSetValue { .. } => return Handled::No,
        };
        let used = self.with_handle(cx, true, "event", |handle| unsafe { f(self.instance, handle, &e) });
        if used != 0 { Handled::Yes } else { Handled::No }
    }

    /// An edit command is an event for a C widget (RF_WIDGET_EVENT_COMMAND).
    fn command(&mut self, cx: &mut WidgetCx, command: EditCommand) -> Handled {
        let Some(f) = self.table().and_then(|t| t.0.event) else { return Handled::No };
        let command = match command {
            EditCommand::Copy => RF_EDIT_COMMAND_COPY,
            EditCommand::Cut => RF_EDIT_COMMAND_CUT,
            EditCommand::Paste => RF_EDIT_COMMAND_PASTE,
            EditCommand::SelectAll => RF_EDIT_COMMAND_SELECT_ALL,
            EditCommand::Undo => RF_EDIT_COMMAND_UNDO,
            EditCommand::Redo => RF_EDIT_COMMAND_REDO,
        };
        let e = RfWidgetEvent { command, ..empty_event(RF_WIDGET_EVENT_COMMAND) };
        let used = self.with_handle(cx, true, "event", |handle| unsafe { f(self.instance, handle, &e) });
        if used != 0 { Handled::Yes } else { Handled::No }
    }

    /// What the type said it offers (`RfNativeWidgetSelectInfo.kind`).
    fn selectable(&self) -> Selectable<'_> {
        match self.table.get().2.kind {
            RF_WIDGET_SELECT_WHOLE => Selectable::Whole,
            RF_WIDGET_SELECT_OWN => Selectable::Own,
            _ => Selectable::None,
        }
    }

    fn copy(&self, cx: &WidgetCx, _range: std::ops::Range<usize>) -> Option<Clip> {
        let f = self.table()?.2.copy?;
        let (has, _, clip) = self.with_handle_all(cx, false, "copy", |handle| unsafe { f(self.instance, handle) });
        clip.filter(|_| has != 0)
    }

    fn cursor(&self, x: f32, y: f32) -> Option<&str> {
        let f = self.table()?.0.cursor?;
        let _busy = Busy::enter(&self.busy);
        let atom = unsafe { f(self.instance, x, y) };
        let mut known = self.cursors.borrow_mut();
        let at = match known.iter().position(|(a, _)| *a == atom) {
            Some(i) => i,
            None => {
                known.push((atom, self.remote.atom_name(Atom(atom))?));
                known.len() - 1
            }
        };
        // SAFETY: the text is owned by an `Arc` in `self.cursors`, which is
        // never removed: it lives as long as `self`.
        let p: *const str = &*known[at].1;
        Some(unsafe { &*p })
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[Atom]) {
        let Some(f) = self.table().and_then(|t| t.0.propsChanged) else { return };
        let atoms: Vec<RfAtom> = changed.iter().map(|a| a.0).collect();
        self.with_handle(cx, true, "propsChanged", |handle| unsafe { f(self.instance, handle, atoms.as_ptr(), atoms.len() as u32) });
    }

    fn places_children(&self) -> bool {
        self.table.get().0.layout.is_some()
    }

    /// What the type said (`RfNativeWidgetInfo.takesText`).
    fn takes_text(&self) -> bool {
        self.table.get().0.takesText != 0
    }

    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        self.layout_children(cx, size, children);
    }

    fn access(&self, cx: &WidgetCx, builder: &mut AccessBuilder) {
        let Some(f) = self.table().and_then(|t| t.0.access) else { return };
        let mut b = AccessHandle { magic: ACCESS_MAGIC, builder };
        self.with_handle(cx, false, "access", |handle| unsafe { f(self.instance, handle, &mut b as *mut AccessHandle as RfAccessBuilder) });
    }

    fn inspect(&self, cx: &WidgetCx, builder: &mut InspectBuilder) {
        let Some(table) = self.table() else { return };
        let Some(f) = table.1.inspect else {
            // renderfi's default: the parts the access callback describes
            return renderfi::native::access_regions(self, cx, builder);
        };
        let mut b = InspectHandle { magic: INSPECT_MAGIC, builder: std::ptr::from_mut(builder).cast::<InspectBuilder<'static>>() };
        self.with_handle(cx, false, "inspect", |handle| unsafe { f(self.instance, handle, &mut b as *mut InspectHandle as RfInspectBuilder) });
    }

    fn set_region(&mut self, cx: &mut WidgetCx, part: &RegionPath, name: &str, value: &Value) -> Result<(), String> {
        let Some(table) = self.table() else { return Err(format!("the widget failed: it does not change '{name}' of '{part}'")) };
        let Some(f) = table.1.setRegion else { return Err(format!("the widget has no setRegion callback: it does not change '{name}' of '{part}'")) };
        let path = part.to_string();
        let v = value_to_c(value);
        let (r, error) = self.with_handle_error(cx, true, "setRegion", |handle| unsafe { f(self.instance, handle, path.as_ptr() as *const c_char, path.len(), name.as_ptr() as *const c_char, name.len(), &v) });
        if r >= 0 { Ok(()) } else { Err(error.unwrap_or_else(|| format!("setRegion of '{name}' of '{part}' returned {r}"))) }
    }
}

impl CWidget {
    fn layout_children(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        let Some(f) = self.table().and_then(|t| t.0.layout) else { return };
        let mut c = ChildrenHandle { magic: CHILDREN_MAGIC, children: std::ptr::from_mut(children).cast::<Children<'static>>() };
        self.with_handle(cx, true, "layout", |handle| unsafe { f(self.instance, handle, size.width, size.height, &mut c as *mut ChildrenHandle as RfChildren) });
    }
}

impl Drop for CWidget {
    fn drop(&mut self) {
        // The newest table of the type, not the copy of this instance: when
        // the type was registered again (hot reload), the functions and the
        // user data of the old table may be gone (the old code unloaded).
        let table = *self.cell.table.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(f) = table.0.destroy {
            let _busy = Busy::enter(&self.busy);
            unsafe { f(table.0.userData, self.instance) };
        }
    }
}

/// The struct with sType `ty` in a pNext chain, if there is one. `T` must
/// be the struct of that sType.
pub(crate) unsafe fn find_in_chain<T: Copy>(mut next: *const c_void, ty: RfStructureType) -> Option<T> {
    /// How every extensible struct starts.
    #[repr(C)]
    struct Header {
        s_type: RfStructureType,
        next: *const c_void,
    }
    while !next.is_null() {
        let h = unsafe { &*(next as *const Header) };
        if h.s_type == ty {
            return Some(unsafe { *(next as *const T) });
        }
        next = h.next;
    }
    None
}

/// Make the registered type `ty` a native widget driven by `info`'s
/// callbacks. A type that is a C native widget already gets the new table
/// for its existing nodes too (their instances stay): hot reload.
pub(crate) fn make_native(c: &crate::CContext, ui: &mut Ui, ty: TypeId, name: &str, info: RfNativeWidgetInfo) -> RfResult {
    if info.paint.is_none() {
        return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: RfNativeWidgetInfo needs a paint callback");
    }
    let none = RfNativeWidgetInspectInfo { sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_INSPECT_INFO, pNext: std::ptr::null(), inspect: None, setRegion: None };
    let tools = unsafe { find_in_chain::<RfNativeWidgetInspectInfo>(info.pNext, RF_STRUCTURE_TYPE_NATIVE_WIDGET_INSPECT_INFO) }.unwrap_or(none);
    let nothing = RfNativeWidgetSelectInfo { sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_SELECT_INFO, pNext: std::ptr::null(), kind: RF_WIDGET_SELECT_NONE, copy: None };
    let select = unsafe { find_in_chain::<RfNativeWidgetSelectInfo>(info.pNext, RF_STRUCTURE_TYPE_NATIVE_WIDGET_SELECT_INFO) }.unwrap_or(nothing);
    if !matches!(select.kind, RF_WIDGET_SELECT_NONE | RF_WIDGET_SELECT_WHOLE | RF_WIDGET_SELECT_OWN) {
        return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: RfNativeWidgetSelectInfo.kind must be RF_WIDGET_SELECT_NONE, RF_WIDGET_SELECT_WHOLE or RF_WIDGET_SELECT_OWN");
    }
    let table = Table(info, tools, select);
    let plugins = crate::owner::plugins(c);
    let owner = plugins.current();
    let budget = plugins.budget(owner);
    if let Some(cell) = plugins.natives.get(&ty.0) {
        *cell.table.lock().unwrap_or_else(|e| e.into_inner()) = table;
        cell.owner.store(owner, Ordering::Relaxed);
        cell.budget_us.store(budget, Ordering::Relaxed);
        cell.retired.store(false, Ordering::Relaxed);
        cell.generation.fetch_add(1, Ordering::Release);
        return RF_SUCCESS;
    }
    let cell = Arc::new(TypeCell {
        table: std::sync::Mutex::new(table),
        generation: AtomicU32::new(0),
        retired: AtomicBool::new(false),
        budget_us: AtomicU32::new(budget),
        owner: AtomicU64::new(owner),
        name: format!("<{name}>"),
    });
    plugins.natives.insert(ty.0, cell.clone());
    let (remote, busy, context) = (ui.remote(), c.busy.clone(), c as *const crate::CContext as usize);
    ui.make_native(ty, move |cx| {
        let generation = cell.generation.load(Ordering::Acquire);
        let table = *cell.table.lock().unwrap_or_else(|e| e.into_inner());
        let w = CWidget {
            table: Cell::new(table),
            cell: cell.clone(),
            seen: Cell::new(generation),
            failed: Cell::new(false),
            instance: table.0.userData,
            busy: busy.clone(),
            cursors: Default::default(),
            remote: remote.clone(),
            context,
        };
        let mut w = w;
        if let Some(create) = w.table().and_then(|t| t.0.create) {
            w.instance = w.with_handle(cx, true, "create", |handle| unsafe { create(table.0.userData, handle) });
        }
        Box::new(w)
    });
    RF_SUCCESS
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetFail(widget_: RfWidget, message: *const c_char, messageLength: usize) -> RfResult {
    guard(|| {
        let h = match unsafe { widget(widget_, false) } {
            Ok((h, _)) => h,
            Err(r) => return r,
        };
        let Some(message) = (unsafe { str_arg(message, messageLength) }) else { return crate::bad_text("message") };
        h.failed = Some(message.to_string());
        RF_SUCCESS
    })
}

// ---- rfWidget* -------------------------------------------------------------

/// The context behind an `RfWidget`, or the error to return.
unsafe fn widget<'a>(w: RfWidget, write: bool) -> Result<(&'a mut WidgetHandle, &'a mut WidgetCx<'static>), RfResult> {
    let h = unsafe { (w as *mut WidgetHandle).as_mut() }.filter(|h| h.magic == WIDGET_MAGIC).ok_or(RF_ERROR_INVALID_HANDLE)?;
    if write && !h.writable {
        return Err(fail(RF_ERROR_INVALID_ARGUMENT, "this callback may only read: ask for changes from an event"));
    }
    let cx = unsafe { &mut *h.cx };
    Ok((h, cx))
}

/// Run a request (`f`) on the widget context.
unsafe fn request(w: RfWidget, f: impl FnOnce(&mut WidgetCx)) -> RfResult {
    match unsafe { widget(w, true) } {
        Ok((_, cx)) => {
            f(cx);
            RF_SUCCESS
        }
        Err(r) => r,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetGetState(widget_: RfWidget, pState: *mut RfWidgetState) -> RfResult {
    guard(|| {
        let (h, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pState.as_mut() }) else { return crate::null_arg("pState") };
        let (size, text) = (cx.size(), cx.text_style());
        *out = RfWidgetState {
            sType: RF_STRUCTURE_TYPE_WIDGET_STATE,
            pNext: std::ptr::null(),
            context: h.context as RfContext,
            node: cx.node().0,
            width: size.width,
            height: size.height,
            pixelScale: cx.pixel_scale(),
            time: cx.time(),
            focused: cx.is_focused() as RfBool32,
            color: text.color,
            fontSize: text.font_size,
            bold: text.bold() as RfBool32,
            monospace: (text.family == FontFamily::MONO) as RfBool32,
            focusVisible: cx.focus_visible() as RfBool32,
            disabled: cx.is_disabled() as RfBool32,
        };
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetGetProperty(widget_: RfWidget, property: RfAtom, pValue: *mut RfValue) -> RfResult {
    guard(|| {
        let (h, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pValue.as_mut() }) else { return crate::null_arg("pValue") };
        match cx.context().get(cx.node(), Atom(property)) {
            Ok(v) => {
                *out = value_to_c(&v);
                h.kept.push(v); // the string stays until the callback returns
                RF_SUCCESS
            }
            Err(e) => crate::err(&e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetGetVariable(widget_: RfWidget, name: *const c_char, nameLength: usize, pValue: *mut *const c_char, pLength: *mut usize) -> RfResult {
    guard(|| {
        let (_, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        if pValue.is_null() || pLength.is_null() {
            return crate::null_arg("pValue or pLength");
        }
        match cx.var(name) {
            Some(v) => {
                unsafe {
                    *pValue = v.as_ptr() as *const c_char;
                    *pLength = v.len();
                }
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetMeasureText(widget_: RfWidget, text: *const c_char, textLength: usize, pStyle: *const RfTextStyle, maxWidth: f32, pWidth: *mut f32, pHeight: *mut f32) -> RfResult {
    guard(|| {
        let (_, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(text) = (unsafe { str_arg(text, textLength) }) else { return crate::bad_text("text") };
        if pWidth.is_null() || pHeight.is_null() {
            return crate::null_arg("pWidth or pHeight");
        }
        let style = match unsafe { style_arg(pStyle, cx.text_style()) } {
            Ok(s) => s,
            Err(r) => return r,
        };
        let t = cx.text_layout(text, &style, (maxWidth > 0.0).then_some(maxWidth));
        unsafe {
            *pWidth = t.width();
            *pHeight = t.height();
        }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetGetMode(widget_: RfWidget, pMode: *mut RfMode) -> RfResult {
    guard(|| {
        let (_, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pMode.as_mut() }) else { return crate::null_arg("pMode") };
        *out = cx.mode() as RfMode;
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestRepaint(widget_: RfWidget) -> RfResult {
    guard(|| {
        unsafe { request(widget_, |cx| cx.request_repaint()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestLayout(widget_: RfWidget) -> RfResult {
    guard(|| {
        unsafe { request(widget_, |cx| cx.request_layout()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestFrame(widget_: RfWidget) -> RfResult {
    guard(|| {
        unsafe { request(widget_, |cx| cx.request_frame()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestTick(widget_: RfWidget) -> RfResult {
    guard(|| {
        unsafe { request(widget_, |cx| cx.request_tick()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestTickAt(widget_: RfWidget, time: f64) -> RfResult {
    guard(|| {
        unsafe { request(widget_, |cx| cx.request_tick_at(time)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetMoveChild(widget_: RfWidget, index: u32, pPlacement: *const RfChildPlacement) -> RfResult {
    guard(|| {
        let Some(p) = (unsafe { pPlacement.as_ref() }) else { return crate::null_arg("pPlacement") };
        unsafe { request(widget_, |cx| cx.move_child(index as usize, p.transform, p.opacity)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetSetChildSpace(widget_: RfWidget, pSpace: *const RfChildSpace) -> RfResult {
    guard(|| {
        let Some(s) = (unsafe { pSpace.as_ref() }) else { return crate::null_arg("pSpace") };
        unsafe { request(widget_, |cx| cx.set_child_space(child_space_from_c(s))) }
    })
}

/// An `RfChildSpace` as the engine's `ChildSpace` (the paint order is not in the C API).
fn child_space_from_c(s: &RfChildSpace) -> renderfi::native::ChildSpace {
    let has = |bit: u32| s.flags & bit != 0;
    renderfi::native::ChildSpace {
        perspective: (s.perspective > 0.0).then_some(s.perspective),
        origin: has(RF_CHILD_SPACE_ORIGIN_BIT).then_some((s.originX, s.originY)),
        shared: has(RF_CHILD_SPACE_SHARED_BIT),
        backface_hidden: has(RF_CHILD_SPACE_BACKFACE_HIDDEN_BIT),
        order: None,
        animating: has(RF_CHILD_SPACE_ANIMATING_BIT),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetFocus(widget_: RfWidget) -> RfResult {
    guard(|| {
        unsafe { request(widget_, |cx| cx.focus()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetSetClipboard(widget_: RfWidget, pContent: *const RfClipboardContent) -> RfResult {
    guard(|| {
        let (h, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(c) = (unsafe { pContent.as_ref() }) else { return crate::null_arg("pContent") };
        if c.sType != RF_STRUCTURE_TYPE_CLIPBOARD_CONTENT {
            return fail(RF_ERROR_INVALID_ARGUMENT, "RfClipboardContent.sType must be RF_STRUCTURE_TYPE_CLIPBOARD_CONTENT");
        }
        let Some(text) = (unsafe { str_arg(c.text, c.textLength) }) else { return crate::bad_text("pContent->text") };
        let html = match c.html.is_null() {
            true => None,
            false => match unsafe { str_arg(c.html, c.htmlLength) } {
                Some(h) => Some(h.to_string()),
                None => return crate::bad_text("pContent->html"),
            },
        };
        let clip = Clip { text: text.to_string(), html };
        // in an event the host copies it after the event; in the copy
        // callback it is the answer
        if h.writable { cx.copy_clip(clip) } else { h.clip = Some(clip) }
        RF_SUCCESS
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestPaste(widget_: RfWidget) -> RfResult {
    guard(|| {
        unsafe { request(widget_, |cx| cx.request_paste()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetPaintFocusRing(widget_: RfWidget, painter: RfPainter, pRect: *const RfRect, radius: f32, pDrawn: *mut RfBool32) -> RfResult {
    guard(|| {
        let cx = match unsafe { widget(widget_, false) } {
            Ok((_, cx)) => cx,
            Err(r) => return r,
        };
        let mut drawn = false;
        let r = unsafe { paint_rect(painter, pRect, |p, r| drawn = cx.focus_ring(p, r, radius)) };
        if let Some(out) = unsafe { pDrawn.as_mut() } {
            *out = drawn as RfBool32;
        }
        r
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetEmit(widget_: RfWidget, name: *const c_char, nameLength: usize, pPayload: *const RfValue) -> RfResult {
    guard(|| {
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        let payload = match unsafe { pPayload.as_ref() } {
            Some(v) => match value_from_c(v) {
                Some(v) => v,
                None => return RF_ERROR_INVALID_ARGUMENT,
            },
            None => Value::Null,
        };
        unsafe { request(widget_, |cx| cx.emit(name, payload)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetSetProperty(widget_: RfWidget, property: RfAtom, pValue: *const RfValue) -> RfResult {
    guard(|| {
        let Some(value) = unsafe { pValue.as_ref() }.and_then(value_from_c) else { return crate::bad_value("pValue") };
        unsafe {
            request(widget_, |cx| {
                let name = cx.context().atom_name(Atom(property)).unwrap_or_default();
                cx.set(&name, value);
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetSetImeArea(widget_: RfWidget, pCaret: *const RfRect) -> RfResult {
    guard(|| {
        let caret = unsafe { pCaret.as_ref() }.map(rect_from_c);
        unsafe {
            request(widget_, |cx| match caret {
                Some(r) => cx.set_ime_area(r),
                None => cx.clear_ime_area(),
            })
        }
    })
}

fn rect_from_c(r: &RfRect) -> Rect {
    Rect::new(r.x, r.y, r.width, r.height)
}

pub(crate) fn rect_to_c(r: Rect) -> RfRect {
    RfRect { x: r.x, y: r.y, width: r.width, height: r.height }
}

/// The two-call idiom: write the count, or as many items as fit.
pub(crate) unsafe fn write_array<T>(items: impl ExactSizeIterator<Item = T>, pCount: *mut u32, pItems: *mut T) -> RfResult {
    let Some(count) = (unsafe { pCount.as_mut() }) else { return crate::null_arg("pCount") };
    let total = items.len() as u32;
    if pItems.is_null() {
        *count = total;
        return RF_SUCCESS;
    }
    let n = (*count).min(total);
    for (i, item) in items.take(n as usize).enumerate() {
        unsafe { pItems.add(i).write(item) };
    }
    *count = n;
    if n < total { RF_INCOMPLETE } else { RF_SUCCESS }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetGetChildren(widget_: RfWidget, pCount: *mut u32, pChildren: *mut RfNode) -> RfResult {
    guard(|| {
        match unsafe { widget(widget_, false) } {
            Ok((_, cx)) => unsafe { write_array(cx.children().iter().map(|n| n.0), pCount, pChildren) },
            Err(r) => r,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetMeasureChild(widget_: RfWidget, child: RfNode, availableWidth: f32, availableHeight: f32, pSize: *mut RfSize) -> RfResult {
    guard(|| {
        let (_, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pSize.as_mut() }) else { return crate::null_arg("pSize") };
        let s = cx.measure_child(renderfi::NodeId(child), Size::new(availableWidth, availableHeight));
        *out = RfSize { width: s.width, height: s.height };
        RF_SUCCESS
    })
}

// ---- rfChildren* -----------------------------------------------------------

unsafe fn children<'a>(c: RfChildren) -> Result<&'a mut Children<'static>, RfResult> {
    match unsafe { (c as *mut ChildrenHandle).as_mut() }.filter(|h| h.magic == CHILDREN_MAGIC) {
        Some(h) => Ok(unsafe { &mut *h.children }),
        None => Err(RF_ERROR_INVALID_HANDLE),
    }
}

/// Run `f` on child `index` of the list behind an `RfChildren`.
unsafe fn child(c: RfChildren, index: u32, f: impl FnOnce(&mut Children, usize) -> RfResult) -> RfResult {
    match unsafe { children(c) } {
        Ok(list) if (index as usize) < list.len() => f(list, index as usize),
        Ok(_) => fail(RF_ERROR_INVALID_ARGUMENT, "rfChildren: no child with that index"),
        Err(r) => r,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfChildrenGetCount(children_: RfChildren, pCount: *mut u32) -> RfResult {
    guard(|| {
        match (unsafe { children(children_) }, unsafe { pCount.as_mut() }) {
            (Ok(list), Some(out)) => {
                *out = list.len() as u32;
                RF_SUCCESS
            }
            (Err(r), _) => r,
            _ => RF_ERROR_INVALID_ARGUMENT,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfChildrenGetNode(children_: RfChildren, index: u32, pNode: *mut RfNode) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pNode.as_mut() }) else { return crate::null_arg("pNode") };
        unsafe {
            child(children_, index, |list, i| {
                *out = list.node(i).0;
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfChildrenMeasure(children_: RfChildren, index: u32, availableWidth: f32, availableHeight: f32, pSize: *mut RfSize) -> RfResult {
    guard(|| {
        let Some(out) = (unsafe { pSize.as_mut() }) else { return crate::null_arg("pSize") };
        unsafe {
            child(children_, index, |list, i| {
                let s = list.measure(i, Size::new(availableWidth, availableHeight));
                *out = RfSize { width: s.width, height: s.height };
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfChildrenPlace(children_: RfChildren, index: u32, pRect: *const RfRect) -> RfResult {
    guard(|| {
        let Some(r) = (unsafe { pRect.as_ref() }) else { return crate::null_arg("pRect") };
        unsafe {
            child(children_, index, |list, i| {
                list.place(i, rect_from_c(r));
                RF_SUCCESS
            })
        }
    })
}

// ---- rfTextLayout* ---------------------------------------------------------

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetLayoutText(widget_: RfWidget, text: *const c_char, textLength: usize, pStyle: *const RfTextStyle, maxWidth: f32, pLayout: *mut RfTextLayout) -> RfResult {
    guard(|| {
        let (h, cx) = match unsafe { widget(widget_, false) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let (Some(text), Some(out)) = (unsafe { str_arg(text, textLength) }, unsafe { pLayout.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
        let style = match unsafe { style_arg(pStyle, cx.text_style()) } {
            Ok(s) => s,
            Err(r) => return r,
        };
        let layout = cx.text_layout(text, &style, (maxWidth > 0.0).then_some(maxWidth));
        h.layouts.push(Box::new(TextHandle { magic: TEXT_MAGIC, layout }));
        *out = &mut **h.layouts.last_mut().unwrap() as *mut TextHandle as RfTextLayout;
        RF_SUCCESS
    })
}

/// The layout behind an `RfTextLayout`.
unsafe fn text_layout<'a>(l: RfTextLayout) -> Result<&'a TextLayout, RfResult> {
    match unsafe { (l as *const TextHandle).as_ref() }.filter(|h| h.magic == TEXT_MAGIC) {
        Some(h) => Ok(&h.layout),
        None => Err(RF_ERROR_INVALID_HANDLE),
    }
}

/// Answer a question about a layout into `*out`.
unsafe fn text_query<T>(l: RfTextLayout, out: *mut T, f: impl FnOnce(&TextLayout) -> Option<T>) -> RfResult {
    let Some(out) = (unsafe { out.as_mut() }) else { return crate::null_arg("out") };
    match unsafe { text_layout(l) }.map(f) {
        Ok(Some(v)) => {
            *out = v;
            RF_SUCCESS
        }
        Ok(None) => RF_ERROR_INVALID_ARGUMENT,
        Err(r) => r,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTextLayoutGetMetrics(layout: RfTextLayout, pMetrics: *mut RfTextMetrics) -> RfResult {
    guard(|| {
        unsafe { text_query(layout, pMetrics, |t| Some(RfTextMetrics { sType: RF_STRUCTURE_TYPE_TEXT_METRICS, pNext: std::ptr::null(), width: t.width(), height: t.height(), lineCount: t.line_count() as u32, textLength: t.text_len(), baseline: t.line(0).map_or(0.0, |l| l.baseline) })) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTextLayoutGetLine(layout: RfTextLayout, index: u32, pLine: *mut RfTextLine) -> RfResult {
    guard(|| {
        unsafe { text_query(layout, pLine, |t| t.line(index as usize).map(|l| RfTextLine { sType: RF_STRUCTURE_TYPE_TEXT_LINE, pNext: std::ptr::null(), start: l.start, end: l.end, top: l.top, height: l.height, baseline: l.baseline, width: l.width })) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTextLayoutGetCaret(layout: RfTextLayout, offset: usize, pCaret: *mut RfRect) -> RfResult {
    guard(|| {
        unsafe {
            text_query(layout, pCaret, |t| {
                let (x, top, height) = t.caret(offset);
                Some(RfRect { x, y: top, width: 0.0, height })
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTextLayoutHitTest(layout: RfTextLayout, x: f32, y: f32, pOffset: *mut usize) -> RfResult {
    guard(|| {
        unsafe { text_query(layout, pOffset, |t| Some(t.hit_test(x, y))) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfTextLayoutGetSelectionRects(layout: RfTextLayout, start: usize, end: usize, pCount: *mut u32, pRects: *mut RfRect) -> RfResult {
    guard(|| {
        match unsafe { text_layout(layout) } {
            Ok(t) => unsafe { write_array(t.selection_rects(start, end).into_iter().map(rect_to_c), pCount, pRects) },
            Err(r) => r,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintTextLayout(painter: RfPainter, layout: RfTextLayout, x: f32, y: f32, color: u32) -> RfResult {
    guard(|| {
        match unsafe { text_layout(layout) } {
            Ok(t) => unsafe {
                paint(painter, |p, _| {
                    p.draw_text(t, x, y, color);
                    RF_SUCCESS
                })
            },
            Err(r) => r,
        }
    })
}

// ---- rfPaint* --------------------------------------------------------------

/// Run `f` on the painter behind an `RfPainter`.
unsafe fn paint(p: RfPainter, f: impl FnOnce(&mut Painter, &TextStyle) -> RfResult) -> RfResult {
    match unsafe { (p as *mut PainterHandle).as_mut() }.filter(|h| h.magic == PAINTER_MAGIC) {
        Some(h) => f(unsafe { &mut *h.painter }, &h.text),
        None => RF_ERROR_INVALID_HANDLE,
    }
}

/// Like `paint`, for functions that take a rectangle.
unsafe fn paint_rect(p: RfPainter, rect: *const RfRect, f: impl FnOnce(&mut Painter, Rect)) -> RfResult {
    let Some(r) = (unsafe { rect.as_ref() }) else { return crate::null_arg("rect") };
    unsafe {
        paint(p, |painter, _| {
            f(painter, rect_from_c(r));
            RF_SUCCESS
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintRect(painter: RfPainter, pRect: *const RfRect, radius: f32, color: u32) -> RfResult {
    guard(|| {
        unsafe { paint_rect(painter, pRect, |p, r| p.rounded_rect(r, radius, color)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintGradient(painter: RfPainter, pRect: *const RfRect, radius: f32, topColor: u32, bottomColor: u32) -> RfResult {
    guard(|| {
        unsafe { paint_rect(painter, pRect, |p, r| p.gradient_rect(r, radius, topColor, bottomColor)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintBorder(painter: RfPainter, pRect: *const RfRect, radius: f32, width: f32, color: u32) -> RfResult {
    guard(|| {
        unsafe { paint_rect(painter, pRect, |p, r| p.border(r, radius, width, color)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintText(painter: RfPainter, text: *const c_char, textLength: usize, pStyle: *const RfTextStyle, x: f32, y: f32) -> RfResult {
    guard(|| {
        let Some(text) = (unsafe { str_arg(text, textLength) }) else { return crate::bad_text("text") };
        unsafe {
            paint(painter, |p, base| {
                match style_arg(pStyle, *base) {
                    Ok(style) => {
                        p.text(text, &style, x, y);
                        RF_SUCCESS
                    }
                    Err(r) => r,
                }
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPath(painter: RfPainter, pCommands: *const RfDrawCommand, commandCount: usize) -> RfResult {
    guard(|| {
        let Some(drawing) = (unsafe { drawing_from_c(pCommands, commandCount) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfPaintPath: bad commands") };
        unsafe {
            paint(painter, |p, _| {
                p.drawing(&drawing, 0.0, 0.0);
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintImage(painter: RfPainter, name: *const c_char, nameLength: usize, pRect: *const RfRect) -> RfResult {
    guard(|| {
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        let mut found = false;
        let r = unsafe { paint_rect(painter, pRect, |p, r| found = p.image(name, r)) };
        if r == RF_SUCCESS && !found { RF_EMPTY } else { r }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPushClip(painter: RfPainter, pRect: *const RfRect, radius: f32) -> RfResult {
    guard(|| {
        unsafe { paint_rect(painter, pRect, |p, r| p.push_clip(r, radius)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPopClip(painter: RfPainter) -> RfResult {
    guard(|| {
        unsafe {
            paint(painter, |p, _| {
                p.pop_clip();
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPushTransform(painter: RfPainter, pMatrix: *const f32) -> RfResult {
    guard(|| {
        if pMatrix.is_null() {
            return crate::null_arg("pMatrix");
        }
        let m = unsafe { *(pMatrix as *const [f32; 6]) };
        unsafe {
            paint(painter, |p, _| {
                p.push_transform(m);
                RF_SUCCESS
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPopTransform(painter: RfPainter) -> RfResult {
    guard(|| {
        unsafe {
            paint(painter, |p, _| {
                p.pop_transform();
                RF_SUCCESS
            })
        }
    })
}

// ---- rfAccess* -------------------------------------------------------------

unsafe fn access(b: RfAccessBuilder, f: impl FnOnce(&mut AccessBuilder)) -> RfResult {
    match unsafe { (b as *mut AccessHandle).as_mut() }.filter(|h| h.magic == ACCESS_MAGIC) {
        Some(h) => {
            f(unsafe { &mut *h.builder });
            RF_SUCCESS
        }
        None => RF_ERROR_INVALID_HANDLE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAccessBegin(builder: RfAccessBuilder, id: u64, role: *const c_char, roleLength: usize, name: *const c_char, nameLength: usize, pBounds: *const RfRect) -> RfResult {
    guard(|| {
        let (Some(role), Some(name), Some(r)) = (unsafe { str_arg(role, roleLength) }, unsafe { str_arg(name, nameLength) }, unsafe { pBounds.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        unsafe { access(builder, |b| b.begin(id, role, name, rect_from_c(r))) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAccessSetValue(builder: RfAccessBuilder, value: *const c_char, valueLength: usize) -> RfResult {
    guard(|| {
        let Some(value) = (unsafe { str_arg(value, valueLength) }) else { return crate::bad_text("value") };
        unsafe { access(builder, |b| b.value(value)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAccessAddAction(builder: RfAccessBuilder, action: *const c_char, actionLength: usize) -> RfResult {
    guard(|| {
        let Some(action) = (unsafe { str_arg(action, actionLength) }) else { return crate::bad_text("action") };
        unsafe { access(builder, |b| b.action(action)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAccessEnd(builder: RfAccessBuilder) -> RfResult {
    guard(|| {
        unsafe { access(builder, |b| b.end()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfChildrenPlaceWith(children_: RfChildren, index: u32, pRect: *const RfRect, pPlacement: *const RfChildPlacement) -> RfResult {
    guard(|| {
        let (Some(r), Some(p)) = (unsafe { pRect.as_ref() }, unsafe { pPlacement.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        unsafe {
            child(children_, index, |list, i| {
                list.place_with(i, rect_from_c(r), p.transform, p.opacity);
                RF_SUCCESS
            })
        }
    })
}

// ---- rfInspect* ------------------------------------------------------------

unsafe fn inspect(b: RfInspectBuilder, f: impl FnOnce(&mut InspectBuilder)) -> RfResult {
    match unsafe { (b as *mut InspectHandle).as_mut() }.filter(|h| h.magic == INSPECT_MAGIC) {
        Some(h) => {
            f(unsafe { &mut *h.builder });
            RF_SUCCESS
        }
        None => RF_ERROR_INVALID_HANDLE,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectBegin(builder: RfInspectBuilder, kind: *const c_char, kindLength: usize, id: *const c_char, idLength: usize, pRect: *const RfRect) -> RfResult {
    guard(|| {
        let (Some(kind), Some(id), Some(r)) = (unsafe { str_arg(kind, kindLength) }, unsafe { str_arg(id, idLength) }, unsafe { pRect.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
        unsafe { inspect(builder, |b| b.begin(kind, id, rect_from_c(r))) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectEnd(builder: RfInspectBuilder) -> RfResult {
    guard(|| {
        unsafe { inspect(builder, |b| b.end()) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectSetLabel(builder: RfInspectBuilder, label: *const c_char, labelLength: usize) -> RfResult {
    guard(|| {
        let Some(label) = (unsafe { str_arg(label, labelLength) }) else { return crate::bad_text("label") };
        unsafe { inspect(builder, |b| b.label(label)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectSetState(builder: RfInspectBuilder, state: RfRegionStateFlags) -> RfResult {
    guard(|| {
        unsafe {
            inspect(builder, |b| {
                b.selected(state & RF_REGION_STATE_SELECTED_BIT != 0);
                b.hover(state & RF_REGION_STATE_HOVER_BIT != 0);
                b.focused(state & RF_REGION_STATE_FOCUSED_BIT != 0);
                b.disabled(state & RF_REGION_STATE_DISABLED_BIT != 0);
            })
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectAddProperty(builder: RfInspectBuilder, name: *const c_char, nameLength: usize, pValue: *const RfValue, editable: RfBool32) -> RfResult {
    guard(|| {
        let (Some(name), Some(value)) = (unsafe { str_arg(name, nameLength) }, unsafe { pValue.as_ref() }.and_then(value_from_c)) else { return RF_ERROR_INVALID_ARGUMENT };
        unsafe { inspect(builder, |b| if editable != 0 { b.edit(name, value) } else { b.prop(name, value) }) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectAddChoice(builder: RfInspectBuilder, name: *const c_char, nameLength: usize, value: *const c_char, valueLength: usize, choices: *const c_char, choicesLength: usize, editable: RfBool32) -> RfResult {
    guard(|| {
        let (Some(name), Some(value), Some(choices)) = (unsafe { str_arg(name, nameLength) }, unsafe { str_arg(value, valueLength) }, unsafe { str_arg(choices, choicesLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
        let words: Vec<&str> = choices.lines().map(str::trim).filter(|w| !w.is_empty()).collect();
        unsafe { inspect(builder, |b| b.choice(name, value, &words, editable != 0)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectAddVariable(builder: RfInspectBuilder, name: *const c_char, nameLength: usize) -> RfResult {
    guard(|| {
        let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return crate::bad_text("name") };
        unsafe { inspect(builder, |b| b.var(name)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfInspectSetAccessId(builder: RfInspectBuilder, accessId: u64) -> RfResult {
    guard(|| {
        unsafe { inspect(builder, |b| b.access(accessId)) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetSetRegionError(widget_: RfWidget, message: *const c_char, messageLength: usize) -> RfResult {
    guard(|| {
        let Some(message) = (unsafe { str_arg(message, messageLength) }) else { return crate::bad_text("message") };
        match unsafe { widget(widget_, false) } {
            Ok((h, _)) => {
                h.error = Some(message.to_string());
                RF_SUCCESS
            }
            Err(r) => r,
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfChildrenSetSpace(children_: RfChildren, pSpace: *const RfChildSpace) -> RfResult {
    guard(|| {
        let Some(s) = (unsafe { pSpace.as_ref() }) else { return crate::null_arg("pSpace") };
        match unsafe { children(children_) } {
            Ok(list) => {
                list.set_space(child_space_from_c(s));
                RF_SUCCESS
            }
            Err(r) => r,
        }
    })
}
