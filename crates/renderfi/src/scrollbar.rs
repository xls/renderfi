//! Scroll bars that the pointer can use, the same everywhere: the bars of
//! scroll containers (`overflow: scroll`) and the bars that native widgets
//! (the data grid, the code editor) draw.
//!
//! - **Drag the thumb.** A press on the thumb holds it; the thumb follows
//!   the pointer at the place it was grabbed, and the content moves with
//!   it, without a glide. A scroll container with `scroll-snap-type`
//!   snaps when the button goes up.
//! - **Click the track.** A press beside the thumb scrolls one page
//!   towards the pointer (with a glide, or a jump with reduced motion).
//!   Held, it pages again and again until the thumb reaches the pointer.
//!   Shift+click jumps the thumb to the pointer instead (and the thumb is
//!   then held). [`crate::ScrollConfig::jump_to_click`] makes a plain
//!   click jump (then Shift+click pages), as macOS does when the user
//!   picks "Jump to the spot".
//! - **Hover.** While the pointer is over the bar, the thumb gets thicker
//!   and a faint track shows, as overlay scroll bars do. The thumb has its
//!   own colors under the pointer and while held.
//!
//! A [`Scrollbar`] is the state of one bar: under the pointer or not,
//! held or not. It knows nothing about nodes. Each call gets a
//! [`BarGeom`]: where the bar is and the scroll range. It answers with a
//! [`BarMove`]: the new scroll position, and whether to glide there. A
//! native widget keeps one `Scrollbar` per bar, see
//! [`Scrollbar::follow`] and [`Scrollbar::frame`] for the glides. The
//! look comes from CSS variables: [`ScrollbarStyle::read`].

use crate::native::WidgetCx;
use crate::{NodeId, Rect};

/// A press on the track pages again after this time (seconds) when the
/// button is still down...
pub const REPEAT_DELAY: f64 = 0.35;
/// ...and then every this many seconds.
pub const REPEAT_EVERY: f64 = 0.06;
/// A page keeps a little of the old view in sight (as Page Down does).
const PAGE: f64 = 0.875;
/// The thumb of `scrollbar-width: thin` when the skin sets no
/// `--rf-scrollbar-thin-size` (px).
pub const THIN_SIZE: f32 = 3.0;
/// Space between the thumb and the ends of the track (px).
const END_PAD: f32 = 2.0;
/// A thumb squeezed by a rubber band gets no shorter than this (px).
const SQUEEZED: f32 = 8.0;

/// Which way a bar goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Scrolls up and down; at the right edge (the left one in a
    /// right-to-left box).
    Vertical,
    /// Scrolls left and right; at the bottom edge.
    Horizontal,
}

/// How a scroll bar looks. Colors are 0xAARRGGBB.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollbarStyle {
    /// The thumb at rest.
    pub color: u32,
    /// The thumb under the pointer.
    pub hover_color: u32,
    /// The thumb while it is held (or the track is held).
    pub active_color: u32,
    /// The track while the pointer is over the bar (0: no track).
    pub track_color: u32,
    /// The thickness of the thumb at rest. 0 hides the bar (and it takes
    /// no pointer).
    pub size: f32,
    /// The thickness of the thumb and the track while the pointer is over
    /// the bar or the bar is held.
    pub hover_size: f32,
    /// The corner radius. `None`: half the thickness.
    pub radius: Option<f32>,
    /// Space between the thumb and the edge of the box (px).
    pub gap: f32,
    /// The shortest thumb (px).
    pub min_thumb: f32,
}

impl Default for ScrollbarStyle {
    fn default() -> Self {
        ScrollbarStyle::DEFAULT
    }
}

impl ScrollbarStyle {
    /// The bar of a scroll container when no variable is set.
    pub const DEFAULT: ScrollbarStyle = ScrollbarStyle::from_color_size(0x66FF_FFFF, 5.0, None, 3.0, 24.0);

    /// A style from the rest color and size; the hover and active colors,
    /// the track and the hover size follow from them.
    pub const fn from_color_size(color: u32, size: f32, radius: Option<f32>, gap: f32, min_thumb: f32) -> ScrollbarStyle {
        ScrollbarStyle {
            color,
            hover_color: stronger(color, 3, 2),
            active_color: stronger(color, 2, 1),
            track_color: track_of(color),
            size,
            hover_size: if size > 0.0 { size + 3.0 } else { 0.0 },
            radius,
            gap,
            min_thumb,
        }
    }

