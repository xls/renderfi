//! The mixer: tracks, buses, sends and a master, on a real-time graph.
//!
//! [`Mixer::new`] gives two halves:
//!
//! - [`Mixer`] stays on the app's thread. It keeps the mixer as a model,
//!   takes every change (gains, pans, routing, clips, automation), and
//!   sends it to the audio thread at [`Mixer::commit`]. A change of shape
//!   (a new track, other routing) is compiled here into a whole new graph.
//! - [`Processor`] goes to the audio thread (it is an
//!   [`OutputCallback`](crate::OutputCallback)). It reads commands from a
//!   lock-free queue, swaps in new graphs, runs the graph, and writes
//!   meters and timing into atomics. It never allocates, locks, frees or
//!   waits: old graphs go back to the app's thread through a second queue
//!   and are freed there.
//!
//! The signal path of a track: source (silence, test tone, clip player or
//! device input) → pre-fader sends → gain × mute → pan → meter →
//! post-fader sends → its output bus. A bus does the same with what comes
//! in, and the master writes the device's buffer. Everything is stereo
//! inside. Solo is solved here, on the app's side: a soloed track makes
//! every other track mute (buses stay open, so returns of soloed tracks
//! are heard).

mod graph;
mod process;

pub use graph::MeterBank;
pub use process::{InputFeed, Processor};

use crate::clip::Clip;
use crate::dsp::interp::{self, Interp};
use crate::dsp::meter::{Loudness, MeterReading};
use crate::dsp::pan::PanLaw;
use crate::dsp::param::{Curve, Lane, ParamEvent, ParamState};
use crate::dsp::simd::Level;
use crate::dsp::tone::{Osc, Wave};
use crate::rt::{Consumer, Producer, ring};
use graph::*;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use rf_util::time::Instant;

/// A channel of the mixer: a track, a bus, a send or the master.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ChannelId(u32);

impl ChannelId {
    /// The master bus. Always there.
    pub const MASTER: ChannelId = ChannelId(0);

    /// The slot number (also the index of its meter).
    pub fn index(self) -> u32 {
        self.0
    }
}

/// What a track plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub(crate) kind: SourceKind,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum SourceKind {
    Silence,
    Tone { wave: Wave, freq: f32, level: f32 },
    Clip(ClipPlayer),
    Input { channel: u16, stereo: bool },
}

impl Source {
    /// Nothing (a track that only takes its fader's place).
    pub fn silence() -> Source {
        Source { kind: SourceKind::Silence }
    }

    /// A test tone. `freq` and `level` are also parameters
    /// ([`Param::ToneFreq`], [`Param::ToneLevel`]).
    pub fn tone(wave: Wave, freq: f32, level: f32) -> Source {
        Source { kind: SourceKind::Tone { wave, freq, level } }
    }

    /// A clip player with the default voices ([`ClipPlayer::new`]) and
    /// interpolation `interp`. It is silent until [`Mixer::play`].
    pub fn clip(clip: Arc<Clip>, interp: Interp) -> Source {
        Source::clip_player(ClipPlayer { interp, ..ClipPlayer::new(clip) })
    }

    /// A clip player. It is silent until [`Mixer::play`].
    pub fn clip_player(player: ClipPlayer) -> Source {
        Source { kind: SourceKind::Clip(player) }
    }

    /// Device input: `channel` (and the next one when `stereo`) of the
    /// input stream fed through [`Mixer::input_feed`].
    pub fn input(channel: u16, stereo: bool) -> Source {
        Source { kind: SourceKind::Input { channel, stereo } }
    }
}

/// What a clip player does with a start when all its voices play.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Steal {
    /// The voice that started first stops at the new start's frame, and
    /// the new start takes its place: the newest sounds are heard. Counted
    /// in [`EngineStats::starts_stolen`]. With one voice this is a player
    /// that starts again on every start.
    #[default]
    Oldest,
    /// The new start is not played: the sounds that play go on. Counted in
    /// [`EngineStats::starts_skipped`].
    Skip,
}

/// How a clip player is made ([`Source::clip_player`]).
///
/// Every [`Mixer::play`] makes a voice: the clip plays once (or in its
/// loop) from the start's frame, and the voices of a player mix. So many
/// starts of one sound can wait for their frames, and short sounds can
/// overlap. All voices share the track's gain, pan and speed.
/// [`Mixer::stop`] stops every voice.
#[derive(Clone, Debug, PartialEq)]
pub struct ClipPlayer {
    pub clip: Arc<Clip>,
    pub interp: Interp,
    /// Voices that can play at once (1 to 256). The default, 16, is enough
    /// for UI sounds. Use 1 for a player that starts again on each start
    /// (a looped clip, a transport).
    pub max_voices: u16,
    /// Starts that can wait for their frame (1 to 1024). A start that
    /// finds the queue full is not played: counted in
    /// [`EngineStats::starts_dropped`].
    pub max_starts: u16,
    /// What a start does when every voice plays.
    pub steal: Steal,
}

impl ClipPlayer {
    /// A player of `clip`: cubic interpolation, 16 voices, 64 waiting
    /// starts, the oldest voice is stolen.
    pub fn new(clip: Arc<Clip>) -> ClipPlayer {
        ClipPlayer { clip, interp: Interp::default(), max_voices: 16, max_starts: 64, steal: Steal::Oldest }
    }
}

