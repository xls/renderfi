//! The optional render thread (`AppOptions::render_thread`).
//!
//! Without it, one thread does everything for a frame: input, the UI's
//! update (style, layout, the display list), then the renderer's work
//! (build the GPU batches, upload, record, submit, present; or rasterize
//! on the CPU). With it, the UI thread stops after the display list and
//! hands the frame to the render thread as one owned [`FramePacket`]. The
//! UI thread is then free for input and for the next update while the
//! frame is recorded and presented, and it never waits inside a present.
//!
//! # The rules
//!
//! - **One packet, no shared state.** A packet owns all the frame needs:
//!   the display list (plain data and `Arc`s), the fonts (a clone that is
//!   kept while the fonts do not change), the size, and the render-target
//!   work of the frame. The two threads share nothing else, so there is
//!   no lock on the frame's path: a packet goes through a channel, and so
//!   does the answer ([`FrameDone`]).
//! - **One frame of lead.** The UI thread may make the next frame while
//!   the render thread works on the last one, but no more: with a frame
//!   already waiting, [`Renderer::busy`](crate::Renderer::busy) is true
//!   and the frame clock starts no new frame. Latency does not grow when
//!   the GPU is slow. (The CPU renderer keeps the window's pixels in one
//!   surface that travels with the packet, so there the lead is zero: one
//!   frame at a time.)
//! - **Render targets and custom renderers run on the render thread.**
//!   The app does not reach the GPU renderer any more
//!   ([`Renderer::gpu`](crate::Renderer::gpu) gives `None`). It asks for
//!   target work through [`Renderer::targets`](crate::Renderer::targets):
//!   the calls are put into the next packet, in order, and run before the
//!   frame is drawn. A custom renderer
//!   (`RenderTargets::set_target_renderer`, a native widget's GPU drawing)
//!   is a `Send` closure that is called on the render thread, in the
//!   frames that show its target. It gets the backend's pass (device,
//!   command buffer, image) and what it captured, and nothing else: it
//!   must not touch the `Ui` or anything the UI thread owns. Data for it
//!   goes in by value (capture it when the renderer is set, or share an
//!   `Arc` of data that is not changed afterwards, or a channel).
//! - **The window stays on the UI thread.** The render thread never calls
//!   the window. The GPU swapchain presents by itself; CPU pixels come
//!   back in the answer and the UI thread gives them to the window
//!   ([`Renderer::finish`](crate::Renderer::finish)).
//! - **Tests are in step.** On a headless window the same packets are made
//!   and run on the calling thread, at once: no thread, the same pixels,
//!   the same order every time.

use crate::{GpuRenderer, GpuTarget};
use renderfi::{DisplayList, FontCollection, PixelRect, Surface};
use rf_platform as pf;
#[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
use rf_render::FatmapRenderer;
use rf_render::gpu::{RenderTargets, TargetRenderer};
use rf_render::scene3d::Scene3d;
use std::collections::{HashMap, VecDeque};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc;

/// What a custom renderer of this build's GPU backend gets.
pub type GpuPass = <GpuRenderer as RenderTargets>::Pass;

/// One call of [`RenderTargets`], to be made on the render thread.
pub enum TargetOp {
    Create { name: String, width: u32, height: u32 },
    Destroy(String),
    Dirty(String),
    Render { name: String, list: DisplayList, scale: f32, clear: u32 },
    /// What the UI asked for (`Ui::render_node_to_target`,
    /// `Ui::destroy_target`): `RenderTargets::run_target_job`.
    Job(renderfi::TargetJob),
    Scene(String, Scene3d),
    Renderer(String, Option<TargetRenderer<GpuPass>>),
}

/// All that the render thread needs for one frame. See the module text.
pub struct FramePacket {
    /// Render-target work, in the order the app asked for it.
    pub ops: Vec<TargetOp>,
    /// What to draw: the app's display list, with the lists of tools that
    /// are shown over it at its end.
    pub list: DisplayList,
    pub fonts: Arc<FontCollection>,
    /// Device pixels.
    pub width: u32,
    pub height: u32,
    pub scale: f32,
    /// Straight alpha 0xAARRGGBB.
    pub clear: u32,
    /// The window is transparent: the GPU target gets a swapchain with
    /// alpha (`set_transparent`).
    pub transparent: bool,
    /// The CPU renderer: the window's pixels (the last frame, of which
    /// only the changes are drawn again). It comes back in the answer.
    pub surface: Option<Surface>,
}

