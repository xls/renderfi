//! Script hosts from C beyond load and call: the editor help callbacks
//! (complete, hover, signature) and rfAnswerScriptQuery, a code editor that
//! shows a script section (rfCodeEditorAttachScript), the compile stage
//! with the artifact cache (rfSetScriptCacheDirectory), <script defer> with
//! actions that wait, and the build ahead of time (rfCompileScripts).
//!
//! The host is a test double: each line `fn NAME` of a text is a function,
//! `slow` makes the compile take a while, `SYNTAX ERROR` does not build.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi::NodeId;
use renderfi_c::*;
use std::ffi::{c_char, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use renderfi::time::Instant;

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

unsafe fn text<'a>(p: *const c_char, n: usize) -> &'a str {
    if p.is_null() { "" } else { std::str::from_utf8(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).unwrap() }
}

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn node(ctx: RfContext, id: &str) -> RfNode {
    let mut n: RfNode = 0;
    let (p, l) = s(id);
    assert_eq!(unsafe { rfGetNodeById(ctx, p, l, &mut n) }, RF_SUCCESS, "#{id}");
    n
}

unsafe fn load(ctx: RfContext, markup: &str) -> RfNode {
    let (p, l) = s(markup);
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, p, l, &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    root
}

unsafe fn scripts(ctx: RfContext) -> Vec<RfScript> {
    let mut count = 0;
    assert_eq!(unsafe { rfEnumerateScripts(ctx, &mut count, std::ptr::null_mut()) }, RF_SUCCESS);
    let mut ids = vec![0; count as usize];
    assert_eq!(unsafe { rfEnumerateScripts(ctx, &mut count, ids.as_mut_ptr()) }, RF_SUCCESS);
    ids
}

unsafe fn actions(ctx: RfContext) -> Vec<String> {
    let mut names = Vec::new();
    loop {
        let mut a: RfAction = unsafe { std::mem::zeroed() };
        a.sType = RF_STRUCTURE_TYPE_ACTION;
        if unsafe { rfNextAction(ctx, &mut a) } != RF_SUCCESS {
            return names;
        }
        names.push(unsafe { text(a.name, a.nameLength) }.to_string());
    }
}

unsafe fn click(ctx: RfContext, n: RfNode) -> Vec<String> {
    let mut r: RfRect = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetLayout(ctx, n, &mut r) }, RF_SUCCESS);
    for ty in [RF_INPUT_POINTER_DOWN, RF_INPUT_POINTER_UP] {
        let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
        e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
        e.r#type = ty;
        (e.x, e.y) = (r.x + r.width / 2.0, r.y + r.height / 2.0);
        assert_eq!(unsafe { rfInput(ctx, &e) }, RF_SUCCESS);
    }
    unsafe { actions(ctx) }
}

unsafe fn update(ctx: RfContext) {
    assert_eq!(unsafe { rfUpdate(ctx, 400.0, 300.0) }, RF_SUCCESS);
}

// ---- the test host ----

#[derive(Default)]
struct Host {
    ctx: usize,
    /// Calls of compile from source, and from cached bytes.
    sources: AtomicUsize,
    cached: AtomicUsize,
    freed: AtomicUsize,
    /// What load and call saw.
    log: std::sync::Mutex<Vec<String>>,
}


thread_local! {
    /// What the compile callback hands out: valid until it runs again on this thread.
    static OUT: std::cell::RefCell<(Vec<u8>, Vec<RfScriptDiagnostic>, String)> = Default::default();
}

