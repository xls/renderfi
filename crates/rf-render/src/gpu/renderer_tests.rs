//! Tests of the shared frame code (`GpuRenderer`) with a device that only
//! writes down what it is asked to do. They need no GPU, and they cover
//! the backends that cannot run here (Direct3D 12, Metal): every backend
//! gets the same calls in the same order.

use super::device::{CopySource, Device, PassTarget, PresentHook};
use super::*;
use crate::effect::{ColorMatrix, FilterOp, filter};
use crate::scene3d::Scene3d;
use crate::soft3d::IDENTITY4;
use crate::styled::Radii;
use crate::{DisplayList, Fill, Image, Overlay, Rect};
use rf_text::FontCollection;
use std::sync::Arc;
use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};

#[derive(Debug)]
struct MockError(String);

impl std::fmt::Display for MockError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// A page, pool or target texture: a number, and "has content".
#[derive(Debug)]
struct Tex {
    id: u32,
}

struct ReadBuf {
    size: usize,
    data: Vec<u8>,
}

/// A window: its image is the attachment 900. `skip`: no image comes.
#[derive(Default)]
struct Win {
    skip: bool,
}

struct Att {
    id: u32,
    width: u32,
    height: u32,
    /// 0: a window or the offscreen image, 1: the texture format.
    format: u8,
}

#[derive(Default)]
struct Mock {
    log: Vec<String>,
    next: u32,
    /// Textures, targets and read buffers that were made and not freed.
    live: Arc<AtomicI64>,
    /// What `slot_done` says.
    done: [bool; FRAMES_IN_FLIGHT],
    /// `fill_target` fails.
    fail_fill: bool,
}

impl Mock {
    fn made(&mut self) -> u32 {
        self.next += 1;
        self.live.fetch_add(1, Ordering::Relaxed);
        self.next
    }

    fn note(&mut self, line: String) {
        self.log.push(line);
    }
}

unsafe impl Device for Mock {
    type Error = MockError;
    type Options = ();
    type Texture = Tex;
    type TargetTexture = Tex;
    type Binding = u32;
    type Pipeline = u32;
    type Format = u8;
    type Attachment = Att;
    type ReadBuffer = ReadBuf;
    type Window = Win;
    type TargetPass = (u32, u32, u32);
    type Scope = ();

    const UPLOAD_ALIGN: (usize, usize) = (4, 8);
    const READ_ROW_ALIGN: usize = 256;

    fn new(_: &()) -> Result<Mock, MockError> {
        Ok(Mock::default())
    }
    fn share(&self, _: &()) -> Result<Mock, MockError> {
        Ok(Mock::default())
    }
    fn builder_options(_: &()) -> BuilderOptions {
        BuilderOptions::default()
    }
    fn error(message: String) -> MockError {
        MockError(message)
    }
    fn name(&self) -> &str {
        "mock"
    }
    fn lcd(&self) -> bool {
        false
    }
    fn texture_format(&self) -> u8 {
        1
    }
    fn attachment_format(a: &Att) -> u8 {
        a.format
    }
    fn attachment_size(a: &Att) -> (u32, u32) {
        (a.width, a.height)
    }
    fn scope(&self) {}

    fn wait_slot(&mut self, slot: usize) -> Result<(), MockError> {
        self.note(format!("wait {slot}"));
        Ok(())
    }
    fn slot_done(&self, slot: usize) -> bool {
        self.done[slot]
    }
    fn wait_idle(&mut self) {
        self.note("idle".into());
    }
    fn begin_commands(&mut self, slot: usize) -> Result<(), MockError> {
        self.note(format!("begin {slot}"));
        Ok(())
    }
    fn abandon(&mut self, slot: usize) {
        self.note(format!("abandon {slot}"));
    }
    fn submit(&mut self, slot: usize) -> Result<(), MockError> {
        self.note(format!("submit {slot}"));
        Ok(())
    }

