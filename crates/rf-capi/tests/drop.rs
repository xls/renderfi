//! Drags from other apps through the C API: the drop input types,
//! rfAcceptDrop and the payload of RF_ACTION_DROP.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::{c_char, c_void};

unsafe fn input(ctx: RfContext, ty: RfInputType, x: f32, y: f32, text: &str, data: &[u8]) -> RfResult {
    let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    (e.r#type, e.x, e.y) = (ty, x, y);
    (e.text, e.textLength) = (text.as_ptr() as *const c_char, text.len());
    (e.data, e.dataLength) = (data.as_ptr() as *const c_void, data.len());
    unsafe { rfInput(ctx, &e) }
}

unsafe fn accepted(ctx: RfContext) -> Option<String> {
    let (mut p, mut n): (*const c_char, usize) = (std::ptr::null(), 0);
    match unsafe { rfAcceptDrop(ctx, &mut p, &mut n) } {
        RF_SUCCESS => Some(String::from_utf8(unsafe { std::slice::from_raw_parts(p as *const u8, n) }.to_vec()).unwrap()),
        r => {
            assert_eq!(r, RF_EMPTY);
            None
        }
    }
}

/// The actions queued now: (event, name, string payload).
unsafe fn actions(ctx: RfContext) -> Vec<(RfActionEvent, String, Option<String>)> {
    let mut out = Vec::new();
    let mut a: RfAction = unsafe { std::mem::zeroed() };
    while unsafe { rfNextAction(ctx, &mut a) } == RF_SUCCESS {
        let text = |p: *const c_char, n: usize| String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(p as *const u8, n) }).into_owned();
        let payload = (a.payload.r#type == RF_VALUE_TYPE_STRING).then(|| text(a.payload.string, a.payload.stringLength));
        out.push((a.event, text(a.name, a.nameLength), payload));
    }
    out
}

#[test]
fn drops_from_c_accept_and_deliver() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let markup = r#"<box style="flex-direction: row; width: 300; height: 100">
            <box style="width: 100" on-drop="files" drop-accept="files"/>
            <box style="width: 100" on-drop="pic" drop-accept="image"/>
        </box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 300.0, 100.0), RF_SUCCESS);

        // files: offered types one per line; the zone takes the uri-list
        assert_eq!(input(ctx, RF_INPUT_DROP_ENTER, 50.0, 50.0, "text/uri-list\ntext/plain\n", &[]), RF_SUCCESS);
        assert_eq!(accepted(ctx).as_deref(), Some("text/uri-list"));
        assert_eq!(actions(ctx), [(RF_ACTION_DROP_ENTER, "files".to_string(), None)]);
        // off every zone: refuse
        assert_eq!(input(ctx, RF_INPUT_DROP_MOVE, 250.0, 50.0, "", &[]), RF_SUCCESS);
        assert_eq!(accepted(ctx), None);
        assert_eq!(input(ctx, RF_INPUT_DROP_MOVE, 50.0, 50.0, "", &[]), RF_SUCCESS);
        actions(ctx);
        let list = b"file:///tmp/a%20b.txt\r\n";
        assert_eq!(input(ctx, RF_INPUT_DROP, 50.0, 50.0, "text/uri-list", list), RF_SUCCESS);
        assert_eq!(actions(ctx), [(RF_ACTION_DROP, "files".to_string(), Some("/tmp/a b.txt".to_string()))]);
        assert_eq!(accepted(ctx), None, "the drag is over");

        // an image: the payload names the image it is decoded into
        assert_eq!(input(ctx, RF_INPUT_DROP_ENTER, 150.0, 50.0, "image/png", &[]), RF_SUCCESS);
        assert_eq!(accepted(ctx).as_deref(), Some("image/png"));
        assert_eq!(input(ctx, RF_INPUT_DROP, 150.0, 50.0, "image/png", &[0x89, b'P']), RF_SUCCESS);
        let a = actions(ctx);
        assert_eq!(a.last(), Some(&(RF_ACTION_DROP, "pic".to_string(), Some("drop:1".to_string()))));

        // leave, and a cancel with no drag: both fine
        assert_eq!(input(ctx, RF_INPUT_DROP_ENTER, 50.0, 50.0, "text/uri-list", &[]), RF_SUCCESS);
        assert_eq!(input(ctx, RF_INPUT_DROP_LEAVE, 0.0, 0.0, "", &[]), RF_SUCCESS);
        assert_eq!(actions(ctx).last().map(|a| a.0), Some(RF_ACTION_DROP_LEAVE));
        assert_eq!(input(ctx, RF_INPUT_POINTER_CANCEL, 0.0, 0.0, "", &[]), RF_SUCCESS);

        // bad arguments
        let mut e: RfInputEvent = std::mem::zeroed();
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
        (e.r#type, e.dataLength) = (RF_INPUT_DROP, 4); // data NULL with a length
        assert_eq!(rfInput(ctx, &e), RF_ERROR_INVALID_ARGUMENT);
        assert_eq!(rfAcceptDrop(ctx, std::ptr::null_mut(), std::ptr::null_mut()), RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}
