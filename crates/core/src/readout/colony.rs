//! Colony (TDD §5.4, with the two changes of ADR 0004's first amendment):
//! sixteen regions of the field ring sixteen damped complex resonators.
//!
//! The field is cut into 4×4 tiles of 16×16 cells, row-major. The activity
//! of tile `i` is `a_i = mean(v/(v + ¼))` over its cells, a number in
//! `[0, 1)`. A Colony voice holds one complex state `z_i` per tile:
//!
//! ```text
//! note-on            z_i = a_i                      (one strike)
//! every sample       z_i ← ρ·e^{i2π f_i/f_s}·z_i    ρ = exp(−1/(T·f_s))
//!                    f_i = f·ratio_i
//!                    ratio_0 = 1
//!                    ratio_i = (i+1)·√(1 + I·(i+1)²/256)·(1 + 0.2·I·(2a_i − 1))
//! after a tick, for L = ⌈2 ms·f_s⌉ samples, when a tile's activity moved by d_i:
//!                    z_i ← (1 − e_i)·z_i + e_i·a_i·z_i/|z_i|
//!                    e_i = 1 − (1 − E_i)^(1/L),  E_i = clamp(4·excite·d_i, 0, 0.2)
//! ```
//!
//! The re-excitation acts along the resonator's own phase (the amendment;
//! the TDD pulled towards the real axis, which cancels over 2 ms for every
//! mode that turns more than about once in that time, so that a held note
//! was not fed by the field at all above 500 Hz). It leaves the phase alone
//! and moves the modulus: `|z_i| ← (1 − e_i)·|z_i| + e_i·a_i`, a convex
//! combination of the modulus and an activity in `[0, 1)`. Rotation keeps
//! the modulus and `ρ < 1` shrinks it, so `|z_i| ≤ 1` for ever. A resonator
//! below the floor has no phase to keep: it restarts on the real axis, as a
//! strike does (`|z| ≤ (1 − e)·|z| + e·a` there by the triangle inequality).
//!
//! The output is `Σ Re(z_i)·mask(f_i/f_s)·pan_i / 2` (the amendment; the
//! TDD divided by 8). All sixteen at modulus 1 and in phase would be 4 per
//! channel before the voice gain; the engine's ceiling bounds the sum.
//!
//! This is a coarse regional proxy and a reduced modal model. It does not
//! count colonies, track connected components, or simulate an acoustic body.

use crate::field::{CELLS, N};
use crate::trig::{nyquist_mask, sin_cos_turns};

/// Tiles per axis.
pub const TILE_AXIS: usize = 4;
/// Tiles, and resonators per Colony voice.
pub const TILES: usize = TILE_AXIS * TILE_AXIS;
/// Cells per tile side.
pub const TILE_CELLS: usize = N / TILE_AXIS;
/// Half-saturation of the activity `v/(v + ¼)`.
pub const SATURATION: f64 = 0.25;
/// Length of the re-excitation after a tick, in milliseconds.
pub const EXCITE_MS: f64 = 2.0;
/// Largest total re-excitation of one tick.
pub const EXCITE_MAX: f64 = 0.2;
/// Activity change that gives the full excitation at Activity Excitation 1: `0.2/4`.
pub const EXCITE_GAIN: f64 = 4.0;
/// Fixed output scale of the sixteen resonators (ADR 0004, amendment 1; the TDD's was `1/8`).
pub const OUTPUT_SCALE: f64 = 1.0 / 2.0;
/// A resonator below this modulus squared is set to exactly zero on a tick
/// (it would otherwise decay into subnormal numbers), and has no phase for
/// the re-excitation to follow.
pub const FLOOR_SQ: f64 = 1.0e-60;

/// The saturating activity of one cell.
#[inline(always)]
pub fn activity(v: f64) -> f64 {
    v / (v + SATURATION)
}

/// The tile of cell `(x, y)`.
#[inline]
pub const fn tile_of(x: usize, y: usize) -> usize {
    (y / TILE_CELLS) * TILE_AXIS + x / TILE_CELLS
}

/// The sixteen tile activities of `v`, from scratch (the production tick
/// computes them in the same pass as `q`; the tests compare the two).
pub fn tile_activities(v: &[f64]) -> [f64; TILES] {
    debug_assert!(v.len() == CELLS);
    let mut sums = [0.0f64; TILES];
    for y in 0..N {
        for x in 0..N {
            sums[tile_of(x, y)] += activity(v[y * N + x]);
        }
    }
    let cells = (TILE_CELLS * TILE_CELLS) as f64;
    sums.map(|s| s / cells)
}

/// The inharmonic stretch `(i+1)·√(1 + I·(i+1)²/256)` of every resonator
/// (the part of its ratio that does not depend on the field); 1 for `i = 0`.
#[inline]
pub fn stretch(inharmonicity: f64) -> [f64; TILES] {
    std::array::from_fn(|i| {
        if i == 0 {
            1.0
        } else {
            let n = (i + 1) as f64;
            n * (1.0 + inharmonicity * n * n / 256.0).sqrt()
        }
    })
}

