//! The game's music: two tracks of our own in the manner of 8-bit shooter
//! soundtracks, for the music chip (three voices: a filtered pulse bass,
//! a pulse lead with a pulse width sweep and vibrato, noise and triangle
//! drums). A track is note data: one-bar patterns of sixteen steps per
//! voice, and an order list of bars that name a pattern for each voice, a
//! bass root and a filter cutoff. The player reads it a tick at a time
//! (100 ticks a second) and sets the chip's registers; it never allocates.

#![cfg_attr(not(feature = "sound"), allow(dead_code))]

use crate::sid::{GATE, NOISE, PULSE, Sid, TRI};

/// One bar: the bass's root (a MIDI note), the bass, lead and drum
/// patterns, and the filter's cutoff at the start of the bar (times 8).
#[derive(Clone, Copy)]
pub struct Bar(u8, u8, u8, u8, u8);

pub struct Track {
    /// Ticks a step (a sixteenth note).
    pub step: u32,
    pub bars: &'static [Bar],
}

// ---- patterns -------------------------------------------------------------

/// Bass steps: 0 is a rest, n is the root plus n - 1 semitones.
const BASS: [[u8; 16]; 5] = [
    // 0: drive, root and octave
    [1, 1, 13, 1, 1, 13, 1, 1, 1, 1, 13, 1, 1, 13, 1, 13],
    // 1: gallop
    [1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 1, 1, 1, 0, 13, 13],
    // 2: eighths with a fifth
    [1, 0, 1, 0, 13, 0, 1, 0, 1, 0, 1, 0, 13, 0, 8, 0],
    // 3: a minor walk up
    [1, 0, 1, 4, 0, 4, 6, 0, 8, 0, 8, 11, 0, 13, 11, 8],
    // 4: rest
    [0; 16],
];

