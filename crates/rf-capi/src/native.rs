//! Native widgets from C: a table of callbacks (`RfNativeWidgetInfo`,
//! chained to `RfTypeCreateInfo.pNext`) becomes a `renderfi::NativeWidget`,
//! and the `rfWidget*`, `rfPaint*` and `rfAccess*` functions are the C side
//! of `WidgetCx`, `Painter` and `AccessBuilder`.
//!
//! The handles given to a callback point at values on the stack of the
//! call. They are valid only until the callback returns; a magic number
//! catches handles of the wrong kind.

use crate::generated::*;
use crate::{drawing_from_c, fail, key_to_c, mods_to_c, str_arg, value_from_c, value_to_c};
use renderfi::native::{AccessBuilder, Event, Handled, NativeWidget, Painter, Rect, Size, WidgetCx};
use renderfi::style::{FontFamily, TextStyle};
use renderfi::{Atom, PointerButton, TypeId, Ui, Value};
use std::ffi::{c_char, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

const WIDGET_MAGIC: u64 = 0x7266_7769_6467_3031; // "rfwidg01"
const PAINTER_MAGIC: u64 = 0x7266_7061_696e_3031; // "rfpain01"
const ACCESS_MAGIC: u64 = 0x7266_6163_6373_3031; // "rfaccs01"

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

/// The callback table of a type. The pointers in it are the app's; it
/// promised (by registering) that they may be called on the owner thread.
#[derive(Clone, Copy)]
struct Table(RfNativeWidgetInfo);
unsafe impl Send for Table {}
unsafe impl Sync for Table {}

/// One C widget instance.
struct CWidget {
    table: Table,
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
struct Busy<'a>(&'a AtomicU32);

impl<'a> Busy<'a> {
    fn enter(counter: &'a AtomicU32) -> Busy<'a> {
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
    /// Run `f` with an `RfWidget` handle for `cx`.
    fn with_handle<R>(&self, cx: &WidgetCx, writable: bool, f: impl FnOnce(RfWidget) -> R) -> R {
        let _busy = Busy::enter(&self.busy);
        let mut h = WidgetHandle { magic: WIDGET_MAGIC, cx: cx as *const WidgetCx as *mut WidgetCx<'static>, writable, context: self.context, kept: Vec::new() };
        f(&mut h as *mut WidgetHandle as RfWidget)
    }
}

fn text_style_from_c(s: &RfTextStyle, base: TextStyle) -> TextStyle {
    TextStyle { color: s.color, font_size: if s.fontSize > 0.0 { s.fontSize } else { base.font_size }, bold: s.bold != 0, family: if s.monospace != 0 { FontFamily::Mono } else { FontFamily::Sans }, ..base }
}

fn empty_event(ty: RfWidgetEventType) -> RfWidgetEvent {
    RfWidgetEvent { r#type: ty, x: 0.0, y: 0.0, dx: 0.0, dy: 0.0, button: 0, buttons: 0, key: RF_KEY_UNKNOWN, character: 0, modifiers: 0, text: std::ptr::null(), textLength: 0, time: 0.0, accessId: 0 }
}

fn button_to_c(b: PointerButton) -> u32 {
    match b {
        PointerButton::Primary => 0,
        PointerButton::Secondary => 1,
        PointerButton::Middle => 2,
        PointerButton::Other(n) => 3 + n as u32,
    }
}

impl NativeWidget for CWidget {
    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let f = self.table.0.measure?;
        let (mut w, mut h) = (0.0f32, 0.0f32);
        let has = self.with_handle(cx, true, |handle| unsafe { f(self.instance, handle, available.width, available.height, &mut w, &mut h) });
        (has != 0).then_some(Size::new(w, h))
    }

    fn paint(&mut self, cx: &mut WidgetCx, painter: &mut Painter) {
        let Some(f) = self.table.0.paint else { return };
        let mut p = PainterHandle { magic: PAINTER_MAGIC, painter: std::ptr::from_mut(painter).cast::<Painter<'static>>(), text: cx.text_style() };
        self.with_handle(cx, true, |handle| unsafe { f(self.instance, handle, &mut p as *mut PainterHandle as RfPainter) });
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        let Some(f) = self.table.0.event else { return Handled::No };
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
            Event::Frame { time } => RfWidgetEvent { time: *time, ..empty_event(RF_WIDGET_EVENT_FRAME) },
            Event::AccessAction { id, action } => RfWidgetEvent { accessId: *id, ..text(RF_WIDGET_EVENT_ACCESS_ACTION, action) },
        };
        let used = self.with_handle(cx, true, |handle| unsafe { f(self.instance, handle, &e) });
        if used != 0 { Handled::Yes } else { Handled::No }
    }

    fn cursor(&self, x: f32, y: f32) -> Option<&str> {
        let f = self.table.0.cursor?;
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
        let Some(f) = self.table.0.propsChanged else { return };
        let atoms: Vec<RfAtom> = changed.iter().map(|a| a.0).collect();
        self.with_handle(cx, true, |handle| unsafe { f(self.instance, handle, atoms.as_ptr(), atoms.len() as u32) });
    }

    fn access(&self, cx: &WidgetCx, builder: &mut AccessBuilder) {
        let Some(f) = self.table.0.access else { return };
        let mut b = AccessHandle { magic: ACCESS_MAGIC, builder };
        self.with_handle(cx, false, |handle| unsafe { f(self.instance, handle, &mut b as *mut AccessHandle as RfAccessBuilder) });
    }
}

impl Drop for CWidget {
    fn drop(&mut self) {
        if let Some(f) = self.table.0.destroy {
            let _busy = Busy::enter(&self.busy);
            unsafe { f(self.table.0.userData, self.instance) };
        }
    }
}

/// The `RfNativeWidgetInfo` in a pNext chain, if there is one.
pub(crate) unsafe fn find_info(mut next: *const c_void) -> Option<RfNativeWidgetInfo> {
    /// How every extensible struct starts.
    #[repr(C)]
    struct Header {
        s_type: RfStructureType,
        next: *const c_void,
    }
    while !next.is_null() {
        let h = unsafe { &*(next as *const Header) };
        if h.s_type == RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO {
            return Some(unsafe { *(next as *const RfNativeWidgetInfo) });
        }
        next = h.next;
    }
    None
}

/// Make the registered type `ty` a native widget driven by `info`'s callbacks.
pub(crate) fn make_native(ui: &mut Ui, ty: TypeId, info: RfNativeWidgetInfo, busy: Arc<AtomicU32>, context: RfContext) -> RfResult {
    if info.paint.is_none() {
        return fail(RF_ERROR_INVALID_ARGUMENT, "rfRegisterType: RfNativeWidgetInfo needs a paint callback");
    }
    let table = Table(info);
    let remote = ui.remote();
    let context = context as usize;
    ui.make_native(ty, move |cx| {
        let table = table; // the whole table, not its fields (it is Send as a whole)
        let mut w = CWidget { table, instance: table.0.userData, busy: busy.clone(), cursors: Default::default(), remote: remote.clone(), context };
        if let Some(create) = table.0.create {
            w.instance = w.with_handle(cx, true, |handle| unsafe { create(table.0.userData, handle) });
        }
        Box::new(w)
    });
    RF_SUCCESS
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
    let (h, cx) = match unsafe { widget(widget_, false) } {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(out) = (unsafe { pState.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
    let (size, text) = (cx.size(), cx.text_style());
    *out = RfWidgetState {
        context: h.context as RfContext,
        node: cx.node().0,
        width: size.width,
        height: size.height,
        pixelScale: cx.pixel_scale(),
        time: cx.time(),
        focused: cx.is_focused() as RfBool32,
        color: text.color,
        fontSize: text.font_size,
        bold: text.bold as RfBool32,
        monospace: (text.family == FontFamily::Mono) as RfBool32,
    };
    RF_SUCCESS
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetGetProperty(widget_: RfWidget, property: RfAtom, pValue: *mut RfValue) -> RfResult {
    let (h, cx) = match unsafe { widget(widget_, false) } {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(out) = (unsafe { pValue.as_mut() }) else { return RF_ERROR_INVALID_ARGUMENT };
    match cx.context().get(cx.node(), Atom(property)) {
        Ok(v) => {
            *out = value_to_c(&v);
            h.kept.push(v); // the string stays until the callback returns
            RF_SUCCESS
        }
        Err(e) => crate::err(&e),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetGetVariable(widget_: RfWidget, name: *const c_char, nameLength: usize, pValue: *mut *const c_char, pLength: *mut usize) -> RfResult {
    let (_, cx) = match unsafe { widget(widget_, false) } {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
    if pValue.is_null() || pLength.is_null() {
        return RF_ERROR_INVALID_ARGUMENT;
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
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetMeasureText(widget_: RfWidget, text: *const c_char, textLength: usize, pStyle: *const RfTextStyle, maxWidth: f32, pWidth: *mut f32, pHeight: *mut f32) -> RfResult {
    let (_, cx) = match unsafe { widget(widget_, false) } {
        Ok(v) => v,
        Err(r) => return r,
    };
    let Some(text) = (unsafe { str_arg(text, textLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
    if pWidth.is_null() || pHeight.is_null() {
        return RF_ERROR_INVALID_ARGUMENT;
    }
    let style = unsafe { pStyle.as_ref() }.map_or(cx.text_style(), |s| text_style_from_c(s, cx.text_style()));
    let t = cx.text_layout(text, &style, (maxWidth > 0.0).then_some(maxWidth));
    unsafe {
        *pWidth = t.width();
        *pHeight = t.height();
    }
    RF_SUCCESS
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestRepaint(widget_: RfWidget) -> RfResult {
    unsafe { request(widget_, |cx| cx.request_repaint()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestLayout(widget_: RfWidget) -> RfResult {
    unsafe { request(widget_, |cx| cx.request_layout()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetRequestFrame(widget_: RfWidget) -> RfResult {
    unsafe { request(widget_, |cx| cx.request_frame()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetFocus(widget_: RfWidget) -> RfResult {
    unsafe { request(widget_, |cx| cx.focus()) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetEmit(widget_: RfWidget, name: *const c_char, nameLength: usize, pPayload: *const RfValue) -> RfResult {
    let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
    let payload = match unsafe { pPayload.as_ref() } {
        Some(v) => match value_from_c(v) {
            Some(v) => v,
            None => return RF_ERROR_INVALID_ARGUMENT,
        },
        None => Value::Null,
    };
    unsafe { request(widget_, |cx| cx.emit(name, payload)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfWidgetSetProperty(widget_: RfWidget, property: RfAtom, pValue: *const RfValue) -> RfResult {
    let Some(value) = unsafe { pValue.as_ref() }.and_then(value_from_c) else { return RF_ERROR_INVALID_ARGUMENT };
    unsafe {
        request(widget_, |cx| {
            let name = cx.context().atom_name(Atom(property)).unwrap_or_default();
            cx.set(&name, value);
        })
    }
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
    let Some(r) = (unsafe { rect.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
    unsafe {
        paint(p, |painter, _| {
            f(painter, Rect::new(r.x, r.y, r.width, r.height));
            RF_SUCCESS
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintRect(painter: RfPainter, pRect: *const RfRect, radius: f32, color: u32) -> RfResult {
    unsafe { paint_rect(painter, pRect, |p, r| p.rounded_rect(r, radius, color)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintGradient(painter: RfPainter, pRect: *const RfRect, radius: f32, topColor: u32, bottomColor: u32) -> RfResult {
    unsafe { paint_rect(painter, pRect, |p, r| p.gradient_rect(r, radius, topColor, bottomColor)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintBorder(painter: RfPainter, pRect: *const RfRect, radius: f32, width: f32, color: u32) -> RfResult {
    unsafe { paint_rect(painter, pRect, |p, r| p.border(r, radius, width, color)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintText(painter: RfPainter, text: *const c_char, textLength: usize, pStyle: *const RfTextStyle, x: f32, y: f32) -> RfResult {
    let Some(text) = (unsafe { str_arg(text, textLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
    unsafe {
        paint(painter, |p, base| {
            let style = pStyle.as_ref().map_or(*base, |s| text_style_from_c(s, *base));
            p.text(text, &style, x, y);
            RF_SUCCESS
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPath(painter: RfPainter, pCommands: *const RfDrawCommand, commandCount: usize) -> RfResult {
    let Some(drawing) = (unsafe { drawing_from_c(pCommands, commandCount) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfPaintPath: bad commands") };
    unsafe {
        paint(painter, |p, _| {
            p.drawing(&drawing, 0.0, 0.0);
            RF_SUCCESS
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintImage(painter: RfPainter, name: *const c_char, nameLength: usize, pRect: *const RfRect) -> RfResult {
    let Some(name) = (unsafe { str_arg(name, nameLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
    let mut found = false;
    let r = unsafe { paint_rect(painter, pRect, |p, r| found = p.image(name, r)) };
    if r == RF_SUCCESS && !found { RF_EMPTY } else { r }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPushClip(painter: RfPainter, pRect: *const RfRect, radius: f32) -> RfResult {
    unsafe { paint_rect(painter, pRect, |p, r| p.push_clip(r, radius)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPopClip(painter: RfPainter) -> RfResult {
    unsafe {
        paint(painter, |p, _| {
            p.pop_clip();
            RF_SUCCESS
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPushTransform(painter: RfPainter, pMatrix: *const f32) -> RfResult {
    if pMatrix.is_null() {
        return RF_ERROR_INVALID_ARGUMENT;
    }
    let m = unsafe { *(pMatrix as *const [f32; 6]) };
    unsafe {
        paint(painter, |p, _| {
            p.push_transform(m);
            RF_SUCCESS
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfPaintPopTransform(painter: RfPainter) -> RfResult {
    unsafe {
        paint(painter, |p, _| {
            p.pop_transform();
            RF_SUCCESS
        })
    }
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
    let (Some(role), Some(name), Some(r)) = (unsafe { str_arg(role, roleLength) }, unsafe { str_arg(name, nameLength) }, unsafe { pBounds.as_ref() }) else { return RF_ERROR_INVALID_ARGUMENT };
    unsafe { access(builder, |b| b.begin(id, role, name, Rect::new(r.x, r.y, r.width, r.height))) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAccessSetValue(builder: RfAccessBuilder, value: *const c_char, valueLength: usize) -> RfResult {
    let Some(value) = (unsafe { str_arg(value, valueLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
    unsafe { access(builder, |b| b.value(value)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAccessAddAction(builder: RfAccessBuilder, action: *const c_char, actionLength: usize) -> RfResult {
    let Some(action) = (unsafe { str_arg(action, actionLength) }) else { return RF_ERROR_INVALID_ARGUMENT };
    unsafe { access(builder, |b| b.action(action)) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfAccessEnd(builder: RfAccessBuilder) -> RfResult {
    unsafe { access(builder, |b| b.end()) }
}
