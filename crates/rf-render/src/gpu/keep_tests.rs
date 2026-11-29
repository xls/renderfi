//! Random tests of `keep.rs`: a builder that keeps instances makes the
//! same frames as one that keeps nothing, and its changed ranges and its
//! damage hold what differs from the frame before.
//!
//! `RF_SEED` and `RF_CASES` set the seed and the number of cases.

use super::tests::{fonts, text};
use super::*;
use crate::damage::PixelRect;
use crate::styled::{BoxShadow, Radii, ShadowCut};
use crate::{FillRule, Path, PathVerb};
use rf_util::Rng;
use std::sync::Arc;

fn env_number(name: &str, default: u64) -> u64 {
    rf_util::env::number(name).unwrap_or(default)
}

/// One thing in a piece: a command, or another piece with an offset.
#[derive(Clone)]
enum Item {
    Cmd(Cmd),
    Child(usize, (f32, f32)),
}

/// A piece of a display list: its list is made again only when the piece
/// or a piece inside it changed, as the kept pieces of a UI are.
struct Piece {
    items: Vec<Item>,
    list: Option<Arc<DisplayList>>,
    children: Vec<usize>,
}

struct Scene {
    pieces: Vec<Piece>,
    font: rf_text::FontId,
    fonts: FontCollection,
    paths: Vec<Arc<Path>>,
}

impl Scene {
    fn color(r: &mut Rng) -> u32 {
        *r.pick(&[0xFF20_4060, 0xFFE0_A030, 0x8030_90F0, 0xFFFF_FFFF, 0xFF10_1010, 0x40FF_0000])
    }

    fn place(r: &mut Rng) -> Rect {
        Rect::new(r.below(380) as f32 + if r.one_in(4) { 0.5 } else { 0.0 }, r.below(280) as f32, 4.0 + r.below(90) as f32, 4.0 + r.below(60) as f32)
    }

    /// Some commands that draw, with their clips and transforms closed.
    fn commands(&self, r: &mut Rng, into: &mut Vec<Item>) {
        let rect = Self::place(r);
        let mut dl = DisplayList::new();
        match r.below(12) {
            0 | 1 => dl.rect(rect, r.below(8) as f32, Fill::Solid(Self::color(r))),
            2 => {
                // a fill and its border: one instance
                let radius = r.below(6) as f32;
                dl.rect(rect, radius, Fill::VerticalGradient(Self::color(r), Self::color(r)));
                dl.border(rect, radius, 1.0 + r.below(3) as f32, Self::color(r));
            }
            3 | 4 => {
                let words = ["kept", "pieces", "of a frame", "Row 17", "x"];
                dl.cmds.push(Cmd::Glyphs { color: Self::color(r), glyphs: text(&self.fonts, self.font, r.pick(&words), rect.x, rect.y + 12.0, 11.0 + r.below(3) as f32), render: Default::default() });
            }
            5 => dl.path(r.pick(&self.paths).clone(), [1.0, 0.0, 0.0, 1.0, rect.x, rect.y], Some((Paint::Solid(Self::color(r)), FillRule::NonZero)), None),
            6 => dl.shadow(rect, 4.0, 2.0 + r.below(6) as f32, Self::color(r)),
            7 => dl.cmds.push(Cmd::BoxShadow(Box::new(BoxShadow { rect, radii: Radii::uniform(3.0), blur: 1.0 + r.below(5) as f32, color: Self::color(r), cut: ShadowCut::None }))),
            8 => {
                // a clip around some shapes
                dl.push_clip(rect, if r.one_in(3) { 6.0 } else { 0.0 });
                dl.rect(Rect::new(rect.x - 5.0, rect.y - 5.0, 40.0, 30.0), 3.0, Fill::Solid(Self::color(r)));
                dl.border(Rect::new(rect.x + 2.0, rect.y + 2.0, 30.0, 20.0), 0.0, 1.0, Self::color(r));
                dl.pop_clip();
            }
            9 => {
                // a transform that turns, one that only moves, one that animates
                let (t, animating) = match r.below(3) {
                    0 => ([0.8, 0.6, -0.6, 0.8, rect.x, rect.y], false),
                    1 => ([1.0, 0.0, 0.0, 1.0, 7.0, 3.0], false),
                    _ => ([1.2, 0.0, 0.0, 1.2, rect.x, rect.y], true),
                };
                dl.cmds.push(Cmd::PushTransform { transform: t, animating });
                dl.rect(Rect::new(0.0, 0.0, 30.0, 20.0), 2.0, Fill::Solid(Self::color(r)));
                dl.cmds.push(Cmd::Glyphs { color: Self::color(r), glyphs: text(&self.fonts, self.font, "turn", 2.0, 14.0, 12.0), render: Default::default() });
                dl.cmds.push(Cmd::PopTransform);
            }
            _ => {
                let mut b = crate::styled::StyledBox::new(rect);
                b.radii = Radii::uniform(4.0);
                b.fill = crate::styled::BoxFill::Linear { from: (rect.x, rect.y), to: (rect.x, rect.y + rect.height), stops: vec![(0.0, Self::color(r)), (1.0, Self::color(r))].into(), repeating: false };
                dl.cmds.push(Cmd::StyledBox(Box::new(b)));
            }
        }
        into.extend(dl.cmds.into_iter().map(Item::Cmd));
    }

