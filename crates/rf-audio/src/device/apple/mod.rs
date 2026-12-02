//! CoreAudio host (macOS and iOS).
//!
//! Both systems play and record through an output audio unit of Apple's,
//! with the same callbacks, so the stream half is shared ([`stream`]: the
//! unit, the render and input callbacks, the stream format, time stamps,
//! errors). The device half is per OS:
//!
//! - **macOS** ([`macos`]): devices through the AudioObject property API,
//!   streams through AUHAL and the default output unit.
//! - **iOS** ([`ios`]): no device list; one default output and one default
//!   input, the route the system picks. Streams through the RemoteIO unit;
//!   the rate, buffer and category come from `AVAudioSession`.
//!
//! [`logic`] holds what needs no OS call. It is built on every OS for its
//! tests.

#[cfg(any(target_os = "macos", target_os = "ios", test))]
mod logic;

#[cfg(any(target_os = "macos", target_os = "ios"))]
mod ffi;
#[cfg(any(target_os = "macos", target_os = "ios"))]
mod stream;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
pub(crate) use macos::host;

#[cfg(target_os = "ios")]
mod ios;
#[cfg(target_os = "ios")]
pub(crate) use ios::host;
