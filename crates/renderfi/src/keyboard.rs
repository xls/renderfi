//! The keyboard on the screen of a phone or a tablet, as a browser handles
//! it: the layout stays as it is (the keyboard covers a part of the
//! window), and the focused field scrolls above the keyboard.
//!
//! - The host tells where the keyboard is and how it slides there
//!   ([`CssEnv::keyboard`], [`CssEnv::keyboard_slide`], `Ui::set_css_env`).
//!   While it slides, `env(keyboard-inset-*)` follows it frame by frame.
//! - When the keyboard shows or changes its height, and when the focus
//!   moves while it is up, the scroll containers around the focused node
//!   scroll it above the keyboard's top, with [`KEYBOARD_MARGIN`] below it
//!   (or its `scroll-margin-bottom` when larger), with the keyboard's own
//!   time and curve. Nothing moves when it is in view already. This is
//!   decided against the layout at the end of the slide (gap 609): a box
//!   with `bottom: env(keyboard-inset-height)` lifts its field by itself.
//!   Only scroll containers move the field; a fixed box moves only by its
//!   own `env()`.
//! - A field low in a short page cannot scroll up: the scroll container
//!   that the keyboard covers gets room past its end (as iOS Safari does).
//!   When the keyboard hides, that container scrolls back with the
//!   keyboard's slide and the room goes as it does: nothing jumps.
//!   Other scrolls stay where they are, as in a browser.

use crate::animate::{Easing, TransitionTiming};
use crate::{CssEnv, KeyboardSlide, NodeId, Ui};

/// Pixels between the bottom of the focused field and the keyboard's top.
pub const KEYBOARD_MARGIN: f32 = 12.0;

/// A box that slides from `from` to `to` (x, y, width, height); `None` is
/// no keyboard.
#[derive(Clone, Copy, Debug)]
struct Slide {
    from: Option<[f32; 4]>,
    to: Option<[f32; 4]>,
    start: f64,
    timing: TransitionTiming,
}

impl Slide {
    /// The box at `now`, and whether the slide is over.
    fn at(&self, now: f64) -> (Option<[f32; 4]>, bool) {
        let (p, ended) = self.timing.progress(now - self.start);
        if ended {
            return (self.to, true);
        }
        // a keyboard that comes or goes slides in from the bottom edge of
        // the box it has at the other end
        let gone = |r: [f32; 4]| [r[0], r[1] + r[3], r[2], 0.0];
        let (a, b) = match (self.from, self.to) {
            (Some(a), Some(b)) => (a, b),
            (None, Some(b)) => (gone(b), b),
            (Some(a), None) => (a, gone(a)),
            (None, None) => return (None, true),
        };
        let r: [f32; 4] = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * p);
        (Some(r), false)
    }
}

/// The keyboard's state in a `Ui`.
#[derive(Default)]
pub(crate) struct Keyboard {
    /// What the host set last ([`Ui::css_env`]).
    pub target: CssEnv,
    /// The box slides (env(keyboard-inset-*) on its way).
    slide: Option<Slide>,
    /// The keyboard came, went or changed: at the next layout the focused
    /// node scrolls above it (or the room of a short page goes), with this
    /// timing from this time on (`None`: a plain smooth scroll).
    changed: Option<Option<(TransitionTiming, f64)>>,
    /// The focused node when the focused node was last shown above the keyboard.
    shown_for: Option<NodeId>,
    /// This layout has the keyboard where its slide ends (gap 609): the
    /// scroll is decided against it, then the slide's box comes back.
    ahead: bool,
}

/// The timing of a slide (`None`: it jumps).
fn timing(slide: KeyboardSlide) -> Option<TransitionTiming> {
    if slide.seconds.is_nan() || slide.seconds <= 0.0 {
        return None;
    }
    let c = if slide.curve == [0.0; 4] { KeyboardSlide::EASE_OUT } else { slide.curve };
    Some(TransitionTiming { duration: f64::from(slide.seconds), delay: 0.0, easing: Easing::CubicBezier(c[0], c[1], c[2], c[3]) })
}

