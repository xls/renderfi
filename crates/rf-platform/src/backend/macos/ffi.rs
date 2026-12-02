//! AppKit, QuartzCore and CoreGraphics names used by the macOS backend:
//! framework links, constants from the SDK headers, and the few C functions
//! (CoreGraphics images for the CPU present path). Messages are sent with
//! `rf_objc::msg!`; this file holds no logic.
//!
//! Everything here is public API from Apple's SDK headers.

#![allow(non_upper_case_globals)]

use rf_objc::{Id, NSUInteger};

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

/// `NSActivityUserInitiatedAllowingIdleSystemSleep | NSActivityLatencyCritical`
/// (`NSActivityOptions`, a `uint64_t`): while something animates, no App
/// Nap and no timer coalescing, but the Mac may still go to sleep when
/// the user leaves it (`NSActivityUserInitiated` would stop that).
pub const ACTIVITY_ANIMATING: u64 = (0x00FF_FFFF & !(1u64 << 20)) | 0xFF_0000_0000;

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    /// 0 stops the cursor from following the mouse (mouse events and
    /// their deltas still come), 1 lets it follow again. Returns 0
    /// (`kCGErrorSuccess`) when it worked.
    pub fn CGAssociateMouseAndMouseCursorPosition(connected: i32) -> i32;
}

// Core Foundation, Core Graphics and Core Animation: shared with iOS.
pub use crate::backend::apple::*;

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

// NSHapticFeedbackPattern, NSHapticFeedbackPerformanceTime
pub const HAPTIC_GENERIC: isize = 0;
pub const HAPTIC_LEVEL_CHANGE: isize = 2;
pub const HAPTIC_NOW: NSUInteger = 1;
/// `NSTerminateCancel` and `NSTerminateNow`.
pub const TERMINATE_CANCEL: NSUInteger = 0;
pub const TERMINATE_NOW: NSUInteger = 1;