/// One start of a clip player ([`Mixer::play`]).
///
/// The voice keeps its speed and gain for its whole life, so a later start
/// with another pitch or level does not change it. What is heard is the
/// product: the voice's gain times the track's gain, mute and pan; the
/// voice's speed times the track's [`Param::Speed`] (and the clip's rate
/// over the engine's).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayInfo {
    /// The engine frame to start at (`None`: at once).
    pub at: Option<u64>,
    /// The frame of the clip to start from.
    pub from: u64,
    /// The voice's own speed (1.0: the clip's pitch; 0 to 16).
    pub speed: f32,
    /// The voice's own gain (linear, 1.0 = 0 dB; 0 to 64).
    pub gain: f32,
}

impl Default for PlayInfo {
    fn default() -> PlayInfo {
        PlayInfo { at: None, from: 0, speed: 1.0, gain: 1.0 }
    }
}

impl PlayInfo {
    /// Now, from the start of the clip, at speed 1 and gain 1.
    pub fn now() -> PlayInfo {
        PlayInfo::default()
    }

    /// At engine frame `frame`, from the start of the clip, at speed 1 and
    /// gain 1.
    pub fn at(frame: u64) -> PlayInfo {
        PlayInfo { at: Some(frame), ..PlayInfo::default() }
    }
}

/// A parameter of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Param {
    /// Linear gain (1.0 = 0 dB). Tracks, buses, sends, the master.
    Gain,
    /// -1 (left) to 1 (right). Tracks and buses.
    Pan,
    /// A tone's frequency in Hz.
    ToneFreq,
    /// A tone's level (linear).
    ToneLevel,
    /// A clip player's speed (1.0 = the clip's own rate; up to 16).
    Speed,
}

impl Param {
    fn index(self) -> usize {
        match self {
            Param::Gain => GAIN,
            Param::Pan => PAN,
            Param::ToneFreq => TONE_FREQ,
            Param::ToneLevel => TONE_LEVEL,
            Param::Speed => SPEED,
        }
    }
}

/// Where a send takes its signal.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SendPoint {
    /// Before the fader and pan (a cue mix).
    PreFader,
    /// After the fader and pan (an effect send): the usual one.
    #[default]
    PostFader,
}

/// Why a change was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MixError {
    /// No such node (or it was removed).
    NoNode,
    /// That node cannot do this (a send that goes to a track, a pan on a
    /// send...).
    WrongKind,
    /// The change would make the signal go around in a loop.
    Cycle,
    /// Every node slot is used ([`MixerConfig::max_nodes`]).
    Full,
}

impl std::fmt::Display for MixError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = match self {
            MixError::NoNode => "no such node",
            MixError::WrongKind => "this node cannot do that",
            MixError::Cycle => "the signal would go around in a loop",
            MixError::Full => "no free node slot",
        };
        f.write_str(s)
    }
}
impl std::error::Error for MixError {}

/// How the mixer is made.
#[derive(Clone, Debug, PartialEq)]
pub struct MixerConfig {
    pub sample_rate: u32,
    /// The most frames the graph runs at once. Bigger callbacks are cut
    /// into pieces of this size. Use the stream's
    /// [`max_frames`](crate::StreamInfo::max_frames) or more.
    pub max_frames: u32,
    /// Input channels of the input feed (0: no input).
    pub input_channels: u16,
    /// How many node slots (tracks + buses + sends + the master).
    pub max_nodes: u32,
    /// How long a gain, pan or mute change takes, so it makes no click.
    pub smoothing_ms: f32,
    /// Room for this many commands between two callbacks.
    pub queue: usize,
    /// Force a SIMD level (tests and benchmarks); `None`: the best one.
    pub simd: Option<Level>,
    /// Frames from the callback to the speaker (the stream's
    /// [`latency_frames`](crate::StreamInfo::latency_frames)). Only
    /// [`Mixer::instant_of`] uses it.
    pub output_latency_frames: u32,
}

impl MixerConfig {
    /// A config for a stream: its rate and largest callback, two inputs.
    pub fn for_stream(info: &crate::StreamInfo) -> MixerConfig {
        MixerConfig { sample_rate: info.sample_rate, max_frames: info.max_frames.max(info.buffer_frames), output_latency_frames: info.latency_frames, ..MixerConfig::default() }
    }
}

impl Default for MixerConfig {
    fn default() -> MixerConfig {
        MixerConfig { sample_rate: 48_000, max_frames: 512, input_channels: 2, max_nodes: 4096, smoothing_ms: 10.0, queue: 4096, simd: None, output_latency_frames: 0 }
    }
}

