//! CoreAudio, AudioToolbox, CoreFoundation and AVFAudio names used by the
//! CoreAudio host: framework links, constants, structs and C functions,
//! written by hand from the SDK headers (`AudioHardware.h`,
//! `AudioHardwareBase.h`, `CoreAudioBaseTypes.h`, `AudioComponent.h`,
//! `AudioUnitProperties.h`, `AUComponent.h`, `AudioOutputUnit.h`,
//! `CFString.h`, `AVAudioSessionTypes.h`). Names stay as in the headers so
//! they are easy to look up. This file holds no logic.
//!
//! The first part is the same on macOS and iOS. [`hal`] (the AudioObject
//! API and CoreFoundation) is macOS only: `AudioHardware.h` is not in the
//! iOS SDK, so an iOS build must not name those symbols. [`session`] (the
//! AVAudioSession names) is iOS only.
//!
//! Everything here is public API.

#![allow(non_upper_case_globals, non_snake_case)]

use std::ffi::c_void;

/// A four-character code as the headers write it (`'dev#'`): the first
/// byte is the high byte.
pub const fn fourcc(b: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*b)
}

pub type OSStatus = i32;
/// `AudioComponentInstance` (an `AudioUnit`): an opaque pointer.
pub type AudioUnit = *mut c_void;
/// `AudioComponent`: an opaque pointer.
pub type AudioComponent = *mut c_void;

// OSStatus values (AudioHardwareBase.h, on both systems; plain numbers).
pub const kAudioHardwareBadDeviceError: OSStatus = fourcc(b"!dev") as i32;
pub const kAudioHardwareUnsupportedOperationError: OSStatus = fourcc(b"unop") as i32;
pub const kAudioDeviceUnsupportedFormatError: OSStatus = fourcc(b"!dat") as i32;
pub const kAudioDevicePermissionsError: OSStatus = fourcc(b"!hog") as i32;
pub const kAudioUnitErr_FormatNotSupported: OSStatus = -10868;
pub const kAudioUnitErr_InvalidPropertyValue: OSStatus = -10851;

// --- Base types (CoreAudioTypes/CoreAudioBaseTypes.h) ---

pub const kAudioFormatLinearPCM: u32 = fourcc(b"lpcm");
pub const kAudioFormatFlagIsFloat: u32 = 1 << 0;
pub const kAudioFormatFlagIsPacked: u32 = 1 << 3;

pub const kAudioTimeStampHostTimeValid: u32 = 1 << 1;

/// `AudioStreamBasicDescription` (40 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct AudioStreamBasicDescription {
    pub mSampleRate: f64,
    pub mFormatID: u32,
    pub mFormatFlags: u32,
    pub mBytesPerPacket: u32,
    pub mFramesPerPacket: u32,
    pub mBytesPerFrame: u32,
    pub mChannelsPerFrame: u32,
    pub mBitsPerChannel: u32,
    pub mReserved: u32,
}

/// `AudioBuffer` (16 bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AudioBuffer {
    pub mNumberChannels: u32,
    pub mDataByteSize: u32,
    pub mData: *mut c_void,
}

/// `AudioBufferList` with room for one buffer (24 bytes on 64-bit). The
/// real list may hold more buffers after the first.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct AudioBufferList {
    pub mNumberBuffers: u32,
    pub mBuffers: [AudioBuffer; 1],
}

/// `SMPTETime` (24 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SMPTETime {
    pub mSubframes: i16,
    pub mSubframeDivisor: i16,
    pub mCounter: u32,
    pub mType: u32,
    pub mFlags: u32,
    pub mHours: i16,
    pub mMinutes: i16,
    pub mSeconds: i16,
    pub mFrames: i16,
}

/// `AudioTimeStamp` (64 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioTimeStamp {
    pub mSampleTime: f64,
    pub mHostTime: u64,
    pub mRateScalar: f64,
    pub mWordClockTime: u64,
    pub mSMPTETime: SMPTETime,
    pub mFlags: u32,
    pub mReserved: u32,
}

