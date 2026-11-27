//! The slide of an expand or collapse.
//!
//! Below an item that opens, a gap opens from 0 to the height of its rows
//! (at most down to the bottom of the view); below one that closes, the
//! gap shuts. The rows after the item move with the gap's edge, and the
//! item's own rows show (or fade) as the edge passes them. Only the rows
//! on screen move, by a transform and an opacity.
//!
//! Many slides can run at once (two folders opened quickly, `*`, a parent
//! closed while a child still opens). Each one adds its own shift to the
//! rows after it, so they add up without a jump: a new slide starts from
//! what was drawn in the last frame. The same item opened or closed again
//! turns where it is.

use super::{ItemId, TreeView, Vis};
use crate::reuse::OVERSCAN;
use renderfi::Easing;

/// The most rows that slide away from one closing item: more than a view holds.
pub(super) const MAX_SLIDING: usize = 256;
/// The most slides at once. One more ends the oldest.
const MAX_SLIDES: usize = 24;

/// A row that was inside a closing item. It stays where it was drawn and
/// fades as the gap shuts over it.
#[derive(Clone, Copy, Debug)]
pub(super) struct Ghost {
    pub vis: Vis,
    /// Its row index when it closed (for `top` and the `odd` class).
    pub index: usize,
    /// How far below the top of the gap it was drawn.
    pub rel: f32,
    /// Its opacity when it closed (it may have been fading in).
    pub alpha: f32,
}

/// One running slide.
pub(super) struct Slide {
    pub item: ItemId,
    pub opening: bool,
    /// The item's row (checked before each use: rows move).
    pub at: usize,
    /// Opening: the rows inside the item now.
    pub count: usize,
    /// Closing: the rows that slide away.
    pub ghosts: Vec<Ghost>,
    /// The open part of the gap in pixels: from, to.
    from: f32,
    to: f32,
    /// The part of the full time this slide takes (a turn half way takes less).
    part: f64,
    /// None until the next frame starts it (it knows the clock and the CSS).
    start: Option<f64>,
    duration: f64,
    easing: Easing,
}

impl Slide {
    /// The open part of the gap at time `now`.
    pub fn gap(&self, now: f64) -> f32 {
        match self.start {
            None => self.from,
            Some(s) => {
                let t = ((now - s) / self.duration).clamp(0.0, 1.0) as f32;
                self.from + (self.to - self.from) * self.easing.apply(t)
            }
        }
    }

    fn done(&self, now: f64) -> bool {
        self.start.is_some_and(|s| now - s >= self.duration)
    }
}

/// One slide as it is drawn in a frame.
#[derive(Clone, Copy)]
struct Part {
    at: usize,
    /// Rows `[a, b)` are inside the item (closing: none, `a == b`).
    a: usize,
    b: usize,
    gap: f32,
    /// How far the rows from `b` on are moved down (up when negative).
    shift: f32,
    opening: bool,
}

/// Where the rows are drawn while slides run.
#[derive(Default)]
pub(super) struct Geo {
    parts: Vec<Part>,
    rh: f32,
}

impl Geo {
    /// How far row `i` is moved by the slides above it.
    fn shift(&self, i: usize) -> f32 {
        self.parts.iter().filter(|p| p.b <= i).map(|p| p.shift).sum()
    }

    /// How much taller than its rows the body is drawn (closing gaps).
    pub fn extra(&self) -> f32 {
        self.parts.iter().map(|p| p.shift).sum::<f32>().max(0.0)
    }

    /// Where row `i` is drawn.
    pub fn y(&self, i: usize) -> f32 {
        i as f32 * self.rh + self.shift(i)
    }

    /// The opacity of something inside the opening items around row `i`,
    /// drawn at `y`: 0 where a gap has not reached it yet.
    fn alpha(&self, i: usize, y: f32) -> f32 {
        let mut alpha = 1.0;
        for p in self.parts.iter().filter(|p| p.opening && p.a <= i && i < p.b) {
            let rel = y - (self.y(p.at) + self.rh);
            alpha *= ((p.gap - rel) / self.rh).clamp(0.0, 1.0);
        }
        alpha
    }