/// Timing of the audio thread, for the app.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EngineStats {
    /// Engine frames run so far.
    pub position: u64,
    pub callbacks: u64,
    /// Time of the last callback.
    pub last_ns: u64,
    /// The longest callback since the last [`Mixer::reset_worst`].
    pub worst_ns: u64,
    /// Callbacks that took longer than the audio they made.
    pub overruns: u32,
    /// Timed parameter events dropped because the queue of a parameter was
    /// full (use a lane for long automation).
    pub dropped_events: u32,
    /// Old graphs the audio thread could not hand back (the app did not
    /// call `commit` for a long time); they were leaked, not freed there.
    pub leaked: u32,
    /// Times the input feed had too little data.
    pub input_underruns: u32,
    /// The last callback's time over the time of its audio (1.0 = all of it).
    pub load: f32,
    /// Clip player voices that play now, in all tracks.
    pub voices: u32,
    /// The most voices that played at once since the last
    /// [`Mixer::reset_worst`].
    pub peak_voices: u32,
    /// Starts that took the place of a playing voice (every voice of the
    /// player played; [`Steal::Oldest`]). The old voice stopped early.
    pub starts_stolen: u32,
    /// Starts that were not played because every voice of the player
    /// played ([`Steal::Skip`]).
    pub starts_skipped: u32,
    /// Starts that were not played because the player's queue of waiting
    /// starts was full ([`ClipPlayer::max_starts`]).
    pub starts_dropped: u32,
}

pub(crate) struct SharedStats {
    /// The clock's zero for `frame0_ns`.
    pub origin: Instant,
    pub position: AtomicU64,
    pub callbacks: AtomicU64,
    pub last_ns: AtomicU64,
    pub worst_ns: AtomicU64,
    pub overruns: AtomicU32,
    pub dropped_events: AtomicU32,
    pub leaked: AtomicU32,
    pub input_underruns: AtomicU32,
    pub load: AtomicU32,
    pub voices: AtomicU32,
    pub peak_voices: AtomicU32,
    pub starts_stolen: AtomicU32,
    pub starts_skipped: AtomicU32,
    pub starts_dropped: AtomicU32,
    /// Nanoseconds from `origin` to the time the last callback would have
    /// run engine frame 0 at its pace: the callback's time less its first
    /// frame's time (`i64` bits; `i64::MIN` before the first callback).
    /// See [`Mixer::instant_of`].
    pub frame0_ns: AtomicU64,
}

impl SharedStats {
    fn new() -> SharedStats {
        let z = || AtomicU32::new(0);
        SharedStats {
            origin: Instant::now(),
            position: AtomicU64::new(0),
            callbacks: AtomicU64::new(0),
            last_ns: AtomicU64::new(0),
            worst_ns: AtomicU64::new(0),
            overruns: z(),
            dropped_events: z(),
            leaked: z(),
            input_underruns: z(),
            load: z(),
            voices: z(),
            peak_voices: z(),
            starts_stolen: z(),
            starts_skipped: z(),
            starts_dropped: z(),
            frame0_ns: AtomicU64::new(i64::MIN as u64),
        }
    }
}

/// What the app's thread sends to the audio thread.
pub(crate) enum Cmd {
    Swap(Box<Compiled>),
    Param { slot: u32, param: u8, event: ParamEvent },
    Play { slot: u32, at: u64, from: u64, rate: f32, gain: f32 },
    Stop { slot: u32, at: u64 },
    ResetLoudness,
}

#[derive(Clone)]
struct TrackModel {
    name: String,
    source: Source,
    values: [f32; TRACK_PARAMS],
    law: PanLaw,
    mute: bool,
    solo: bool,
    /// Heard after solo is solved.
    audible: bool,
    output: u32,
    loop_range: Option<(u64, u64)>,
    lanes: [Option<Arc<Lane>>; TRACK_PARAMS],
    /// The source changed: the next graph starts this track's state over.
    fresh: bool,
}

#[derive(Clone)]
struct BusModel {
    name: String,
    values: [f32; BUS_PARAMS],
    mute: bool,
    output: u32,
    lanes: [Option<Arc<Lane>>; BUS_PARAMS],
}

#[derive(Clone)]
struct SendModel {
    from: u32,
    to: u32,
    gain: f32,
    point: SendPoint,
    lane: Option<Arc<Lane>>,
}

#[derive(Clone)]
enum NodeModel {
    Track(TrackModel),
    Bus(BusModel),
    Send(SendModel),
}

/// The app's half of the mixer. See the docs of the module `engine`.
pub struct Mixer {
    cfg: MixerConfig,
    tx: Producer<Cmd>,
    garbage: Consumer<Box<Compiled>>,
    pending: VecDeque<Cmd>,
    nodes: Vec<Option<NodeModel>>,
    free: Vec<u32>,
    /// Slots removed since the last commit: free again after it, so no
    /// queued command reaches a new node in an old slot.
    freed: Vec<u32>,
    dirty: bool,
    meters: Arc<MeterBank>,
    stats: Arc<SharedStats>,
    /// Index of each slot in the graph the audio thread runs (or will run
    /// next): the `prev` of the next compile.
    layout: Vec<SlotRef>,
    input_feed: Option<InputFeed>,
    smoothing: u32,
}

const MAX_SPEED: f32 = 16.0;

