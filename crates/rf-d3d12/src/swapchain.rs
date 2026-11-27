//! Window targets: a DXGI swapchain on a window (`HWND`).
//!
//! The host gives the raw window handle. The swapchain is made on the first
//! `present` and its buffers get a new size when the window's size changes.
//! It is a flip-model swapchain (`DXGI_SWAP_EFFECT_FLIP_DISCARD`), which is
//! what Direct3D 12 needs and what Windows composes without a copy.
//!
//! The swapchain keeps at most one frame waiting for the display (frame
//! latency 1) and has a waitable object that is signaled when it can take
//! the next frame ([`SwapchainTarget::frame_waitable`]). An app waits for
//! that handle in its event loop (rf-platform's frame clock does), so it
//! never blocks inside `Present` and input is as new as it can be when
//! the frame is made.
//!
//! # Transparent windows
//!
//! A flip-model swapchain on a window has no alpha: the desktop ignores
//! it. A transparent window ([`SwapchainTarget::set_transparent`]) gets a
//! composition swapchain instead (`CreateSwapChainForComposition`, with
//! premultiplied alpha), shown through DirectComposition: one visual with
//! the swapchain as its content, as the root of a target on the window.
//! The window must be made with `WS_EX_NOREDIRECTIONBITMAP` (rf-platform
//! does that for `WindowDesc::transparent`), so nothing opaque is behind
//! the visual. The system backdrops (Mica, Acrylic) show through the same
//! alpha.

use crate::device::{DescriptorHeap, Error, Gpu, check, created};
use crate::loader::DcompDll;
use crate::renderer::{Attachment, D3d12Renderer, TARGET_FORMAT};
use crate::sys::*;
use rf_render::DisplayList;
use rf_render::gpu::PresentMode;
use rf_text::FontCollection;
use std::ffi::c_void;
use std::ptr::{null, null_mut};
use std::sync::Arc;

/// Buffers of a swapchain: one on the screen, one waiting, one to draw into.
const BUFFER_COUNT: u32 = 3;

/// A window the renderer presents to. Drop it before the window is destroyed.
pub struct SwapchainTarget {
    gpu: Arc<Gpu>,
    window: HWND,
    /// `None` until the first frame.
    swapchain: Option<Com<IDXGISwapChain3>>,
    buffers: Vec<Com<ID3D12Resource>>,
    /// The render target views of the buffers, by buffer index.
    views: DescriptorHeap,
    /// Size of the buffers: the window size they were made for.
    width: u32,
    height: u32,
    /// The window is transparent: the next swapchain has alpha.
    transparent: bool,
    /// DirectComposition objects that show a swapchain with alpha on the
    /// window. `None` for an opaque window. Kept for as long as the
    /// swapchain: releasing them takes the picture off the window.
    composition: Option<Composition>,
    /// The frame latency waitable object (owned), or null.
    waitable: *mut c_void,
    mode: PresentMode,
    /// The last present was not shown: the window is covered.
    skipped: bool,
}

/// The DirectComposition objects of one window.
struct Composition {
    _device: Com<IDCompositionDevice>,
    _target: Com<IDCompositionTarget>,
    _visual: Com<IDCompositionVisual>,
}

// SAFETY: as for the renderer: COM objects and a window handle that is only
// given to DXGI, used through `&mut`.
unsafe impl Send for SwapchainTarget {}

impl D3d12Renderer {
    /// A target for a window. `hwnd` is the window's `HWND`. The window
    /// must outlive the target.
    pub fn create_hwnd_target(&mut self, hwnd: *mut c_void) -> Result<SwapchainTarget, Error> {
        if hwnd.is_null() {
            return Err(Error::Unsupported("a null window handle".into()));
        }
        let views = self.gpu.create_descriptor_heap(D3D12_DESCRIPTOR_HEAP_TYPE_RTV, BUFFER_COUNT, false)?;
        Ok(SwapchainTarget {
            gpu: self.gpu.clone(),
            window: hwnd,
            swapchain: None,
            buffers: Vec::new(),
            views,
            width: 0,
            height: 0,
            transparent: false,
            composition: None,
            waitable: null_mut(),
            mode: PresentMode::default(),
            skipped: false,
        })
    }