const _: () = assert!(std::mem::size_of::<AudioStreamBasicDescription>() == 40);
const _: () = assert!(std::mem::size_of::<AudioBuffer>() == 16);
const _: () = assert!(std::mem::size_of::<AudioBufferList>() == 24);
const _: () = assert!(std::mem::size_of::<SMPTETime>() == 24);
const _: () = assert!(std::mem::size_of::<AudioTimeStamp>() == 64);
const _: () = assert!(std::mem::size_of::<AudioComponentDescription>() == 20);

// --- Audio units (AudioToolbox) ---

pub const kAudioUnitType_Output: u32 = fourcc(b"auou");
pub const kAudioUnitManufacturer_Apple: u32 = fourcc(b"appl");

pub const kAudioUnitScope_Global: u32 = 0;
pub const kAudioUnitScope_Input: u32 = 1;
pub const kAudioUnitScope_Output: u32 = 2;

pub const kAudioUnitProperty_StreamFormat: u32 = 8;
pub const kAudioUnitProperty_MaximumFramesPerSlice: u32 = 14;
pub const kAudioUnitProperty_SetRenderCallback: u32 = 23;
pub const kAudioOutputUnitProperty_EnableIO: u32 = 2003;
pub const kAudioOutputUnitProperty_SetInputCallback: u32 = 2005;

/// `AudioComponentDescription` (20 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct AudioComponentDescription {
    pub componentType: u32,
    pub componentSubType: u32,
    pub componentManufacturer: u32,
    pub componentFlags: u32,
    pub componentFlagsMask: u32,
}

/// `AURenderCallback`.
pub type AURenderCallback = unsafe extern "C" fn(inRefCon: *mut c_void, ioActionFlags: *mut u32, inTimeStamp: *const AudioTimeStamp, inBusNumber: u32, inNumberFrames: u32, ioData: *mut AudioBufferList) -> OSStatus;

/// `AURenderCallbackStruct`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct AURenderCallbackStruct {
    pub inputProc: AURenderCallback,
    pub inputProcRefCon: *mut c_void,
}

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    pub fn AudioComponentFindNext(inComponent: AudioComponent, inDesc: *const AudioComponentDescription) -> AudioComponent;
    pub fn AudioComponentInstanceNew(inComponent: AudioComponent, outInstance: *mut AudioUnit) -> OSStatus;
    pub fn AudioComponentInstanceDispose(inInstance: AudioUnit) -> OSStatus;
    pub fn AudioUnitInitialize(inUnit: AudioUnit) -> OSStatus;
    pub fn AudioUnitUninitialize(inUnit: AudioUnit) -> OSStatus;
    pub fn AudioUnitSetProperty(inUnit: AudioUnit, inID: u32, inScope: u32, inElement: u32, inData: *const c_void, inDataSize: u32) -> OSStatus;
    pub fn AudioUnitGetProperty(inUnit: AudioUnit, inID: u32, inScope: u32, inElement: u32, outData: *mut c_void, ioDataSize: *mut u32) -> OSStatus;
    pub fn AudioUnitRender(inUnit: AudioUnit, ioActionFlags: *mut u32, inTimeStamp: *const AudioTimeStamp, inOutputBusNumber: u32, inNumberFrames: u32, ioData: *mut AudioBufferList) -> OSStatus;
    pub fn AudioOutputUnitStart(ci: AudioUnit) -> OSStatus;
    pub fn AudioOutputUnitStop(ci: AudioUnit) -> OSStatus;
}

// --- Mach (libSystem) ---

/// `mach_timebase_info_data_t`: host time ticks times `numer / denom` is
/// nanoseconds.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MachTimebaseInfo {
    pub numer: u32,
    pub denom: u32,
}

