//! Window targets: a `CAMetalLayer` the renderer presents to.
//!
//! The host gives a view (`NSView` on macOS, `UIView` on iOS) or its own
//! `CAMetalLayer`. The layer's drawables get the size of each frame, so a
//! resize needs nothing more than the new size in `present`. Frames are
//! shown in step with the display (vsync).

use crate::mtl::Error;
use rf_objc::{Id, Obj, Pool, class, msg};
use crate::{Attachment, Destination, MetalRenderer, TARGET_FORMAT};
use rf_render::DisplayList;
use rf_render::gpu::PresentMode;
use rf_text::FontCollection;
use std::ffi::c_void;

#[cfg(target_os = "macos")]
#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    /// `contentsGravity`: the contents at the top-left corner, not scaled.
    static kCAGravityTopLeft: Id;
}

/// `CGSize` (also the start of nothing else: passed by value).
#[repr(C)]
#[derive(Clone, Copy)]
struct Size {
    width: f64,
    height: f64,
}

/// `CGRect`.
#[cfg(not(target_os = "macos"))]
#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    x: f64,
    y: f64,
    size: Size,
}

/// A window the renderer presents to. Drop it before the view is destroyed.
pub struct LayerTarget {
    /// The `CAMetalLayer`.
    layer: Obj,
    /// Size of the drawables in device pixels.
    width: u32,
    height: u32,
    scale: f32,
    opaque: bool,
    mode: PresentMode,
    /// The layer was put into the host's view as a sublayer (iOS): its
    /// frame follows the size of each frame.
    #[cfg(not(target_os = "macos"))]
    sublayer: bool,
}

// SAFETY: as for the renderer: Metal objects may be used from any thread,
// and a target is used through `&mut` by one thread at a time (the render
// thread of rf-app, when there is one).
unsafe impl Send for LayerTarget {}

impl MetalRenderer {
    /// A target for a `CAMetalLayer` the host made and put into its view.
    /// The layer gets this renderer's device and pixel format.
    ///
    /// # Safety
    /// `layer` is a valid `CAMetalLayer*`. Call this on the main thread.
    pub unsafe fn create_layer_target(&mut self, layer: *mut c_void) -> Result<LayerTarget, Error> {
        let _pool = Pool::new();
        let layer = unsafe { Obj::retained(layer) }.ok_or_else(|| Error::Unsupported("no CAMetalLayer was given".into()))?;
        unsafe {
            msg![(): layer.id(), "setDevice:", self.gpu.device.id() => Id];
            // A UNORM format: the shader output is already sRGB-encoded and
            // must be stored and blended as it is.
            msg![(): layer.id(), "setPixelFormat:", TARGET_FORMAT => usize];
            // only drawn into, never read: lets the system pick the fastest path
            msg![(): layer.id(), "setFramebufferOnly:", true => bool];
            msg![(): layer.id(), "setOpaque:", true => bool];
        }
        let mut target = LayerTarget {
            layer,
            width: 0,
            height: 0,
            scale: 0.0,
            opaque: true,
            mode: PresentMode::default(),
            #[cfg(not(target_os = "macos"))]
            sublayer: false,
        };
        target.set_present_mode(PresentMode::default());
        Ok(target)
    }

    /// A target for a view: an `NSView*` on macOS, a `UIView*` on iOS. A new
    /// `CAMetalLayer` becomes the view's layer (macOS) or a sublayer that
    /// fills the view (iOS).
    ///
    /// # Safety
    /// `view` is a valid view of that kind. Call this on the main thread.
    pub unsafe fn create_view_target(&mut self, view: *mut c_void) -> Result<LayerTarget, Error> {
        let _pool = Pool::new();
        if view.is_null() {
            return Err(Error::Unsupported("no view was given".into()));
        }
        unsafe {
            let layer = Obj::owned(msg![Id: msg![Id: class!("CAMetalLayer"), "alloc"], "init"])
                .ok_or_else(|| Error::Unsupported("this system has no CAMetalLayer".into()))?;
            let target = self.create_layer_target(layer.id())?;
            #[cfg(target_os = "macos")]
            {
                // While the user makes the window larger, the layer gets the
                // new size before the frame at that size is drawn. The
                // default gravity ("resize") stretches the last drawable to
                // the new size: for a moment the whole UI looks too large.
                // Top-left keeps it 1:1 at the top-left corner instead.
                // (macOS layers are not flipped: "top" is the top of the
                // window.) rf-platform sets the same on every resize.
                msg![(): layer.id(), "setContentsGravity:", kCAGravityTopLeft => Id];
                // the layer first, then "wants layer": the view hosts our layer
                msg![(): view, "setLayer:", layer.id() => Id];
                msg![(): view, "setWantsLayer:", true => bool];
                Ok(target)
            }
            #[cfg(not(target_os = "macos"))]
            {
                // a UIView's own layer cannot be replaced
                let root = msg![Id: view, "layer"];
                msg![(): root, "addSublayer:", layer.id() => Id];
                Ok(LayerTarget { sublayer: true, ..target })
            }
        }
    }