/// The render thread's answer to a packet.
pub struct FrameDone {
    pub error: Option<String>,
    /// The GPU showed no frame (no image came in time): draw again.
    pub skipped: bool,
    /// The frame left new pictures for later (the GPU's upload budget):
    /// draw again.
    pub waiting: bool,
    /// The CPU renderer: the pixels, and the boxes that were drawn again.
    pub surface: Option<Surface>,
    pub damage: Vec<PixelRect>,
    /// When the frame was done (a GPU frame: when its present returned).
    pub at: rf_util::time::Instant,
    /// Windows: the swapchain's frame latency waitable object (a `HANDLE`
    /// as a number), for the window's frame clock.
    pub waitable: Option<usize>,
    /// What the frames the GPU finished found behind their glass
    /// (`Ui::set_glass_stats`).
    pub glass: Vec<rf_render::GlassStats>,
    /// A frame that measures glass is still on the GPU.
    pub glass_pending: bool,
}

impl FrameDone {
    /// The answer for a frame that was not drawn. `error` says why.
    fn failed(error: String) -> FrameDone {
        FrameDone { error: Some(error), skipped: false, waiting: false, surface: None, damage: Vec::new(), at: rf_util::time::Instant::now(), waitable: None, glass: Vec::new(), glass_pending: false }
    }
}

/// The message of a caught panic.
fn panic_text(panic: &(dyn std::any::Any + Send)) -> &str {
    panic.downcast_ref::<&str>().copied().or_else(|| panic.downcast_ref::<String>().map(String::as_str)).unwrap_or("(no message)")
}

/// The handle that is signaled when the target's swapchain can take the
/// next frame (Direct3D 12; `None` elsewhere and before the first frame).
/// The window's frame clock waits for it: `Window::set_frame_waitable`.
pub fn frame_waitable(target: &GpuTarget) -> Option<usize> {
    #[cfg(windows)]
    return target.frame_waitable().map(|h| h as usize);
    #[cfg(not(windows))]
    {
        let _ = target;
        None
    }
}

/// What draws: this build's GPU renderer with the window's target, or the
/// CPU renderer.
pub enum Backend {
    Gpu { gpu: Box<GpuRenderer>, target: GpuTarget },
    /// (Not in the web build and not without the feature `cpu-renderer`.)
    #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
    Cpu(Box<FatmapRenderer>),
}

// SAFETY: the GPU renderers and their window targets are `Send` by their
// own promise (plain handles used through `&mut`); the CPU renderer is
// too. A `Backend` is moved to the render thread once and only used there.
unsafe impl Send for Backend {}

impl Backend {
    /// Draw one frame. This is all the render thread does.
    pub fn frame(&mut self, mut p: FramePacket) -> FrameDone {
        rf_trace::zone!("render.frame");
        match self {
            Backend::Gpu { gpu, target } => {
                let mut error = None;
                for op in p.ops.drain(..) {
                    if let Err(e) = apply(&mut **gpu, op, &p.fonts) {
                        error.get_or_insert(e);
                    }
                }
                target.set_transparent(p.transparent);
                if let Err(e) = gpu.present(target, &p.list, &p.fonts, p.width, p.height, p.scale, p.clear) {
                    error = Some(e.to_string());
                }
                let waiting = crate::images_waiting(gpu);
                let (glass, glass_pending) = (gpu.take_glass_stats(), gpu.glass_stats_pending());
                FrameDone { error, skipped: target.skipped(), waiting, surface: None, damage: Vec::new(), at: rf_util::time::Instant::now(), waitable: frame_waitable(target), glass, glass_pending }
            }
            #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
            Backend::Cpu(renderer) => {
                let mut surface = p.surface.take().unwrap_or_else(|| Surface::new(p.width.max(1), p.height.max(1)));
                let damage = renderer.render_changes(&p.list, &p.fonts, &mut surface, p.scale, p.clear).to_vec();
                let glass = renderer.take_glass_stats();
                FrameDone { error: None, skipped: false, waiting: false, surface: Some(surface), damage, at: rf_util::time::Instant::now(), waitable: None, glass, glass_pending: false }
            }
        }
    }
}