unsafe extern "C" {
    pub fn mach_timebase_info(info: *mut MachTimebaseInfo) -> i32;
}

#[cfg(target_os = "macos")]
pub use hal::*;

/// The AudioObject API (CoreAudio/AudioHardwareBase.h, AudioHardware.h),
/// the macOS output units and CoreFoundation strings. macOS only.
#[cfg(target_os = "macos")]
pub mod hal {
    use super::*;
    use std::ffi::c_char;

    pub type AudioObjectID = u32;
    pub type CFStringRef = *const c_void;

    pub const kAudioObjectSystemObject: AudioObjectID = 1;
    pub const kAudioObjectUnknown: AudioObjectID = 0;

    pub const kAudioObjectPropertyScopeGlobal: u32 = fourcc(b"glob");
    pub const kAudioObjectPropertyScopeInput: u32 = fourcc(b"inpt");
    pub const kAudioObjectPropertyScopeOutput: u32 = fourcc(b"outp");
    pub const kAudioObjectPropertyElementMain: u32 = 0;

    pub const kAudioObjectPropertyName: u32 = fourcc(b"lnam");

    pub const kAudioHardwarePropertyDevices: u32 = fourcc(b"dev#");
    pub const kAudioHardwarePropertyDefaultInputDevice: u32 = fourcc(b"dIn ");
    pub const kAudioHardwarePropertyDefaultOutputDevice: u32 = fourcc(b"dOut");
    pub const kAudioHardwarePropertyTranslateUIDToDevice: u32 = fourcc(b"uidd");

    pub const kAudioDevicePropertyDeviceUID: u32 = fourcc(b"uid ");
    pub const kAudioDevicePropertyDeviceIsAlive: u32 = fourcc(b"livn");
    pub const kAudioDevicePropertyStreamConfiguration: u32 = fourcc(b"slay");
    pub const kAudioDevicePropertyNominalSampleRate: u32 = fourcc(b"nsrt");
    pub const kAudioDevicePropertyAvailableNominalSampleRates: u32 = fourcc(b"nsr#");
    pub const kAudioDevicePropertyBufferFrameSize: u32 = fourcc(b"fsiz");
    pub const kAudioDevicePropertyBufferFrameSizeRange: u32 = fourcc(b"fsz#");
    pub const kAudioDevicePropertyLatency: u32 = fourcc(b"ltnc");
    pub const kAudioDevicePropertySafetyOffset: u32 = fourcc(b"saft");
    pub const kAudioDevicePropertyStreams: u32 = fourcc(b"stm#");
    pub const kAudioDeviceProcessorOverload: u32 = fourcc(b"over");
    pub const kAudioStreamPropertyLatency: u32 = fourcc(b"ltnc");

    pub const kAudioHardwareBadPropertySizeError: OSStatus = fourcc(b"!siz") as i32;

    /// `AudioObjectPropertyAddress` (12 bytes).
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct AudioObjectPropertyAddress {
        pub mSelector: u32,
        pub mScope: u32,
        pub mElement: u32,
    }

    /// `AudioValueRange` (16 bytes).
    #[repr(C)]
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct AudioValueRange {
        pub mMinimum: f64,
        pub mMaximum: f64,
    }

    const _: () = assert!(std::mem::size_of::<AudioObjectPropertyAddress>() == 12);

    /// `AudioObjectPropertyListenerProc`.
    pub type AudioObjectPropertyListenerProc = unsafe extern "C" fn(inObjectID: AudioObjectID, inNumberAddresses: u32, inAddresses: *const AudioObjectPropertyAddress, inClientData: *mut c_void) -> OSStatus;

