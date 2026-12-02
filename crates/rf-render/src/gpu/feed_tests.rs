//! A long feed of pictures that scrolls (the News page of a port): many
//! large pictures, a small budget for the atlas, a window's upload budget.
//! They need no GPU: the checks read the frame the builder made.
//!
//! In every frame each picture on screen that a frame before showed is
//! drawn; a picture is made once while it stays on screen; a frame makes
//! few new pictures.

use super::*;
use std::sync::Arc;

/// Device pixels of a page side: a page holds four pictures.
const PAGE: u32 = 64;
const PAGE_BYTES: usize = (PAGE * PAGE * 4) as usize;
/// The feed: two pictures in a row.
const COUNT: usize = 60;
const VIEW: (u32, u32) = (64, 200);

struct Feed {
    pictures: Vec<Arc<crate::Image>>,
    /// Width and height of a picture's box, and the height of a row (logical pixels).
    size: (f32, f32),
    row: f32,
    scale: f32,
    /// The pictures have keys (`Cmd::Image::key`), as the nodes of a UI give them.
    keys: bool,
}

impl Feed {
    fn new(size: (f32, f32), row: f32, scale: f32) -> Feed {
        let pictures = (0..COUNT as u32).map(|i| Arc::new(crate::Image::new(40, 40, vec![0xFF00_0000 | (i + 1); 1600]))).collect();
        Feed { pictures, size, row, scale, keys: true }
    }

    fn rect(&self, i: usize, scroll: f32) -> Rect {
        Rect::new((i % 2) as f32 * (VIEW.0 as f32 / self.scale / 2.0), (i / 2) as f32 * self.row - scroll, self.size.0, self.size.1)
    }

    /// The pictures with a pixel in the view at `scroll`.
    fn visible(&self, scroll: f32) -> Vec<usize> {
        let height = VIEW.1 as f32 / self.scale;
        (0..COUNT).filter(|&i| {
            // (as the builder puts the edges on the pixels)
            let r = self.rect(i, scroll);
            ((r.y + r.height) * self.scale).round() > 0.0 && (r.y * self.scale).round() < height * self.scale
        }).collect()
    }

    /// The frame at `scroll`: the pictures on screen, as a UI draws them.
    fn list(&self, scroll: f32) -> DisplayList {
        let mut dl = DisplayList::new();
        for i in self.visible(scroll) {
            dl.image_keyed(self.rect(i, scroll), self.pictures[i].clone(), 1.0, crate::Sampling::Smooth, if self.keys { i as u64 + 1 } else { 0 });
        }
        dl
    }
}

/// The pictures (by number) the last frame draws.
fn drawn(b: &Builder) -> Vec<usize> {
    let frame = b.frame();
    let mut out = Vec::new();
    for batch in frame.batches {
        for i in &frame.instances[batch.first as usize..(batch.first + batch.count) as usize] {
            if i.kind & 0xFF != KIND_COLOR {
                continue;
            }
            let page = &b.atlas().pages()[batch.color_page as usize];
            let px = page.row(i.uv[1] as u32, i.uv[0] as u32, i.uv[0] as u32 + 1);
            out.push((u32::from_le_bytes([px[0], px[1], px[2], px[3]]) & 0xFF_FFFF) as usize - 1);
        }
    }
    out.sort_unstable();
    out.dedup();
    out
}

/// What a scroll through the feed did.
#[derive(Debug, Default)]
struct Run {
    /// Pictures made (scaled and copied into the atlas), all frames.
    made: usize,
    /// The most pictures one frame made.
    most: usize,
    /// Pictures that came on screen.
    entered: usize,
    resets: usize,
    evictions: usize,
    pages: usize,
    micros: u128,
}

