//! The device's tilt on iOS (`Platform::device_tilt`): Core Motion's
//! device attitude (`CMMotionManager`, `deviceMotion`), which fuses the
//! gyroscope and the accelerometer.
//!
//! The manager runs in pull mode (no block): a run loop timer on the main
//! thread reads `deviceMotion.attitude.quaternion` 30 times a second while
//! the sensor runs. A reading that changes the tilt wakes the app's loop.
//! The tilt is relative to the first attitude after the start
//! (`crate::tilt`), on the axes of the screen as the UI is shown (the
//! window scene's `interfaceOrientation`).
//!
//! Core Motion's attitude needs no entry in the Info.plist and asks the
//! user nothing (`NSMotionUsageDescription` is for the motion activity
//! and pedometer data of `CMMotionActivityManager` and `CMPedometer`).

use std::cell::{Cell, RefCell};
use std::ffi::c_void;

use rf_objc::{Bool, Id, NSInteger, Obj, Pool, class, msg, msg_stret};

use super::ffi::{CFRelease, CFRunLoopGetMain, kCFRunLoopCommonModes};
use crate::tilt::TiltSource;

/// How often the timer reads the attitude, in seconds.
const INTERVAL: f64 = 1.0 / 30.0;

#[link(name = "CoreMotion", kind = "framework")]
unsafe extern "C" {}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFAbsoluteTimeGetCurrent() -> f64;
    fn CFRunLoopTimerCreate(
        allocator: *const c_void,
        fire_date: f64,
        interval: f64,
        flags: usize,
        order: isize,
        callout: unsafe extern "C" fn(timer: *const c_void, info: *mut c_void),
        context: *mut c_void,
    ) -> *const c_void;
    fn CFRunLoopAddTimer(run_loop: *const c_void, timer: *const c_void, mode: *const c_void);
    fn CFRunLoopTimerInvalidate(timer: *const c_void);
}

/// `CMQuaternion`.
#[repr(C)]
#[derive(Clone, Copy)]
struct CMQuaternion {
    x: f64,
    y: f64,
    z: f64,
    w: f64,
}

/// The sensor's state on the main thread.
#[derive(Default)]
struct Motion {
    /// `CMMotionManager` (one per app, as Apple asks), made at the first start.
    manager: RefCell<Option<Obj>>,
    /// The run loop timer while the sensor runs (owned), else null.
    timer: Cell<usize>,
    /// The start pose and the last tilt.
    source: Cell<TiltSource>,
}

thread_local! {
    static MOTION: Motion = Motion::default();
}

/// Start or stop the sensor. False: the device has no device motion.
pub(super) fn set(on: bool) -> bool {
    let _pool = Pool::new();
    MOTION.with(|m| {
        if !on {
            stop(m);
            return true;
        }
        if m.timer.get() != 0 {
            return true;
        }
        // SAFETY: main thread; public Core Motion API (iOS 4).
        unsafe {
            if m.manager.borrow().is_none() {
                *m.manager.borrow_mut() = Obj::owned(rf_objc::new(class!("CMMotionManager")));
            }
            let Some(manager) = m.manager.borrow().as_ref().map(Obj::id) else { return false };
            if !msg![Bool; manager, "isDeviceMotionAvailable"].get() {
                return false;
            }
            msg![(); manager, "setDeviceMotionUpdateInterval:", INTERVAL];
            msg![(); manager, "startDeviceMotionUpdates"];
            let timer = CFRunLoopTimerCreate(std::ptr::null(), CFAbsoluteTimeGetCurrent() + INTERVAL, INTERVAL, 0, 0, fire, std::ptr::null_mut());
            CFRunLoopAddTimer(CFRunLoopGetMain(), timer, kCFRunLoopCommonModes);
            m.timer.set(timer as usize);
        }
        super::trace!("ios: device motion on");
        true
    })
}

fn stop(m: &Motion) {
    let timer = m.timer.replace(0);
    if timer == 0 {
        return;
    }
    // SAFETY: main thread; our timer (owned) and manager.
    unsafe {
        CFRunLoopTimerInvalidate(timer as *const c_void);
        CFRelease(timer as *const c_void);
        if let Some(manager) = m.manager.borrow().as_ref() {
            msg![(); manager.id(), "stopDeviceMotionUpdates"];
        }
    }
    m.source.set(TiltSource::default());
    super::trace!("ios: device motion off");
}

/// The last tilt, while the sensor runs.
pub(super) fn tilt() -> Option<[f32; 2]> {
    MOTION.with(|m| m.source.get().last)
}

pub(super) fn running() -> bool {
    MOTION.with(|m| m.timer.get() != 0)
}

/// How many degrees the device is turned counterclockwise from portrait,
/// as the UI follows it (`UIWindowScene.interfaceOrientation`).
fn screen_turn() -> f64 {
    let scene = super::shared().scene.get();
    if scene.is_null() {
        return 0.0;
    }
    // SAFETY: main thread; the retained scene.
    match unsafe { msg![NSInteger; scene, "interfaceOrientation"] } {
        2 => 180.0, // portrait upside down
        3 => 90.0,  // landscape right: the home side on the right
        4 => 270.0, // landscape left
        _ => 0.0,
    }
}

/// The timer: a new attitude.
unsafe extern "C" fn fire(_timer: *const c_void, _info: *mut c_void) {
    let _pool = Pool::new();
    let changed = MOTION.with(|m| {
        let Some(manager) = m.manager.borrow().as_ref().map(Obj::id) else { return false };
        // SAFETY: main thread; public Core Motion API. `deviceMotion` is
        // nil until the first sample.
        let q = unsafe {
            let motion: Id = msg![Id; manager, "deviceMotion"];
            if motion.is_null() {
                return false;
            }
            let attitude: Id = msg![Id; motion, "attitude"];
            if attitude.is_null() {
                return false;
            }
            msg_stret![CMQuaternion; attitude, "quaternion"]
        };
        let mut source = m.source.get();
        let changed = source.reading([q.x, q.y, q.z, q.w], screen_turn());
        m.source.set(source);
        changed
    });
    if changed {
        use super::WakeImpl;
        super::shared().wake.wake();
    }
}
