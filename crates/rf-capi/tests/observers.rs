//! Observers from C: rfCreateObserver, rfObserve, rfNextObserverEntry, and
//! the actions of on-resize and on-intersect.
#![allow(non_snake_case)]

use renderfi_c::generated::*;
use renderfi_c::*;
use std::ffi::c_char;

fn context() -> RfContext {
    let ci = RfContextCreateInfo { sType: RF_STRUCTURE_TYPE_CONTEXT_CREATE_INFO, pNext: std::ptr::null(), apiVersion: RF_HEADER_VERSION, workerThreads: 1, loadDefaultFonts: 1 };
    let mut ctx: RfContext = std::ptr::null_mut();
    assert_eq!(unsafe { rfCreateContext(&ci, &mut ctx) }, RF_SUCCESS);
    ctx
}

fn load(ctx: RfContext, markup: &str) -> RfNode {
    let mut root = 0;
    assert_eq!(unsafe { rfLoadMarkup(ctx, markup.as_ptr() as *const c_char, markup.len(), &mut root) }, RF_SUCCESS);
    assert_eq!(unsafe { rfSetRoot(ctx, root) }, RF_SUCCESS);
    root
}

fn node(ctx: RfContext, id: &str) -> RfNode {
    let mut n = 0;
    assert_eq!(unsafe { rfGetNodeById(ctx, id.as_ptr() as *const c_char, id.len(), &mut n) }, RF_SUCCESS);
    n
}

fn info(kind: RfObserverKind) -> RfObserverInfo {
    // (zero it, then set sType and kind)
    let mut i: RfObserverInfo = unsafe { std::mem::zeroed() };
    i.sType = RF_STRUCTURE_TYPE_OBSERVER_INFO;
    i.kind = kind;
    i
}

fn entries(ctx: RfContext) -> Vec<RfObserverEntry> {
    let mut out = Vec::new();
    loop {
        let mut e: RfObserverEntry = unsafe { std::mem::zeroed() };
        match unsafe { rfNextObserverEntry(ctx, &mut e) } {
            RF_SUCCESS => out.push(e),
            RF_EMPTY => return out,
            r => panic!("rfNextObserverEntry: {r}"),
        }
    }
}

fn actions(ctx: RfContext) -> Vec<(RfActionEvent, String, RfNode, f32, f32)> {
    let mut out = Vec::new();
    loop {
        let mut a: RfAction = unsafe { std::mem::zeroed() };
        if unsafe { rfNextAction(ctx, &mut a) } != RF_SUCCESS {
            return out;
        }
        let name = unsafe { std::str::from_utf8(std::slice::from_raw_parts(a.name.cast::<u8>(), a.nameLength)).unwrap().to_string() };
        out.push((a.event, name, a.node, a.dx, a.dy));
    }
}

