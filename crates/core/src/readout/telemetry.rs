//! The picture of the field the audio thread publishes for the editor
//! (TDD §10): one fixed-size frame of 32-bit words.
//!
//! A frame is a copy of the committed field and of what the last tick's
//! readout measured, with the tick and sample it was taken at. It is data
//! about the audio thread's own simulation: the editor draws it and never
//! advances a field of its own. The audible readout lags the frame by the
//! one-tick ramp (`readout` module); the editor labels it so.

use crate::field::injection::MARKS;
use crate::field::CELLS;
use crate::readout::colony::TILES;
use crate::readout::spectrum::SHELLS;
use crate::readout::wavetable::TABLE;

/// Word offsets of the frame's fields.
pub mod at {
    use super::*;
    /// Field tick count, 64 bits (low word first).
    pub const TICK: usize = 0;
    /// Processed samples since prepare or reset, 64 bits.
    pub const SAMPLE: usize = 2;
    /// Model time since the field was initialized, `f64` bits.
    pub const MODEL_TIME: usize = 4;
    /// [`super::flags`].
    pub const FLAGS: usize = 6;
    /// The seed the field grew from.
    pub const SEED: usize = 7;
    /// Substeps the last tick ran.
    pub const STEPS: usize = 8;
    pub const FEED: usize = 9;
    pub const KILL: usize = 10;
    pub const DU: usize = 11;
    pub const DV: usize = 12;
    /// The smoothed Evolution Rate the last tick used, model-time units per second.
    pub const RATE: usize = 13;
    pub const BLEND: usize = 14;
    /// Scan path index.
    pub const PATH: usize = 15;
    pub const SCAN_X: usize = 16;
    pub const SCAN_Y: usize = 17;
    pub const SCAN_RADIUS: usize = 18;
    pub const WIDTH: usize = 19;
    pub const MEAN_U: usize = 20;
    pub const MEAN_V: usize = 21;
    pub const VAR_U: usize = 22;
    pub const VAR_V: usize = 23;
    /// Standard deviation of `q`: the contrast Scan and Spectrum have to read.
    pub const Q_STD: usize = 24;
    /// `Σ(u + v)/N²`.
    pub const MASS: usize = 25;
    /// Notes that injected so far (wraps).
    pub const INJECTIONS: usize = 26;
    /// Refused solver candidates so far.
    pub const FAULTS: usize = 27;
    pub const TILT: usize = 28;
    /// Field ticks so far on which the solver ran at least one substep.
    pub const ACTIVE_TICKS: usize = 29;
    /// The scale applied to the Scan coefficients, left channel (`≤ 1`).
    pub const SCAN_SCALE: usize = 30;
    /// The scale applied to the Spectrum amplitudes, left channel (`≤ 1`).
    pub const SPECTRUM_SCALE: usize = 31;
    pub const HEADER: usize = 32;
    /// Tile activities.
    pub const TILES_AT: usize = HEADER;
    /// `|Δactivity|` of the last tick.
    pub const TILE_DELTA: usize = TILES_AT + TILES;
    /// Scaled harmonic amplitudes `A_0 … A_45`, left then right.
    pub const SHELLS_L: usize = TILE_DELTA + TILES;
    pub const SHELLS_R: usize = SHELLS_L + SHELLS + 1;
    /// The target Scan waveform (full table), left then right.
    pub const SCAN_L: usize = SHELLS_R + SHELLS + 1;
    pub const SCAN_R: usize = SCAN_L + TABLE;
    /// The target Spectrum waveform (full table), left.
    pub const SPECTRUM_L: usize = SCAN_R + TABLE;
    /// Injection marks: `x, y, radius, amount` as `f32` and the tick, each.
    pub const MARKS_AT: usize = SPECTRUM_L + TABLE;
    pub const MARK_WORDS: usize = 5;
    /// `u` then `v`, row-major, as `f32`.
    pub const U: usize = MARKS_AT + MARKS * MARK_WORDS;
    pub const V: usize = U + CELLS;
    pub const END: usize = V + CELLS;
}

/// Words per frame.
pub const FRAME_WORDS: usize = at::END;

