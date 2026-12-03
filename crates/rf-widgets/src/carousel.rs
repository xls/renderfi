//! `<carousel>`: one slide at a time, moved by a swipe, the arrow keys,
//! arrows and dots, or by itself.
//!
//! ```text
//! <carousel loop="true" autoplay="5" effect="coverflow" style="width: 480; height: 270">
//!   <image src="a.png"/>
//!   <image src="b.png"/>
//!   <box>any node is a slide</box>
//! </carousel>
//! ```
//!
//! It is a native widget that places its child nodes itself
//! (`renderfi::native::Children::place_with`): every slide is a normal
//! node with its own style and input, and the carousel only gives it a
//! transform and an opacity. A moving slide is a kept picture, so a swipe
//! styles, lays out and records nothing.
//!
//! # Properties
//!
//! - `index`: the current slide, from 0. Set it from code or a binding and
//!   the carousel glides there. It changes when the user moves on.
//! - `loop`: after the last slide comes the first one.
//! - `autoplay`: seconds between slides, 0 for off. It waits while the
//!   pointer is over the carousel (see `pause-on-hover`), while the focus
//!   is in it, after Space paused it, and always when the user asked for
//!   less motion.
//! - `pause-on-hover`: autoplay waits while the pointer is over the
//!   carousel (on by default). Off: the pointer does not stop it; the
//!   keyboard focus and Space still do.
//! - The glide to another slide (autoplay, the arrows, the dots, the
//!   keys, `index` from code) takes its time and its curve from the CSS
//!   `transition` of the carousel, the entry for `transform`:
//!   `carousel { transition-duration: 600ms; transition-timing-function:
//!   ease-in-out }`. The built-in sheet gives 300ms and an ease-out
//!   curve. With no such entry the glide is the one of scroll containers.
//!   A swipe keeps its own physics: the slides follow the finger, fling
//!   and spring to rest.
//! - The effect comes from CSS: the variable `--rf-carousel-effect` is
//!   `slide`, `fade`, `coverflow` (the slides turn around the y axis next
//!   to the one in front) or `cube` (the slides are the sides of a cube).
//!   A skin or a media query can set it like any variable. The attribute
//!   `effect` (or `mode`, the same) on the node wins over it. The 3D effects take the eye
//!   distance from CSS `perspective` on the carousel.
//! - `arrows`, `dots`: show the arrows and the dots (both on by default).
//! - `indicator`: how the dots show where the slides are. `dots`: the dot
//!   of the current slide lights up, and while the slides move the light
//!   goes over to the next dot. `worm` (or `blob`): one lit blob stretches
//!   from the current dot to the next one like a drop of liquid, then
//!   pulls its tail after it. Empty: the CSS variable `--rf-carousel-indicator`
//!   decides (`dots` when it is not set).
//! - `lazy`: how many slides on each side of the current one have a
//!   place. Slides further away are hidden, so their images are not
//!   loaded or decoded until they come this near. 1 by default.
//! - `on-change`: the action sent when the current slide changes (event
//!   "emit", payload the index).
//!
//! # Parts
//!
//! The arrows and the dots are child nodes ([`sync`] makes them; with
//! [`crate::Widgets`] that happens by itself): `carousel-arrow` with the
//! class `prev` or `next`, `carousel-dots` with one `carousel-dot` per
//! slide (the current one has the class `selected`), and three
//! `carousel-blob` nodes (the classes `tail`, `bridge` and `head`) that
//! draw the lit dot. Style them with CSS (`carousel::part(arrow)`,
//! `carousel-dot.selected`) and the variables `--rf-carousel-dot-size`,
//! `--rf-carousel-dot-gap`, `--rf-carousel-dot-color` and
//! `--rf-carousel-dot-active-color`. The carousel puts the arrows at the
//! middle of its left and right edge and the dots at the bottom. Every
//! other child is a slide.
//!
//! # The lit dot
//!
//! The lit dot follows the track in the same frame: a drag, a fling, a
//! glide, a key or a change from code moves it at once, not when the
//! slides come to rest. The blobs are placed like the slides (a transform
//! and an opacity), so a frame of motion moves three kept pictures and
//! does no style and no layout work. When the user asks for less motion
//! the lit dot jumps to the nearest dot and does not stretch.
//!
//! # Keys and screen readers
//!
//! Left and Right (and Page Up, Page Down) go one slide, Home and End to
//! the first and last one, Space pauses and resumes autoplay. A screen
//! reader finds the buttons "Previous slide" and "Next slide", one tab per
//! slide ("Slide 2 of 5", the current one selected) and the slides in
//! view as groups named the same way.
//!
//! # Limits
//!
//! - A drag that ends over the node it started on still counts as a click
//!   on that node (a button inside a slide).
//! - A vertical wheel does not move the carousel (the page scrolls); a
//!   sideways wheel or a two finger swipe does. The same for drags: the
//!   swipe is a pan recognizer locked to the x axis
//!   ([`renderfi::gesture::Pan`]), and the carousel has `touch-action:
//!   pan-y`, so a vertical drag goes to the scroll container around it.
//! - There is no live region: the roles of rf-access have none yet.

use crate::tree;
use renderfi::gesture::{Axis, Pan, PanStep};
use renderfi::native::*;
use renderfi::scroll::Kinetic;
use renderfi::{Error, Key, Kind, NodeId, PointerButton, TypeId, Ui, Value, atoms};

type Matrix = [f32; 16];

/// How the slides move from one to the next (`--rf-carousel-effect`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Slide,
    Fade,
    Coverflow,
    Cube,
}

impl Effect {
    fn parse(s: &str) -> Effect {
        match s.trim() {
            "fade" => Effect::Fade,
            "coverflow" => Effect::Coverflow,
            "cube" => Effect::Cube,
            _ => Effect::Slide,
        }
    }

    /// The width of a slide in a carousel `width` wide.
    fn slide_width(self, width: f32) -> f32 {
        if self == Effect::Coverflow { (width * 0.6).round() } else { width }
    }

    /// Slides this far from the current one can show.
    fn reach(self) -> usize {
        if self == Effect::Coverflow { 2 } else { 1 }
    }

    /// The eye distance when CSS gives none (0: no perspective).
    fn perspective(self, slide_width: f32) -> f32 {
        match self {
            Effect::Coverflow | Effect::Cube => slide_width * 3.0,
            _ => 0.0,
        }
    }
}