    /// Draw `list` into the window and show it. `width` and `height` are the
    /// window size in device pixels; a change resizes the swapchain.
    /// `scale` = device pixels per logical pixel; `clear` is straight alpha
    /// 0xAARRGGBB. Waits for the GPU when it is two frames behind; with
    /// `PresentMode::Vsync` also for the display when a frame still waits
    /// (wait for [`SwapchainTarget::frame_waitable`] first to avoid that).
    #[allow(clippy::too_many_arguments)]
    pub fn present(
        &mut self,
        target: &mut SwapchainTarget,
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
        let slot = self.begin_frame()?;
        if target.swapchain.is_none() || (target.width, target.height) != (width, height) {
            target.resize(width, height)?;
        }
        let swapchain = target.swapchain.as_ref().expect("made by resize");
        let index = unsafe { swapchain.GetCurrentBackBufferIndex() };
        let attachment = Attachment {
            texture: target.buffers[index as usize].as_ptr(),
            view: target.views.cpu(index),
            format: TARGET_FORMAT,
            width,
            height,
            state: D3D12_RESOURCE_STATE_PRESENT,
        };
        self.record(slot, &attachment, list, fonts, scale, clear)?;
        self.submit(slot)?;
        rf_trace::zone!("d3d12.present");
        // interval 1: show at the next refresh, and wait when a frame still
        // waits; 0: the newest frame replaces a waiting one, no wait
        let interval = (target.mode == PresentMode::Vsync) as u32;
        let result = unsafe { swapchain.Present(interval, 0) };
        target.skipped = result == DXGI_STATUS_OCCLUDED;
        if target.skipped {
            return Ok(()); // the window is covered: the frame was not shown
        }
        check("IDXGISwapChain::Present", result).map(drop)
    }
}

impl SwapchainTarget {
    /// How frames go to the display (see [`PresentMode`]; the default is
    /// `Vsync`). `LowLatency` and `Immediate` never wait in `Present`.
    pub fn set_present_mode(&mut self, mode: PresentMode) {
        self.mode = mode;
    }

    pub fn present_mode(&self) -> PresentMode {
        self.mode
    }

    /// True when the last present was not shown because the window is
    /// covered: draw the frame again later.
    pub fn skipped(&self) -> bool {
        self.skipped
    }

    /// The handle (`HANDLE`) that is signaled when the swapchain can take
    /// the next frame: wait for it (with the window messages) before a
    /// frame is made. `None` before the first frame. The handle lives as
    /// long as the target.
    pub fn frame_waitable(&self) -> Option<*mut c_void> {
        Some(self.waitable).filter(|h| !h.is_null())
    }

    /// The window is transparent (`rf_platform::Window::is_transparent`):
    /// the swapchain is made with premultiplied alpha and shown through
    /// DirectComposition (see the module text). Draw such a window with a
    /// transparent clear color. Off (the default): an opaque window. A
    /// change makes a new swapchain at the next frame.
    pub fn set_transparent(&mut self, on: bool) {
        if self.transparent != on {
            self.transparent = on;
            self.gpu.wait_idle();
            // the two kinds of swapchain cannot be turned into each other
            self.buffers.clear();
            self.composition = None;
            self.swapchain = None;
            self.close_waitable();
            (self.width, self.height) = (0, 0);
        }
    }

    /// Close the waitable object of a swapchain that goes away. The next
    /// swapchain has a new one: ask [`SwapchainTarget::frame_waitable`] again.
    fn close_waitable(&mut self) {
        if !self.waitable.is_null() {
            // SAFETY: the handle is ours (GetFrameLatencyWaitableObject
            // gives a handle the caller closes) and is not used again.
            unsafe { CloseHandle(self.waitable) };
            self.waitable = null_mut();
        }
    }

    /// True when the swapchain has alpha that the desktop reads.
    pub fn is_transparent(&self) -> bool {
        self.transparent
    }

    /// A swapchain with premultiplied alpha, and the DirectComposition
    /// visual that shows it on the window.
    fn create_composed(&mut self, desc: &DXGI_SWAP_CHAIN_DESC1) -> Result<Com<IDXGISwapChain1>, Error> {
        let gpu = self.gpu.clone();
        let dcomp = DcompDll::get().map_err(Error::NoLibrary)?;
        let mut ptr = null_mut();
        let hr = unsafe { gpu.factory.CreateSwapChainForComposition(gpu.queue.as_raw(), desc, null_mut(), &mut ptr) };
        let swapchain: Com<IDXGISwapChain1> = unsafe { created("IDXGIFactory2::CreateSwapChainForComposition", hr, ptr) }?;
        // no DXGI device: this composition device only shows the swapchain
        let mut ptr = null_mut();
        let hr = unsafe { (dcomp.DCompositionCreateDevice)(null_mut(), &IDCompositionDevice::IID, &mut ptr) };
        let device: Com<IDCompositionDevice> = unsafe { created("DCompositionCreateDevice", hr, ptr) }?;
        let mut ptr = null_mut();
        // topmost: over the window's own (empty) content
        let hr = unsafe { device.CreateTargetForHwnd(self.window, 1, &mut ptr) };
        let target: Com<IDCompositionTarget> = unsafe { created("IDCompositionDevice::CreateTargetForHwnd", hr, ptr) }?;
        let mut ptr = null_mut();
        let hr = unsafe { device.CreateVisual(&mut ptr) };
        let visual: Com<IDCompositionVisual> = unsafe { created("IDCompositionDevice::CreateVisual", hr, ptr) }?;
        unsafe {
            check("IDCompositionVisual::SetContent", visual.SetContent(swapchain.as_raw()))?;
            check("IDCompositionTarget::SetRoot", target.SetRoot(visual.as_raw()))?;
            check("IDCompositionDevice::Commit", device.Commit())?;
        }
        self.composition = Some(Composition { _device: device, _target: target, _visual: visual });
        Ok(swapchain)
    }