impl Ui {
    /// `Ui::set_css_env`: a new keyboard box starts its slide.
    pub(crate) fn keyboard_env(&mut self, env: CssEnv) {
        let old = self.keyboard.target;
        if env == old {
            return;
        }
        self.keyboard.target = env;
        if env.keyboard != old.keyboard {
            let timing = timing(env.keyboard_slide).filter(|_| !self.reduced_motion());
            let now = self.now();
            // (from where it shows now: a slide may be on its way)
            let from = self.keyboard.slide.map_or(old.keyboard, |s| s.at(now).0);
            self.keyboard.slide = timing.map(|timing| Slide { from, to: env.keyboard, start: now, timing });
            self.keyboard.changed = Some(timing.map(|t| (t, now)));
        }
        self.keyboard_show(self.now());
    }

    /// Give the styles the keyboard's box at `now`.
    fn keyboard_show(&mut self, now: f64) {
        let shown = match self.keyboard.slide {
            Some(s) => {
                let (r, ended) = s.at(now);
                if ended {
                    self.keyboard.slide = None;
                }
                r
            }
            None => self.keyboard.target.keyboard,
        };
        // (the styles read where it is, not how it moves)
        self.frame.set_css_env(CssEnv { keyboard: shown, keyboard_slide: KeyboardSlide::default(), ..self.keyboard.target });
    }

    /// Before the styles of an update: the box of a sliding keyboard.
    pub(crate) fn keyboard_tick(&mut self) {
        // (the layout at the end of the slide keeps the box of the end)
        if self.keyboard.slide.is_some() && !self.keyboard.ahead {
            self.keyboard_show(self.now());
        }
    }

    /// True while the keyboard slides.
    pub(crate) fn keyboard_sliding(&self) -> bool {
        self.keyboard.slide.is_some()
    }

    /// The top of the keyboard on the screen where it comes to rest, in
    /// window coordinates; `None` while there is none. The focused node
    /// is kept above it.
    pub fn keyboard_top(&self) -> Option<f32> {
        self.keyboard.target.keyboard.filter(|r| r[3] > 0.0).map(|r| r[1])
    }

    /// The layout of this pass is the one at the end of the keyboard's
    /// slide, only for deciding the scroll (no scroll offset is clamped to it).
    pub(crate) fn keyboard_ahead(&self) -> bool {
        self.keyboard.ahead
    }

    /// After a layout: the focused node above the keyboard, when the
    /// keyboard came or changed, or the focus moved while it is up; the
    /// room of a short page goes with a keyboard that hides. True: lay
    /// out again (see below).
    ///
    /// The scroll is decided against the layout at the end of the slide,
    /// where `env(keyboard-inset-*)` has its final value: a field in a box
    /// that stands on the keyboard (`bottom: env(keyboard-inset-height)`)
    /// is lifted by that box, and must not be scrolled as well (gap 609).
    /// When the keyboard starts to slide and styles read `env()`, this
    /// pass lays out once with the final box, decides, and lays out again
    /// with the box of this frame.
    pub(crate) fn keyboard_after_layout(&mut self) -> bool {
        let sliding = matches!(self.keyboard.changed, Some(Some(_))) && self.keyboard.slide.is_some();
        let wanted = self.input.focused.is_some() || self.frame.keyboard_room.is_some();
        if sliding && !self.keyboard.ahead && wanted && self.frame.reads_env() {
            self.keyboard.ahead = true;
            self.frame.set_css_env(CssEnv { keyboard_slide: KeyboardSlide::default(), ..self.keyboard.target });
            return true;
        }
        let ahead = std::mem::take(&mut self.keyboard.ahead);
        let changed = self.keyboard.changed.take();
        let focus = self.input.focused;
        match self.keyboard_top() {
            Some(top) => {
                if changed.is_some() || focus != self.keyboard.shown_for {
                    self.keyboard.shown_for = focus;
                    if let Some(f) = focus {
                        self.scroll_above_keyboard(f, top, changed.flatten());
                    }
                }
            }
            None => {
                self.keyboard.shown_for = None;
                if let Some(timing) = changed {
                    self.keyboard_room_back(timing);
                }
            }
        }
        if changed.is_some() {
            // the scroll shows its place of this frame now: it starts in
            // the same frame as the keyboard's slide
            self.scroll_tick();
        }
        if self.frame.keyboard_room.is_some() {
            self.keyboard_room_follow();
        }
        if ahead {
            // back to the box of this frame
            self.keyboard_show(self.now());
        }
        ahead
    }
}
