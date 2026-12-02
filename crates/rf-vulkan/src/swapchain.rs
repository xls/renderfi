//! Window targets: a Vulkan surface and its swapchain.
//!
//! The host gives raw window handles (Wayland, Xlib or Win32). The swapchain is made
//! on the first `present` and made again when the size changes or the window
//! system says it is out of date. The present mode is the target's
//! [`PresentMode`]: FIFO by default.
//!
//! A present never blocks without limit: when the window system gives no
//! image within [`ACQUIRE_TIMEOUT`] (a hidden Wayland window with FIFO
//! never gives one), the frame is left out ([`SwapchainTarget::skipped`])
//! and the caller draws again at its next frame.

use crate::gpu::{Error, Gpu, check, enumerate};
use crate::vk::*;
use crate::{Attachment, VulkanDevice};
use rf_render::gpu::PresentMode;
use std::ffi::{c_ulong, c_void};
use std::ptr::null;
use std::sync::Arc;

/// The longest wait for the window's next image, in nanoseconds: 100 ms.
/// An app that draws on its frame clock never waits here at all (the
/// display said that it takes a frame); this only bounds the wait when
/// the window system holds every image back.
pub const ACQUIRE_TIMEOUT: u64 = 100_000_000;

/// A window the renderer presents to. Drop it before the window is destroyed.
pub struct SwapchainTarget {
    gpu: Arc<Gpu>,
    surface: VkSurfaceKHR,
    format: VkSurfaceFormatKHR,
    swapchain: VkSwapchainKHR,
    /// Size of the swapchain images.
    width: u32,
    height: u32,
    /// The window size the swapchain was made for.
    requested: (u32, u32),
    images: Vec<VkImage>,
    views: Vec<VkImageView>,
    /// Signaled when the acquired image is ready. One per frame in flight.
    acquired: Vec<VkSemaphore>,
    /// Signaled when the frame is drawn. One per swapchain image.
    drawn: Vec<VkSemaphore>,
    /// The swapchain no longer fits the window: make a new one next frame.
    stale: bool,
    /// The window is transparent: ask for a swapchain whose alpha the
    /// window system reads (premultiplied).
    transparent: bool,
    /// The swapchain's alpha is read by the window system.
    alpha: bool,
    mode: PresentMode,
    /// The last present left its frame out: no image came in time.
    skipped: bool,
    /// The images are upright while the surface is turned (`upright`):
    /// Android then calls every frame "suboptimal", and that is no reason
    /// for a new swapchain (a new size or "out of date" still is).
    upright_on_turned: bool,
    /// The window system fixes the image size to the window's
    /// (`currentExtent`: X11, Windows), and may scale an image of another
    /// size: present scaling is asked for (see `present_scaling`).
    fixed_size: bool,
    /// The last swapchain was made with present scaling one to one.
    one_to_one: bool,
    /// A number for the images of this swapchain (see `Attachment::surface`):
    /// a new one for each swapchain.
    surface_id: u64,
    /// The serial of the window this target draws into (Android:
    /// `create_android_target`; 0 elsewhere).
    window_serial: u32,
    /// The parts of the next image that differ from the image shown
    /// before, for the window system (`set_damage`). `None`: all of it.
    damage: Option<Vec<VkRectLayerKHR>>,
    /// The images can be copied from (`set_readable`).
    readable: bool,
}

// SAFETY: as for the renderer: plain handles, used through `&mut`.
unsafe impl Send for SwapchainTarget {}

fn missing(what: &str) -> Error {
    Error::Unsupported(format!("{what} is not available in this Vulkan instance or device"))
}

