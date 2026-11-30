//! `canvas` nodes: vector drawings the app makes in code (curves, graphs,
//! audio waveforms, grids).
//!
//! A [`Drawing`] is a list of [`DrawCommand`]s, like a 2D canvas API: path
//! commands build the current path, `Fill` and `Stroke` draw it and start a
//! new one. The same list is the C API (`rfSetDrawing`), so every binding
//! draws the same way. Coordinates are logical pixels from the top left of
//! the canvas's content box; drawing is clipped to that box.
//!
//! ```
//! # use renderfi::canvas::Drawing;
//! let mut d = Drawing::new();
//! d.move_to(0.0, 40.0);
//! d.cubic_to(30.0, 40.0, 50.0, 0.0, 100.0, 0.0);
//! d.stroke(0xFF4A8CFF, 2.0);
//! ```

use rf_render::{DisplayList, FillRule, LineCap, LineJoin, Paint, Path, PathVerb, Rect, StrokeStyle};
use std::sync::Arc;

/// One command. `Fill` and `Stroke` draw the path made since the last one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DrawCommand {
    MoveTo(f32, f32),
    LineTo(f32, f32),
    QuadTo(f32, f32, f32, f32),
    CubicTo(f32, f32, f32, f32, f32, f32),
    Close,
    /// Fill the path (non-zero rule). Straight alpha 0xAARRGGBB.
    Fill(u32),
    /// Stroke the path: color, width (round joins and caps).
    Stroke(u32, f32),
    /// Fill a rectangle: x, y, width, height, corner radius, color. Not
    /// part of the path. The renderers draw it as a plain box (one GPU
    /// instance, no path to rasterize), so thousands are cheap.
    FillRect(f32, f32, f32, f32, f32, u32),
}

/// A drawing: commands, and the paths made from them (built once).
#[derive(Clone, Debug, Default)]
pub struct Drawing {
    commands: Vec<DrawCommand>,
}

impl Drawing {
    pub fn new() -> Drawing {
        Drawing::default()
    }

    pub fn from_commands(commands: Vec<DrawCommand>) -> Drawing {
        Drawing { commands }
    }

    pub fn commands(&self) -> &[DrawCommand] {
        &self.commands
    }

    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.commands.push(DrawCommand::MoveTo(x, y));
        self
    }
    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.commands.push(DrawCommand::LineTo(x, y));
        self
    }
    pub fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) -> &mut Self {
        self.commands.push(DrawCommand::QuadTo(cx, cy, x, y));
        self
    }
    pub fn cubic_to(&mut self, c1x: f32, c1y: f32, c2x: f32, c2y: f32, x: f32, y: f32) -> &mut Self {
        self.commands.push(DrawCommand::CubicTo(c1x, c1y, c2x, c2y, x, y));
        self
    }
    pub fn close(&mut self) -> &mut Self {
        self.commands.push(DrawCommand::Close);
        self
    }
    /// A rectangle as a closed subpath.
    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32) -> &mut Self {
        self.move_to(x, y).line_to(x + w, y).line_to(x + w, y + h).line_to(x, y + h).close()
    }
    /// A line through the points (an open subpath).
    pub fn polyline(&mut self, points: &[(f32, f32)]) -> &mut Self {
        for (i, &(x, y)) in points.iter().enumerate() {
            if i == 0 { self.move_to(x, y) } else { self.line_to(x, y) };
        }
        self
    }
    /// Fill a rectangle now (it does not touch the current path). Cheap:
    /// use it for many boxes (bars, flame charts, cells).
    pub fn fill_rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: u32) -> &mut Self {
        self.fill_round_rect(x, y, w, h, 0.0, color)
    }
    /// Like [`Drawing::fill_rect`], with rounded corners.
    pub fn fill_round_rect(&mut self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: u32) -> &mut Self {
        self.commands.push(DrawCommand::FillRect(x, y, w, h, radius, color));
        self
    }
    pub fn fill(&mut self, color: u32) -> &mut Self {
        self.commands.push(DrawCommand::Fill(color));
        self
    }
    pub fn stroke(&mut self, color: u32, width: f32) -> &mut Self {
        self.commands.push(DrawCommand::Stroke(color, width));
        self
    }
}

/// A drawing turned into display-list paths (done once per `set_drawing`).
#[derive(Debug)]
pub(crate) struct Prepared {
    items: Vec<Item>,
    /// The items as display-list commands at 0,0 with full opacity: frames
    /// share this list (`Cmd::List`) instead of making the commands again.
    list: Arc<DisplayList>,
}

impl Prepared {
    /// For memory reports: the items, and the list when its address is not in `seen`.
    pub(crate) fn memory(&self, seen: &mut rf_util::FastSet<usize>) -> usize {
        let mut bytes = size_of::<Prepared>() + self.items.capacity() * size_of::<Item>();
        if seen.insert(Arc::as_ptr(&self.list) as usize) {
            bytes += self.list.heap_bytes(seen);
        }
        bytes
    }
}

