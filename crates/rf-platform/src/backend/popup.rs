//! Where popups go. Shared by the backends that place popups themselves
//! (X11, macOS); Wayland leaves it to the compositor.

/// Where a popup of `size` goes on a screen of `screen` size, next to the
/// `anchor` rectangle (x, y, width, height; all in the same unit, with
/// the screen's top-left corner as origin): below the anchor's left edge. Flipped above the anchor
/// when there is no room below but more above, and moved left when it
/// would leave the right edge. Never off the top-left corner.
pub fn place_popup(anchor: (i32, i32, i32, i32), size: (i32, i32), screen: (i32, i32)) -> (i32, i32) {
    let (ax, ay, _aw, ah) = anchor;
    let (w, h) = size;
    let below = ay + ah;
    let y = if below + h <= screen.1 || ay - h < 0 && screen.1 - below >= ay { below } else { ay - h };
    let y = y.min(screen.1 - h).max(0);
    let x = ax.min(screen.0 - w).max(0);
    (x, y)
}