impl VulkanDevice {
    /// A target for a Wayland window. `display` is the `wl_display*` and
    /// `surface` the `wl_surface*`. Both must outlive the target.
    pub fn create_wayland_target(&mut self, display: *mut c_void, surface: *mut c_void) -> Result<SwapchainTarget, Error> {
        let gpu = self.gpu.clone();
        let fns = gpu.wayland_fns.as_ref().ok_or_else(|| missing("VK_KHR_wayland_surface"))?;
        let info = VkWaylandSurfaceCreateInfoKHR { display, surface, ..Default::default() };
        let mut handle = VK_NULL_HANDLE;
        check("vkCreateWaylandSurfaceKHR", unsafe { (fns.vkCreateWaylandSurfaceKHR)(gpu.instance, &info, null(), &mut handle) })?;
        self.create_window_target(handle, false)
    }

    /// A target for an Android window (`ANativeWindow*`, which must outlive
    /// the target). Android fixes the image size to the window's. `serial`
    /// names the window (`RawHandle::AndroidNdk`): Android gives a window
    /// again after the background, often at the same address, and
    /// [`SwapchainTarget::window_serial`] tells which one this target is for.
    pub fn create_android_target(&mut self, window: *mut c_void, serial: u32) -> Result<SwapchainTarget, Error> {
        let gpu = self.gpu.clone();
        let fns = gpu.android_fns.as_ref().ok_or_else(|| missing("VK_KHR_android_surface"))?;
        let info = VkAndroidSurfaceCreateInfoKHR { window, ..Default::default() };
        let mut handle = VK_NULL_HANDLE;
        check("vkCreateAndroidSurfaceKHR", unsafe { (fns.vkCreateAndroidSurfaceKHR)(gpu.instance, &info, null(), &mut handle) })?;
        let mut target = self.create_window_target(handle, true)?;
        target.window_serial = serial;
        Ok(target)
    }

    /// A target for an X11 window. `display` is the Xlib `Display*` and
    /// `window` the `Window` id. Both must outlive the target.
    pub fn create_xlib_target(&mut self, display: *mut c_void, window: c_ulong) -> Result<SwapchainTarget, Error> {
        let gpu = self.gpu.clone();
        let fns = gpu.xlib_fns.as_ref().ok_or_else(|| missing("VK_KHR_xlib_surface"))?;
        let info = VkXlibSurfaceCreateInfoKHR { dpy: display, window, ..Default::default() };
        let mut handle = VK_NULL_HANDLE;
        check("vkCreateXlibSurfaceKHR", unsafe { (fns.vkCreateXlibSurfaceKHR)(gpu.instance, &info, null(), &mut handle) })?;
        self.create_window_target(handle, true)
    }

    /// A target for a Windows window. `hinstance` is the module handle
    /// (`HINSTANCE`) and `hwnd` the window (`HWND`). The window must
    /// outlive the target.
    pub fn create_win32_target(&mut self, hinstance: *mut c_void, hwnd: *mut c_void) -> Result<SwapchainTarget, Error> {
        let gpu = self.gpu.clone();
        let fns = gpu.win32_fns.as_ref().ok_or_else(|| missing("VK_KHR_win32_surface"))?;
        let info = VkWin32SurfaceCreateInfoKHR { hinstance, hwnd, ..Default::default() };
        let mut handle = VK_NULL_HANDLE;
        check("vkCreateWin32SurfaceKHR", unsafe { (fns.vkCreateWin32SurfaceKHR)(gpu.instance, &info, null(), &mut handle) })?;
        self.create_window_target(handle, true)
    }

