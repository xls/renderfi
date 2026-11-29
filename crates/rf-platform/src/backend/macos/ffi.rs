//! AppKit, QuartzCore and CoreGraphics names used by the macOS backend:
//! framework links, constants from the SDK headers, and the few C functions
//! (CoreGraphics images for the CPU present path). Messages are sent with
//! `rf_objc::msg!`; this file holds no logic.
//!
//! Everything here is public API from Apple's SDK headers.

#![allow(non_upper_case_globals)]

use std::ffi::c_void;

use rf_objc::{CGFloat, Id, NSUInteger};

#[link(name = "AppKit", kind = "framework")]
unsafe extern "C" {
    pub static NSPasteboardTypeString: Id;
    pub static NSPasteboardTypeHTML: Id;
    pub static NSPasteboardTypePNG: Id;
    pub static NSPasteboardTypeFileURL: Id;
    pub static NSPasteboardTypeURL: Id;
    pub static NSAppearanceNameAqua: Id;
    pub static NSAppearanceNameDarkAqua: Id;
    pub static NSSystemColorsDidChangeNotification: Id;
    pub static NSWorkspaceAccessibilityDisplayOptionsDidChangeNotification: Id;
    pub static NSWorkspaceWillSleepNotification: Id;
    pub static NSWorkspaceDidWakeNotification: Id;
}

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    pub static NSDefaultRunLoopMode: Id;
    /// The default mode and the modes of AppKit's own loops (a window is
    /// resized, a menu is open).
    pub static NSRunLoopCommonModes: Id;
}

#[link(name = "QuartzCore", kind = "framework")]
unsafe extern "C" {
    pub static kCAGravityTopLeft: Id;
    /// The clock of `CADisplayLink` times, in seconds.
    pub fn CACurrentMediaTime() -> f64;
}

/// `CAFrameRateRange` (QuartzCore, macOS 14): the frame rates a display
/// link asks for, in frames per second. Passed by value.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CAFrameRateRange {
    pub minimum: f32,
    pub maximum: f32,
    pub preferred: f32,
}

/// `NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical`
/// (`NSActivityOptions`, a `uint64_t`): while something animates, no App
/// Nap and no timer coalescing, but the Mac may still go to sleep when
/// the user leaves it (`NSActivityUserInitiated` would stop that).
pub const ACTIVITY_ANIMATING: u64 = (0x00FF_FFFF & !(1u64 << 20)) | 0xFF_0000_0000;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    pub fn CFDataCreate(allocator: *const c_void, bytes: *const u8, length: isize) -> *const c_void;
    pub fn CFRelease(obj: *const c_void);
    /// The run loop of the calling thread (not retained).
    pub fn CFRunLoopGetCurrent() -> *const c_void;
    /// Makes the innermost run of `run_loop` return. See
    /// `Shared::wake_if_waiting`.
    pub fn CFRunLoopStop(run_loop: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    pub static kCGColorSpaceSRGB: *const c_void;
    pub fn CGColorSpaceCreateWithName(name: *const c_void) -> *const c_void;
    pub fn CGColorSpaceRelease(space: *const c_void);
    pub fn CGDataProviderCreateWithCFData(data: *const c_void) -> *const c_void;
    pub fn CGDataProviderRelease(provider: *const c_void);
    pub fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *const c_void,
        bitmap_info: u32,
        provider: *const c_void,
        decode: *const CGFloat,
        should_interpolate: bool,
        intent: i32,
    ) -> *const c_void;
    pub fn CGImageRelease(image: *const c_void);
    /// 0 stops the cursor from following the mouse (mouse events and
    /// their deltas still come), 1 lets it follow again. Returns 0
    /// (`kCGErrorSuccess`) when it worked.
    pub fn CGAssociateMouseAndMouseCursorPosition(connected: i32) -> i32;
}

/// `kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little`: the
/// bytes B, G, R, A, which is 0xAARRGGBB on a little-endian CPU.
pub const BITMAP_BGRA_PREMULTIPLIED: u32 = 2 | (2 << 12);
/// `kCGImageAlphaNoneSkipFirst | kCGBitmapByteOrder32Little`: the same
/// bytes with alpha ignored (window frames are opaque).
pub const BITMAP_BGRX: u32 = 6 | (2 << 12);

