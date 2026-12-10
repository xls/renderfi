//! Audio for renderfi apps, strong enough for a DAW.
//!
//! An optional crate: the renderfi core does not use it, and it uses
//! nothing of renderfi. A UI talks to it through its public API (see
//! `examples/mixer`).
//!
//! - [`device`]: sound devices through the OS's own APIs, with no crates:
//!   PipeWire and ALSA (opened at run time) on Linux, WASAPI on Windows,
//!   CoreAudio on macOS and iOS, AAudio on Android, Web Audio in a
//!   browser, and a null host for tests.
//! - [`Mixer`] and [`Processor`]: a real-time mixer graph. The app changes
//!   it on its own thread; the audio thread only runs it. Between them are
//!   lock-free queues; changes to the shape of the graph are compiled on
//!   the app's thread and swapped in whole.
//! - [`dsp`]: SIMD mixing kernels chosen at run time (AVX2, SSE2, NEON,
//!   scalar), pan laws, parameters with smoothing and sample-accurate
//!   automation, meters (peak, RMS, LUFS-lite), interpolation, a test tone.
//! - [`Clip`]: PCM in memory for the clip player; [`decode`] reads WAV and
//!   FLAC into one.
//!
//! The rules of the audio thread: no allocation, no locks, no system
//! calls, no waiting. The tests check the first with a counting allocator.
//! See `docs/audio.md` for the design and what comes next.

mod clip;
pub mod decode;
pub mod device;
pub mod dsp;
mod engine;
pub mod rt;

pub use clip::Clip;
pub use dsp::interp::Interp;
pub use dsp::meter::{Ballistics, Loudness, MeterReading, from_db, to_db};
pub use dsp::pan::PanLaw;
pub use dsp::param::{Curve, Lane, LanePoint, ParamEvent};
pub use dsp::tone::Wave;
pub use engine::{ClipPlayer, EngineStats, PlayInfo, Steal, InputFeed, MeterBank, MixError, Mixer, MixerConfig, ChannelId, Param, Processor, SendPoint, Source};
pub use device::{AudioCategory, CallbackInfo, DeviceEvent, DeviceId, DeviceInfo, Direction, Host, HostKind, InputCallback, OutputCallback, SampleFormat, Stream, StreamConfig, StreamInfo};