    /// Shared by all window systems: check the surface and pick its format.
    /// `fixed_size`: the window system fixes the image size (X11, Windows).
    fn create_window_target(&mut self, surface: VkSurfaceKHR, fixed_size: bool) -> Result<SwapchainTarget, Error> {
        let gpu = self.gpu.clone();
        // From here the target owns the surface and frees it on drop.
        let mut target = SwapchainTarget {
            gpu: gpu.clone(),
            surface,
            format: VkSurfaceFormatKHR::default(),
            swapchain: VK_NULL_HANDLE,
            width: 0,
            height: 0,
            requested: (0, 0),
            images: Vec::new(),
            views: Vec::new(),
            acquired: Vec::new(),
            drawn: Vec::new(),
            stale: true,
            transparent: false,
            alpha: false,
            mode: PresentMode::default(),
            skipped: false,
            upright_on_turned: false,
            fixed_size,
            one_to_one: false,
            surface_id: 0,
            window_serial: 0,
            damage: None,
            readable: false,
        };
        let fns = gpu.surface_fns.as_ref().ok_or_else(|| missing("VK_KHR_surface"))?;
        gpu.swapchain_fns.as_ref().ok_or_else(|| missing("VK_KHR_swapchain"))?;
        let mut supported = 0;
        check("vkGetPhysicalDeviceSurfaceSupportKHR", unsafe {
            (fns.vkGetPhysicalDeviceSurfaceSupportKHR)(gpu.physical_device, gpu.queue_family, surface, &mut supported)
        })?;
        if supported == 0 {
            return Err(Error::Unsupported(format!("{} cannot present to this window", gpu.device_name)));
        }
        let formats: Vec<VkSurfaceFormatKHR> = enumerate("vkGetPhysicalDeviceSurfaceFormatsKHR", |n, p| unsafe {
            (fns.vkGetPhysicalDeviceSurfaceFormatsKHR)(gpu.physical_device, surface, n, p)
        })?;
        // A UNORM format: the shader output is already sRGB-encoded and must be
        // stored and blended as it is (an sRGB format would encode it twice).
        target.format = [VK_FORMAT_B8G8R8A8_UNORM, VK_FORMAT_R8G8B8A8_UNORM]
            .iter()
            .find_map(|want| formats.iter().find(|f| f.format == *want && f.colorSpace == VK_COLOR_SPACE_SRGB_NONLINEAR_KHR).copied())
            .ok_or_else(|| Error::Unsupported("the window offers no 8 bit UNORM format".into()))?;
        for _ in 0..self.slots.len() {
            target.acquired.push(target.semaphore()?);
        }
        Ok(target)
    }
}

impl SwapchainTarget {
    /// Get the next image for the frame of `slot`: `size` is the window
    /// size in device pixels; a change makes a new swapchain. Waits for the
    /// window's next image at most [`ACQUIRE_TIMEOUT`]; `None` when none
    /// came (the frame is left out: [`SwapchainTarget::skipped`]).
    pub(crate) fn acquire(&mut self, slot: usize, size: (u32, u32)) -> Result<Option<Attachment>, Error> {
        let gpu = self.gpu.clone();
        let fns = gpu.swapchain_fns.as_ref().ok_or_else(|| missing("VK_KHR_swapchain"))?;
        let mut index = 0;
        // Two tries: a swapchain that turns out to be out of date is made again once.
        rf_trace::zone!("vk.acquire");
        for attempt in 0.. {
            if self.stale || self.requested != size {
                self.recreate(size.0, size.1)?;
            }
            let result = unsafe { (fns.vkAcquireNextImageKHR)(gpu.device, self.swapchain, ACQUIRE_TIMEOUT, self.acquired[slot], VK_NULL_HANDLE, &mut index) };
            self.skipped = result == VK_TIMEOUT || result == VK_NOT_READY;
            if self.skipped {
                // No image in time: the slot's semaphore is untouched.
                return Ok(None);
            }
            if result == VK_ERROR_OUT_OF_DATE_KHR && attempt == 0 {
                self.stale = true;
                continue;
            }
            // "suboptimal" still gave an image: draw it, then make a new swapchain
            self.stale = check("vkAcquireNextImageKHR", result)? == VK_SUBOPTIMAL_KHR && !self.upright_on_turned;
            break;
        }
        let image = index as usize;
        Ok(Some(Attachment {
            image: self.images[image],
            view: self.views[image],
            format: self.format.format,
            width: self.width,
            height: self.height,
            final_layout: VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
            image_index: index,
            surface: self.surface_id,
        }))
    }

    /// Signaled when the image of the frame of `slot` is ready.
    pub(crate) fn acquired(&self, slot: usize) -> VkSemaphore {
        self.acquired[slot]
    }

    /// Signaled when the frame that draws image `index` is drawn.
    pub(crate) fn drawn(&self, index: usize) -> VkSemaphore {
        self.drawn[index]
    }