    fn acquire(&mut self, window: &mut Win, _slot: usize, size: (u32, u32), _scale: f32, _clear: u32) -> Result<Option<Att>, MockError> {
        self.note(format!("acquire {}x{}", size.0, size.1));
        Ok((!window.skip).then_some(Att { id: 900, width: size.0, height: size.1, format: 0 }))
    }
    fn present(&mut self, slot: usize, _window: &mut Win, a: &Att, hook: &mut PresentHook) -> Result<(), MockError> {
        self.note(format!("present {slot} wait={}", hook.wait));
        hook.run_before(a.width, a.height);
        Ok(())
    }
    fn offscreen(&mut self, width: u32, height: u32) -> Result<Att, MockError> {
        Ok(Att { id: 800, width, height, format: 0 })
    }

    fn create_page(&mut self, format: PageFormat, size: u32) -> Result<Tex, MockError> {
        let id = self.made();
        self.note(format!("page {id} {format:?} {size}"));
        Ok(Tex { id })
    }
    fn create_layer(&mut self, width: u32, height: u32) -> Result<Tex, MockError> {
        let id = self.made();
        self.note(format!("layer {id} {width}x{height}"));
        Ok(Tex { id })
    }
    fn destroy_texture(&mut self, texture: Tex) {
        self.live.fetch_sub(1, Ordering::Relaxed);
        self.note(format!("free {}", texture.id));
    }
    fn upload(&mut self, _slot: usize, _atlas: &Atlas, uploads: &[PageUpload], pages: &mut [Tex], total: usize, _reset: bool) -> Result<(), MockError> {
        for u in uploads {
            assert!(u.offset % 8 == 0 && u.row_pitch % 4 == 0 && u.page < pages.len(), "the device's alignment");
        }
        self.note(format!("upload {} {total}", uploads.len()));
        Ok(())
    }
    fn create_target(&mut self, width: u32, height: u32) -> Result<Tex, MockError> {
        let id = self.made();
        self.note(format!("target {id} {width}x{height}"));
        Ok(Tex { id })
    }
    fn destroy_target(&mut self, texture: Tex) {
        self.live.fetch_sub(1, Ordering::Relaxed);
        self.note(format!("free target {}", texture.id));
    }
    fn target_attachment(&self, texture: &Tex, width: u32, height: u32) -> Att {
        Att { id: texture.id, width, height, format: 1 }
    }
    fn draws_into(texture: &Tex, attachment: &Att) -> bool {
        texture.id == attachment.id
    }
    fn binding(texture: &Tex, _index: usize) -> u32 {
        texture.id
    }
    fn target_binding(texture: &Tex) -> u32 {
        texture.id
    }
    fn empty_binding(&self, index: usize) -> u32 {
        1000 + index as u32
    }

    fn prepare_scenes(&mut self, scenes: &mut dyn Iterator<Item = (&Scene3d, u32, u32)>) -> Result<(), MockError> {
        let sizes: Vec<String> = scenes.map(|(_, w, h)| format!("{w}x{h}")).collect();
        if !sizes.is_empty() {
            self.note(format!("scenes {}", sizes.join(" ")));
        }
        Ok(())
    }
    fn fill_target(&mut self, _slot: usize, texture: &Tex, width: u32, height: u32, ready: bool, fill: &mut TargetFill<(u32, u32, u32)>) -> Result<(), MockError> {
        let what = match fill {
            TargetFill::Scene(_) => "scene",
            TargetFill::Custom(renderer) => {
                renderer(&(texture.id, width, height));
                "custom"
            }
            TargetFill::None => "none",
        };
        self.note(format!("fill {} {what} ready={ready}", texture.id));
        if self.fail_fill { Err(MockError("the fill failed".into())) } else { Ok(()) }
    }
    fn make_mipmaps(&mut self, _slot: usize, texture: &Tex, _width: u32, _height: u32) -> Result<(), MockError> {
        self.note(format!("mipmaps {}", texture.id));
        Ok(())
    }