/// Scroll down by `step` logical pixels a frame, `frames` frames, and
/// check every frame.
fn scroll(b: &mut Builder, feed: &Feed, step: f32, frames: usize) -> Run {
    let fonts = FontCollection::new();
    let mut run = Run::default();
    let mut before: Vec<usize> = Vec::new();
    let mut seen = [false; COUNT];
    for n in 0..frames {
        let at = n as f32 * step;
        let visible = feed.visible(at);
        b.build(&feed.list(at), &fonts, VIEW.0, VIEW.1, feed.scale);
        let shown = drawn(b);
        for i in &visible {
            if before.contains(i) {
                assert!(shown.contains(i), "frame {n}: picture {i} was shown in the frame before and is not drawn now (drawn: {shown:?})");
            }
            if !std::mem::replace(&mut seen[*i], true) {
                run.entered += 1;
            }
        }
        let s = b.stats();
        run.made += s.sprites_drawn;
        run.most = run.most.max(s.sprites_drawn);
        run.micros += s.micros;
        before = shown;
    }
    let s = b.stats();
    (run.resets, run.evictions, run.pages) = (s.atlas_resets, s.pictures.pages_cleared as usize, b.atlas().pages().len());
    run
}

fn builder(picture_pages: usize) -> Builder {
    Builder::new(BuilderOptions { page_size: PAGE, picture_budget: Some(picture_pages * PAGE_BYTES), upload_budget: Some(std::time::Duration::ZERO), ..Default::default() })
}

/// The pictures on screen need more pages than the budget has: the pages
/// grow, nothing on screen is dropped.
#[test]
fn a_feed_larger_than_the_budget_shows_every_picture_in_every_frame() {
    for keys in [true, false] {
        let feed = Feed { keys, ..Feed::new((30.0, 30.0), 32.0, 1.0) };
        let mut b = builder(2);
        let run = scroll(&mut b, &feed, 1.5, 500);
        assert_eq!(run.resets, 0);
        assert_eq!(run.made, run.entered, "each picture is made once: {run:?}");
        assert_eq!(run.most, 1, "the upload budget: one new picture a frame");
        // 16 pictures at once: four pages; the pages of pictures that left are used again
        assert!(run.pages <= 5, "{} pages", run.pages);
        assert!(run.evictions >= 5, "{} pages were cleared for new pictures", run.evictions);
        let counts = b.stats().pictures;
        assert_eq!((counts.made, counts.made_again, counts.rushed), (60, 0, 0), "{counts:?}");
        assert!(b.stats().picture_bytes > b.stats().picture_budget, "the pages grew past the budget");
    }
}

/// The same with room in the budget, and at a place between pixels (a
/// fling): a box that is not whole pixels high keeps its size in pixels.
#[test]
fn a_feed_scrolled_by_parts_of_a_pixel_makes_each_picture_once() {
    for (size, row, scale, step) in [((30.0, 30.0), 32.0, 1.0, 0.7), ((15.2, 15.3), 16.9, 2.0, 0.37), ((30.4, 30.6), 33.3, 1.0, 1.9)] {
        let feed = Feed::new(size, row, scale);
        let mut b = builder(8);
        let run = scroll(&mut b, &feed, step, 400);
        assert_eq!(run.resets, 0);
        assert_eq!(run.made, run.entered, "each picture is made once ({size:?} at {scale})");
        assert_eq!(run.most, 1);
        assert!(run.pages <= 9, "{} pages", run.pages);
    }
}

/// Back and forth over the same part of the feed: nothing is made again.
#[test]
fn pictures_scrolled_out_and_back_in_are_kept_while_the_budget_has_room() {
    let feed = Feed::new((30.0, 30.0), 32.0, 1.0);
    let mut b = builder(8);
    let fonts = FontCollection::new();
    let mut made = Vec::new();
    for round in 0..3 {
        let mut n = 0;
        for f in 0..120 {
            let at = if f < 60 { f as f32 * 2.5 } else { (120 - f) as f32 * 2.5 };
            b.build(&feed.list(at), &fonts, VIEW.0, VIEW.1, feed.scale);
            n += b.stats().sprites_drawn;
            if round > 0 {
                assert_eq!(drawn(&b), feed.visible(at), "round {round}, frame {f}");
            }
        }
        made.push(n);
    }
    assert!(made[0] > 14, "{made:?}");
    assert_eq!(made[1..], [0, 0], "{made:?}");
    assert_eq!(b.stats().pictures.pages_cleared, 0);
}

