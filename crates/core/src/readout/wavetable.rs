//! The band-limited table oscillator Scan and Spectrum share (TDD §5.3).
//!
//! A readout is a set of complex coefficients `C_1 … C_64` of one period
//! (`x(φ) = Σ 2·Re(C_n·e^{i2πnφ})`, no DC). [`TableBuilder`] turns it into
//! seven tables of 256 samples, one per harmonic cutoff 1, 2, 4, … 64, by
//! an inverse FFT of the truncated spectrum. A voice reads two neighbouring
//! tables and blends them by its frequency, so a partial fades in over the
//! octave below 0.24·f_s and none is played at or above 0.48·f_s.
//!
//! This mitigates aliasing; it does not remove it. Linear interpolation of
//! a 256-point table leaves images about 72 dB and more below a partial
//! near the top of its table, and the 60 Hz table crossfade adds sidebands
//! at multiples of 60 Hz around every partial. `mor04_*` measures both.

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlannerScalar};
use std::sync::Arc;

/// Samples per table period.
pub const TABLE: usize = 256;
/// Stored samples per table: the period plus the wrapped first sample.
pub const STORED: usize = TABLE + 1;
/// Tables per set.
pub const MIPS: usize = 7;
/// Harmonic cutoff of each table.
pub const CUTOFFS: [usize; MIPS] = [1, 2, 4, 8, 16, 32, 64];
/// Highest harmonic any table holds.
pub const MAX_HARMONIC: usize = 64;
/// A partial is only played below this fraction of the sample rate.
pub const SAFE: f64 = 0.48;

/// Complex number of the transforms.
pub type C64 = Complex<f64>;

/// Seven band-limited tables of one waveform.
#[derive(Clone, Debug)]
pub struct TableSet {
    data: Box<[f64]>,
}

impl Default for TableSet {
    fn default() -> Self {
        Self::new()
    }
}

impl TableSet {
    /// Allocates a silent set. Not for the audio thread.
    pub fn new() -> TableSet {
        TableSet { data: vec![0.0; MIPS * STORED].into_boxed_slice() }
    }

    /// Table `mip` (cutoff [`CUTOFFS`]`[mip]`): 257 samples, the last equal to the first.
    #[inline(always)]
    pub fn mip(&self, mip: usize) -> &[f64] {
        &self.data[mip * STORED..(mip + 1) * STORED]
    }

    #[inline]
    fn mip_mut(&mut self, mip: usize) -> &mut [f64] {
        &mut self.data[mip * STORED..(mip + 1) * STORED]
    }

    /// Copies another set into this one. No allocation.
    #[inline]
    pub fn copy_from(&mut self, other: &TableSet) {
        self.data.copy_from_slice(&other.data);
    }

    /// Every sample is zero.
    pub fn is_silent(&self) -> bool {
        self.data.iter().all(|x| *x == 0.0)
    }

    /// Every sample is a finite number.
    pub fn is_finite(&self) -> bool {
        self.data.iter().all(|x| x.is_finite())
    }

    /// All samples zero. No allocation.
    pub fn clear(&mut self) {
        self.data.fill(0.0);
    }

    /// The sample of table `mip` at `phase` in `[0, 1)`: periodic linear interpolation.
    #[inline(always)]
    pub fn read(&self, mip: usize, phase: f64) -> f64 {
        let pos = phase * TABLE as f64;
        let i = pos as usize & (TABLE - 1);
        let t = self.mip(mip);
        t[i] + (pos - i as f64) * (t[i + 1] - t[i])
    }
}

/// Which two tables a note of a given frequency reads and how they blend.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MipBlend {
    /// The table with half the cutoff (equal to `upper` at both ends of the range).
    pub lower: usize,
    pub upper: usize,
    /// Weight of `upper`, `0..=1`.
    pub weight: f64,
    /// The fundamental's own mask: 1 up to 0.40·f_s, 0 from 0.48·f_s.
    pub taper: f64,
}

impl MipBlend {
    /// A note that plays nothing.
    pub const SILENT: MipBlend = MipBlend { lower: 0, upper: 0, weight: 0.0, taper: 0.0 };