    fn new(r: &mut Rng) -> Scene {
        let (fonts, font) = fonts();
        let paths = (0..3).map(|k| Arc::new(Path::new(vec![PathVerb::MoveTo(0.0, 0.0), PathVerb::LineTo(14.0 + k as f32 * 4.0, 0.0), PathVerb::LineTo(7.0, 12.0), PathVerb::Close]))).collect();
        let mut scene = Scene { pieces: Vec::new(), font, fonts, paths };
        // piece 0 is the frame's list; every other piece is inside one before it
        scene.pieces.push(Piece { items: Vec::new(), list: None, children: Vec::new() });
        for i in 1..14 {
            let mut items = Vec::new();
            for _ in 0..1 + r.below(5) {
                scene.commands(r, &mut items);
            }
            scene.pieces.push(Piece { items, list: None, children: Vec::new() });
            let parent = r.below(i);
            let offset = if r.one_in(3) { (r.below(40) as f32, r.below(30) as f32) } else { (0.0, 0.0) };
            let at = r.below(scene.pieces[parent].items.len() + 1);
            scene.pieces[parent].items.insert(at, Item::Child(i, offset));
            scene.pieces[parent].children.push(i);
        }
        scene
    }

    /// Piece `i` and the pieces around it are made again for the next list.
    fn touch(&mut self, i: usize) {
        self.pieces[i].list = None;
        if let Some(parent) = (0..self.pieces.len()).find(|&p| self.pieces[p].children.contains(&i)) {
            self.touch(parent);
        }
    }

    /// Change something at random.
    fn change(&mut self, r: &mut Rng) {
        let i = r.below(self.pieces.len());
        let len = self.pieces[i].items.len();
        match r.below(6) {
            // new commands, at a place between whole groups (the end is always one)
            0 | 1 => {
                let mut items = Vec::new();
                self.commands(r, &mut items);
                self.pieces[i].items.extend(items);
            }
            // a piece moves
            2 => {
                if let Some(Item::Child(_, offset)) = self.pieces[i].items.iter_mut().find(|item| matches!(item, Item::Child(..))) {
                    *offset = (r.below(40) as f32, r.below(30) as f32);
                }
            }
            // a color changes, or a rectangle moves
            3 | 4 if len > 0 => {
                let at = r.below(len);
                match &mut self.pieces[i].items[at] {
                    Item::Cmd(Cmd::Rect { fill, .. }) => *fill = Fill::Solid(Self::color(r)),
                    Item::Cmd(Cmd::Glyphs { color, .. }) => *color = Self::color(r),
                    Item::Cmd(Cmd::Shadow { rect, .. }) => rect.x += 3.0,
                    _ => return,
                }
            }
            // the commands of a piece go (not the frame's list, not the pieces inside)
            _ if i > 0 => self.pieces[i].items.retain(|item| matches!(item, Item::Child(..))),
            _ => return,
        }
        self.touch(i);
    }