    /// The style from CSS variables (`var` looks one up by name, as
    /// `WidgetCx::var` does). Each name is `--rf-<prefix>scrollbar-<what>`:
    /// with `prefix` "" these are the variables of scroll containers,
    /// with "grid-" the data grid's own ones.
    ///
    /// | variable | what |
    /// |---|---|
    /// | `--rf-scrollbar-color` | the thumb |
    /// | `--rf-scrollbar-hover-color` | the thumb under the pointer (default: the color, stronger) |
    /// | `--rf-scrollbar-active-color` | the thumb while held (default: the color, stronger still) |
    /// | `--rf-scrollbar-track-color` | the track under the pointer (default: the color, faint) |
    /// | `--rf-scrollbar-size` | the thickness (0 hides the bar) |
    /// | `--rf-scrollbar-hover-size` | the thickness under the pointer (default: the size + 3) |
    /// | `--rf-scrollbar-radius` | the corner radius (default: half the thickness) |
    ///
    /// What is not set comes from `base` (the colors and the hover size
    /// follow the color and the size when those are set).
    pub fn read<'a>(var: impl Fn(&str) -> Option<&'a str>, prefix: &str, base: ScrollbarStyle) -> ScrollbarStyle {
        let get = |what: &str| var(&format!("--rf-{prefix}scrollbar-{what}"));
        let px = |what: &str| get(what).and_then(parse_px);
        let color = |what: &str| get(what).and_then(|v| rf_core::value::parse_color(v.trim()));
        let (c, size) = (color("color"), px("size"));
        let mut s = match (c, size) {
            (None, None) => base,
            _ => ScrollbarStyle { radius: base.radius, ..ScrollbarStyle::from_color_size(c.unwrap_or(base.color), size.unwrap_or(base.size), base.radius, base.gap, base.min_thumb) },
        };
        if c.is_none() {
            (s.hover_color, s.active_color, s.track_color) = (base.hover_color, base.active_color, base.track_color);
        }
        if let Some(v) = color("hover-color") {
            s.hover_color = v;
        }
        if let Some(v) = color("active-color") {
            s.active_color = v;
        }
        if let Some(v) = color("track-color") {
            s.track_color = v;
        }
        if let Some(v) = px("hover-size") {
            s.hover_size = v;
        }
        if let Some(v) = px("radius") {
            s.radius = Some(v);
        }
        s
    }

    /// The style with the CSS `scrollbar-width` and `scrollbar-color` of a
    /// scroll container on top. `thin`: the skin's thin size
    /// (`--rf-scrollbar-thin-size`), else [`THIN_SIZE`]. The hover and active
    /// colors follow a thumb color of CSS; the track of CSS shows while
    /// the pointer is over the bar, as the skin's track does.
    pub fn with_css(self, width: rf_core::style::BarWidth, colors: Option<(u32, u32)>, thin: Option<f32>) -> ScrollbarStyle {
        use rf_core::style::BarWidth;
        let size = match width {
            BarWidth::Auto => self.size,
            BarWidth::Thin => thin.unwrap_or(THIN_SIZE).min(self.size.max(1.0)),
            BarWidth::None => 0.0,
        };
        let mut s = self;
        if size != self.size {
            s.size = size;
            s.hover_size = if size > 0.0 { (self.hover_size - self.size + size).max(size) } else { 0.0 };
        }
        if let Some((thumb, track)) = colors {
            let c = ScrollbarStyle::from_color_size(thumb, s.size, s.radius, s.gap, s.min_thumb);
            (s.color, s.hover_color, s.active_color, s.track_color) = (c.color, c.hover_color, c.active_color, track);
        }
        s
    }

    /// The thickness of the strip that takes the pointer: the widest thumb
    /// and a gap on both sides. 0 when the bar is hidden.
    pub fn strip(&self) -> f32 {
        if self.size <= 0.0 { 0.0 } else { self.size.max(self.hover_size) + 2.0 * self.gap }
    }
}

/// A length in px ("8", "8px"); not negative.
fn parse_px(v: &str) -> Option<f32> {
    v.trim().trim_end_matches("px").trim().parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.max(0.0))
}

/// `color` more visible: a translucent color gets `num / den` times its
/// alpha; an opaque one moves a little towards black or white.
const fn stronger(color: u32, num: u32, den: u32) -> u32 {
    let a = color >> 24;
    if a < 0xFF {
        let a = a * num / den;
        return (if a > 0xFF { 0xFF } else { a }) << 24 | (color & 0x00FF_FFFF);
    }
    // a light color gets darker, a dark one lighter
    let (r, g, b) = ((color >> 16) & 0xFF, (color >> 8) & 0xFF, color & 0xFF);
    let light = r + g + b > 3 * 0x80;
    0xFF00_0000 | toward(r, light, num, den) << 16 | toward(g, light, num, den) << 8 | toward(b, light, num, den)
}

/// One channel of an opaque color, moved towards black (`light`) or white.
const fn toward(c: u32, light: bool, num: u32, den: u32) -> u32 {
    let k = num + den + 2;
    if light { c - c * (num - den) / k } else { c + (0xFF - c) * (num - den) / k }
}

/// A faint track in the thumb's color.
const fn track_of(color: u32) -> u32 {
    let a = color >> 24;
    let a = if a < 0xFF { a / 4 } else { 0x40 };
    a << 24 | (color & 0x00FF_FFFF)
}