/// How the slide `d` slides away from the current one is drawn (`d` is 1
/// for the next slide, -0.5 for one half gone to the left): its transform
/// around the middle of its box and its opacity. `None`: not in view.
/// `width` is the width of a slide.
pub fn slide_placement(effect: Effect, d: f32, width: f32) -> Option<(Matrix, f32)> {
    match effect {
        Effect::Slide => (d.abs() < 1.0).then(|| (matrix::translate(d * width, 0.0, 0.0), 1.0)),
        // the slide that leaves stays as it is, the next one fades in over it
        Effect::Fade => (d > -1.0 && d < 1.0).then_some((matrix::IDENTITY, if d <= 0.0 { 1.0 } else { 1.0 - d })),
        Effect::Coverflow => {
            let far = d.abs();
            if far >= 2.5 {
                return None;
            }
            // one slide away it stands at the side, turned to the middle;
            // further ones stack behind it (a little further back each, so
            // the order by depth is the order of the stack)
            let side = far.min(1.0);
            let x = d.signum() * (side * 0.62 + (far - side) * 0.22) * width;
            let m = matrix::mul(&matrix::translate(x, 0.0, -(side * 0.45 + (far - side) * 0.01) * width), &matrix::rotate(0.0, 1.0, 0.0, -d.clamp(-1.0, 1.0) * 55.0));
            Some((m, (2.5 - far).min(1.0)))
        }
        Effect::Cube => (d.abs() < 1.0).then(|| {
            let half = width / 2.0;
            // a side of a cube that turns around its middle
            let m = matrix::mul(&matrix::translate(0.0, 0.0, -half), &matrix::mul(&matrix::rotate(0.0, 1.0, 0.0, d * 90.0), &matrix::translate(0.0, 0.0, half)));
            (m, 1.0)
        }),
    }
}

/// How the dots show where the track is (`--rf-carousel-indicator`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Indicator {
    /// The light goes from one dot over to the next one.
    Dots,
    /// One blob stretches from dot to dot like a drop of liquid.
    Worm,
}

impl Indicator {
    fn parse(s: &str) -> Indicator {
        match s.trim() {
            "worm" | "blob" => Indicator::Worm,
            _ => Indicator::Dots,
        }
    }

    /// The name in CSS and markup.
    pub fn name(self) -> &'static str {
        match self {
            Indicator::Dots => "dots",
            Indicator::Worm => "worm",
        }
    }
}

/// One piece of the lit dot: a `carousel-blob` node. `x` is the middle of
/// the piece, in pixels from the middle of the first dot. `width` and
/// `height` are its size in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blob {
    pub x: f32,
    pub width: f32,
    pub height: f32,
    pub opacity: f32,
}

/// The tail, the bridge and the head of the lit dot.
pub type Shape = [Blob; 3];

/// With `indicator: dots`, how much smaller a dot is that only starts
/// to light up (it grows to full size as it gets lit).
const DOT_GROW: f32 = 0.25;
/// How much thinner the middle of the worm is when it is fully stretched.
const NECK: f32 = 0.45;
/// How much smaller the ends of the worm are when it is fully stretched.
const SHRINK: f32 = 0.12;

/// Where the track is on the dots: 2.37 is a bit past the third dot.
/// From 0 to `count` (a looping carousel: past the last dot comes the
/// first one) or from 0 to `count - 1`.
pub fn dot_progress(pos: f32, count: usize, looping: bool) -> f32 {
    if count == 0 {
        return 0.0;
    }
    let n = count as f32;
    if looping { pos.rem_euclid(n) } else { pos.clamp(0.0, n - 1.0) }
}

/// The lit dot when the track is at `pos` (in slides). `dot` is the size
/// of a dot and `pitch` the distance from one dot to the next, in pixels.
/// `reduced`: the user asked for less motion: the nearest dot is lit and
/// nothing stretches.
///
/// The worm: in the first half of the way the head moves to the next dot
/// and the tail stays; in the second half the tail follows. Fully
/// stretched, the ends are a bit smaller and the middle is thinner, so it
/// looks like two drops that flow into each other. From the last dot to
/// the first one (a carousel that loops) the light fades over instead.
pub fn indicator_shape(kind: Indicator, pos: f32, count: usize, looping: bool, reduced: bool, dot: f32, pitch: f32) -> Shape {
    let mut p = dot_progress(pos, count, looping);
    let n = count.max(1) as f32;
    if reduced {
        p = p.round();
    }
    let mut a = p.floor();
    let mut f = p - a;
    // a hair from a dot is on the dot
    if f < 1e-4 {
        f = 0.0;
    } else if f > 1.0 - 1e-4 {
        a += 1.0;
        f = 0.0;
    }
    if a >= n {
        a -= n;
    }
    let at = |i: f32, scale: f32, opacity: f32| Blob { x: i * pitch, width: dot * scale, height: dot * scale, opacity };
    let off = at(a, 1.0, 0.0);
    let grow = if kind == Indicator::Dots { DOT_GROW } else { 0.0 };
    if f == 0.0 {
        return [at(a, 1.0, 1.0), off, off];
    }
    let b = if a + 1.0 >= n { 0.0 } else { a + 1.0 };
    if kind == Indicator::Dots || b < a {
        // the light goes over from one dot to the next
        return [at(a, 1.0 - grow * f, 1.0 - f), off, at(b, 1.0 - grow * (1.0 - f), f)];
    }
    let ease = |t: f32| {
        let t = t.clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let (lead, trail) = (ease(2.0 * f), ease(2.0 * f - 1.0));
    let stretch = lead - trail;
    let end = 1.0 - SHRINK * stretch;
    let (left, right) = ((a + trail) * pitch, (a + lead) * pitch);
    let bridge = if right - left > 0.01 {
        Blob { x: (left + right) / 2.0, width: right - left, height: dot * (1.0 - NECK * stretch), opacity: 1.0 }
    } else {
        off
    };
    [Blob { x: left, width: dot * end, height: dot * end, opacity: 1.0 }, bridge, Blob { x: right, width: dot * end, height: dot * end, opacity: 1.0 }]
}

/// What a child of the carousel is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Part {
    /// The n-th slide.
    Slide(usize),
    Prev,
    Next,
    Dots,
    /// A piece of the lit dot: 0 tail, 1 bridge, 2 head.
    Blob(usize),
}

/// The node types of the parts.
#[derive(Clone, Copy)]
struct Types {
    arrow: Option<TypeId>,
    dots: Option<TypeId>,
    blob: Option<TypeId>,
}

/// The names of the blobs by their place in a [`Shape`].
const BLOB_CLASSES: [&str; 3] = ["tail", "bridge", "head"];

/// The CSS variables of the dots.
const DOT_VARS: [&str; 6] = ["--rf-carousel-indicator", "--rf-carousel-dot-size", "--rf-carousel-dot-gap", "--rf-carousel-dot-color", "--rf-carousel-dot-active-color", "--rf-carousel-dots"];

struct Drag {
    /// The swipe: it starts past [`CLICK_SLOP`] along x; until then the
    /// press is a click.
    pan: Pan,
    last: f32,
    /// What was under the pointer when it went down.
    on: Option<Part>,
}

impl Drag {
    /// It is a swipe, not a click.
    fn moved(&self) -> bool {
        self.pan.is_active()
    }
}

