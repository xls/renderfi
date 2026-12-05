//! What the GPU builder keeps from frame to frame.
//!
//! A frame's display list is made of pieces: nested lists (`Cmd::List`)
//! that stay the same list while nothing in them changes (see the kept
//! pieces of `renderfi`). Three things use that here. Each one gives the
//! same frame, or the same pixels, as a build of everything:
//!
//! 1. **Kept instances.** The instances, clip entries and batches that a
//!    piece made are kept with the piece. While the piece is the same list,
//!    and the state it is walked in is the same (the clip and transform
//!    around it, its offset, the scale, the batch it adds to), they are
//!    copied in place of a new walk. The frame is equal to the frame of a
//!    full walk, to the byte (`keep_tests.rs` compares them).
//! 2. **Changed ranges.** The builder says which instances and clip
//!    entries differ from the frame before ([`Builder::changed`]). A
//!    backend writes only those to its buffers.
//! 3. **Damage.** The builder says which pixels of the target the frame
//!    can draw in another way than the frame before
//!    ([`Builder::damage`]). A backend that still has the picture of the
//!    frame before draws only those again.
//!
//! # When a piece's instances are used again
//!
//! A piece is kept only when its walk depends on nothing else than the
//! state named above. It is not kept when it has an effect layer, a
//! backdrop, a 3D transform, a render target, or a sprite that lives for
//! one frame (a picture that changes in every frame, a path too large for
//! the atlas, a picture that waits for its upload). When the atlas gives
//! up regions (a reset, a page of pictures cleared for new ones), nothing
//! kept holds any more.
//!
//! # Why the damage is exact
//!
//! The instances of the frame before and of this frame are two rows. They
//! are matched in order: a piece that was copied matches itself, and the
//! instances between are compared one by one, from both ends and then in
//! order (everything that the shader reads: the instance, its clip entry,
//! the numbers of a box, the pipeline its batch is drawn with and the
//! atlas pages the batch reads). Take a pixel outside the box of every
//! instance that is not matched. The same instances touch it in both
//! frames, in the same order, drawn the same way. So it has the same
//! color, and a backend may keep it.
//!
//! The whole target is damaged when that cannot be said: the first frame,
//! another size or scale, a frame with effect layers or 3D transforms, and
//! after the atlas gave up regions. An instance that shows a render target
//! counts as changed in every frame, and so does a sprite in a page of
//! sprites that live for one frame (a path that changes in every frame, a
//! wire being dragged, a video frame): its region holds another picture in
//! the next frame. So such a sprite damages its old and its new box, not
//! the whole target.

use super::boxes::{BOX_SIDE_COLORS, KIND_BOX, KIND_BOX_SHADOW};
use super::glass::{KIND_GLASS, KIND_GLASS_STATS};
use super::line::{KIND_LINE, line_margin};
use super::target::KIND_TARGET;
use super::atlas::Pool;
use super::{Batch, Builder, Clip, Effect, Instance, KIND_BLUR, KIND_COLOR, KIND_LAYER, KIND_LCD, KIND_LOCAL, KIND_MASK, NO_PAGE, NOTHING, PageRef, PipelineKind, Space, as_bytes, device_box, grown};
use crate::DisplayList;
use crate::damage::{PixelRect, add_rect, add_rects, separate};
use rf_text::FontCollection;
use rf_util::FastMap;
use std::sync::Arc;

/// A shape can touch pixels this far outside its box (soft edges).
pub(super) const MARGIN: f32 = 2.0;
/// The same inside a transform: the vertex shader pushes every edge out by
/// up to ten pixels there (see `shaders/ui.vert`).
pub(super) const LOCAL_MARGIN: f32 = 16.0;

/// A list with fewer commands is walked: nothing is kept for it.
const MIN_COMMANDS: usize = 3;
/// The kept instances and clip entries of all pieces together may take
/// this many bytes. Past it all are dropped (they come again as needed).
const BUDGET: usize = 48 << 20;
/// Clip entries past this index are never part of a kept piece: the
/// builder treats indices near 65536 in special ways.
const CLIP_LIMIT: usize = 60_000;
/// How far the match of an instance is looked for in the frame before.
const NEAR: usize = 16;
/// When more than this share of the target is damaged, all of it is.
const FULL_SHARE: f64 = 0.6;