/// Where a bar is and what it scrolls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarGeom {
    pub axis: Axis,
    /// The strip that takes the pointer (its thickness is
    /// [`ScrollbarStyle::strip`]), in the caller's coordinates.
    pub area: Rect,
    /// The thumb sits at the left (or top) side of the strip; else at the
    /// right (or bottom) side, the outer edge of the box.
    pub start_side: bool,
    /// The length of the view along the axis.
    pub view: f64,
    /// The largest scroll position (the content is `view + max` long).
    pub max: f64,
    /// The scroll position now. Past 0 or `max` while a rubber band is
    /// pulled: the thumb is squeezed.
    pub pos: f64,
}

/// What a bar asks the scroll position to do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BarMove {
    /// The new scroll position (in `0..=max`).
    pub to: f64,
    /// Glide there (a page), else jump (a thumb drag).
    pub glide: bool,
}

/// The rectangles to draw for a bar, each with its corner radius and color.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BarPaint {
    /// The track: only while the pointer is over the bar or it is held.
    pub track: Option<(Rect, f32, u32)>,
    /// The thumb (None when the style hides the bar).
    pub thumb: Option<(Rect, f32, u32)>,
}

impl BarPaint {
    /// The rectangles in drawing order (the track, then the thumb).
    pub fn rects(&self) -> impl Iterator<Item = (Rect, f32, u32)> {
        self.track.into_iter().chain(self.thumb)
    }
}

impl BarGeom {
    /// A bar, or None when there is nothing to scroll (or no room for a bar).
    pub fn new(axis: Axis, area: Rect, start_side: bool, view: f64, max: f64, pos: f64) -> Option<BarGeom> {
        let g = BarGeom { axis, area, start_side, view, max, pos };
        (max > 0.5 && g.length() > 2.0 * END_PAD && area.width > 0.0 && area.height > 0.0).then_some(g)
    }

    /// The length of the strip along the axis.
    pub fn length(&self) -> f32 {
        match self.axis {
            Axis::Vertical => self.area.height,
            Axis::Horizontal => self.area.width,
        }
    }

    /// Is (x, y) on the strip?
    pub fn contains(&self, x: f32, y: f32) -> bool {
        let a = self.area;
        x >= a.x && y >= a.y && x < a.x + a.width && y < a.y + a.height
    }

    /// The pointer along the axis, from the start of the strip.
    fn along(&self, x: f32, y: f32) -> f32 {
        match self.axis {
            Axis::Vertical => y - self.area.y,
            Axis::Horizontal => x - self.area.x,
        }
    }

    /// The thumb's length when the position is inside the range.
    fn thumb_len(&self, style: &ScrollbarStyle) -> f32 {
        let l = self.length();
        ((l as f64 * self.view / (self.view + self.max).max(1.0)) as f32).max(style.min_thumb).min(l)
    }

    /// The thumb along the strip: its start (from the start of the strip)
    /// and its length. A rubber band squeezes it.
    pub fn thumb_span(&self, style: &ScrollbarStyle) -> (f32, f32) {
        let l = self.length();
        let over = (-self.pos).max(self.pos - self.max).max(0.0) as f32;
        let len = (self.thumb_len(style) - over).max(SQUEEZED).min(l);
        let frac = (self.pos.clamp(0.0, self.max) / self.max) as f32;
        ((l - len) * frac, len)
    }

    /// The scroll position that puts the thumb's start at `start`.
    fn pos_at(&self, start: f32, style: &ScrollbarStyle) -> f64 {
        let room = (self.length() - self.thumb_len(style)).max(1.0);
        (start as f64 / room as f64).clamp(0.0, 1.0) * self.max
    }

    /// A rectangle `[a, a + len)` along the strip and `thick` across it,
    /// on the thumb's side, `gap` from the edge.
    fn piece(&self, a: f32, len: f32, thick: f32, gap: f32) -> Rect {
        let r = self.area;
        match self.axis {
            Axis::Vertical => Rect::new(if self.start_side { r.x + gap } else { r.x + r.width - gap - thick }, r.y + a, thick, len),
            Axis::Horizontal => Rect::new(r.x + a, if self.start_side { r.y + gap } else { r.y + r.height - gap - thick }, len, thick),
        }
    }
}

/// What a press holds.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Press {
    #[default]
    None,
    /// The thumb, held `grab` px after its start.
    Thumb { grab: f32 },
    /// The track: paging by `dir` (-1 or 1) towards the pointer at `at`
    /// (along the strip). `target` is where the pages so far lead; the
    /// next page is due at `next`.
    Page { dir: f64, at: f32, target: f64, next: f64 },
}

/// A glide of a widget's scroll position (see [`Scrollbar::follow`]).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Glide {
    from: f64,
    to: f64,
    start: f64,
    time: f64,
}

/// The state of one scroll bar: under the pointer or not, held or not.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Scrollbar {
    /// 0: the pointer is not over the bar, 1: over the track, 2: over the thumb.
    hover: u8,
    press: Press,
    glide: Option<Glide>,
}