const AUTO_OFF: f64 = f64::INFINITY;
/// A press that moves less than this (px) is a click.
const CLICK_SLOP: f32 = 4.0;
/// A sideways wheel settles this long after its last move (seconds).
const WHEEL_GAP: f64 = 0.15;

/// The widget behind a `<carousel>` node.
pub struct Carousel {
    types: Types,
    /// Where the track is, in slides: 2.5 is half way from slide 2 to 3.
    /// With `loop` it can be any number; slide `i` shows at `i + k * count`.
    pos: f32,
    /// Pixels from one slide to the next (the slide width).
    step: f32,
    kinetic: Kinetic,
    drag: Option<Drag>,
    /// The slides move (a drag, a fling, a glide).
    moving: bool,
    /// The index last told to the app (the `index` property).
    index: usize,
    count: usize,
    effect: Effect,
    looping: bool,
    lazy: usize,
    autoplay: f64,
    /// Autoplay waits while the pointer is over the carousel.
    pause_on_hover: bool,
    /// When autoplay goes on (`AUTO_OFF`: never).
    auto_due: f64,
    /// When a sideways wheel settles.
    wheel_due: Option<f64>,
    hovered: bool,
    paused: bool,
    /// What each child is, and the rectangle of each part, from the last layout.
    parts: Vec<(Part, Rect)>,
    /// The slides that have a place (by slide number).
    near: Vec<bool>,
    indicator: Indicator,
    /// The size of a dot and the distance from one dot to the next (px).
    dot: f32,
    pitch: f32,
    /// The middle of the first dot, from the last layout. `None`: no dots.
    first_dot: Option<(f32, f32)>,
}

/// The distance from `from` to slide `i` in slides, the short way around
/// when the carousel loops.
fn wrapped(i: f32, from: f32, count: usize, looping: bool) -> f32 {
    let d = i - from;
    if !looping || count < 2 {
        return d;
    }
    let n = count as f32;
    d - n * (d / n).round()
}

impl Carousel {
    fn new(cx: &mut WidgetCx) -> Carousel {
        let find = |name: &str| cx.context().registry().find(cx.atom(name));
        let mut c = Carousel {
            types: Types { arrow: find("carousel-arrow"), dots: find("carousel-dots"), blob: find("carousel-blob") },
            pos: 0.0,
            step: 0.0,
            kinetic: Kinetic::default(),
            drag: None,
            moving: false,
            index: 0,
            count: 0,
            effect: Effect::Slide,
            looping: false,
            lazy: 1,
            autoplay: 0.0,
            pause_on_hover: true,
            auto_due: AUTO_OFF,
            wheel_due: None,
            hovered: false,
            paused: false,
            parts: Vec::new(),
            near: Vec::new(),
            indicator: Indicator::Dots,
            dot: 8.0,
            pitch: 14.0,
            first_dot: None,
        };
        c.read_props(cx);
        c.index = int_prop(cx, "index");
        c.pos = c.index as f32;
        c.restart_autoplay(cx);
        c.arm(cx);
        c
    }

    /// The effect: the `effect` attribute (or its other name `mode`),
    /// else the CSS variable.
    fn effect_of(cx: &WidgetCx) -> Effect {
        let mut attr = cx.prop_string("effect");
        if attr.is_empty() {
            attr = cx.prop_string("mode");
        }
        Effect::parse(if attr.is_empty() { cx.var("--rf-carousel-effect").unwrap_or("") } else { &attr })
    }

    /// The kind of indicator (the `indicator` attribute, else the CSS
    /// variable), the size of a dot and the distance between two dots.
    fn indicator_of(cx: &WidgetCx) -> (Indicator, f32, f32) {
        let attr = cx.prop_string("indicator");
        let kind = Indicator::parse(if attr.is_empty() { cx.var("--rf-carousel-indicator").unwrap_or("") } else { &attr });
        let px = |name: &str, default: f32| cx.var(name).and_then(|v| v.trim().trim_end_matches("px").trim().parse::<f32>().ok()).filter(|v| v.is_finite() && *v >= 0.0).unwrap_or(default);
        let dot = px("--rf-carousel-dot-size", 8.0);
        (kind, dot, dot + px("--rf-carousel-dot-gap", 6.0))
    }

    fn read_props(&mut self, cx: &WidgetCx) {
        (self.indicator, self.dot, self.pitch) = Carousel::indicator_of(cx);
        self.effect = Carousel::effect_of(cx);
        self.looping = cx.prop_bool("loop");
        self.lazy = int_prop(cx, "lazy").max(1);
        self.autoplay = cx.prop_f32("autoplay").max(0.0) as f64;
        self.pause_on_hover = cx.prop_bool("pause-on-hover");
    }

    /// What each child is: parts by their type, the others are slides.
    fn classify(&self, cx: &WidgetCx) -> Vec<Part> {
        let ctx = cx.context();
        let mut slide = 0;
        cx.children()
            .iter()
            .map(|&c| {
                let ty = ctx.node(c).map(|n| n.ty);
                if ty.is_some() && ty == self.types.arrow {
                    let next = matches!(ctx.get_set(c, atoms::CLASS), Some(Value::String(s)) if s.split_whitespace().any(|w| w == "next"));
                    if next { Part::Next } else { Part::Prev }
                } else if ty.is_some() && ty == self.types.dots {
                    Part::Dots
                } else if ty.is_some() && ty == self.types.blob {
                    let class = match ctx.get_set(c, atoms::CLASS) {
                        Some(Value::String(s)) => s.to_string(),
                        _ => String::new(),
                    };
                    Part::Blob(BLOB_CLASSES.iter().position(|b| class.split_whitespace().any(|w| w == *b)).unwrap_or(0))
                } else {
                    slide += 1;
                    Part::Slide(slide - 1)
                }
            })
            .collect()
    }

    /// The slide nearest to the track's place.
    fn nearest(&self, pos: f32) -> usize {
        if self.count == 0 {
            return 0;
        }
        let i = pos.round() as i64;
        if self.looping { i.rem_euclid(self.count as i64) as usize } else { i.clamp(0, self.count as i64 - 1) as usize }
    }

    /// The slides that get a place: near the track's place now, or near
    /// where the motion ends.
    fn near_set(&self) -> Vec<bool> {
        let reach = self.lazy.max(self.effect.reach()) as f32;
        let goal = self.kinetic.target().filter(|_| self.step > 0.0).map(|t| t / self.step);
        (0..self.count)
            .map(|i| {
                let close = |to: f32| wrapped(i as f32, to, self.count, self.looping).abs() <= reach + 0.5;
                close(self.pos) || goal.is_some_and(close)
            })
            .collect()
    }

    /// How slide `i` is drawn now. A slide that is not in view gets opacity 0.
    fn placement(&self, i: usize) -> (Matrix, f32) {
        let d = wrapped(i as f32, self.pos, self.count, self.looping);
        slide_placement(self.effect, d, self.step).unwrap_or((matrix::IDENTITY, 0.0))
    }