unsafe extern "C" fn compile(user: *mut c_void, pInfo: *const RfScriptCompileInfo, pArtifact: *mut RfScriptArtifact) -> RfResult {
    let (h, i, out) = unsafe { (&*(user as *const Host), &*pInfo, &mut *pArtifact) };
    let source = if i.mode == RF_SCRIPT_COMPILE_CACHED {
        h.cached.fetch_add(1, Ordering::SeqCst);
        String::from_utf8(unsafe { std::slice::from_raw_parts(i.pCached, i.cachedSize) }.to_vec()).unwrap()
    } else {
        h.sources.fetch_add(1, Ordering::SeqCst);
        unsafe { text(i.source, i.sourceLength) }.to_string()
    };
    if source.contains("slow") {
        std::thread::sleep(Duration::from_millis(150));
    }
    OUT.with(|o| {
        let mut o = o.borrow_mut();
        if let Some(n) = source.lines().position(|l| l.trim() == "SYNTAX ERROR") {
            o.2 = "this does not build".into();
            let (p, l) = s(&o.2);
            o.1 = vec![RfScriptDiagnostic { sType: RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC, pNext: std::ptr::null(), severity: RF_SEVERITY_ERROR, line: n as u32 + 1, column: 1, node: 0, message: p, messageLength: l }];
            out.pDiagnostics = o.1.as_ptr();
            out.diagnosticCount = 1;
            return RF_ERROR_PARSE;
        }
        o.0 = source.as_bytes().to_vec();
        out.pData = o.0.as_ptr();
        out.dataSize = o.0.len();
        out.artifact = Box::into_raw(Box::new(source)) as *mut c_void;
        RF_SUCCESS
    })
}

unsafe extern "C" fn free(user: *mut c_void, artifact: *mut c_void) {
    let h = unsafe { &*(user as *const Host) };
    h.freed.fetch_add(1, Ordering::SeqCst);
    drop(unsafe { Box::from_raw(artifact as *mut String) });
}

unsafe extern "C" fn load_cb(user: *mut c_void, pScript: *const RfScriptInfo) -> RfResult {
    let (h, i) = unsafe { (&*(user as *const Host), &*pScript) };
    assert!(!i.artifact.is_null(), "a host with compile gets what it made");
    let program = unsafe { Box::from_raw(i.artifact as *mut String) };
    assert_eq!(*program, unsafe { text(i.source, i.sourceLength) }, "the artifact of this text");
    h.log.lock().unwrap().push(format!("load timing={}", i.timing));
    RF_SUCCESS
}

unsafe extern "C" fn unload_cb(_: *mut c_void, _: *const RfScriptInfo) {}

unsafe extern "C" fn reload_cb(user: *mut c_void, pScript: *const RfScriptInfo, _: *const c_char, _: usize) -> RfResult {
    let i = unsafe { &*pScript };
    assert!(!i.artifact.is_null());
    drop(unsafe { Box::from_raw(i.artifact as *mut String) });
    let _ = user;
    RF_SUCCESS
}

unsafe extern "C" fn call_cb(user: *mut c_void, pScript: *const RfScriptInfo, _: RfNode, pAction: *const RfAction) -> RfResult {
    let (h, i, a) = unsafe { (&*(user as *const Host), &*pScript, &*pAction) };
    let name = unsafe { text(a.name, a.nameLength) };
    if !unsafe { text(i.source, i.sourceLength) }.lines().any(|l| l.trim() == format!("fn {name}")) {
        return RF_EMPTY;
    }
    h.log.lock().unwrap().push(format!("call {name}"));
    RF_SUCCESS
}

/// Answer an RfScriptAnswer of `kind`.
#[allow(clippy::too_many_arguments)]
unsafe fn answer(ctx: RfContext, kind: RfScriptAnswerKind, label: &str, doc: &str, start: usize, end: usize, ranges: &[u32], active: u32) -> RfResult {
    let ((lp, ll), (dp, dl), (ip, il)) = (s(label), s(doc), s(""));
    let a = RfScriptAnswer {
        sType: RF_STRUCTURE_TYPE_SCRIPT_ANSWER,
        pNext: std::ptr::null(),
        kind,
        itemKind: RF_SCRIPT_ITEM_FUNCTION,
        label: lp,
        labelLength: ll,
        detail: ip,
        detailLength: il,
        insert: ip,
        insertLength: il,
        doc: dp,
        docLength: dl,
        start,
        end,
        caretBack: 0,
        pParamRanges: ranges.as_ptr(),
        paramRangeCount: ranges.len() as u32,
        activeParam: active,
    };
    unsafe { rfAnswerScriptQuery(ctx, &a) }
}