/// The state a piece is walked in: all that its instances depend on.
#[derive(Clone, Copy)]
struct Key {
    /// The offset of the commands outside every transform (the bits).
    offset: [u32; 2],
    /// No transform is open.
    flat: bool,
    scale: u32,
    lcd: bool,
    space: Space,
    /// The clip entry of the group the piece is in.
    clip: Clip,
    /// The last batch: is it empty, and what `Builder::push` reads of it.
    open: (bool, bool, bool, u32, u32, Effect),
    /// The batch before the last one takes a box that comes next
    /// (`Builder::push_box`): its `transformed`.
    boxes: Option<bool>,
    generation: u64,
}

fn same_bytes<T: Copy>(a: &T, b: &T) -> bool {
    as_bytes(std::slice::from_ref(a)) == as_bytes(std::slice::from_ref(b))
}

impl Key {
    fn same(&self, o: &Key) -> bool {
        self.offset == o.offset
            && self.flat == o.flat
            && self.scale == o.scale
            && self.lcd == o.lcd
            && self.space == o.space
            && self.open == o.open
            && self.boxes == o.boxes
            && self.generation == o.generation
            && same_bytes(&self.clip, &o.clip)
    }
}

/// Where a piece's instances were put in a frame.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
struct Place {
    frame: u64,
    instance: u32,
    /// The first clip entry the piece made, and the entry of its group.
    clip: u32,
    group: u32,
}

/// What is kept of one piece.
struct Entry {
    /// Holds the list, so that no other list gets its address.
    list: Arc<DisplayList>,
    key: Key,
    /// As they were made: their clip indices fit `made`.
    instances: Vec<Instance>,
    clips: Vec<Clip>,
    made: Place,
    /// Where it was in the frame that used it last, and in the use before.
    last: Place,
    before: Place,
    /// The atlas pages its instances read.
    pages: Vec<u32>,
    /// What it added to the batch that takes boxes: instances and bounds,
    /// and that batch's `transformed` afterwards.
    boxes: (u32, [f32; 4], bool),
    /// The batch that was open (not empty) with the piece's part of it:
    /// `count` is what the piece added, `bounds` what it covers.
    open: Option<Batch>,
    /// The batches after it, `first` counted from the piece's first instance.
    more: Vec<Batch>,
}

impl Entry {
    fn bytes(&self) -> usize {
        size_of_val(&self.instances[..]) + size_of_val(&self.clips[..]) + size_of_val(&self.more[..]) + size_of::<Entry>()
    }
}

/// A piece that was copied into this frame.
#[derive(Clone, Copy)]
struct Copied {
    /// Its first instance and clip entry in this frame, and how many.
    instance: u32,
    instances: u32,
    clip: u32,
    clips: u32,
    /// Its first instance in the frame before, if it was there.
    before: Option<u32>,
    /// Its bytes are where they were in the frame before.
    in_place: bool,
}

/// The state when the walk of a piece starts (see `Builder::walk_kept`).
struct Mark {
    key: Key,
    slot: (usize, [u32; 2]),
    place: Place,
    batches: usize,
    /// The batch that takes boxes and the open batch, as they were.
    boxes: Option<Batch>,
    open: Batch,
    passing: (u32, u32),
    stack: (usize, usize, u32),
    /// How many times the top-level pass was cut before the piece.
    cuts: usize,
}

/// What a frame was built for: another view damages everything.
#[derive(Clone, Copy, PartialEq, Default)]
struct View {
    size: (u32, u32),
    scale: u32,
    lcd: bool,
    clear: u32,
    generation: u64,
}

/// The ranges of instances and clip entries that differ from the frame
/// before (each `start..end`; empty when `start >= end`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Changed {
    pub instances: (u32, u32),
    pub clips: (u32, u32),
}

impl Changed {
    const NONE: Changed = Changed { instances: (u32::MAX, 0), clips: (u32::MAX, 0) };
}

fn add_range(range: &mut (u32, u32), start: usize, end: usize) {
    if start < end {
        *range = (range.0.min(start as u32), range.1.max(end as u32));
    }
}

pub(super) struct Keep {
    on: bool,
    entries: FastMap<(usize, [u32; 2]), Entry>,
    bytes: usize,
    frame: u64,
    /// The frame before: its instances, clip entries, and for each run of
    /// instances drawn as one batch its end and how it is drawn.
    instances: Vec<Instance>,
    clips: Vec<Clip>,
    runs: Vec<(u32, Run)>,
    /// The runs of this frame (scratch).
    new_runs: Vec<(u32, Run)>,
    view: View,
    /// The frame before can be compared with (see the module text).
    plain: bool,
    copied: Vec<Copied>,
    /// How many instances and clip entries the builder's lists held when
    /// this frame began. The lists are used in turns, so that is the frame
    /// before the last one, and its bytes are still there.
    held: (usize, usize),
    /// Counts what makes a piece's walk depend on more than its key.
    passing: u32,
    /// This frame has a 3D transform.
    space: bool,
    kept: usize,
    /// Instances copied into entries in this frame (`BuildStats`).
    stored: usize,
    damage: Vec<PixelRect>,
    /// While pieces are walked: the bounds their two outer batches had
    /// before they were set to nothing (`walk_kept`), with the index of
    /// the batch in the top-level list. For `Builder::untouched_since_cut`,
    /// which needs the whole bounds in the middle of a walk.
    pub(super) reset: Vec<(u32, [f32; 4])>,
    full: bool,
    changed: Changed,
}

