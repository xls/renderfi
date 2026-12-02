//! The C API for documents that are not trusted (`rfLoadDocument`) and
//! for signed bundles (`rfSetAssetBundleSigned`).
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

unsafe fn by_id(ctx: RfContext, id: &str) -> Option<RfNode> {
    let mut n = 0;
    (unsafe { rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut n) } == RF_SUCCESS).then_some(n)
}

unsafe fn last_error(ctx: RfContext) -> String {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    unsafe { rfGetLastError(ctx, &mut p, &mut n) };
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p.cast::<u8>(), n) }).into_owned()
}

fn policy() -> RfDocumentPolicy {
    // SAFETY: the struct is plain data; zero is its documented start.
    let mut p: RfDocumentPolicy = unsafe { std::mem::zeroed() };
    p.sType = RF_STRUCTURE_TYPE_DOCUMENT_POLICY;
    p
}

fn info(kind: RfDocumentSourceType, data: &[u8], base: &str, policy: *const RfDocumentPolicy) -> RfDocumentInfo {
    RfDocumentInfo { sType: RF_STRUCTURE_TYPE_DOCUMENT_INFO, pNext: std::ptr::null(), sourceType: kind, pData: data.as_ptr(), dataLength: data.len(), base: base.as_ptr() as *const c_char, baseLength: base.len(), pPolicy: policy }
}

unsafe fn click(ctx: RfContext, x: f32, y: f32) -> Vec<String> {
    let mut names = Vec::new();
    for ty in [RF_INPUT_POINTER_DOWN, RF_INPUT_POINTER_UP] {
        let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
        e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
        e.r#type = ty;
        (e.x, e.y) = (x, y);
        assert_eq!(unsafe { rfInput(ctx, &e) }, RF_SUCCESS);
    }
    loop {
        let mut a: RfAction = unsafe { std::mem::zeroed() };
        a.sType = RF_STRUCTURE_TYPE_ACTION;
        if unsafe { rfNextAction(ctx, &mut a) } != RF_SUCCESS {
            return names;
        }
        names.push(String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(a.name.cast::<u8>(), a.nameLength) }).into_owned());
    }
}

#[test]
fn a_document_from_c_is_sandboxed() {
    unsafe {
        let ctx = context();
        let app = r#"<box id="root" style="width: 400; height: 300"><box id="frame" style="position: absolute; left: 100; top: 100; width: 200; height: 100"/></box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, app.as_ptr() as *const c_char, app.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        let frame = by_id(ctx, "frame").unwrap();

        // the strict policy (NULL): a widget of the app is refused, and no action leaves
        let doc = r#"<box id="inner" on-click="pay" style="width: 2000; height: 2000"/>"#;
        assert_eq!(rfLoadDocument(ctx, frame, &info(RF_DOCUMENT_SOURCE_MARKUP, doc.as_bytes(), "", std::ptr::null())), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert!(click(ctx, 150.0, 150.0).is_empty(), "'pay' is not on the list");
        assert!(click(ctx, 50.0, 50.0).is_empty(), "outside the container the document is not there");
        assert!(by_id(ctx, "inner").is_none(), "the app's lookups do not see the document's nodes");
        let mut container = 0;
        assert_eq!(rfGetDocument(ctx, frame, &mut container), RF_EMPTY);

        // with the action on the list
        let mut p = policy();
        let actions = "pay nav:* note:text";
        (p.actions, p.actionsLength) = (actions.as_ptr() as *const c_char, actions.len());
        p.maxNodes = 5;
        assert_eq!(rfLoadDocument(ctx, frame, &info(RF_DOCUMENT_SOURCE_MARKUP, doc.as_bytes(), "", &p)), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 300.0), RF_SUCCESS);
        assert_eq!(click(ctx, 150.0, 150.0), ["pay"]);

        // limits and errors come back as RF_ERROR_PARSE with the reason
        let big = format!("<box>{}</box>", "<box/>".repeat(20));
        assert_eq!(rfLoadDocument(ctx, frame, &info(RF_DOCUMENT_SOURCE_MARKUP, big.as_bytes(), "", &p)), RF_ERROR_PARSE);
        assert!(last_error(ctx).contains("more than 5 nodes"), "{}", last_error(ctx));
        assert_eq!(rfUnloadDocument(ctx, frame), RF_EMPTY, "a refused document leaves nothing");

        // struct checks
        let mut bad = policy();
        bad.sType = 0;
        assert_eq!(rfLoadDocument(ctx, frame, &info(RF_DOCUMENT_SOURCE_MARKUP, doc.as_bytes(), "", &bad)), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfLoadDocument(ctx, 12345, &info(RF_DOCUMENT_SOURCE_MARKUP, doc.as_bytes(), "", std::ptr::null())), RF_ERROR_INVALID_HANDLE);
        assert_eq!(rfLoadDocument(ctx, frame, std::ptr::null()), RF_ERROR_INVALID_ARGUMENT);

        assert_eq!(rfLoadDocument(ctx, frame, &info(RF_DOCUMENT_SOURCE_MARKUP, doc.as_bytes(), "", &p)), RF_SUCCESS);
        assert_eq!(rfUnloadDocument(ctx, frame), RF_SUCCESS);
        rfDestroyContext(ctx);
    }
}

#[test]
fn signed_bundles_from_c() {
    unsafe {
        let ctx = context();
        let files = vec![("main.rfml".to_string(), br#"<box id="from-bundle"/>"#.to_vec())];
        let plain = rf_bundle::write_rfb(&files, true);
        let secret = [9u8; 32];
        let public = rf_bundle::sign::public_key(&secret);
        let signed = rf_bundle::sign::sign_rfb(&plain, &secret);

        // as the app's assets
        assert_eq!(rfSetAssetBundleSigned(ctx, plain.as_ptr(), plain.len(), public.as_ptr()), RF_ERROR_PARSE);
        assert!(last_error(ctx).contains("not signed"));
        let other = rf_bundle::sign::public_key(&[1u8; 32]);
        assert_eq!(rfSetAssetBundleSigned(ctx, signed.as_ptr(), signed.len(), other.as_ptr()), RF_ERROR_PARSE);
        assert_eq!(rfSetAssetBundleSigned(ctx, signed.as_ptr(), signed.len(), public.as_ptr()), RF_SUCCESS);
        let mut root = 0;
        assert_eq!(rfLoadMarkupFile(ctx, "main.rfml".as_ptr() as *const c_char, 9, &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);

        // as a document that must be signed
        let mut p = policy();
        p.pSignerKey = public.as_ptr();
        assert_eq!(rfLoadDocument(ctx, root, &info(RF_DOCUMENT_SOURCE_BUNDLE, &plain, "main.rfml", &p)), RF_ERROR_PARSE);
        assert_eq!(rfLoadDocument(ctx, root, &info(RF_DOCUMENT_SOURCE_BUNDLE, &signed, "main.rfml", &p)), RF_SUCCESS);
        let mut container = 0;
        let mut kids = [0u64; 4];
        let mut n = 4u32;
        assert_eq!(rfGetChildren(ctx, root, &mut n, kids.as_mut_ptr()), RF_SUCCESS);
        assert_eq!(rfGetDocument(ctx, kids[0], &mut container), RF_SUCCESS);
        assert_eq!(container, root);
        rfDestroyContext(ctx);
    }
}