    /// Give image `index` to the window system (after its frame was submitted).
    pub(crate) fn show(&mut self, index: u32) -> Result<(), Error> {
        let fns = self.gpu.swapchain_fns.as_ref().ok_or_else(|| missing("VK_KHR_swapchain"))?;
        // The parts that changed since the image shown before, when they
        // are known: the window system then composes only those. (No
        // rectangle means "all of it" there, so a frame that changed
        // nothing names one pixel.)
        let damage = self.damage.take().filter(|_| self.gpu.incremental_present);
        let one_pixel = [VkRectLayerKHR { extent: VkExtent2D { width: 1, height: 1 }, ..Default::default() }];
        let rects: &[VkRectLayerKHR] = match &damage {
            Some(rects) if rects.is_empty() => &one_pixel,
            Some(rects) => rects,
            None => &[],
        };
        let region = VkPresentRegionKHR { rectangleCount: rects.len() as u32, pRectangles: rects.as_ptr() };
        let regions = VkPresentRegionsKHR { swapchainCount: 1, pRegions: &region, ..Default::default() };
        let info = VkPresentInfoKHR {
            pNext: if damage.is_some() { &regions as *const _ as *const std::ffi::c_void } else { std::ptr::null() },
            waitSemaphoreCount: 1,
            pWaitSemaphores: &self.drawn[index as usize],
            swapchainCount: 1,
            pSwapchains: &self.swapchain,
            pImageIndices: &index,
            ..Default::default()
        };
        rf_trace::zone!("vk.present");
        let result = unsafe { (fns.vkQueuePresentKHR)(self.gpu.queue, &info) };
        if result == VK_ERROR_OUT_OF_DATE_KHR || (result == VK_SUBOPTIMAL_KHR && !self.upright_on_turned) {
            self.stale = true;
            return Ok(());
        }
        check("vkQueuePresentKHR", result).map(drop)
    }

    /// Make the window's images readable (`VulkanRenderer::present_and_read`,
    /// for tests): the next frame makes a new swapchain whose images can
    /// be copied from. Where the window system does not allow that, such
    /// a read fails.
    pub fn set_readable(&mut self, on: bool) {
        if self.readable != on {
            (self.readable, self.stale) = (on, true);
        }
    }

    /// The parts of the next image shown that differ from the image shown
    /// before it (x0, y0, x1, y1 each). It holds for one present.
    pub(crate) fn set_damage(&mut self, rects: &[[u32; 4]]) {
        let (w, h) = (self.width, self.height);
        let layer = |r: &[u32; 4]| {
            let (x0, y0, x1, y1) = (r[0].min(w), r[1].min(h), r[2].min(w), r[3].min(h));
            VkRectLayerKHR { offset: VkOffset2D { x: x0 as i32, y: y0 as i32 }, extent: VkExtent2D { width: x1.saturating_sub(x0), height: y1.saturating_sub(y0) }, layer: 0 }
        };
        self.damage = Some(rects.iter().map(layer).filter(|r| r.extent.width > 0 && r.extent.height > 0).collect());
    }

    /// The size of the swapchain images in device pixels (0 before the first frame).
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// True when the swapchain shows an image of another size than the
    /// window one to one at the top-left corner, never scaled (see
    /// `present_scaling`). Known after the first frame.
    pub fn is_one_to_one(&self) -> bool {
        self.one_to_one
    }

    /// How frames go to the display (see [`PresentMode`]; the default is
    /// `Vsync`: FIFO). A change makes a new swapchain at the next frame.
    pub fn set_present_mode(&mut self, mode: PresentMode) {
        if self.mode != mode {
            self.mode = mode;
            self.stale = true;
        }
    }

    /// The window is transparent (`rf_platform::Window::is_transparent`):
    /// the next swapchain is made so that the window system reads the
    /// alpha of each pixel as premultiplied alpha. Draw such a window with
    /// a transparent clear color. Off (the default): the window is opaque,
    /// whatever its pixels' alpha is.
    pub fn set_transparent(&mut self, on: bool) {
        if self.transparent != on {
            self.transparent = on;
            self.stale = true;
        }
    }

