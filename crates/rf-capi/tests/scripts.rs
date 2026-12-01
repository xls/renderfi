//! Script hosts from C: `rfRegisterScriptHost`, script sections of
//! documents and components, their owners, reload from text, actions that
//! call script functions, and diagnostics with the line of the markup file.
//!
//! The host here is a test double. Its "language" is one statement per
//! line: `fn NAME` defines a function, `style N` registers a stylesheet
//! that makes `#probe` N wide, `SYNTAX ERROR` does not build.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

fn s(text: &str) -> (*const c_char, usize) {
    (text.as_ptr() as *const c_char, text.len())
}

unsafe fn text<'a>(p: *const c_char, n: usize) -> &'a str {
    if p.is_null() { "" } else { std::str::from_utf8(unsafe { std::slice::from_raw_parts(p as *const u8, n) }).unwrap() }
}

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn last_error(ctx: RfContext) -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    unsafe { rfGetLastError(ctx, &mut p, &mut n) };
    unsafe { text(p, n) }.to_string()
}

unsafe fn node(ctx: RfContext, id: &str) -> Option<RfNode> {
    let mut n: RfNode = 0;
    let (p, l) = s(id);
    (unsafe { rfGetNodeById(ctx, p, l, &mut n) } == RF_SUCCESS).then_some(n)
}

unsafe fn width(ctx: RfContext, id: &str) -> f32 {
    let mut r: RfRect = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetLayout(ctx, node(ctx, id).unwrap(), &mut r) }, RF_SUCCESS);
    r.width
}

unsafe fn int_prop(ctx: RfContext, n: RfNode, name: &str) -> i64 {
    let (p, l) = s(name);
    let mut v: RfValue = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetProperty(ctx, n, rfIntern(ctx, p, l), &mut v) }, RF_SUCCESS);
    v.integer
}

/// All diagnostics waiting, as (severity, message).
unsafe fn diagnostics(ctx: RfContext) -> Vec<(RfSeverity, String)> {
    let mut out = Vec::new();
    let mut d: RfDiagnostic = unsafe { std::mem::zeroed() };
    while unsafe { rfNextDiagnostic(ctx, &mut d) } == RF_SUCCESS {
        out.push((d.severity, unsafe { text(d.message, d.messageLength) }.to_string()));
    }
    out
}

/// The actions waiting for the app, by name.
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

/// Click the middle of a node; the names of the actions the app gets.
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

unsafe fn scripts(ctx: RfContext) -> Vec<RfScript> {
    let mut count = 0;
    assert_eq!(unsafe { rfEnumerateScripts(ctx, &mut count, std::ptr::null_mut()) }, RF_SUCCESS);
    let mut ids = vec![0; count as usize];
    assert_eq!(unsafe { rfEnumerateScripts(ctx, &mut count, ids.as_mut_ptr()) }, RF_SUCCESS);
    ids
}

unsafe fn info(ctx: RfContext, script: RfScript) -> RfScriptInfo {
    let mut i: RfScriptInfo = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { rfGetScriptInfo(ctx, script, &mut i) }, RF_SUCCESS);
    i
}

/// The diagnostics of a section, as (line, column, message).
unsafe fn script_diagnostics(ctx: RfContext, script: RfScript) -> Vec<(u32, u32, String)> {
    let mut count = 0;
    assert_eq!(unsafe { rfGetScriptDiagnostics(ctx, script, &mut count, std::ptr::null_mut()) }, RF_SUCCESS);
    let mut d: Vec<RfScriptDiagnostic> = (0..count).map(|_| unsafe { std::mem::zeroed() }).collect();
    assert_eq!(unsafe { rfGetScriptDiagnostics(ctx, script, &mut count, d.as_mut_ptr()) }, RF_SUCCESS);
    d.iter().map(|d| (d.line, d.column, unsafe { text(d.message, d.messageLength) }.to_string())).collect()
}

// ---- the test host ----

struct Host {
    ctx: RfContext,
    log: Vec<String>,
}

impl Host {
    fn take(&mut self) -> Vec<String> {
        std::mem::take(&mut self.log)
    }
}