    fn list(&mut self, i: usize) -> Arc<DisplayList> {
        if let Some(list) = &self.pieces[i].list {
            return list.clone();
        }
        let items = self.pieces[i].items.clone();
        let mut cmds = Vec::new();
        for item in items {
            cmds.push(match item {
                Item::Cmd(c) => c,
                Item::Child(child, offset) => Cmd::List { list: self.list(child), offset },
            });
        }
        let list = Arc::new(DisplayList { cmds });
        self.pieces[i].list = Some(list.clone());
        list
    }
}

/// What a backend reads of a frame, with the atlas regions to upload.
fn compare(case: &str, kept: &Builder, full: &Builder) {
    let (a, b) = (kept.frame(), full.frame());
    assert_eq!(a.instances.len(), b.instances.len(), "{case}: number of instances");
    for (i, (x, y)) in a.instances.iter().zip(b.instances).enumerate() {
        assert_eq!(as_bytes(std::slice::from_ref(x)), as_bytes(std::slice::from_ref(y)), "{case}: instance {i}: {x:?} against {y:?}");
    }
    assert_eq!(as_bytes(a.clips), as_bytes(b.clips), "{case}: clip table");
    assert_eq!(a.batches, b.batches, "{case}: batches");
    assert_eq!(a.steps, b.steps, "{case}: steps");
    assert_eq!(a.layers, b.layers, "{case}: pool textures");
    let dirty = |b: &Builder| b.atlas().pages().iter().map(|p| p.dirty()).collect::<Vec<_>>();
    assert_eq!(dirty(kept), dirty(full), "{case}: atlas regions to upload");
}

#[test]
fn kept_instances_make_the_same_frames() {
    let seed = env_number("RF_SEED", 0x6B65_7074_5EED_0001);
    let mut r = Rng::new(seed);
    let mut kept_total = 0;
    for case in 0..env_number("RF_CASES", 40) {
        let mut scene = Scene::new(&mut r);
        let options = BuilderOptions { page_size: 256, ..Default::default() };
        let (mut kept, mut full) = (Builder::new(options), Builder::new(options));
        kept.set_keep(true);
        full.set_keep(false);
        // the frame before, as a backend's buffers would hold it
        let (mut instances, mut clips): (Vec<Instance>, Vec<Clip>) = (Vec::new(), Vec::new());
        let scale = *r.pick(&[1.0, 1.0, 1.5, 2.0]);
        let lcd = r.one_in(2);
        kept.set_lcd(lcd);
        full.set_lcd(lcd);
        for step in 0..30 {
            let name = format!("RF_SEED={seed} case {case} step {step}");
            for _ in 0..r.below(3) {
                scene.change(&mut r);
            }
            let list = scene.list(0);
            kept.build(&list, &scene.fonts, 640, 480, scale);
            full.build(&list, &scene.fonts, 640, 480, scale);
            compare(&name, &kept, &full);
            kept_total += kept.stats().kept_instances;
            // outside the changed ranges, the frame before has the same bytes
            let (frame, changed) = (kept.frame(), kept.changed());
            for (i, instance) in frame.instances.iter().enumerate() {
                if !(changed.instances.0..changed.instances.1).contains(&(i as u32)) {
                    assert!(instances.get(i).is_some_and(|o| as_bytes(std::slice::from_ref(o)) == as_bytes(std::slice::from_ref(instance))), "{name}: instance {i} changed, the range is {:?}", changed.instances);
                }
            }
            for (i, clip) in frame.clips.iter().enumerate() {
                if !(changed.clips.0..changed.clips.1).contains(&(i as u32)) {
                    assert!(clips.get(i).is_some_and(|o| as_bytes(std::slice::from_ref(o)) == as_bytes(std::slice::from_ref(clip))), "{name}: clip entry {i} changed, the range is {:?}", changed.clips);
                }
            }
            // the damage holds every instance that is new, gone or another one
            if let Some(damage) = kept.damage() {
                let old = boxes(&instances, &clips);
                let new = boxes(frame.instances, frame.clips);
                check_damage(&name, &old, &new, damage);
            }
            (instances, clips) = (frame.instances.to_vec(), frame.clips.to_vec());
            kept.uploads_done();
            full.uploads_done();
        }
    }
    assert!(kept_total > 1000, "nearly nothing was kept: {kept_total} instances");
}

