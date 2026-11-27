//! The parts of the pointer lock (`Window::set_pointer_lock`) that need no
//! OS calls: how each system's raw mouse data becomes the `dx`, `dy` of
//! `Event::PointerDelta`. The tests run on every OS.

// Each backend uses its own part; the tests use all of them.
#![allow(dead_code)]

/// `RAWMOUSE::usFlags` bit: the packet holds a position, not a move.
pub const MOUSE_MOVE_ABSOLUTE: u16 = 1;
/// `RAWMOUSE::usFlags` bit: the position is on the whole desktop (all
/// monitors), not on the primary monitor.
pub const MOUSE_VIRTUAL_DESKTOP: u16 = 2;
/// Positions of absolute packets go from 0 to this, whatever the screen
/// size is.
const ABSOLUTE_RANGE: f32 = 65535.0;

/// Windows raw input: turns the mouse packets of `WM_INPUT` into moves.
/// Most mice send moves. Tablets, touch screens and remote desktops send
/// positions; their differences are the moves.
#[derive(Clone, Copy, Debug, Default)]
pub struct RawMouse {
    /// The last position packet.
    last: Option<(i32, i32)>,
}

impl RawMouse {
    /// The move of one packet. `flags`, `x`, `y` are `usFlags`, `lLastX`
    /// and `lLastY` of the `RAWMOUSE`. `screen` is the size in device
    /// pixels of what positions span: the primary monitor, or the whole
    /// desktop for `MOUSE_VIRTUAL_DESKTOP`. `None`: nothing moved (a
    /// button packet, or the first position).
    pub fn delta(&mut self, flags: u16, x: i32, y: i32, screen: (i32, i32)) -> Option<(f32, f32)> {
        let (dx, dy) = if flags & MOUSE_MOVE_ABSOLUTE != 0 {
            let (lx, ly) = self.last.replace((x, y))?;
            ((x - lx) as f32 * screen.0 as f32 / ABSOLUTE_RANGE, (y - ly) as f32 * screen.1 as f32 / ABSOLUTE_RANGE)
        } else {
            (x as f32, y as f32)
        };
        (dx != 0.0 || dy != 0.0).then_some((dx, dy))
    }
}

/// X11, XInput2: the x and y move of an `XI_RawMotion` event. `mask` has
/// one bit per axis of the device (bit 0 is x, bit 1 is y, more are
/// wheels); `values` holds one number for every set bit, in order.
/// `None`: neither x nor y moved (a wheel event).
pub fn xi_raw_delta(mask: &[u8], values: &[f64]) -> Option<(f32, f32)> {
    let mut values = values.iter();
    let mut delta = [0.0f32; 2];
    for axis in 0..mask.len() * 8 {
        if mask[axis / 8] & (1 << (axis % 8)) == 0 {
            continue;
        }
        let value = *values.next()?;
        match delta.get_mut(axis) {
            Some(d) => *d = value as f32,
            None => break,
        }
    }
    (delta != [0.0, 0.0]).then_some((delta[0], delta[1]))
}

/// X11 without XInput2: moves from the positions of the normal motion
/// events. The pointer is put back to a home point after it moved, so it
/// never reaches the screen edge. Putting it back makes a motion event
/// too; that one is no move of the hand.
#[derive(Clone, Copy, Debug)]
pub struct WarpDelta {
    last: (i32, i32),
    home: (i32, i32),
}

impl WarpDelta {
    /// The pointer is at `start` now and will be put back to `home`.
    pub fn new(start: (i32, i32), home: (i32, i32)) -> WarpDelta {
        WarpDelta { last: start, home }
    }

    pub fn home(&self) -> (i32, i32) {
        self.home
    }

    /// The home point moved (the window has another size).
    pub fn set_home(&mut self, home: (i32, i32)) {
        self.home = home;
    }

    /// A motion event at (x, y): how far the hand moved. `None` for the
    /// event of the pointer being put back, and when nothing moved.
    pub fn motion(&mut self, x: i32, y: i32) -> Option<(i32, i32)> {
        let (lx, ly) = std::mem::replace(&mut self.last, (x, y));
        ((x, y) != self.home && (x, y) != (lx, ly)).then_some((x - lx, y - ly))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_packets_pass_as_they_are() {
        let mut m = RawMouse::default();
        assert_eq!(m.delta(0, 3, -2, (1920, 1080)), Some((3.0, -2.0)));
        assert_eq!(m.delta(0, -40, 0, (1920, 1080)), Some((-40.0, 0.0)));
        // a button packet moves nothing
        assert_eq!(m.delta(0, 0, 0, (1920, 1080)), None);
    }

    #[test]
    fn absolute_packets_become_differences() {
        let mut m = RawMouse::default();
        let abs = MOUSE_MOVE_ABSOLUTE | MOUSE_VIRTUAL_DESKTOP;
        // the first position has nothing to differ from
        assert_eq!(m.delta(abs, 32768, 32768, (65535, 65535)), None);
        assert_eq!(m.delta(abs, 32778, 32760, (65535, 65535)), Some((10.0, -8.0)));
        // the same place again: no move
        assert_eq!(m.delta(abs, 32778, 32760, (65535, 65535)), None);
        // scaled to the pixels of the screen
        let (dx, dy) = m.delta(MOUSE_MOVE_ABSOLUTE, 32778 + 6553, 32760, (1920, 1080)).unwrap();
        assert!((dx - 191.99).abs() < 0.01 && dy == 0.0, "{dx} {dy}");
        // moves of a normal mouse in between do not disturb the positions
        assert_eq!(m.delta(0, 5, 5, (1920, 1080)), Some((5.0, 5.0)));
        assert_eq!(m.delta(MOUSE_MOVE_ABSOLUTE, 32778 + 6553, 32760, (1920, 1080)), None);
    }

    #[test]
    fn xi_raw_values_follow_the_mask() {
        // x and y
        assert_eq!(xi_raw_delta(&[0b11], &[1.5, -2.0]), Some((1.5, -2.0)));
        // y only: its value is the first one
        assert_eq!(xi_raw_delta(&[0b10], &[4.0]), Some((0.0, 4.0)));
        // x and a wheel axis
        assert_eq!(xi_raw_delta(&[0b101, 0], &[-3.0, 15.0]), Some((-3.0, 0.0)));
        // wheels only (axis 2 and 3), or nothing
        assert_eq!(xi_raw_delta(&[0b1100], &[15.0, 15.0]), None);
        assert_eq!(xi_raw_delta(&[0], &[]), None);
        assert_eq!(xi_raw_delta(&[], &[]), None);
        // fewer values than bits: nothing is made up
        assert_eq!(xi_raw_delta(&[0b11], &[1.0]), None);
    }

    #[test]
    fn warp_deltas_skip_the_way_home() {
        let home = (400, 300);
        let mut w = WarpDelta::new((10, 20), home);
        // the lock put the pointer home: no move
        assert_eq!(w.motion(400, 300), None);
        assert_eq!(w.motion(405, 298), Some((5, -2)));
        // more events from before the pointer was put back
        assert_eq!(w.motion(409, 298), Some((4, 0)));
        assert_eq!(w.motion(409, 298), None);
        // back home, then on from there
        assert_eq!(w.motion(400, 300), None);
        assert_eq!(w.motion(399, 300), Some((-1, 0)));
        // a resized window has another home
        w.set_home((200, 150));
        assert_eq!(w.home(), (200, 150));
        assert_eq!(w.motion(200, 150), None);
        assert_eq!(w.motion(203, 150), Some((3, 0)));
    }
}