    /// Draw `list` into the window and show it. `width` and `height` are the
    /// window size in device pixels (points times `scale` on a Retina
    /// screen); `scale` = device pixels per logical pixel; `clear` is
    /// straight alpha 0xAARRGGBB. Blocks while the GPU is more than two
    /// frames behind and while the display has no free drawable (vsync).
    #[allow(clippy::too_many_arguments)]
    pub fn present(
        &mut self,
        target: &mut LayerTarget,
        list: &DisplayList,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<(), Error> {
        if width == 0 || height == 0 {
            return Ok(()); // a minimized window: nothing to draw
        }
        let _pool = Pool::new();
        target.resize(width, height, scale, clear >> 24 == 0xFF);
        let slot = self.begin_frame();
        let attachment = Attachment { to: Destination::Layer(target.layer.id()), format: TARGET_FORMAT, width, height };
        // Without a drawable (the window is hidden) the UI pass is left out,
        // but render targets were filled: the frame is still submitted.
        let frame = self.record(slot, &attachment, list, fonts, scale, clear)?;
        self.submit(slot, frame);
        Ok(())
    }
}

impl LayerTarget {
    /// The size of the drawables in device pixels (0 before the first frame).
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// The `CAMetalLayer*`.
    pub fn layer(&self) -> *mut c_void {
        self.layer.id()
    }

    /// How frames go to the display (see [`PresentMode`]). Core Animation
    /// shows the newest drawable at the display's next frame, so `Vsync`
    /// and `LowLatency` are the same here; `Immediate` shows frames as
    /// soon as they are drawn (macOS only; iOS always waits).
    pub fn set_present_mode(&mut self, mode: PresentMode) {
        self.mode = mode;
        #[cfg(target_os = "macos")]
        unsafe {
            msg![(): self.layer.id(), "setDisplaySyncEnabled:", mode != PresentMode::Immediate => bool];
        }
    }

    pub fn present_mode(&self) -> PresentMode {
        self.mode
    }

    /// Always false: a frame without a drawable (a hidden window) is not
    /// drawn again, the next frame of the display link shows the UI.
    pub fn skipped(&self) -> bool {
        false
    }

    /// The window is transparent (`rf_platform::Window::is_transparent`).
    /// Nothing to do here: the layer is opaque exactly when the clear color
    /// of a frame is, so a frame with a transparent clear color shows what
    /// is behind the view. The same call exists on the other backends'
    /// targets, where the swapchain must be made for it.
    pub fn set_transparent(&mut self, _on: bool) {}

    /// Give the drawables the size of the next frame.
    fn resize(&mut self, width: u32, height: u32, scale: f32, opaque: bool) {
        let layer = self.layer.id();
        if (self.width, self.height, self.scale) != (width, height, scale) {
            unsafe {
                msg![(): layer, "setDrawableSize:", Size { width: width as f64, height: height as f64 } => Size];
                // one drawable pixel is one screen pixel (Retina)
                msg![(): layer, "setContentsScale:", scale as f64 => f64];
                #[cfg(not(target_os = "macos"))]
                if self.sublayer {
                    // in points, from the view's corner
                    let size = Size { width: (width as f32 / scale) as f64, height: (height as f32 / scale) as f64 };
                    msg![(): layer, "setFrame:", Rect { x: 0.0, y: 0.0, size } => Rect];
                }
            }
            (self.width, self.height, self.scale) = (width, height, scale);
        }
        if self.opaque != opaque {
            unsafe { msg![(): layer, "setOpaque:", opaque => bool] };
            self.opaque = opaque;
        }
    }
}