    /// The size of the swapchain buffers in device pixels (0 before the first frame).
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Make the swapchain, or give its buffers a new size.
    fn resize(&mut self, width: u32, height: u32) -> Result<(), Error> {
        let gpu = self.gpu.clone();
        gpu.wait_idle(); // no frame may still use the old buffers
        // DXGI only resizes when nothing holds the old buffers
        self.buffers.clear();
        (self.width, self.height) = (0, 0);
        match &self.swapchain {
            Some(swapchain) => {
                // 0 and "unknown": keep the buffer count and the format
                // (the flags of the creation must be given again)
                check("IDXGISwapChain::ResizeBuffers", unsafe {
                    swapchain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT)
                })?;
            }
            None => {
                let desc = swapchain_desc(width, height, self.transparent);
                // a Direct3D 12 swapchain is made on the queue, not on the device
                let first: Com<IDXGISwapChain1> = if self.transparent {
                    self.create_composed(&desc)?
                } else {
                    let mut ptr = null_mut();
                    let hr = unsafe { gpu.factory.CreateSwapChainForHwnd(gpu.queue.as_raw(), self.window, &desc, null(), null_mut(), &mut ptr) };
                    unsafe { created("IDXGIFactory2::CreateSwapChainForHwnd", hr, ptr) }?
                };
                let swapchain = first.cast::<IDXGISwapChain3>().ok_or_else(|| Error::Unsupported("this Windows has no IDXGISwapChain3".into()))?;
                // Alt+Enter is the app's to handle, not DXGI's
                unsafe { gpu.factory.MakeWindowAssociation(self.window, DXGI_MWA_NO_ALT_ENTER) };
                // One frame may wait for the display, not three: input is
                // at most one display frame old when its frame shows.
                unsafe {
                    swapchain.SetMaximumFrameLatency(1);
                    self.waitable = swapchain.GetFrameLatencyWaitableObject();
                }
                self.swapchain = Some(swapchain);
            }
        }
        let swapchain = self.swapchain.as_ref().expect("made above");
        for index in 0..BUFFER_COUNT {
            let mut ptr = null_mut();
            let hr = unsafe { swapchain.GetBuffer(index, &ID3D12Resource::IID, &mut ptr) };
            let buffer: Com<ID3D12Resource> = unsafe { created("IDXGISwapChain::GetBuffer", hr, ptr) }?;
            gpu.write_rtv(&self.views, index, &buffer);
            self.buffers.push(buffer);
        }
        (self.width, self.height) = (width, height);
        Ok(())
    }
}

/// How a window's swapchain is made.
///
/// Scaling: while the user makes a window larger, the desktop (DWM) shows
/// the last frame until the frame at the new size comes. With
/// `DXGI_SCALING_STRETCH` (the default) it stretches that old frame to the
/// new window size: for a moment the whole UI looks too large, then the
/// next frame is right. With `DXGI_SCALING_NONE` the old frame stays 1:1 at
/// the top-left corner, and only the new strip at the edge is empty until
/// the new frame. (rf-platform also draws the new frame from inside
/// Windows' resize loop, see its windows/fiber.rs, so that strip is short.)
///
/// A composition swapchain (transparent windows) must use
/// `DXGI_SCALING_STRETCH`: `CreateSwapChainForComposition` fails with any
/// other value. It does not stretch on a resize: the DirectComposition
/// visual shows the buffer at its own size, from the top-left corner.
fn swapchain_desc(width: u32, height: u32, transparent: bool) -> DXGI_SWAP_CHAIN_DESC1 {
    DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: TARGET_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: BUFFER_COUNT,
        Scaling: if transparent { DXGI_SCALING_STRETCH } else { DXGI_SCALING_NONE },
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
        // an opaque window: the UI's alpha is not for the desktop.
        // A transparent one: the desktop reads it, premultiplied.
        AlphaMode: if transparent { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE },
        Flags: DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
        ..Default::default()
    }
}

impl Drop for SwapchainTarget {
    fn drop(&mut self) {
        // the GPU must be done with the buffers before they are released
        self.gpu.wait_idle();
        self.close_waitable();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_swapchain_never_stretches_an_old_frame() {
        let opaque = swapchain_desc(800, 600, false);
        assert_eq!(opaque.Scaling, DXGI_SCALING_NONE);
        assert_eq!(opaque.SwapEffect, DXGI_SWAP_EFFECT_FLIP_DISCARD);
        assert_eq!(opaque.AlphaMode, DXGI_ALPHA_MODE_IGNORE);
        // composition swapchains must say "stretch" (DirectComposition
        // shows them 1:1 anyway)
        let transparent = swapchain_desc(800, 600, true);
        assert_eq!(transparent.Scaling, DXGI_SCALING_STRETCH);
        assert_eq!(transparent.AlphaMode, DXGI_ALPHA_MODE_PREMULTIPLIED);
    }
}