impl Scrollbar {
    /// The pointer moved to (x, y) (not held). `g`: the bar, None when
    /// there is none. True when the look changed: paint again.
    pub fn hover(&mut self, g: Option<&BarGeom>, style: &ScrollbarStyle, x: f32, y: f32) -> bool {
        let new = match g {
            Some(g) if style.size > 0.0 && g.contains(x, y) => {
                let (s, len) = g.thumb_span(style);
                let a = g.along(x, y);
                if a >= s && a < s + len { 2 } else { 1 }
            }
            _ => 0,
        };
        std::mem::replace(&mut self.hover, new) != new
    }

    /// The pointer left (the widget or the window). True when the look changed.
    pub fn leave(&mut self) -> bool {
        std::mem::take(&mut self.hover) != 0
    }

    /// The pointer is over the bar.
    pub fn is_hovered(&self) -> bool {
        self.hover != 0
    }

    /// A press holds the thumb or the track.
    pub fn is_pressed(&self) -> bool {
        self.press != Press::None
    }

    /// A press holds the thumb.
    pub fn is_dragging(&self) -> bool {
        matches!(self.press, Press::Thumb { .. })
    }

    /// A primary button press at (x, y). None: not on the bar (the press
    /// is for what is under it). Else the bar holds the pointer until
    /// [`Scrollbar::release`]: send it the moves ([`Scrollbar::drag`]), also
    /// outside the bar. `jump`: a press on the track jumps there instead
    /// of paging (Shift, or [`crate::ScrollConfig::jump_to_click`]).
    pub fn press(&mut self, g: &BarGeom, style: &ScrollbarStyle, x: f32, y: f32, jump: bool, now: f64) -> Option<BarMove> {
        if style.size <= 0.0 || !g.contains(x, y) {
            return None;
        }
        self.glide = None;
        self.hover = 2;
        let (start, len) = g.thumb_span(style);
        let a = g.along(x, y);
        let pos = g.pos.clamp(0.0, g.max);
        if a >= start && a < start + len {
            self.press = Press::Thumb { grab: a - start };
            return Some(BarMove { to: pos, glide: false });
        }
        if jump {
            // the thumb's middle goes to the pointer, and the thumb is held there
            let grab = g.thumb_len(style) / 2.0;
            self.press = Press::Thumb { grab };
            return Some(BarMove { to: g.pos_at(a - grab, style), glide: false });
        }
        let dir = if a < start { -1.0 } else { 1.0 };
        let target = (pos + dir * g.view * PAGE).clamp(0.0, g.max);
        self.hover = 1;
        self.press = Press::Page { dir, at: a, target, next: now + REPEAT_DELAY };
        Some(BarMove { to: target, glide: true })
    }

    /// The pointer moved to (x, y) while the bar holds it. Dragging the
    /// thumb: the new position. Holding the track: None (the pages go on
    /// towards the new place, see [`Scrollbar::tick`]).
    pub fn drag(&mut self, g: &BarGeom, style: &ScrollbarStyle, x: f32, y: f32) -> Option<BarMove> {
        match &mut self.press {
            Press::Thumb { grab } => Some(BarMove { to: g.pos_at(g.along(x, y) - *grab, style), glide: false }),
            Press::Page { at, .. } => {
                *at = g.along(x, y);
                None
            }
            Press::None => None,
        }
    }

    /// The button went up (or the press was cancelled). True when it held
    /// the thumb: a snapping scroll container snaps now.
    pub fn release(&mut self) -> bool {
        let was = self.is_dragging();
        self.press = Press::None;
        was
    }

    /// The next page while the track is held, when it is due at `now` and
    /// the thumb has not reached the pointer yet.
    pub fn tick(&mut self, g: &BarGeom, style: &ScrollbarStyle, now: f64) -> Option<BarMove> {
        let Press::Page { dir, at, target, next } = &mut self.press else { return None };
        if now < *next {
            return None;
        }
        // keep looking while the button is down: the pointer may move on
        *next = (*next + REPEAT_EVERY).max(now);
        let (start, len) = BarGeom { pos: *target, ..*g }.thumb_span(style);
        let reached = if *dir > 0.0 { *at < start + len } else { *at >= start };
        let to = (*target + *dir * g.view * PAGE).clamp(0.0, g.max);
        if reached || to == *target {
            return None;
        }
        *target = to;
        Some(BarMove { to, glide: true })
    }

    /// When the next page is due while the track is held (for the app's
    /// next frame).
    pub fn next_tick(&self) -> Option<f64> {
        match self.press {
            Press::Page { next, .. } => Some(next),
            _ => None,
        }
    }