    /// True when the window system reads the alpha of the swapchain's
    /// pixels: `set_transparent(true)` was asked for and the surface can do
    /// it. Known after the first frame.
    pub fn is_transparent(&self) -> bool {
        self.alpha
    }

    pub fn present_mode(&self) -> PresentMode {
        self.mode
    }

    /// True when the last present left its frame out because the window
    /// system gave no image in time: draw the frame again later.
    pub fn skipped(&self) -> bool {
        self.skipped
    }

    /// The Vulkan present mode for the target's mode, from the ones the
    /// surface has. FIFO is always there.
    fn vk_present_mode(&self) -> i32 {
        let wanted: &[i32] = match self.mode {
            PresentMode::Vsync => return VK_PRESENT_MODE_FIFO_KHR,
            PresentMode::LowLatency => &[VK_PRESENT_MODE_MAILBOX_KHR, VK_PRESENT_MODE_FIFO_RELAXED_KHR],
            PresentMode::Immediate => &[VK_PRESENT_MODE_IMMEDIATE_KHR, VK_PRESENT_MODE_MAILBOX_KHR],
        };
        let Some(fns) = self.gpu.surface_fns.as_ref() else { return VK_PRESENT_MODE_FIFO_KHR };
        let modes: Vec<i32> =
            enumerate("vkGetPhysicalDeviceSurfacePresentModesKHR", |n, p| unsafe { (fns.vkGetPhysicalDeviceSurfacePresentModesKHR)(self.gpu.physical_device, self.surface, n, p) })
                .unwrap_or_default();
        wanted.iter().copied().find(|m| modes.contains(m)).unwrap_or(VK_PRESENT_MODE_FIFO_KHR)
    }

    /// How an image of another size than the window is shown, when the
    /// window system lets us say it.
    ///
    /// While the user makes a window larger, the window has the new size
    /// before the frame at that size comes. On Windows (and on X11 with
    /// some drivers) the last image is then scaled to the new window size:
    /// for a moment the whole UI looks too large ("a ghost"), then the next
    /// frame is right. With VK_EXT_swapchain_maintenance1 the swapchain can
    /// ask for "one to one" at the top-left corner instead: the old image
    /// keeps its size, and only the new strip at the edge waits for the new
    /// frame. `None` (the driver's default) when the GPU, the driver or the
    /// surface cannot do it, and on Wayland, where the window system never
    /// scales an image by itself (rf-platform sets the viewport, and a
    /// driver must not make a second viewport for the surface).
    fn present_scaling(&self, present_mode: i32) -> Option<VkSwapchainPresentScalingCreateInfoEXT> {
        let fns = self.gpu.surface_caps2_fns.as_ref().filter(|_| self.gpu.present_scaling && self.fixed_size)?;
        let mut mode = VkSurfacePresentModeEXT { presentMode: present_mode, ..Default::default() };
        let info = VkPhysicalDeviceSurfaceInfo2KHR { surface: self.surface, pNext: &mut mode as *mut _ as *const c_void, ..Default::default() };
        let mut scaling = VkSurfacePresentScalingCapabilitiesEXT::default();
        let mut caps = VkSurfaceCapabilities2KHR { pNext: &mut scaling as *mut _ as *mut c_void, ..Default::default() };
        let result = unsafe { (fns.vkGetPhysicalDeviceSurfaceCapabilities2KHR)(self.gpu.physical_device, &info, &mut caps) };
        let chosen = one_to_one_scaling(result == VK_SUCCESS, &scaling);
        if rf_util::env::on("RF_RENDER_LOG") {
            eprintln!(
                "rf-vulkan: present scaling {} (offered: scaling {:#x}, gravity {:#x} {:#x})",
                if chosen.is_some() { "one to one, top-left" } else { "left to the driver" },
                scaling.supportedPresentScaling,
                scaling.supportedPresentGravityX,
                scaling.supportedPresentGravityY
            );
        }
        chosen
    }