/// Completion: the functions of the text that start with the word before the place.
unsafe extern "C" fn complete_cb(user: *mut c_void, pQuery: *const RfScriptQuery) -> RfResult {
    let (h, q) = unsafe { (&*(user as *const Host), &*pQuery) };
    let ctx = h.ctx as RfContext;
    let t = unsafe { text(q.text, q.textLength) };
    let before = &t[..q.offset];
    let start = before.rfind(|c: char| !c.is_alphanumeric()).map_or(0, |i| i + 1);
    let mut n = 0;
    for name in t.lines().filter_map(|l| l.trim().strip_prefix("fn ")) {
        if name.starts_with(&before[start..]) {
            assert_eq!(unsafe { answer(ctx, RF_SCRIPT_ANSWER_ITEM, name, "a **function**", start, 0, &[], 0) }, RF_SUCCESS);
            n += 1;
        }
    }
    // the wrong kind of answer is refused
    assert_eq!(unsafe { answer(ctx, RF_SCRIPT_ANSWER_HOVER, "x", "", 0, 0, &[], 0) }, RF_ERROR_INVALID_ARGUMENT);
    if n == 0 { RF_EMPTY } else { RF_SUCCESS }
}

unsafe extern "C" fn hover_cb(user: *mut c_void, pQuery: *const RfScriptQuery) -> RfResult {
    let (h, q) = unsafe { (&*(user as *const Host), &*pQuery) };
    unsafe { answer(h.ctx as RfContext, RF_SCRIPT_ANSWER_HOVER, "", "the doc of the place", q.offset, q.offset + 1, &[], 0) }
}

unsafe extern "C" fn signature_cb(user: *mut c_void, pQuery: *const RfScriptQuery) -> RfResult {
    let (h, q) = unsafe { (&*(user as *const Host), &*pQuery) };
    let t = unsafe { text(q.text, q.textLength) };
    let active = t[..q.offset].rsplit('(').next().unwrap_or("").matches(',').count() as u32;
    unsafe { answer(h.ctx as RfContext, RF_SCRIPT_ANSWER_SIGNATURE, "add(a, b)", "adds", 0, 0, &[4, 5, 7, 8], active) }
}

const TYPE: &str = "text/ctest";

unsafe fn register(ctx: RfContext, h: &Host, compiles: bool) {
    let ((tp, tl), (ep, el), (vp, vl)) = (s(TYPE), s("ct"), s("ctest 1"));
    let hi = RfScriptHostInfo {
        sType: RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO,
        pNext: std::ptr::null(),
        types: tp,
        typesLength: tl,
        userData: h as *const Host as *mut c_void,
        load: Some(load_cb),
        unload: Some(unload_cb),
        reload: Some(reload_cb),
        call: Some(call_cb),
        extensions: ep,
        extensionsLength: el,
        complete: Some(complete_cb),
        hover: Some(hover_cb),
        signature: Some(signature_cb),
        version: vp,
        versionLength: vl,
        compile: if compiles { Some(compile) } else { None },
        free: Some(free),
    };
    assert_eq!(unsafe { rfRegisterScriptHost(ctx, &hi) }, RF_SUCCESS);
}

fn host(ctx: RfContext) -> Box<Host> {
    Box::new(Host { ctx: ctx as usize, ..Default::default() })
}

