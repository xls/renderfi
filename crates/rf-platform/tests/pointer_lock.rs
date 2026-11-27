//! The pointer lock through the public API, on the headless backend.
//!
//! The guide shows the `fly-camera` region (docs/guide/app-loop.md,
//! "Pointer lock"), so the code there is code that runs here.

use rf_platform::{Event, Modifiers, MouseButton, Platform, Window, WindowDesc, WindowId};

// region: fly-camera
/// A camera that looks around while the right mouse button is held.
#[derive(Default)]
struct FlyCamera {
    yaw: f32,
    pitch: f32,
    /// The pointer is locked and turns the camera.
    looking: bool,
}

impl FlyCamera {
    /// Radians per unit of `PointerDelta`. The unit is the system's (mouse
    /// counts on Linux and Windows, points on macOS): let the user set it.
    const SENSITIVITY: f32 = 0.002;

    /// Takes every event of the window. True when the view changed.
    fn event(&mut self, window: &mut Window, event: &Event) -> bool {
        if event.window() != window.id() {
            return false;
        }
        match *event {
            // Lock at the press, free at the release. False from a press:
            // this system cannot lock, so the camera stays as it is.
            Event::PointerButton { button: MouseButton::Right, pressed, .. } => {
                self.looking = window.set_pointer_lock(pressed);
            }
            // No position and no screen edge: only how far the mouse moved.
            Event::PointerDelta { dx, dy, .. } if self.looking => {
                self.yaw += dx * Self::SENSITIVITY;
                self.pitch = (self.pitch - dy * Self::SENSITIVITY).clamp(-1.5, 1.5);
                return true;
            }
            // The window lost the focus, or the system took the pointer
            // back. The release of the button may never come.
            Event::PointerLockChanged { locked: false, .. } => self.looking = false,
            _ => {}
        }
        false
    }
}
// endregion

fn right_button(window: WindowId, pressed: bool) -> Event {
    Event::PointerButton { window, x: 100.0, y: 80.0, button: MouseButton::Right, pressed, mods: Modifiers::default() }
}

/// Injects `events` and gives what comes out to the camera. Returns how
/// many of them changed the view.
fn run(platform: &mut Platform, window: &mut Window, camera: &mut FlyCamera, events: Vec<Event>) -> usize {
    for e in events {
        platform.inject(e);
    }
    platform.wait_events(None).iter().filter(|e| camera.event(window, e)).count()
}

#[test]
fn fly_camera_turns_while_the_button_is_held() {
    let mut platform = Platform::headless();
    let mut window = platform.create_window(&WindowDesc { width: 400, height: 300, ..WindowDesc::default() }).unwrap();
    let id = window.id();
    let mut camera = FlyCamera::default();
    platform.wait_events(None);
    let delta = |dx, dy| Event::PointerDelta { window: id, dx, dy };

    // nothing held: raw motion does not even arrive
    assert_eq!(run(&mut platform, &mut window, &mut camera, vec![delta(50.0, 0.0)]), 0);
    assert_eq!(camera.yaw, 0.0);

    // held: every move turns the camera, far past any screen edge
    assert_eq!(run(&mut platform, &mut window, &mut camera, vec![right_button(id, true)]), 0);
    let events = vec![delta(100.0, -50.0), delta(5000.0, 0.0), delta(5000.0, 0.0)];
    assert_eq!(run(&mut platform, &mut window, &mut camera, events), 3);
    assert!(window.pointer_locked() && camera.looking);
    assert!((camera.yaw - 10100.0 * FlyCamera::SENSITIVITY).abs() < 1e-3);
    assert!((camera.pitch - 0.1).abs() < 1e-6);

    // released: the pointer is free, the camera rests
    assert_eq!(run(&mut platform, &mut window, &mut camera, vec![right_button(id, false), delta(9.0, 9.0)]), 0);
    assert!(!window.pointer_locked() && !camera.looking);
}

#[test]
fn fly_camera_stops_when_the_window_loses_the_focus() {
    let mut platform = Platform::headless();
    let mut window = platform.create_window(&WindowDesc::default()).unwrap();
    let id = window.id();
    let mut camera = FlyCamera::default();
    platform.wait_events(None);
    assert_eq!(run(&mut platform, &mut window, &mut camera, vec![right_button(id, true)]), 0);
    assert!(camera.looking);
    // Alt+Tab with the button down: the release goes to nobody
    let events = vec![Event::Focused { window: id, focused: false }, Event::PointerDelta { window: id, dx: 30.0, dy: 0.0 }];
    assert_eq!(run(&mut platform, &mut window, &mut camera, events), 0);
    assert!(!camera.looking && !window.pointer_locked());
    assert_eq!(camera.yaw, 0.0);
}