impl Keep {
    pub(super) fn new() -> Keep {
        Keep {
            // (a switch to compare with: every frame is built in full)
            on: rf_util::env::flag("RF_GPU_RETAIN") != Some(false),
            entries: FastMap::default(),
            bytes: 0,
            frame: 0,
            instances: Vec::new(),
            clips: Vec::new(),
            runs: Vec::new(),
            new_runs: Vec::new(),
            view: View::default(),
            plain: false,
            copied: Vec::new(),
            held: (0, 0),
            passing: 0,
            space: false,
            kept: 0,
            stored: 0,
            damage: Vec::new(),
            reset: Vec::new(),
            full: true,
            changed: Changed::NONE,
        }
    }

    /// Something made instances that depend on more than the key of the
    /// piece around it (an effect layer, a backdrop, a render target).
    #[inline]
    pub(super) fn passing(&mut self) {
        self.passing += 1;
    }

    /// A 3D transform opened.
    #[inline]
    pub(super) fn space(&mut self) {
        self.passing += 1;
        self.space = true;
    }

    /// Nothing kept holds any more, and the next frame is drawn in full.
    pub(super) fn forget(&mut self) {
        self.entries.clear();
        self.bytes = 0;
        self.plain = false;
    }

    pub(super) fn kept_instances(&self) -> usize {
        self.kept
    }

    pub(super) fn stored_instances(&self) -> usize {
        self.stored
    }
}

/// How the instances of one batch are drawn: the pipeline and the atlas
/// pages it reads.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Run {
    pipeline: PipelineKind,
    /// The A8 page and the color page (`NO_PAGE`: none).
    pages: [u32; 2],
    /// A page holds sprites that live for one frame: what such a sprite
    /// shows is not known from its instance (the region is used again
    /// next frame for another picture).
    passing: bool,
}

impl Run {
    /// Instance kinds that read a page.
    fn reads_page(kind: u32) -> bool {
        matches!(kind & 0xFF, KIND_MASK | KIND_COLOR | KIND_LCD)
    }
}

/// How each instance of a frame is drawn, as runs.
struct Runs<'a> {
    runs: &'a [(u32, Run)],
    at: usize,
}

impl Runs<'_> {
    /// How instance `i` is drawn (`None`: not at all).
    fn of(&mut self, i: u32) -> Option<Run> {
        if self.at >= self.runs.len() || self.runs[self.at].0 <= i || (self.at > 0 && self.runs[self.at - 1].0 > i) {
            self.at = self.runs.partition_point(|r| r.0 <= i);
        }
        self.runs.get(self.at).map(|r| r.1)
    }
}

/// How many clip entries hold the numbers of a box or a box shadow.
fn box_entries(i: &Instance, clips: &[Clip]) -> usize {
    if i.kind & 0xFF == KIND_BOX_SHADOW {
        return 1;
    }
    let stops = clips.get(i.uv[0] as usize).map_or(0.0, |c| c.round_offset[0]).max(0.0) as usize;
    1 + (i.uv[1] & BOX_SIDE_COLORS != 0) as usize + stops.div_ceil(5)
}

/// True when the two instances draw the same pixels: all the shader reads
/// of them is the same.
fn same_instance(a: &Instance, a_clips: &[Clip], b: &Instance, b_clips: &[Clip]) -> bool {
    let kind = a.kind & 0xFF;
    if a.kind != b.kind || matches!(kind, KIND_TARGET | KIND_LAYER | KIND_BLUR | KIND_GLASS | KIND_GLASS_STATS) {
        // (the texture of a target or a layer changes without a new instance)
        return false;
    }
    let boxed = kind == KIND_BOX || kind == KIND_BOX_SHADOW;
    let plain = |i: &Instance| Instance { clip: 0, uv: if boxed { [0, i.uv[1]] } else { i.uv }, ..*i };
    if !same_bytes(&plain(a), &plain(b)) {
        return false;
    }
    let (Some(ac), Some(bc)) = (a_clips.get(a.clip as usize), b_clips.get(b.clip as usize)) else { return false };
    if !same_bytes(ac, bc) {
        return false;
    }
    if boxed {
        let n = box_entries(a, a_clips);
        if n != box_entries(b, b_clips) {
            return false;
        }
        let (a0, b0) = (a.uv[0] as usize, b.uv[0] as usize);
        let (Some(a), Some(b)) = (a_clips.get(a0..a0 + n), b_clips.get(b0..b0 + n)) else { return false };
        return as_bytes(a) == as_bytes(b);
    }
    true
}