#[test]
fn a_code_editor_that_shows_a_section_asks_its_host() {
    unsafe {
        let ctx = context();
        let h = host(ctx);
        register(ctx, &h, true);
        assert_eq!(rfCodeEditorRegister(ctx), RF_SUCCESS);
        load(ctx, r#"<box style="flex-direction: column"><script type="text/ctest">fn alpha
fn beta</script><code-editor id="ed" on-request="ed.ask" style="width: 300; height: 100"/></box>"#);
        update(ctx);
        let (ed, script) = (node(ctx, "ed"), scripts(ctx)[0]);
        let code = "fn alpha\nfn beta\nal";
        let (p, l) = s(code);
        assert_eq!(rfCodeEditorSetText(ctx, ed, p, l), RF_SUCCESS);
        let info = RfCodeEditorScriptInfo { sType: RF_STRUCTURE_TYPE_CODE_EDITOR_SCRIPT_INFO, pNext: std::ptr::null(), script, file: std::ptr::null(), fileLength: 0 };
        assert_eq!(rfCodeEditorAttachScript(ctx, ed, &info), RF_SUCCESS);

        // the user asks for a list at the end (Ctrl+Space): the editor sends
        // a request, rfCodeEditorNextEvent answers it from the host
        let ui = context_ui(ctx).unwrap();
        rf_widgets::code::set_selections(ui, NodeId(ed), &[(code.len(), code.len())]);
        assert!(rf_widgets::code::run(ui, NodeId(ed), rf_widgets::code::CodeCommand::Complete));
        update(ctx);
        let mut e: RfCodeEvent = std::mem::zeroed();
        e.sType = RF_STRUCTURE_TYPE_CODE_EVENT;
        let mut kinds = Vec::new();
        while rfCodeEditorNextEvent(ctx, ed, &mut e) == RF_SUCCESS {
            kinds.push(e.r#type);
        }
        assert!(kinds.contains(&RF_CODE_EVENT_COMPLETION), "{kinds:?}");
        let ui = context_ui(ctx).unwrap();
        let popups = rf_widgets::code::popups(ui, NodeId(ed));
        assert_eq!(popups.completions, ["alpha"], "the host's answer is the list");
        assert!(popups.completion_doc.contains("**function**"));

        // hover and signature help through the same path
        let ui = context_ui(ctx).unwrap();
        let target = renderfi::ScriptTarget::Section(renderfi::ScriptId(script));
        let hover = ui.script_hover(&target, code, 3).unwrap();
        assert_eq!((hover.start, hover.end, hover.text.as_str()), (3, 4, "the doc of the place"));
        let call = "add(1, ";
        let sig = ui.script_signature(&target, call, call.len(), Some(',')).unwrap();
        assert_eq!((sig.label.as_str(), sig.params.clone(), sig.active), ("add(a, b)", vec![(4, 5), (7, 8)], 1));
        // a script file: the extension picks the host
        assert!(ui.script_complete(&renderfi::ScriptTarget::File("a/b.ct".into()), "fn x\nx", 6, None).is_some());
        // an answer outside a callback is refused
        assert_eq!(answer(ctx, RF_SCRIPT_ANSWER_ITEM, "x", "", 0, 0, &[], 0), RF_ERROR_INVALID_ARGUMENT);
        // detach: 0 and no file
        let none = RfCodeEditorScriptInfo { script: 0, ..info };
        assert_eq!(rfCodeEditorAttachScript(ctx, ed, &none), RF_SUCCESS);
        rfDestroyContext(ctx);
    }
}

#[test]
fn the_compile_stage_and_the_cache() {
    unsafe {
        let dir = std::env::temp_dir().join(format!("rf-capi-script-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let markup = r#"<box><script type="text/ctest">fn go</script><box id="go" on-click="go" style="width: 40; height: 20"/></box>"#;
        let start = |dir: &std::path::Path| {
            let ctx = context();
            let h = host(ctx);
            register(ctx, &h, true);
            let d = dir.display().to_string();
            let (p, l) = s(&d);
            assert_eq!(rfSetScriptCacheDirectory(ctx, p, l), RF_SUCCESS);
            load(ctx, markup);
            update(ctx);
            assert!(click(ctx, node(ctx, "go")).is_empty(), "the script took the action");
            let counts = (h.sources.load(Ordering::SeqCst), h.cached.load(Ordering::SeqCst));
            // reload: the same text again comes from the cache
            let id = scripts(ctx)[0];
            let (p, l) = s("fn go\nfn more");
            assert_eq!(rfReloadScript(ctx, id, p, l), RF_SUCCESS);
            let (p, l) = s("fn go\nSYNTAX ERROR");
            assert_eq!(rfReloadScript(ctx, id, p, l), RF_ERROR_PARSE, "a compile error refuses the text");
            let mut count = 0;
            assert_eq!(rfGetScriptDiagnostics(ctx, id, &mut count, std::ptr::null_mut()), RF_SUCCESS);
            assert_eq!(count, 1, "the compile error is a diagnostic of the section");
            rfDestroyContext(ctx);
            (counts, h)
        };
        let (first, h) = start(&dir);
        assert_eq!(first, (1, 0), "the first start compiles the source");
        assert_eq!(h.sources.load(Ordering::SeqCst), 3);
        let (second, h) = start(&dir);
        assert_eq!(second, (0, 1), "the second start takes the artifact from the cache folder");
        assert_eq!(h.sources.load(Ordering::SeqCst), 1, "only the broken text is compiled (the new text came from the cache)");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[test]
fn defer_waits_with_the_actions_until_its_build_is_done() {
    unsafe {
        let ctx = context();
        let h = host(ctx);
        register(ctx, &h, true);
        let t0 = Instant::now();
        load(ctx, r#"<box><script type="text/ctest" defer>slow
fn go</script><box id="go" on-click="go" style="width: 40; height: 20"/><box id="app" on-click="for-the-app" style="width: 40; height: 20"/></box>"#);
        assert!(t0.elapsed() < Duration::from_millis(120), "the markup does not wait for the build");
        update(ctx);
        assert!(click(ctx, node(ctx, "go")).is_empty(), "the action waits for the script");
        assert!(click(ctx, node(ctx, "app")).is_empty(), "every action of the document waits");
        let end = Instant::now() + Duration::from_secs(3);
        let mut got = Vec::new();
        while Instant::now() < end && got.is_empty() {
            std::thread::sleep(Duration::from_millis(10));
            update(ctx);
            got = actions(ctx);
        }
        assert_eq!(got, ["for-the-app"], "after the start the action no script has reaches the app");
        let log = h.log.lock().unwrap().clone();
        assert_eq!(log, [format!("load timing={RF_SCRIPT_TIMING_DEFER}"), "call go".to_string()], "the script started, then got the waiting action");
        rfDestroyContext(ctx);
    }
}

#[test]
fn sections_compiled_ahead_of_time_start_without_a_compile() {
    unsafe {
        let dir = std::env::temp_dir().join(format!("rf-capi-script-aot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("page.rfml"), r#"<box><script type="text/ctest">fn go</script></box>"#).unwrap();
        let out = dir.join("rf-script-cache");
        // the build tool's step
        let ctx = context();
        let h = host(ctx);
        register(ctx, &h, true);
        let d = dir.display().to_string();
        let (p, l) = s(&d);
        assert_eq!(rfSetAssetDirectory(ctx, p, l), RF_SUCCESS);
        let o = out.display().to_string();
        let (op, ol) = s(&o);
        let info = RfCompileScriptsInfo { sType: RF_STRUCTURE_TYPE_COMPILE_SCRIPTS_INFO, pNext: std::ptr::null(), outputDirectory: op, outputDirectoryLength: ol };
        let mut written = 0;
        assert_eq!(rfCompileScripts(ctx, &info, &mut written), RF_SUCCESS);
        assert_eq!(written, 1);
        assert_eq!(h.freed.load(Ordering::SeqCst), 1, "the artifact made ahead of time is freed");
        rfDestroyContext(ctx);
        // the app, with the artifact in its assets
        let ctx = context();
        let h = host(ctx);
        register(ctx, &h, true);
        let (p, l) = s(&d);
        assert_eq!(rfSetAssetDirectory(ctx, p, l), RF_SUCCESS);
        let (fp, fl) = s("page.rfml");
        let mut root = 0;
        assert_eq!(rfLoadMarkupFile(ctx, fp, fl, &mut root), RF_SUCCESS);
        assert_eq!((h.sources.load(Ordering::SeqCst), h.cached.load(Ordering::SeqCst)), (0, 1), "no compile at run time");
        rfDestroyContext(ctx);
        // the same from an .rfb bundle, as a release build ships it
        let bundle = rf_bundle::write_rfb(&rf_bundle::collect(&dir).unwrap(), true);
        assert!(rf_bundle::Bundle::from_rfb(bundle.clone()).unwrap().paths().any(|p| p.starts_with(rf_bundle::SCRIPT_CACHE_FOLDER)));
        let ctx = context();
        let h = host(ctx);
        register(ctx, &h, true);
        assert_eq!(rfSetAssetBundle(ctx, bundle.as_ptr(), bundle.len()), RF_SUCCESS);
        assert_eq!(rfLoadMarkupFile(ctx, fp, fl, &mut root), RF_SUCCESS);
        assert_eq!((h.sources.load(Ordering::SeqCst), h.cached.load(Ordering::SeqCst)), (0, 1), "the bundle's artifact starts the section");
        rfDestroyContext(ctx);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
