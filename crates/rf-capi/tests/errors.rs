//! The text of `rfGetLastError`: every failing call leaves a text that
//! names what was wrong, and the text is never the one of an earlier call.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

unsafe fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

unsafe fn atom(ctx: RfContext, s: &str) -> RfAtom {
    unsafe { rfIntern(ctx, s.as_ptr() as *const c_char, s.len()) }
}

unsafe fn root(ctx: RfContext) -> RfNode {
    let markup = r#"<box id="root" style="width: 400; height: 300"/>"#;
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    root
}

fn string_value(s: &str) -> RfValue {
    RfValue { r#type: RF_VALUE_TYPE_STRING, unit: 0, integer: 0, number: [0.0; 4], string: s.as_ptr() as *const c_char, stringLength: s.len() }
}

fn info(type_name: &str) -> RfNodeCreateInfo {
    let mut ci: RfNodeCreateInfo = unsafe { std::mem::zeroed() };
    (ci.sType, ci.typeName, ci.typeNameLength) = (RF_STRUCTURE_TYPE_NODE_CREATE_INFO, type_name.as_ptr() as *const c_char, type_name.len());
    ci
}

unsafe fn last_error(ctx: RfContext) -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    assert_eq!(unsafe { rfGetLastError(ctx, &mut p, &mut n) }, RF_SUCCESS);
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned()
}

/// `code` came back and the text has every one of `words`.
#[track_caller]
unsafe fn expect(ctx: RfContext, got: RfResult, code: RfResult, words: &[&str]) {
    let text = unsafe { last_error(ctx) };
    assert_eq!(got, code, "{text}");
    for w in words {
        assert!(text.contains(w), "the text must have '{w}': {text}");
    }
}

#[test]
fn a_picture_that_cannot_be_warmed_says_why() {
    unsafe {
        let ctx = context();
        let warm = |src: &str| rfWarmImage(ctx, src.as_ptr() as *const c_char, src.len(), 0.0, 0.0);
        expect(ctx, warm(""), RF_ERROR_INVALID_ARGUMENT, &["rfWarmImage", "empty src"]);
        expect(ctx, warm("photos/a.png"), RF_ERROR_IO, &["no source for 'photos/a.png'"]);
        expect(ctx, warm("icons/a.svg"), RF_ERROR_IO, &["not a picture file"]);
        // a folder of assets: a file that is there warms, one that is not says so
        let dir = std::env::temp_dir().join(format!("renderfi-capi-warm-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.png"), b"not decoded before a node or a worker asks").unwrap();
        let d = dir.to_str().unwrap();
        assert_eq!(rfSetAssetDirectory(ctx, d.as_ptr() as *const c_char, d.len()), RF_SUCCESS);
        assert_eq!(rfWarmImage(ctx, "a.png".as_ptr() as *const c_char, 5, 300.0, 200.0), RF_SUCCESS);
        expect(ctx, warm("b.png"), RF_ERROR_IO, &["b.png: not found in the assets"]);
        // a hold: kept, released once, and a second release says why
        let keep = |src: &str| rfKeepImage(ctx, src.as_ptr() as *const c_char, src.len());
        let release = |src: &str| rfReleaseImage(ctx, src.as_ptr() as *const c_char, src.len());
        expect(ctx, keep(""), RF_ERROR_INVALID_ARGUMENT, &["rfKeepImage", "empty src"]);
        assert_eq!(keep("a.png"), RF_SUCCESS);
        assert_eq!(release("a.png"), RF_SUCCESS);
        expect(ctx, release("a.png"), RF_ERROR_INVALID_ARGUMENT, &["rfReleaseImage", "no hold"]);
        rfDestroyContext(ctx);
        std::fs::remove_dir_all(dir).ok();
    }
}

#[test]
fn an_unknown_property_names_the_type_the_property_and_the_closest_name() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let got = rfSetProperty(ctx, root, atom(ctx, "widht"), &string_value("10"));
        expect(ctx, got, RF_ERROR_UNKNOWN_PROPERTY, &["'box'", "'widht'", "did you mean 'width'?"]);
        let mut v: RfValue = std::mem::zeroed();
        let got = rfGetProperty(ctx, root, atom(ctx, "heigth"), &mut v);
        expect(ctx, got, RF_ERROR_UNKNOWN_PROPERTY, &["'heigth'", "did you mean 'height'?"]);
        rfDestroyContext(ctx);
    }
}