    /// Where the track is on the dots (see [`dot_progress`]).
    pub fn progress(&self) -> f32 {
        dot_progress(self.pos, self.count, self.looping)
    }

    /// The lit dot now.
    fn shape(&self, cx: &WidgetCx) -> Shape {
        indicator_shape(self.indicator, self.pos, self.count, self.looping, cx.reduced_motion(), self.dot, self.pitch)
    }

    /// The box a blob is placed in (on the first dot), and how it is
    /// drawn for `blob`.
    fn blob_placing(&self, first: (f32, f32), blob: &Blob) -> (Rect, Matrix, f32) {
        let d = self.dot.max(0.01);
        let rect = Rect::new(first.0 - d / 2.0, first.1 - d / 2.0, d, d);
        let m = matrix::mul(&matrix::translate(blob.x, 0.0, 0.0), &matrix::scale(blob.width / d, blob.height / d, 1.0));
        (rect, m, blob.opacity)
    }

    /// Where a blob is drawn, in local coordinates.
    fn blob_rect(first: (f32, f32), blob: &Blob) -> Rect {
        Rect::new(first.0 + blob.x - blob.width / 2.0, first.1 - blob.height / 2.0, blob.width, blob.height)
    }

    /// Move the blobs of the lit dot to where the track is.
    fn move_indicator(&self, cx: &mut WidgetCx) {
        let Some(first) = self.first_dot else { return };
        let shape = self.shape(cx);
        for (child, (part, _)) in self.parts.iter().enumerate() {
            if let Part::Blob(k) = part {
                let (_, m, opacity) = self.blob_placing(first, &shape[*k]);
                cx.move_child(child, m, opacity);
            }
        }
    }

    /// The eye, the paint order and "moving" for the placed children.
    fn space(&self, cx: &WidgetCx) -> ChildSpace {
        // slides from the furthest to the one in front, then the parts,
        // and the lit dot on top
        let mut slides: Vec<(f32, usize)> = Vec::new();
        let mut order_parts = Vec::new();
        let mut blobs = Vec::new();
        for (child, (part, _)) in self.parts.iter().enumerate() {
            match part {
                Part::Slide(i) => {
                    let d = wrapped(*i as f32, self.pos, self.count, self.looping);
                    // fade: the slide that comes in is on top
                    slides.push((if self.effect == Effect::Fade { -d } else { d.abs() }, child));
                }
                Part::Blob(_) => blobs.push(child),
                _ => order_parts.push(child),
            }
        }
        slides.sort_by(|a, b| b.0.total_cmp(&a.0));
        // Coverflow: the slides share one 3D space. The engine paints them
        // from back to front, and two slides that cross on their way are
        // each in front where they are nearer (no slide jumps over the
        // other in one frame). The parts are listed: they stay on top.
        let shared = self.effect == Effect::Coverflow;
        let mut order: Vec<usize> = if shared { Vec::new() } else { slides.into_iter().map(|s| s.1).collect() };
        order.extend(order_parts);
        order.extend(blobs);
        let css = cx.style().and_then(|s| s.paint.transform.as_ref()).map_or(0.0, |t| t.perspective);
        let eye = if self.effect.perspective(self.step) == 0.0 {
            0.0
        } else if css > 0.0 {
            css
        } else {
            self.effect.perspective(self.step)
        };
        ChildSpace {
            perspective: (eye > 0.0).then_some(eye),
            origin: None,
            shared,
            backface_hidden: self.effect == Effect::Cube,
            order: Some(order),
            animating: self.moving,
        }
    }

    /// Show the slides and the lit dot where the track is now, without a
    /// layout. A slide that comes near gets its place in a layout; what
    /// has a place already moves now, so it never waits for that layout.
    fn show(&mut self, cx: &mut WidgetCx) {
        if self.near_set() != self.near {
            cx.request_layout();
        }
        self.move_indicator(cx);
        for (child, (part, _)) in self.parts.iter().enumerate() {
            if let Part::Slide(i) = part
                && self.near.get(*i) == Some(&true)
            {
                let (m, opacity) = self.placement(*i);
                cx.move_child(child, m, opacity);
            }
        }
        cx.set_child_space(self.space(cx));
    }

    /// The track came to rest: tell the app the new slide.
    fn settle(&mut self, cx: &mut WidgetCx) {
        self.moving = false;
        self.kinetic.stop();
        self.wheel_due = None;
        let index = self.nearest(self.pos);
        self.pos = index as f32;
        if index != self.index {
            self.index = index;
            cx.set("index", index as i64);
            let action = cx.prop_string("on-change");
            if !action.is_empty() {
                cx.emit(&action, index as i64);
            }
        }
        self.restart_autoplay(cx);
        self.show(cx);
    }

    /// Glide to slide `index`. `forward`: Some(true) goes on to the right
    /// (the short way when looping is the default).
    fn go(&mut self, cx: &mut WidgetCx, index: i64, forward: Option<bool>) {
        if self.count == 0 || self.step <= 0.0 {
            // no layout yet: start there
            self.index = index.max(0) as usize;
            self.pos = self.index as f32;
            return;
        }
        let n = self.count as i64;
        let goal = if self.looping {
            let i = index.rem_euclid(n) as f32;
            // the same slide, the short way from here (or the asked way)
            let mut d = wrapped(i, self.pos, self.count, true);
            match forward {
                Some(true) if d < 0.0 => d += n as f32,
                Some(false) if d > 0.0 => d -= n as f32,
                _ => {}
            }
            self.pos + d
        } else {
            index.clamp(0, n - 1) as f32
        };
        // (the time and the curve a skin gave: the `transition` of the carousel)
        let timing = cx.transition("transform");
        self.kinetic.glide(cx.time(), self.pos * self.step, goal * self.step, timing, cx.reduced_motion());
        if self.kinetic.is_moving() {
            self.moving = true;
            self.show(cx);
        } else {
            self.pos = goal;
            self.settle(cx);
        }
        self.arm(cx);
    }

    fn step_by(&mut self, cx: &mut WidgetCx, by: i64) {
        // from where a running motion ends, so quick presses add up
        let from = self.kinetic.target().filter(|_| self.step > 0.0).map_or(self.pos, |t| t / self.step).round() as i64;
        self.go(cx, from + by, Some(by > 0));
    }

    /// Where a drag or fling that would rest at `rest` (px) comes to rest:
    /// on a slide.
    fn snap(&self) -> impl Fn(f32) -> f32 + use<> {
        let (step, last) = (self.step, if self.looping { f32::INFINITY } else { self.count.saturating_sub(1) as f32 });
        move |rest| (rest / step).round().clamp(if last.is_finite() { 0.0 } else { f32::NEG_INFINITY }, last) * step
    }