/// "Build" and run a section's text. False: it does not build (reported).
unsafe fn run(h: &mut Host, i: &RfScriptInfo) -> bool {
    let source = unsafe { text(i.source, i.sourceLength) };
    if let Some(n) = source.lines().position(|l| l.trim() == "SYNTAX ERROR") {
        let (p, l) = s("this does not build");
        let d = RfScriptDiagnostic { sType: RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC, pNext: std::ptr::null(), severity: RF_SEVERITY_ERROR, line: n as u32 + 1, column: 5, node: 0, message: p, messageLength: l };
        assert_eq!(unsafe { rfReportScriptDiagnostic(h.ctx, i.script, &d) }, RF_SUCCESS);
        return false;
    }
    // the section's owner is current: what the script registers is its own
    let (mut current, mut dummy) = (0, 0);
    unsafe { rfSetCurrentOwner(h.ctx, 0, &mut current) };
    unsafe { rfSetCurrentOwner(h.ctx, current, &mut dummy) };
    assert_eq!(current, i.owner, "the section's owner is current in load and reload");
    for line in source.lines() {
        if let Some(n) = line.trim().strip_prefix("style ") {
            let css = format!("#probe {{ width: {n} }}");
            let ((np, nl), (cp, cl)) = (s("script-style"), s(&css));
            assert_eq!(unsafe { rfSetStylesheet(h.ctx, np, nl, cp, cl) }, RF_SUCCESS, "owner functions work inside the callback");
        }
    }
    true
}