/// The whole atlas over its budget (glyphs and paths): the pictures on
/// screen stay. Before, the reset took them too, in every frame.
#[test]
fn pictures_do_not_count_for_the_reset_of_the_atlas() {
    let feed = Feed::new((30.0, 30.0), 32.0, 1.0);
    // glyphs and paths may take one page; the pictures on screen take four
    let mut b = Builder::new(BuilderOptions { page_size: PAGE, atlas_budget: Some(PAGE_BYTES), picture_budget: Some(2 * PAGE_BYTES), upload_budget: Some(std::time::Duration::ZERO), ..Default::default() });
    let run = scroll(&mut b, &feed, 1.5, 200);
    assert_eq!((run.resets, run.made), (0, run.entered), "{run:?}");
}

/// A list that holds every picture of the page (a UI does not leave out
/// what a clip hides below a transform or in a layer): only the pictures
/// in sight are made.
#[test]
fn pictures_out_of_sight_are_not_made() {
    let feed = Feed::new((30.0, 30.0), 32.0, 1.0);
    let fonts = FontCollection::new();
    for scaled in [false, true] {
        let mut b = Builder::new(BuilderOptions { page_size: PAGE, ..Default::default() });
        let mut made = 0;
        for n in 0..40 {
            let at = n as f32 * 3.5;
            let mut dl = DisplayList::new();
            dl.push_clip(Rect::new(0.0, 0.0, VIEW.0 as f32, VIEW.1 as f32), 0.0);
            if scaled {
                dl.push_transform([0.5, 0.0, 0.0, 0.5, 0.0, 0.0], false);
            }
            for i in 0..COUNT {
                dl.image(feed.rect(i, at), feed.pictures[i].clone());
            }
            b.build(&dl, &fonts, VIEW.0, VIEW.1, 1.0);
            made += b.stats().sprites_drawn;
            // (at half the size twice the rows are in sight; the room for soft edges adds one row)
            let rows = if scaled { 2.0 * VIEW.1 as f32 + 32.0 } else { VIEW.1 as f32 + 4.0 };
            let most = 2 * ((at + rows) / 32.0).ceil() as usize;
            assert!(made <= most && made >= feed.visible(at).len(), "frame {n}: {made} pictures made, at most {most} came into sight");
        }
        assert!(made < COUNT, "{made}");
    }
}

/// A new `src` on a node that scrolls: the new picture has the node's
/// key, so it comes at once though the frame's time is used up.
#[test]
fn a_new_picture_at_a_keyed_place_comes_at_once_while_the_place_scrolls() {
    let mut b = builder(8);
    let fonts = FontCollection::new();
    let picture = |c: u32| Arc::new(crate::Image::new(30, 30, vec![0xFF00_0000 | c; 900]));
    let frame = |b: &mut Builder, list: &[(&Arc<crate::Image>, f32, u64)]| {
        let mut dl = DisplayList::new();
        for (p, y, key) in list {
            dl.image_keyed(Rect::new(0.0, *y, 30.0, 30.0), (*p).clone(), 1.0, crate::Sampling::Smooth, *key);
        }
        b.build(&dl, &fonts, VIEW.0, VIEW.1, 1.0);
        drawn(b)
    };
    let (old, new, first, other) = (picture(1), picture(2), picture(3), picture(4));
    assert_eq!(frame(&mut b, &[(&old, 100.0, 7)]), [0]);
    // the node moved, has a new picture, and a new picture before it took the frame's time
    assert_eq!(frame(&mut b, &[(&first, 0.0, 5), (&new, 61.5, 7), (&other, 150.0, 9)]), [1, 2], "the new picture of node 7; the picture of the new node 9 waits");
    assert_eq!((b.stats().frame_pictures.rushed, b.stats().frame_pictures.waited), (1, 1));
    // without keys a place is pixels: the moved picture is a new one, and waits
    let (old, new, first) = (picture(5), picture(6), picture(7));
    assert_eq!(frame(&mut b, &[(&old, 100.0, 0)]), [4]);
    assert_eq!(frame(&mut b, &[(&first, 0.0, 0), (&new, 61.5, 0)]), [6]);
    // ... but not at the same pixels
    assert_eq!(frame(&mut b, &[(&first, 0.0, 0), (&new, 61.5, 0)]), [5, 6]);
    let (next, first) = (picture(8), picture(9));
    assert_eq!(frame(&mut b, &[(&first, 130.0, 0), (&next, 61.5, 0)]), [7, 8]);
}