    /// The pointer or a wheel moved the track by `delta` px at `now`.
    fn pull(&mut self, cx: &mut WidgetCx, delta: f32) {
        let last = self.count.saturating_sub(1) as f32;
        // past the first or last slide the track gives way only half
        let outside = !self.looping && ((self.pos <= 0.0 && delta < 0.0) || (self.pos >= last && delta > 0.0));
        self.pos += delta / self.step * if outside { 0.5 } else { 1.0 };
        if !self.looping {
            self.pos = self.pos.clamp(-0.4, last + 0.4);
        }
        self.kinetic.drag(cx.time(), delta);
        self.moving = true;
        self.show(cx);
    }

    /// The fingers left the track: fling on and come to rest on a slide.
    fn release(&mut self, cx: &mut WidgetCx) {
        let snap = self.snap();
        let to = self.kinetic.release(cx.time(), self.pos * self.step, cx.reduced_motion(), snap);
        if !self.kinetic.is_moving() {
            self.pos = to / self.step;
            self.settle(cx);
        }
        self.show(cx);
        self.arm(cx);
    }

    fn restart_autoplay(&mut self, cx: &WidgetCx) {
        self.auto_due = if self.autoplay > 0.0 { cx.time() + self.autoplay } else { AUTO_OFF };
    }

    /// Ask for the next frame while the track moves, else for the timer
    /// that is due first.
    fn arm(&self, cx: &mut WidgetCx) {
        if self.kinetic.is_moving() {
            cx.request_tick();
        } else if let Some(due) = self.wheel_due.into_iter().chain((self.auto_due != AUTO_OFF).then_some(self.auto_due)).reduce(f64::min) {
            cx.request_tick_at(due);
        }
    }

    fn frame(&mut self, cx: &mut WidgetCx, now: f64) {
        if let Some((px, ended)) = self.kinetic.at(now) {
            self.pos = px / self.step.max(1.0);
            if ended {
                self.settle(cx);
            } else {
                self.show(cx);
            }
        }
        if self.wheel_due.is_some_and(|due| now >= due) {
            self.wheel_due = None;
            self.release(cx);
        }
        if now >= self.auto_due {
            // not while someone looks closely, and not against the user's wish
            let waits = (self.hovered && self.pause_on_hover) || self.paused || self.drag.is_some() || self.moving || cx.focus_within() || cx.reduced_motion();
            self.restart_autoplay(cx);
            if !waits && self.count > 1 && (self.looping || self.index + 1 < self.count) {
                self.step_by(cx, 1);
            } else if !waits && self.count > 1 {
                // the end of a carousel that does not loop: start over
                self.go(cx, 0, None);
            }
        }
        self.arm(cx);
    }

    /// The part at a local point (the arrows and the dots only).
    fn part_at(&self, x: f32, y: f32) -> Option<(Part, Rect)> {
        self.parts.iter().copied().find(|(p, r)| !matches!(p, Part::Slide(_)) && x >= r.x && y >= r.y && x < r.x + r.width && y < r.y + r.height)
    }

    fn click(&mut self, cx: &mut WidgetCx, part: Part, rect: Rect, x: f32) {
        match part {
            Part::Prev => self.step_by(cx, -1),
            Part::Next => self.step_by(cx, 1),
            Part::Dots if self.count > 0 => {
                let i = ((x - rect.x) / rect.width.max(1.0) * self.count as f32).floor().clamp(0.0, self.count as f32 - 1.0);
                self.go(cx, i as i64, None);
            }
            _ => {}
        }
    }

    /// The current slide (from 0).
    pub fn index(&self) -> usize {
        self.index
    }

    /// How many slides there are.
    pub fn count(&self) -> usize {
        self.count
    }

    /// Where the track is, in slides (2.5: half way from slide 2 to 3).
    pub fn position(&self) -> f32 {
        self.pos
    }

    /// True while the slides move.
    pub fn is_moving(&self) -> bool {
        self.moving
    }
}

fn int_prop(cx: &WidgetCx, name: &str) -> usize {
    match cx.prop(name) {
        Value::Int(i) => i.max(0) as usize,
        Value::Float(f) => f.max(0.0) as usize,
        _ => 0,
    }
}

impl NativeWidget for Carousel {
    fn places_children(&self) -> bool {
        true
    }

    fn sees_child_pointers(&self) -> bool {
        true
    }

    fn measure(&mut self, cx: &mut WidgetCx, available: Size) -> Option<Size> {
        let width = if available.width.is_finite() { available.width } else { 320.0 };
        if available.height.is_finite() && available.height > 0.0 {
            return Some(Size::new(width, available.height));
        }
        // as tall as the tallest slide
        let kinds = self.classify(cx);
        let slide = Size::new(Carousel::effect_of(cx).slide_width(width), f32::INFINITY);
        let height = cx.children().iter().zip(&kinds).filter(|(_, k)| matches!(k, Part::Slide(_))).map(|(&c, _)| cx.measure_child(c, slide).height).fold(0.0, f32::max);
        Some(Size::new(width, height))
    }

    fn layout(&mut self, cx: &mut WidgetCx, size: Size, children: &mut Children) {
        self.read_props(cx);
        let kinds = self.classify(cx);
        self.count = kinds.iter().filter(|k| matches!(k, Part::Slide(_))).count();
        let step = self.effect.slide_width(size.width).max(1.0);
        if step != self.step {
            // another size: a running motion was in the old pixels
            self.kinetic.stop();
            self.step = step;
            if !self.moving || self.drag.is_none() {
                self.moving = false;
                self.pos = self.nearest(self.pos) as f32;
            }
        }
        if !self.looping {
            self.pos = self.pos.clamp(-0.4, self.count.saturating_sub(1) as f32 + 0.4);
        }
        self.near = self.near_set();
        self.first_dot = None;
        let slide = Rect::new(((size.width - step) / 2.0).round(), 0.0, step, size.height);
        let margin = 8.0;
        self.parts.clear();
        for (child, kind) in kinds.iter().enumerate() {
            let rect = match kind {
                Part::Slide(i) => {
                    if self.near[*i] {
                        let (m, opacity) = self.placement(*i);
                        children.place_with(child, slide, m, opacity);
                    }
                    slide
                }
                Part::Prev | Part::Next => {
                    let s = children.measure(child, Size::new(size.width, size.height));
                    let x = if *kind == Part::Prev { margin } else { size.width - s.width - margin };
                    let r = Rect::new(x, ((size.height - s.height) / 2.0).round(), s.width, s.height);
                    children.place(child, r);
                    r
                }
                Part::Dots => {
                    let s = children.measure(child, Size::new(size.width, size.height));
                    let r = Rect::new(((size.width - s.width) / 2.0).round(), size.height - s.height - margin, s.width, s.height);
                    children.place(child, r);
                    // the dots sit in the middle of the row
                    let row = self.count.saturating_sub(1) as f32 * self.pitch;
                    self.first_dot = Some((r.x + r.width / 2.0 - row / 2.0, r.y + r.height / 2.0));
                    r
                }
                // placed below, when the dots have their place
                Part::Blob(_) => Rect::default(),
            };
            self.parts.push((*kind, rect));
        }
        if let Some(first) = self.first_dot {
            let shape = self.shape(cx);
            for (child, kind) in kinds.iter().enumerate() {
                if let Part::Blob(k) = kind {
                    let (rect, m, opacity) = self.blob_placing(first, &shape[*k]);
                    children.place_with(child, rect, m, opacity);
                    self.parts[child].1 = rect;
                }
            }
        }
        children.set_space(self.space(cx));
    }

