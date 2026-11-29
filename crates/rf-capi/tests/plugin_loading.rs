//! Plugins from C: a plugin linked into the app (rfInstallPlugin) adds a
//! widget type, a function, a text provider and an image provider under
//! its owner. Completion offers its widget while it is loaded, a hot
//! reload changes its properties, and unloading takes all of it out.
//! Loading from a folder reports what it cannot load and goes on.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use rf_complete::{Language, Provider};
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicU32, Ordering};

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

/// Which property list the test plugin registers (a hot reload changes it).
static VERSION: AtomicU32 = AtomicU32::new(1);
/// The test plugin's install fails while this is 1.
static BROKEN: AtomicU32 = AtomicU32::new(0);

fn prop(name: &'static str, ty: RfValueType, default: RfValue) -> RfPropertyDesc {
    let mut p: RfPropertyDesc = unsafe { std::mem::zeroed() };
    p.sType = RF_STRUCTURE_TYPE_PROPERTY_DESC;
    (p.name, p.nameLength) = s(name);
    p.valueType = ty;
    p.defaultValue = default;
    p
}

fn float(v: f64) -> RfValue {
    let mut r: RfValue = unsafe { std::mem::zeroed() };
    r.r#type = RF_VALUE_TYPE_FLOAT;
    r.number[0] = v;
    r
}

// ---- the plugin's parts ----

unsafe extern "C" fn double_call(_ctx: RfContext, pArgs: *const RfValue, argCount: u32, pResult: *mut RfValue) -> RfResult {
    if argCount != 1 {
        return RF_ERROR_INVALID_ARGUMENT;
    }
    unsafe { *pResult = float((*pArgs).number[0] * 2.0) };
    RF_SUCCESS
}

unsafe extern "C" fn glyph(_user: *mut c_void, cp: u32) -> u32 {
    match char::from_u32(cp) {
        Some(c) if c.is_ascii_lowercase() => cp - 'a' as u32 + 1,
        _ => 0,
    }
}

unsafe extern "C" fn advance(_user: *mut c_void, _glyph: u32) -> f32 {
    600.0
}

unsafe extern "C" fn outline(_user: *mut c_void, _glyph: u32, pCommands: *mut RfDrawCommand, pCount: *mut u32) -> RfResult {
    let square = [(RF_DRAW_VERB_MOVE_TO, 50.0, 0.0), (RF_DRAW_VERB_LINE_TO, 550.0, 0.0), (RF_DRAW_VERB_LINE_TO, 550.0, 500.0), (RF_DRAW_VERB_LINE_TO, 50.0, 500.0), (RF_DRAW_VERB_CLOSE, 0.0, 0.0)];
    let room = unsafe { *pCount } as usize;
    unsafe { *pCount = square.len() as u32 };
    if room < square.len() {
        return RF_INCOMPLETE;
    }
    for (i, (verb, x, y)) in square.into_iter().enumerate() {
        unsafe { *pCommands.add(i) = RfDrawCommand { verb, color: 0, v: [x, y, 0.0, 0.0, 0.0, 0.0] } };
    }
    RF_SUCCESS
}

/// "TPX1", a width byte, a height byte, then the pixels (one byte of gray each).
unsafe extern "C" fn sniff(_user: *mut c_void, pHeader: *const u8, headerLength: usize) -> RfBool32 {
    (headerLength >= 4 && unsafe { std::slice::from_raw_parts(pHeader, 4) } == b"TPX1") as RfBool32
}

thread_local! {
    static PIXELS: std::cell::RefCell<Vec<u32>> = const { std::cell::RefCell::new(Vec::new()) };
}

unsafe extern "C" fn decode(_user: *mut c_void, pData: *const u8, dataLength: usize, pImage: *mut RfImageData) -> RfResult {
    let data = unsafe { std::slice::from_raw_parts(pData, dataLength) };
    let (w, h) = (data[4] as u32, data[5] as u32);
    if data.len() != 6 + (w * h) as usize {
        return RF_ERROR_PARSE;
    }
    PIXELS.with_borrow_mut(|px| {
        *px = data[6..].iter().map(|&g| 0xFF00_0000 | ((g as u32) * 0x01_0101)).collect();
        unsafe { *pImage = RfImageData { width: w, height: h, pPixels: px.as_ptr(), pixelCount: px.len() } };
    });
    RF_SUCCESS
}