#[derive(Debug)]
enum Item {
    /// A path with its fill color or its stroke (color, width).
    Path(Arc<Path>, Option<u32>, Option<(u32, f32)>),
    /// A plain box: rect, corner radius, color.
    Rect(Rect, f32, u32),
}

impl Item {
    /// The same shape drawn the same way: the very same path (as
    /// [`Prepared::replacing`] gives for equal points), or a box with the
    /// same numbers (by their bits).
    fn same(&self, o: &Item) -> bool {
        let stroke = |s: &Option<(u32, f32)>| s.map(|(c, w)| (c, w.to_bits()));
        match (self, o) {
            (Item::Path(a, af, a_stroke), Item::Path(b, bf, b_stroke)) => Arc::ptr_eq(a, b) && af == bf && stroke(a_stroke) == stroke(b_stroke),
            (Item::Rect(a, ar, ac), Item::Rect(b, br, bc)) => [a.x, a.y, a.width, a.height, *ar].map(f32::to_bits) == [b.x, b.y, b.width, b.height, *br].map(f32::to_bits) && ac == bc,
            _ => false,
        }
    }
}

impl Prepared {
    /// True when `self`, made by [`Prepared::replacing`] with `old` as the
    /// drawing before, draws what `old` draws: the same items in the same
    /// order. Then `old` can stay, and nothing is painted again.
    pub(crate) fn same_as(&self, old: &Prepared) -> bool {
        self.items.len() == old.items.len() && self.items.iter().zip(&old.items).all(|(a, b)| a.same(b))
    }

    /// `volatile`: the app updates this drawing often, so backends should
    /// not keep its shapes (see `Path::set_volatile`).
    pub(crate) fn new(d: &Drawing, volatile: bool) -> Prepared {
        Prepared::replacing(d, volatile, None)
    }

    /// Like [`Prepared::new`], for a drawing that takes the place of `old`:
    /// a path with the same points as the path at its place in `old` (the
    /// grid of a live chart, an axis) is that path again. So its sprites,
    /// and its GPU instances, stay what they were.
    pub(crate) fn replacing(d: &Drawing, volatile: bool, old: Option<&Prepared>) -> Prepared {
        let mut before = old.map(|o| o.items.iter().filter_map(|i| if let Item::Path(p, ..) = i { Some(p) } else { None })).into_iter().flatten();
        let mut last_old: Option<&Arc<Path>> = None;
        let mut items = Vec::new();
        let mut verbs: Vec<PathVerb> = Vec::new();
        let mut path: Option<Arc<Path>> = None;
        for c in &d.commands {
            let v = match *c {
                DrawCommand::MoveTo(x, y) => PathVerb::MoveTo(x, y),
                DrawCommand::LineTo(x, y) => PathVerb::LineTo(x, y),
                DrawCommand::QuadTo(a, b, x, y) => PathVerb::QuadTo(a, b, x, y),
                DrawCommand::CubicTo(a, b, c, e, x, y) => PathVerb::CubicTo(a, b, c, e, x, y),
                DrawCommand::Close => PathVerb::Close,
                DrawCommand::FillRect(x, y, w, h, radius, color) => {
                    items.push(Item::Rect(Rect::new(x, y, w, h), radius, color));
                    continue;
                }
                DrawCommand::Fill(_) | DrawCommand::Stroke(..) => {
                    // the path made since the last fill/stroke; a fill then a
                    // stroke of the same path share it
                    if !verbs.is_empty() {
                        // the next path of the old drawing (one shared by a fill and a stroke counts once)
                        let mut same = None;
                        for o in before.by_ref() {
                            if last_old.is_some_and(|l| Arc::ptr_eq(l, o)) {
                                continue;
                            }
                            last_old = Some(o);
                            same = (o.verbs == verbs).then(|| o.clone());
                            break;
                        }
                        path = Some(same.unwrap_or_else(|| {
                            let mut p = Path::new(std::mem::take(&mut verbs));
                            p.set_volatile(volatile);
                            Arc::new(p)
                        }));
                        verbs.clear();
                    }
                    if let Some(p) = &path {
                        items.push(match *c {
                            DrawCommand::Fill(color) => Item::Path(p.clone(), Some(color), None),
                            DrawCommand::Stroke(color, w) => Item::Path(p.clone(), None, Some((color, w))),
                            _ => unreachable!(),
                        });
                    }
                    continue;
                }
            };
            if verbs.is_empty() {
                path = None; // a new path after drawing the last one
            }
            verbs.push(v);
        }
        let mut p = Prepared { items, list: Arc::default() };
        let mut list = DisplayList::new();
        p.draw_with(&mut list, rf_render::IDENTITY, 1.0);
        p.list = Arc::new(list);
        p
    }

    /// Draw into `dl`, at the top left of `content`, clipped to it.
    pub(crate) fn draw(&self, dl: &mut DisplayList, content: Rect, opacity: f32) {
        if self.items.is_empty() || content.width <= 0.0 || content.height <= 0.0 {
            return;
        }
        dl.push_clip(content, 0.0);
        if opacity >= 1.0 {
            dl.list(self.list.clone(), (content.x, content.y));
        } else {
            self.draw_with(dl, [1.0, 0.0, 0.0, 1.0, content.x, content.y], opacity);
        }
        dl.pop_clip();
    }