    fn create_read_buffer(&mut self, bytes: usize) -> Result<ReadBuf, MockError> {
        self.live.fetch_add(1, Ordering::Relaxed);
        self.note(format!("read buffer {bytes}"));
        Ok(ReadBuf { size: bytes, data: vec![0; bytes] })
    }
    fn read_buffer_size(buffer: &ReadBuf) -> usize {
        buffer.size
    }
    fn destroy_read_buffer(&mut self, _buffer: ReadBuf) {
        self.live.fetch_sub(1, Ordering::Relaxed);
    }
    /// Each pixel gets B G R A = x, y, the source's number, 255.
    fn copy_to_buffer(&mut self, _slot: usize, from: CopySource<Self>, rect: [u32; 4], buffer: &mut ReadBuf, pitch: usize) {
        let id = match from {
            CopySource::Frame(a) => a.id,
            CopySource::Target(t) => t.id,
            CopySource::Layer(t) => t.id,
        };
        self.note(format!("copy {id} {rect:?} pitch {pitch}"));
        for y in 0..rect[3] as usize {
            for x in 0..rect[2] as usize {
                let at = y * pitch + x * 4;
                buffer.data[at..at + 4].copy_from_slice(&[(rect[0] as usize + x) as u8, (rect[1] as usize + y) as u8, id as u8, 255]);
            }
        }
    }
    fn read_buffer<'a>(&'a mut self, buffer: &'a mut ReadBuf, len: usize) -> &'a [u8] {
        &buffer.data[..len]
    }

    fn pipeline(&mut self, format: u8, kind: PipelineKind) -> Result<u32, MockError> {
        Ok(format as u32 * 10 + kind as u32)
    }
    fn write_frame(&mut self, _slot: usize, instances: &[u8], _clips: &[u8], steps: &[Step]) -> Result<(), MockError> {
        self.note(format!("frame {} instances {} steps", instances.len() / size_of::<Instance>(), steps.len()));
        Ok(())
    }
    fn begin_pass(&mut self, _slot: usize, step: usize, to: PassTarget<Self>, clear: Option<[f32; 4]>, size: [u32; 2]) -> Result<bool, MockError> {
        let id = match to {
            PassTarget::Frame(a) => a.id,
            PassTarget::Pool(t) => t.id,
        };
        self.note(format!("pass {step} into {id} {}x{} {}", size[0], size[1], if clear.is_some() { "clear" } else { "load" }));
        Ok(true)
    }
    fn set_pipeline(&mut self, _slot: usize, pipeline: u32) {
        self.note(format!("pipeline {pipeline}"));
    }
    fn bind(&mut self, _slot: usize, index: usize, binding: u32) {
        self.note(format!("bind {index} {binding}"));
    }
    fn draw(&mut self, _slot: usize, first: u32, count: u32) {
        self.note(format!("draw {first} {count}"));
    }
    fn end_pass(&mut self, _slot: usize) {
        self.note("end".into());
    }
    fn copy(&mut self, _slot: usize, from: &Tex, to: &mut Tex, _rect: [u32; 4], _at: [u32; 2]) {
        self.note(format!("copy {} to {}", from.id, to.id));
    }
    fn zone_begin(&mut self, _slot: usize, site: &'static rf_trace::Site) {
        self.note(format!("zone {}", site.name()));
    }
    fn zone_begin_tool(&mut self, _slot: usize, site: &'static rf_trace::Site) {
        self.note(format!("tool zone {}", site.name()));
    }
    fn zone_end(&mut self, _slot: usize) {
        self.note("zone end".into());
    }
}

type Gpu = GpuRenderer<Mock>;

fn gpu() -> Gpu {
    Gpu::new(&()).unwrap()
}

/// The log since the last call, and a fresh one.
fn take(gpu: &mut Gpu) -> Vec<String> {
    std::mem::take(&mut gpu.device_mut().log)
}

/// True when lines of `log` start with `wanted`, in this order (others may
/// be between).
fn in_order(log: &[String], wanted: &[&str]) -> bool {
    let mut lines = log.iter();
    wanted.iter().all(|w| lines.any(|l| l.starts_with(w)))
}

fn rects() -> DisplayList {
    let mut dl = DisplayList::new();
    dl.rect(Rect::new(0.0, 0.0, 40.0, 30.0), 0.0, Fill::Solid(0xFF20_3040));
    dl.rect(Rect::new(5.0, 5.0, 10.0, 10.0), 3.0, Fill::Solid(0xFFFF_0000));
    dl
}