impl Backend {
    /// What the frames the GPU finished found behind their glass, and
    /// whether a frame that measures glass is still on the GPU. Never waits.
    pub fn take_glass_stats(&mut self) -> (Vec<rf_render::GlassStats>, bool) {
        match self {
            Backend::Gpu { gpu, .. } => (gpu.take_glass_stats(), gpu.glass_stats_pending()),
            #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
            Backend::Cpu(renderer) => (renderer.take_glass_stats(), false),
        }
    }

    /// A frame failed half way: the next frame must not build on it. The
    /// CPU renderer draws only what changed since the last frame, so it
    /// forgets that frame and draws the next one in full.
    fn forget_frame(&mut self) {
        match self {
            Backend::Gpu { .. } => {} // every GPU frame is drawn in full
            #[cfg(all(feature = "cpu-renderer", not(target_arch = "wasm32")))]
            Backend::Cpu(renderer) => renderer.forget_target(),
        }
    }
}

/// Make one render-target call on a GPU renderer.
pub fn apply<R: RenderTargets<Pass = GpuPass>>(gpu: &mut R, op: TargetOp, fonts: &FontCollection) -> Result<(), String> {
    let text = |e: R::Error| format!("{e:?}");
    match op {
        TargetOp::Create { name, width, height } => gpu.create_target(&name, width, height).map_err(text)?,
        TargetOp::Destroy(name) => gpu.destroy_target(&name),
        TargetOp::Dirty(name) => gpu.mark_target_dirty(&name),
        TargetOp::Render { name, list, scale, clear } => gpu.render_to_target(&name, &list, fonts, scale, clear).map_err(text)?,
        TargetOp::Job(job) => gpu.run_target_job(&job, fonts).map_err(text)?,
        TargetOp::Scene(name, scene) => gpu.set_target_scene(&name, scene),
        TargetOp::Renderer(name, renderer) => gpu.set_target_renderer(&name, renderer),
    }
    Ok(())
}

/// The render-target calls of the app while a render thread draws: they
/// are kept for the next packet. [`RenderTargets`] for
/// [`Renderer::targets`](crate::Renderer::targets).
#[derive(Default)]
pub struct TargetQueue {
    ops: Vec<TargetOp>,
    /// The sizes of the targets that were asked for (the render thread has
    /// the textures; the UI thread must still be able to ask).
    sizes: HashMap<String, (u32, u32)>,
    /// The fonts of the frame being made, for `render_to_target`.
    changed: bool,
}

impl TargetQueue {
    /// True when calls wait: the window must draw a frame to run them.
    pub fn is_dirty(&self) -> bool {
        self.changed
    }
}

impl RenderTargets for TargetQueue {
    type Error = String;
    type Pass = GpuPass;

    fn create_target(&mut self, name: &str, width: u32, height: u32) -> Result<(), String> {
        if self.sizes.insert(name.to_string(), (width, height)) != Some((width, height)) {
            self.ops.push(TargetOp::Create { name: name.to_string(), width, height });
            self.changed = true;
        }
        Ok(())
    }

    fn destroy_target(&mut self, name: &str) {
        self.sizes.remove(name);
        self.ops.push(TargetOp::Destroy(name.to_string()));
        self.changed = true;
    }

    fn target_size(&self, name: &str) -> Option<(u32, u32)> {
        self.sizes.get(name).copied()
    }

    fn mark_target_dirty(&mut self, name: &str) {
        self.ops.push(TargetOp::Dirty(name.to_string()));
        self.changed = true;
    }

    /// (The fonts are those of the frame the call goes with.)
    fn render_to_target(&mut self, name: &str, list: &DisplayList, _fonts: &FontCollection, scale: f32, clear: u32) -> Result<(), String> {
        self.ops.push(TargetOp::Render { name: name.to_string(), list: list.clone(), scale, clear });
        self.changed = true;
        Ok(())
    }

