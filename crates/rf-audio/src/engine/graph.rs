//! The compiled graph: what the audio thread runs.
//!
//! The app's thread keeps the mixer as a model (`Model`) and, when its
//! shape changes, compiles it into a [`Compiled`]: tracks in a list, buses
//! in an order where every bus only feeds buses after it (the master is
//! last), sends grouped by the node they leave, all buffers allocated. The
//! audio thread gets it through the command queue and swaps it in whole;
//! it copies the running state (parameter values and ramps, play
//! positions, oscillator phases, meter state) of every node that was in the
//! old graph, so a change of shape makes no click.

use super::{Source, SourceKind};
use crate::clip::Clip;
use crate::dsp::interp::Interp;
use crate::dsp::meter::{LoudnessState, MeterSlot, RmsState};
use crate::dsp::pan::PanLaw;
use crate::dsp::param::{Lane, ParamState};
use crate::dsp::tone::{Osc, Wave};
use std::sync::Arc;

/// Parameter slots of a node. Tracks use all; buses the first three;
/// sends only `GAIN`.
pub(crate) const GAIN: usize = 0;
pub(crate) const PAN: usize = 1;
pub(crate) const MUTE: usize = 2;
pub(crate) const TONE_FREQ: usize = 3;
pub(crate) const TONE_LEVEL: usize = 4;
pub(crate) const SPEED: usize = 5;
pub(crate) const TRACK_PARAMS: usize = 6;
pub(crate) const BUS_PARAMS: usize = 3;

/// "No index".
pub(crate) const NONE: u32 = u32::MAX;

/// The meters of every node slot, shared by the app and the audio thread.
pub struct MeterBank {
    pub(crate) slots: Box<[MeterSlot]>,
}

impl MeterBank {
    pub(crate) fn new(n: usize) -> MeterBank {
        let slots: Box<[MeterSlot]> = (0..n).map(|_| MeterSlot::default()).collect();
        for s in slots.iter() {
            s.clear();
        }
        MeterBank { slots }
    }
}

/// Where a node slot is in a compiled graph.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SlotRef {
    Empty,
    Track(u32),
    Bus(u32),
    Send(u32),
}

/// Where a clip player is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct PlayState {
    /// Position in the clip, 32.32 fixed-point frames.
    pub pos: u64,
    pub playing: bool,
    /// An engine frame to start at (`u64::MAX`: none), from `start_pos`.
    pub start_at: u64,
    pub start_pos: u64,
    /// An engine frame to stop at (`u64::MAX`: none).
    pub stop_at: u64,
}

impl Default for PlayState {
    fn default() -> PlayState {
        PlayState { pos: 0, playing: false, start_at: u64::MAX, start_pos: 0, stop_at: u64::MAX }
    }
}

/// The running state of a track: plain data, copied across swaps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TrackState {
    pub params: [ParamState; TRACK_PARAMS],
    pub osc: Osc,
    pub play: PlayState,
    pub rms: RmsState,
}

/// The source of a track as the audio thread sees it.
pub(crate) enum SourceRt {
    Silence,
    Tone(Wave),
    Clip {
        clip: Arc<Clip>,
        interp: Interp,
        /// The loop in frames, when looping (`start < end <= frames`).
        looping: Option<(u64, u64)>,
        /// Clip frames per engine frame at speed 1, times 2^32.
        step: f64,
    },
    Input {
        channel: u16,
        stereo: bool,
    },
}

pub(crate) struct TrackRt {
    pub slot: u32,
    /// Its index in the graph before (`NONE` for a new track).
    pub prev: u32,
    pub state: TrackState,
    pub source: SourceRt,
    pub law: PanLaw,
    /// The bus it feeds (an index in `Compiled::buses`).
    pub out: u32,
    /// Its sends: `sends[start..end]`.
    pub sends: (u32, u32),
    pub lanes: [Option<Arc<Lane>>; TRACK_PARAMS],
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct BusState {
    pub params: [ParamState; BUS_PARAMS],
    pub rms: RmsState,
}

pub(crate) struct BusRt {
    pub slot: u32,
    pub prev: u32,
    pub state: BusState,
    /// The bus it feeds; `NONE` for the master (it feeds the device).
    pub out: u32,
    pub sends: (u32, u32),
    pub lanes: [Option<Arc<Lane>>; BUS_PARAMS],
}

pub(crate) struct SendRt {
    pub prev: u32,
    pub gain: ParamState,
    pub to: u32,
    pub pre_fader: bool,
    pub lane: Option<Arc<Lane>>,
}

/// A graph ready to run. Everything the audio thread needs is allocated.
pub(crate) struct Compiled {
    pub tracks: Box<[TrackRt]>,
    /// In feed order; the master is last.
    pub buses: Box<[BusRt]>,
    pub sends: Box<[SendRt]>,
    pub slots: Box<[SlotRef]>,
    /// Two channels of `max_frames` per bus.
    pub bus_bufs: Box<[f32]>,
    pub max_frames: usize,
    pub master_loudness: LoudnessState,
    pub meters: Arc<MeterBank>,
}

impl Compiled {
    /// Copies the running state of every node that was in `old` (by the
    /// `prev` indices the compiler wrote). No allocation.
    pub fn carry_from(&mut self, old: &Compiled) {
        for t in self.tracks.iter_mut() {
            if let Some(o) = old.tracks.get(t.prev as usize) {
                t.state = o.state;
            }
        }
        for b in self.buses.iter_mut() {
            if let Some(o) = old.buses.get(b.prev as usize) {
                b.state = o.state;
            }
        }
        for s in self.sends.iter_mut() {
            if let Some(o) = old.sends.get(s.prev as usize) {
                s.gain = o.gain;
            }
        }
        self.master_loudness.clone_from(&old.master_loudness);
    }

    /// Where a slot is now.
    #[inline]
    pub fn slot(&self, slot: u32) -> SlotRef {
        self.slots.get(slot as usize).copied().unwrap_or(SlotRef::Empty)
    }
}

/// The source of a track at compile time.
pub(crate) fn source_rt(src: &Source, loop_range: Option<(u64, u64)>, engine_rate: u32) -> SourceRt {
    match &src.kind {
        SourceKind::Silence => SourceRt::Silence,
        SourceKind::Tone { wave, .. } => SourceRt::Tone(*wave),
        SourceKind::Clip { clip, interp } => {
            let frames = clip.frames() as u64;
            let looping = loop_range.map(|(a, b)| (a.min(frames), b.min(frames))).filter(|(a, b)| a < b);
            let step = clip.sample_rate() as f64 / engine_rate.max(1) as f64 * 4_294_967_296.0;
            SourceRt::Clip { clip: clip.clone(), interp: *interp, looping, step }
        }
        SourceKind::Input { channel, stereo } => SourceRt::Input { channel: *channel, stereo: *stereo },
    }
}