unsafe extern "C" fn install(pContext: *const RfPluginContext) -> RfResult {
    let pc = unsafe { &*pContext };
    let ctx = pc.context;
    assert_ne!(pc.owner, 0, "the plugin runs under its own owner");
    if BROKEN.load(Ordering::Relaxed) == 1 {
        // what it registered before it failed goes away
        let mut n = 0;
        let markup = r#"<box id="half-made"/>"#;
        unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut n) };
        return RF_ERROR_INVALID_ARGUMENT;
    }
    // a widget type; version 2 has one more property
    let mut props = vec![prop("level", RF_VALUE_TYPE_FLOAT, float(0.5))];
    if VERSION.load(Ordering::Relaxed) == 2 {
        let mut c: RfValue = unsafe { std::mem::zeroed() };
        (c.r#type, c.integer) = (RF_VALUE_TYPE_COLOR, 0xFFFF_0000);
        props.push(prop("needle-color", RF_VALUE_TYPE_COLOR, c));
    }
    let mut ti: RfTypeCreateInfo = unsafe { std::mem::zeroed() };
    ti.sType = RF_STRUCTURE_TYPE_TYPE_CREATE_INFO;
    (ti.name, ti.nameLength) = s("test-gauge");
    (ti.base, ti.baseLength) = s("box");
    (ti.pProperties, ti.propertyCount) = (props.as_ptr(), props.len() as u32);
    let mut ty = 0;
    assert_eq!(unsafe { rfRegisterType(ctx, &ti, &mut ty) }, RF_SUCCESS);
    // a function
    let params = [RF_VALUE_TYPE_FLOAT];
    let mut fi: RfFunctionInfo = unsafe { std::mem::zeroed() };
    fi.sType = RF_STRUCTURE_TYPE_FUNCTION_INFO;
    (fi.name, fi.nameLength) = s("rfTestDouble");
    (fi.doc, fi.docLength) = s("Twice the value.");
    (fi.pParamTypes, fi.paramCount) = (params.as_ptr(), 1);
    fi.resultType = RF_VALUE_TYPE_FLOAT;
    fi.call = Some(double_call);
    assert_eq!(unsafe { rfRegisterFunction(ctx, &fi) }, RF_SUCCESS);
    // a text provider
    let mut tp: RfTextProviderInfo = unsafe { std::mem::zeroed() };
    tp.sType = RF_STRUCTURE_TYPE_TEXT_PROVIDER_INFO;
    (tp.family, tp.familyLength) = s("Test Squares");
    (tp.ascender, tp.descender, tp.glyphCount) = (800.0, -200.0, 27);
    tp.glyph = Some(glyph);
    tp.advance = Some(advance);
    tp.outline = Some(outline);
    assert_eq!(unsafe { rfAddTextProvider(ctx, &tp) }, RF_SUCCESS);
    // an image decoder
    let mut ip: RfImageProviderInfo = unsafe { std::mem::zeroed() };
    ip.sType = RF_STRUCTURE_TYPE_IMAGE_PROVIDER_INFO;
    (ip.id, ip.idLength) = s("tpx");
    (ip.extensions, ip.extensionsLength) = s("tpx");
    ip.sniff = Some(sniff);
    ip.decode = Some(decode);
    assert_eq!(unsafe { rfAddImageProvider(ctx, &ip) }, RF_SUCCESS);
    RF_SUCCESS
}

static UNINSTALLS: AtomicU32 = AtomicU32::new(0);

unsafe extern "C" fn uninstall(_pContext: *const RfPluginContext) {
    UNINSTALLS.fetch_add(1, Ordering::Relaxed);
}

fn plugin_info(name: &'static str) -> RfPluginInfo {
    let mut info: RfPluginInfo = unsafe { std::mem::zeroed() };
    info.sType = RF_STRUCTURE_TYPE_PLUGIN_INFO;
    (info.name, info.nameLength) = s(name);
    (info.version, info.versionLength) = s("0.1.0");
    (info.widgets, info.widgetsLength) = s("test-gauge");
    (info.providers, info.providersLength) = s("text:Test Squares, image:tpx");
    info.install = Some(install);
    info.uninstall = Some(uninstall);
    info
}

// ---- what the app sees ----

