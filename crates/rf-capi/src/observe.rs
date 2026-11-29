//! Observers (rfCreateObserver, rfObserve, rfNextObserverEntry): the
//! resize and intersection observers of renderfi for C. The handle is the
//! Rust `ObserverId`; owner thread only.

use crate::generated::*;
use crate::{err, fail, guard, null_arg, owner_ui, str_arg};
use renderfi::{NodeId, ObserverEntry, ObserverId, ObserverInfo, ObserverKind, Rect, ResizeBox};

fn unknown(observer: RfObserver) -> RfResult {
    fail(RF_ERROR_INVALID_HANDLE, format!("the observer {observer} does not exist (it was destroyed, its owner node went away, or it is from another context)"))
}

fn rect_to_c(r: Rect) -> RfRect {
    RfRect { x: r.x, y: r.y, width: r.width, height: r.height }
}

fn size_to_c((width, height): (f32, f32)) -> RfSize {
    RfSize { width, height }
}

fn entry_to_c(e: &ObserverEntry) -> RfObserverEntry {
    RfObserverEntry {
        sType: RF_STRUCTURE_TYPE_OBSERVER_ENTRY,
        pNext: std::ptr::null(),
        observer: e.observer.0,
        node: e.node.0,
        kind: match e.kind {
            ObserverKind::Resize => RF_OBSERVER_KIND_RESIZE,
            ObserverKind::Intersection => RF_OBSERVER_KIND_INTERSECTION,
        },
        time: e.time,
        contentBox: size_to_c(e.content_box),
        borderBox: size_to_c(e.border_box),
        devicePixelContentBox: size_to_c(e.device_pixel_content_box),
        boundingRect: rect_to_c(e.bounding_rect),
        intersectionRect: rect_to_c(e.intersection_rect),
        rootBounds: rect_to_c(e.root_bounds),
        intersectionRatio: e.ratio,
        isIntersecting: e.is_intersecting as RfBool32,
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfCreateObserver(context: RfContext, pInfo: *const RfObserverInfo, pObserver: *mut RfObserver) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(info) = (unsafe { pInfo.as_ref() }) else { return null_arg("pInfo") };
        let Some(out) = (unsafe { pObserver.as_mut() }) else { return null_arg("pObserver") };
        if info.sType != RF_STRUCTURE_TYPE_OBSERVER_INFO {
            return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateObserver: sType is not RF_STRUCTURE_TYPE_OBSERVER_INFO");
        }
        let kind = match info.kind {
            RF_OBSERVER_KIND_RESIZE => ObserverKind::Resize,
            RF_OBSERVER_KIND_INTERSECTION => ObserverKind::Intersection,
            k => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfCreateObserver: kind {k} is not an RfObserverKind (RF_OBSERVER_KIND_RESIZE or RF_OBSERVER_KIND_INTERSECTION)")),
        };
        let resize_box = match info.resizeBox {
            RF_RESIZE_BOX_CONTENT_BOX => ResizeBox::ContentBox,
            RF_RESIZE_BOX_BORDER_BOX => ResizeBox::BorderBox,
            RF_RESIZE_BOX_DEVICE_PIXEL_CONTENT_BOX => ResizeBox::DevicePixelContentBox,
            b => return fail(RF_ERROR_INVALID_ARGUMENT, format!("rfCreateObserver: box {b} is not an RfResizeBox")),
        };
        let Some(root_margin) = (unsafe { str_arg(info.rootMargin, info.rootMarginLength) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateObserver: rootMargin is not UTF-8 (or NULL with a length)") };
        let Some(scroll_margin) = (unsafe { str_arg(info.scrollMargin, info.scrollMarginLength) }) else { return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateObserver: scrollMargin is not UTF-8 (or NULL with a length)") };
        let thresholds: &[f32] = match (info.pThresholds.is_null(), info.thresholdCount) {
            (_, 0) => &[],
            (true, _) => return fail(RF_ERROR_INVALID_ARGUMENT, "rfCreateObserver: pThresholds is NULL but thresholdCount is not 0"),
            (false, n) => unsafe { std::slice::from_raw_parts(info.pThresholds, n as usize) },
        };
        let node = |n: RfNode| (n != 0).then_some(NodeId(n));
        let made = ui.create_observer(&ObserverInfo { kind, resize_box, root: node(info.root), root_margin, scroll_margin, thresholds, owner: node(info.owner) });
        match made {
            Ok(id) => {
                *out = id.0;
                RF_SUCCESS
            }
            Err(e) => err(&e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfObserve(context: RfContext, observer: RfObserver, node: RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if !ui.observer_exists(ObserverId(observer)) {
            return unknown(observer);
        }
        match ui.observe(ObserverId(observer), NodeId(node)) {
            Ok(()) => RF_SUCCESS,
            Err(e) => err(&e),
        }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfUnobserve(context: RfContext, observer: RfObserver, node: RfNode) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if !ui.observer_exists(ObserverId(observer)) {
            return unknown(observer);
        }
        if ui.unobserve(ObserverId(observer), NodeId(node)) { RF_SUCCESS } else { RF_EMPTY }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDisconnectObserver(context: RfContext, observer: RfObserver) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.observer_exists(ObserverId(observer)) && ui.disconnect_observer(ObserverId(observer)) { RF_SUCCESS } else { unknown(observer) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfDestroyObserver(context: RfContext, observer: RfObserver) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        if ui.destroy_observer(ObserverId(observer)) { RF_SUCCESS } else { unknown(observer) }
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn rfNextObserverEntry(context: RfContext, pEntry: *mut RfObserverEntry) -> RfResult {
    guard(|| {
        let (_, ui) = match unsafe { owner_ui(context) } {
            Ok(v) => v,
            Err(r) => return r,
        };
        let Some(out) = (unsafe { pEntry.as_mut() }) else { return null_arg("pEntry") };
        match ui.next_observer_entry() {
            Some(e) => {
                *out = entry_to_c(&e);
                RF_SUCCESS
            }
            None => RF_EMPTY,
        }
    })
}
