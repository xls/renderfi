//! UIKit names used by the iOS backend: framework links, constants from
//! the SDK headers and the few C functions. Messages are sent with
//! `rf_objc::msg!`; this file holds no logic. Core Foundation, Core
//! Graphics and Core Animation are in `backend/apple.rs` (shared with
//! macOS).
//!
//! Everything here is public API from Apple's SDK headers.

#![allow(non_upper_case_globals)]

use std::ffi::c_char;

use rf_objc::{Bool, CGFloat, Id, NSInteger};

pub use crate::backend::apple::*;

#[link(name = "UIKit", kind = "framework")]
unsafe extern "C" {
    /// Starts UIKit. Never returns.
    pub fn UIApplicationMain(argc: i32, argv: *mut *mut c_char, principal: Id, delegate: Id) -> i32;
    pub fn UIAccessibilityIsReduceMotionEnabled() -> Bool;
    pub fn UIAccessibilityDarkerSystemColorsEnabled() -> Bool;
    pub static UIKeyboardWillChangeFrameNotification: Id;
    pub static UIKeyboardWillHideNotification: Id;
    pub static UIKeyboardFrameEndUserInfoKey: Id;
    pub static UIAccessibilityReduceMotionStatusDidChangeNotification: Id;
    pub static UIAccessibilityDarkerSystemColorsStatusDidChangeNotification: Id;
    // UITextContentType (autofill), for HTML `autocomplete`
    pub static UITextContentTypeUsername: Id;
    pub static UITextContentTypePassword: Id;
    pub static UITextContentTypeNewPassword: Id;
    pub static UITextContentTypeOneTimeCode: Id;
    pub static UITextContentTypeEmailAddress: Id;
    pub static UITextContentTypeTelephoneNumber: Id;
    pub static UITextContentTypeName: Id;
    pub static UITextContentTypeGivenName: Id;
    pub static UITextContentTypeFamilyName: Id;
    pub static UITextContentTypeNickname: Id;
    pub static UITextContentTypeOrganizationName: Id;
    pub static UITextContentTypeJobTitle: Id;
    pub static UITextContentTypeFullStreetAddress: Id;
    pub static UITextContentTypeStreetAddressLine1: Id;
    pub static UITextContentTypeStreetAddressLine2: Id;
    pub static UITextContentTypeAddressCity: Id;
    pub static UITextContentTypeAddressState: Id;
    pub static UITextContentTypePostalCode: Id;
    pub static UITextContentTypeCountryName: Id;
    pub static UITextContentTypeURL: Id;
    pub static UITextContentTypeCreditCardNumber: Id;
}

/// `UIEdgeInsets`: top, left, bottom, right in points (32 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct UIEdgeInsets {
    pub top: CGFloat,
    pub left: CGFloat,
    pub bottom: CGFloat,
    pub right: CGFloat,
}

// UITouchType
pub const TOUCH_PENCIL: NSInteger = 2;
/// A mouse or a touchpad on an iPad (`UITouchTypeIndirectPointer`).
pub const TOUCH_INDIRECT_POINTER: NSInteger = 3;

// UIEventButtonMask
pub const BUTTON_SECONDARY: NSInteger = 1 << 1;

// UIKeyModifierFlags (the same bits as AppKit's)
pub const MOD_SHIFT: NSInteger = 1 << 17;
pub const MOD_CONTROL: NSInteger = 1 << 18;
pub const MOD_OPTION: NSInteger = 1 << 19;
pub const MOD_COMMAND: NSInteger = 1 << 20;

// UIUserInterfaceStyle
pub const STYLE_DARK: NSInteger = 2;

// UIRectEdge
pub const EDGE_ALL: usize = 15;

// UIImpactFeedbackStyle
pub const IMPACT_LIGHT: NSInteger = 0;
pub const IMPACT_MEDIUM: NSInteger = 1;
pub const IMPACT_HEAVY: NSInteger = 2;
pub const IMPACT_SOFT: NSInteger = 3;
pub const IMPACT_RIGID: NSInteger = 4;

// UINotificationFeedbackType
pub const NOTIFY_SUCCESS: NSInteger = 0;
pub const NOTIFY_WARNING: NSInteger = 1;
pub const NOTIFY_ERROR: NSInteger = 2;

// UITextAutocorrectionType, UITextSpellCheckingType, UITextSmartQuotesType
pub const TRAIT_NO: NSInteger = 1;
pub const TRAIT_YES: NSInteger = 2;

// UIKeyboardType
pub const KEYBOARD_DEFAULT: NSInteger = 0;
pub const KEYBOARD_URL: NSInteger = 3;
pub const KEYBOARD_NUMBER_PAD: NSInteger = 4;
pub const KEYBOARD_PHONE_PAD: NSInteger = 5;
pub const KEYBOARD_EMAIL: NSInteger = 7;
pub const KEYBOARD_DECIMAL_PAD: NSInteger = 8;
pub const KEYBOARD_WEB_SEARCH: NSInteger = 10;

// UIReturnKeyType
pub const RETURN_DEFAULT: NSInteger = 0;
pub const RETURN_GO: NSInteger = 1;
pub const RETURN_NEXT: NSInteger = 4;
pub const RETURN_SEARCH: NSInteger = 6;
pub const RETURN_SEND: NSInteger = 7;
pub const RETURN_DONE: NSInteger = 9;

// UITextAutocapitalizationType
pub const CAPITALIZE_NONE: NSInteger = 0;
pub const CAPITALIZE_WORDS: NSInteger = 1;
pub const CAPITALIZE_SENTENCES: NSInteger = 2;
pub const CAPITALIZE_ALL: NSInteger = 3;

// CFRunLoopRunInMode results
pub const RUN_FINISHED: i32 = 1;
pub const RUN_HANDLED_SOURCE: i32 = 4;