/// The labels completion gives at the end of `text` (markup).
unsafe fn complete(ctx: RfContext, provider: &mut Provider, text: &str) -> Vec<String> {
    let ui = unsafe { context_ui(ctx) }.expect("the context's UI");
    provider.complete(ui, Language::Markup, text, text.len()).map(|c| c.labels().iter().map(|l| l.to_string()).collect()).unwrap_or_default()
}

unsafe fn plugin_names(ctx: RfContext) -> Vec<(String, bool)> {
    let mut n = 0;
    assert_eq!(unsafe { rfEnumeratePlugins(ctx, &mut n, std::ptr::null_mut()) }, RF_SUCCESS);
    let mut states: Vec<RfPluginState> = vec![unsafe { std::mem::zeroed() }; n as usize];
    assert_eq!(unsafe { rfEnumeratePlugins(ctx, &mut n, states.as_mut_ptr()) }, RF_SUCCESS);
    states.iter().map(|p| (String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.name as *const u8, p.nameLength) }).into_owned(), p.dynamic != 0)).collect()
}

unsafe fn width(ctx: RfContext, id: &str) -> f32 {
    let (p, l) = s(id);
    let mut n = 0;
    assert_eq!(unsafe { rfGetNodeById(ctx, p, l, &mut n) }, RF_SUCCESS);
    let mut r = RfRect { x: 0.0, y: 0.0, width: 0.0, height: 0.0 };
    assert_eq!(unsafe { rfGetLayout(ctx, n, &mut r) }, RF_SUCCESS);
    r.width
}

unsafe fn call_double(ctx: RfContext, v: f64) -> Option<f64> {
    let (p, l) = s("rfTestDouble");
    let mut fi: RfFunctionInfo = unsafe { std::mem::zeroed() };
    if unsafe { rfFindFunction(ctx, p, l, &mut fi) } != RF_SUCCESS {
        return None;
    }
    assert_eq!((fi.paramCount, fi.resultType), (1, RF_VALUE_TYPE_FLOAT));
    let arg = float(v);
    let mut out = float(0.0);
    assert_eq!(unsafe { fi.call.unwrap()(ctx, &arg, 1, &mut out) }, RF_SUCCESS);
    Some(out.number[0])
}

const TPX: &[u8] = b"TPX1\x02\x01\x00\xff";

