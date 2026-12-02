//! Gestures, pointer capture, pinches and motion values through the C API.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

unsafe fn input(ctx: RfContext, ty: RfInputType, x: f32, y: f32, dx: f32, dy: f32) -> RfResult {
    let mut e: RfInputEvent = unsafe { std::mem::zeroed() };
    e.sType = RF_STRUCTURE_TYPE_INPUT_EVENT;
    (e.r#type, e.x, e.y, e.dx, e.dy) = (ty, x, y, dx, dy);
    unsafe { rfInput(ctx, &e) }
}

/// The actions queued now: (event, name, vx, float payload).
unsafe fn actions(ctx: RfContext) -> Vec<(RfActionEvent, String, f32, Option<f64>)> {
    let mut out = Vec::new();
    let mut a: RfAction = unsafe { std::mem::zeroed() };
    while unsafe { rfNextAction(ctx, &mut a) } == RF_SUCCESS {
        let name = String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(a.name.cast::<u8>(), a.nameLength) }).into_owned();
        let payload = (a.payload.r#type == RF_VALUE_TYPE_FLOAT).then(|| a.payload.number[0]);
        out.push((a.event, name, a.vx, payload));
    }
    out
}

#[test]
fn pans_pinches_capture_and_motion_from_c() {
    unsafe {
        let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 0 };
        let mut ctx: RfContext = std::ptr::null_mut();
        assert_eq!(rfCreateContext(&ci, &mut ctx), RF_SUCCESS);
        let markup = r#"<box style="flex-direction: row; width: 400; height: 100">
            <box style="width: 200" on-pan="card" on-pinch="zoom" gesture-axis="x"/>
            <box style="width: 200" on-release="other"/>
        </box>"#;
        let mut root = 0;
        assert_eq!(rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root), RF_SUCCESS);
        assert_eq!(rfSetRoot(ctx, root), RF_SUCCESS);
        assert_eq!(rfUpdate(ctx, 400.0, 100.0), RF_SUCCESS);
        let card = rf_first_child(ctx, root);

        // a pan: the actions carry the offset and the speed
        assert_eq!(input(ctx, RF_INPUT_POINTER_DOWN, 50.0, 50.0, 0.0, 0.0), RF_SUCCESS);
        assert_eq!(input(ctx, RF_INPUT_POINTER_MOVE, 70.0, 50.0, 0.0, 0.0), RF_SUCCESS);
        let a = actions(ctx);
        assert_eq!((a[0].0, a[0].1.as_str()), (RF_ACTION_PAN_START, "card"));
        // the capture keeps the release on the card, also over the other box
        assert_eq!(rfSetPointerCapture(ctx, card), RF_SUCCESS);
        assert_eq!(input(ctx, RF_INPUT_POINTER_UP, 300.0, 50.0, 0.0, 0.0), RF_SUCCESS);
        let a = actions(ctx);
        assert!(a.iter().any(|x| x.0 == RF_ACTION_PAN_END), "{a:?}");
        assert!(a.iter().all(|x| x.1 != "other"), "{a:?}");
        assert_eq!(rfSetPointerCapture(ctx, 987_654), RF_ERROR_INVALID_HANDLE);

        // a pinch: dx is the change of the scale
        assert_eq!(input(ctx, RF_INPUT_PINCH_BEGIN, 50.0, 50.0, 0.0, 0.0), RF_SUCCESS);
        assert_eq!(input(ctx, RF_INPUT_PINCH, 50.0, 50.0, 2.0, 0.0), RF_SUCCESS);
        assert_eq!(input(ctx, RF_INPUT_PINCH_END, 50.0, 50.0, 0.0, 0.0), RF_SUCCESS);
        let a = actions(ctx);
        let events: Vec<RfActionEvent> = a.iter().map(|x| x.0).collect();
        assert_eq!(events, [RF_ACTION_PINCH_START, RF_ACTION_PINCH, RF_ACTION_PINCH_END]);
        assert_eq!(a[1].3, Some(2.0));

        // a motion value: a snap to the nearest point, then its end action
        let points = [0.0f32, 300.0];
        let name = "card.rest";
        let mut info: RfMotionInfo = std::mem::zeroed();
        info.sType = RF_STRUCTURE_TYPE_MOTION_INFO;
        (info.node, info.channel, info.kind, info.velocity) = (card, RF_MOTION_CHANNEL_TRANSLATE_X, RF_MOTION_KIND_SNAP, 800.0);
        (info.pPoints, info.pointCount) = (points.as_ptr(), 2);
        (info.actionName, info.actionNameLength) = (name.as_ptr() as *const c_char, name.len());
        assert_eq!(rfSetMotion(ctx, &info), RF_SUCCESS);
        let (mut value, mut moving) = (0.0f32, 0u32);
        assert_eq!(rfGetMotionValue(ctx, card, RF_MOTION_CHANNEL_TRANSLATE_X, &mut value, &mut moving), RF_SUCCESS);
        assert_eq!(moving, 1);
        // (the clock runs in real time here: wait for the rest)
        for _ in 0..400 {
            std::thread::sleep(std::time::Duration::from_millis(10));
            assert_eq!(rfUpdate(ctx, 400.0, 100.0), RF_SUCCESS);
            assert_eq!(rfGetMotionValue(ctx, card, RF_MOTION_CHANNEL_TRANSLATE_X, &mut value, &mut moving), RF_SUCCESS);
            if moving == 0 {
                break;
            }
        }
        assert_eq!((value, moving), (300.0, 0), "800 px/s rests nearer 300 than 0");
        let a = actions(ctx);
        assert_eq!((a[0].0, a[0].1.as_str(), a[0].3), (RF_ACTION_MOTION_END, "card.rest", Some(300.0)));
        // a snap needs points; a bad channel is an error with a text
        info.pointCount = 0;
        assert_eq!(rfSetMotion(ctx, &info), RF_ERROR_INVALID_ARGUMENT);
        info.channel = 9;
        assert_eq!(rfSetMotion(ctx, &info), RF_ERROR_INVALID_ARGUMENT);
        rfDestroyContext(ctx);
    }
}

/// The first child of `node`.
unsafe fn rf_first_child(ctx: RfContext, node: RfNode) -> RfNode {
    let mut child = 0;
    let mut count = 1u32;
    assert!(unsafe { rfGetChildren(ctx, node, &mut count, &mut child) } >= 0);
    child
}