    fn semaphore(&self) -> Result<VkSemaphore, Error> {
        let mut semaphore = VK_NULL_HANDLE;
        let info = VkSemaphoreCreateInfo::default();
        check("vkCreateSemaphore", unsafe { (self.gpu.fns.vkCreateSemaphore)(self.gpu.device, &info, null(), &mut semaphore) })?;
        Ok(semaphore)
    }

    /// Destroy the image views and the per-image semaphores.
    fn destroy_images(&mut self) {
        let f = &self.gpu.fns;
        for view in self.views.drain(..) {
            unsafe { (f.vkDestroyImageView)(self.gpu.device, view, null()) };
        }
        for semaphore in self.drawn.drain(..) {
            unsafe { (f.vkDestroySemaphore)(self.gpu.device, semaphore, null()) };
        }
        self.images.clear();
    }

    /// Make the swapchain for a new size (or the first one).
    fn recreate(&mut self, width: u32, height: u32) -> Result<(), Error> {
        let gpu = self.gpu.clone();
        let (surface_fns, fns) =
            (gpu.surface_fns.as_ref().expect("checked in create_target"), gpu.swapchain_fns.as_ref().expect("checked in create_target"));
        gpu.wait_idle(); // no frame may still use the old images
        self.destroy_images();
        // new images: what the old ones showed is gone
        self.surface_id = crate::new_surface();
        self.damage = None;

        let mut caps = VkSurfaceCapabilitiesKHR::default();
        check("vkGetPhysicalDeviceSurfaceCapabilitiesKHR", unsafe {
            (surface_fns.vkGetPhysicalDeviceSurfaceCapabilitiesKHR)(gpu.physical_device, self.surface, &mut caps)
        })?;
        // X11 and Windows fix the size (`currentExtent`); Wayland lets the swapchain choose it.
        let extent = if caps.currentExtent.width != u32::MAX {
            caps.currentExtent
        } else {
            VkExtent2D {
                width: width.clamp(caps.minImageExtent.width, caps.maxImageExtent.width),
                height: height.clamp(caps.minImageExtent.height, caps.maxImageExtent.height),
            }
        };
        let (extent, transform) = upright(&caps, extent, (width, height));
        self.upright_on_turned = transform != caps.currentTransform;
        let mut image_count = (caps.minImageCount + 1).max(3);
        if caps.maxImageCount > 0 {
            image_count = image_count.min(caps.maxImageCount);
        }
        // A transparent window: premultiplied alpha (what the shaders
        // give), or "inherit" where the window system takes the alpha as it
        // is (X11 with a 32 bit visual: the compositing manager reads it as
        // premultiplied). Else opaque if possible, else the first mode the
        // window system offers.
        let has = |mode: VkFlags| caps.supportedCompositeAlpha & mode != 0;
        let through = [VK_COMPOSITE_ALPHA_PRE_MULTIPLIED_BIT_KHR, VK_COMPOSITE_ALPHA_INHERIT_BIT_KHR].into_iter().find(|m| self.transparent && has(*m));
        let alpha = match through {
            Some(mode) => mode,
            None if has(VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR) => VK_COMPOSITE_ALPHA_OPAQUE_BIT_KHR,
            None => 1 << caps.supportedCompositeAlpha.trailing_zeros().min(3),
        };
        self.alpha = through.is_some();
        if self.transparent && rf_util::env::on("RF_RENDER_LOG") {
            let how = match through {
                Some(VK_COMPOSITE_ALPHA_PRE_MULTIPLIED_BIT_KHR) => "premultiplied",
                Some(_) => "inherit (the window system reads the alpha as it is)",
                None => "opaque: the surface offers no alpha",
            };
            eprintln!("rf-vulkan: transparent window: composite alpha {how} (offered: {:#x})", caps.supportedCompositeAlpha);
        }
        let old = self.swapchain;
        let present_mode = self.vk_present_mode();
        let scaling = self.present_scaling(present_mode);
        self.one_to_one = scaling.is_some();
        let info = VkSwapchainCreateInfoKHR {
            pNext: scaling.as_ref().map_or(null(), |s| s as *const _ as *const c_void),
            surface: self.surface,
            minImageCount: image_count,
            imageFormat: self.format.format,
            imageColorSpace: self.format.colorSpace,
            imageExtent: extent,
            imageArrayLayers: 1,
            imageUsage: VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT | if self.readable { caps.supportedUsageFlags & VK_IMAGE_USAGE_TRANSFER_SRC_BIT } else { 0 },
            imageSharingMode: VK_SHARING_MODE_EXCLUSIVE,
            preTransform: transform,
            compositeAlpha: alpha,
            presentMode: present_mode,
            clipped: 1,
            oldSwapchain: old,
            ..Default::default()
        };
        self.swapchain = VK_NULL_HANDLE;
        let created = unsafe { (fns.vkCreateSwapchainKHR)(gpu.device, &info, null(), &mut self.swapchain) };
        unsafe { (fns.vkDestroySwapchainKHR)(gpu.device, old, null()) };
        check("vkCreateSwapchainKHR", created)?;

        self.images = enumerate("vkGetSwapchainImagesKHR", |n, p| unsafe { (fns.vkGetSwapchainImagesKHR)(gpu.device, self.swapchain, n, p) })?;
        for i in 0..self.images.len() {
            let view = gpu.create_image_view(self.images[i], self.format.format)?;
            self.views.push(view);
            let semaphore = self.semaphore()?;
            self.drawn.push(semaphore);
        }
        (self.width, self.height, self.requested, self.stale) = (extent.width, extent.height, (width, height), false);
        Ok(())
    }
}

