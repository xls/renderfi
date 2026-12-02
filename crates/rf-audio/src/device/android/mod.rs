//! AAudio host (Android): `libaaudio.so` of the NDK, linked.
//!
//! - **Devices.** The NDK has no device list (that is the Java
//!   `AudioManager`). As on iOS, the host lists one output,
//!   `android-output`, and one input, `android-input`: the route the
//!   system picks (speaker, headphones, Bluetooth, USB, the microphone).
//!   The output's rate, channels and burst come from a stream that is
//!   opened and closed again for the list; the input is not opened for the
//!   list (that needs the permission).
//! - **Streams.** Low-latency performance mode, `f32` samples, the
//!   channel count asked for, the rate asked for (AAudio converts) or the
//!   device's own. `exclusive` asks for the exclusive sharing mode (MMAP,
//!   where the device has it); [`StreamInfo::exclusive`] says what AAudio
//!   gave. The output buffer is set to whole bursts, at least two.
//! - **Threads.** AAudio runs the data callback on a real-time thread of
//!   its own; the host does not raise any priority. The data callback cuts
//!   AAudio's buffer into parts of at most `max_frames` and calls the
//!   app's callback for each. Each stream has one more thread, the
//!   watcher, that sleeps until the error callback wakes it. The data
//!   callback's state is used again by the next AAudio stream after a
//!   reopen; a gate (two atomics) makes sure that a late callback of the
//!   closed stream does not touch it.
//! - **A new route.** When the device goes away (headphones out, a
//!   Bluetooth or USB device comes or goes), AAudio disconnects the stream
//!   and calls the error callback. That callback only wakes the watcher
//!   (AAudio forbids closing a stream there). The watcher stops and closes
//!   the stream and opens a new one with the same rate and channels and
//!   the same app callback, so the stream follows the route as on iOS.
//!   Then the host sends `DevicesChanged` and `DefaultChanged` for the
//!   stream's direction. When the new stream does not open (four tries in
//!   about 1.4 seconds) or has another format, or after any other error,
//!   the stream ends with `StreamLost`. Without an open stream the host
//!   hears of no change (the NDK has no device events before API 37).
//! - **Interruptions.** AAudio has no interruption event, and the host
//!   does not end a stream for a call or for another app (what the system
//!   does then, mute it or lower it, was not checked on a device). Audio
//!   focus is a Java API and is not asked for. A stream keeps running when
//!   the app goes to the background; the app stops it if it should.
//! - **Recording** needs `android.permission.RECORD_AUDIO` in the
//!   manifest, and the user must grant it at run time (Android asks only
//!   when the app calls `requestPermissions` through Java; until then an
//!   input stream does not open, or gives silence).
//!
//! [`StreamInfo::exclusive`]: crate::device::StreamInfo::exclusive

#[cfg(any(target_os = "android", test))]
mod logic;

#[cfg(target_os = "android")]
mod ffi;
#[cfg(target_os = "android")]
mod host;
#[cfg(target_os = "android")]
pub(crate) use host::host;