impl Mixer {
    /// A mixer with only the master bus, and the processor for the audio
    /// thread. Allocates everything the processor will need.
    pub fn new(cfg: MixerConfig) -> (Mixer, Processor) {
        interp::warm_up();
        let max_nodes = cfg.max_nodes.max(1) as usize;
        let meters = Arc::new(MeterBank::new(max_nodes));
        let stats = Arc::new(SharedStats::new());
        let (tx, rx) = ring::<Cmd>(cfg.queue.max(16));
        let (gtx, grx) = ring::<Box<Compiled>>(256);
        let (feed, input) = if cfg.input_channels > 0 {
            let cap = cfg.max_frames as usize * cfg.input_channels as usize * 8;
            let (p, c) = ring::<f32>(cap);
            (Some(InputFeed::new(p, cfg.input_channels)), Some(c))
        } else {
            (None, None)
        };
        let mut nodes = vec![None; max_nodes];
        nodes[0] = Some(NodeModel::Bus(BusModel { name: "Master".into(), values: [1.0, 0.0, 1.0], mute: false, output: NONE, lanes: Default::default() }));
        let smoothing = (cfg.smoothing_ms.max(0.0) * cfg.sample_rate as f32 / 1000.0) as u32;
        let mut mixer = Mixer {
            free: (1..max_nodes as u32).rev().collect(),
            freed: Vec::new(),
            tx,
            garbage: grx,
            pending: VecDeque::new(),
            nodes,
            dirty: false,
            meters: meters.clone(),
            stats: stats.clone(),
            layout: vec![SlotRef::Empty; max_nodes],
            input_feed: feed,
            smoothing,
            cfg,
        };
        let first = mixer.compile();
        let processor = Processor::new(&mixer.cfg, first, rx, gtx, stats, input);
        (mixer, processor)
    }

    pub fn config(&self) -> &MixerConfig {
        &self.cfg
    }

    pub fn master(&self) -> ChannelId {
        ChannelId::MASTER
    }

    fn take_slot(&mut self) -> Result<u32, MixError> {
        let s = self.free.pop().ok_or(MixError::Full)?;
        self.meters.slots[s as usize].clear();
        Ok(s)
    }

    /// Adds a track that feeds the master.
    pub fn add_track(&mut self, name: &str, source: Source) -> Result<ChannelId, MixError> {
        let slot = self.take_slot()?;
        let mut values = [1.0, 0.0, 1.0, 440.0, 1.0, 1.0];
        if let SourceKind::Tone { freq, level, .. } = source.kind {
            values[TONE_FREQ] = freq;
            values[TONE_LEVEL] = level;
        }
        let t = TrackModel { name: name.into(), source, values, law: PanLaw::default(), mute: false, solo: false, audible: true, output: 0, loop_range: None, lanes: Default::default(), fresh: true };
        self.nodes[slot as usize] = Some(NodeModel::Track(t));
        self.dirty = true;
        self.solve_solo();
        Ok(ChannelId(slot))
    }

    /// Adds a bus (a group or an effect return) that feeds the master.
    pub fn add_bus(&mut self, name: &str) -> Result<ChannelId, MixError> {
        let slot = self.take_slot()?;
        self.nodes[slot as usize] = Some(NodeModel::Bus(BusModel { name: name.into(), values: [1.0, 0.0, 1.0], mute: false, output: 0, lanes: Default::default() }));
        self.dirty = true;
        Ok(ChannelId(slot))
    }

    /// Adds a send from a track or bus to a bus. The send is a node too: its
    /// gain is [`Param::Gain`] of the returned id.
    pub fn add_send(&mut self, from: ChannelId, to: ChannelId, gain: f32, point: SendPoint) -> Result<ChannelId, MixError> {
        match self.node(from)? {
            NodeModel::Track(_) => {}
            NodeModel::Bus(_) if from != ChannelId::MASTER => {}
            _ => return Err(MixError::WrongKind),
        }
        if !matches!(self.node(to)?, NodeModel::Bus(_)) || to == from {
            return Err(MixError::WrongKind);
        }
        if self.feeds(to.0, from.0) {
            return Err(MixError::Cycle);
        }
        let slot = self.take_slot()?;
        self.nodes[slot as usize] = Some(NodeModel::Send(SendModel { from: from.0, to: to.0, gain, point, lane: None }));
        self.dirty = true;
        Ok(ChannelId(slot))
    }

    /// Removes a node. Sends from and to it go too; tracks and buses that
    /// fed a removed bus feed the master. The master stays.
    pub fn remove(&mut self, node: ChannelId) -> Result<(), MixError> {
        self.node(node)?;
        if node == ChannelId::MASTER {
            return Err(MixError::WrongKind);
        }
        let mut gone = vec![node.0];
        for (i, n) in self.nodes.iter().enumerate() {
            if let Some(NodeModel::Send(s)) = n
                && (s.from == node.0 || s.to == node.0)
            {
                gone.push(i as u32);
            }
        }
        for n in self.nodes.iter_mut().flatten() {
            match n {
                NodeModel::Track(t) if t.output == node.0 => t.output = 0,
                NodeModel::Bus(b) if b.output == node.0 => b.output = 0,
                _ => {}
            }
        }
        for g in gone {
            self.nodes[g as usize] = None;
            self.freed.push(g);
        }
        self.dirty = true;
        self.solve_solo();
        Ok(())
    }

    /// Routes a track or bus into a bus (or the master).
    pub fn set_output(&mut self, node: ChannelId, bus: ChannelId) -> Result<(), MixError> {
        if !matches!(self.node(bus)?, NodeModel::Bus(_)) || node == bus {
            return Err(MixError::WrongKind);
        }
        if node == ChannelId::MASTER {
            return Err(MixError::WrongKind);
        }
        if self.feeds(bus.0, node.0) {
            return Err(MixError::Cycle);
        }
        match self.node_mut(node)? {
            NodeModel::Track(t) => t.output = bus.0,
            NodeModel::Bus(b) => b.output = bus.0,
            NodeModel::Send(_) => return Err(MixError::WrongKind),
        }
        self.dirty = true;
        Ok(())
    }