    /// The rectangles to draw: the track (under the pointer) and the thumb.
    pub fn paint(&self, g: &BarGeom, style: &ScrollbarStyle) -> BarPaint {
        if style.size <= 0.0 {
            return BarPaint::default();
        }
        let active = self.hover != 0 || self.is_pressed();
        let thick = if active { style.hover_size.max(style.size) } else { style.size };
        let radius = style.radius.unwrap_or(thick / 2.0).min(thick / 2.0);
        // (a thick thumb grows inwards from the outer edge)
        let gap = style.gap;
        let track = (active && style.track_color >> 24 != 0).then(|| (g.piece(END_PAD, g.length() - 2.0 * END_PAD, thick, gap), radius, style.track_color));
        let (start, len) = g.thumb_span(style);
        let color = if self.is_dragging() {
            style.active_color
        } else if self.hover == 2 {
            style.hover_color
        } else {
            style.color
        };
        let thumb = Some((g.piece(start + END_PAD, (len - 2.0 * END_PAD).max(1.0), thick, gap), radius, color));
        BarPaint { track, thumb }
    }

    // ---- glides, for widgets without scroll physics of their own ---------

    /// Apply `mv` to a widget's scroll position `cur`: the position to
    /// show now. A page glides (unless `reduced_motion`): call
    /// [`Scrollbar::frame`] on each frame while [`Scrollbar::wants_frames`].
    pub fn follow(&mut self, mv: BarMove, cur: f64, now: f64, reduced_motion: bool) -> f64 {
        let d = (mv.to - cur).abs();
        if mv.glide && !reduced_motion && d >= 0.5 {
            self.glide = Some(Glide { from: cur, to: mv.to, start: now, time: crate::scroll::glide_time(d as f32) });
            cur
        } else {
            self.glide = None;
            mv.to
        }
    }

    /// One frame of a widget's bar: the next page of a held track and the
    /// running glide. Some: the widget's new scroll position.
    pub fn frame(&mut self, g: Option<&BarGeom>, style: &ScrollbarStyle, cur: f64, now: f64, reduced_motion: bool) -> Option<f64> {
        let mut out = None;
        if let Some(g) = g
            && let Some(mv) = self.tick(g, style, now)
        {
            out = Some(self.follow(mv, cur, now, reduced_motion));
        }
        if let Some(gl) = self.glide {
            let s = ((now - gl.start) / gl.time).clamp(0.0, 1.0);
            out = Some(gl.from + (gl.to - gl.from) * crate::scroll::ease_out(s));
            if s >= 1.0 {
                self.glide = None;
            }
        }
        out
    }

    /// A page glides or a held track waits for its next page: ask for frames.
    pub fn wants_frames(&self) -> bool {
        self.glide.is_some() || matches!(self.press, Press::Page { .. })
    }

    /// Stop a running glide (the wheel or a key took over).
    pub fn stop(&mut self) {
        self.glide = None;
    }

    // ---- native widgets: the calls above, wired to a WidgetCx ------------

    /// A native widget's primary press at (x, y) (local). None: not on
    /// the bar. Some: the widget's new scroll position; the bar holds the
    /// pointer (send it the moves with [`Scrollbar::widget_drag`] and the
    /// release with [`Scrollbar::release`]). `cur` is the scroll position
    /// now. Shift and the app's [`crate::ScrollConfig`] choose between
    /// paging and jumping; frames are asked for while a page glides.
    #[allow(clippy::too_many_arguments)]
    pub fn widget_press(&mut self, cx: &mut WidgetCx, g: &BarGeom, style: &ScrollbarStyle, x: f32, y: f32, mods: crate::Modifiers, cur: f64) -> Option<f64> {
        let c = cx.scroll_config();
        let mv = self.press(g, style, x, y, c.jump_to_click != mods.shift, cx.time())?;
        let p = self.follow(mv, cur, cx.time(), c.reduced_motion);
        self.ask(cx);
        Some(p)
    }

    /// A native widget's pointer move while the bar holds it: the new
    /// scroll position of a thumb drag.
    pub fn widget_drag(&mut self, cx: &mut WidgetCx, g: &BarGeom, style: &ScrollbarStyle, x: f32, y: f32, cur: f64) -> Option<f64> {
        let mv = self.drag(g, style, x, y)?;
        let p = self.follow(mv, cur, cx.time(), cx.scroll_config().reduced_motion);
        self.ask(cx);
        Some(p)
    }

    /// A native widget's pointer move (not held) or leave (`at` None):
    /// the bar under it is drawn hovered. True when that changed.
    pub fn widget_hover(&mut self, cx: &mut WidgetCx, g: Option<&BarGeom>, style: &ScrollbarStyle, at: Option<(f32, f32)>) -> bool {
        let changed = match at {
            Some((x, y)) => self.hover(g, style, x, y),
            None => self.leave(),
        };
        if changed {
            cx.request_repaint();
        }
        changed
    }

    /// A native widget's `Event::Frame`: the next page of a held track and
    /// the running glide. Some: the widget's new scroll position.
    pub fn widget_frame(&mut self, cx: &mut WidgetCx, g: Option<&BarGeom>, style: &ScrollbarStyle, cur: f64) -> Option<f64> {
        let p = self.frame(g, style, cur, cx.time(), cx.scroll_config().reduced_motion);
        self.ask(cx);
        p
    }

