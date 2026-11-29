//! [`TimeAxis`]: which part of a time range a view shows, and the math of
//! zooming and panning it. It knows nothing about the UI: positions are
//! plain numbers (frames, seconds, any unit) and pixels. Charts, the
//! profiler's flame graph and the modeler's timeline use it.
//!
//! ```
//! use rf_charts::TimeAxis;
//! let mut axis = TimeAxis::new(0.0, 1000.0, 10.0);
//! // zoom in two times around the pixel 250 of a 1000 px wide view
//! axis.zoom_at(250.0, 1000.0, 0.5);
//! assert_eq!(axis.view(), (125.0, 625.0));
//! assert_eq!(axis.position_at(250.0, 1000.0), 250.0); // it stayed in place
//! axis.pan(1000.0); // never past the end
//! assert_eq!(axis.view(), (500.0, 1000.0));
//! ```

/// A view into a range of time: the whole range, the part in view, and
/// the smallest part the view may show.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeAxis {
    first: f64,
    last: f64,
    start: f64,
    end: f64,
    min_span: f64,
}

impl TimeAxis {
    /// A view that shows the whole range `first..last`. `min_span` is the
    /// least the view can show (the deepest zoom).
    pub fn new(first: f64, last: f64, min_span: f64) -> TimeAxis {
        let last = if last > first { last } else { first + 1.0 };
        TimeAxis { first, last, start: first, end: last, min_span: min_span.max(f64::MIN_POSITIVE) }
    }

    /// The whole range.
    pub fn range(&self) -> (f64, f64) {
        (self.first, self.last)
    }

    /// The part in view.
    pub fn view(&self) -> (f64, f64) {
        (self.start, self.end)
    }

    /// The length of the whole range.
    pub fn total(&self) -> f64 {
        self.last - self.first
    }

    /// The length of the part in view.
    pub fn span(&self) -> f64 {
        self.end - self.start
    }

    /// The least the view can show: `min_span`, or the whole range if that is shorter.
    pub fn least_span(&self) -> f64 {
        self.min_span.min(self.total())
    }

    /// Change the whole range. The view keeps its place as far as it fits.
    pub fn set_range(&mut self, first: f64, last: f64) {
        self.first = first;
        self.last = if last > first { last } else { first + 1.0 };
        self.set_view(self.start, self.end);
    }

    /// Show `start..end`: not less than the least span, not more than the
    /// range, and inside the range (the span wins over the place).
    /// Returns true if the view changed.
    pub fn set_view(&mut self, start: f64, end: f64) -> bool {
        // max and min, not clamp: `last - span` can be one rounding step
        // below `first` (a view of the whole range), and clamp panics then
        let span = (end - start).max(self.least_span()).min(self.total());
        let start = start.min(self.last - span).max(self.first);
        let old = self.view();
        (self.start, self.end) = (start, start + span);
        old != self.view()
    }

    /// Zoom by `factor` (below 1 zooms in); `anchor` (a position) keeps
    /// its place in the view.
    pub fn zoom_by(&mut self, factor: f64, anchor: f64) -> bool {
        let span = (self.span() * factor).max(self.least_span()).min(self.total());
        let anchor = anchor.max(self.start).min(self.end);
        let start = anchor - (anchor - self.start) * span / self.span();
        self.set_view(start, start + span)
    }

    /// Zoom by `factor` around the pixel `x` of a view `width` pixels wide.
    pub fn zoom_at(&mut self, x: f64, width: f64, factor: f64) -> bool {
        self.zoom_by(factor, self.position_at(x, width))
    }

    /// Move the view by `by` (in time).
    pub fn pan(&mut self, by: f64) -> bool {
        self.set_view(self.start + by, self.end + by)
    }

    /// Move the view by `pixels` of a view `width` pixels wide.
    pub fn pan_pixels(&mut self, pixels: f64, width: f64) -> bool {
        self.pan(pixels / self.pixels_per_unit(width))
    }

    /// Put `position` in the middle of the view.
    pub fn center_on(&mut self, position: f64) -> bool {
        let half = self.span() / 2.0;
        self.set_view(position - half, position + half)
    }

    /// Move the view, without zooming, so that `position` is in it.
    pub fn reveal(&mut self, position: f64) -> bool {
        if position < self.start {
            self.pan(position - self.start)
        } else if position > self.end {
            self.pan(position - self.end)
        } else {
            false
        }
    }

    /// Pixels per unit of time in a view `width` pixels wide.
    pub fn pixels_per_unit(&self, width: f64) -> f64 {
        width.max(1.0) / self.span()
    }

    /// The position at pixel `x` of a view `width` pixels wide.
    pub fn position_at(&self, x: f64, width: f64) -> f64 {
        self.start + x / width.max(1.0) * self.span()
    }

