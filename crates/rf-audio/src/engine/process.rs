//! The audio thread's half of the mixer.
//!
//! Every function here runs on the audio thread: no allocation, no locks,
//! no system calls (reading the clock for the timing numbers is a vDSO or
//! user-space call on the systems we support), and no freeing: old graphs
//! go back to the app's thread.

use super::graph::*;
use super::{Cmd, MixerConfig, SharedStats, Steal};
use crate::device::{CallbackInfo, InputCallback, OutputCallback};
use crate::dsp::interp::{Interp, PAD, SINC_TAPS};
use crate::dsp::meter::{LoudnessState, MeterSlot, rms_alpha};
use crate::dsp::pan::PanLaw;
use crate::dsp::param::ParamState;
use crate::dsp::simd::{self, Kernels};
use crate::dsp::tone::phase_inc;
use crate::rt::{Consumer, Producer};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use rf_util::time::Instant;

/// The most commands read in one callback, so a flood of changes cannot
/// make one callback late. The rest wait for the next one.
const MAX_COMMANDS: usize = 1024;

/// Buffers of one block, allocated once.
struct Scratch {
    l: Box<[f32]>,
    r: Box<[f32]>,
    p: [Box<[f32]>; 4],
    gl: Box<[f32]>,
    gr: Box<[f32]>,
}

/// What every node of a block needs to know.
#[derive(Clone, Copy)]
struct Ctx<'a> {
    k: &'a Kernels,
    t0: u64,
    n: usize,
    rate: u32,
    alpha: f32,
}

/// The mixer's half for the audio thread: give it to an output stream.
/// Made by [`Mixer::new`](super::Mixer::new).
pub struct Processor {
    graph: Box<Compiled>,
    rx: Consumer<Cmd>,
    garbage: Producer<Box<Compiled>>,
    stats: Arc<SharedStats>,
    k: &'static Kernels,
    rate: u32,
    time: u64,
    max: usize,
    s: Scratch,
    input: Option<Consumer<f32>>,
    in_ch: usize,
    in_inter: Box<[f32]>,
    in_bufs: Box<[f32]>,
    alpha: (usize, f32),
}

impl Processor {
    pub(crate) fn new(cfg: &MixerConfig, graph: Box<Compiled>, rx: Consumer<Cmd>, garbage: Producer<Box<Compiled>>, stats: Arc<SharedStats>, input: Option<Consumer<f32>>) -> Processor {
        let max = cfg.max_frames.max(1) as usize;
        let buf = || vec![0.0f32; max].into_boxed_slice();
        let in_ch = if input.is_some() { cfg.input_channels as usize } else { 0 };
        let k = cfg.simd.and_then(simd::kernels_for).unwrap_or(simd::kernels());
        Processor {
            graph,
            rx,
            garbage,
            stats,
            k,
            rate: cfg.sample_rate,
            time: 0,
            max,
            s: Scratch { l: buf(), r: buf(), p: [buf(), buf(), buf(), buf()], gl: buf(), gr: buf() },
            input,
            in_ch,
            in_inter: vec![0.0; max * in_ch].into_boxed_slice(),
            in_bufs: vec![0.0; max * in_ch].into_boxed_slice(),
            alpha: (0, 0.0),
        }
    }

    /// Engine frames run so far.
    pub fn time(&self) -> u64 {
        self.time
    }

    /// The SIMD level in use.
    pub fn simd_level(&self) -> simd::Level {
        self.k.level
    }

    /// Runs the graph for `out.len() / channels` frames into `out`
    /// (interleaved). The same as the stream callback.
    pub fn render(&mut self, out: &mut [f32], channels: usize) {
        self.process(out, channels, &CallbackInfo::default());
    }