    fn paint(&mut self, cx: &mut WidgetCx, _painter: &mut Painter) {
        // the carousel draws nothing itself. It is painted again when the
        // CSS variables change: a new `--rf-carousel-effect` needs a layout
        if Carousel::effect_of(cx) != self.effect || Carousel::indicator_of(cx) != (self.indicator, self.dot, self.pitch) {
            cx.request_layout();
        }
    }

    fn props_changed(&mut self, cx: &mut WidgetCx, changed: &[renderfi::Atom]) {
        let was = (self.effect, self.looping, self.lazy, self.autoplay);
        let indicator = self.indicator;
        self.read_props(cx);
        if (self.effect, self.looping, self.lazy) != (was.0, was.1, was.2) {
            cx.request_layout();
        }
        if self.indicator != indicator {
            self.move_indicator(cx);
        }
        if self.autoplay != was.3 {
            self.restart_autoplay(cx);
            self.arm(cx);
        }
        // the app (or a binding) set another slide
        let index = int_prop(cx, "index");
        if changed.contains(&cx.atom("index")) && index != self.index {
            self.go(cx, index as i64, None);
        }
    }

    fn event(&mut self, cx: &mut WidgetCx, event: &Event) -> Handled {
        match event {
            Event::Frame { time } => {
                self.frame(cx, *time);
                Handled::Yes
            }
            Event::PointerEnter => {
                self.hovered = true;
                Handled::No
            }
            Event::PointerLeave => {
                self.hovered = false;
                self.restart_autoplay(cx);
                self.arm(cx);
                Handled::No
            }
            Event::PointerDown { x, y, button: PointerButton::Primary, .. } => {
                let on = self.part_at(*x, *y).map(|p| p.0);
                // a press stops a slide that glides: the finger holds it
                if on.is_none() && self.kinetic.is_moving() {
                    self.kinetic.stop();
                }
                let mut pan = Pan::new(Axis::X, CLICK_SLOP);
                pan.press(*x, *y);
                self.drag = Some(Drag { pan, last: *x, on });
                Handled::Yes
            }
            Event::PointerMove { x, y, buttons, .. } if buttons & 1 != 0 => {
                let now = cx.time();
                let Some(drag) = &mut self.drag else { return Handled::No };
                if drag.on.is_some() || self.step <= 0.0 {
                    return Handled::Yes;
                }
                match drag.pan.moved(*x, *y, now) {
                    PanStep::Wait => return Handled::Yes,
                    PanStep::Rejected => {
                        // up or down: the scroll container around takes it
                        let held = self.moving;
                        self.drag = None;
                        cx.release_pointer();
                        if held {
                            self.release(cx);
                        }
                        return Handled::No;
                    }
                    PanStep::Start | PanStep::Move => {}
                }
                let delta = drag.last - *x;
                drag.last = *x;
                self.pull(cx, delta);
                Handled::Yes
            }
            Event::PointerUp { x, y, button: PointerButton::Primary, .. } => {
                let Some(drag) = self.drag.take() else { return Handled::No };
                if drag.moved() {
                    self.release(cx);
                } else if let Some((part, rect)) = self.part_at(*x, *y).filter(|p| Some(p.0) == drag.on) {
                    self.click(cx, part, rect, *x);
                } else if self.moving {
                    // a press that held a gliding slide: let it come to rest
                    self.release(cx);
                }
                Handled::Yes
            }
            // a sideways wheel or two fingers: the track follows, then settles
            Event::Wheel { dx, dy, .. } if dx.abs() > dy.abs() && self.step > 0.0 && self.drag.is_none() => {
                self.pull(cx, *dx);
                self.wheel_due = Some(cx.time() + WHEEL_GAP);
                self.arm(cx);
                Handled::Yes
            }
            Event::Key { key, pressed: true, .. } => {
                match key {
                    Key::Left | Key::PageUp => self.step_by(cx, -1),
                    Key::Right | Key::PageDown => self.step_by(cx, 1),
                    Key::Home => self.go(cx, 0, None),
                    Key::End => self.go(cx, self.count as i64 - 1, None),
                    Key::Char(' ') if self.autoplay > 0.0 => {
                        self.paused = !self.paused;
                        self.restart_autoplay(cx);
                        self.arm(cx);
                    }
                    _ => return Handled::No,
                }
                Handled::Yes
            }
            Event::AccessAction { id, .. } => {
                match *id {
                    ACCESS_PREV => self.step_by(cx, -1),
                    ACCESS_NEXT => self.step_by(cx, 1),
                    id if id >= ACCESS_TAB => self.go(cx, (id - ACCESS_TAB) as i64, None),
                    _ => return Handled::No,
                }
                Handled::Yes
            }
            _ => Handled::No,
        }
    }

    fn cursor(&self, _x: f32, _y: f32) -> Option<&str> {
        self.drag.as_ref().is_some_and(|d| d.moved()).then_some("grabbing")
    }

    fn access(&self, cx: &WidgetCx, b: &mut AccessBuilder) {
        let size = cx.size();
        let rect_of = |part: Part, fallback: Rect| self.parts.iter().find(|p| p.0 == part).map_or(fallback, |p| p.1);
        let can = |by: i64| self.count > 1 && (self.looping || (0..self.count as i64).contains(&(self.index as i64 + by)));
        b.begin(ACCESS_PREV, "button", "Previous slide", rect_of(Part::Prev, Rect::new(0.0, 0.0, 24.0, size.height)));
        b.action("click");
        b.disabled(!can(-1));
        b.end();
        b.begin(ACCESS_NEXT, "button", "Next slide", rect_of(Part::Next, Rect::new(size.width - 24.0, 0.0, 24.0, size.height)));
        b.action("click");
        b.disabled(!can(1));
        b.end();
        let dots = rect_of(Part::Dots, Rect::new(0.0, size.height - 16.0, size.width, 16.0));
        b.begin(ACCESS_TABS, "tablist", "Slides", dots);
        let w = dots.width / self.count.max(1) as f32;
        for i in 0..self.count {
            b.begin(ACCESS_TAB + i as u64, "tab", &slide_name(i, self.count), Rect::new(dots.x + i as f32 * w, dots.y, w, dots.height));
            b.action("click");
            b.selected(i == self.index);
            b.end();
        }
        b.end();
    }

