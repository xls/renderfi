//! Desktop settings of Windows: dark or light, the accent color, less
//! motion, high contrast, ClearType, and what we need to know about a
//! monitor.
//!
//! Reading is cheap but not free (a registry read and a few system
//! calls), so the backend keeps one [`Settings`] and reads again only on
//! `WM_SETTINGCHANGE` and its relatives (see `window.rs`).

use std::ffi::c_void;
use std::ptr::null_mut;
use rf_util::time::Instant;
use std::time::Duration;

use super::ffi::*;
use crate::backend::frame_clock::frame_interval;
use crate::utf16::to_wide;
use crate::appearance::accent_rgb;
use crate::{Appearance, Material, Subpixel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Settings {
    pub appearance: Appearance,
    /// The stripe order from the ClearType settings, for a monitor in its
    /// normal orientation. `Subpixel::None`: the user turned ClearType off
    /// (gray smoothing or none).
    pub cleartype: Subpixel,
}

impl Settings {
    pub fn read() -> Settings {
        Settings {
            appearance: Appearance {
                // No value (Windows before 10 version 1809): light.
                dark: apps_use_light_theme() == Some(false),
                accent: accent_color(),
                // "Animation effects" in the Windows settings
                reduced_motion: system_bool(SPI_GETCLIENTAREAANIMATION) == Some(false),
                high_contrast: high_contrast(),
                // "Transparency effects" in the Windows settings
                reduced_transparency: enable_transparency() == Some(false),
                // Windows has no "jump to the spot" setting (Shift+click jumps)
                scroll_jump: false,
                pointer: pointer_devices(),
            },
            cleartype: cleartype(),
        }
    }
}

/// One `BOOL` setting of `SystemParametersInfoW`.
fn system_bool(action: u32) -> Option<bool> {
    system_u32(action).map(|v| v != 0)
}

/// One 32 bit setting of `SystemParametersInfoW`.
fn system_u32(action: u32) -> Option<u32> {
    let mut value: u32 = 0;
    // SAFETY: the actions we ask for write one 32 bit value to `data`.
    let ok = unsafe { SystemParametersInfoW(action, 0, (&raw mut value).cast::<c_void>(), 0) };
    (ok != 0).then_some(value)
}

/// "Choose your default app mode" in the Windows settings. The registry
/// is the only place that has it (Windows 10 version 1809 and later).
fn apps_use_light_theme() -> Option<bool> {
    let key = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = to_wide("AppsUseLightTheme");
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: both strings end with a NUL; `value` has room for `size` bytes.
    let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&raw mut value).cast::<c_void>(), &mut size) };
    (status == 0).then_some(value != 0)
}

/// "Transparency effects" in the Windows settings (Personalization,
/// Colors). Only the registry has it.
fn enable_transparency() -> Option<bool> {
    let key = to_wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
    let name = to_wide("EnableTransparency");
    let mut value: u32 = 0;
    let mut size = size_of::<u32>() as u32;
    // SAFETY: both strings end with a NUL; `value` has room for `size` bytes.
    let status = unsafe { RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&raw mut value).cast::<c_void>(), &mut size) };
    (status == 0).then_some(value != 0)
}

/// The accent color of title bars and the taskbar.
fn accent_color() -> Option<u32> {
    let mut argb: u32 = 0;
    let mut opaque: BOOL = 0;
    // SAFETY: both pointers are valid for one value.
    let hr = unsafe { DwmGetColorizationColor(&mut argb, &mut opaque) };
    // The alpha of the colorization color is the glass strength, not part
    // of the color.
    (hr == S_OK).then(|| accent_rgb((argb >> 16) as u8, (argb >> 8) as u8, argb as u8))
}

/// A mouse (`SM_MOUSEPRESENT`) and a touch screen that is ready
/// (`SM_DIGITIZER`): a tablet without a mouse has a coarse main pointer.
fn pointer_devices() -> crate::PointerDevices {
    // SAFETY: plain queries.
    let (mouse, digitizer) = unsafe { (GetSystemMetrics(SM_MOUSEPRESENT) != 0, GetSystemMetrics(SM_DIGITIZER)) };
    let touch = digitizer & (NID_INTEGRATED_TOUCH | NID_EXTERNAL_TOUCH) != 0 && digitizer & NID_READY != 0;
    crate::PointerDevices::from_devices(mouse, touch)
}