impl SwapchainTarget {
    /// The serial of the window this target was made for (Android, see
    /// `create_android_target`; 0 elsewhere).
    pub fn window_serial(&self) -> u32 {
        self.window_serial
    }
}

impl Drop for SwapchainTarget {
    fn drop(&mut self) {
        let gpu = self.gpu.clone();
        gpu.wait_idle();
        self.destroy_images();
        unsafe {
            for semaphore in self.acquired.drain(..) {
                (gpu.fns.vkDestroySemaphore)(gpu.device, semaphore, null());
            }
            if let Some(fns) = &gpu.swapchain_fns {
                (fns.vkDestroySwapchainKHR)(gpu.device, self.swapchain, null());
            }
            if let Some(fns) = &gpu.surface_fns {
                (fns.vkDestroySurfaceKHR)(gpu.instance, self.surface, null());
            }
        }
    }
}

/// The size and the transform of the swapchain's images. The renderer
/// draws upright frames. Android gives a turned device as
/// `currentTransform` (90 or 270 degrees): then the images get the
/// identity transform, and the system turns the frame (one pass of its
/// compositor). With `currentTransform` as the transform, the frame would
/// show turned. Drivers differ in the orientation of `currentExtent` (the
/// display's own one, or the turned one), so the images take the
/// orientation of the window (`window`, the size asked for).
fn upright(caps: &VkSurfaceCapabilitiesKHR, extent: VkExtent2D, window: (u32, u32)) -> (VkExtent2D, VkFlags) {
    if caps.currentTransform == VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR || caps.supportedTransforms & VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR == 0 {
        return (extent, caps.currentTransform);
    }
    let landscape = |w: u32, h: u32| w > h;
    let extent = if landscape(extent.width, extent.height) != landscape(window.0, window.1) {
        VkExtent2D { width: extent.height, height: extent.width }
    } else {
        extent
    };
    (extent, VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR)
}

#[cfg(test)]
mod upright_tests {
    use super::*;

    fn caps(current: VkFlags, supported: VkFlags) -> VkSurfaceCapabilitiesKHR {
        VkSurfaceCapabilitiesKHR { currentTransform: current, supportedTransforms: supported, ..Default::default() }
    }