// NSEventType
pub const EVENT_LEFT_MOUSE_DOWN: NSUInteger = 1;
pub const EVENT_RIGHT_MOUSE_DOWN: NSUInteger = 3;
pub const EVENT_KEY_DOWN: NSUInteger = 10;
pub const EVENT_KEY_UP: NSUInteger = 11;
pub const EVENT_FLAGS_CHANGED: NSUInteger = 12;
pub const EVENT_APPLICATION_DEFINED: NSUInteger = 15;
pub const EVENT_OTHER_MOUSE_DOWN: NSUInteger = 25;
/// `NSEventMaskAny`.
pub const EVENT_MASK_ANY: NSUInteger = NSUInteger::MAX;

// NSEventModifierFlags
pub const MOD_SHIFT: NSUInteger = 1 << 17;
pub const MOD_CONTROL: NSUInteger = 1 << 18;
pub const MOD_OPTION: NSUInteger = 1 << 19;
pub const MOD_COMMAND: NSUInteger = 1 << 20;

// NSEventPhase
pub const PHASE_BEGAN: NSUInteger = 1;
pub const PHASE_CHANGED: NSUInteger = 4;
pub const PHASE_ENDED: NSUInteger = 8;
pub const PHASE_CANCELLED: NSUInteger = 16;

// NSWindowStyleMask
pub const STYLE_BORDERLESS: NSUInteger = 0;
pub const STYLE_TITLED: NSUInteger = 1;
pub const STYLE_CLOSABLE: NSUInteger = 2;
pub const STYLE_MINIATURIZABLE: NSUInteger = 4;
pub const STYLE_RESIZABLE: NSUInteger = 8;
pub const STYLE_FULL_SCREEN: NSUInteger = 1 << 14;
pub const STYLE_FULL_SIZE_CONTENT_VIEW: NSUInteger = 1 << 15;
/// `NSWindowTitleHidden`.
pub const TITLE_HIDDEN: isize = 1;

/// `NSBackingStoreBuffered`.
pub const BACKING_BUFFERED: NSUInteger = 2;
/// `NSWindowCollectionBehaviorFullScreenPrimary`: the green button makes
/// the window full screen.
pub const BEHAVIOR_FULL_SCREEN_PRIMARY: NSUInteger = 1 << 7;
/// `NSPopUpMenuWindowLevel`.
pub const LEVEL_POP_UP_MENU: isize = 101;
/// `NSViewWidthSizable | NSViewHeightSizable`: the view keeps filling its
/// parent.
pub const AUTORESIZE_FILL: NSUInteger = 2 | 16;
/// `NSVisualEffectBlendingModeBehindWindow`: the view shows what is behind
/// the window, blurred.
pub const EFFECT_BEHIND_WINDOW: isize = 0;
/// `NSVisualEffectStateActive`: also while the window is not the key window.
pub const EFFECT_STATE_ACTIVE: isize = 1;
/// `NSVisualEffectMaterialUnderWindowBackground` (macOS 10.14): the plain
/// blur of what is behind a window.
pub const EFFECT_MATERIAL_UNDER_WINDOW: isize = 21;
/// `NSVisualEffectMaterialSidebar`: the vibrant material of sidebars.
pub const EFFECT_MATERIAL_SIDEBAR: isize = 7;

/// `NSWindowAbove`.
pub const WINDOW_ABOVE: isize = 1;

// NSTrackingAreaOptions
pub const TRACK_ENTER_EXIT: NSUInteger = 0x01;
pub const TRACK_MOVED: NSUInteger = 0x02;
pub const TRACK_ACTIVE_IN_ACTIVE_APP: NSUInteger = 0x40;
pub const TRACK_IN_VISIBLE_RECT: NSUInteger = 0x200;

// NSDragOperation
pub const DRAG_NONE: NSUInteger = 0;
pub const DRAG_COPY: NSUInteger = 1;
pub const DRAG_LINK: NSUInteger = 2;
pub const DRAG_MOVE: NSUInteger = 16;

/// `NSApplicationActivationPolicyRegular`: a normal app with a Dock icon
/// and a menu bar (the default for bundles; a bare binary needs it set).
pub const ACTIVATION_REGULAR: isize = 0;
/// `NSTerminateCancel` and `NSTerminateNow`.
pub const TERMINATE_CANCEL: NSUInteger = 0;
pub const TERMINATE_NOW: NSUInteger = 1;