    /// Draw into `dl` through the transform `t` (not clipped).
    pub(crate) fn draw_with(&self, dl: &mut DisplayList, t: rf_render::Transform, opacity: f32) {
        let fade = |c: u32| {
            let a = ((c >> 24) as f32 * opacity).round() as u32;
            (a.min(255) << 24) | (c & 0x00FF_FFFF)
        };
        for item in &self.items {
            let (path, fill, stroke) = match item {
                Item::Path(path, fill, stroke) => (path, fill, stroke),
                // a box stays a box under a move and a scale
                Item::Rect(r, radius, color) if t[1] == 0.0 && t[2] == 0.0 && t[0] > 0.0 && t[3] > 0.0 => {
                    let rect = Rect::new(t[4] + r.x * t[0], t[5] + r.y * t[3], r.width * t[0], r.height * t[3]);
                    dl.rect(rect, *radius * t[0].min(t[3]), rf_render::Fill::Solid(fade(*color)));
                    continue;
                }
                // turned or sheared: draw it as a path
                Item::Rect(r, _, color) => {
                    use PathVerb::{Close, LineTo, MoveTo};
                    let (x1, y1) = (r.x + r.width, r.y + r.height);
                    let path = Arc::new(Path::new(vec![MoveTo(r.x, r.y), LineTo(x1, r.y), LineTo(x1, y1), LineTo(r.x, y1), Close]));
                    dl.path(path, t, Some((Paint::Solid(fade(*color)), FillRule::NonZero)), None);
                    continue;
                }
            };
            let fill = fill.map(|c| (Paint::Solid(fade(c)), FillRule::NonZero));
            let stroke = stroke.map(|(c, w)| {
                let style = StrokeStyle { width: w, cap: LineCap::Round, join: LineJoin::Round, miter_limit: 4.0, dash: Arc::from([]), dash_offset: 0.0 };
                (Paint::Solid(fade(c)), style)
            });
            dl.path(path.clone(), t, fill, stroke);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fill_and_stroke_share_a_path_and_new_paths_start_after_drawing() {
        let mut d = Drawing::new();
        d.rect(0.0, 0.0, 10.0, 10.0).fill(0xFF00_0000).stroke(0xFFFF_FFFF, 1.0);
        d.polyline(&[(0.0, 0.0), (5.0, 5.0)]).stroke(0xFFFF_0000, 2.0);
        d.fill_rect(1.0, 2.0, 3.0, 4.0, 0xFF12_3456); // a plain box, no path
        let p = Prepared::new(&d, false);
        assert_eq!(p.items.len(), 4);
        let path = |i: usize| match &p.items[i] {
            Item::Path(path, ..) => path,
            Item::Rect(..) => panic!("item {i} is a box"),
        };
        assert!(Arc::ptr_eq(path(0), path(1)));
        assert!(!Arc::ptr_eq(path(1), path(2)));
        assert_eq!(path(2).verbs.len(), 2);
        assert!(matches!(p.items[3], Item::Rect(r, 0.0, 0xFF12_3456) if r == Rect::new(1.0, 2.0, 3.0, 4.0)));
        let mut dl = DisplayList::new();
        p.draw(&mut dl, Rect::new(10.0, 20.0, 100.0, 100.0), 1.0);
        // the drawing is one nested list in the frame: look inside it
        assert!(dl.flatten().cmds.iter().any(|c| matches!(c, rf_render::Cmd::Rect { rect, .. } if *rect == Rect::new(11.0, 22.0, 3.0, 4.0))));
    }

    #[test]
    fn a_new_drawing_keeps_the_paths_that_did_not_change() {
        let grid = |d: &mut Drawing| {
            d.move_to(0.0, 10.0).line_to(100.0, 10.0).stroke(0xFF33_3333, 1.0);
        };
        let mut a = Drawing::new();
        grid(&mut a);
        a.polyline(&[(0.0, 0.0), (5.0, 5.0)]).stroke(0xFFFF_0000, 2.0);
        let mut b = Drawing::new();
        grid(&mut b);
        b.polyline(&[(0.0, 1.0), (5.0, 6.0)]).stroke(0xFFFF_0000, 2.0);
        let old = Prepared::new(&a, true);
        let new = Prepared::replacing(&b, true, Some(&old));
        let path = |p: &Prepared, i: usize| match &p.items[i] {
            Item::Path(path, ..) => path.clone(),
            Item::Rect(..) => panic!("item {i} is a box"),
        };
        assert!(Arc::ptr_eq(&path(&old, 0), &path(&new, 0)), "the grid line is the same path");
        assert!(!Arc::ptr_eq(&path(&old, 1), &path(&new, 1)), "the line that moved is new");
        assert_eq!(path(&new, 1).verbs[0], PathVerb::MoveTo(0.0, 1.0));
    }
}