/// Each instance as (all the shader reads of it, the pixels it can touch).
fn boxes(instances: &[Instance], clips: &[Clip]) -> Vec<(Vec<u8>, PixelRect)> {
    instances
        .iter()
        .map(|i| {
            let mut bytes = as_bytes(std::slice::from_ref(&Instance { clip: 0, ..*i })).to_vec();
            bytes.extend_from_slice(as_bytes(std::slice::from_ref(&clips[i.clip as usize])));
            if matches!(i.kind & 0xFF, KIND_BOX | KIND_BOX_SHADOW) {
                // the numbers of the box, not where they are
                bytes[44..46].fill(0);
                bytes.extend_from_slice(as_bytes(&clips[i.uv[0] as usize..][..1]));
            }
            let c = &clips[i.clip as usize];
            let r = if i.kind & KIND_LOCAL == 0 && c.transformed == 0.0 { i.rect } else { device_box(&i.rect, c) };
            let b = c.bounds;
            let rect = PixelRect::new(r[0].max(b[0]).floor() as i32, r[1].max(b[1]).floor() as i32, r[2].min(b[2]).ceil() as i32, r[3].min(b[3]).ceil() as i32);
            (bytes, rect)
        })
        .collect()
}

/// For every pixel row of boxes outside the damage: the instances that
/// touch it are the same in both frames, in the same order. Checked at
/// the corners and the middle of every box, which is where a missing
/// piece of damage shows.
fn check_damage(name: &str, old: &[(Vec<u8>, PixelRect)], new: &[(Vec<u8>, PixelRect)], damage: &[PixelRect]) {
    let inside = |x: i32, y: i32, r: &PixelRect| x >= r.x0 && x < r.x1 && y >= r.y0 && y < r.y1;
    let mut points = Vec::new();
    for (_, r) in old.iter().chain(new) {
        if !r.is_empty() {
            points.extend([(r.x0, r.y0), (r.x1 - 1, r.y0), (r.x0, r.y1 - 1), (r.x1 - 1, r.y1 - 1), ((r.x0 + r.x1) / 2, (r.y0 + r.y1) / 2)]);
        }
    }
    points.sort_unstable();
    points.dedup();
    for (x, y) in points {
        if !(0..640).contains(&x) || !(0..480).contains(&y) || damage.iter().any(|d| inside(x, y, d)) {
            continue;
        }
        let at = |frame: &[(Vec<u8>, PixelRect)]| frame.iter().filter(|(_, r)| inside(x, y, r)).map(|(bytes, _)| bytes.clone()).collect::<Vec<_>>();
        assert!(at(old) == at(new), "{name}: the pixel {x},{y} is drawn in another way and is not in the damage {damage:?}");
    }
}

#[test]
fn a_frame_that_did_not_change_has_no_damage_and_no_changed_bytes() {
    let mut r = Rng::new(7);
    let mut scene = Scene::new(&mut r);
    let mut b = Builder::new(BuilderOptions::default());
    b.set_keep(true);
    let list = scene.list(0);
    b.build(&list, &scene.fonts, 640, 480, 1.0);
    assert_eq!(b.damage(), None, "the first frame is all new");
    b.build(&list, &scene.fonts, 640, 480, 1.0);
    assert_eq!(b.damage(), Some(&[][..]));
    let changed = b.changed();
    assert!(changed.instances.0 >= changed.instances.1 && changed.clips.0 >= changed.clips.1, "{changed:?}");
    // one color changes: the damage is that shape, far from the whole target
    scene.pieces[0].items.push(Item::Cmd(Cmd::Rect { rect: Rect::new(600.0, 440.0, 20.0, 20.0), radius: 0.0, fill: Fill::Solid(0xFF00_FF00) }));
    scene.touch(0);
    let list = scene.list(0);
    b.build(&list, &scene.fonts, 640, 480, 1.0);
    let damage = b.damage().expect("a small change");
    assert_eq!(damage.len(), 1);
    assert!(damage[0].area() < 40 * 40 && damage[0].x0 >= 590 && damage[0].y0 >= 430, "{damage:?}");
    // another size: all of it
    b.build(&list, &scene.fonts, 641, 480, 1.0);
    assert_eq!(b.damage(), None);
}