/// The device pixels an instance can touch.
fn touched(i: &Instance, clips: &[Clip]) -> PixelRect {
    let Some(clip) = clips.get(i.clip as usize) else { return PixelRect::EMPTY };
    let (r, m) = if i.kind & KIND_LOCAL == 0 && clip.transformed == 0.0 { (i.rect, MARGIN) } else { (device_box(&i.rect, clip), LOCAL_MARGIN) };
    // a line piece draws around the box of its center line
    let m = if i.kind == KIND_LINE { m + line_margin(i) } else { m };
    let b = clip.bounds;
    let (x0, y0, x1, y1) = ((r[0] - m).max(b[0] - MARGIN), (r[1] - m).max(b[1] - MARGIN), (r[2] + m).min(b[2] + MARGIN), (r[3] + m).min(b[3] + MARGIN));
    if !(x0 < x1 && y0 < y1) {
        // (also a box that is not a number: it draws nothing)
        return PixelRect::EMPTY;
    }
    let whole = |v: f32| v.clamp(-1.0e9, 1.0e9) as i32;
    PixelRect::new(whole(x0.floor()), whole(y0.floor()), whole(x1.ceil()), whole(y1.ceil()))
}

impl Builder {
    /// Keep nothing from frame to frame (`false`), or keep again. With
    /// nothing kept every frame is walked in full, all its instances count
    /// as changed and all of the target as damaged: the frames and the
    /// pixels are the same either way. On by default (`RF_GPU_RETAIN=0`
    /// turns it off).
    pub fn set_keep(&mut self, on: bool) {
        if self.keep.on != on {
            self.keep.on = on;
            self.keep.forget();
        }
    }

    /// The pixels of the target that the last frame can draw in another
    /// way than the frame built before it: boxes of device pixels that do
    /// not overlap. Empty: the two frames show the same picture. `None`:
    /// all of the target (see the text of `keep.rs` for when).
    ///
    /// It compares the last two calls of `build`, whatever they were built
    /// for: a caller that draws only the damage must have the picture of
    /// the frame built before.
    pub fn damage(&self) -> Option<&[PixelRect]> {
        if self.keep.full { None } else { Some(&self.keep.damage) }
    }

    /// The instances and clip entries of the last frame that differ from
    /// the frame built before it (by index), for a backend whose buffers
    /// still hold that frame.
    pub fn changed(&self) -> Changed {
        self.keep.changed
    }

    /// Before the walk of a frame: the frame before becomes the one to
    /// compare with.
    pub(super) fn keep_begin(&mut self, width: u32, height: u32, scale: f32) {
        let keep = &mut self.keep;
        keep.frame += 1;
        keep.copied.clear();
        keep.reset.clear();
        keep.kept = 0;
        keep.stored = 0;
        keep.space = false;
        if !keep.on {
            return;
        }
        std::mem::swap(&mut self.instances, &mut keep.instances);
        std::mem::swap(&mut self.clips, &mut keep.clips);
        keep.held = (self.instances.len(), self.clips.len());
        let view = View { size: (width, height), scale: scale.to_bits(), lcd: self.lcd, clear: self.clear, generation: self.sprites.generation() };
        if keep.view != view {
            keep.view = view;
            keep.plain = false;
        }
        if keep.bytes > BUDGET {
            keep.entries.clear();
            keep.bytes = 0;
        } else if keep.frame.is_multiple_of(64) {
            // pieces that no display list holds any more
            let before = keep.entries.len();
            keep.entries.retain(|_, e| Arc::strong_count(&e.list) > 1);
            if keep.entries.len() != before {
                keep.bytes = keep.entries.values().map(Entry::bytes).sum();
            }
        }
    }

