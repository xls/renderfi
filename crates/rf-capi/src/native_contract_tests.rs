//! The checklist of native widgets (`rf_testkit::check_native_widgets`)
//! for widgets made with rfRegisterType, as an app in C makes them: one
//! that is selected as a whole (`c-chip`) and one that keeps its own
//! selection and handles the edit commands (`c-field`). The engine gives
//! C widgets the same rules as widgets in Rust: Tab, the focus ring,
//! disabled, `user-select`, copy, the cursor, the screen reader's name.

use super::*;
use renderfi::Clip;
use rf_testkit::{NativeCase, check_native_widgets};
use std::ops::{Deref, DerefMut};

/// A context of the C API. The checklist drives the UI inside it.
struct Context(RfContext);

impl Deref for Context {
    type Target = Ui;
    fn deref(&self) -> &Ui {
        unsafe { owner_ui(self.0) }.expect("the test's own context").1
    }
}

impl DerefMut for Context {
    fn deref_mut(&mut self) -> &mut Ui {
        unsafe { owner_ui(self.0) }.expect("the test's own context").1
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        unsafe { rfDestroyContext(self.0) };
    }
}

fn text(t: &str) -> (*const c_char, usize) {
    (t.as_ptr() as *const c_char, t.len())
}

fn string_value(t: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: t.as_ptr() as *const c_char, stringLength: t.len() }
}

unsafe extern "C" fn measure(_instance: *mut c_void, _widget: RfWidget, _aw: f32, _ah: f32, w: *mut f32, h: *mut f32) -> RfBool32 {
    unsafe { (*w, *h) = (120.0, 28.0) };
    1
}

/// Both widgets: a filled box, and the focus ring of the skin when the
/// focus shows (the engine decides).
unsafe extern "C" fn paint(_instance: *mut c_void, widget: RfWidget, painter: RfPainter) {
    let mut st: RfWidgetState = unsafe { std::mem::zeroed() };
    st.sType = RF_STRUCTURE_TYPE_WIDGET_STATE;
    assert_eq!(unsafe { rfWidgetGetState(widget, &mut st) }, RF_SUCCESS);
    let all = RfRect { x: 0.0, y: 0.0, width: st.width, height: st.height };
    unsafe {
        assert_eq!(rfPaintRect(painter, &all, 4.0, if st.disabled != 0 { 0xFF40_4040 } else { 0xFF30_5070 }), RF_SUCCESS);
        let mut drawn: RfBool32 = 0;
        assert_eq!(rfWidgetPaintFocusRing(widget, painter, &all, 4.0, &mut drawn), RF_SUCCESS);
        assert_eq!(drawn, st.focusVisible, "the ring is drawn when the focus shows, and only then");
    }
}

/// `c-chip` gives itself: a text and a richer form.
unsafe extern "C" fn copy_chip(_instance: *mut c_void, widget: RfWidget) -> RfBool32 {
    let (t, n) = text("chip");
    let (h, hn) = text("<b>chip</b>");
    let c = RfClipboardContent { sType: RF_STRUCTURE_TYPE_CLIPBOARD_CONTENT, pNext: std::ptr::null(), text: t, textLength: n, html: h, htmlLength: hn };
    assert_eq!(unsafe { rfWidgetSetClipboard(widget, &c) }, RF_SUCCESS);
    1
}

fn field_content() -> RfClipboardContent {
    let (t, n) = text("field text");
    RfClipboardContent { sType: RF_STRUCTURE_TYPE_CLIPBOARD_CONTENT, pNext: std::ptr::null(), text: t, textLength: n, html: std::ptr::null(), htmlLength: 0 }
}

/// `c-field` gives its selection.
unsafe extern "C" fn copy_field(_instance: *mut c_void, widget: RfWidget) -> RfBool32 {
    assert_eq!(unsafe { rfWidgetSetClipboard(widget, &field_content()) }, RF_SUCCESS);
    1
}