#[test]
fn an_unknown_type_names_the_type() {
    unsafe {
        let ctx = context();
        let mut node = 0;
        let got = rfCreateNode(ctx, &info("bx"), &mut node);
        expect(ctx, got, RF_ERROR_UNKNOWN_TYPE, &["'bx'", "'box'"]);
        let mut ty = 0;
        let got = rfFindType(ctx, atom(ctx, "no-such-type"), &mut ty);
        expect(ctx, got, RF_ERROR_UNKNOWN_TYPE, &["'no-such-type'"]);
        let mut type_info: RfTypeInfo = std::mem::zeroed();
        let got = rfGetTypeInfo(ctx, 99_999, &mut type_info);
        expect(ctx, got, RF_ERROR_UNKNOWN_TYPE, &["99999"]);
        rfDestroyContext(ctx);
    }
}

#[test]
fn a_wrong_value_names_the_property_and_the_kinds() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let got = rfSetProperty(ctx, root, atom(ctx, "flex-direction"), &string_value("diagonal"));
        expect(ctx, got, RF_ERROR_TYPE_MISMATCH, &["'flex-direction'", "enum", "string"]);
        rfDestroyContext(ctx);
    }
}

#[test]
fn a_dead_node_and_a_cycle_name_the_nodes() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let mut child = 0;
        let mut ci = info("box");
        ci.parent = root;
        assert_eq!(rfCreateNode(ctx, &ci, &mut child), RF_SUCCESS);
        // a node under its own child
        let got = rfAppendChild(ctx, child, root);
        expect(ctx, got, RF_ERROR_CYCLE, &[&root.to_string(), &child.to_string(), "ancestor"]);
        // a node that is gone
        assert_eq!(rfDestroyNode(ctx, child), RF_SUCCESS);
        let got = rfSetProperty(ctx, child, atom(ctx, "width"), &string_value("10"));
        expect(ctx, got, RF_ERROR_INVALID_HANDLE, &[&child.to_string(), "does not exist"]);
        rfDestroyContext(ctx);
    }
}

#[test]
fn bad_arguments_name_the_argument() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let got = rfSetProperty(ctx, root, atom(ctx, "width"), std::ptr::null());
        expect(ctx, got, RF_ERROR_INVALID_ARGUMENT, &["pValue", "NULL"]);
        let got = rfGetProperty(ctx, root, atom(ctx, "width"), std::ptr::null_mut());
        expect(ctx, got, RF_ERROR_INVALID_ARGUMENT, &["pValue", "NULL"]);
        // a context that is not one
        let got = rfSetProperty(std::ptr::null_mut(), root, 1, &string_value("10"));
        expect(ctx, got, RF_ERROR_INVALID_HANDLE, &["context", "rfCreateContext"]);
        // markup that does not parse: line, column and the problem
        let bad = "<box><text>";
        let mut node = 0;
        let got = rfLoadMarkup(ctx, bad.as_ptr() as *const c_char, bad.len(), &mut node);
        let text = last_error(ctx);
        assert_eq!(got, RF_ERROR_PARSE, "{text}");
        assert!(text.starts_with("1:"), "{text}");
        rfDestroyContext(ctx);
    }
}

#[test]
fn the_wrong_thread_says_what_to_do() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let at = ctx as usize;
        std::thread::spawn(move || {
            let ctx = at as RfContext;
            let mut v: RfValue = std::mem::zeroed();
            let got = rfGetProperty(ctx, root, 1, &mut v);
            // (the text is the one of this thread)
            expect(ctx, got, RF_ERROR_WRONG_THREAD, &["owner thread"]);
        })
        .join()
        .unwrap();
        rfDestroyContext(ctx);
    }
}

/// A failure never leaves the text of an earlier failure, and a call
/// that succeeds leaves the text as it is.
#[test]
fn the_text_is_never_stale() {
    unsafe {
        let ctx = context();
        let root = root(ctx);
        let got = rfSetProperty(ctx, root, atom(ctx, "widht"), &string_value("10"));
        expect(ctx, got, RF_ERROR_UNKNOWN_PROPERTY, &["'widht'"]);
        // success: the text stays
        assert_eq!(rfSetProperty(ctx, root, atom(ctx, "width"), &string_value("10")), RF_SUCCESS);
        assert!(last_error(ctx).contains("'widht'"));
        // another failure, of a function that names no value itself: a new text
        let got = rfSetRoot(std::ptr::null_mut(), root);
        let text = last_error(ctx);
        assert_eq!(got, RF_ERROR_INVALID_HANDLE);
        assert!(!text.contains("widht") && !text.is_empty(), "{text}");
        rfDestroyContext(ctx);
    }
}