#[test]
fn an_offscreen_frame_is_recorded_submitted_waited_for_and_read_back() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    let surface = gpu.render_to_surface(&rects(), &fonts, 40, 30, 1.0, 0xFF00_0000).unwrap();
    let log = take(&mut gpu);
    // rows of the read buffer are 256 bytes apart (READ_ROW_ALIGN)
    let order = ["wait 0", "begin 0", "zone gpu.upload", "zone end", "frame 2 instances 1 steps", "zone gpu.ui_pass", "pass 0 into 800 40x30 clear"];
    // (the rectangle over the whole target is the clear color: it is not drawn)
    assert!(in_order(&log, &order), "{log:#?}");
    let order = ["pipeline 0", "draw 1 1", "end", "zone end", "copy 800 [0, 0, 40, 30] pitch 256", "submit 0", "wait 0"];
    assert!(in_order(&log, &order), "{log:#?}");
    assert!(log.contains(&"read buffer 7680".to_string()));
    // the read buffer's pixels: B G R A = x, y, 800 as u8, 255
    assert_eq!(surface.rows().nth(7).unwrap()[3], 0xFF20_0703);
    // the next frame takes the other slot, and the same read buffer
    gpu.render_to_surface(&rects(), &fonts, 40, 30, 1.0, 0xFF00_0000).unwrap();
    let log = take(&mut gpu);
    assert!(in_order(&log, &["wait 1", "begin 1", "submit 1", "wait 1"]) && !log.iter().any(|l| l.starts_with("read buffer")), "{log:#?}");
    assert_eq!(gpu.stats().draws, 1);
}

#[test]
fn atlas_pages_are_made_uploaded_and_bound() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    let mut dl = DisplayList::new();
    dl.image(Rect::new(0.0, 0.0, 4.0, 4.0), Arc::new(Image::new(4, 4, vec![0xFF00_FF00; 16])));
    gpu.draw_offscreen(&dl, &fonts, 16, 16, 1.0, 0xFF00_0000, false).unwrap();
    let log = take(&mut gpu);
    assert!(in_order(&log, &["begin 0", "page 1 Bgra8", "upload 1 ", "pass 0 into 800 16x16 clear", "bind 0 1000", "bind 1 1"]), "{log:#?}");
    assert!(gpu.stats().atlas_bytes > 0);
    // a steady frame uploads nothing and binds the same
    gpu.draw_offscreen(&dl, &fonts, 16, 16, 1.0, 0xFF00_0000, false).unwrap();
    let log = take(&mut gpu);
    assert!(!log.iter().any(|l| l.starts_with("upload") || l.starts_with("page")) && in_order(&log, &["bind 0 1000", "bind 1 1"]), "{log:#?}");
    assert_eq!(gpu.stats().atlas_bytes, 0);
}

#[test]
fn effect_layers_get_pool_textures_passes_and_copies() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    let mut dl = rects();
    dl.backdrop(Rect::new(4.0, 4.0, 20.0, 12.0), Radii::uniform(4.0), filter([FilterOp::Color(ColorMatrix::invert(1.0))]), None);
    gpu.draw_offscreen(&dl, &fonts, 100, 80, 1.0, 0xFF00_0000, false).unwrap();
    let log = take(&mut gpu);
    let frame = gpu.builder.frame();
    let (draws, copies) = (frame.steps.iter().filter(|s| matches!(s, Step::Draw { .. })).count(), frame.steps.iter().filter(|s| matches!(s, Step::Copy { .. })).count());
    assert!(copies >= 1 && draws >= 2, "{:?}", frame.steps);
    // the device waits before it makes the pool textures, all before the commands
    let layers: Vec<&String> = log.iter().filter(|l| l.starts_with("layer ")).collect();
    assert_eq!(layers.len(), frame.layers.iter().filter(|l| l.width > 0).count());
    let at = |line: &str| log.iter().position(|l| l.starts_with(line)).unwrap();
    assert!(at("idle") < at("layer ") && at("layer ") < at("begin 0"), "{log:#?}");
    assert_eq!(log.iter().filter(|l| l.starts_with("pass ")).count(), draws);
    assert_eq!(log.iter().filter(|l| l.starts_with("copy ") && l.contains(" to ")).count(), copies);
    // passes into pool textures use the pipelines of the texture format (10 + kind)
    assert!(log.iter().any(|l| l.starts_with("pipeline 1")), "{log:#?}");
    // the zone of the layers closes before the frame's pass
    assert!(in_order(&log, &["zone gpu.layers", "zone end", "zone gpu.ui_pass", "pass"]), "{log:#?}");
    // the same frame again: the textures stay
    gpu.draw_offscreen(&dl, &fonts, 100, 80, 1.0, 0xFF00_0000, false).unwrap();
    assert!(!take(&mut gpu).iter().any(|l| l.starts_with("layer ") || l == "idle"));
}