/// `c-field` runs the edit commands the engine sends: it has no key table.
unsafe extern "C" fn event_field(_instance: *mut c_void, widget: RfWidget, e: *const RfWidgetEvent) -> RfBool32 {
    let e = unsafe { &*e };
    if e.r#type != RF_WIDGET_EVENT_COMMAND {
        return 0;
    }
    match e.command {
        RF_EDIT_COMMAND_COPY | RF_EDIT_COMMAND_CUT => {
            assert_eq!(unsafe { rfWidgetSetClipboard(widget, &field_content()) }, RF_SUCCESS);
            1
        }
        RF_EDIT_COMMAND_PASTE => {
            assert_eq!(unsafe { rfWidgetRequestPaste(widget) }, RF_SUCCESS);
            1
        }
        _ => 0,
    }
}

/// Register a C widget type with what it offers for selection, and
/// whether it takes typed text.
fn register(ctx: RfContext, name: &str, label: &str, kind: RfWidgetSelectKind, copy: RfWidgetCopyFn, event: RfWidgetEventFn, takes_text: bool) {
    let select = RfNativeWidgetSelectInfo { sType: RF_STRUCTURE_TYPE_NATIVE_WIDGET_SELECT_INFO, pNext: std::ptr::null(), kind, copy };
    let mut native: RfNativeWidgetInfo = unsafe { std::mem::zeroed() };
    native.sType = RF_STRUCTURE_TYPE_NATIVE_WIDGET_INFO;
    native.pNext = &select as *const RfNativeWidgetSelectInfo as *const c_void;
    native.measure = Some(measure);
    native.paint = Some(paint);
    native.event = event;
    native.takesText = takes_text as RfBool32;
    let field = |name: &str, value: RfValue| RfField { name: name.as_ptr() as *const c_char, nameLength: name.len(), value };
    let defaults = [
        field("focusable", RfValue { r#type: RF_VALUE_TYPE_BOOL, unit: 0, integer: 1, number: [0.0; 4], string: std::ptr::null(), stringLength: 0 }),
        field("role", string_value("button")),
        field("label", string_value(label)),
    ];
    let (n, nl) = text(name);
    let (b, bl) = text("box");
    let mut ci: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    ci.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    ci.pNext = &native as *const RfNativeWidgetInfo as *const c_void;
    (ci.name, ci.nameLength, ci.base, ci.baseLength) = (n, nl, b, bl);
    (ci.pDefaults, ci.defaultCount) = (defaults.as_ptr(), defaults.len() as u32);
    let mut ty: RfTypeId = 0;
    assert_eq!(unsafe { rfRegisterType(ctx, &ci, &mut ty) }, RF_SUCCESS);
}

fn make() -> Context {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    register(ctx, "c-chip", "Chip", RF_WIDGET_SELECT_WHOLE, Some(copy_chip), None, false);
    register(ctx, "c-field", "Field", RF_WIDGET_SELECT_OWN, Some(copy_field), Some(event_field), true);
    Context(ctx)
}

#[test]
fn widgets_made_with_rf_register_type_keep_the_rules() {
    let problems = check_native_widgets(&make, &[NativeCase::new("c-chip"), NativeCase::new("c-field")]);
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn a_c_widget_copies_through_the_engine() {
    let mut c = make();
    let ui = &mut *c;
    ui.set_edit_keys(renderfi::EditKeys::Pc);
    let root = ui.load_markup(r#"<box style="user-select: text; flex-direction: column; align-items: flex-start"><c-chip id="chip"/><c-field id="field"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    let press = |ui: &mut Ui, id: &str| {
        let r = ui.screen_rect(ui.find(id).unwrap()).unwrap();
        let (x, y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        ui.input(renderfi::Input::PointerMove { x, y });
        ui.input(renderfi::Input::PointerDown { x, y, button: renderfi::PointerButton::Primary, mods: Default::default() });
        ui.input(renderfi::Input::PointerUp { x, y, button: renderfi::PointerButton::Primary });
    };
    let ctrl = |ui: &mut Ui, c: char| ui.input(renderfi::Input::Key { key: renderfi::Key::Char(c), pressed: true, mods: renderfi::Modifiers { ctrl: true, ..Default::default() } });
    let copied = |ui: &mut Ui| ui.take_clipboard_requests();
    // the chip: a press selects it (user-select: text), Ctrl+C copies what the copy callback gives
    press(ui, "chip");
    assert_eq!(ui.text_selection(), [(ui.find("chip").unwrap(), 0, 1)]);
    copied(ui);
    ctrl(ui, 'c');
    assert_eq!(copied(ui), [renderfi::ClipboardRequest::Set { primary: false, clip: Clip { text: "chip".into(), html: Some("<b>chip</b>".into()) } }]);
    // the field: Ctrl+C and Ctrl+V come as RF_WIDGET_EVENT_COMMAND
    press(ui, "field");
    copied(ui);
    ctrl(ui, 'c');
    ctrl(ui, 'v');
    assert_eq!(
        copied(ui),
        [renderfi::ClipboardRequest::Set { primary: false, clip: Clip { text: "field text".into(), html: None } }, renderfi::ClipboardRequest::Paste { primary: false, rich: false }]
    );
    // the selection of the UI is the field's (the primary selection, `Ui::selected_text`)
    assert_eq!(ui.selected_text().as_deref(), Some("field text"));
}

#[test]
fn a_c_widget_takes_text_only_when_it_says_so() {
    let mut c = make();
    let ui = &mut *c;
    let root = ui.load_markup(r#"<box><c-chip id="chip"/><c-field id="field"/></box>"#).unwrap();
    ui.set_root(root).unwrap();
    ui.update(400.0, 300.0);
    // takesText 0: the keys stay shortcuts of the app
    ui.focus(ui.find("chip"));
    assert!(ui.native_focused() && !ui.takes_text());
    // takesText 1: the app loop passes typed text on
    ui.focus(ui.find("field"));
    assert!(ui.takes_text());
}

/// The checklist from C (rfCheckNativeWidgets): the setup registers the
/// types in each new context; a type without a name for screen readers is
/// a problem of the screen reader rule.
#[cfg(feature = "tools")]
#[test]
fn the_checklist_runs_from_c() {
    unsafe extern "C" fn setup(user: *mut c_void, ctx: RfContext) -> RfResult {
        let label = if user.is_null() { "Chip" } else { "" };
        register(ctx, "c-chip", label, RF_WIDGET_SELECT_WHOLE, Some(copy_chip), None, false);
        RF_SUCCESS
    }
    let app = make();
    let run = |user: *mut c_void, types: &str| -> Vec<(String, RfWidgetRule, String)> {
        let (t, tl) = text(types);
        let info = RfWidgetCheckInfo { sType: RF_STRUCTURE_TYPE_WIDGET_CHECK_INFO, pNext: std::ptr::null(), setup: Some(setup), userData: user, types: t, typesLength: tl };
        let mut count = 0;
        assert_eq!(unsafe { rfCheckNativeWidgets(app.0, &info, &mut count, std::ptr::null_mut()) }, RF_SUCCESS);
        let mut out: Vec<RfWidgetProblem> = (0..count).map(|_| unsafe { std::mem::zeroed() }).collect();
        assert_eq!(unsafe { rfCheckNativeWidgets(app.0, &info, &mut count, out.as_mut_ptr()) }, RF_SUCCESS);
        let s = |p: *const c_char, n: usize| String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned();
        out.iter().map(|p| (s(p.r#type, p.typeLength), p.rule, s(p.message, p.messageLength))).collect()
    };
    assert_eq!(run(std::ptr::null_mut(), "c-chip"), [], "the chip keeps every rule");
    let problems = run(std::ptr::dangling_mut::<c_void>(), "c-chip");
    assert!(problems.iter().any(|(ty, rule, m)| ty == "c-chip" && *rule == RF_WIDGET_RULE_SCREEN_READER && m.contains("no name")), "{problems:?}");
    let missing = run(std::ptr::null_mut(), "c-nothing");
    assert_eq!(missing.len(), 1);
    assert_eq!(missing[0].1, RF_WIDGET_RULE_NONE, "a type that setup does not register cannot be checked");
}