    fn set_target_scene(&mut self, name: &str, scene: Scene3d) {
        self.ops.push(TargetOp::Scene(name.to_string(), scene));
        self.changed = true;
    }

    fn set_target_renderer(&mut self, name: &str, renderer: Option<TargetRenderer<GpuPass>>) {
        self.ops.push(TargetOp::Renderer(name.to_string(), renderer));
        self.changed = true;
    }
}

/// The error of a frame whose render thread is gone.
const DEAD: &str = "the render thread ended: this window cannot draw any more";

/// A message to the render thread.
enum Msg {
    Frame(FramePacket),
    /// Run code on the render thread (rare things: a second window's
    /// renderer on the same device, the GPU's name).
    Call(Box<dyn FnOnce(&mut Backend) + Send>),
}

/// Where the packets are run.
enum Exec {
    /// On the calling thread, at once (headless windows: tests).
    Inline(Box<Backend>),
    Thread { tx: Option<mpsc::Sender<Msg>>, done: mpsc::Receiver<FrameDone>, thread: Option<std::thread::JoinHandle<()>> },
}

/// The UI thread's end of a render thread: packets go in
/// ([`RenderThread::submit`]), answers come out ([`RenderThread::poll`]).
pub struct RenderThread {
    exec: Exec,
    /// Answers of packets that were run inline.
    ready: VecDeque<FrameDone>,
    /// Packets sent and not answered yet.
    pending: usize,
    /// The GPU draws (else the CPU renderer).
    pub is_gpu: bool,
    /// The size (device pixels) of the last frame handed over.
    pub size: (u32, u32),
    pub name: String,
    pub targets: TargetQueue,
    /// The clone of the UI's fonts that the packets share.
    fonts: Option<Arc<FontCollection>>,
}

impl RenderThread {
    /// Move `backend` to a render thread of its own; `inline`: keep it
    /// here and run each packet at once. `waker` wakes the UI thread's
    /// event loop when a frame is done.
    pub fn start(backend: Backend, name: String, waker: pf::Waker, inline: bool) -> RenderThread {
        let is_gpu = matches!(backend, Backend::Gpu { .. });
        let exec = if inline {
            Exec::Inline(Box::new(backend))
        } else {
            let (tx, rx) = mpsc::channel::<Msg>();
            let (done_tx, done) = mpsc::channel();
            let thread = std::thread::Builder::new().name("render".into()).spawn(move || {
                rf_trace::set_thread_name("render");
                let mut backend = backend;
                // ends when the UI thread's end is dropped
                while let Ok(msg) = rx.recv() {
                    match msg {
                        Msg::Frame(packet) => {
                            // A panic in a frame (a renderer bug, an app's
                            // target renderer) must not end the thread: the
                            // UI thread would wait for an answer for ever.
                            // The frame fails with an error and the next
                            // frame is drawn in full.
                            let answer = catch_unwind(AssertUnwindSafe(|| backend.frame(packet))).unwrap_or_else(|panic| {
                                backend.forget_frame();
                                FrameDone::failed(format!("the render thread panicked: {}", panic_text(&*panic)))
                            });
                            if done_tx.send(answer).is_err() {
                                break;
                            }
                            waker.wake();
                        }
                        // (a panic drops the answer's sender: `call` gives None)
                        Msg::Call(f) => {
                            if let Err(panic) = catch_unwind(AssertUnwindSafe(|| f(&mut backend))) {
                                note!("a call on the render thread panicked: {}", panic_text(&*panic));
                            }
                        }
                    }
                }
                // the backend (and its window target) is dropped here,
                // before `drop` of the UI thread's end returns
            });
            match thread {
                Ok(thread) => Exec::Thread { tx: Some(tx), done, thread: Some(thread) },
                Err(e) => panic!("no render thread: {e}"),
            }
        };
        RenderThread { exec, ready: VecDeque::new(), pending: 0, is_gpu, size: (0, 0), name, targets: TargetQueue::default(), fonts: None }
    }

