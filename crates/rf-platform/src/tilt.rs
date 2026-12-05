//! The device's tilt from its attitude (`Platform::device_tilt`), shared
//! by the backends with a motion sensor (iOS, Android, the web).
//!
//! A sensor gives the device's attitude: the turn from the device's own
//! frame (x to the right of the screen in the device's natural
//! orientation, y up, z out of the screen) to a fixed frame of the world.
//! The tilt is the turn since the attitude the sensor gave first
//! ([`TiltSource`] keeps it), seen as where the screen's normal (its z
//! axis) went: [`tilt`]. Only the normal counts, so a turn in the
//! screen's own plane is no tilt.

#![cfg_attr(not(any(target_os = "ios", target_os = "android", target_arch = "wasm32")), allow(dead_code))]

/// A rotation as a unit quaternion (x, y, z, w).
pub(crate) type Quat = [f64; 4];

/// The device's attitude from a web `deviceorientation` event: `alpha`,
/// `beta` and `gamma` in degrees, the turns around z, then x, then y
/// (DeviceOrientation Event spec: `R = Rz(alpha) Rx(beta) Ry(gamma)`).
#[cfg(any(target_arch = "wasm32", test))] // the web backend and the tests use it
pub(crate) fn quat_from_web(alpha: f64, beta: f64, gamma: f64) -> Quat {
    let half = |deg: f64| (deg.to_radians() / 2.0).sin_cos();
    let (sz, cz) = half(alpha);
    let (sx, cx) = half(beta);
    let (sy, cy) = half(gamma);
    // qz * qx * qy
    let qzx = mul([0.0, 0.0, sz, cz], [sx, 0.0, 0.0, cx]);
    mul(qzx, [0.0, sy, 0.0, cy])
}

/// The product `a * b` (first `b`, then `a`).
#[cfg(any(target_arch = "wasm32", test))] // the web backend and the tests use it
fn mul(a: Quat, b: Quat) -> Quat {
    let [ax, ay, az, aw] = a;
    let [bx, by, bz, bw] = b;
    [
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    ]
}

/// `v` turned by `q`.
fn rotate(q: Quat, v: [f64; 3]) -> [f64; 3] {
    let [x, y, z, w] = q;
    // v + 2w (q x v) + 2 q x (q x v)
    let c = [y * v[2] - z * v[1], z * v[0] - x * v[2], x * v[1] - y * v[0]];
    let cc = [y * c[2] - z * c[1], z * c[0] - x * c[2], x * c[1] - y * c[0]];
    std::array::from_fn(|i| v[i] + 2.0 * (w * c[i] + cc[i]))
}

/// The tilt in degrees (x, y; each -90..90) of the device at attitude
/// `now` against the attitude `start`. `screen_turn`: how many degrees
/// the device is turned counterclockwise from its natural orientation, as
/// the UI follows it (0, 90, 180 or 270; the web's
/// `screen.orientation.angle`): the axes are the screen's as the UI is
/// shown. Right-hand rule: x grows when the top edge comes toward the
/// user, y when the right edge goes away.
pub(crate) fn tilt(start: Quat, now: Quat, screen_turn: f64) -> [f32; 2] {
    let len = |q: Quat| (q.iter().map(|v| v * v).sum::<f64>()).sqrt();
    if !(len(start) > 1e-9 && len(now) > 1e-9) {
        return [0.0; 2];
    }
    let unit = |q: Quat| q.map(|v| v / len(q));
    let (start, now) = (unit(start), unit(now));
    // the screen's normal now, in the device's frame at the start
    let inverse = [-start[0], -start[1], -start[2], start[3]];
    let n = rotate(inverse, rotate(now, [0.0, 0.0, 1.0]));
    // to the axes of the screen as the UI is shown
    let (s, c) = screen_turn.to_radians().sin_cos();
    let (x, y) = (n[0] * c - n[1] * s, n[0] * s + n[1] * c);
    let z = n[2];
    // the angle of the normal toward the axis; past 90 degrees (the
    // screen turned away from where it faced) it stays at 90 on the side
    // the device turned most
    let angle = |toward: f64, other: f64| {
        let deg = toward.atan2(other.hypot(z)).to_degrees();
        let deg = if z < 0.0 && toward.abs() > other.abs() { (180.0 - deg.abs()).copysign(deg) } else { deg };
        if deg.is_finite() { deg.clamp(-90.0, 90.0) as f32 } else { 0.0 }
    };
    [angle(-y, x), angle(x, y)]
}