/// The frequency ratios for tile activities `a`: `stretch_i·(1 + 0.2·I·(2a_i − 1))`, `ratio_0 = 1`.
#[inline(always)]
pub fn ratios(stretch: &[f64; TILES], inharmonicity: f64, a: &[f64; TILES]) -> [f64; TILES] {
    let depth = 0.2 * inharmonicity;
    let mut r = [1.0f64; TILES];
    for i in 1..TILES {
        r[i] = stretch[i] * (1.0 + depth * (2.0 * a[i] - 1.0));
    }
    r
}

/// `ρ = exp(−1/(T·f_s))` for a decay time of `seconds`.
#[inline]
pub fn decay_factor(seconds: f64, sample_rate: f64) -> f64 {
    (-1.0 / (seconds * sample_rate)).exp()
}

/// Samples of the re-excitation interval: `⌈2 ms·f_s⌉`, at least 1.
#[inline]
pub fn excite_samples(sample_rate: f64) -> u32 {
    ((EXCITE_MS / 1000.0 * sample_rate).ceil() as u32).max(1)
}

/// The per-sample excitation factor for an activity change `delta`:
/// `e = 1 − (1 − E)^(1/L)` with `E = clamp(4·excite·delta, 0, 0.2)`.
/// Exactly 0 when the tile did not change.
#[inline]
pub fn excite_step(excite: f64, delta: f64, samples: u32) -> f64 {
    let total = (EXCITE_GAIN * excite * delta).clamp(0.0, EXCITE_MAX);
    if total > 0.0 {
        1.0 - (1.0 - total).powf(1.0 / samples as f64)
    } else {
        0.0
    }
}

/// The left and right gain of each tile column for `width`:
/// `p = ((column + ½)/4·2 − 1)·width`, `L = (1 − p)/2`, `R = (1 + p)/2`.
#[inline(always)]
pub fn column_pans(width: f64) -> [(f64, f64); TILE_AXIS] {
    std::array::from_fn(|c| {
        let p = ((c as f64 + 0.5) / TILE_AXIS as f64 * 2.0 - 1.0) * width;
        ((1.0 - p) * 0.5, (1.0 + p) * 0.5)
    })
}

/// What every Colony voice shares on one sample.
#[derive(Clone, Copy, Debug)]
pub struct ColonyFrame {
    /// Frequency ratio of each resonator now.
    pub ratios: [f64; TILES],
    /// `ρ` now.
    pub rho: f64,
    /// Per-sample excitation factors, when the re-excitation interval is running.
    pub excite: Option<[f64; TILES]>,
    /// The activities the excitation pulls towards (the tick's new readout).
    pub target: [f64; TILES],
    pub pans: [(f64, f64); TILE_AXIS],
}

/// The sixteen resonators of one voice.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Resonators {
    pub re: [f64; TILES],
    pub im: [f64; TILES],
}

impl Default for Resonators {
    fn default() -> Self {
        Resonators { re: [0.0; TILES], im: [0.0; TILES] }
    }
}

impl Resonators {
    /// Note-on: every resonator starts on the real activity of its tile.
    #[inline]
    pub fn strike(&mut self, a: &[f64; TILES]) {
        self.re = *a;
        self.im = [0.0; TILES];
    }

    /// One sample for a note at `x = f/f_s`: the stereo output of the
    /// current states, then their rotation, decay and re-excitation
    /// (along each resonator's own phase, see the module's notes).
    #[inline(always)]
    pub fn tick(&mut self, x: f64, f: &ColonyFrame) -> (f64, f64) {
        let mut columns = [0.0f64; TILE_AXIS];
        for i in 0..TILES {
            let xi = x * f.ratios[i];
            let (re, im) = (self.re[i], self.im[i]);
            columns[i & (TILE_AXIS - 1)] += re * nyquist_mask(xi);
            let (s, c) = sin_cos_turns(xi);
            self.re[i] = f.rho * (c * re - s * im);
            self.im[i] = f.rho * (s * re + c * im);
        }
        if let Some(e) = &f.excite {
            for i in 0..TILES {
                let (re, im) = (self.re[i], self.im[i]);
                let squared = re * re + im * im;
                if squared >= FLOOR_SQ {
                    // Along its own phase: the modulus moves towards the activity.
                    let k = (1.0 - e[i]) + e[i] * f.target[i] / squared.sqrt();
                    self.re[i] = k * re;
                    self.im[i] = k * im;
                } else {
                    // Nothing to follow: it starts on the real axis, as a strike does.
                    self.re[i] = (1.0 - e[i]) * re + e[i] * f.target[i];
                    self.im[i] = (1.0 - e[i]) * im;
                }
            }
        }
        let (mut l, mut r) = (0.0, 0.0);
        for c in 0..TILE_AXIS {
            l += columns[c] * f.pans[c].0;
            r += columns[c] * f.pans[c].1;
        }
        (l * OUTPUT_SCALE, r * OUTPUT_SCALE)
    }

    /// Once per field tick: resonators that have decayed below
    /// [`FLOOR_SQ`] become exactly zero.
    #[inline]
    pub fn flush(&mut self) {
        for i in 0..TILES {
            if self.re[i] * self.re[i] + self.im[i] * self.im[i] < FLOOR_SQ {
                self.re[i] = 0.0;
                self.im[i] = 0.0;
            }
        }
    }

    /// Largest modulus of the sixteen states.
    pub fn max_modulus(&self) -> f64 {
        (0..TILES).map(|i| (self.re[i] * self.re[i] + self.im[i] * self.im[i]).sqrt()).fold(0.0, f64::max)
    }
}