fn high_contrast() -> bool {
    let mut hc = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, dwFlags: 0, lpszDefaultScheme: null_mut() };
    // SAFETY: `hc` has its size set, as SPI_GETHIGHCONTRAST wants.
    let ok = unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, (&raw mut hc).cast::<c_void>(), 0) };
    ok != 0 && hc.dwFlags & HCF_HIGHCONTRASTON != 0
}

/// The ClearType settings ("Adjust ClearType text" in the control panel).
fn cleartype() -> Subpixel {
    let smoothing = system_bool(SPI_GETFONTSMOOTHING).unwrap_or(false);
    let kind = system_u32(SPI_GETFONTSMOOTHINGTYPE);
    if !smoothing || kind != Some(FE_FONTSMOOTHINGCLEARTYPE) {
        return Subpixel::None;
    }
    match system_u32(SPI_GETFONTSMOOTHINGORIENTATION) {
        Some(FE_FONTSMOOTHINGORIENTATIONBGR) => Subpixel::Bgr,
        Some(FE_FONTSMOOTHINGORIENTATIONRGB) => Subpixel::Rgb,
        _ => Subpixel::Unknown,
    }
}

/// Dark or light title bar and window frame (Windows 10 version 1809 and
/// later; older versions ignore it).
pub fn set_dark_title_bar(hwnd: HWND, dark: bool) {
    let value: BOOL = dark as BOOL;
    let data = (&raw const value).cast::<c_void>();
    let size = size_of::<BOOL>() as u32;
    // SAFETY: `data` points to a BOOL of `size` bytes. An attribute
    // number that this Windows does not know gives an error and nothing
    // else.
    unsafe {
        if DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, data, size) != S_OK {
            DwmSetWindowAttribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE_OLD, data, size);
        }
    }
}

/// Ask the desktop to draw `material` behind the window: a system backdrop
/// (Windows 11 version 22H2 and later). Returns what the window shows now:
/// Mica for mica, Acrylic for every other material (it is the blurred
/// one), and none when this Windows has no system backdrops.
///
/// The backdrop is drawn behind the whole window, so the frame is extended
/// over the client area: the backdrop shows wherever the window's own
/// pixels are transparent.
pub fn set_backdrop(hwnd: HWND, material: Material) -> Material {
    let (kind, shown) = match material {
        Material::None => (DWMSBT_NONE, Material::None),
        Material::Mica => (DWMSBT_MAINWINDOW, Material::Mica),
        _ => (DWMSBT_TRANSIENTWINDOW, Material::Acrylic),
    };
    let data = (&raw const kind).cast::<c_void>();
    // SAFETY: `data` points to an i32. An attribute number that this
    // Windows does not know gives an error and nothing else. The margins
    // are a valid structure.
    unsafe {
        if DwmSetWindowAttribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, data, size_of::<i32>() as u32) != S_OK {
            return Material::None;
        }
        let all = if shown == Material::None { 0 } else { -1 };
        DwmExtendFrameIntoClientArea(hwnd, &MARGINS { left: all, right: all, top: all, bottom: all });
    }
    shown
}

/// The work area (the screen without the taskbar) of the monitor at a
/// screen position, in device pixels. An empty rectangle if Windows does
/// not tell.
pub fn work_area(at: POINT) -> RECT {
    let mut monitor = MONITORINFOEXW { cbSize: size_of::<MONITORINFOEXW>() as u32, ..Default::default() };
    // SAFETY: MONITOR_DEFAULTTONEAREST always gives a monitor; the struct
    // has its size set.
    unsafe { GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut monitor) };
    monitor.rcWork
}

/// Every monitor, for `Platform::monitors`: the rectangle in device
/// pixels of the desktop (as `Window::position` counts), the device
/// name (`\\.\DISPLAY1`) and the scale of its DPI.
pub fn monitors() -> Vec<crate::Monitor> {
    unsafe extern "system" fn each(handle: HMONITOR, _dc: HDC, _rect: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: `data` is the `Vec` of `monitors`, alive during the enumeration.
        let out = unsafe { &mut *(data as *mut Vec<crate::Monitor>) };
        let mut info = MONITORINFOEXW { cbSize: size_of::<MONITORINFOEXW>() as u32, ..Default::default() };
        let (mut dpi_x, mut dpi_y) = (USER_DEFAULT_SCREEN_DPI, USER_DEFAULT_SCREEN_DPI);
        // SAFETY: a monitor handle from the enumeration; valid out values.
        if unsafe { GetMonitorInfoW(handle, &mut info) } == 0 {
            return 1;
        }
        // SAFETY: as above; on failure the default DPI stays.
        unsafe { GetDpiForMonitor(handle, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) };
        let r = info.rcMonitor;
        let (width, height) = ((r.right - r.left).max(0) as u32, (r.bottom - r.top).max(0) as u32);
        let scale = dpi_x.max(1) as f32 / USER_DEFAULT_SCREEN_DPI as f32;
        let end = info.szDevice.iter().position(|&c| c == 0).unwrap_or(info.szDevice.len());
        out.push(crate::Monitor {
            name: String::from_utf16_lossy(&info.szDevice[..end]),
            x: r.left,
            y: r.top,
            width,
            height,
            logical_size: (crate::logical_size(width, scale), crate::logical_size(height, scale)),
            scale,
            primary: info.dwFlags & MONITORINFOF_PRIMARY != 0,
        });
        1
    }
    let mut out: Vec<crate::Monitor> = Vec::new();
    // SAFETY: no DC and no clip: every monitor; the callback gets our Vec.
    unsafe { EnumDisplayMonitors(0, std::ptr::null(), each, &mut out as *mut Vec<crate::Monitor> as LPARAM) };
    out
}