/// A sensor's readings as tilts: the first attitude is the start pose.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct TiltSource {
    start: Option<Quat>,
    /// The last tilt (`None` before the first reading).
    pub last: Option<[f32; 2]>,
}

impl TiltSource {
    /// A new reading. True when the tilt changed (a new value to show).
    pub fn reading(&mut self, attitude: Quat, screen_turn: f64) -> bool {
        let start = *self.start.get_or_insert(attitude);
        let t = tilt(start, attitude, screen_turn);
        let changed = self.last.is_none_or(|l| (l[0] - t[0]).abs() >= 0.05 || (l[1] - t[1]).abs() >= 0.05);
        if changed {
            self.last = Some(t);
        }
        changed
    }

    /// The sensor stopped: the next reading is a new start pose.
    #[cfg(any(target_arch = "wasm32", test))] // the web backend and the tests use it
    pub fn stop(&mut self) {
        *self = TiltSource::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn about(axis: [f64; 3], deg: f64) -> Quat {
        let (s, c) = (deg.to_radians() / 2.0).sin_cos();
        [axis[0] * s, axis[1] * s, axis[2] * s, c]
    }

    fn near(a: [f32; 2], b: [f32; 2]) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    #[test]
    fn the_tilt_is_the_turn_of_the_screen_normal_since_the_start() {
        let flat = [0.0, 0.0, 0.0, 1.0];
        // the top edge comes toward the user: x grows
        assert!(near(tilt(flat, about([1.0, 0.0, 0.0], 30.0), 0.0), [30.0, 0.0]));
        // the right edge goes away: y grows
        assert!(near(tilt(flat, about([0.0, 1.0, 0.0], 20.0), 0.0), [0.0, 20.0]));
        // a turn in the screen's plane is no tilt
        assert!(near(tilt(flat, about([0.0, 0.0, 1.0], 70.0), 0.0), [0.0, 0.0]));
        // relative to the start pose, whatever it is (held upright)
        let upright = about([1.0, 0.0, 0.0], 70.0);
        assert!(near(tilt(upright, mul(upright, about([0.0, 1.0, 0.0], -15.0)), 0.0), [0.0, -15.0]));
        // clamped
        assert!(near(tilt(flat, about([1.0, 0.0, 0.0], 120.0), 0.0), [90.0, 0.0]));
        assert!(near(tilt(flat, about([0.0, 1.0, 0.0], -150.0), 0.0), [0.0, -90.0]));
        // both at once
        let both = tilt(flat, mul(about([1.0, 0.0, 0.0], 20.0), about([0.0, 1.0, 0.0], 20.0)), 0.0);
        assert!(both.iter().all(|v| (17.0..=21.0).contains(v)), "{both:?}");
        // landscape: the device turned 90 degrees counterclockwise; the
        // screen's x axis is the device's -y axis
        assert!(near(tilt(flat, about([0.0, -1.0, 0.0], 25.0), 90.0), [25.0, 0.0]));
        assert!(near(tilt(flat, about([1.0, 0.0, 0.0], 25.0), 90.0), [0.0, 25.0]));
    }

    #[test]
    fn web_angles_make_the_same_turns() {
        let flat = quat_from_web(0.0, 0.0, 0.0);
        // beta: the top edge up (toward the user); gamma: the right edge down
        assert!(near(tilt(flat, quat_from_web(0.0, 40.0, 0.0), 0.0), [40.0, 0.0]));
        assert!(near(tilt(flat, quat_from_web(0.0, 0.0, 30.0), 0.0), [0.0, 30.0]));
        // the compass heading alone is no tilt
        assert!(near(tilt(flat, quat_from_web(120.0, 0.0, 0.0), 0.0), [0.0, 0.0]));
    }

    #[test]
    fn a_source_starts_at_its_first_reading() {
        let mut s = TiltSource::default();
        let pose = about([1.0, 0.0, 0.0], 50.0);
        assert!(s.reading(pose, 0.0));
        assert_eq!(s.last, Some([0.0, 0.0]));
        assert!(!s.reading(pose, 0.0), "the same pose: no new value");
        assert!(s.reading(mul(pose, about([1.0, 0.0, 0.0], 10.0)), 0.0));
        assert!(near(s.last.unwrap(), [10.0, 0.0]));
        s.stop();
        assert_eq!(s.last, None);
    }
}