/// A box that comes one pixel larger or smaller as it moves by a part of
/// a pixel draws the copy the atlas has.
#[test]
fn a_box_one_pixel_off_draws_the_kept_copy() {
    let mut b = builder(8);
    let fonts = FontCollection::new();
    let picture = Arc::new(crate::Image::new(40, 40, vec![0xFF00_0001; 1600]));
    let mut made = 0;
    for (w, h) in [(30.0, 30.0), (31.0, 30.0), (30.0, 29.0), (31.0, 31.0), (30.0, 30.0)] {
        let mut dl = DisplayList::new();
        dl.image(Rect::new(4.0, 4.0, w, h), picture.clone());
        b.build(&dl, &fonts, VIEW.0, VIEW.1, 1.0);
        made += b.stats().sprites_drawn;
        assert_eq!((drawn(&b), b.stats().images_waiting), (vec![0], 0), "{w} x {h}");
    }
    assert_eq!(made, 1);
    // two pixels off is a new size
    let mut dl = DisplayList::new();
    dl.image(Rect::new(4.0, 4.0, 32.0, 30.0), picture.clone());
    b.build(&dl, &fonts, VIEW.0, VIEW.1, 1.0);
    assert_eq!(b.stats().sprites_drawn, 1);
}

/// A layer shown from its kept texture keeps the pages of its pictures:
/// other pictures do not take them, and the frame that draws the layer
/// again finds its picture.
#[test]
fn a_kept_layer_keeps_the_pages_of_its_pictures() {
    let mut b = Builder::new(BuilderOptions { page_size: PAGE, picture_budget: Some(2 * PAGE_BYTES), ..Default::default() });
    let fonts = FontCollection::new();
    let inside = Arc::new(crate::Image::new(30, 30, vec![0xFF00_0000 | 100; 900]));
    let others: Vec<Arc<crate::Image>> = (0..40u32).map(|i| Arc::new(crate::Image::new(30, 30, vec![0xFF00_0000 | (i + 1); 900]))).collect();
    let frame = |b: &mut Builder, version: u64, other: usize| {
        let mut dl = DisplayList::new();
        let mut layer = crate::effect::Layer::new(Rect::new(0.0, 0.0, 30.0, 30.0));
        (layer.opacity, layer.cache) = (0.5, Some((1, version)));
        dl.push_layer(layer);
        dl.image_keyed(Rect::new(0.0, 0.0, 30.0, 30.0), inside.clone(), 1.0, crate::Sampling::Smooth, 1);
        dl.pop_layer();
        // four other pictures a frame: a new page each time
        for k in 0..4 {
            dl.image_keyed(Rect::new(32.0, 40.0 * k as f32, 30.0, 30.0), others[other + k].clone(), 1.0, crate::Sampling::Smooth, 10 + k as u64);
        }
        b.build(&dl, &fonts, VIEW.0, VIEW.1, 1.0);
    };
    for n in 0..9 {
        frame(&mut b, 1, n * 4);
    }
    assert!(b.stats().layers_reused == 1 && b.stats().pictures.pages_cleared >= 5, "{:?}", b.stats());
    // the layer's content changes: it is drawn again, its picture is there
    let made = b.stats().pictures;
    frame(&mut b, 2, 32);
    let now = b.stats().pictures;
    assert_eq!((b.stats().layers_drawn, now.made_again, now.made - made.made), (1, 0, 0), "{now:?}");
}