    /// A nested list: its kept instances, or a walk that keeps them.
    #[inline]
    pub(super) fn walk_kept(&mut self, list: &Arc<DisplayList>, fonts: &FontCollection, scale: f32) {
        // (a list that nothing else holds is new in every frame)
        if !self.keep.on || list.cmds.len() < MIN_COMMANDS || Arc::strong_count(list) < 2 {
            return self.walk(&list.cmds, fonts, scale);
        }
        let Some(mark) = self.keep_mark(list, scale) else { return self.walk(&list.cmds, fonts, scale) };
        if self.keep_copy(&mark) {
            return;
        }
        // the piece's part of the two batches it can add to is measured alone
        let held = self.keep.reset.len();
        let n = mark.batches;
        if mark.boxes.is_some() {
            self.keep.reset.push((n as u32 - 2, self.batches[n - 2].bounds));
            self.batches[n - 2].bounds = NOTHING;
        }
        self.keep.reset.push((n as u32 - 1, self.batches[n - 1].bounds));
        self.batches[n - 1].bounds = NOTHING;
        self.walk(&list.cmds, fonts, scale);
        self.keep_store(list, mark);
        // (a cut of the pass inside the piece has cleared the list)
        self.keep.reset.truncate(held);
    }

    /// The state a piece would be walked in now. `None`: in a state that
    /// nothing is kept for.
    fn keep_mark(&mut self, list: &Arc<DisplayList>, scale: f32) -> Option<Mark> {
        // not inside the pass of a layer, not inside a 3D transform
        if !self.fx.top_level() || !self.planes.is_empty() || self.clips.len() >= CLIP_LIMIT {
            return None;
        }
        let (group, space) = self.top();
        let clip = self.clips[group];
        if space == Space::Hidden || clip.perspective != [0.0; 2] || clip.cut[0] != 0.0 {
            return None;
        }
        let first = self.instances.len() as u32;
        let n = self.batches.len();
        let open = *self.batches.last()?;
        // (an empty batch starts at the next instance: else nothing is kept)
        if open.count == 0 && open.first != first {
            return None;
        }
        // the batch of the boxes just before, when nothing came between (see `push_box`)
        let boxes = (n >= 2 && open.count == 0).then(|| self.batches[n - 2]).filter(|b| b.effect == Effect::Over && !b.lcd && b.color_page == NO_PAGE && b.mask_page == NO_PAGE && b.first + b.count == first);
        let flat = self.transform_depth == 0;
        let offset = if flat { [self.offset.0.to_bits(), self.offset.1.to_bits()] } else { [0, 0] };
        let key = Key {
            offset,
            flat,
            scale: scale.to_bits(),
            lcd: self.lcd,
            space,
            clip,
            open: (open.count == 0, open.lcd, open.transformed, open.mask_page, open.color_page, open.effect),
            boxes: boxes.map(|b| b.transformed),
            generation: self.sprites.generation(),
        };
        Some(Mark {
            key,
            slot: (Arc::as_ptr(list) as usize, offset),
            place: Place { frame: self.keep.frame, instance: first, clip: self.clips.len() as u32, group: group as u32 },
            batches: n,
            boxes,
            open,
            passing: (self.keep.passing, self.sprites.passing()),
            stack: (self.clip_stack.len(), self.open_transforms.len(), self.transform_depth),
            cuts: self.fx.top_cuts.len(),
        })
    }