/// What we know about the monitor a window is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MonitorInfo {
    /// The handle, to see cheaply whether the window changed monitors.
    pub handle: HMONITOR,
    /// The time of one frame (from the refresh rate).
    pub frame_interval: Duration,
    /// How the picture is turned on the panel: `DMDO_*`.
    pub orientation: u32,
}

impl MonitorInfo {
    /// The monitor that shows most of `hwnd`.
    pub fn of(hwnd: HWND) -> MonitorInfo {
        // SAFETY: MONITOR_DEFAULTTONEAREST always gives a monitor.
        let handle = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let mut info = MonitorInfo { handle, frame_interval: frame_interval(0), orientation: 0 };
        let mut monitor = MONITORINFOEXW { cbSize: size_of::<MONITORINFOEXW>() as u32, ..Default::default() };
        // SAFETY: both structs have their size set and are zero otherwise,
        // which is what these calls expect.
        unsafe {
            let mut mode: DEVMODEW = std::mem::zeroed();
            mode.dmSize = size_of::<DEVMODEW>() as u16;
            if GetMonitorInfoW(handle, &mut monitor) != 0 && EnumDisplaySettingsW(monitor.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut mode) != 0 {
                info.frame_interval = frame_interval(mode.dmDisplayFrequency);
                info.orientation = mode.dmDisplayOrientation;
            }
        }
        info
    }

    /// The stripe order on this monitor, from the ClearType setting.
    ///
    /// ClearType knows the order of the panel in its normal orientation.
    /// On a turned monitor (portrait) the stripes lie the other way.
    /// `DMDO_90` means the picture is turned 90 degrees clockwise on the
    /// panel, so the panel itself stands turned 90 degrees
    /// counter-clockwise: its left edge (red, for RGB) is at the bottom.
    pub fn subpixel(&self, cleartype: Subpixel) -> Subpixel {
        let quarter_turns = match self.orientation {
            DMDO_90 => 3,
            DMDO_180 => 2,
            DMDO_270 => 1,
            _ => 0,
        };
        cleartype.rotated(quarter_turns)
    }
}

/// The last frame of the desktop compositor (DWM): when it started, the
/// time between two frames and the count of frames. This is the display's
/// clock for windows that have no swapchain to wait on. `None`: the
/// compositor does not tell (it is off, or the call failed).
pub fn compositor_frame(now: Instant) -> Option<(Instant, Duration, u64)> {
    let mut info = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
    let (mut counter, mut per_second) = (0i64, 0i64);
    // SAFETY: `info` has its size set; a null window asks for the
    // compositor's own timing. The counter calls write one value each.
    let ok = unsafe { DwmGetCompositionTimingInfo(0, &mut info) >= 0 && QueryPerformanceCounter(&mut counter) != 0 && QueryPerformanceFrequency(&mut per_second) != 0 };
    // (packed struct: copy the fields out before use)
    let (period, vblank, count) = (info.qpcRefreshPeriod, info.qpcVBlank, info.cRefresh);
    if !ok || per_second <= 0 || period == 0 || vblank == 0 {
        return None;
    }
    // counter ticks to time
    let ticks = |n: u64| Duration::from_nanos((n as u128 * 1_000_000_000 / per_second as u128) as u64);
    // the frame's time is in the units of the counter: place it by how
    // long ago (or how far ahead) it is
    let at = if vblank <= counter as u64 { now.checked_sub(ticks(counter as u64 - vblank))? } else { now.checked_add(ticks(vblank - counter as u64))? };
    Some((at, ticks(period), count))
}