#[test]
fn shown_targets_are_made_filled_once_and_get_mipmaps_when_shown_smaller() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    let calls = Arc::new(AtomicU32::new(0));
    let seen = calls.clone();
    gpu.set_target_renderer("view", Some(Box::new(move |pass: &(u32, u32, u32)| {
        assert_eq!((pass.1, pass.2), (64, 32));
        seen.fetch_add(1, Ordering::Relaxed);
    })));
    let mut dl = DisplayList::new();
    dl.image(Rect::new(0.0, 0.0, 64.0, 32.0), Arc::new(Image::target("view", 64, 32)));
    gpu.draw_offscreen(&dl, &fonts, 64, 32, 1.0, 0xFF00_0000, false).unwrap();
    let log = take(&mut gpu);
    assert!(in_order(&log, &["target 1 64x32", "begin 0", "zone gpu.target", "fill 1 custom ready=false", "zone end", "bind 1 1"]), "{log:#?}");
    assert_eq!((calls.load(Ordering::Relaxed), gpu.stats().target_fills), (1, 1));
    // not dirty: not filled again; shown at half the size: mipmaps once
    let mut small = DisplayList::new();
    small.image(Rect::new(0.0, 0.0, 32.0, 16.0), Arc::new(Image::target("view", 64, 32)));
    gpu.draw_offscreen(&small, &fonts, 64, 32, 1.0, 0xFF00_0000, false).unwrap();
    let log = take(&mut gpu);
    assert!(!log.iter().any(|l| l.starts_with("fill")) && in_order(&log, &["zone gpu.mipmaps", "mipmaps 1", "zone end"]), "{log:#?}");
    gpu.draw_offscreen(&small, &fonts, 64, 32, 1.0, 0xFF00_0000, false).unwrap();
    assert!(!take(&mut gpu).iter().any(|l| l.starts_with("mipmaps")));
    // a new size: a new texture, the old one is freed after a wait
    let mut big = DisplayList::new();
    big.image(Rect::new(0.0, 0.0, 64.0, 32.0), Arc::new(Image::target("view", 128, 64)));
    gpu.set_target_renderer("view", None);
    gpu.draw_offscreen(&big, &fonts, 64, 32, 1.0, 0xFF00_0000, false).unwrap();
    let log = take(&mut gpu);
    assert!(in_order(&log, &["target 2 128x64", "idle", "free target 1"]), "{log:#?}");
    // without content the target shows the empty texture
    assert!(log.contains(&"bind 1 1001".to_string()), "{log:#?}");
    gpu.destroy_target("view");
    assert!(in_order(&take(&mut gpu), &["idle", "free target 2"]));
}