    /// Paint again, and ask for a frame while the bar moves by itself.
    fn ask(&self, cx: &mut WidgetCx) {
        cx.request_repaint();
        if self.wants_frames() {
            cx.request_frame();
        }
    }
}

/// The virtual id (`AccessNode::virtual_id`) of the vertical scroll bar of
/// a scroll container in the accessibility tree.
pub const ACCESS_VERTICAL: u64 = u64::MAX - 1;
/// The virtual id of the horizontal scroll bar of a scroll container.
pub const ACCESS_HORIZONTAL: u64 = u64::MAX - 2;

impl BarGeom {
    /// Describe the bar to screen readers, as a part `id` of a native
    /// widget: role "scrollbar", the scroll position as its value from 0
    /// to the largest one. A screen reader that sets the value sends
    /// [`crate::native::Event::AccessSetValue`].
    pub fn describe(&self, b: &mut crate::native::AccessBuilder, id: u64) {
        b.begin(id, "scrollbar", "", self.area);
        b.range(self.pos.clamp(0.0, self.max), 0.0, self.max, self.view * PAGE);
        b.vertical(self.axis == Axis::Vertical);
        b.end();
    }
}

// ---- the scroll bars of scroll containers (hooks in input.rs) -------------

impl crate::Ui {
    /// The bar `axis` of the scroll container `node`, in the coordinates
    /// of its border box, and its style.
    fn container_bar_geom(&self, node: NodeId, axis: Axis) -> Option<(BarGeom, ScrollbarStyle)> {
        let l = self.frame.layout(node)?;
        let i = (axis == Axis::Horizontal) as usize;
        Some((self.frame.bars(l, self.scroll_offset(node))[i]?, l.bar()))
    }

    /// A window point in the coordinates of the border box of `node`
    /// (the scrolling and the transforms above it undone).
    fn border_point(&self, node: NodeId, x: f32, y: f32) -> (f32, f32) {
        let (lx, ly) = self.frame.point_in(&self.ctx, &self.input.scroll, node, x, y);
        self.frame.layout(node).map_or((lx, ly), |l| (lx + l.content.x - l.rect.x, ly + l.content.y - l.rect.y))
    }

    /// The pointer is at (x, y) over `hit` (not held): the bar under it is
    /// drawn hovered. Only a scroll container can be hit on its bar (the
    /// hit test gives the container there), so other nodes cost nothing.
    pub(crate) fn bar_hover(&mut self, hit: Option<NodeId>, x: f32, y: f32) {
        if self.frame.bar.is_some_and(|b| b.bar.is_pressed()) {
            return;
        }
        let found = hit.filter(|&h| self.frame.layout(h).is_some_and(|l| l.style.layout.overflow == rf_layout::Overflow::Scroll)).and_then(|h| {
            let (lx, ly) = self.border_point(h, x, y);
            let axis = self.frame.bar_at(self.frame.layout(h)?, lx, ly)?;
            Some((h, axis, lx, ly))
        });
        let new = found.and_then(|(node, axis, lx, ly)| {
            let (g, style) = self.container_bar_geom(node, axis)?;
            let mut cb = self.frame.bar.filter(|b| b.node == node && b.axis == axis).unwrap_or(ContainerBar { node, axis, bar: Scrollbar::default() });
            cb.bar.hover(Some(&g), &style, lx, ly);
            Some(cb)
        });
        if new != self.frame.bar {
            self.frame.bar = new;
            self.frame.repaint();
        }
    }

    /// The pointer is over a scroll container's bar or holds one.
    pub(crate) fn bar_active(&self) -> bool {
        self.frame.bar.is_some_and(|b| b.bar.is_hovered() || b.bar.is_pressed())
    }

    /// A primary press at (x, y) over `hit`. True when a scroll bar took
    /// it: it holds the pointer until the release.
    pub(crate) fn bar_press(&mut self, hit: Option<NodeId>, x: f32, y: f32, shift: bool) -> bool {
        self.bar_hover(hit, x, y);
        let Some(mut cb) = self.frame.bar else { return false };
        let Some((g, style)) = self.container_bar_geom(cb.node, cb.axis) else { return false };
        let (lx, ly) = self.border_point(cb.node, x, y);
        let jump = self.input.physics.config.jump_to_click != shift;
        let Some(mv) = cb.bar.press(&g, &style, lx, ly, jump, self.now()) else { return false };
        self.frame.bar = Some(cb);
        self.frame.repaint();
        self.bar_move(cb.node, cb.axis, mv);
        true
    }

    /// The pointer moved to (x, y) while a bar holds it. False: no bar holds it.
    pub(crate) fn bar_drag(&mut self, x: f32, y: f32) -> bool {
        let Some(mut cb) = self.frame.bar.filter(|b| b.bar.is_pressed()) else { return false };
        if let Some((g, style)) = self.container_bar_geom(cb.node, cb.axis) {
            let (lx, ly) = self.border_point(cb.node, x, y);
            let mv = cb.bar.drag(&g, &style, lx, ly);
            self.frame.bar = Some(cb);
            if let Some(mv) = mv {
                self.bar_move(cb.node, cb.axis, mv);
            }
        }
        true
    }