    /// The parts for screen readers, then the lit dot: the part
    /// `indicator` with its `progress` and one `blob` part per piece.
    fn inspect(&self, cx: &WidgetCx, b: &mut InspectBuilder) {
        access_regions(self, cx, b);
        let Some(first) = self.first_dot else { return };
        let shape = self.shape(cx);
        let rects = shape.map(|s| Carousel::blob_rect(first, &s));
        let shown: Vec<&Rect> = rects.iter().zip(&shape).filter(|(_, s)| s.opacity > 0.0).map(|(r, _)| r).collect();
        let (x0, x1) = shown.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, z), r| (a.min(r.x), z.max(r.x + r.width)));
        let (y0, y1) = shown.iter().fold((f32::INFINITY, f32::NEG_INFINITY), |(a, z), r| (a.min(r.y), z.max(r.y + r.height)));
        let all = if shown.is_empty() { Rect::default() } else { Rect::new(x0, y0, x1 - x0, y1 - y0) };
        b.begin("indicator", "", all);
        b.label("Page indicator");
        b.prop("progress", self.progress() as f64);
        b.choice("indicator", self.indicator.name(), &["dots", "worm"], false);
        b.vars(&DOT_VARS);
        let nodes = cx.children();
        for (child, (part, _)) in self.parts.iter().enumerate() {
            if let Part::Blob(k) = part {
                b.begin("blob", BLOB_CLASSES[*k], rects[*k]);
                b.prop("opacity", shape[*k].opacity as f64);
                if let Some(&node) = nodes.get(child) {
                    b.node(node);
                }
                b.end();
            }
        }
        b.end();
    }
}

const ACCESS_PREV: u64 = 1;
const ACCESS_NEXT: u64 = 2;
const ACCESS_TABS: u64 = 3;
/// The tab of slide `i` is `ACCESS_TAB + i`.
const ACCESS_TAB: u64 = 100;

fn slide_name(i: usize, count: usize) -> String {
    format!("Slide {} of {count}", i + 1)
}

/// Register the `carousel` type and the types of its parts.
/// [`crate::install`] calls it.
pub(crate) fn register(ui: &mut Ui) -> Result<TypeId, Error> {
    let hidden = [("role", "none"), ("flex-shrink", "0")];
    tree::add_type(ui.context_mut(), "carousel-arrow", "box", "An arrow of a carousel (class prev or next). Made by the carousel.", &hidden, vec![])?;
    tree::add_type(ui.context_mut(), "carousel-dots", "box", "The row of dots of a carousel, one carousel-dot per slide. Made by the carousel.", &[("role", "none"), ("flex-direction", "row"), ("flex-shrink", "0")], vec![])?;
    tree::add_type(ui.context_mut(), "carousel-dot", "box", "A dot of a carousel. The current slide's dot has the class selected.", &hidden, vec![])?;
    tree::add_type(ui.context_mut(), "carousel-blob", "box", "A piece of the lit dot of a carousel (class tail, bridge or head). Made by the carousel, which also moves it.", &hidden, vec![])?;
    let props = vec![
        prop("index", Kind::Int, 0i64),
        prop("loop", Kind::Bool, false),
        prop("autoplay", Kind::Float, 0.0),
        prop("pause-on-hover", Kind::Bool, true),
        prop("effect", Kind::String, ""),
        prop("mode", Kind::String, ""),
        prop("arrows", Kind::Bool, true),
        prop("dots", Kind::Bool, true),
        prop("indicator", Kind::String, ""),
        prop("lazy", Kind::Int, 1i64),
        prop("on-change", Kind::String, ""),
    ];
    // the slides are cut at the carousel's edges
    // a vertical drag is left to the scroll container around it
    let defaults = [("focusable", Value::Bool(true)), ("role", Value::from("group")), ("label", Value::from("Carousel")), ("label-key", Value::from("rf.carousel")), ("overflow", Value::from("hidden")), ("touch-action", Value::from("pan-y"))];
    ui.register_native("carousel", "box", props, &defaults, |cx| Box::new(Carousel::new(cx)))
}

/// Make the arrows, the dots and the blobs of the lit dot of a carousel
/// (and hide them when `arrows` or `dots` is false), mark the current dot
/// and name the slides for screen readers. [`crate::Widgets`] calls it when something changed;
/// an app without `Widgets` calls it after it made or changed a carousel.
pub fn sync(ui: &mut Ui, node: NodeId) -> Result<(), Error> {
    let (arrow, dots_ty, blob_ty) = (tree::type_id(ui, "carousel-arrow")?, tree::type_id(ui, "carousel-dots")?, tree::type_id(ui, "carousel-blob")?);
    let children: Vec<NodeId> = tree::children(ui, node).to_vec();
    let arrows: Vec<NodeId> = children.iter().copied().filter(|&c| tree::is(ui, c, arrow)).collect();
    let dots: Vec<NodeId> = children.iter().copied().filter(|&c| tree::is(ui, c, dots_ty)).collect();
    let blobs: Vec<NodeId> = children.iter().copied().filter(|&c| tree::is(ui, c, blob_ty)).collect();
    let slides: Vec<NodeId> = children.iter().copied().filter(|c| !arrows.contains(c) && !dots.contains(c) && !blobs.contains(c)).collect();
    let flag = |ui: &Ui, name: &str| ui.get(node, name) == Ok(Value::Bool(true));
    let (want_arrows, want_dots) = (flag(ui, "arrows") && slides.len() > 1, flag(ui, "dots") && slides.len() > 1);
    // arrows
    if want_arrows && arrows.is_empty() {
        for (class, icon) in [("prev", "rf-left"), ("next", "rf-right")] {
            let at = tree::children(ui, node).len();
            let a = tree::add(ui, node, at, "carousel-arrow", class)?;
            tree::icon(ui, a, 0, icon, "")?;
        }
    }
    for &a in &arrows {
        let shown = ui.get(a, atoms::DISPLAY) != Ok(Value::Atom(atoms::NONE));
        if shown != want_arrows {
            tree::show(ui, a, want_arrows)?;
        }
    }
    // dots
    let holder = match dots.first() {
        Some(&d) => Some(d),
        None if want_dots => {
            let at = tree::children(ui, node).len();
            Some(tree::add(ui, node, at, "carousel-dots", "")?)
        }
        None => None,
    };
    if let Some(holder) = holder {
        let shown = ui.get(holder, atoms::DISPLAY) != Ok(Value::Atom(atoms::NONE));
        if shown != want_dots {
            tree::show(ui, holder, want_dots)?;
        }
        while tree::children(ui, holder).len() < slides.len() {
            let at = tree::children(ui, holder).len();
            tree::add(ui, holder, at, "carousel-dot", "")?;
        }
        while tree::children(ui, holder).len() > slides.len() {
            let last = *tree::children(ui, holder).last().expect("more than zero");
            ui.destroy(last)?;
        }
        let current = match ui.get(node, "index") {
            Ok(Value::Int(i)) => i.max(0) as usize,
            _ => 0,
        };
        for (i, d) in tree::children(ui, holder).to_vec().into_iter().enumerate() {
            let class = if i == current { "selected" } else { "" };
            if tree::string(ui, d, atoms::CLASS) != class {
                ui.set(d, atoms::CLASS, class)?;
            }
        }
    }
    // the lit dot: the carousel places and moves the blobs, over the dots
    if blobs.is_empty() && want_dots {
        for class in BLOB_CLASSES {
            let at = tree::children(ui, node).len();
            tree::add(ui, node, at, "carousel-blob", class)?;
        }
    }
    for &b in &blobs {
        let shown = ui.get(b, atoms::DISPLAY) != Ok(Value::Atom(atoms::NONE));
        if shown != want_dots {
            tree::show(ui, b, want_dots)?;
        }
    }
    // the slides, for screen readers: a group "Slide 2 of 5", unless the
    // app gave the slide a name of its own
    for (i, &s) in slides.iter().enumerate() {
        let name = slide_name(i, slides.len());
        let label = tree::string(ui, s, atoms::LABEL);
        if label != name && (label.is_empty() || label.starts_with("Slide ")) {
            ui.set(s, atoms::LABEL, name.as_str())?;
            if ui.context().get_set(s, atoms::ROLE).is_none() {
                ui.set(s, atoms::ROLE, "group")?;
            }
        }
    }
    Ok(())
}