#[test]
fn a_target_does_not_show_itself_and_render_to_target_marks_it_filled() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    assert!(gpu.render_to_target("none", &rects(), &fonts, 1.0, 0).is_err());
    gpu.create_target("panel", 40, 30).unwrap();
    gpu.create_target("panel", 40, 30).unwrap(); // the same size: nothing
    let mut dl = rects();
    dl.image(Rect::new(0.0, 0.0, 40.0, 30.0), Arc::new(Image::target("panel", 40, 30)));
    gpu.render_to_target("panel", &dl, &fonts, 1.0, 0).unwrap();
    let log = take(&mut gpu);
    assert_eq!(log.iter().filter(|l| l.starts_with("target ")).count(), 1);
    // drawn into the target, which shows the empty texture for itself
    assert!(in_order(&log, &["pass 0 into 1 40x30 clear", "bind 1 1001", "submit 0"]), "{log:#?}");
    assert_eq!(gpu.target_size("panel"), Some((40, 30)));
    assert!(gpu.targets.map["panel"].ready);
}

#[test]
fn target_pixels_are_copied_by_the_next_frame_and_handed_out_when_it_is_done() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    assert_eq!(gpu.request_target_pixels("ids", [0, 0, 1, 1]), None, "no such target");
    gpu.set_target_scene("ids", Scene3d::new(0xFF00_0000, IDENTITY4, IDENTITY4));
    gpu.create_target("ids", 100, 50).unwrap();
    let ticket = gpu.request_target_pixels("ids", [90, 40, 20, 20]).unwrap();
    // a frame that does not show the target fills it and copies the part that exists
    gpu.draw_offscreen(&rects(), &fonts, 40, 30, 1.0, 0xFF00_0000, false).unwrap();
    let log = take(&mut gpu);
    let order = ["scenes 100x50", "begin 0", "zone gpu.mesh3d", "fill 1 scene ready=false", "zone end", "read buffer 2560", "copy 1 [90, 40, 10, 10] pitch 256", "submit 0"];
    assert!(in_order(&log, &order), "{log:#?}");
    // the slot is not done: no answer yet
    assert!(gpu.take_target_pixels().is_empty());
    gpu.device_mut().done[0] = true;
    let answers = gpu.take_target_pixels();
    assert_eq!((answers.len(), answers[0].ticket, answers[0].rect), (1, ticket, [90, 40, 10, 10]));
    // B G R A = x, y, 1, 255: rows unpacked from the 256 byte pitch
    assert_eq!(answers[0].pixels.len(), 100);
    assert_eq!(answers[0].pixels[0], 0xFF01_285A);
    assert_eq!(answers[0].pixels[99], 0xFF01_3163);
    // a read of a target that is gone gets an empty answer
    let gone = gpu.request_target_pixels("ids", [0, 0, 4, 4]).unwrap();
    gpu.destroy_target("ids");
    gpu.draw_offscreen(&rects(), &fonts, 40, 30, 1.0, 0xFF00_0000, false).unwrap();
    let answers = gpu.take_target_pixels();
    assert_eq!((answers[0].ticket, answers[0].rect, answers[0].pixels.len()), (gone, [0; 4], 0));
}

#[test]
fn reads_finish_when_their_slot_is_used_again() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    gpu.create_target("t", 8, 8).unwrap();
    gpu.render_to_target("t", &rects(), &fonts, 1.0, 0).unwrap();
    let ticket = gpu.request_target_pixels("t", [0, 0, 2, 2]).unwrap();
    gpu.draw_offscreen(&rects(), &fonts, 8, 8, 1.0, 0, false).unwrap(); // slot 1 copies
    gpu.draw_offscreen(&rects(), &fonts, 8, 8, 1.0, 0, false).unwrap(); // slot 0
    assert!(!gpu.reads.has_waiting());
    gpu.draw_offscreen(&rects(), &fonts, 8, 8, 1.0, 0, false).unwrap(); // slot 1 again: waited for, so done
    let answers = gpu.take_target_pixels();
    assert_eq!((answers.len(), answers[0].ticket, answers[0].pixels.len()), (1, ticket, 4));
}