    /// Call `f(row, y, opacity)` for the rows of `[from, to)` drawn between
    /// `top` and `bottom` (and not hidden under a gap), in order. The work
    /// is the rows found, plus one step per slide.
    pub fn each(&self, from: usize, to: usize, top: f32, bottom: f32, mut f: impl FnMut(usize, f32, f32)) {
        let mut cuts: Vec<usize> = vec![from, to];
        cuts.extend(self.parts.iter().flat_map(|p| [p.a, p.b]).filter(|&c| c > from && c < to));
        cuts.sort_unstable();
        cuts.dedup();
        for w in cuts.windows(2) {
            let (p, q) = (w[0], w[1]);
            let cum = self.shift(p);
            let lo = (((top - cum) / self.rh).floor().max(0.0) as usize).max(p);
            let hi = (((bottom - cum) / self.rh).ceil().max(0.0) as usize).min(q);
            for i in lo..hi {
                let y = i as f32 * self.rh + cum;
                let alpha = self.alpha(i, y);
                // further rows of this stretch are deeper under the gap
                if alpha <= 0.0 {
                    break;
                }
                f(i, y, alpha);
            }
        }
    }
}

/// A row to show: its index (a closing row: the index it had), what it
/// is, whether it is a closing row, and where it is drawn.
#[derive(Clone, Copy)]
pub(super) struct Show {
    pub index: usize,
    pub vis: Vis,
    pub ghost: bool,
    pub offset: f32,
    pub alpha: f32,
}

impl TreeView {
    /// The slides as drawn at time `now`.
    pub(super) fn geometry(&self, now: f64, rh: f32) -> Geo {
        let mut parts: Vec<Part> = self
            .slides
            .iter()
            .map(|s| {
                let gap = s.gap(now);
                let (a, b) = if s.opening { (s.at + 1, s.at + 1 + s.count) } else { (s.at + 1, s.at + 1) };
                let shift = if s.opening { gap - s.count as f32 * rh } else { gap };
                Part { at: s.at, a, b, gap, shift, opening: s.opening }
            })
            .collect();
        parts.sort_by_key(|p| p.at);
        Geo { parts, rh }
    }

    /// Keep the slides in step with the rows and the clock: start new ones
    /// (with the time and curve of the CSS; `time` 0: no slide), drop the
    /// ones that ended or whose item is gone. True if any runs.
    pub(super) fn tend_slides(&mut self, now: f64, time: f64, easing: Easing) -> bool {
        if time <= 0.0 {
            self.slides.clear();
            return false;
        }
        for s in self.slides.iter_mut().filter(|s| s.start.is_none()) {
            s.start = Some(now);
            s.duration = time * s.part;
            s.easing = easing;
        }
        let mut slides = std::mem::take(&mut self.slides);
        slides.retain_mut(|s| {
            if s.done(now) {
                return false;
            }
            // the item's row: where it was, else look for it
            if self.rows.get(s.at).is_none_or(|v| v.id != s.item || v.loading) {
                match self.index_of(s.item) {
                    Some(i) => s.at = i,
                    None => return false,
                }
            }
            // the item was opened or closed since (by the app): that slide is over
            if s.opening == self.subtree_is_empty(s.at) {
                return false;
            }
            if s.opening && !self.inside_is(s.at, s.count) {
                s.count = self.subtree(s.at).1 - s.at - 1;
            }
            true
        });
        self.slides = slides;
        !self.slides.is_empty()
    }

    /// True if exactly `count` rows below row `at` are inside its item.
    fn inside_is(&self, at: usize, count: usize) -> bool {
        let d = self.rows[at].depth;
        let end = at + 1 + count;
        end <= self.rows.len() && (count == 0 || self.rows[end - 1].depth > d) && self.rows.get(end).is_none_or(|v| v.depth <= d)
    }

    fn subtree_is_empty(&self, at: usize) -> bool {
        self.rows.get(at + 1).is_none_or(|v| v.depth <= self.rows[at].depth)
    }

    /// The rows to show between `top` and `bottom` while slides run: the
    /// rows where they are drawn, and the closing rows.
    pub(super) fn shown_sliding(&self, geo: &Geo, top: f32, bottom: f32, out: &mut Vec<Show>) {
        let rh = geo.rh;
        geo.each(0, self.rows.len(), top, bottom, |i, y, alpha| {
            out.push(Show { index: i, vis: self.rows[i], ghost: false, offset: y - i as f32 * rh, alpha });
        });
        for (s, p) in self.slides.iter().filter(|s| !s.opening).map(|s| (s, geo.parts.iter().find(|p| p.at == s.at && !p.opening))) {
            let Some(p) = p else { continue };
            let base = geo.y(s.at) + rh;
            for g in &s.ghosts {
                let y = base + g.rel;
                if y + rh <= top || y >= bottom || !self.model.contains(g.vis.id) {
                    continue;
                }
                let alpha = g.alpha * ((p.gap - g.rel) / rh).clamp(0.0, 1.0) * geo.alpha(s.at, y);
                if alpha > 0.0 {
                    out.push(Show { index: g.index, vis: g.vis, ghost: true, offset: y - g.index as f32 * rh, alpha });
                }
            }
        }
    }

