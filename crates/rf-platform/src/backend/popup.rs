//! Popup rules shared by the backends: where a popup goes when the
//! backend places it itself (X11, macOS; Wayland leaves it to the
//! compositor), and which popups a press closes. Pure
//! code without OS calls, so it can be tested.

// The web backend has no popups.
#![cfg_attr(any(target_arch = "wasm32", target_os = "ios", target_os = "android"), allow(dead_code))]

use crate::WindowId;

/// A rectangle: x, y, width, height (device pixels, screen coordinates).
pub type Rect = (i32, i32, i32, i32);

/// The monitor a popup at `anchor` belongs on: the one that holds the
/// anchor's center, else the one nearest to it. `None` without monitors.
// Only X11 has to pick the monitor itself.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub fn monitor_for(monitors: &[Rect], anchor: Rect) -> Option<Rect> {
    let (cx, cy) = (anchor.0 + anchor.2 / 2, anchor.1 + anchor.3 / 2);
    // distance from the center to a rectangle (0 inside), squared
    let dist = |&(x, y, w, h): &Rect| {
        let dx = (x - cx).max(cx - (x + w - 1)).max(0) as i64;
        let dy = (y - cy).max(cy - (y + h - 1)).max(0) as i64;
        dx * dx + dy * dy
    };
    monitors.iter().filter(|m| m.2 > 0 && m.3 > 0).min_by_key(|m| dist(m)).copied()
}

/// Where a popup of `size` goes next to the `anchor` rectangle, inside
/// `area` (the monitor): its top-left corner at the anchor's bottom-left
/// corner. When there is no room below, it flips above the anchor; when
/// there is no room to the right, it flips to end at the anchor's right
/// edge. When neither side has room it takes the larger side and slides
/// to stay inside. A popup larger than the area starts at its top-left.
pub fn place_popup(anchor: Rect, size: (i32, i32), area: Rect) -> (i32, i32) {
    let (ax, ay, aw, ah) = anchor;
    let (w, h) = size;
    let (left, top, right, bottom) = (area.0, area.1, area.0 + area.2, area.1 + area.3);
    // one axis: the start (`a`), the far edge (`b`), the size, the limits
    let axis = |near: i32, far: i32, len: i32, lo: i32, hi: i32, below: bool| {
        let after = if below { far } else { near };
        let before = if below { near - len } else { far - len };
        let p = if after + len <= hi {
            after
        } else if before >= lo {
            before
        } else if hi - far >= near - lo {
            after
        } else {
            before
        };
        p.min(hi - len).max(lo)
    };
    // below: the popup starts under the anchor; to the right: at its left edge
    let y = axis(ay, ay + ah, h, top, bottom, true);
    let x = axis(ax, ax + aw, w, left, right, false);
    (x, y)
}

/// The popups that a press closes. `popups` are the open popups and their
/// parents; `pressed` is the window the press went to. Every popup closes
/// except the pressed one and its parents (a press in a sub-menu keeps
/// the menus it came from open). A press in a normal window closes them
/// all.
pub fn popups_to_close(popups: &[(WindowId, WindowId)], pressed: Option<WindowId>) -> Vec<WindowId> {
    let mut keep = Vec::new();
    let mut cur = pressed;
    // walk up the parent chain; the length bounds a loop in bad input
    for _ in 0..=popups.len() {
        let Some(w) = cur else { break };
        keep.push(w);
        cur = popups.iter().find(|p| p.0 == w).map(|p| p.1);
    }
    popups.iter().map(|p| p.0).filter(|w| !keep.contains(w)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn popups_stay_in_their_monitor() {
        let screen = (0, 0, 1000, 800);
        // room below: under the anchor's left edge
        assert_eq!(place_popup((100, 100, 50, 20), (200, 300), screen), (100, 120));
        // no room below: above the anchor
        assert_eq!(place_popup((100, 700, 50, 20), (200, 300), screen), (100, 400));
        // no room to the right: flipped to end at the anchor's right edge
        assert_eq!(place_popup((900, 100, 50, 20), (200, 300), screen), (750, 120));
        // a context menu at the pointer (an anchor of 1 x 1) in the corner
        assert_eq!(place_popup((990, 790, 1, 1), (200, 300), screen), (791, 490));
        // taller than the room above and below: the larger side, kept inside
        assert_eq!(place_popup((0, 300, 10, 10), (100, 700), screen), (0, 100));
        assert_eq!(place_popup((-50, -40, 10, 10), (100, 100), screen), (0, 0));
        // larger than the monitor: its top-left corner
        assert_eq!(place_popup((10, 10, 10, 10), (2000, 2000), screen), (0, 0));
        // a second monitor right of the first: the popup flips inside it,
        // not inside the whole screen
        let right = (1000, 0, 1920, 1080);
        assert_eq!(place_popup((2850, 1000, 40, 20), (200, 300), right), (2690, 700));
        // a monitor that does not start at 0: never left of its edge
        assert_eq!(place_popup((990, 100, 5, 5), (200, 100), right), (1000, 105));
    }

    #[test]
    fn the_monitor_under_the_anchor_wins() {
        let monitors = [(0, 0, 1000, 800), (1000, 0, 1920, 1080), (0, 800, 1000, 600)];
        assert_eq!(monitor_for(&monitors, (100, 100, 10, 10)), Some(monitors[0]));
        assert_eq!(monitor_for(&monitors, (1500, 900, 10, 10)), Some(monitors[1]));
        assert_eq!(monitor_for(&monitors, (10, 1300, 10, 10)), Some(monitors[2]));
        // in a gap between monitors: the nearest one
        assert_eq!(monitor_for(&monitors, (1500, 1200, 10, 10)), Some(monitors[1]));
        assert_eq!(monitor_for(&[], (0, 0, 1, 1)), None);
        assert_eq!(monitor_for(&[(0, 0, 0, 0)], (0, 0, 1, 1)), None);
    }

    #[test]
    fn a_press_closes_the_popups_it_is_not_in() {
        let (main, tools, menu, sub, other) = (WindowId(1), WindowId(2), WindowId(3), WindowId(4), WindowId(5));
        let popups = [(menu, main), (sub, menu), (other, tools)];
        // in the sub-menu: the menu it came from stays
        assert_eq!(popups_to_close(&popups, Some(sub)), [other]);
        assert_eq!(popups_to_close(&popups, Some(menu)), [sub, other]);
        // in the main window: every popup closes
        assert_eq!(popups_to_close(&popups, Some(main)), [menu, sub, other]);
        assert_eq!(popups_to_close(&popups, None), [menu, sub, other]);
        // a parent loop does not hang
        assert_eq!(popups_to_close(&[(menu, sub), (sub, menu)], Some(sub)), Vec::<WindowId>::new());
    }
}