    /// True for a real thread (false: packets run on the calling thread).
    pub fn is_threaded(&self) -> bool {
        matches!(self.exec, Exec::Thread { .. })
    }

    /// The fonts for a packet: the kept clone while `fonts` did not change.
    pub fn fonts(&mut self, fonts: &FontCollection) -> Arc<FontCollection> {
        match &self.fonts {
            Some(kept) if kept.same_as(fonts) => kept.clone(),
            _ => self.fonts.insert(Arc::new(fonts.clone())).clone(),
        }
    }

    /// The target work that waits, for the next packet.
    pub fn take_ops(&mut self) -> Vec<TargetOp> {
        self.targets.changed = false;
        std::mem::take(&mut self.targets.ops)
    }

    /// No new frame may start: the lead is used up (see the module text).
    pub fn busy(&self) -> bool {
        // the GPU: one frame in work, one waiting; the CPU: one (its
        // surface is away with the frame)
        self.pending >= if self.is_gpu { 2 } else { 1 }
    }

    /// Packets sent and not answered.
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// Hand a frame over.
    pub fn submit(&mut self, packet: FramePacket) {
        self.pending += 1;
        match &mut self.exec {
            Exec::Inline(backend) => self.ready.push_back(backend.frame(packet)),
            Exec::Thread { tx, .. } => {
                if tx.as_ref().expect("open until drop").send(Msg::Frame(packet)).is_err() {
                    // The render thread is gone (it cannot be started
                    // again: the renderer died with it). The frame gets an
                    // answer all the same, so it is not counted as "on its
                    // way" for ever, and the error is reported.
                    self.ready.push_back(FrameDone::failed(DEAD.into()));
                }
            }
        }
    }

    /// The next answer, when one is there. Never waits.
    pub fn poll(&mut self) -> Option<FrameDone> {
        let done = match &mut self.exec {
            Exec::Inline(_) => self.ready.pop_front(),
            Exec::Thread { done, .. } => match done.try_recv() {
                Ok(d) => Some(d),
                Err(mpsc::TryRecvError::Empty) => self.ready.pop_front(),
                // the thread is gone: the frames that were on their way fail
                Err(mpsc::TryRecvError::Disconnected) => self.ready.pop_front().or_else(|| (self.pending > 0).then(|| FrameDone::failed(DEAD.into()))),
            },
        }?;
        self.pending = self.pending.saturating_sub(1);
        Some(done)
    }

    /// Wait for the answer of every packet that is on its way.
    pub fn wait(&mut self) -> Vec<FrameDone> {
        let mut all = Vec::new();
        while self.pending > 0 {
            let done = match &mut self.exec {
                Exec::Inline(_) => self.ready.pop_front(),
                // (the thread is gone: each frame that was on its way fails)
                Exec::Thread { done, .. } => Some(done.recv().unwrap_or_else(|_| self.ready.pop_front().unwrap_or_else(|| FrameDone::failed(DEAD.into())))),
            };
            match done {
                Some(d) => all.push(d),
                None => break,
            }
            self.pending -= 1;
        }
        self.pending = 0;
        all
    }

    /// Run `f` with the backend, on the render thread, and wait for its
    /// answer. For the rare things that need the GPU renderer itself.
    pub fn call<R: Send + 'static>(&mut self, f: impl FnOnce(&mut Backend) -> R + Send + 'static) -> Option<R> {
        match &mut self.exec {
            Exec::Inline(backend) => Some(f(backend)),
            Exec::Thread { tx, .. } => {
                let (answer_tx, answer) = mpsc::channel();
                let call = Box::new(move |b: &mut Backend| {
                    let _ = answer_tx.send(f(b));
                });
                tx.as_ref()?.send(Msg::Call(call)).ok()?;
                answer.recv().ok()
            }
        }
    }
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        if let Exec::Thread { tx, thread, .. } = &mut self.exec {
            // closing the channel ends the thread's loop; it drops the
            // backend (the swapchain) before the window goes away
            tx.take();
            if let Some(thread) = thread.take() {
                let _ = thread.join();
            }
        }
    }
}