    /// The button went up or the press was cancelled. False: no bar held
    /// the pointer. A snapping container snaps after a thumb drag.
    pub(crate) fn bar_release(&mut self) -> bool {
        let Some(mut cb) = self.frame.bar.filter(|b| b.bar.is_pressed()) else { return false };
        let dragged = cb.bar.release();
        self.frame.bar = Some(cb);
        self.frame.repaint();
        if dragged {
            self.scroll_settle(cb.node);
        }
        // the pointer may be somewhere else now
        if let Some((x, y)) = self.input.pointer {
            let hit = self.hit_test(x, y);
            self.set_hovered(hit);
            self.bar_hover(hit, x, y);
        }
        true
    }

    /// The pointer left the window: no bar is hovered (a held one stays held).
    pub(crate) fn bar_leave(&mut self) {
        if self.frame.bar.is_some_and(|b| !b.bar.is_pressed()) {
            self.frame.bar = None;
            self.frame.repaint();
        }
    }

    /// At the start of each update: the next page of a held track.
    pub(crate) fn bar_tick(&mut self) {
        let Some(mut cb) = self.frame.bar.filter(|b| b.bar.next_tick().is_some()) else { return };
        let Some((g, style)) = self.container_bar_geom(cb.node, cb.axis) else { return };
        let mv = cb.bar.tick(&g, &style, self.now());
        self.frame.bar = Some(cb);
        if let Some(mv) = mv {
            self.bar_move(cb.node, cb.axis, mv);
        }
    }

    /// Seconds until the next page of a held track is due (`next_frame_in`).
    pub(crate) fn bar_wait(&self) -> Option<f64> {
        self.frame.bar.and_then(|b| b.bar.next_tick()).map(|t| (t - self.now()).max(0.0))
    }

    /// Scroll `node` on `axis` as a bar asks: a page glides (the
    /// container's scroll physics), a drag moves the content at once.
    fn bar_move(&mut self, node: NodeId, axis: Axis, mv: BarMove) {
        let v = Some(mv.to as f32);
        let (x, y) = if axis == Axis::Vertical { (None, v) } else { (v, None) };
        if mv.glide {
            self.scroll_to(node, crate::ScrollOptions { x, y, behavior: crate::ScrollBehavior::Smooth });
        } else {
            let cur = self.scroll_offset(node);
            let (mx, my) = self.frame.max_scroll(node);
            self.scroll_hold(node, (x.unwrap_or(cur.0).clamp(0.0, mx), y.unwrap_or(cur.1).clamp(0.0, my)));
        }
    }

    /// The scroll bars of a scroll container for the accessibility tree.
    pub(crate) fn bar_access(&self, node: NodeId) -> Vec<crate::AccessNode> {
        let Some(l) = self.frame.layout(node).filter(|l| l.style.layout.overflow == rf_layout::Overflow::Scroll) else { return Vec::new() };
        let mut out = Vec::new();
        for g in self.frame.bars(l, self.scroll_offset(node)).into_iter().flatten() {
            let a = g.area;
            let bounds = self.frame.rect_to_screen(&self.ctx, &self.input.scroll, node, Rect::new(l.rect.x + a.x, l.rect.y + a.y, a.width, a.height));
            let mut n = crate::AccessNode::new(node, "scrollbar".into(), bounds);
            n.virtual_id = if g.axis == Axis::Vertical { ACCESS_VERTICAL } else { ACCESS_HORIZONTAL };
            n.range = Some(crate::AccessRange { value: g.pos.clamp(0.0, g.max), min: 0.0, max: g.max, step: g.view * PAGE });
            n.vertical = g.axis == Axis::Vertical;
            out.push(n);
        }
        out
    }

    /// A screen reader set the value of a part of `node`: a scroll
    /// container's bar ([`ACCESS_VERTICAL`], [`ACCESS_HORIZONTAL`]) scrolls
    /// there; a native widget's part gets
    /// [`crate::native::Event::AccessSetValue`]. False when nothing took it.
    pub fn access_set_value(&mut self, node: NodeId, virtual_id: u64, value: f64) -> bool {
        let axis = match virtual_id {
            ACCESS_VERTICAL => Axis::Vertical,
            ACCESS_HORIZONTAL => Axis::Horizontal,
            _ => return self.native_set_value(node, virtual_id, value),
        };
        if self.container_bar_geom(node, axis).is_none() {
            return false;
        }
        self.bar_move(node, axis, BarMove { to: value, glide: false });
        true
    }
}

