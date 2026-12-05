//! The device's tilt on Android (`Platform::device_tilt`): the game
//! rotation vector sensor (`TYPE_GAME_ROTATION_VECTOR`: the gyroscope and
//! the accelerometer, no compass), read with the NDK's sensor API on the
//! app thread's looper.
//!
//! The sensor's event queue sits on the looper that `wait_events` polls,
//! with an ident of its own and no callback: `wait_events` reads the
//! events after each poll ([`Sensor::read`]), and a reading that changes
//! the tilt ends the wait. The sensor sends about 30 readings a second.
//! The tilt is relative to the first reading after the start
//! (`crate::tilt`), on the axes of the screen as the UI is shown (the
//! display's rotation, read from Java at the start and when the
//! configuration changes). The sensor needs no permission.

use std::cell::Cell;

use super::ffi::*;
use crate::tilt::TiltSource;

/// The ident of the sensor's event queue in our looper.
const IDENT_SENSOR: i32 = 2;
/// `ASENSOR_TYPE_GAME_ROTATION_VECTOR`.
const TYPE_GAME_ROTATION_VECTOR: i32 = 15;
/// Microseconds between two readings: 30 a second.
const PERIOD_US: i32 = 33_333;

/// The sensor's state on the app thread.
pub(super) struct Sensor {
    /// `ASensorEventQueue` while the sensor runs, else 0.
    queue: Cell<usize>,
    /// The display's rotation in degrees (0, 90, 180, 270).
    turn: Cell<f64>,
    source: Cell<TiltSource>,
}

impl Sensor {
    pub fn new() -> Sensor {
        Sensor { queue: Cell::new(0), turn: Cell::new(0.0), source: Cell::new(TiltSource::default()) }
    }

    /// The manager and the sensor; `None` when the device has no such sensor.
    fn sensor() -> Option<(*mut ASensorManager, *const ASensor)> {
        // SAFETY: plain NDK calls (API 9 and later).
        unsafe {
            let manager = ASensorManager_getInstance();
            if manager.is_null() {
                return None;
            }
            let sensor = ASensorManager_getDefaultSensor(manager, TYPE_GAME_ROTATION_VECTOR);
            (!sensor.is_null()).then_some((manager, sensor))
        }
    }

    /// Start or stop the sensor on `looper` (the app thread's). False:
    /// the device has no such sensor.
    pub fn set(&self, looper: *mut ALooper, on: bool) -> bool {
        let Some((manager, sensor)) = Sensor::sensor() else { return false };
        let queue = self.queue.get();
        match (on, queue != 0) {
            (true, false) => {
                self.read_turn();
                // SAFETY: our thread's looper; the queue is ours until destroyed.
                unsafe {
                    let q = ASensorManager_createEventQueue(manager, looper, IDENT_SENSOR, None, std::ptr::null_mut());
                    if q.is_null() {
                        return false;
                    }
                    ASensorEventQueue_enableSensor(q, sensor);
                    ASensorEventQueue_setEventRate(q, sensor, PERIOD_US);
                    self.queue.set(q as usize);
                }
                super::trace!("android: game rotation vector on");
            }
            (false, true) => {
                // SAFETY: the queue we made.
                unsafe {
                    ASensorEventQueue_disableSensor(queue as *mut ASensorEventQueue, sensor);
                    ASensorManager_destroyEventQueue(manager, queue as *mut ASensorEventQueue);
                }
                self.queue.set(0);
                self.source.set(TiltSource::default());
                super::trace!("android: game rotation vector off");
            }
            _ => {}
        }
        true
    }

    pub fn running(&self) -> bool {
        self.queue.get() != 0
    }

    /// The last tilt, while the sensor runs.
    pub fn tilt(&self) -> Option<[f32; 2]> {
        self.source.get().last
    }

    /// The display turned (a configuration change): read its rotation.
    pub fn configuration_changed(&self) {
        if self.running() {
            self.read_turn();
        }
    }

    /// `Display.getRotation` through RenderfiActivity.displayRotation.
    fn read_turn(&self) {
        let quarter = rf_jni::call("displayRotation", "()I", rf_jni::Ret::Int, &[], |_, v| match v {
            rf_jni::Value::Int(r) => r,
            _ => 0,
        });
        self.turn.set(f64::from(quarter.unwrap_or(0).rem_euclid(4)) * 90.0);
    }

    /// Reads the waiting readings. True when the tilt changed.
    pub fn read(&self) -> bool {
        let queue = self.queue.get();
        if queue == 0 {
            return false;
        }
        let mut events = [ASensorEvent::default(); 8];
        let mut last = None;
        loop {
            // SAFETY: our queue; the array is ours.
            let n = unsafe { ASensorEventQueue_getEvents(queue as *mut ASensorEventQueue, events.as_mut_ptr(), events.len()) };
            if n <= 0 {
                break;
            }
            last = events[..n as usize].iter().rev().find(|e| e.kind == TYPE_GAME_ROTATION_VECTOR).map(|e| e.data).or(last);
        }
        let Some(d) = last else { return false };
        let (x, y, z) = (f64::from(d[0]), f64::from(d[1]), f64::from(d[2]));
        // values[3] is cos(angle / 2) where the sensor gives it
        let w = match f64::from(d[3]) {
            w if (-1.0..=1.0).contains(&w) && w != 0.0 => w,
            _ => (1.0 - x * x - y * y - z * z).max(0.0).sqrt(),
        };
        let mut source = self.source.get();
        let changed = source.reading([x, y, z, w], self.turn.get());
        self.source.set(source);
        changed
    }
}