    /// The pixel of `position` in a view `width` pixels wide.
    pub fn pixel_of(&self, position: f64, width: f64) -> f64 {
        (position - self.start) / self.span() * width
    }

    /// Where `position` is in the whole range: 0 at its start, 1 at its end.
    pub fn fraction(&self, position: f64) -> f64 {
        (position - self.first) / self.total()
    }

    /// The view inside the range, for a scrollbar thumb: (start, length),
    /// both as parts of the range (0..1).
    pub fn thumb(&self) -> (f64, f64) {
        (self.fraction(self.start), self.span() / self.total())
    }

    /// A box that stands for the whole range, placed so that the view
    /// shows the right part of it: (left, width) as multiples of the
    /// view's width. Content placed in the box by [`TimeAxis::fraction`]
    /// then needs no update when the view zooms or pans.
    pub fn content_box(&self) -> (f64, f64) {
        (-(self.start - self.first) / self.span(), self.total() / self.span())
    }

    /// The zoom as a slider value: 0 shows the whole range, 1 the least
    /// span. The scale is logarithmic, so each step zooms by the same factor.
    pub fn zoom_level(&self) -> f64 {
        let deepest = (self.least_span() / self.total()).ln();
        if deepest == 0.0 { 0.0 } else { ((self.span() / self.total()).ln() / deepest).clamp(0.0, 1.0) }
    }

    /// Zoom to a slider value (see [`TimeAxis::zoom_level`]) around `anchor`.
    pub fn set_zoom_level(&mut self, level: f64, anchor: f64) -> bool {
        let span = self.total() * (self.least_span() / self.total()).powf(level.clamp(0.0, 1.0));
        self.zoom_by(span / self.span(), anchor)
    }
}

/// A round number near `raw` and not below it: 1, 2 or 5 times a power of
/// ten. Grid lines and axis ticks use it: `nice_step(0.37)` is `0.5`.
pub fn nice_step(raw: f64) -> f64 {
    let power = 10f64.powf(raw.max(1e-300).log10().floor());
    [1.0, 2.0, 5.0, 10.0].into_iter().map(|m| m * power).find(|s| *s >= raw).unwrap_or(10.0 * power)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nice_steps_are_1_2_5_times_a_power_of_ten() {
        assert_eq!(nice_step(0.37), 0.5);
        assert_eq!(nice_step(3.0), 5.0);
        assert_eq!(nice_step(20.0), 20.0);
        assert_eq!(nice_step(7000.0), 10000.0);
    }

    #[test]
    fn zoom_keeps_the_anchor_and_stays_in_range() {
        let mut a = TimeAxis::new(0.0, 1000.0, 10.0);
        assert!(a.zoom_at(250.0, 1000.0, 0.5));
        assert_eq!(a.view(), (125.0, 625.0));
        assert_eq!(a.pixel_of(250.0, 1000.0), 250.0);
        // not deeper than the least span, not wider than the range
        a.zoom_by(1e-9, 300.0);
        assert!((a.span() - 10.0).abs() < 1e-9);
        assert!((a.zoom_level() - 1.0).abs() < 1e-9);
        a.zoom_by(1e9, 300.0);
        assert_eq!(a.view(), (0.0, 1000.0));
        assert!(!a.zoom_by(2.0, 300.0), "nothing changes at the limit");
    }

    #[test]
    fn pan_reveal_and_center_stop_at_the_ends() {
        let mut a = TimeAxis::new(0.0, 1000.0, 10.0);
        a.set_view(100.0, 300.0);
        a.pan_pixels(50.0, 200.0);
        assert_eq!(a.view(), (150.0, 350.0));
        a.pan(-1000.0);
        assert_eq!(a.view(), (0.0, 200.0));
        assert!(a.reveal(500.0));
        assert_eq!(a.view(), (300.0, 500.0));
        assert!(!a.reveal(400.0));
        a.center_on(990.0);
        assert_eq!(a.view(), (800.0, 1000.0));
    }

    #[test]
    fn thumb_content_box_and_zoom_level() {
        let mut a = TimeAxis::new(-100.0, 900.0, 10.0);
        a.set_view(150.0, 400.0);
        assert_eq!(a.thumb(), (0.25, 0.25));
        // the box is four views wide and starts one view to the left
        assert_eq!(a.content_box(), (-1.0, 4.0));
        // the slider goes there and back
        let level = a.zoom_level();
        a.set_view(-100.0, 900.0);
        a.set_zoom_level(level, 0.0);
        assert!((a.span() - 250.0).abs() < 1e-6);
        // a new range keeps the view where it fits
        a.set_range(0.0, 200.0);
        assert_eq!(a.span(), 200.0);
    }
}