    /// Open (put the rows `below` in) or close (take the rows out) the
    /// item of row `at`, and start the slide that shows it. The slide
    /// starts from what the last frame drew.
    pub(super) fn splice_toggle(&mut self, at: usize, opening: bool, below: Vec<Vis>) {
        let (a, b) = self.subtree(at);
        let slide = self.capture(at, a, b, opening, below.len());
        let delta = below.len() as isize - (b - a) as isize;
        self.rows.splice(a..b, below);
        // the other slides follow the rows
        self.slides.retain_mut(|s| {
            if s.at >= a && s.at < b {
                return false;
            }
            if s.at >= b {
                s.at = (s.at as isize + delta) as usize;
            } else if s.opening && s.at < at && at <= s.at + s.count {
                s.count = (s.count as isize + delta) as usize;
            }
            true
        });
        if let Some(s) = slide {
            if self.slides.len() >= MAX_SLIDES {
                self.slides.remove(0);
            }
            self.slides.push(s);
        }
        self.stale = true;
    }

    /// The slide for a toggle of row `at` (rows `[a, b)` inside it now,
    /// `added` rows inside it after an open), from the picture of the last
    /// frame. The item's own running slide ends here. None: nothing on
    /// screen would move.
    fn capture(&mut self, at: usize, a: usize, b: usize, opening: bool, added: usize) -> Option<Slide> {
        let item = self.rows[at].id;
        let rh = self.metrics.0;
        let own = self.slides.iter().position(|s| s.item == item);
        if !self.animate || rh <= 0.0 || self.view_h <= 0.0 {
            if let Some(k) = own {
                self.slides.remove(k);
            }
            return None;
        }
        let geo = self.geometry(self.clock, rh);
        let top = geo.y(at) + rh;
        let (sy, bottom) = (self.scroll_seen, self.scroll_seen + self.view_h);
        let own = own.map(|k| self.slides.remove(k));
        // the item below the view, or its gap above it: nothing on screen slides
        if top - rh >= bottom || top < sy {
            return None;
        }
        // the gap is at most as tall as the view below the item
        let cap = (bottom - top).max(0.0) + rh;
        let (from, to, full, ghosts) = if opening {
            let full = (added as f32 * rh).min(cap);
            let from = own.filter(|s| !s.opening).map_or(0.0, |s| s.gap(self.clock)).min(full);
            (from, full, full, Vec::new())
        } else {
            let drawn = (geo.y(b) - top).clamp(0.0, cap);
            let mut ghosts = Vec::new();
            geo.each(a, b, sy - OVERSCAN as f32 * rh, top + cap, |i, y, alpha| {
                if ghosts.len() < MAX_SLIDING {
                    ghosts.push(Ghost { vis: self.rows[i], index: i, rel: y - top, alpha });
                }
            });
            // closing rows of items inside it slide away with it
            for s in self.slides.iter().filter(|s| !s.opening && s.at >= a && s.at < b) {
                let gap = s.gap(self.clock);
                let base = geo.y(s.at) + rh;
                for g in &s.ghosts {
                    let alpha = g.alpha * ((gap - g.rel) / rh).clamp(0.0, 1.0);
                    let rel = base + g.rel - top;
                    if alpha > 0.0 && rel < cap && ghosts.len() < MAX_SLIDING {
                        ghosts.push(Ghost { rel, alpha, ..*g });
                    }
                }
            }
            (drawn, 0.0, ((b - a) as f32 * rh).min(cap), ghosts)
        };
        if full <= 0.0 || (from - to).abs() < 0.5 {
            return None;
        }
        let part = f64::from(((to - from).abs() / full).clamp(0.05, 1.0));
        Some(Slide { item, opening, at, count: if opening { added } else { 0 }, ghosts, from, to, part, start: None, duration: 0.0, easing: Easing::Linear })
    }
}