#[test]
fn a_plugin_adds_widgets_functions_and_providers_and_takes_them_away() {
    unsafe {
        let ctx = context();
        let markup = r#"<box style="width: 400px; height: 100px; flex-direction: row; align-items: flex-start">
            <text id="squares" style="font-family: 'Test Squares'; font-size: 10px">ab</text>
        </box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let mut provider = Provider::new();
        assert!(!complete(ctx, &mut provider, "<").contains(&"test-gauge".to_string()));
        assert_eq!(rfUpdate(ctx, 400.0, 100.0), RF_SUCCESS);
        let before = width(ctx, "squares");

        // install: its tag completes, its function answers, its providers work
        assert_eq!(rfInstallPlugin(ctx, &plugin_info("gauge")), RF_SUCCESS);
        assert_eq!(plugin_names(ctx), [("gauge".to_string(), false)]);
        let tags = complete(ctx, &mut provider, "<");
        assert!(tags.contains(&"test-gauge".to_string()), "{tags:?}");
        let attrs = complete(ctx, &mut provider, "<test-gauge ");
        assert!(attrs.contains(&"level".to_string()) && !attrs.contains(&"needle-color".to_string()), "{attrs:?}");
        assert_eq!(call_double(ctx, 2.5), Some(5.0));
        assert_eq!(rfUpdate(ctx, 400.0, 100.0), RF_SUCCESS);
        assert!((width(ctx, "squares") - 12.0).abs() < 0.01, "two glyphs of 600 units at 10 px: {}", width(ctx, "squares"));
        let (name, len) = s("pic");
        assert_eq!(rfLoadImage(ctx, name, len, TPX.as_ptr(), TPX.len()), RF_SUCCESS);

        // a second plugin of the same name is refused
        assert_eq!(rfInstallPlugin(ctx, &plugin_info("gauge")), RF_ERROR_INVALID_ARGUMENT);

        // hot reload with another property list: the new attribute completes
        VERSION.store(2, Ordering::Relaxed);
        let (p, l) = s("gauge");
        assert_eq!(rfReloadPlugin(ctx, p, l), RF_SUCCESS);
        let attrs = complete(ctx, &mut provider, "<test-gauge ");
        assert!(attrs.contains(&"level".to_string()) && attrs.contains(&"needle-color".to_string()), "{attrs:?}");
        assert_eq!(call_double(ctx, 1.0), Some(2.0));
        assert_eq!(rfUpdate(ctx, 400.0, 100.0), RF_SUCCESS);
        assert!((width(ctx, "squares") - 12.0).abs() < 0.01, "the provider is back after the reload");

        // a reload that fails keeps the old code
        BROKEN.store(1, Ordering::Relaxed);
        assert_eq!(rfReloadPlugin(ctx, p, l), RF_ERROR_INVALID_ARGUMENT);
        BROKEN.store(0, Ordering::Relaxed);
        assert!(complete(ctx, &mut provider, "<").contains(&"test-gauge".to_string()));
        assert_eq!(call_double(ctx, 1.0), Some(2.0));

        // unload: the tag, the function and the providers go
        assert_eq!(rfUnloadPlugin(ctx, p, l), RF_SUCCESS);
        assert_eq!(UNINSTALLS.load(Ordering::Relaxed), 1);
        assert!(plugin_names(ctx).is_empty());
        let tags = complete(ctx, &mut provider, "<");
        assert!(!tags.contains(&"test-gauge".to_string()), "the tag is gone");
        assert_eq!(call_double(ctx, 1.0), None);
        assert_eq!(rfLoadImage(ctx, name, len, TPX.as_ptr(), TPX.len()), RF_ERROR_PARSE);
        assert_eq!(rfUpdate(ctx, 400.0, 100.0), RF_SUCCESS);
        assert!((width(ctx, "squares") - before).abs() < 0.01, "the text falls back to the font it had");
        assert_eq!(rfUnloadPlugin(ctx, p, l), RF_EMPTY);

        // a plugin whose install fails leaves nothing
        BROKEN.store(1, Ordering::Relaxed);
        assert_eq!(rfInstallPlugin(ctx, &plugin_info("broken")), RF_ERROR_INVALID_ARGUMENT);
        BROKEN.store(0, Ordering::Relaxed);
        assert!(plugin_names(ctx).is_empty());
        let (h, hl) = s("half-made");
        let mut n = 0;
        assert_eq!(rfGetNodeById(ctx, h, hl, &mut n), RF_EMPTY);
        rfDestroyContext(ctx);
    }
}

#[test]
fn loading_a_folder_reports_what_it_cannot_load() {
    unsafe {
        let ctx = context();
        let dir = std::env::temp_dir().join(format!("rf-plugin-test-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("missing")).unwrap();
        std::fs::write(dir.join("missing/missing.rfplugin"), "name missing\nversion 1.0.0\n").unwrap();
        std::fs::write(dir.join("bad.rfplugin"), "version 1.0.0\n").unwrap();
        let path = dir.to_str().unwrap();
        let mut info: RfPluginLoadInfo = std::mem::zeroed();
        info.sType = RF_STRUCTURE_TYPE_PLUGIN_LOAD_INFO;
        (info.path, info.pathLength) = s(path);
        let mut loaded = 9;
        assert_eq!(rfLoadPlugins(ctx, &info, &mut loaded), RF_SUCCESS);
        assert_eq!(loaded, 0);
        let mut found = Vec::new();
        let mut d: RfDiagnostic = std::mem::zeroed();
        while rfNextDiagnostic(ctx, &mut d) == RF_SUCCESS {
            found.push(String::from_utf8_lossy(std::slice::from_raw_parts(d.message as *const u8, d.messageLength)).into_owned());
        }
        assert_eq!(found.len(), 2, "{found:?}");
        assert!(found.iter().any(|m| m.contains("bad.rfplugin") && m.contains("no 'name'")), "{found:?}");
        assert!(found.iter().any(|m| m.contains("is not there")), "{found:?}");
        let gone = dir.join("nothing-here");
        let gone = gone.to_str().unwrap();
        (info.path, info.pathLength) = s(gone);
        assert_eq!(rfLoadPlugins(ctx, &info, std::ptr::null_mut()), RF_ERROR_IO);
        std::fs::remove_dir_all(&dir).unwrap();
        rfDestroyContext(ctx);
    }
}