    /// For a note at `x = f / f_s` (TDD §5.3). With `s = 0.48/x` harmonics
    /// below the limit: the largest cutoff `H ≤ s` is blended in over the
    /// half-cutoff table by `log2(s/H)`; from `s = 128` the full table
    /// plays; below `s = 2` the single-harmonic table.
    #[inline]
    pub fn for_frequency(x: f64) -> MipBlend {
        if !(x > 0.0) {
            return MipBlend::SILENT;
        }
        let taper = crate::trig::nyquist_mask(x);
        let s = SAFE / x;
        if s >= 2.0 * MAX_HARMONIC as f64 {
            return MipBlend { lower: MIPS - 1, upper: MIPS - 1, weight: 1.0, taper };
        }
        if s < 2.0 {
            return MipBlend { lower: 0, upper: 0, weight: 0.0, taper };
        }
        // 2 ≤ s < 128: H = 2^h with 1 ≤ h ≤ 6.
        let mut h = 1usize;
        while h < MIPS - 1 && (CUTOFFS[h + 1] as f64) <= s {
            h += 1;
        }
        let weight = (s / CUTOFFS[h] as f64).log2().clamp(0.0, 1.0);
        MipBlend { lower: h - 1, upper: h, weight, taper }
    }

    /// The blended sample of `set` at `phase`, before the fundamental's mask.
    #[inline(always)]
    pub fn read(&self, set: &TableSet, phase: f64) -> f64 {
        let low = set.read(self.lower, phase);
        low + self.weight * (set.read(self.upper, phase) - low)
    }
}

/// Builds [`TableSet`]s from coefficients with a prepared inverse FFT.
pub struct TableBuilder {
    inverse: Arc<dyn Fft<f64>>,
    forward: Arc<dyn Fft<f64>>,
    buffer: Box<[C64]>,
    scratch: Box<[C64]>,
}

impl std::fmt::Debug for TableBuilder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TableBuilder").finish_non_exhaustive()
    }
}

impl Default for TableBuilder {
    fn default() -> Self {
        Self::new()
    }
}

impl TableBuilder {
    /// Plans the transforms and allocates their buffers. Not for the audio
    /// thread. The scalar planner is used on purpose: the same arithmetic
    /// on every processor.
    pub fn new() -> TableBuilder {
        let mut planner = FftPlannerScalar::<f64>::new();
        let inverse = planner.plan_fft_inverse(TABLE);
        let forward = planner.plan_fft_forward(TABLE);
        let scratch = inverse.get_inplace_scratch_len().max(forward.get_inplace_scratch_len()).max(1);
        TableBuilder {
            inverse,
            forward,
            buffer: vec![C64::new(0.0, 0.0); TABLE].into_boxed_slice(),
            scratch: vec![C64::new(0.0, 0.0); scratch].into_boxed_slice(),
        }
    }

    /// The normalized coefficients `C_n = DFT(samples)/256` of one real
    /// period, `n = 0 … 64`, into `out` (`out[0]` is the mean). No allocation.
    pub fn analyze(&mut self, samples: &[f64; TABLE], out: &mut [C64; MAX_HARMONIC + 1]) {
        for (b, s) in self.buffer.iter_mut().zip(samples.iter()) {
            *b = C64::new(*s, 0.0);
        }
        self.forward.process_with_scratch(&mut self.buffer, &mut self.scratch);
        let scale = 1.0 / TABLE as f64;
        for (n, o) in out.iter_mut().enumerate() {
            *o = self.buffer[n] * scale;
        }
    }

    /// Fills `out` from `coefficients[1..=64]` (`coefficients[0]`, the DC
    /// term, is ignored: the tables have none). Table `m` holds harmonics
    /// `1 … CUTOFFS[m]`; `x[j] = Σ_n 2·Re(C_n·e^{i2πnj/256})`, so
    /// `C_1 = −i/2` is a unit sine. Seven inverse FFTs; no allocation.
    pub fn build(&mut self, coefficients: &[C64; MAX_HARMONIC + 1], out: &mut TableSet) {
        for (m, cutoff) in CUTOFFS.iter().enumerate() {
            self.buffer.fill(C64::new(0.0, 0.0));
            for n in 1..=*cutoff {
                self.buffer[n] = coefficients[n];
                self.buffer[TABLE - n] = coefficients[n].conj();
            }
            self.inverse.process_with_scratch(&mut self.buffer, &mut self.scratch);
            let table = out.mip_mut(m);
            for j in 0..TABLE {
                table[j] = self.buffer[j].re;
            }
            table[TABLE] = table[0];
        }
    }
}