    /// Changes what a track plays (the play position starts over).
    pub fn set_source(&mut self, track: ChannelId, source: Source) -> Result<(), MixError> {
        let NodeModel::Track(t) = self.node_mut(track)? else { return Err(MixError::WrongKind) };
        if let SourceKind::Tone { freq, level, .. } = source.kind {
            t.values[TONE_FREQ] = freq;
            t.values[TONE_LEVEL] = level;
        }
        t.source = source;
        t.fresh = true;
        self.dirty = true;
        Ok(())
    }

    /// Sets a parameter, smoothly (over [`MixerConfig::smoothing_ms`]).
    pub fn set(&mut self, node: ChannelId, param: Param, value: f32) -> Result<(), MixError> {
        let v = self.check_value(node, param, value)?;
        let i = param.index();
        self.store_value(node, i, v)?;
        let frames = if matches!(param, Param::ToneFreq | Param::Speed) { 0 } else { self.smoothing };
        let curve = Curve::Linear;
        self.send(Cmd::Param { slot: node.0, param: i as u8, event: ParamEvent::Glide { value: v, frames, curve } });
        Ok(())
    }

    /// Sends a timed change of a parameter (exact to the sample). At most
    /// [`QUEUE`](crate::dsp::param::QUEUE) wait per parameter; use
    /// [`Mixer::set_lane`] for long automation.
    pub fn schedule(&mut self, node: ChannelId, param: Param, event: ParamEvent) -> Result<(), MixError> {
        self.check_value(node, param, 0.0)?;
        let event = match event {
            ParamEvent::Set { time, value } => ParamEvent::Set { time, value: self.check_value(node, param, value)? },
            ParamEvent::Ramp { start, end, value, curve } => ParamEvent::Ramp { start, end, value: self.check_value(node, param, value)?, curve },
            ParamEvent::Glide { value, frames, curve } => ParamEvent::Glide { value: self.check_value(node, param, value)?, frames, curve },
            ParamEvent::Cancel => ParamEvent::Cancel,
        };
        if let ParamEvent::Set { value, .. } | ParamEvent::Ramp { value, .. } | ParamEvent::Glide { value, .. } = event {
            self.store_value(node, param.index(), value)?;
        }
        self.send(Cmd::Param { slot: node.0, param: param.index() as u8, event });
        Ok(())
    }

    /// Gives a parameter an automation lane (`None` removes it). While a
    /// lane is set it gives the values; times are engine frames.
    pub fn set_lane(&mut self, node: ChannelId, param: Param, lane: Option<Lane>) -> Result<(), MixError> {
        self.check_value(node, param, 0.0)?;
        let lane = lane.map(Arc::new);
        let i = param.index();
        match self.node_mut(node)? {
            NodeModel::Track(t) => t.lanes[i] = lane,
            NodeModel::Bus(b) => b.lanes[i] = lane,
            NodeModel::Send(s) => s.lane = lane,
        }
        self.dirty = true;
        Ok(())
    }

    /// The gain of a track, bus, send or the master (linear).
    pub fn set_gain(&mut self, node: ChannelId, gain: f32) -> Result<(), MixError> {
        self.set(node, Param::Gain, gain)
    }

    /// The gain in dB.
    pub fn set_gain_db(&mut self, node: ChannelId, db: f32) -> Result<(), MixError> {
        self.set(node, Param::Gain, crate::dsp::meter::from_db(db))
    }

    /// The pan of a track or bus (-1 to 1).
    pub fn set_pan(&mut self, node: ChannelId, pan: f32) -> Result<(), MixError> {
        self.set(node, Param::Pan, pan)
    }

    /// The pan law of a track (for mono sources; stereo ones use balance).
    pub fn set_pan_law(&mut self, track: ChannelId, law: PanLaw) -> Result<(), MixError> {
        let NodeModel::Track(t) = self.node_mut(track)? else { return Err(MixError::WrongKind) };
        t.law = law;
        self.dirty = true;
        Ok(())
    }

    /// Mutes a track or bus (smoothly).
    pub fn set_mute(&mut self, node: ChannelId, mute: bool) -> Result<(), MixError> {
        match self.node_mut(node)? {
            NodeModel::Track(t) => t.mute = mute,
            NodeModel::Bus(b) => {
                b.mute = mute;
                b.values[MUTE] = if mute { 0.0 } else { 1.0 };
                let v = b.values[MUTE];
                let frames = self.smoothing;
                self.send(Cmd::Param { slot: node.0, param: MUTE as u8, event: ParamEvent::Glide { value: v, frames, curve: Curve::Linear } });
                return Ok(());
            }
            NodeModel::Send(_) => return Err(MixError::WrongKind),
        }
        self.solve_solo();
        Ok(())
    }

    /// Solos a track: while any track is soloed, only soloed tracks play.
    pub fn set_solo(&mut self, track: ChannelId, solo: bool) -> Result<(), MixError> {
        let NodeModel::Track(t) = self.node_mut(track)? else { return Err(MixError::WrongKind) };
        t.solo = solo;
        self.solve_solo();
        Ok(())
    }