#[test]
fn a_window_frame_runs_the_hook_at_the_present_and_a_skipped_frame_records_nothing() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    let mut window = Win::default();
    let mut seen = Vec::new();
    {
        let mut before = |w: u32, h: u32| seen.push((w, h));
        let mut hook = PresentHook { wait: true, before: Some(&mut before) };
        gpu.present_frame(&mut window, &rects(), None, &fonts, (40, 30), 1.0, 0xFF00_0000, &mut hook).unwrap();
    }
    assert_eq!(seen, [(40, 30)]);
    let log = take(&mut gpu);
    assert!(in_order(&log, &["wait 0", "acquire 40x30", "begin 0", "pass 0 into 900 40x30 clear", "present 0 wait=true"]), "{log:#?}");
    assert!(!log.iter().any(|l| l.starts_with("submit")), "present submits the frame itself");
    window.skip = true;
    gpu.present(&mut window, &rects(), &fonts, 40, 30, 1.0, 0xFF00_0000).unwrap();
    let log = take(&mut gpu);
    assert_eq!(log, ["wait 1", "acquire 40x30"]);
    // a minimized window: nothing at all
    gpu.present(&mut window, &rects(), &fonts, 0, 30, 1.0, 0xFF00_0000).unwrap();
    assert!(take(&mut gpu).is_empty());
}

#[test]
fn the_overlay_is_drawn_last_in_a_tool_zone() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    let mut lane = rf_trace::Lane::new("overlay test", rf_trace::LaneKind::Thread);
    let mut over = DisplayList::new();
    over.rect(Rect::new(1.0, 1.0, 5.0, 5.0), 0.0, Fill::Solid(0xFF00_FF00));
    let overlay = Overlay { list: &over, lane: &mut lane };
    gpu.present_with_overlay(&mut Win::default(), &rects(), Some(overlay), &fonts, 40, 30, 1.0, 0xFF00_0000).unwrap();
    let log = take(&mut gpu);
    assert!(in_order(&log, &["zone gpu.ui_pass", "draw 1 1", "tool zone gpu.overlay", "draw 2 1", "zone end", "end", "zone end"]), "{log:#?}");
}

#[test]
fn a_failed_frame_ends_its_commands_and_the_next_one_works() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    gpu.set_target_renderer("t", Some(Box::new(|_: &(u32, u32, u32)| {})));
    gpu.device_mut().fail_fill = true;
    let mut dl = DisplayList::new();
    dl.image(Rect::new(0.0, 0.0, 8.0, 8.0), Arc::new(Image::target("t", 8, 8)));
    assert!(gpu.draw_offscreen(&dl, &fonts, 8, 8, 1.0, 0, false).is_err());
    let log = take(&mut gpu);
    assert!(in_order(&log, &["begin 0", "fill 1 custom ready=false", "abandon 0"]) && !log.iter().any(|l| l.starts_with("submit")), "{log:#?}");
    // the target counts as drawn: the failing fill is not tried in every frame
    gpu.device_mut().fail_fill = false;
    gpu.draw_offscreen(&dl, &fonts, 8, 8, 1.0, 0, false).unwrap();
    let log = take(&mut gpu);
    assert!(!log.iter().any(|l| l.starts_with("fill")) && log.contains(&"submit 1".to_string()), "{log:#?}");
}

#[test]
fn dropping_the_renderer_frees_every_texture_target_and_buffer() {
    let mut gpu = gpu();
    let fonts = FontCollection::new();
    let mut dl = rects();
    dl.image(Rect::new(0.0, 0.0, 4.0, 4.0), Arc::new(Image::new(4, 4, vec![0xFF00_FF00; 16])));
    dl.image(Rect::new(0.0, 0.0, 8.0, 8.0), Arc::new(Image::target("t", 8, 8)));
    dl.backdrop(Rect::new(4.0, 4.0, 20.0, 12.0), Radii::uniform(4.0), filter([FilterOp::Blur(2.0)]), None);
    gpu.render_to_surface(&dl, &fonts, 64, 48, 1.0, 0xFF00_0000).unwrap();
    gpu.create_target("t2", 4, 4).unwrap();
    gpu.request_target_pixels("t2", [0, 0, 4, 4]).unwrap();
    gpu.draw_offscreen(&dl, &fonts, 64, 48, 1.0, 0xFF00_0000, false).unwrap();
    let live = gpu.device().live.clone();
    assert!(live.load(Ordering::Relaxed) > 4);
    drop(gpu);
    assert_eq!(live.load(Ordering::Relaxed), 0);
}