/// The current slide of a carousel (from 0). `None`: not a carousel.
pub fn index(ui: &mut Ui, node: NodeId) -> Option<usize> {
    ui.with_native::<Carousel, _>(node, |c, _| c.index())
}

/// Glide to slide `index`. False: not a carousel.
pub fn go_to(ui: &mut Ui, node: NodeId, index: usize) -> bool {
    ui.with_native::<Carousel, _>(node, |c, cx| c.go(cx, index as i64, None)).is_some()
}

/// Glide to the next slide.
pub fn next(ui: &mut Ui, node: NodeId) -> bool {
    ui.with_native::<Carousel, _>(node, |c, cx| c.step_by(cx, 1)).is_some()
}

/// Glide to the slide before.
pub fn previous(ui: &mut Ui, node: NodeId) -> bool {
    ui.with_native::<Carousel, _>(node, |c, cx| c.step_by(cx, -1)).is_some()
}

/// Where the track of a carousel is, in slides (2.5: half way from slide
/// 2 to 3), and whether the slides move.
pub fn position(ui: &mut Ui, node: NodeId) -> Option<(f32, bool)> {
    ui.with_native::<Carousel, _>(node, |c, _| (c.position(), c.is_moving()))
}

/// The lit dot of a carousel now: where the track is on the dots (see
/// [`dot_progress`]), and the tail, bridge and head in local coordinates
/// with their opacity. `None`: not a carousel, or it has no dots.
pub fn indicator(ui: &mut Ui, node: NodeId) -> Option<(f32, [(Rect, f32); 3])> {
    ui.with_native::<Carousel, _>(node, |c, cx| {
        let first = c.first_dot?;
        let shape = c.shape(cx);
        Some((c.progress(), shape.map(|b| (Carousel::blob_rect(first, &b), b.opacity))))
    })
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_effect_places_the_slides() {
        // where a point of the slide's plane goes on screen (no perspective here)
        let at = |m: &Matrix, x: f32, y: f32| (m[0] * x + m[4] * y + m[12], m[1] * x + m[5] * y + m[13]);
        // slide: moved by its distance, out of view from one slide away
        let (m, o) = slide_placement(Effect::Slide, 0.25, 400.0).unwrap();
        assert_eq!((at(&m, 0.0, 0.0), o), ((100.0, 0.0), 1.0));
        assert!(slide_placement(Effect::Slide, 1.0, 400.0).is_none() && slide_placement(Effect::Slide, -1.0, 400.0).is_none());
        // fade: the one that leaves stays, the next one comes in over it
        assert_eq!(slide_placement(Effect::Fade, -0.25, 400.0), Some((matrix::IDENTITY, 1.0)));
        assert_eq!(slide_placement(Effect::Fade, 0.75, 400.0), Some((matrix::IDENTITY, 0.25)));
        assert!(slide_placement(Effect::Fade, 1.0, 400.0).is_none());
        // coverflow: the one in front is flat; the next stands to the right,
        // further back and turned to the middle; far ones fade out
        assert_eq!(slide_placement(Effect::Coverflow, 0.0, 300.0).unwrap().1, 1.0);
        let front = slide_placement(Effect::Coverflow, 0.0, 300.0).unwrap().0;
        assert_eq!(front, matrix::IDENTITY);
        let (side, o) = slide_placement(Effect::Coverflow, 1.0, 300.0).unwrap();
        assert_eq!(o, 1.0);
        // (x, z, w) of a point of the slide's plane, around its middle
        let xz = |m: &Matrix, x: f32| (m[0] * x + m[12], m[2] * x + m[14]);
        let (left, right) = (xz(&side, -150.0), xz(&side, 150.0));
        assert!(left.0 > 0.0 && right.0 > left.0, "to the right of the middle: {left:?} {right:?}");
        assert!(left.1 < right.1 && right.1 < 0.0, "behind, the edge at the middle is the far one: {left:?} {right:?}");
        let mirror = slide_placement(Effect::Coverflow, -1.0, 300.0).unwrap().0;
        assert!((xz(&mirror, 150.0).0 + left.0).abs() < 1e-3, "the left side mirrors the right one");
        assert!(slide_placement(Effect::Coverflow, 2.0, 300.0).unwrap().1 < 1.0 && slide_placement(Effect::Coverflow, 2.5, 300.0).is_none());
        // cube: the front side is in the plane; a quarter turn puts the next
        // side at the right edge, going back
        let (m, _) = slide_placement(Effect::Cube, 0.0, 200.0).unwrap();
        assert!((0..16).all(|i| (m[i] - matrix::IDENTITY[i]).abs() < 1e-4), "{m:?}");
        let (m, _) = slide_placement(Effect::Cube, 0.999, 200.0).unwrap();
        let (near, far) = (xz(&m, -100.0), xz(&m, 100.0));
        assert!((near.0 - 100.0).abs() < 1.0 && near.1.abs() < 1.0, "its left edge is the front right edge of the cube: {near:?}");
        assert!((far.0 - 100.0).abs() < 1.0 && (far.1 + 200.0).abs() < 1.0, "its right edge is at the back: {far:?}");
        assert!(slide_placement(Effect::Cube, 1.0, 200.0).is_none());
    }

    #[test]
    fn distances_wrap_only_when_the_carousel_loops() {
        assert_eq!(wrapped(4.0, 0.0, 5, false), 4.0);
        assert_eq!(wrapped(4.0, 0.0, 5, true), -1.0);
        assert_eq!(wrapped(0.0, 4.25, 5, true), 0.75);
        assert_eq!(wrapped(1.0, 7.0, 5, true), -1.0);
    }
}