/// Lead steps: a MIDI note, 0 to hold, 1 to let go.
const LEAD: [[u8; 16]; 18] = [
    // 0: silent
    [1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
    // the title theme, E minor: Em, C, G, D, Em (end)
    [64, 0, 0, 67, 0, 0, 71, 0, 0, 0, 76, 0, 74, 0, 71, 0],
    [72, 0, 0, 0, 71, 0, 72, 0, 74, 0, 0, 0, 72, 0, 71, 0],
    [67, 0, 0, 71, 0, 0, 74, 0, 0, 0, 79, 0, 78, 0, 74, 0],
    [74, 0, 0, 0, 0, 0, 0, 0, 76, 0, 74, 0, 73, 0, 69, 0],
    [71, 0, 0, 0, 0, 0, 0, 0, 69, 0, 67, 0, 66, 0, 1, 0],
    // its second part: Am, Em, C, D (a climb)
    [69, 0, 72, 0, 76, 0, 0, 0, 74, 0, 72, 0, 71, 0, 72, 0],
    [71, 0, 0, 0, 67, 0, 64, 0, 67, 0, 71, 0, 76, 0, 0, 0],
    [76, 0, 79, 0, 0, 0, 76, 0, 74, 0, 72, 0, 74, 0, 76, 0],
    [78, 0, 0, 0, 76, 0, 0, 0, 74, 0, 76, 0, 78, 0, 81, 0],
    // the battle riff, A minor: Am, F, G, E
    [69, 0, 1, 69, 0, 72, 0, 69, 76, 0, 1, 74, 0, 72, 0, 71],
    [65, 0, 1, 65, 0, 69, 0, 72, 74, 0, 72, 0, 69, 0, 65, 0],
    [67, 0, 1, 67, 0, 71, 0, 74, 79, 0, 78, 0, 74, 0, 71, 0],
    [68, 0, 0, 71, 0, 0, 76, 0, 75, 0, 76, 0, 80, 0, 0, 0],
    // its answer: Am, F, Dm, E
    [81, 0, 0, 0, 79, 0, 76, 0, 77, 0, 76, 0, 74, 0, 72, 0],
    [77, 0, 0, 0, 76, 0, 74, 0, 72, 0, 74, 0, 76, 0, 0, 0],
    [74, 0, 77, 0, 81, 0, 0, 0, 79, 0, 77, 0, 76, 0, 74, 0],
    [76, 0, 0, 0, 0, 0, 0, 0, 75, 0, 76, 0, 71, 0, 68, 0],
];

/// Drum steps: 1 a kick, 2 a snare, 3 a closed hat, 4 an open hat.
const DRUMS: [[u8; 16]; 5] = [
    [0; 16],
    // 1: rock
    [1, 0, 3, 0, 2, 0, 3, 0, 1, 0, 1, 3, 2, 0, 3, 3],
    // 2: drive
    [1, 3, 3, 3, 2, 3, 1, 3, 1, 3, 3, 3, 2, 3, 3, 4],
    // 3: a fill
    [2, 0, 2, 0, 2, 2, 0, 2, 2, 2, 2, 0, 2, 2, 2, 2],
    // 4: sparse
    [1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 3, 0, 0, 3, 0],
];

// ---- the tracks -------------------------------------------------------------

/// The title: heroic, in E minor. 22 bars of 16 steps of 11 ticks, about
/// 39 seconds.
pub const TITLE: Track = Track {
    step: 11,
    bars: &[
        // intro: bass and a sparse beat
        Bar(40, 2, 0, 4, 40),
        Bar(40, 2, 0, 4, 60),
        // the theme
        Bar(40, 1, 1, 1, 80),
        Bar(36, 1, 2, 1, 80),
        Bar(43, 1, 3, 1, 90),
        Bar(38, 1, 4, 1, 90),
        Bar(40, 1, 1, 1, 100),
        Bar(36, 1, 2, 1, 100),
        Bar(38, 1, 4, 1, 110),
        Bar(40, 1, 5, 3, 110),
        // the climb
        Bar(45, 0, 6, 2, 120),
        Bar(40, 0, 7, 2, 130),
        Bar(36, 0, 8, 2, 140),
        Bar(38, 0, 9, 3, 150),
        // the theme again, brighter
        Bar(40, 1, 1, 2, 130),
        Bar(36, 1, 2, 2, 130),
        Bar(43, 1, 3, 2, 140),
        Bar(38, 1, 4, 2, 140),
        Bar(40, 1, 1, 2, 150),
        Bar(36, 1, 2, 2, 150),
        Bar(38, 1, 4, 2, 160),
        Bar(40, 1, 5, 3, 100),
    ],
};

/// The battle: driving and tense, in A minor. 40 bars of 16 steps of 10
/// ticks, 64 seconds, in five kinds of section.
pub const BATTLE: Track = Track {
    step: 10,
    bars: &[
        // intro: the bass alone, then the beat
        Bar(45, 0, 0, 4, 30),
        Bar(45, 0, 0, 2, 40),
        Bar(45, 0, 0, 2, 50),
        Bar(45, 3, 0, 3, 60),
        // the riff
        Bar(45, 0, 10, 2, 70),
        Bar(41, 0, 11, 2, 70),
        Bar(45, 0, 10, 2, 80),
        Bar(43, 0, 12, 2, 80),
        Bar(45, 0, 10, 2, 90),
        Bar(41, 0, 11, 2, 90),
        Bar(40, 0, 13, 2, 100),
        Bar(40, 1, 13, 3, 110),
        // a build
        Bar(38, 2, 16, 1, 60),
        Bar(45, 2, 14, 1, 80),
        Bar(41, 2, 15, 1, 100),
        Bar(40, 2, 17, 3, 120),
        // the answer
        Bar(45, 1, 14, 2, 110),
        Bar(41, 1, 15, 2, 110),
        Bar(38, 1, 16, 2, 120),
        Bar(40, 1, 17, 2, 120),
        Bar(45, 1, 14, 2, 130),
        Bar(41, 1, 15, 2, 130),
        Bar(43, 1, 12, 2, 140),
        Bar(40, 1, 13, 3, 150),
        // a break: the walk, the beat thinned out
        Bar(45, 3, 0, 4, 40),
        Bar(45, 3, 0, 4, 60),
        Bar(40, 3, 0, 1, 80),
        Bar(40, 0, 0, 3, 100),
        // the riff again
        Bar(45, 0, 10, 2, 90),
        Bar(41, 0, 11, 2, 90),
        Bar(45, 0, 10, 2, 100),
        Bar(43, 0, 12, 2, 100),
        Bar(45, 0, 10, 2, 110),
        Bar(41, 0, 11, 2, 110),
        Bar(40, 0, 13, 2, 120),
        Bar(40, 1, 13, 3, 130),
        // and the build, back to the top
        Bar(38, 2, 16, 1, 80),
        Bar(45, 2, 14, 1, 100),
        Bar(41, 2, 15, 1, 120),
        Bar(40, 2, 17, 3, 140),
    ],
};

pub const TRACKS: [&Track; 2] = [&TITLE, &BATTLE];

impl Track {
    /// Ticks of one pass through the track.
    pub fn ticks(&self) -> u32 {
        self.bars.len() as u32 * 16 * self.step
    }
}

/// The frequency of a MIDI note.
fn hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

/// Plays one track on a chip, a tick at a time.
pub struct Player {
    pub track: usize,
    /// Ticks since the track's start (it wraps at its end).
    pub tick: u32,
    lead: u8,
    held: u32,
    /// The waves' heat, 0 to 3: a brighter filter and a busier beat.
    pub heat: u8,
}

impl Player {
    pub fn new(track: usize) -> Player {
        Player { track, tick: 0, lead: 0, held: 0, heat: 0 }
    }

    /// The chip's set-up for the music: the bass through a low pass.
    pub fn setup(chip: &mut Sid) {
        chip.voices[0].pw = 0x500;
        chip.voices[0].level = 0.65;
        chip.voices[1].level = 0.42;
        chip.voices[2].level = 0.5;
        chip.set_adsr(0, 0x08, 0x8A);
        chip.set_adsr(1, 0x18, 0xA9);
        chip.route = 1;
        chip.mode = crate::sid::LOW;
        chip.set_filter(600, 10);
    }

    /// At the start of a bar (a clean place to change tracks).
    pub fn on_bar(&self) -> bool {
        let t = TRACKS[self.track];
        self.tick.is_multiple_of(16 * t.step)
    }

    /// One tick: the registers of the three voices.
    pub fn tick(&mut self, chip: &mut Sid) {
        let t = TRACKS[self.track];
        let tick = self.tick;
        self.tick = (tick + 1) % t.ticks();
        let (step, sub) = ((tick / t.step) as usize, tick % t.step);
        let (bar, beat) = (t.bars[step / 16], step % 16);
        let Bar(root, bass, lead, drums, cut) = bar;
        // the filter opens through the bar, more in later waves
        let open = cut as u32 * 8 + (beat as u32 * t.step + sub) * 2 + self.heat as u32 * 110;
        chip.set_filter(open.min(2047) as u16, 10);
        // the bass: a blip an octave up, then the note; off before the next
        let b = BASS[bass as usize][beat];
        if b > 0 {
            let note = root as f32 + b as f32 - 1.0;
            match sub {
                0 => {
                    chip.set_control(0, PULSE);
                    chip.set_hz(0, hz(note + 12.0));
                    chip.set_control(0, PULSE | GATE);
                }
                1 => chip.set_hz(0, hz(note)),
                s if s == t.step - 2 => chip.set_control(0, PULSE),
                _ => {}
            }
        }
        chip.voices[0].pw = 0x300 + ((tick % 256) * 4) as u16;
        // the lead: a new note lets go for a tick and starts again (the
        // gate's restart); a held note gets a slow vibrato
        let l = LEAD[lead as usize][beat];
        if sub == 0 && l == 1 {
            chip.set_control(1, PULSE);
            self.lead = 0;
        } else if sub == 0 && l >= 2 {
            chip.set_control(1, PULSE);
            (self.lead, self.held) = (l, 0);
        } else if sub == 1 && l >= 2 {
            chip.set_control(1, PULSE | GATE);
        }
        if self.lead >= 2 {
            self.held += 1;
            let vib = if self.held > 14 { 0.18 * (self.held as f32 * 0.7).sin() } else { 0.0 };
            chip.set_hz(1, hz(self.lead as f32 + vib));
        }
        let sweep = (tick % 200) as i32 - 100;
        chip.voices[1].pw = (0x800 - sweep.abs() * 12) as u16;
        // the drums; in hot waves the hats come on every step
        let mut d = DRUMS[drums as usize][beat];
        if d == 0 && self.heat >= 2 && drums != 0 && beat % 2 == 1 {
            d = 3;
        }
        match (d, sub) {
            (1, 0) => {
                chip.set_control(2, 0);
                chip.set_adsr(2, 0x00, 0x09);
                chip.set_hz(2, 4000.0);
                chip.set_control(2, NOISE | GATE);
            }
            (1, 1..=5) => {
                chip.set_hz(2, 170.0 * 0.78f32.powi(sub as i32 - 1));
                chip.set_control(2, TRI | if sub < 4 { GATE } else { 0 });
            }
            (2, 0) => {
                chip.set_control(2, 0);
                chip.set_adsr(2, 0x00, 0x08);
                chip.set_hz(2, 240.0);
                chip.set_control(2, PULSE | GATE);
            }
            (2, 1) => {
                chip.set_hz(2, 2800.0);
                chip.set_control(2, NOISE | GATE);
            }
            (2, 3) => chip.set_control(2, NOISE),
            (3 | 4, 0) => {
                chip.set_control(2, 0);
                chip.set_adsr(2, 0x00, if d == 4 { 0x06 } else { 0x02 });
                chip.set_hz(2, 9500.0);
                chip.set_control(2, NOISE | GATE);
            }
            (3, 1) | (4, 3) => chip.set_control(2, NOISE),
            _ => {}
        }
    }
}

/// The bytes of the note data (for the report: the music's cost).
#[cfg(test)]
pub const fn data_bytes() -> usize {
    std::mem::size_of_val(&BASS) + std::mem::size_of_val(&LEAD) + std::mem::size_of_val(&DRUMS) + (22 + 40) * std::mem::size_of::<Bar>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tracks_have_their_lengths() {
        let seconds = |t: &Track| t.ticks() as f32 / 100.0;
        assert!((30.0..=60.0).contains(&seconds(&TITLE)), "title {} s", seconds(&TITLE));
        assert!((60.0..=120.0).contains(&seconds(&BATTLE)), "battle {} s", seconds(&BATTLE));
        for t in TRACKS {
            for b in t.bars {
                assert!((b.1 as usize) < BASS.len() && (b.2 as usize) < LEAD.len() && (b.3 as usize) < DRUMS.len());
            }
        }
        assert!(data_bytes() < 1024, "{} bytes", data_bytes());
    }
}
