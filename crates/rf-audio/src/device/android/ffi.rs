//! The AAudio names used by the AAudio host: the library link, constants,
//! callback types and C functions, written by hand from the NDK header
//! `aaudio/AAudio.h`. Names stay as in the header so they are easy to
//! look up. This file holds no logic. The result codes are in
//! [`super::logic`], so the tests can use them.
//!
//! Every function here is in `libaaudio.so` since API level 26 (the usage
//! and the content type since 28). The app's minimum is API 30, and the
//! library is linked (not opened at run time): a function of a level
//! after 30 must not be added here.

#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_void};

/// `AAudioStream`: opaque.
#[repr(C)]
pub struct AAudioStream {
    _p: [u8; 0],
}

/// `AAudioStreamBuilder`: opaque.
#[repr(C)]
pub struct AAudioStreamBuilder {
    _p: [u8; 0],
}

pub type aaudio_result_t = i32;
pub const AAUDIO_OK: aaudio_result_t = 0;

// aaudio_direction_t
pub const AAUDIO_DIRECTION_OUTPUT: i32 = 0;
pub const AAUDIO_DIRECTION_INPUT: i32 = 1;

// aaudio_format_t
pub const AAUDIO_FORMAT_PCM_FLOAT: i32 = 2;

// aaudio_sharing_mode_t
pub const AAUDIO_SHARING_MODE_EXCLUSIVE: i32 = 0;
pub const AAUDIO_SHARING_MODE_SHARED: i32 = 1;

// aaudio_performance_mode_t
pub const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: i32 = 12;

// aaudio_data_callback_result_t
pub const AAUDIO_CALLBACK_RESULT_CONTINUE: i32 = 0;

/// `AAUDIO_UNSPECIFIED`: let AAudio choose (rate, channels).
pub const AAUDIO_UNSPECIFIED: i32 = 0;

/// `CLOCK_MONOTONIC` of `<time.h>` (a `clockid_t`, an `int` on Android).
pub const CLOCK_MONOTONIC: i32 = 1;

/// `AAudioStream_dataCallback`.
pub type AAudioStream_dataCallback = unsafe extern "C" fn(stream: *mut AAudioStream, user: *mut c_void, data: *mut c_void, frames: i32) -> i32;
/// `AAudioStream_errorCallback`.
pub type AAudioStream_errorCallback = unsafe extern "C" fn(stream: *mut AAudioStream, user: *mut c_void, error: aaudio_result_t);

#[link(name = "aaudio")]
unsafe extern "C" {
    pub fn AAudio_convertResultToText(code: aaudio_result_t) -> *const c_char;
    pub fn AAudio_createStreamBuilder(builder: *mut *mut AAudioStreamBuilder) -> aaudio_result_t;

    pub fn AAudioStreamBuilder_setDirection(b: *mut AAudioStreamBuilder, direction: i32);
    pub fn AAudioStreamBuilder_setSampleRate(b: *mut AAudioStreamBuilder, rate: i32);
    pub fn AAudioStreamBuilder_setChannelCount(b: *mut AAudioStreamBuilder, channels: i32);
    pub fn AAudioStreamBuilder_setFormat(b: *mut AAudioStreamBuilder, format: i32);
    pub fn AAudioStreamBuilder_setSharingMode(b: *mut AAudioStreamBuilder, mode: i32);
    pub fn AAudioStreamBuilder_setPerformanceMode(b: *mut AAudioStreamBuilder, mode: i32);
    /// API 28.
    pub fn AAudioStreamBuilder_setUsage(b: *mut AAudioStreamBuilder, usage: i32);
    /// API 28.
    pub fn AAudioStreamBuilder_setContentType(b: *mut AAudioStreamBuilder, content_type: i32);
    pub fn AAudioStreamBuilder_setDataCallback(b: *mut AAudioStreamBuilder, cb: Option<AAudioStream_dataCallback>, user: *mut c_void);
    pub fn AAudioStreamBuilder_setErrorCallback(b: *mut AAudioStreamBuilder, cb: Option<AAudioStream_errorCallback>, user: *mut c_void);
    pub fn AAudioStreamBuilder_openStream(b: *mut AAudioStreamBuilder, stream: *mut *mut AAudioStream) -> aaudio_result_t;
    pub fn AAudioStreamBuilder_delete(b: *mut AAudioStreamBuilder) -> aaudio_result_t;

    pub fn AAudioStream_close(s: *mut AAudioStream) -> aaudio_result_t;
    pub fn AAudioStream_requestStart(s: *mut AAudioStream) -> aaudio_result_t;
    pub fn AAudioStream_requestStop(s: *mut AAudioStream) -> aaudio_result_t;
    pub fn AAudioStream_getState(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_waitForStateChange(s: *mut AAudioStream, input_state: i32, next_state: *mut i32, timeout_ns: i64) -> aaudio_result_t;
    pub fn AAudioStream_setBufferSizeInFrames(s: *mut AAudioStream, frames: i32) -> aaudio_result_t;
    pub fn AAudioStream_getBufferSizeInFrames(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getFramesPerBurst(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getBufferCapacityInFrames(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getFramesPerDataCallback(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getXRunCount(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getSampleRate(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getChannelCount(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getFormat(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getSharingMode(s: *mut AAudioStream) -> i32;
    pub fn AAudioStream_getTimestamp(s: *mut AAudioStream, clock: i32, frame: *mut i64, time_ns: *mut i64) -> aaudio_result_t;
}