unsafe extern "C" fn load(user: *mut c_void, pScript: *const RfScriptInfo) -> RfResult {
    let (h, i) = unsafe { (&mut *(user as *mut Host), &*pScript) };
    assert!(i.owner != 0 && i.running == 0);
    h.log.push(format!("load {} {}", unsafe { text(i.r#type, i.typeLength) }, if i.root == 0 { "before the tree" } else { "with a root" }));
    if unsafe { run(h, i) } { RF_SUCCESS } else { RF_ERROR_PARSE }
}

unsafe extern "C" fn unload(user: *mut c_void, pScript: *const RfScriptInfo) {
    let (h, i) = unsafe { (&mut *(user as *mut Host), &*pScript) };
    h.log.push(format!("unload {}", unsafe { text(i.r#type, i.typeLength) }));
}

unsafe extern "C" fn reload(user: *mut c_void, pScript: *const RfScriptInfo, old: *const c_char, oldLength: usize) -> RfResult {
    let (h, i) = unsafe { (&mut *(user as *mut Host), &*pScript) };
    h.log.push(format!("reload, was: {}", unsafe { text(old, oldLength) }.trim().lines().next().unwrap_or("").trim()));
    if unsafe { run(h, i) } { RF_SUCCESS } else { RF_ERROR_PARSE }
}

unsafe extern "C" fn call(user: *mut c_void, pScript: *const RfScriptInfo, instance: RfNode, pAction: *const RfAction) -> RfResult {
    let (h, i, a) = unsafe { (&mut *(user as *mut Host), &*pScript, &*pAction) };
    let name = unsafe { text(a.name, a.nameLength) };
    if !unsafe { text(i.source, i.sourceLength) }.lines().any(|l| l.trim() == format!("fn {name}")) {
        return RF_EMPTY;
    }
    h.log.push(format!("call {name}{}", if instance == 0 { "" } else { " of an instance" }));
    if name == "inc" {
        // the state of one instance: its props, read and set from the callback
        let (p, l) = s("count");
        let atom = unsafe { rfIntern(h.ctx, p, l) };
        let mut v: RfValue = unsafe { std::mem::zeroed() };
        assert_eq!(unsafe { rfGetProperty(h.ctx, instance, atom, &mut v) }, RF_SUCCESS);
        v.integer += 1;
        assert_eq!(unsafe { rfSetProperty(h.ctx, instance, atom, &v) }, RF_SUCCESS);
    }
    if name == "fail" {
        let (p, l) = s("division by zero");
        let d = RfScriptDiagnostic { sType: RF_STRUCTURE_TYPE_SCRIPT_DIAGNOSTIC, pNext: std::ptr::null(), severity: RF_SEVERITY_ERROR, line: 2, column: 1, node: a.node, message: p, messageLength: l };
        assert_eq!(unsafe { rfReportScriptDiagnostic(h.ctx, i.script, &d) }, RF_SUCCESS);
    }
    RF_SUCCESS
}

unsafe fn host_info(h: &mut Host, types: &str) -> RfScriptHostInfo {
    let (p, l) = s(types);
    RfScriptHostInfo { sType: RF_STRUCTURE_TYPE_SCRIPT_HOST_INFO, pNext: std::ptr::null(), types: p, typesLength: l, userData: h as *mut Host as *mut c_void, load: Some(load), unload: Some(unload), reload: Some(reload), call: Some(call), ..unsafe { std::mem::zeroed() } }
}

/// A context with the test host registered for `text/test`.
unsafe fn start() -> (RfContext, Box<Host>) {
    let ctx = unsafe { context() };
    let mut h = Box::new(Host { ctx, log: Vec::new() });
    let hi = unsafe { host_info(&mut h, "text/test") };
    assert_eq!(unsafe { rfRegisterScriptHost(ctx, &hi) }, RF_SUCCESS);
    (ctx, h)
}

unsafe fn load_markup(ctx: RfContext, markup: &str) -> Result<RfNode, String> {
    let (p, l) = s(markup);
    let mut root = 0;
    match unsafe { rfLoadMarkup(ctx, p, l, &mut root) } {
        RF_SUCCESS => Ok(root),
        RF_ERROR_PARSE => Err(unsafe { last_error(ctx) }),
        other => panic!("rfLoadMarkup: {other}"),
    }
}

unsafe fn show(ctx: RfContext, root: RfNode) {
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfUpdate(ctx, 400.0, 300.0) }, RF_SUCCESS);
}

const PAGE: &str = "<box id=\"page\">\n  <!-- the stylesheet of the script makes #probe wide -->\n  <script type=\"text/test\">\n    fn ready\n    fn save\n    fn fail\n    style 77\n  </script>\n  <box id=\"probe\" style=\"height: 10\"/>\n  <box id=\"save\" on-click=\"save\" style=\"width: 60; height: 20\"/>\n  <box id=\"fail\" on-click=\"fail\" style=\"width: 60; height: 20\"/>\n  <box id=\"quit\" on-click=\"quit\" style=\"width: 60; height: 20\"/>\n</box>";

#[test]
fn a_host_is_registered_per_type_and_a_missing_one_is_a_clear_error() {
    unsafe {
        let ctx = context();
        // no host: the load fails and says how to register one
        let e = load_markup(ctx, "<box><script type=\"text/test\">fn a</script></box>").unwrap_err();
        assert!(e.contains("no script host is registered for 'text/test'") && e.contains("rfRegisterScriptHost"), "{e}");

        let mut h = Box::new(Host { ctx, log: Vec::new() });
        let mut hi = host_info(&mut h, "text/test text/other");
        hi.reload = None;
        assert_eq!(rfRegisterScriptHost(ctx, &hi), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error(ctx).contains("load, unload and reload must not be NULL"));
        hi.reload = Some(reload);
        assert_eq!(rfRegisterScriptHost(ctx, &hi), RF_SUCCESS);
        assert_eq!(rfRegisterScriptHost(ctx, &hi), RF_ERROR_INVALID_ARGUMENT);
        assert!(last_error(ctx).contains("rfRegisterScriptHost: 'text/test' has a script host already"), "{}", last_error(ctx));

        load_markup(ctx, "<box><script type=\"text/other\">fn a</script><script type=\"text/test\">fn b</script></box>").unwrap();
        assert_eq!(h.take(), ["load text/other before the tree", "load text/test before the tree"]);
        let e = load_markup(ctx, "<box><script type=\"text/lua\">x</script></box>").unwrap_err();
        assert!(e.contains("'text/lua'") && e.contains("hosts are registered for: text/test, text/other"), "{e}");

        // taking a host out unloads its sections
        let (p, l) = s("text/other");
        assert_eq!(rfUnregisterScriptHost(ctx, p, l), RF_SUCCESS);
        assert_eq!(h.take(), ["unload text/other"]);
        assert_eq!(rfUnregisterScriptHost(ctx, p, l), RF_EMPTY);
        assert_eq!(scripts(ctx).len(), 1);
        rfDestroyContext(ctx);
        assert!(h.take().is_empty(), "rfDestroyContext calls no host");
    }
}

#[test]
fn a_document_script_has_an_owner_and_goes_with_its_document() {
    unsafe {
        let (ctx, mut h) = start();
        let root = load_markup(ctx, PAGE).unwrap();
        assert_eq!(h.take(), ["load text/test before the tree", "call ready"]);
        show(ctx, root);
        // what the script registered works: its stylesheet makes #probe 77 wide
        assert_eq!(width(ctx, "probe"), 77.0);

        let ids = scripts(ctx);
        assert_eq!(ids.len(), 1);
        let i = info(ctx, ids[0]);
        assert_eq!((text(i.r#type, i.typeLength), text(i.file, i.fileLength)), ("text/test", ""));
        assert!(text(i.source, i.sourceLength).contains("fn save"));
        assert_eq!((i.line, i.column, i.component, i.root, i.document, i.external, i.running), (3, 28, 0, root, 0, 0, 1));
        assert!(i.owner != 0);

        // an action with a script function goes to the script, the others to the app
        assert_eq!(click(ctx, node(ctx, "save").unwrap()), Vec::<String>::new());
        assert_eq!(h.take(), ["call save"]);
        assert_eq!(click(ctx, node(ctx, "quit").unwrap()), ["quit"]);
        assert!(h.take().is_empty());

        // an error while the script runs: a diagnostic with the line of the markup
        assert!(diagnostics(ctx).is_empty());
        assert_eq!(click(ctx, node(ctx, "fail").unwrap()), Vec::<String>::new());
        assert_eq!(h.take(), ["call fail"]);
        let d = diagnostics(ctx);
        assert_eq!(d.len(), 1);
        // (line 2 of the script is line 4 of the markup; the owner's name is where the section is)
        assert_eq!(d[0], (RF_SEVERITY_ERROR, format!("[script {}] script:4:1: division by zero", ids[0])));
        assert_eq!(script_diagnostics(ctx, ids[0]), [(2, 1, "division by zero".to_string())]);

        // the document is destroyed: at the next update the section is
        // unloaded and its owner takes the stylesheet with it
        assert_eq!(rfDestroyNode(ctx, root), RF_SUCCESS);
        let other = load_markup(ctx, "<box><box id=\"probe\" style=\"height: 10\"/></box>").unwrap();
        show(ctx, other);
        assert_eq!(h.take(), ["unload text/test"]);
        assert!(scripts(ctx).is_empty());
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(width(ctx, "probe"), 0.0, "the script's stylesheet is gone");
        let mut i: RfScriptInfo = std::mem::zeroed();
        assert_eq!(rfGetScriptInfo(ctx, ids[0], &mut i), RF_ERROR_INVALID_HANDLE);
        rfDestroyContext(ctx);
    }
}

#[test]
fn reload_from_text_keeps_state_and_the_old_code_on_errors() {
    unsafe {
        let (ctx, mut h) = start();
        let root = load_markup(ctx, PAGE).unwrap();
        show(ctx, root);
        let id = scripts(ctx)[0];
        let owner = info(ctx, id).owner;
        h.take();

        // a new text: reload, between rfBeginOwnerReload and rfEndOwnerReload
        let (p, l) = s("fn save\nstyle 55\n");
        assert_eq!(rfReloadScript(ctx, id, p, l), RF_SUCCESS);
        assert_eq!(h.take(), ["reload, was: fn ready"]);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(width(ctx, "probe"), 55.0, "the stylesheet was registered again under the same name");
        let i = info(ctx, id);
        assert_eq!((i.owner, i.running, text(i.source, i.sourceLength)), (owner, 1, "fn save\nstyle 55\n"));

        // a text that does not build: RF_ERROR_PARSE, the diagnostics, and
        // the old code keeps what it registered
        let (p, l) = s("fn save\nfn more\nSYNTAX ERROR\n");
        assert_eq!(rfReloadScript(ctx, id, p, l), RF_ERROR_PARSE);
        assert!(last_error(ctx).contains("the old code keeps running"));
        assert_eq!(script_diagnostics(ctx, id), [(3, 5, "this does not build".to_string())]);
        // line 3 of the script is line 5 of the markup: the text starts on line 3
        assert_eq!(diagnostics(ctx), [(RF_SEVERITY_ERROR, format!("[script {id}] script:5:5: this does not build"))]);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(width(ctx, "probe"), 55.0);
        assert_eq!(info(ctx, id).running, 1);
        h.take();
        assert_eq!(click(ctx, node(ctx, "save").unwrap()), Vec::<String>::new());
        assert_eq!(h.take(), ["call save"]);

        // new code that registers nothing: the stylesheet of the old code goes
        let (p, l) = s("fn save\n");
        assert_eq!(rfReloadScript(ctx, id, p, l), RF_SUCCESS);
        assert!(script_diagnostics(ctx, id).is_empty(), "a reload starts the list again");
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(width(ctx, "probe"), 0.0);
        assert_eq!(rfReloadScript(ctx, 12345, p, l), RF_ERROR_INVALID_HANDLE);
        rfDestroyContext(ctx);
    }
}

#[test]
fn a_script_that_does_not_build_at_first_is_loaded_by_a_reload() {
    unsafe {
        let (ctx, mut h) = start();
        let root = load_markup(ctx, "<box><script type=\"text/test\">SYNTAX ERROR</script><box id=\"go\" on-click=\"go\" style=\"width: 60; height: 20\"/></box>").unwrap();
        show(ctx, root);
        let id = scripts(ctx)[0];
        let i = info(ctx, id);
        assert_eq!((i.running, i.owner), (0, 0));
        assert_eq!(script_diagnostics(ctx, id).len(), 1);
        assert_eq!(click(ctx, node(ctx, "go").unwrap()), ["go"]);
        h.take();
        let (p, l) = s("fn go");
        assert_eq!(rfReloadScript(ctx, id, p, l), RF_SUCCESS);
        assert_eq!(h.take(), ["load text/test with a root"]);
        assert_eq!(click(ctx, node(ctx, "go").unwrap()), Vec::<String>::new());
        rfDestroyContext(ctx);
    }
}

#[cfg(feature = "components")]
#[test]
fn a_component_script_counts_per_instance_and_goes_with_its_owner() {
    unsafe {
        let (ctx, mut h) = start();
        // a plugin defines the component
        let (p, l) = s("plugin");
        let mut plugin = 0;
        assert_eq!(rfCreateOwner(ctx, p, l, &mut plugin), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, plugin, std::ptr::null_mut()), RF_SUCCESS);
        let comp = "<component name=\"counter\" scoped props=\"count:int=0\">\n<script type=\"text/test\">\nfn inc\nstyle 33\n</script>\n<text>{count}</text><box class=\"add\" on-click=\"inc\" style=\"width: 60; height: 20\"/></component>";
        let (p, l) = s(comp);
        assert_eq!(rfLoadComponents(ctx, p, l), RF_SUCCESS);
        assert_eq!(rfSetCurrentOwner(ctx, 0, std::ptr::null_mut()), RF_SUCCESS);
        assert_eq!(h.take(), ["load text/test before the tree"]);
        let id = scripts(ctx)[0];
        let i = info(ctx, id);
        assert!(i.component != 0 && i.root == 0 && i.owner != 0 && i.owner != plugin, "the section has an owner of its own");

        let root = load_markup(ctx, "<box><box id=\"probe\" style=\"height: 10\"/><counter id=\"a\"/><counter id=\"b\" count=\"5\"/><box id=\"keep\"/></box>").unwrap();
        show(ctx, root);
        assert_eq!(width(ctx, "probe"), 33.0);
        let add = |host: &str| {
            let (p, l) = s(".add");
            let mut n = 0;
            assert_eq!(rfQuerySelector(ctx, node(ctx, host).unwrap(), p, l, &mut n), RF_SUCCESS);
            n
        };
        assert_eq!(click(ctx, add("b")), Vec::<String>::new());
        assert_eq!(click(ctx, add("b")), Vec::<String>::new());
        assert_eq!(click(ctx, add("a")), Vec::<String>::new());
        assert_eq!(h.take(), ["call inc of an instance", "call inc of an instance", "call inc of an instance"]);
        assert_eq!((int_prop(ctx, node(ctx, "a").unwrap(), "count"), int_prop(ctx, node(ctx, "b").unwrap(), "count")), (1, 7));

        // the plugin goes: its component, the instances, and the script
        // section with what the script registered
        assert_eq!(rfDestroyOwner(ctx, plugin), RF_SUCCESS);
        assert_eq!(h.take(), ["unload text/test"]);
        assert!(scripts(ctx).is_empty());
        assert!(node(ctx, "a").is_none() && node(ctx, "keep").is_some());
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(width(ctx, "probe"), 0.0);
        rfDestroyContext(ctx);
    }
}

#[test]
fn a_script_file_reports_lines_of_its_file() {
    unsafe {
        let dir = std::env::temp_dir().join(format!("renderfi-capi-scripts-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("page.rfml"), "<box>\n\n\n  <script type=\"text/test\">\n    fn a\n    SYNTAX ERROR\n  </script>\n  <script type=\"text/test\" src=\"logic.t\"/>\n</box>").unwrap();
        std::fs::write(dir.join("logic.t"), "fn b\nSYNTAX ERROR\n").unwrap();
        let (ctx, _h) = start();
        let (p, l) = s(dir.to_str().unwrap());
        assert_eq!(rfSetAssetDirectory(ctx, p, l), RF_SUCCESS);
        let (p, l) = s("page.rfml");
        let mut root = 0;
        assert_eq!(rfLoadMarkupFile(ctx, p, l, &mut root), RF_SUCCESS, "{}", last_error(ctx));
        let ids = scripts(ctx);
        let (a, b) = (info(ctx, ids[0]), info(ctx, ids[1]));
        assert_eq!((text(a.file, a.fileLength), a.line, a.external), ("page.rfml", 4, 0));
        let b_file = text(b.file, b.fileLength).to_string();
        assert_eq!((b_file.as_str(), b.line, b.column, b.external), ("logic.t", 1, 1, 1));
        // line 3 of the inline script is line 6 of page.rfml; the file script counts from its own line 1
        let d: Vec<String> = diagnostics(ctx).into_iter().map(|d| d.1).collect();
        assert_eq!(d, ["[page.rfml:4] page.rfml:6:5: this does not build", "[logic.t] logic.t:2:5: this does not build"]);
        rfDestroyContext(ctx);
        std::fs::remove_dir_all(dir).ok();
    }
}

#[cfg(feature = "sandbox")]
#[test]
fn a_sandboxed_document_needs_the_type_in_its_policy() {
    unsafe {
        let (ctx, mut h) = start();
        let root = load_markup(ctx, "<box><box id=\"frame\" style=\"width: 200; height: 100\"/></box>").unwrap();
        show(ctx, root);
        let frame = node(ctx, "frame").unwrap();
        let doc = "<box><script type=\"text/test\">\nfn ready\n</script><text>Hi</text></box>";
        let mut policy: RfDocumentPolicy = std::mem::zeroed();
        policy.sType = RF_STRUCTURE_TYPE_DOCUMENT_POLICY;
        let (bp, bl) = s("");
        let info_with = |policy: &RfDocumentPolicy| RfDocumentInfo { sType: RF_STRUCTURE_TYPE_DOCUMENT_INFO, pNext: std::ptr::null(), sourceType: RF_DOCUMENT_SOURCE_MARKUP, pData: doc.as_ptr(), dataLength: doc.len(), base: bp, baseLength: bl, pPolicy: policy };
        // the strict policy: refused, the host sees nothing
        assert_eq!(rfLoadDocument(ctx, frame, &info_with(&policy)), RF_ERROR_PARSE);
        let e = last_error(ctx);
        assert!(e.contains("script sections do not run in a document that is not trusted") && e.contains("RfDocumentPolicy.scripts"), "{e}");
        assert!(h.take().is_empty() && scripts(ctx).is_empty());
        // the policy lists the type: it runs, and the host is told which document it is in
        (policy.scripts, policy.scriptsLength) = s("text/test");
        assert_eq!(rfLoadDocument(ctx, frame, &info_with(&policy)), RF_SUCCESS, "{}", last_error(ctx));
        assert_eq!(h.take(), ["load text/test with a root", "call ready"]);
        let i = info(ctx, scripts(ctx)[0]);
        assert_eq!((i.root, i.document), (frame, frame));
        assert_eq!(rfUnloadDocument(ctx, frame), RF_SUCCESS);
        assert_eq!(h.take(), ["unload text/test"]);
        rfDestroyContext(ctx);
    }
}