    // The output units of macOS (AUComponent.h).
    pub const kAudioUnitSubType_HALOutput: u32 = fourcc(b"ahal");
    pub const kAudioUnitSubType_DefaultOutput: u32 = fourcc(b"def ");
    pub const kAudioOutputUnitProperty_CurrentDevice: u32 = 2000;

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        pub fn AudioObjectGetPropertyDataSize(inObjectID: AudioObjectID, inAddress: *const AudioObjectPropertyAddress, inQualifierDataSize: u32, inQualifierData: *const c_void, outDataSize: *mut u32) -> OSStatus;
        pub fn AudioObjectGetPropertyData(inObjectID: AudioObjectID, inAddress: *const AudioObjectPropertyAddress, inQualifierDataSize: u32, inQualifierData: *const c_void, ioDataSize: *mut u32, outData: *mut c_void) -> OSStatus;
        pub fn AudioObjectSetPropertyData(inObjectID: AudioObjectID, inAddress: *const AudioObjectPropertyAddress, inQualifierDataSize: u32, inQualifierData: *const c_void, inDataSize: u32, inData: *const c_void) -> OSStatus;
        pub fn AudioObjectAddPropertyListener(inObjectID: AudioObjectID, inAddress: *const AudioObjectPropertyAddress, inListener: AudioObjectPropertyListenerProc, inClientData: *mut c_void) -> OSStatus;
        pub fn AudioObjectRemovePropertyListener(inObjectID: AudioObjectID, inAddress: *const AudioObjectPropertyAddress, inListener: AudioObjectPropertyListenerProc, inClientData: *mut c_void) -> OSStatus;
    }

    // --- CoreFoundation ---

    pub const kCFStringEncodingUTF8: u32 = 0x0800_0100;

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        pub fn CFStringGetLength(theString: CFStringRef) -> isize;
        pub fn CFStringGetMaximumSizeForEncoding(length: isize, encoding: u32) -> isize;
        pub fn CFStringGetCString(theString: CFStringRef, buffer: *mut c_char, bufferSize: isize, encoding: u32) -> u8;
        pub fn CFStringCreateWithBytes(alloc: *const c_void, bytes: *const u8, numBytes: isize, encoding: u32, isExternalRepresentation: u8) -> CFStringRef;
        pub fn CFRelease(cf: *const c_void);
    }
}

#[cfg(target_os = "ios")]
pub use session::*;

/// The iOS output unit and the AVAudioSession names (AUComponent.h,
/// AVFAudio/AVAudioSessionTypes.h). iOS only.
#[cfg(target_os = "ios")]
pub mod session {
    use super::*;

    /// The IO unit of iOS: element 0 is the speaker side, element 1 the
    /// microphone side.
    pub const kAudioUnitSubType_RemoteIO: u32 = fourcc(b"rioc");

    /// `AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation`: other
    /// apps may start their audio again when we make the session inactive.
    pub const AVAudioSessionSetActiveOptionNotifyOthersOnDeactivation: usize = 1;

    /// `AVAudioSessionInterruptionTypeBegan`: the system took the audio
    /// away (a call, an alarm, another app) and stopped our IO units.
    pub const AVAudioSessionInterruptionTypeBegan: usize = 1;

    // `NSString *const` globals: read the value (the string), not the
    // address. Only names that iOS 16 has (the oldest target we build for).
    #[link(name = "AVFAudio", kind = "framework")]
    unsafe extern "C" {
        pub static AVAudioSessionCategoryAmbient: *mut c_void;
        pub static AVAudioSessionCategorySoloAmbient: *mut c_void;
        pub static AVAudioSessionCategoryPlayback: *mut c_void;
        pub static AVAudioSessionCategoryPlayAndRecord: *mut c_void;
        pub static AVAudioSessionInterruptionNotification: *mut c_void;
        pub static AVAudioSessionInterruptionTypeKey: *mut c_void;
        pub static AVAudioSessionRouteChangeNotification: *mut c_void;
        pub static AVAudioSessionRouteChangeReasonKey: *mut c_void;
        pub static AVAudioSessionMediaServicesWereResetNotification: *mut c_void;
    }
}