    /// Mute and solo of a track or bus.
    pub fn mute_solo(&self, node: ChannelId) -> Option<(bool, bool)> {
        match self.node(node).ok()? {
            NodeModel::Track(t) => Some((t.mute, t.solo)),
            NodeModel::Bus(b) => Some((b.mute, false)),
            NodeModel::Send(_) => None,
        }
    }

    /// Works out which tracks are heard and sends the mute ramps of those
    /// that changed.
    fn solve_solo(&mut self) {
        let any_solo = self.nodes.iter().flatten().any(|n| matches!(n, NodeModel::Track(t) if t.solo));
        let mut cmds = Vec::new();
        for (i, n) in self.nodes.iter_mut().enumerate() {
            if let Some(NodeModel::Track(t)) = n {
                let audible = !t.mute && (!any_solo || t.solo);
                if audible != t.audible {
                    t.audible = audible;
                    t.values[MUTE] = if audible { 1.0 } else { 0.0 };
                    cmds.push(Cmd::Param { slot: i as u32, param: MUTE as u8, event: ParamEvent::Glide { value: t.values[MUTE], frames: self.smoothing, curve: Curve::Linear } });
                }
            }
        }
        for c in cmds {
            self.send(c);
        }
    }

    /// Loops a clip player between two frames of its clip (`None`: plays
    /// once to the end).
    pub fn set_loop(&mut self, track: ChannelId, range: Option<(u64, u64)>) -> Result<(), MixError> {
        let NodeModel::Track(t) = self.node_mut(track)? else { return Err(MixError::WrongKind) };
        t.loop_range = range;
        self.dirty = true;
        Ok(())
    }

    /// Starts a voice of a clip player: when, from where in the clip, and
    /// its own speed and gain ([`PlayInfo`]). A start never takes the
    /// place of another start that waits: each one plays, on a voice of
    /// its own ([`ClipPlayer`]), unless the player is full ([`Steal`],
    /// [`ClipPlayer::max_starts`]; [`EngineStats`] counts it).
    /// `WrongKind` for a node that is not a track, or a speed or gain that
    /// is not a finite number.
    pub fn play(&mut self, track: ChannelId, info: PlayInfo) -> Result<(), MixError> {
        let NodeModel::Track(_) = self.node(track)? else { return Err(MixError::WrongKind) };
        if !info.speed.is_finite() || !info.gain.is_finite() {
            return Err(MixError::WrongKind);
        }
        let (rate, gain) = (info.speed.clamp(0.0, MAX_SPEED), info.gain.clamp(0.0, 64.0));
        self.send(Cmd::Play { slot: track.0, at: info.at.unwrap_or(0), from: info.from << 32, rate, gain });
        Ok(())
    }

    /// Stops a clip player at engine frame `at` (`None`: at once): every
    /// voice that plays then, and every waiting start before `at`, stops
    /// there. Starts at `at` or later are cancelled.
    pub fn stop(&mut self, track: ChannelId, at: Option<u64>) -> Result<(), MixError> {
        let NodeModel::Track(_) = self.node(track)? else { return Err(MixError::WrongKind) };
        self.send(Cmd::Stop { slot: track.0, at: at.unwrap_or(0) });
        Ok(())
    }

    /// Starts the integrated loudness of the master again.
    pub fn reset_loudness(&mut self) {
        self.send(Cmd::ResetLoudness);
    }

    /// Sends what waits to the audio thread: a new graph first when the
    /// shape changed, then the other changes in order. Frees old graphs the
    /// audio thread gave back. Call it once per UI frame (it is cheap when
    /// nothing changed).
    pub fn commit(&mut self) {
        while self.garbage.pop().is_some() {}
        if self.dirty {
            self.dirty = false;
            let g = self.compile();
            // The new graph goes before every change made since the last
            // commit, but after the graphs that still wait (the queue was
            // full): each graph takes its state from the one before it, so
            // the audio thread must get them in the order they were made.
            let at = self.pending.iter().take_while(|c| matches!(c, Cmd::Swap(_))).count();
            self.pending.insert(at, Cmd::Swap(g));
            self.free.append(&mut self.freed);
        }
        while let Some(c) = self.pending.pop_front() {
            if let Err(c) = self.tx.push(c) {
                self.pending.push_front(c);
                break;
            }
        }
    }

    /// Changes that could not be sent yet (the queue was full).
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    fn send(&mut self, c: Cmd) {
        self.pending.push_back(c);
    }

    /// The meter of a node since the last call (peaks reset on read).
    pub fn meter(&self, node: ChannelId) -> MeterReading {
        self.meters.slots.get(node.0 as usize).map(|s| s.take()).unwrap_or_default()
    }

    /// The master's loudness.
    pub fn loudness(&self) -> Loudness {
        self.meters.slots[0].loudness()
    }