#[test]
fn resize_and_intersection_observers_from_c() {
    let ctx = context();
    load(
        ctx,
        r#"<box style="flex-direction: column; align-items: flex-start">
            <box id="list" style="flex-direction: column; width: 100; height: 50; overflow: scroll">
              <box id="a" style="width: 100; height: 40; flex-shrink: 0; padding: 5"/>
              <box id="b" style="width: 100; height: 40; flex-shrink: 0"/>
            </box>
          </box>"#,
    );
    assert_eq!(unsafe { rfUpdate(ctx, 300.0, 200.0) }, RF_SUCCESS);
    let (list, a, b) = (node(ctx, "list"), node(ctx, "a"), node(ctx, "b"));

    // a resize observer of the border box
    let mut ri = info(RF_OBSERVER_KIND_RESIZE);
    ri.resizeBox = RF_RESIZE_BOX_BORDER_BOX;
    let mut resize = 0;
    assert_eq!(unsafe { rfCreateObserver(ctx, &ri, &mut resize) }, RF_SUCCESS);
    assert_eq!(unsafe { rfObserve(ctx, resize, a) }, RF_SUCCESS);

    // an intersection observer of the list, with two thresholds
    let thresholds = [0.0f32, 1.0];
    let mut ii = info(RF_OBSERVER_KIND_INTERSECTION);
    ii.root = list;
    ii.pThresholds = thresholds.as_ptr();
    ii.thresholdCount = 2;
    let margin = "0px";
    ii.rootMargin = margin.as_ptr() as *const c_char;
    ii.rootMarginLength = margin.len();
    let mut seen = 0;
    assert_eq!(unsafe { rfCreateObserver(ctx, &ii, &mut seen) }, RF_SUCCESS);
    assert_eq!(unsafe { rfObserve(ctx, seen, a) }, RF_SUCCESS);
    assert_eq!(unsafe { rfObserve(ctx, seen, b) }, RF_SUCCESS);

    assert_eq!(unsafe { rfUpdate(ctx, 300.0, 200.0) }, RF_SUCCESS);
    let e = entries(ctx);
    // by observer, then in document order
    assert_eq!(e.iter().map(|e| (e.observer, e.node, e.kind)).collect::<Vec<_>>(), [(resize, a, RF_OBSERVER_KIND_RESIZE), (seen, a, RF_OBSERVER_KIND_INTERSECTION), (seen, b, RF_OBSERVER_KIND_INTERSECTION)]);
    assert_eq!((e[0].sType, e[0].borderBox.width, e[0].borderBox.height, e[0].contentBox.width), (RF_STRUCTURE_TYPE_OBSERVER_ENTRY, 100.0, 40.0, 90.0));
    assert_eq!((e[1].isIntersecting, e[1].intersectionRatio), (1, 1.0));
    assert_eq!((e[2].isIntersecting, e[2].intersectionRatio, e[2].intersectionRect.height), (1, 0.25, 10.0));
    assert_eq!((e[2].rootBounds.width, e[2].rootBounds.height), (100.0, 50.0));

    // an idle frame: nothing
    assert_eq!(unsafe { rfUpdate(ctx, 300.0, 200.0) }, RF_SUCCESS);
    assert!(entries(ctx).is_empty());

    // unobserve, disconnect, destroy; a stale handle is an error with a text
    assert_eq!(unsafe { rfUnobserve(ctx, seen, b) }, RF_SUCCESS);
    assert_eq!(unsafe { rfUnobserve(ctx, seen, b) }, RF_EMPTY);
    assert_eq!(unsafe { rfDisconnectObserver(ctx, seen) }, RF_SUCCESS);
    assert_eq!(unsafe { rfDestroyObserver(ctx, seen) }, RF_SUCCESS);
    assert_eq!(unsafe { rfObserve(ctx, seen, a) }, RF_ERROR_INVALID_HANDLE);
    assert_eq!(unsafe { rfDestroyObserver(ctx, resize) }, RF_SUCCESS);

    // bad infos
    let mut bad = info(RF_OBSERVER_KIND_INTERSECTION);
    let text = "10em";
    bad.rootMargin = text.as_ptr() as *const c_char;
    bad.rootMarginLength = text.len();
    let mut h = 0;
    assert_eq!(unsafe { rfCreateObserver(ctx, &bad, &mut h) }, RF_ERROR_INVALID_ARGUMENT);
    let mut wrong = info(RF_OBSERVER_KIND_RESIZE);
    wrong.sType = RF_STRUCTURE_TYPE_ACTION;
    assert_eq!(unsafe { rfCreateObserver(ctx, &wrong, &mut h) }, RF_ERROR_INVALID_ARGUMENT);
    unsafe { rfDestroyContext(ctx) };
}

#[test]
fn markup_observers_send_actions_from_c() {
    let ctx = context();
    load(ctx, r#"<box style="align-items: flex-start"><box id="panel" style="width: 120; height: 30" on-resize="panel.resized" on-intersect="panel.seen"/></box>"#);
    assert_eq!(unsafe { rfUpdate(ctx, 300.0, 200.0) }, RF_SUCCESS);
    let panel = node(ctx, "panel");
    let got = actions(ctx);
    assert!(got.contains(&(RF_ACTION_RESIZE, "panel.resized".to_string(), panel, 120.0, 30.0)), "{got:?}");
    assert!(got.contains(&(RF_ACTION_INTERSECT, "panel.seen".to_string(), panel, 1.0, 0.0)), "{got:?}");
    unsafe { rfDestroyContext(ctx) };
}
