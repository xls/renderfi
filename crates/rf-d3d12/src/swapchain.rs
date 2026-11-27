//! Window targets: a DXGI swapchain on a window (`HWND`).
//!
//! The host gives the raw window handle. The swapchain is made on the first
//! `present` and its buffers get a new size when the window's size changes.
//! It is a flip-model swapchain (`DXGI_SWAP_EFFECT_FLIP_DISCARD`), which is
//! what Direct3D 12 needs and what Windows composes without a copy.
//! `Present` waits for the screen's refresh (vsync).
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
    /// Wait for the display at present (sync interval 1). Off: interval 0.
    vsync: bool,
    /// The window is transparent: the next swapchain has alpha.
    transparent: bool,
    /// DirectComposition objects that show a swapchain with alpha on the
    /// window. `None` for an opaque window. Kept for as long as the
    /// swapchain: releasing them takes the picture off the window.
    composition: Option<Composition>,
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
        Ok(SwapchainTarget { gpu: self.gpu.clone(), window: hwnd, swapchain: None, buffers: Vec::new(), views, width: 0, height: 0, vsync: true, transparent: false, composition: None })
    }

    /// Draw `list` into the window and show it. `width` and `height` are the
    /// window size in device pixels; a change resizes the swapchain.
    /// `scale` = device pixels per logical pixel; `clear` is straight alpha
    /// 0xAARRGGBB. Blocks for vsync when the GPU is more than two frames behind.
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
        // interval 1: show at the next refresh, and wait when frames queue up;
        // 0 (`set_vsync(false)`): the newest frame replaces a waiting one
        let result = unsafe { swapchain.Present(target.vsync as u32, 0) };
        if result == DXGI_STATUS_OCCLUDED {
            return Ok(()); // the window is covered: the frame was not shown
        }
        check("IDXGISwapChain::Present", result).map(drop)
    }
}

impl SwapchainTarget {
    /// Show frames in step with the display (the default), or as soon as
    /// they are drawn: then a present never waits for the display (a tool
    /// window, the profiler's, uses it so that it cannot hold up the app).
    pub fn set_vsync(&mut self, on: bool) {
        self.vsync = on;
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
            (self.width, self.height) = (0, 0);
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
                check("IDXGISwapChain::ResizeBuffers", unsafe { swapchain.ResizeBuffers(0, width, height, DXGI_FORMAT_UNKNOWN, 0) })?;
            }
            None => {
                let desc = DXGI_SWAP_CHAIN_DESC1 {
                    Width: width,
                    Height: height,
                    Format: TARGET_FORMAT,
                    SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                    BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                    BufferCount: BUFFER_COUNT,
                    Scaling: DXGI_SCALING_STRETCH,
                    SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
                    // an opaque window: the UI's alpha is not for the desktop.
                    // A transparent one: the desktop reads it, premultiplied.
                    AlphaMode: if self.transparent { DXGI_ALPHA_MODE_PREMULTIPLIED } else { DXGI_ALPHA_MODE_IGNORE },
                    ..Default::default()
                };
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

impl Drop for SwapchainTarget {
    fn drop(&mut self) {
        // the GPU must be done with the buffers before they are released
        self.gpu.wait_idle();
    }
}