    /// Timing of the audio thread.
    pub fn stats(&self) -> EngineStats {
        let s = &self.stats;
        EngineStats {
            position: s.position.load(Ordering::Relaxed),
            callbacks: s.callbacks.load(Ordering::Relaxed),
            last_ns: s.last_ns.load(Ordering::Relaxed),
            worst_ns: s.worst_ns.load(Ordering::Relaxed),
            overruns: s.overruns.load(Ordering::Relaxed),
            dropped_events: s.dropped_events.load(Ordering::Relaxed),
            leaked: s.leaked.load(Ordering::Relaxed),
            input_underruns: s.input_underruns.load(Ordering::Relaxed),
            load: f32::from_bits(s.load.load(Ordering::Relaxed)),
            voices: s.voices.load(Ordering::Relaxed),
            peak_voices: s.peak_voices.load(Ordering::Relaxed),
            starts_stolen: s.starts_stolen.load(Ordering::Relaxed),
            starts_skipped: s.starts_skipped.load(Ordering::Relaxed),
            starts_dropped: s.starts_dropped.load(Ordering::Relaxed),
        }
    }

    /// When engine frame `frame` reaches the speaker, on the app's clock
    /// ([`rf_util::time::Instant`]): the time of the last callback, the
    /// frames between, and [`MixerConfig::output_latency_frames`]. Use it
    /// to do something at the moment a sound is heard, for example a
    /// haptic with the same frame as a click. `None` before the first
    /// callback. The error is the jitter of the callback's start (often
    /// below a millisecond) and what the host does not say of its latency.
    pub fn instant_of(&self, frame: u64) -> Option<Instant> {
        let base = self.stats.frame0_ns.load(Ordering::Relaxed) as i64;
        if base == i64::MIN {
            return None;
        }
        let rate = self.cfg.sample_rate.max(1) as i128;
        let frames = frame as i128 + self.cfg.output_latency_frames as i128;
        let ns = base as i128 + frames * 1_000_000_000 / rate;
        Some(self.stats.origin + std::time::Duration::from_nanos(ns.clamp(0, u64::MAX as i128) as u64))
    }

    /// Engine frames run so far (the clock of timed events).
    pub fn position(&self) -> u64 {
        self.stats.position.load(Ordering::Relaxed)
    }

    /// Starts the worst callback time and the peak of voices over.
    pub fn reset_worst(&self) {
        self.stats.worst_ns.store(0, Ordering::Relaxed);
        self.stats.peak_voices.store(0, Ordering::Relaxed);
    }

    /// The input feed: give it to the input stream (it is an
    /// [`InputCallback`](crate::InputCallback)). Once; `None` after, or
    /// when the config has no input channels.
    pub fn input_feed(&mut self) -> Option<InputFeed> {
        self.input_feed.take()
    }

    /// Every track, in slot order.
    pub fn tracks(&self) -> Vec<ChannelId> {
        self.nodes.iter().enumerate().filter(|(_, n)| matches!(n, Some(NodeModel::Track(_)))).map(|(i, _)| ChannelId(i as u32)).collect()
    }

    /// The name of a track or bus.
    pub fn name(&self, node: ChannelId) -> Option<&str> {
        match self.node(node).ok()? {
            NodeModel::Track(t) => Some(&t.name),
            NodeModel::Bus(b) => Some(&b.name),
            NodeModel::Send(_) => None,
        }
    }

    /// The value a parameter goes to (the last one set).
    pub fn value(&self, node: ChannelId, param: Param) -> Option<f32> {
        let i = param.index();
        match self.node(node).ok()? {
            NodeModel::Track(t) => Some(t.values[i]),
            NodeModel::Bus(b) => b.values.get(i).copied(),
            NodeModel::Send(s) => (i == GAIN).then_some(s.gain),
        }
    }

    fn node(&self, n: ChannelId) -> Result<&NodeModel, MixError> {
        self.nodes.get(n.0 as usize).and_then(|n| n.as_ref()).ok_or(MixError::NoNode)
    }

    fn node_mut(&mut self, n: ChannelId) -> Result<&mut NodeModel, MixError> {
        self.nodes.get_mut(n.0 as usize).and_then(|n| n.as_mut()).ok_or(MixError::NoNode)
    }

    /// Checks that a node has a parameter and clamps the value.
    fn check_value(&self, node: ChannelId, param: Param, v: f32) -> Result<f32, MixError> {
        let ok = matches!((self.node(node)?, param), (NodeModel::Track(_), _) | (NodeModel::Bus(_), Param::Gain | Param::Pan) | (NodeModel::Send(_), Param::Gain));
        if !ok || !v.is_finite() {
            return Err(MixError::WrongKind);
        }
        Ok(match param {
            Param::Gain | Param::ToneLevel => v.clamp(0.0, 64.0),
            Param::Pan => v.clamp(-1.0, 1.0),
            Param::ToneFreq => v.clamp(0.0, self.cfg.sample_rate as f32 / 2.0),
            Param::Speed => v.clamp(0.0, MAX_SPEED),
        })
    }

    fn store_value(&mut self, node: ChannelId, i: usize, v: f32) -> Result<(), MixError> {
        match self.node_mut(node)? {
            NodeModel::Track(t) => t.values[i] = v,
            NodeModel::Bus(b) => b.values[i] = v,
            NodeModel::Send(s) => s.gain = v,
        }
        Ok(())
    }