    fn apply_commands(&mut self) {
        let now = self.time;
        for _ in 0..MAX_COMMANDS {
            let Some(c) = self.rx.pop() else { break };
            match c {
                Cmd::Swap(mut g) => {
                    g.carry_from(&self.graph);
                    let old = std::mem::replace(&mut self.graph, g);
                    if let Err(old) = self.garbage.push(old) {
                        // never free here: leak it, and say so
                        std::mem::forget(old);
                        self.stats.leaked.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Cmd::Param { slot, param, event } => {
                    let g = &mut *self.graph;
                    let p = param as usize;
                    let target: Option<&mut ParamState> = match g.slot(slot) {
                        SlotRef::Track(i) => g.tracks.get_mut(i as usize).and_then(|t| t.state.params.get_mut(p)),
                        SlotRef::Bus(i) => g.buses.get_mut(i as usize).and_then(|b| b.state.params.get_mut(p)),
                        SlotRef::Send(i) if p == GAIN => g.sends.get_mut(i as usize).map(|s| &mut s.gain),
                        _ => None,
                    };
                    if let Some(ps) = target
                        && !ps.push(event, now)
                    {
                        self.stats.dropped_events.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Cmd::Play { slot, at, from, rate, gain } => {
                    if let SlotRef::Track(i) = self.graph.slot(slot)
                        && let Some(t) = self.graph.tracks.get_mut(i as usize)
                        && !t.player.starts.is_empty()
                        && !queue_start(&mut t.player, Start { at: at.max(now), from, end_at: u64::MAX, rate, gain })
                    {
                        self.stats.starts_dropped.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Cmd::Stop { slot, at } => {
                    if let SlotRef::Track(i) = self.graph.slot(slot)
                        && let Some(t) = self.graph.tracks.get_mut(i as usize)
                    {
                        stop_player(&mut t.player, at.max(now));
                    }
                }
                Cmd::ResetLoudness => self.graph.master_loudness = LoudnessState::new(self.rate),
            }
        }
    }

    /// Reads one block of input into the planar input buffers.
    fn read_input(&mut self, n: usize) {
        let ch = self.in_ch;
        let Some(input) = self.input.as_mut() else { return };
        if ch == 0 {
            return;
        }
        let want = n * ch;
        // keep the delay of the input short: drop what is far behind
        let waiting = input.len();
        if waiting > 8 * want {
            input.skip(waiting - 2 * want);
        }
        let got = input.pop_slice(&mut self.in_inter[..want]);
        if got < want {
            self.in_inter[got..want].fill(0.0);
            self.stats.input_underruns.fetch_add(1, Ordering::Relaxed);
        }
        let mf = self.max;
        for c in 0..ch {
            let dst = &mut self.in_bufs[c * mf..c * mf + n];
            for (i, d) in dst.iter_mut().enumerate() {
                *d = self.in_inter[i * ch + c];
            }
        }
    }

    /// One block of at most `max` frames.
    fn chunk(&mut self, out: &mut [f32], ch: usize, n: usize) {
        if self.alpha.0 != n {
            self.alpha = (n, rms_alpha(n, self.rate));
        }
        self.read_input(n);
        let c = Ctx { k: self.k, t0: self.time, n, rate: self.rate, alpha: self.alpha.1 };
        let g = &mut *self.graph;
        let mf = g.max_frames;
        let meters = &*g.meters;
        for b in 0..g.buses.len() {
            g.bus_bufs[2 * b * mf..2 * b * mf + n].fill(0.0);
            g.bus_bufs[(2 * b + 1) * mf..(2 * b + 1) * mf + n].fill(0.0);
        }
        let inputs = Inputs { bufs: &self.in_bufs, ch: self.in_ch, mf: self.max };
        let mut counts = Counts::default();
        for t in g.tracks.iter_mut() {
            run_track(t, &mut g.sends, &mut g.bus_bufs, mf, &mut self.s, &inputs, &c, &meters.slots[t.slot as usize], &mut counts);
        }
        if counts.stolen > 0 {
            self.stats.starts_stolen.fetch_add(counts.stolen, Ordering::Relaxed);
        }
        if counts.skipped > 0 {
            self.stats.starts_skipped.fetch_add(counts.skipped, Ordering::Relaxed);
        }
        let nb = g.buses.len();
        for bi in 0..nb {
            let b = &mut g.buses[bi];
            let (lo, hi) = g.bus_bufs.split_at_mut((2 * bi + 2) * mf);
            let (l, r) = lo[2 * bi * mf..].split_at_mut(mf);
            let (l, r) = (&mut l[..n], &mut r[..n]);
            let slot = &meters.slots[b.slot as usize];
            let base = bi + 1;
            let (sa, sb) = (b.sends.0 as usize, b.sends.1 as usize);
            for s in g.sends[sa..sb].iter_mut().filter(|s| s.pre_fader) {
                add_send(s, l, r, hi, base, mf, &mut self.s.p[3], &c);
            }
            let Scratch { p, gl, gr, .. } = &mut self.s;
            let [p0, p1, p2, _] = p;
            let st = &mut b.state;
            let gv = st.params[GAIN].render(b.lanes[GAIN].as_deref(), c.t0, &mut p0[..n]);
            let mv = st.params[MUTE].render(b.lanes[MUTE].as_deref(), c.t0, &mut p1[..n]);
            let pv = st.params[PAN].render(b.lanes[PAN].as_deref(), c.t0, &mut p2[..n]);
            match gains(PanLaw::Balance, gv, &p0[..n], mv, &p1[..n], pv, &p2[..n], &mut gl[..n], &mut gr[..n]) {
                Some((a, z)) => {
                    (c.k.scale)(l, a);
                    (c.k.scale)(r, z);
                }
                None => {
                    (c.k.mul)(l, &gl[..n]);
                    (c.k.mul)(r, &gr[..n]);
                }
            }
            meter(&c, &mut st.rms, l, r, slot);
            if b.out == NONE {
                g.master_loudness.update(l, r, slot);
            }
            for s in g.sends[sa..sb].iter_mut().filter(|s| !s.pre_fader) {
                add_send(s, l, r, hi, base, mf, &mut self.s.p[3], &c);
            }
            if b.out == NONE {
                write_out(out, ch, l, r);
            } else {
                let (dl, dr) = lr(hi, b.out as usize - base, mf, n);
                (c.k.add)(dl, l);
                (c.k.add)(dr, r);
            }
        }
        self.time += n as u64;
    }
}

impl OutputCallback for Processor {
    fn process(&mut self, out: &mut [f32], channels: usize, _info: &CallbackInfo) {
        let start = Instant::now();
        // the clock of `Mixer::instant_of`: this callback runs frame
        // `self.time` now
        let now_ns = start.saturating_duration_since(self.stats.origin).as_nanos() as i128;
        let frame0 = now_ns - self.time as i128 * 1_000_000_000 / self.rate.max(1) as i128;
        self.stats.frame0_ns.store(frame0.clamp(i64::MIN as i128 + 1, i64::MAX as i128) as i64 as u64, Ordering::Relaxed);
        self.apply_commands();
        let ch = channels.max(1);
        let frames = out.len() / ch;
        let mut done = 0;
        while done < frames {
            let n = (frames - done).min(self.max);
            self.chunk(&mut out[done * ch..(done + n) * ch], ch, n);
            done += n;
        }
        let voices: u32 = self.graph.tracks.iter().map(|t| t.player.active).sum();
        let ns = start.elapsed().as_nanos() as u64;
        let s = &self.stats;
        s.voices.store(voices, Ordering::Relaxed);
        s.peak_voices.fetch_max(voices, Ordering::Relaxed);
        s.position.store(self.time, Ordering::Relaxed);
        s.callbacks.fetch_add(1, Ordering::Relaxed);
        s.last_ns.store(ns, Ordering::Relaxed);
        s.worst_ns.fetch_max(ns, Ordering::Relaxed);
        let budget = frames as f64 * 1e9 / self.rate.max(1) as f64;
        let load = if budget > 0.0 { ns as f64 / budget } else { 0.0 };
        if load > 1.0 {
            s.overruns.fetch_add(1, Ordering::Relaxed);
        }
        s.load.store((load as f32).to_bits(), Ordering::Relaxed);
    }
}

/// The input stream's callback: puts what the device recorded into a
/// lock-free queue that tracks with an input source read from.
/// Made by [`Mixer::input_feed`](super::Mixer::input_feed).
pub struct InputFeed {
    tx: Producer<f32>,
    channels: u16,
    overflows: Arc<AtomicU32>,
}

impl InputFeed {
    pub(crate) fn new(tx: Producer<f32>, channels: u16) -> InputFeed {
        InputFeed { tx, channels, overflows: Arc::new(AtomicU32::new(0)) }
    }

    /// Times the queue was full and input was dropped.
    pub fn overflows(&self) -> Arc<AtomicU32> {
        self.overflows.clone()
    }

    /// Feeds interleaved samples with the mixer's channel count (what the
    /// callback does; also for tests).
    pub fn push(&mut self, samples: &[f32]) {
        if self.tx.push_slice(samples) < samples.len() {
            self.overflows.fetch_add(1, Ordering::Relaxed);
        }
    }
}

impl InputCallback for InputFeed {
    fn capture(&mut self, input: &[f32], channels: usize, _info: &CallbackInfo) {
        let want = self.channels as usize;
        if channels == want {
            self.push(input);
            return;
        }
        // another channel count: frame by frame, missing channels as zeros
        for frame in input.chunks_exact(channels.max(1)) {
            for c in 0..want {
                let v = frame.get(c).copied().unwrap_or(0.0);
                if self.tx.push(v).is_err() {
                    self.overflows.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            }
        }
    }
}

struct Inputs<'a> {
    bufs: &'a [f32],
    ch: usize,
    mf: usize,
}

impl Inputs<'_> {
    fn channel(&self, c: usize, n: usize) -> Option<&[f32]> {
        (c < self.ch).then(|| &self.bufs[c * self.mf..c * self.mf + n])
    }
}

/// The two channels of bus `idx` in `buf` (which starts at a bus).
#[inline]
fn lr(buf: &mut [f32], idx: usize, mf: usize, n: usize) -> (&mut [f32], &mut [f32]) {
    let (l, r) = buf[2 * idx * mf..(2 * idx + 2) * mf].split_at_mut(mf);
    (&mut l[..n], &mut r[..n])
}

/// Adds a send's share of `l`/`r` into its bus. `buf` starts at bus
/// `base`; the send's bus is at or after it.
#[allow(clippy::too_many_arguments)]
fn add_send(s: &mut SendRt, l: &[f32], r: &[f32], buf: &mut [f32], base: usize, mf: usize, tmp: &mut [f32], c: &Ctx) {
    let n = c.n;
    let g = s.gain.render(s.lane.as_deref(), c.t0, &mut tmp[..n]);
    let (dl, dr) = lr(buf, s.to as usize - base, mf, n);
    match g {
        Some(0.0) => {}
        Some(g) => {
            (c.k.add_scaled)(dl, l, g);
            (c.k.add_scaled)(dr, r, g);
        }
        None => {
            (c.k.add_mul)(dl, l, &tmp[..n]);
            (c.k.add_mul)(dr, r, &tmp[..n]);
        }
    }
}

/// Left and right gains of a block from gain, mute and pan: two numbers
/// when none moves, else one pair per sample in `gl`/`gr`.
#[allow(clippy::too_many_arguments)]
#[inline]
fn gains(law: PanLaw, gv: Option<f32>, g: &[f32], mv: Option<f32>, m: &[f32], pv: Option<f32>, p: &[f32], gl: &mut [f32], gr: &mut [f32]) -> Option<(f32, f32)> {
    if let (Some(g), Some(m), Some(p)) = (gv, mv, pv) {
        let (a, b) = law.gains(p);
        return Some((g * m * a, g * m * b));
    }
    let n = gl.len();
    // gain times mute into gl
    match (gv, mv) {
        (Some(g), Some(m)) => gl.fill(g * m),
        (Some(g), None) => {
            for i in 0..n {
                gl[i] = g * m[i];
            }
        }
        (None, Some(m)) => {
            for i in 0..n {
                gl[i] = g[i] * m;
            }
        }
        (None, None) => {
            for i in 0..n {
                gl[i] = g[i] * m[i];
            }
        }
    }
    match pv {
        Some(p) => {
            let (a, b) = law.gains(p);
            for i in 0..n {
                gr[i] = gl[i] * b;
                gl[i] *= a;
            }
        }
        None => {
            for i in 0..n {
                let (a, b) = law.gains(p[i]);
                gr[i] = gl[i] * b;
                gl[i] *= a;
            }
        }
    }
    None
}

#[inline]
fn meter(c: &Ctx, rms: &mut crate::dsp::meter::RmsState, l: &[f32], r: &[f32], slot: &MeterSlot) {
    let peak = [(c.k.peak)(l), (c.k.peak)(r)];
    let ss = [(c.k.sum_sq)(l), (c.k.sum_sq)(r)];
    let v = rms.update(ss, c.n, c.alpha);
    slot.publish(peak, v);
}

fn write_out(out: &mut [f32], ch: usize, l: &[f32], r: &[f32]) {
    match ch {
        1 => {
            for (o, (a, b)) in out.iter_mut().zip(l.iter().zip(r)) {
                *o = 0.5 * (a + b);
            }
        }
        2 => {
            for (f, (a, b)) in out.as_chunks_mut::<2>().0.iter_mut().zip(l.iter().zip(r)) {
                f[0] = *a;
                f[1] = *b;
            }
        }
        _ => {
            for (f, (a, b)) in out.chunks_exact_mut(ch).zip(l.iter().zip(r)) {
                f[0] = *a;
                f[1] = *b;
                f[2..].fill(0.0);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_track(t: &mut TrackRt, sends: &mut [SendRt], bus: &mut [f32], mf: usize, s: &mut Scratch, inputs: &Inputs, c: &Ctx, slot: &MeterSlot, counts: &mut Counts) {
    let n = c.n;
    let Scratch { l, r, p, gl, gr } = s;
    let [p0, p1, p2, p3] = p;
    let (l, r) = (&mut l[..n], &mut r[..n]);
    let stereo = render_source(t, l, r, &mut p0[..n], &mut p1[..n], inputs, c, counts);
    if !stereo {
        // a mono source: the right side is the left one (for pre-fader sends)
        r.copy_from_slice(l);
    }
    let (sa, sb) = (t.sends.0 as usize, t.sends.1 as usize);
    for snd in sends[sa..sb].iter_mut().filter(|s| s.pre_fader) {
        add_send(snd, l, r, bus, 0, mf, p3, c);
    }
    let st = &mut t.state;
    let gv = st.params[GAIN].render(t.lanes[GAIN].as_deref(), c.t0, &mut p0[..n]);
    let mv = st.params[MUTE].render(t.lanes[MUTE].as_deref(), c.t0, &mut p1[..n]);
    let pv = st.params[PAN].render(t.lanes[PAN].as_deref(), c.t0, &mut p2[..n]);
    let silent = gv == Some(0.0) || mv == Some(0.0);
    if silent {
        // not heard: no mixing, but the sends' clocks go on
        for snd in sends[sa..sb].iter_mut().filter(|s| !s.pre_fader) {
            snd.gain.skip(snd.lane.as_deref(), c.t0, n);
        }
        let v = st.rms.update([0.0, 0.0], n, c.alpha);
        slot.publish([0.0, 0.0], v);
        return;
    }
    let law = if stereo { PanLaw::Balance } else { t.law };
    match gains(law, gv, &p0[..n], mv, &p1[..n], pv, &p2[..n], &mut gl[..n], &mut gr[..n]) {
        Some((a, b)) => {
            if stereo {
                (c.k.scale)(r, b);
            } else {
                (c.k.copy_scaled)(r, l, b);
            }
            (c.k.scale)(l, a);
        }
        None => {
            if stereo {
                (c.k.mul)(r, &gr[..n]);
            } else {
                (c.k.copy_mul)(r, l, &gr[..n]);
            }
            (c.k.mul)(l, &gl[..n]);
        }
    }
    meter(c, &mut st.rms, l, r, slot);
    for snd in sends[sa..sb].iter_mut().filter(|s| !s.pre_fader) {
        add_send(snd, l, r, bus, 0, mf, p3, c);
    }
    let (dl, dr) = lr(bus, t.out as usize, mf, n);
    (c.k.add)(dl, l);
    (c.k.add)(dr, r);
}

/// The track's source into `l` (and `r` when it is stereo). True when
/// stereo.
#[allow(clippy::too_many_arguments)]
fn render_source(t: &mut TrackRt, l: &mut [f32], r: &mut [f32], tmp1: &mut [f32], tmp2: &mut [f32], inputs: &Inputs, c: &Ctx, counts: &mut Counts) -> bool {
    let st = &mut t.state;
    match &t.source {
        SourceRt::Silence => {
            l.fill(0.0);
            false
        }
        SourceRt::Tone(w) => {
            match st.params[TONE_FREQ].render(t.lanes[TONE_FREQ].as_deref(), c.t0, tmp1) {
                Some(f) => st.osc.fill(*w, phase_inc(f, c.rate), 1.0, l),
                None => {
                    for (o, f) in l.iter_mut().zip(tmp1.iter()) {
                        *o = st.osc.next(*w, phase_inc(*f, c.rate));
                    }
                }
            }
            match st.params[TONE_LEVEL].render(t.lanes[TONE_LEVEL].as_deref(), c.t0, tmp2) {
                Some(v) => (c.k.scale)(l, v),
                None => (c.k.mul)(l, tmp2),
            }
            false
        }
        SourceRt::Input { channel, stereo } => {
            let ch = *channel as usize;
            match inputs.channel(ch, c.n) {
                Some(src) => l.copy_from_slice(src),
                None => l.fill(0.0),
            }
            if *stereo {
                match inputs.channel(ch + 1, c.n) {
                    Some(src) => r.copy_from_slice(src),
                    None => r.copy_from_slice(l),
                }
            }
            *stereo
        }
        SourceRt::Clip { clip, interp, looping, step } => {
            let speed = st.params[SPEED].render(t.lanes[SPEED].as_deref(), c.t0, tmp1);
            let clip = ClipRt { clip, interp: *interp, looping: *looping, step: *step, speed, speeds: tmp1 };
            play_clip(&clip, &mut t.player, l, r, c, counts)
        }
    }
}

/// Starts stolen and skipped in one block (written to the stats once).
#[derive(Default)]
struct Counts {
    stolen: u32,
    skipped: u32,
}

/// A clip and how to read it, for one block.
struct ClipRt<'a> {
    clip: &'a crate::Clip,
    interp: Interp,
    looping: Option<(u64, u64)>,
    step: f64,
    speed: Option<f32>,
    speeds: &'a [f32],
}

/// Puts a start in the queue, by frame (after the starts of the same
/// frame). False when the queue is full.
fn queue_start(p: &mut Player, s: Start) -> bool {
    if p.waiting == p.starts.len() {
        return false;
    }
    let i = p.starts[..p.waiting].partition_point(|w| w.at <= s.at);
    p.starts.copy_within(i..p.waiting, i + 1);
    p.starts[i] = s;
    p.waiting += 1;
    true
}

/// Stops every voice at frame `at`; waiting starts before it stop there,
/// the others are cancelled.
fn stop_player(p: &mut Player, at: u64) {
    for v in p.voices.iter_mut().filter(|v| v.active) {
        v.end_at = v.end_at.min(at);
    }
    // the queue is by frame: the starts at `at` or later are at its end
    p.waiting = p.starts[..p.waiting].partition_point(|w| w.at < at);
    for w in p.starts[..p.waiting].iter_mut() {
        w.end_at = w.end_at.min(at);
    }
}

/// Mixes the voices of a clip player into `l` (and `r` for a stereo clip),
/// and starts the waiting starts of this block. True when stereo.
fn play_clip(k: &ClipRt, p: &mut Player, l: &mut [f32], r: &mut [f32], c: &Ctx, counts: &mut Counts) -> bool {
    let stereo = k.clip.channels() == 2;
    l.fill(0.0);
    if stereo {
        r.fill(0.0);
    }
    if p.active == 0 && p.waiting == 0 {
        return stereo;
    }
    let end = c.t0 + c.n as u64;
    let mut taken = 0;
    while taken < p.waiting && p.starts[taken].at < end {
        let s = p.starts[taken];
        taken += 1;
        let at = s.at.max(c.t0);
        if s.end_at <= at {
            continue;
        }
        let off = (at - c.t0) as usize;
        let free = |p: &Player| p.voices.iter().position(|v| !v.active);
        let slot = match free(p) {
            Some(i) => i,
            None => {
                // every voice plays up to the new start: one may end before
                for v in p.voices.iter_mut() {
                    play_voice(k, v, l, r, stereo, c, off);
                }
                match free(p) {
                    Some(i) => i,
                    None if p.steal == Steal::Skip => {
                        counts.skipped += 1;
                        continue;
                    }
                    None => {
                        // the voice that started first gives its place
                        let mut i = 0;
                        for (j, v) in p.voices.iter().enumerate() {
                            if v.born < p.voices[i].born {
                                i = j;
                            }
                        }
                        p.voices[i].active = false;
                        counts.stolen += 1;
                        i
                    }
                }
            }
        };
        p.voices[slot] = Voice { pos: s.from, active: true, born: at, end_at: s.end_at, off: off as u32, rate: s.rate, gain: s.gain };
    }
    if taken > 0 {
        p.starts.copy_within(taken..p.waiting, 0);
        p.waiting -= taken;
    }
    let mut active = 0;
    for v in p.voices.iter_mut().filter(|v| v.active) {
        play_voice(k, v, l, r, stereo, c, c.n);
        v.off = 0;
        active += v.active as u32;
    }
    p.active = active;
    stereo
}

/// Adds frames `v.off..upto` of a block of one voice (and moves `off` to
/// `upto`); it stops at the clip's end or at its stop frame.
fn play_voice(k: &ClipRt, v: &mut Voice, l: &mut [f32], r: &mut [f32], stereo: bool, c: &Ctx, upto: usize) {
    if !v.active {
        return;
    }
    let a = v.off as usize;
    let mut b = upto;
    if v.end_at <= c.t0 + upto as u64 {
        b = (v.end_at.saturating_sub(c.t0) as usize).max(a);
        v.active = false;
    }
    if a < b && !segment(k, v, l, r, stereo, a, b) {
        v.active = false;
    }
    v.off = upto as u32;
}

/// Adds frames `a..b` of a block of a voice, at its speed and gain times
/// the track's. False when the clip ended (when it does not loop).
fn segment(k: &ClipRt, v: &mut Voice, l: &mut [f32], r: &mut [f32], stereo: bool, a: usize, b: usize) -> bool {
    let (rate, g) = (v.rate as f64, v.gain);
    let pos = &mut v.pos;
    let (clip, interp, looping) = (k.clip, k.interp, k.looping);
    let frames = clip.frames() as u64;
    let (ls, le) = looping.unwrap_or((0, frames));
    let end_fixed = le << 32;
    let before = interp.before();
    let taps = interp.taps();
    let (d0, d1) = (clip.padded(0), clip.padded(clip.channels() as usize - 1));
    let fixed_inc = k.speed.map(|s| (s as f64 * rate * k.step) as u64);
    let mut w0 = [0.0f32; SINC_TAPS];
    let mut w1 = [0.0f32; SINC_TAPS];
    for j in a..b {
        if *pos >= end_fixed {
            if looping.is_some() {
                let len = (le - ls) << 32;
                *pos = (ls << 32) + (*pos - end_fixed) % len;
            } else {
                return false;
            }
        }
        let idx = (*pos >> 32) as usize;
        let frac = *pos as u32;
        let fast = looping.is_none() || (idx >= ls as usize + before && idx + taps - before <= le as usize);
        if fast {
            let base = PAD + idx - before;
            l[j] += g * interp.read(&d0[base..base + taps], frac);
            if stereo {
                r[j] += g * interp.read(&d1[base..base + taps], frac);
            }
        } else {
            // the taps cross the loop's ends: read them around the loop
            let len = (le - ls) as i64;
            for t in 0..taps {
                let s = idx as i64 + t as i64 - before as i64 - ls as i64;
                let s = (s.rem_euclid(len) + ls as i64) as usize;
                w0[t] = d0[PAD + s];
                w1[t] = d1[PAD + s];
            }
            l[j] += g * interp.read(&w0[..taps], frac);
            if stereo {
                r[j] += g * interp.read(&w1[..taps], frac);
            }
        }
        *pos += match fixed_inc {
            Some(inc) => inc,
            None => (k.speeds[j].max(0.0) as f64 * rate * k.step) as u64,
        };
    }
    looping.is_some() || *pos < end_fixed
}
