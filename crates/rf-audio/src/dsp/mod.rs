//! The signal code: SIMD kernels, pan laws, parameters, meters,
//! interpolation and test tones. Everything here is safe on the audio
//! thread: no allocation (tables are made once, before; see
//! [`interp::warm_up`]).

pub mod interp;
pub mod meter;
pub mod pan;
pub mod param;
pub mod simd;
pub mod tone;