    /// The bus a node sends signal to directly (its output and its sends).
    fn targets(&self, slot: u32) -> Vec<u32> {
        let mut v = Vec::new();
        match self.nodes.get(slot as usize) {
            Some(Some(NodeModel::Track(t))) => v.push(t.output),
            Some(Some(NodeModel::Bus(b))) if b.output != NONE => v.push(b.output),
            _ => {}
        }
        for n in self.nodes.iter().flatten() {
            if let NodeModel::Send(s) = n
                && s.from == slot
            {
                v.push(s.to);
            }
        }
        v
    }

    /// True when signal from `a` reaches `b` (or `a == b`).
    fn feeds(&self, a: u32, b: u32) -> bool {
        let mut seen = vec![false; self.nodes.len()];
        let mut stack = vec![a];
        while let Some(x) = stack.pop() {
            if x == b {
                return true;
            }
            if std::mem::replace(&mut seen[x as usize], true) {
                continue;
            }
            stack.extend(self.targets(x));
        }
        false
    }

    /// Builds the graph of the model (on the app's thread).
    fn compile(&mut self) -> Box<Compiled> {
        let n = self.nodes.len();
        let rate = self.cfg.sample_rate;
        let mf = self.cfg.max_frames.max(1) as usize;
        // buses in feed order: a bus comes after every bus that feeds it
        let bus_slots: Vec<u32> = (0..n as u32).filter(|&s| matches!(self.nodes[s as usize], Some(NodeModel::Bus(_)))).collect();
        let mut indeg = vec![0usize; n];
        for &b in &bus_slots {
            for t in self.targets(b) {
                indeg[t as usize] += 1;
            }
        }
        let mut order: Vec<u32> = Vec::with_capacity(bus_slots.len());
        let mut ready: Vec<u32> = bus_slots.iter().copied().filter(|&b| indeg[b as usize] == 0 && b != 0).rev().collect();
        while let Some(b) = ready.pop() {
            order.push(b);
            for t in self.targets(b) {
                indeg[t as usize] -= 1;
                if indeg[t as usize] == 0 && t != 0 {
                    ready.push(t);
                }
            }
        }
        order.push(0); // the master is last
        let mut slots = vec![SlotRef::Empty; n];
        for (i, &b) in order.iter().enumerate() {
            slots[b as usize] = SlotRef::Bus(i as u32);
        }
        let bus_index = |s: u32, slots: &[SlotRef]| match slots[s as usize] {
            SlotRef::Bus(i) => i,
            _ => (order.len() - 1) as u32,
        };
        let mut sends: Vec<SendRt> = Vec::new();
        let send_range = |owner: u32, sends: &mut Vec<SendRt>, slots: &mut Vec<SlotRef>| -> (u32, u32) {
            let start = sends.len() as u32;
            for (i, node) in self.nodes.iter().enumerate() {
                if let Some(NodeModel::Send(s)) = node
                    && s.from == owner
                {
                    slots[i] = SlotRef::Send(sends.len() as u32);
                    let prev = match self.layout[i] {
                        SlotRef::Send(p) => p,
                        _ => NONE,
                    };
                    let to = bus_index(s.to, slots);
                    sends.push(SendRt { prev, gain: ParamState::new(s.gain), to, pre_fader: s.point == SendPoint::PreFader, lane: s.lane.clone() });
                }
            }
            (start, sends.len() as u32)
        };
        let mut tracks = Vec::new();
        for (i, node) in self.nodes.iter().enumerate() {
            let Some(NodeModel::Track(t)) = node else { continue };
            slots[i] = SlotRef::Track(tracks.len() as u32);
            let prev = match self.layout[i] {
                SlotRef::Track(p) if !t.fresh => p,
                _ => NONE,
            };
            let state = TrackState { params: t.values.map(ParamState::new), osc: Osc::default(), rms: Default::default() };
            let r = send_range(i as u32, &mut sends, &mut slots);
            let out = bus_index(t.output, &slots);
            tracks.push(TrackRt { slot: i as u32, prev, state, source: source_rt(&t.source, t.loop_range, rate), law: t.law, out, sends: r, lanes: t.lanes.clone(), player: player_rt(&t.source) });
        }
        let mut buses = Vec::new();
        for &b in &order {
            let Some(NodeModel::Bus(m)) = &self.nodes[b as usize] else { continue };
            let prev = match self.layout[b as usize] {
                SlotRef::Bus(p) => p,
                _ => NONE,
            };
            let r = send_range(b, &mut sends, &mut slots);
            let out = if b == 0 { NONE } else { bus_index(m.output, &slots) };
            buses.push(BusRt { slot: b, prev, state: BusState { params: m.values.map(ParamState::new), rms: Default::default() }, out, sends: r, lanes: m.lanes.clone() });
        }
        let compiled = Compiled {
            bus_bufs: vec![0.0; buses.len() * 2 * mf].into_boxed_slice(),
            tracks: tracks.into_boxed_slice(),
            buses: buses.into_boxed_slice(),
            sends: sends.into_boxed_slice(),
            slots: slots.clone().into_boxed_slice(),
            max_frames: mf,
            master_loudness: crate::dsp::meter::LoudnessState::new(rate),
            meters: self.meters.clone(),
        };
        self.layout = slots;
        for n in self.nodes.iter_mut().flatten() {
            if let NodeModel::Track(t) = n {
                t.fresh = false;
            }
        }
        Box::new(compiled)
    }
}