/// The scroll bar of a scroll container that the pointer is over or holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ContainerBar {
    pub node: NodeId,
    pub axis: Axis,
    pub bar: Scrollbar,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar() -> BarGeom {
        // a 100 px tall view over 400 px of content: the thumb is 25 px
        BarGeom::new(Axis::Vertical, Rect::new(90.0, 0.0, 14.0, 100.0), false, 100.0, 300.0, 0.0).unwrap()
    }

    #[test]
    fn thumb_follows_the_grab() {
        let (g, s) = (bar(), ScrollbarStyle::DEFAULT);
        assert_eq!(g.thumb_span(&s), (0.0, 25.0));
        let mut b = Scrollbar::default();
        assert_eq!(b.press(&g, &s, 95.0, 10.0, false, 0.0), Some(BarMove { to: 0.0, glide: false }));
        assert!(b.is_dragging());
        // 75 px of room for 300 px of scrolling: 4 px per px
        assert_eq!(b.drag(&g, &s, 50.0, 20.0), Some(BarMove { to: 40.0, glide: false }));
        assert_eq!(b.drag(&g, &s, 95.0, 500.0), Some(BarMove { to: 300.0, glide: false }));
        assert!(b.release());
        assert!(!b.is_pressed());
    }

    #[test]
    fn track_pages_until_the_thumb_reaches_the_pointer() {
        let (g, s) = (bar(), ScrollbarStyle::DEFAULT);
        let mut b = Scrollbar::default();
        assert_eq!(b.press(&g, &s, 95.0, 90.0, false, 1.0), Some(BarMove { to: 87.5, glide: true }));
        assert_eq!(b.tick(&g, &s, 1.1), None, "not before the delay");
        assert_eq!(b.tick(&g, &s, 1.0 + REPEAT_DELAY).map(|m| m.to), Some(175.0));
        assert_eq!(b.tick(&g, &s, 1.0 + REPEAT_DELAY + REPEAT_EVERY).map(|m| m.to), Some(262.5));
        // the thumb at 262.5 spans 65.6..90.6 px: it covers the pointer
        assert_eq!(b.tick(&g, &s, 2.0), None);
        assert!(!b.release(), "the track was held, not the thumb");
        assert_eq!(b.next_tick(), None);
    }

    #[test]
    fn jump_puts_the_middle_of_the_thumb_at_the_pointer() {
        let (g, s) = (bar(), ScrollbarStyle::DEFAULT);
        let mut b = Scrollbar::default();
        // the middle at 50 px: the start at 37.5 of 75 px of room
        assert_eq!(b.press(&g, &s, 95.0, 50.0, true, 0.0), Some(BarMove { to: 150.0, glide: false }));
        assert!(b.is_dragging(), "the thumb is held after a jump");
    }

    #[test]
    fn hover_widens_and_presses_outside_are_not_taken() {
        let (g, s) = (bar(), ScrollbarStyle::DEFAULT);
        let mut b = Scrollbar::default();
        let rest = b.paint(&g, &s).thumb.unwrap().0;
        assert_eq!((rest.x, rest.width), (90.0 + 14.0 - 3.0 - 5.0, 5.0));
        assert!(b.hover(Some(&g), &s, 100.0, 50.0));
        assert!(!b.hover(Some(&g), &s, 101.0, 51.0), "the same part: no repaint");
        let wide = b.paint(&g, &s);
        assert_eq!(wide.thumb.unwrap().0.width, 8.0);
        assert!(wide.track.is_some());
        assert_eq!(b.press(&g, &s, 50.0, 50.0, false, 0.0), None);
        assert!(b.leave());
    }

    #[test]
    fn style_from_variables() {
        let vars = [("--rf-scrollbar-size", "6"), ("--rf-scrollbar-color", "#00000080"), ("--rf-scrollbar-hover-size", "12px")];
        let s = ScrollbarStyle::read(|n| vars.iter().find(|v| v.0 == n).map(|v| v.1), "", ScrollbarStyle::DEFAULT);
        assert_eq!((s.size, s.hover_size, s.color, s.hover_color, s.active_color), (6.0, 12.0, 0x8000_0000, 0xC000_0000, 0xFF00_0000));
        assert_eq!(s.strip(), 18.0);
        let none = ScrollbarStyle::read(|_| None, "", ScrollbarStyle::DEFAULT);
        assert_eq!(none, ScrollbarStyle::DEFAULT);
    }

    #[test]
    fn widget_glide() {
        let (g, s) = (bar(), ScrollbarStyle::DEFAULT);
        let mut b = Scrollbar::default();
        let mv = b.press(&g, &s, 95.0, 90.0, false, 0.0).unwrap();
        assert_eq!(b.follow(mv, 0.0, 0.0, false), 0.0, "it glides from here");
        assert!(b.wants_frames());
        // (before the next page is due)
        assert_eq!(b.frame(Some(&g), &s, 0.0, 0.3, false), Some(87.5));
        b.release();
        assert!(!b.wants_frames());
        assert_eq!(b.follow(mv, 0.0, 0.0, true), 87.5, "reduced motion jumps");
    }
}