/// Every exported function that returns an RfResult runs its body in
/// `guard` (or in a helper that does), so that a failure always has a
/// text. Only rfGetLastError does not: it reads the text.
#[test]
fn api_functions_run_in_guard() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut bare = Vec::new();
    let mut total = 0;
    for entry in std::fs::read_dir(&dir).unwrap().flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.ends_with(".rs") || name == "generated.rs" {
            continue;
        }
        let text = std::fs::read_to_string(entry.path()).unwrap();
        // the helpers of this file that run their closure in `guard`
        let guarded_helpers: Vec<&str> = text
            .split("\nfn ")
            .chain(text.split("\nunsafe fn "))
            .chain(text.split("\npub(crate) fn "))
            .chain(text.split("\npub(crate) unsafe fn "))
            .skip(1)
            .filter(|body| body.split("\n}\n").next().is_some_and(|b| b.contains("guard(")))
            .filter_map(|body| body.split(['(', '<']).next())
            .collect();
        let mut rest = text.as_str();
        while let Some(at) = rest.find("extern \"C\" fn rf") {
            rest = &rest[at + "extern \"C\" fn ".len()..];
            let fn_name = rest.split('(').next().unwrap_or("");
            let Some(open) = rest.find(" {\n") else { break };
            let header = &rest[..open];
            if !header.ends_with("-> RfResult") {
                continue;
            }
            total += 1;
            let body = rest[open..].split("\n}\n").next().unwrap_or("");
            let guarded = body.contains("guard(") || guarded_helpers.iter().any(|h| !h.is_empty() && body.contains(&format!("{h}(")));
            if !guarded {
                bare.push(fn_name.to_string());
            }
        }
    }
    assert!(total > 200, "the functions were not found ({total})");
    bare.sort();
    // rfGetLastError reads the text, so it must not write one
    assert_eq!(bare, ["rfGetLastError"], "these functions do not run in guard: a new function must use `guard`");
}

/// rfSetCustomValidity, the web's setCustomValidity: a message makes a
/// field of the HTML preset :invalid, an empty one clears it; any other
/// node, a wrong sType or text that is not UTF-8 is refused with a text
/// that says so.
#[test]
fn a_custom_validity_message_needs_a_field_of_the_html_preset() {
    unsafe {
        let ctx = context();
        let markup = r#"<link rel="preset" href="html"><form id="f"><input id="u" value="ada"><p id="t">text</p></form>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        let find = |sel: &str| {
            let mut n = 0;
            let r = rfQuerySelector(ctx, 0, sel.as_ptr() as *const c_char, sel.len(), &mut n);
            assert!(r == RF_SUCCESS || r == RF_EMPTY, "{sel}: {r}");
            n
        };
        let (u, t) = (find("#u"), find("#t"));
        let info = |m: &str| RfCustomValidityInfo { sType: RF_STRUCTURE_TYPE_CUSTOM_VALIDITY_INFO, pNext: std::ptr::null(), message: m.as_ptr() as *const c_char, messageLength: m.len() };
        assert_eq!(find("#u:invalid"), 0);
        assert_eq!(rfSetCustomValidity(ctx, u, &info("That name is taken.")), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(find("#u:invalid"), u);
        assert_eq!(rfSetCustomValidity(ctx, u, &info("")), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(find("#u:valid"), u);
        expect(ctx, rfSetCustomValidity(ctx, t, &info("x")), RF_ERROR_INVALID_ARGUMENT, &["rfSetCustomValidity", "no field"]);
        let mut bad = info("x");
        bad.sType = RF_STRUCTURE_TYPE_SCROLL_TO_INFO;
        expect(ctx, rfSetCustomValidity(ctx, u, &bad), RF_ERROR_INVALID_ARGUMENT, &["sType", "RF_STRUCTURE_TYPE_CUSTOM_VALIDITY_INFO"]);
        let bytes = [0xffu8, 0xfe];
        let not_text = RfCustomValidityInfo { message: bytes.as_ptr() as *const c_char, messageLength: 2, ..info("") };
        expect(ctx, rfSetCustomValidity(ctx, u, &not_text), RF_ERROR_INVALID_ARGUMENT, &["UTF-8"]);
        expect(ctx, rfSetCustomValidity(ctx, u, std::ptr::null()), RF_ERROR_INVALID_ARGUMENT, &["pInfo"]);
        rfDestroyContext(ctx);
    }
}