    /// Put the kept instances of the piece into the frame. False: there
    /// are none for this state.
    fn keep_copy(&mut self, mark: &Mark) -> bool {
        let keep = &mut self.keep;
        let Some(e) = keep.entries.get_mut(&mark.slot) else { return false };
        if !e.key.same(&mark.key) || mark.place.clip as usize + e.clips.len() >= CLIP_LIMIT {
            return false;
        }
        let place = mark.place;
        // instances and clip entries
        let (clip, group) = (place.clip, place.group);
        let ends = (place.instance as usize + e.instances.len(), clip as usize + e.clips.len());
        // The builder fills two lists in turns. When the piece was at this
        // very place two frames ago, the list being filled still holds its
        // bytes there (nothing after them was written in this frame yet):
        // they are not copied again.
        let there = e.before.frame + 2 == place.frame && (e.before.instance, e.before.clip, e.before.group) == (place.instance, clip, group) && ends.0 <= keep.held.0 && ends.1 <= keep.held.1;
        if there {
            // SAFETY: both lists held at least this many elements when the
            // frame began (`held`), `clear` left them in place, and the
            // elements are plain data (`Copy`, any bytes are a value).
            unsafe {
                self.instances.set_len(ends.0);
                self.clips.set_len(ends.1);
            }
            debug_assert!(as_bytes(&self.clips[clip as usize..]) == as_bytes(&e.clips[..]), "the list holds the piece's clip entries");
        } else if (e.made.clip, e.made.group) == (clip, group) {
            self.instances.extend_from_slice(&e.instances);
        } else {
            // the clip table is at another place: the indices move
            let made = e.made.clip;
            self.instances.extend(e.instances.iter().map(|i| {
                let mut i = *i;
                i.clip = if i.clip >= made { i.clip - made + clip } else { group };
                if matches!(i.kind & 0xFF, KIND_BOX | KIND_BOX_SHADOW) {
                    i.uv[0] = (i.uv[0] as u32 - made + clip) as u16;
                }
                i
            }));
        }
        if !there {
            self.clips.extend_from_slice(&e.clips);
        }
        // batches: as `push` and `push_box` leave them
        let n = self.batches.len();
        if mark.boxes.is_some() {
            let b = &mut self.batches[n - 2];
            b.count += e.boxes.0;
            b.bounds = grown(&b.bounds, &e.boxes.1);
            b.transformed = e.boxes.2;
        }
        match &e.open {
            Some(part) => {
                let b = &mut self.batches[n - 1];
                *b = Batch { first: b.first, count: b.count + part.count, bounds: grown(&b.bounds, &part.bounds), ..*part };
            }
            None => self.batches.truncate(n - 1),
        }
        self.batches.extend(e.more.iter().map(|b| Batch { first: b.first + place.instance, ..*b }));
        // the pages it reads count as drawn in this frame
        let frame = self.sprites.frame();
        for &page in &e.pages {
            self.sprites.atlas_mut().touch(page, frame);
        }
        let before = (e.last.frame + 1 == place.frame).then_some(e.last.instance);
        let in_place = e.last.frame + 1 == place.frame && (e.last.instance, e.last.clip, e.last.group) == (place.instance, place.clip, place.group);
        keep.copied.push(Copied { instance: place.instance, instances: e.instances.len() as u32, clip: place.clip, clips: e.clips.len() as u32, before, in_place });
        keep.kept += e.instances.len();
        (e.before, e.last) = (e.last, place);
        true
    }

    /// The batch that was at index `i` of the top-level list when a piece
    /// began: still in the list, or in the closed passes after the cut at
    /// `cut` (an index in `fx.done`).
    fn batch_before(&mut self, cut: Option<u32>, i: usize) -> Option<&mut Batch> {
        match cut {
            Some(first) => self.fx.done.get_mut(first as usize + i),
            None => self.batches.get_mut(i),
        }
    }

    /// After the walk of a piece: keep what it made, if that depends only
    /// on the key.
    fn keep_store(&mut self, list: &Arc<DisplayList>, mark: Mark) {
        let n = mark.batches;
        let place = mark.place;
        // A backdrop or a blend mode in the piece cuts the top-level pass:
        // the batches from before the piece then went to the closed passes,
        // in the order of the list, from where the first such cut put them.
        let cut = self.fx.top_cuts.get(mark.cuts).copied();
        // the two batches from before get all of their bounds again
        let boxes_part = mark.boxes.and_then(|was| {
            let b = self.batch_before(cut, n - 2)?;
            let part = (b.count.wrapping_sub(was.count), b.bounds, b.transformed);
            b.bounds = grown(&was.bounds, &part.1);
            Some(part)
        });
        // (the open batch is still at its place when it was not empty: only an empty one is taken away)
        let open_part = self.batch_before(cut, n - 1).and_then(|b| {
            let part = Batch { count: b.count.wrapping_sub(mark.open.count), ..*b };
            b.bounds = grown(&mark.open.bounds, &part.bounds);
            (mark.open.count > 0).then_some(part)
        });
        let same_state = cut.is_none()
            && (self.keep.passing, self.sprites.passing()) == mark.passing
            && self.sprites.generation() == mark.key.generation
            && (self.clip_stack.len(), self.open_transforms.len(), self.transform_depth) == mark.stack
            && self.top().0 as u32 == place.group
            && self.clips.len() < CLIP_LIMIT;
        if !same_state {
            self.keep.entries.remove(&mark.slot).inspect(|e| self.keep.bytes -= e.bytes().min(self.keep.bytes));
            return;
        }
        let instances = self.instances[place.instance as usize..].to_vec();
        // (every instance is in the piece's group or in a clip the piece made)
        if instances.iter().any(|i| i.clip < place.clip && i.clip != place.group) {
            return;
        }
        // the batches after the open one (an empty open batch is the first of them: a copy takes it away first)
        let from = if mark.open.count > 0 { n } else { n - 1 };
        let Some(after) = self.batches.get(from..) else { return };
        let more: Vec<Batch> = after.iter().map(|b| Batch { first: b.first.wrapping_sub(place.instance), ..*b }).collect();
        if more.iter().any(|b| b.first > instances.len() as u32) {
            return; // a batch that starts before the piece: not what `push` makes
        }
        let mut pages: Vec<u32> = Vec::new();
        for b in open_part.iter().chain(&more) {
            for page in [b.mask_page, b.color_page] {
                if let PageRef::Page(p) = PageRef::of(page)
                    && !pages.contains(&(p as u32))
                {
                    pages.push(p as u32);
                }
            }
        }
        let entry = Entry {
            list: list.clone(),
            key: mark.key,
            instances,
            clips: self.clips[place.clip as usize..].to_vec(),
            made: place,
            last: place,
            before: Place::default(),
            pages,
            boxes: boxes_part.unwrap_or((0, NOTHING, false)),
            open: open_part,
            more,
        };
        self.keep.bytes += entry.bytes();
        self.keep.stored += entry.instances.len();
        if let Some(old) = self.keep.entries.insert(mark.slot, entry) {
            self.keep.bytes -= old.bytes().min(self.keep.bytes);
        }
    }

