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
use crate::{Attachment, VulkanRenderer};
use rf_render::gpu::PresentMode;
use rf_render::{DisplayList, Overlay};
use rf_text::FontCollection;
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
    /// The window system fixes the image size to the window's
    /// (`currentExtent`: X11, Windows), and may scale an image of another
    /// size: present scaling is asked for (see `present_scaling`).
    fixed_size: bool,
    /// The last swapchain was made with present scaling one to one.
    one_to_one: bool,
}

// SAFETY: as for the renderer: plain handles, used through `&mut`.
unsafe impl Send for SwapchainTarget {}

/// What [`VulkanRenderer::present_frame`] does right before the frame
/// goes to the window system.
///
/// Why: on Wayland the window must say how the compositor shows a buffer
/// (`wp_viewport`) and which configure the frame answers
/// (`xdg_surface.ack_configure`) before the commit, and the commit happens
/// inside `vkQueuePresentKHR`. With `wait`, the GPU has finished the frame
/// when `before` runs: the compositor (which holds a commit until its
/// buffer is drawn) then applies the ack and the new buffer together, and
/// never shows the old frame in a window of the new size.
#[derive(Default)]
pub struct PresentHook<'a> {
    /// Wait until the GPU has drawn the frame before `before` and the present.
    pub wait: bool,
    /// Called with the size of the swapchain image (device pixels) right
    /// before the present. Not called when no image came in time
    /// ([`SwapchainTarget::skipped`]): then nothing is presented.
    pub before: Option<&'a mut dyn FnMut(u32, u32)>,
}

fn missing(what: &str) -> Error {
    Error::Unsupported(format!("{what} is not available in this Vulkan instance or device"))
}

impl VulkanRenderer {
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
            fixed_size,
            one_to_one: false,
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

    /// Draw `list` into the window and show it. `width` and `height` are the
    /// window size in device pixels; a change makes a new swapchain.
    /// `scale` = device pixels per logical pixel; `clear` is straight alpha
    /// 0xAARRGGBB. Waits for the GPU when it is two frames behind, and for
    /// the window's next image at most [`ACQUIRE_TIMEOUT`] (then the frame
    /// is left out: [`SwapchainTarget::skipped`]).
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
        self.present_with_overlay(target, list, None, fonts, width, height, scale, clear)
    }

    /// [`VulkanRenderer::present`] with a tool's picture on top (the
    /// profiler's overlay, from a UI of its own that shares `fonts`). Its
    /// CPU work is recorded on the overlay's lane and its GPU time on the
    /// lane "GPU tools", so neither counts as the app's.
    #[allow(clippy::too_many_arguments)]
    pub fn present_with_overlay(
        &mut self,
        target: &mut SwapchainTarget,
        list: &DisplayList,
        overlay: Option<Overlay>,
        fonts: &FontCollection,
        width: u32,
        height: u32,
        scale: f32,
        clear: u32,
    ) -> Result<(), Error> {
        self.present_frame(target, list, overlay, fonts, (width, height), scale, clear, &mut PresentHook::default())
    }

    /// [`VulkanRenderer::present_with_overlay`] with a [`PresentHook`]:
    /// code that runs right before the frame is given to the window system
    /// (`vkQueuePresentKHR`, which commits it on Wayland), after the GPU
    /// work was submitted (or done, with `PresentHook::wait`). `size` is
    /// the window size in device pixels.
    #[allow(clippy::too_many_arguments)]
    pub fn present_frame(
        &mut self,
        target: &mut SwapchainTarget,
        list: &DisplayList,
        overlay: Option<Overlay>,
        fonts: &FontCollection,
        size: (u32, u32),
        scale: f32,
        clear: u32,
        hook: &mut PresentHook,
    ) -> Result<(), Error> {
        let (width, height) = size;
        if width == 0 || height == 0 {
            return Ok(()); // a minimized window: nothing to draw
        }
        let gpu = self.gpu.clone();
        let fns = gpu.swapchain_fns.as_ref().ok_or_else(|| missing("VK_KHR_swapchain"))?;
        let slot = self.begin_frame()?;
        let mut index = 0;
        // Two tries: a swapchain that turns out to be out of date is made again once.
        rf_trace::zone!(acquire = "vk.acquire");
        for attempt in 0.. {
            if target.stale || target.requested != (width, height) {
                target.recreate(width, height)?;
            }
            let result = unsafe {
                (fns.vkAcquireNextImageKHR)(gpu.device, target.swapchain, ACQUIRE_TIMEOUT, target.acquired[slot], VK_NULL_HANDLE, &mut index)
            };
            target.skipped = result == VK_TIMEOUT || result == VK_NOT_READY;
            if target.skipped {
                // No image in time: nothing was recorded and the slot's
                // semaphore is untouched. The caller draws again later.
                return Ok(());
            }
            if result == VK_ERROR_OUT_OF_DATE_KHR && attempt == 0 {
                target.stale = true;
                continue;
            }
            // "suboptimal" still gave an image: draw it, then make a new swapchain
            target.stale = check("vkAcquireNextImageKHR", result)? == VK_SUBOPTIMAL_KHR;
            break;
        }
        drop(acquire);
        let image = index as usize;
        let attachment = Attachment {
            image: target.images[image],
            view: target.views[image],
            format: target.format.format,
            width: target.width,
            height: target.height,
            final_layout: VK_IMAGE_LAYOUT_PRESENT_SRC_KHR,
        };
        self.record(slot, &attachment, list, overlay, fonts, scale, clear)?;
        self.submit(slot, &[target.acquired[slot]], &[target.drawn[image]])?;
        if hook.wait {
            // the frame is drawn before the window system hears of it
            rf_trace::zone!("vk.wait_before_present");
            gpu.wait_idle();
        }
        if let Some(before) = hook.before.as_mut() {
            before(target.width, target.height);
        }
        let info = VkPresentInfoKHR {
            waitSemaphoreCount: 1,
            pWaitSemaphores: &target.drawn[image],
            swapchainCount: 1,
            pSwapchains: &target.swapchain,
            pImageIndices: &index,
            ..Default::default()
        };
        rf_trace::zone!("vk.present");
        let result = unsafe { (fns.vkQueuePresentKHR)(gpu.queue, &info) };
        if result == VK_ERROR_OUT_OF_DATE_KHR || result == VK_SUBOPTIMAL_KHR {
            target.stale = true;
            return Ok(());
        }
        check("vkQueuePresentKHR", result).map(drop)
    }
}

impl SwapchainTarget {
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
        if std::env::var_os("RF_RENDER_LOG").is_some_and(|v| !v.is_empty() && v != "0") {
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
        if self.transparent && std::env::var_os("RF_RENDER_LOG").is_some_and(|v| !v.is_empty() && v != "0") {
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
            imageUsage: VK_IMAGE_USAGE_COLOR_ATTACHMENT_BIT,
            imageSharingMode: VK_SHARING_MODE_EXCLUSIVE,
            preTransform: caps.currentTransform,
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