    #[test]
    fn a_turned_surface_gets_upright_images_of_the_turned_size() {
        let portrait = VkExtent2D { width: 1080, height: 2400 };
        let all = VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR | VK_SURFACE_TRANSFORM_ROTATE_90_BIT_KHR | VK_SURFACE_TRANSFORM_ROTATE_270_BIT_KHR;
        let landscape = VkExtent2D { width: 2400, height: 1080 };
        let window = (2400, 1080);
        // the extent in the display's own orientation, or already turned
        let (e, t) = upright(&caps(VK_SURFACE_TRANSFORM_ROTATE_90_BIT_KHR, all), portrait, window);
        assert_eq!((e.width, e.height, t), (2400, 1080, VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR));
        let (e, t) = upright(&caps(VK_SURFACE_TRANSFORM_ROTATE_90_BIT_KHR, all), landscape, window);
        assert_eq!((e.width, e.height, t), (2400, 1080, VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR));
        let (e, t) = upright(&caps(VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR, all), portrait, (1080, 2400));
        assert_eq!((e.width, e.height, t), (1080, 2400, VK_SURFACE_TRANSFORM_IDENTITY_BIT_KHR));
        // no identity offered: as the surface says
        let (e, t) = upright(&caps(VK_SURFACE_TRANSFORM_ROTATE_90_BIT_KHR, VK_SURFACE_TRANSFORM_ROTATE_90_BIT_KHR), portrait, window);
        assert_eq!((e.width, e.height, t), (1080, 2400, VK_SURFACE_TRANSFORM_ROTATE_90_BIT_KHR));
    }
}

/// The present scaling to ask for, from what the surface offers: one to
/// one at the top-left corner, or `None` when that is not offered (then
/// the swapchain is made as before, without the struct).
fn one_to_one_scaling(queried: bool, offered: &VkSurfacePresentScalingCapabilitiesEXT) -> Option<VkSwapchainPresentScalingCreateInfoEXT> {
    let can = queried
        && offered.supportedPresentScaling & VK_PRESENT_SCALING_ONE_TO_ONE_BIT_EXT != 0
        && offered.supportedPresentGravityX & VK_PRESENT_GRAVITY_MIN_BIT_EXT != 0
        && offered.supportedPresentGravityY & VK_PRESENT_GRAVITY_MIN_BIT_EXT != 0;
    can.then(|| VkSwapchainPresentScalingCreateInfoEXT {
        scalingBehavior: VK_PRESENT_SCALING_ONE_TO_ONE_BIT_EXT,
        presentGravityX: VK_PRESENT_GRAVITY_MIN_BIT_EXT,
        presentGravityY: VK_PRESENT_GRAVITY_MIN_BIT_EXT,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn present_scaling_is_one_to_one_at_the_top_left_when_offered() {
        let all = VkSurfacePresentScalingCapabilitiesEXT { supportedPresentScaling: 0x7, supportedPresentGravityX: 0x7, supportedPresentGravityY: 0x7, ..Default::default() };
        let chosen = one_to_one_scaling(true, &all).expect("offered");
        let want = (VK_PRESENT_SCALING_ONE_TO_ONE_BIT_EXT, VK_PRESENT_GRAVITY_MIN_BIT_EXT, VK_PRESENT_GRAVITY_MIN_BIT_EXT);
        assert_eq!((chosen.scalingBehavior, chosen.presentGravityX, chosen.presentGravityY), want);
        assert_eq!(chosen.sType, VK_STRUCTURE_TYPE_SWAPCHAIN_PRESENT_SCALING_CREATE_INFO_EXT);
        // only stretching, or no top-left gravity, or the query failed: as before
        let stretch = VkSurfacePresentScalingCapabilitiesEXT { supportedPresentScaling: 0x4, ..all };
        assert!(one_to_one_scaling(true, &stretch).is_none());
        let centered = VkSurfacePresentScalingCapabilitiesEXT { supportedPresentGravityX: 0x4, ..all };
        assert!(one_to_one_scaling(true, &centered).is_none());
        assert!(one_to_one_scaling(false, &all).is_none());
    }
}