    /// After the walk of a frame: what changed since the frame before.
    pub(super) fn keep_end(&mut self) {
        let frame_passes = self.fx.steps.len() > 1;
        // (sprites that live for one frame do not make the frame other:
        // their instances count as changed, see `Run::passing`)
        let plain = !frame_passes && !self.keep.space;
        let keep = &mut self.keep;
        keep.damage.clear();
        if !keep.on {
            (keep.full, keep.changed) = (true, Changed { instances: (0, self.instances.len() as u32), clips: (0, self.clips.len() as u32) });
            return;
        }
        // (the atlas may have given up regions in this very frame)
        if keep.view.generation != self.sprites.generation() {
            keep.view.generation = self.sprites.generation();
            keep.plain = false;
        }
        // how every instance is drawn
        keep.new_runs.clear();
        if plain {
            let atlas = self.sprites.atlas();
            let passing = |page: u32| page != NO_PAGE && atlas.pool(page) == Some(Pool::Transient);
            for b in self.fx.done.iter().filter(|b| b.count > 0) {
                let run = Run { pipeline: PipelineKind::of(b), pages: [b.mask_page, b.color_page], passing: passing(b.mask_page) || passing(b.color_page) };
                keep.new_runs.push((b.first + b.count, run));
            }
        }
        // 1. the bytes that differ from the frame before, index by index
        let (new, new_clips) = (&self.instances[..], &self.clips[..]);
        let (old, old_clips) = (&keep.instances[..], &keep.clips[..]);
        let mut changed = Changed::NONE;
        let differs = |range: &mut (u32, u32), from: usize, to: usize, same: &dyn Fn(usize) -> bool| {
            // (the first and the last index that differ)
            if let Some(first) = (from..to).find(|&i| !same(i)) {
                let last = (first..to).rev().find(|&i| !same(i)).unwrap_or(first);
                add_range(range, first, last + 1);
            }
        };
        let same_instance_bytes = |i: usize| old.get(i).is_some_and(|o| same_bytes(o, &new[i]));
        let same_clip_bytes = |i: usize| old_clips.get(i).is_some_and(|o| same_bytes(o, &new_clips[i]));
        let (mut i, mut c) = (0, 0);
        for piece in &keep.copied {
            differs(&mut changed.instances, i, piece.instance as usize, &same_instance_bytes);
            differs(&mut changed.clips, c, piece.clip as usize, &same_clip_bytes);
            (i, c) = ((piece.instance + piece.instances) as usize, (piece.clip + piece.clips) as usize);
            if !piece.in_place {
                add_range(&mut changed.instances, piece.instance as usize, i);
                add_range(&mut changed.clips, piece.clip as usize, c);
            }
        }
        differs(&mut changed.instances, i, new.len(), &same_instance_bytes);
        differs(&mut changed.clips, c, new_clips.len(), &same_clip_bytes);
        keep.changed = changed;

        // 2. the pixels that can differ
        keep.full = !(plain && keep.plain);
        keep.plain = plain;
        if !keep.full {
            let mut rects = std::mem::take(&mut keep.damage);
            let (mut old_runs, mut new_runs) = (Runs { runs: &keep.runs, at: 0 }, Runs { runs: &keep.new_runs, at: 0 });
            // instances `a..b` of the frame before against `x..y` of this one
            // (nearly always every run of instances has its old pipeline)
            let same_runs = keep.runs == keep.new_runs;
            // (the quick way reads no runs: not with sprites that live for one frame)
            let quick_runs = same_runs && !keep.new_runs.iter().any(|r| r.1.passing);
            // the clip entries before this one have the bytes they had
            let clips_same = changed.clips.0;
            let mut between = |a: usize, b: usize, x: usize, y: usize, rects: &mut Vec<PixelRect>| {
                let (mut a, mut b, mut x, mut y) = (a, b.min(old.len()), x, y);
                // The quick way, for instances at the place they had: the
                // same bytes, with a clip entry that did not change, and
                // the same pipeline. (Boxes, targets and layers read more:
                // they are compared the long way.)
                if quick_runs && a == x {
                    let quick = |o: &Instance, n: &Instance| n.clip < clips_same && !matches!(n.kind & 0xFF, KIND_TARGET | KIND_LAYER | KIND_BLUR | KIND_BOX | KIND_BOX_SHADOW | KIND_GLASS | KIND_GLASS_STATS) && same_bytes(o, n);
                    while a < b && x < y && quick(&old[a], &new[x]) {
                        (a, x) = (a + 1, x + 1);
                    }
                    while b == y && a < b && quick(&old[b - 1], &new[y - 1]) {
                        (b, y) = (b - 1, y - 1);
                    }
                }
                let mut same = |o: usize, n: usize| {
                    let run = new_runs.of(n as u32);
                    same_instance(&old[o], old_clips, &new[n], new_clips) && old_runs.of(o as u32) == run && !(run.is_some_and(|r| r.passing) && Run::reads_page(new[n].kind))
                };
                while a < b && x < y && same(a, x) {
                    (a, x) = (a + 1, x + 1);
                }
                while a < b && x < y && same(b - 1, y - 1) {
                    (b, y) = (b - 1, y - 1);
                }
                // What is left between: each instance of this frame is
                // matched with the next one of the frame before that is
                // the same, when one is near (so a shape that came or went
                // does not unmatch the shapes after it). The order holds.
                // (After some in a row without a match, all the rest
                // counts as changed: content that moved as a whole, a list
                // that scrolls, has no matches to find.)
                let mut misses = 0;
                while x < y && misses < NEAR {
                    match (a..b.min(a + NEAR)).find(|&o| same(o, x)) {
                        Some(o) => {
                            add_rects(rects, old[a..o].iter().map(|i| touched(i, old_clips)));
                            (a, misses) = (o + 1, 0);
                        }
                        None => {
                            add_rect(rects, touched(&new[x], new_clips));
                            misses += 1;
                        }
                    }
                    x += 1;
                }
                add_rects(rects, old[a..b].iter().map(|i| touched(i, old_clips)));
                add_rects(rects, new[x..y].iter().map(|i| touched(i, new_clips)));
            };
            let (mut a, mut x) = (0, 0);
            for piece in &keep.copied {
                // (a piece that was not there, or came before one that is now behind it: compared like the rest)
                let Some(before) = piece.before.map(|b| b as usize).filter(|&b| b >= a && b + piece.instances as usize <= old.len()) else { continue };
                let (at, n) = (piece.instance as usize, piece.instances as usize);
                between(a, before, x, at, &mut rects);
                (a, x) = (before + n, at + n);
            }
            between(a, old.len(), x, new.len(), &mut rects);
            // the copied pieces: the same instances; are they drawn with the same pipelines?
            let (mut old_runs, mut new_runs) = (Runs { runs: &keep.runs, at: 0 }, Runs { runs: &keep.new_runs, at: 0 });
            // (every run as it was: a piece at its old place needs no look)
            for piece in &keep.copied {
                let Some(before) = piece.before.filter(|&b| !(same_runs && b == piece.instance)) else { continue };
                let (mut k, n) = (0, piece.instances);
                while k < n {
                    let (o, w) = (before + k, piece.instance + k);
                    if old_runs.of(o) != new_runs.of(w) {
                        add_rect(&mut rects, touched(&new[w as usize], new_clips));
                        k += 1;
                        continue;
                    }
                    // on to the end of the shorter run
                    let end = |runs: &Runs, i: u32| runs.runs.get(runs.at).map_or(u32::MAX, |r| r.0 - i);
                    k += end(&old_runs, o).min(end(&new_runs, w)).max(1);
                }
            }
            separate(&mut rects);
            let (w, h) = keep.view.size;
            let target = PixelRect::new(0, 0, w as i32, h as i32);
            rects.iter_mut().for_each(|r| *r = r.intersect(&target));
            rects.retain(|r| !r.is_empty());
            let area: u64 = rects.iter().map(PixelRect::area).sum();
            keep.full = area as f64 > target.area() as f64 * FULL_SHARE;
            keep.damage = rects;
        }
        std::mem::swap(&mut keep.runs, &mut keep.new_runs);
    }
}