/// Bits of the flags word.
pub mod flags {
    /// Freeze Field is on.
    pub const FROZEN: u32 = 1;
    /// The solver refused a candidate: evolution is paused on the last good field.
    pub const FAULT: u32 = 1 << 1;
    /// `std(q)` is below the low-contrast threshold. Not a fault.
    pub const LOW_CONTRAST: u32 = 1 << 2;
    /// Evolution Rate is 0: the chemistry is stopped, notes still inject.
    pub const STOPPED: u32 = 1 << 3;
    /// Set by the transport on the first frame delivered after frames were dropped.
    pub const AFTER_GAP: u32 = 1 << 4;
    /// The frame was taken off the audio thread from a prepared engine that
    /// has not processed audio: a preview of the initial field.
    pub const PREVIEW: u32 = 1 << 5;
}

/// One frame, owned by whoever reads it (the editor, a tool, a test).
#[derive(Clone, Debug, PartialEq)]
pub struct FieldFrame {
    words: Box<[u32]>,
}

impl Default for FieldFrame {
    fn default() -> Self {
        Self::new()
    }
}

impl FieldFrame {
    /// Allocates an all-zero frame.
    pub fn new() -> FieldFrame {
        FieldFrame { words: vec![0; FRAME_WORDS].into_boxed_slice() }
    }

    #[inline]
    pub fn words(&self) -> &[u32] {
        &self.words
    }

    #[inline]
    pub fn words_mut(&mut self) -> &mut [u32] {
        &mut self.words
    }

    #[inline]
    pub fn word(&self, index: usize) -> u32 {
        self.words[index]
    }

    #[inline]
    pub fn f(&self, index: usize) -> f32 {
        f32::from_bits(self.words[index])
    }

    fn u64_at(&self, index: usize) -> u64 {
        self.words[index] as u64 | (self.words[index + 1] as u64) << 32
    }

    pub fn tick(&self) -> u64 {
        self.u64_at(at::TICK)
    }

    pub fn sample(&self) -> u64 {
        self.u64_at(at::SAMPLE)
    }

    pub fn model_time(&self) -> f64 {
        f64::from_bits(self.u64_at(at::MODEL_TIME))
    }

    pub fn flags(&self) -> u32 {
        self.words[at::FLAGS]
    }

    pub fn has(&self, flag: u32) -> bool {
        self.words[at::FLAGS] & flag != 0
    }

    /// `u` at cell `(x, y)`.
    #[inline]
    pub fn u(&self, x: usize, y: usize) -> f32 {
        self.f(at::U + (y % crate::field::N) * crate::field::N + x % crate::field::N)
    }

    /// `v` at cell `(x, y)`.
    #[inline]
    pub fn v(&self, x: usize, y: usize) -> f32 {
        self.f(at::V + (y % crate::field::N) * crate::field::N + x % crate::field::N)
    }

    /// Activity of tile `i`.
    pub fn tile(&self, i: usize) -> f32 {
        self.f(at::TILES_AT + i % TILES)
    }

    /// `|Δactivity|` of tile `i` on the last tick.
    pub fn tile_delta(&self, i: usize) -> f32 {
        self.f(at::TILE_DELTA + i % TILES)
    }

    /// Scaled amplitude of harmonic `n` (`1 … 45`) in channel `c`.
    pub fn shell(&self, c: usize, n: usize) -> f32 {
        self.f(if c == 0 { at::SHELLS_L } else { at::SHELLS_R } + n.min(SHELLS))
    }

    /// Sample `m` of the target Scan waveform of channel `c`.
    pub fn scan_wave(&self, c: usize, m: usize) -> f32 {
        self.f(if c == 0 { at::SCAN_L } else { at::SCAN_R } + m % TABLE)
    }

    /// Sample `m` of the target Spectrum waveform (left).
    pub fn spectrum_wave(&self, m: usize) -> f32 {
        self.f(at::SPECTRUM_L + m % TABLE)
    }

    /// Injection mark `i`: `(x, y, radius, amount, tick)`; `amount` 0 means unused.
    pub fn mark(&self, i: usize) -> (f32, f32, f32, f32, u32) {
        let b = at::MARKS_AT + (i % MARKS) * at::MARK_WORDS;
        (self.f(b), self.f(b + 1), self.f(b + 2), self.f(b + 3), self.words[b + 4])
    }
}
