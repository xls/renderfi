//! A view that pans and zooms: the math of a widget that shows a large
//! plane through its box (a node graph, a map, a board, a timeline).
//!
//! The widget keeps a [`Viewport`]. Its children live in **plane
//! coordinates** (pixels at zoom 1). Three things use the same view:
//!
//! - what the widget paints: `painter.push_transform(view.transform())`,
//!   then it draws in plane coordinates;
//! - its child nodes: `children.place_with(i, rect, view.child_matrix(rect), 1.0)`
//!   with `rect` in plane coordinates, and `cx.move_child` with the same
//!   matrix when the view changes. That costs no layout: the children are
//!   only drawn in another place;
//! - the pointer: `view.to_plane(x, y)`.
//!
//! At zoom 1 a child is only moved, so it stays on the pixel grid and its
//! text is sharp.

use rf_render::{Matrix3d, Rect, Transform};

/// Where a plane is seen from: `view = plane * zoom + pan`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Where the plane's origin is in the widget's box, in pixels.
    pub pan: (f32, f32),
    /// Pixels per plane unit.
    pub zoom: f32,
}

impl Default for Viewport {
    fn default() -> Viewport {
        Viewport { pan: (0.0, 0.0), zoom: 1.0 }
    }
}

impl Viewport {
    pub fn new(pan_x: f32, pan_y: f32, zoom: f32) -> Viewport {
        Viewport { pan: (pan_x, pan_y), zoom: if zoom.is_finite() && zoom > 0.0 { zoom } else { 1.0 } }
    }

    /// A point of the plane, in the widget's box.
    #[inline]
    pub fn to_view(&self, x: f32, y: f32) -> (f32, f32) {
        (x * self.zoom + self.pan.0, y * self.zoom + self.pan.1)
    }

    /// A point of the widget's box, in the plane.
    #[inline]
    pub fn to_plane(&self, x: f32, y: f32) -> (f32, f32) {
        ((x - self.pan.0) / self.zoom, (y - self.pan.1) / self.zoom)
    }

    /// A rectangle of the plane, in the widget's box.
    pub fn rect_to_view(&self, r: Rect) -> Rect {
        Rect::new(r.x * self.zoom + self.pan.0, r.y * self.zoom + self.pan.1, r.width * self.zoom, r.height * self.zoom)
    }

    /// The part of the plane that a box of `width` x `height` shows.
    pub fn visible(&self, width: f32, height: f32) -> Rect {
        let (x, y) = self.to_plane(0.0, 0.0);
        Rect::new(x, y, width / self.zoom, height / self.zoom)
    }

    /// The view as a 2D transform, for `Painter::push_transform`.
    pub fn transform(&self) -> Transform {
        [self.zoom, 0.0, 0.0, self.zoom, self.pan.0, self.pan.1]
    }

    /// The matrix that draws a child placed at `rect` (plane coordinates)
    /// where the view shows it: for `Children::place_with` and
    /// `WidgetCx::move_child`. (Those turn a child around the middle of
    /// its box; this matrix takes that into account.)
    pub fn child_matrix(&self, rect: Rect) -> Matrix3d {
        let (cx, cy) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        let z = self.zoom;
        // around(c, M) must be the view: M moves by pan + (z - 1) * c
        let (tx, ty) = (self.pan.0 + (z - 1.0) * cx, self.pan.1 + (z - 1.0) * cy);
        [z, 0.0, 0.0, 0.0, 0.0, z, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, tx, ty, 0.0, 1.0]
    }

    /// Zoom by `factor` so that the point (x, y) of the widget's box
    /// stays where it is. The zoom stays between `min` and `max`.
    pub fn zoom_about(&self, x: f32, y: f32, factor: f32, min: f32, max: f32) -> Viewport {
        let zoom = (self.zoom * factor).clamp(min, max);
        let (px, py) = self.to_plane(x, y);
        Viewport { pan: (x - px * zoom, y - py * zoom), zoom }
    }

    /// The view that shows all of `bounds` (plane coordinates) in a box of
    /// `width` x `height`, with `padding` pixels of room, in the middle.
    /// The zoom stays between `min` and `max`.
    pub fn fit(bounds: Rect, width: f32, height: f32, padding: f32, min: f32, max: f32) -> Viewport {
        let (w, h) = ((width - 2.0 * padding).max(1.0), (height - 2.0 * padding).max(1.0));
        let zoom = (w / bounds.width.max(1.0)).min(h / bounds.height.max(1.0)).clamp(min, max);
        let pan = (width / 2.0 - (bounds.x + bounds.width / 2.0) * zoom, height / 2.0 - (bounds.y + bounds.height / 2.0) * zoom);
        Viewport { pan, zoom }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_go_there_and_back() {
        let v = Viewport::new(30.0, -10.0, 2.0);
        assert_eq!(v.to_view(5.0, 5.0), (40.0, 0.0));
        assert_eq!(v.to_plane(40.0, 0.0), (5.0, 5.0));
        assert_eq!(v.visible(200.0, 100.0), Rect::new(-15.0, 5.0, 100.0, 50.0));
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let v = Viewport::new(30.0, -10.0, 1.0);
        let before = v.to_plane(100.0, 50.0);
        let z = v.zoom_about(100.0, 50.0, 1.5, 0.1, 4.0);
        let after = z.to_plane(100.0, 50.0);
        assert!((before.0 - after.0).abs() < 1e-4 && (before.1 - after.1).abs() < 1e-4);
        assert_eq!(v.zoom_about(0.0, 0.0, 100.0, 0.1, 4.0).zoom, 4.0);
    }

    #[test]
    fn the_child_matrix_is_the_view_around_the_box_middle() {
        let v = Viewport::new(30.0, -10.0, 2.0);
        let r = Rect::new(10.0, 20.0, 100.0, 40.0);
        let m = v.child_matrix(r);
        // the engine applies the matrix around the middle of the box
        let (cx, cy) = (60.0, 40.0);
        let map = |x: f32, y: f32| (cx + (x - cx) * m[0] + m[12], cy + (y - cy) * m[5] + m[13]);
        assert_eq!(map(10.0, 20.0), v.to_view(10.0, 20.0));
        assert_eq!(map(110.0, 60.0), v.to_view(110.0, 60.0));
    }

    #[test]
    fn fit_shows_the_bounds_in_the_middle() {
        let v = Viewport::fit(Rect::new(100.0, 100.0, 400.0, 100.0), 220.0, 220.0, 10.0, 0.1, 4.0);
        assert_eq!(v.zoom, 0.5);
        assert_eq!(v.to_view(300.0, 150.0), (110.0, 110.0));
    }
}
