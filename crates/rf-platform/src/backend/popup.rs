//! Where popups go. Shared by the backends that place popups themselves
//! (X11, Windows, macOS); Wayland leaves it to the compositor. No OS code.

// Not every OS has a backend that uses this.
#![cfg_attr(not(any(target_os = "linux", target_os = "windows", target_os = "macos")), allow(dead_code))]

/// Where a popup of `size` goes on a screen of `screen` size, next to the
/// `anchor` rectangle (x, y, width, height; all in the same unit, with
/// the screen's top-left corner as origin): below the anchor's left edge.
/// Flipped above the anchor when there is no room below but more above,
/// and moved left when it would leave the right edge. Never off the
/// top-left corner.
pub fn place_popup(anchor: (i32, i32, i32, i32), size: (i32, i32), screen: (i32, i32)) -> (i32, i32) {
    let (ax, ay, _aw, ah) = anchor;
    let (w, h) = size;
    let below = ay + ah;
    let y = if below + h <= screen.1 || ay - h < 0 && screen.1 - below >= ay { below } else { ay - h };
    let y = y.min(screen.1 - h).max(0);
    let x = ax.min(screen.0 - w).max(0);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups_stay_on_the_screen() {
        let screen = (1000, 800);
        // room below: under the anchor's left edge
        assert_eq!(place_popup((100, 100, 50, 20), (200, 300), screen), (100, 120));
        // no room below: above the anchor
        assert_eq!(place_popup((100, 700, 50, 20), (200, 300), screen), (100, 400));
        // too far right: moved left
        assert_eq!(place_popup((900, 100, 50, 20), (200, 300), screen), (800, 120));
        // taller than the room above and below: the larger side, kept on screen
        assert_eq!(place_popup((0, 300, 10, 10), (100, 700), screen), (0, 100));
        assert_eq!(place_popup((-50, -40, 10, 10), (100, 100), screen), (0, 0));
    }
}
