//! Spectrum (TDD §5.2): the field's radial spatial power spectrum is the
//! note's harmonic spectrum.
//!
//! The mean of `q` is removed, the full 64×64 complex DFT is taken (rows,
//! then columns) and normalized by `N²`. Every bin but DC belongs to the
//! shell `n = round(√(kx² + ky²))`, `1 … 45`, with signed `kx, ky` in
//! `−32 … 31`; `P_n = Σ|C|²` over the shell, so `ΣP_n` is the mean square
//! of the centred field (Parseval). Harmonic `n` gets amplitude
//! `A_n = √P_n · n^(−tilt)`, all scaled by `1/max(1, ΣA_n)`, and a fixed
//! phase from the Seed.
//!
//! Width weights the power by direction: left `(1 − W) + W·kx²/k²`, right
//! `(1 − W) + W·ky²/k²`. The radial sum forgets where structures are and
//! how equal-power patterns are arranged: two different fields can sound
//! the same here. That is the readout, not a defect.

use super::wavetable::{C64, MAX_HARMONIC};
use crate::field::{CELLS, N};
use crate::trig::sin_cos_turns;
use rustfft::{Fft, FftPlannerScalar};
use std::sync::Arc;

/// `1/mean(cos⁶⁴) = 2⁶⁴/C(64, 32)`: the gain that makes the directional
/// reading of an isotropic field equal to its radial one.
pub const LOBE_GAIN: f64 = 18_446_744_073_709_551_616.0 / 1_832_624_140_942_590_534.0;

/// Radial shells: `round(√(32² + 32²)) = 45`.
pub const SHELLS: usize = 45;

/// The signed wavenumber of DFT index `j`: `−32 … 31`.
#[inline]
pub const fn signed_k(j: usize) -> i32 {
    if j < N / 2 {
        j as i32
    } else {
        j as i32 - N as i32
    }
}

/// The 2-D transform and the fixed shell map.
pub struct SpectrumAnalyzer {
    fft: Arc<dyn Fft<f64>>,
    grid: Box<[C64]>,
    column: Box<[C64]>,
    scratch: Box<[C64]>,
    /// Shell of each bin (0 for DC).
    shell: Box<[u8]>,
    /// `kx²/(kx² + ky²)` of each bin (0 for DC).
    wx: Box<[f64]>,
    /// `(kx, ky)/|k|` of each bin (0 for DC).
    dir: Box<[(f64, f64)]>,
    /// `ln n` for `n = 1 … 45` (index 0 unused).
    ln_n: [f64; SHELLS + 1],
}

impl std::fmt::Debug for SpectrumAnalyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpectrumAnalyzer").finish_non_exhaustive()
    }
}

impl Default for SpectrumAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

/// The measured shell powers of one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShellPower {
    /// `P_n`, index `n` (index 0 unused and zero).
    pub total: [f64; SHELLS + 1],
    /// `Σ|C|²·kx²/k²` per shell.
    pub x: [f64; SHELLS + 1],
    /// `Σ|C|²·ky²/k²` per shell.
    pub y: [f64; SHELLS + 1],
}

impl Default for ShellPower {
    fn default() -> Self {
        ShellPower { total: [0.0; SHELLS + 1], x: [0.0; SHELLS + 1], y: [0.0; SHELLS + 1] }
    }
}

impl ShellPower {
    /// `ΣP_n`: the mean square of the centred field.
    pub fn sum(&self) -> f64 {
        self.total.iter().sum()
    }
}

impl SpectrumAnalyzer {
    /// Plans the transform, allocates its buffers and precomputes the shell
    /// map. Not for the audio thread.
    pub fn new() -> SpectrumAnalyzer {
        let fft = FftPlannerScalar::<f64>::new().plan_fft_forward(N);
        let scratch = fft.get_inplace_scratch_len().max(1);
        let mut shell = vec![0u8; CELLS].into_boxed_slice();
        let mut wx = vec![0.0f64; CELLS].into_boxed_slice();
        let mut dir = vec![(0.0f64, 0.0f64); CELLS].into_boxed_slice();
        for jy in 0..N {
            for jx in 0..N {
                let (kx, ky) = (signed_k(jx) as f64, signed_k(jy) as f64);
                let k2 = kx * kx + ky * ky;
                if k2 > 0.0 {
                    shell[jy * N + jx] = k2.sqrt().round() as u8;
                    wx[jy * N + jx] = kx * kx / k2;
                    dir[jy * N + jx] = (kx / k2.sqrt(), ky / k2.sqrt());
                }
            }
        }
        let mut ln_n = [0.0; SHELLS + 1];
        for (n, l) in ln_n.iter_mut().enumerate().skip(1) {
            *l = (n as f64).ln();
        }
        SpectrumAnalyzer {
            fft,
            grid: vec![C64::new(0.0, 0.0); CELLS].into_boxed_slice(),
            column: vec![C64::new(0.0, 0.0); N].into_boxed_slice(),
            scratch: vec![C64::new(0.0, 0.0); scratch].into_boxed_slice(),
            shell,
            wx,
            dir,
            ln_n,
        }
    }

    /// The shell of bin `(jx, jy)` (DFT indices `0 … 63`), 0 for DC.
    pub fn shell_of(&self, jx: usize, jy: usize) -> usize {
        self.shell[(jy % N) * N + (jx % N)] as usize
    }

    /// The normalized coefficient `C(jx, jy)` of the last [`analyze`](Self::analyze).
    pub fn coefficient(&self, jx: usize, jy: usize) -> C64 {
        self.grid[(jy % N) * N + (jx % N)] * (1.0 / CELLS as f64)
    }

    /// Transforms `q` (its `mean` is removed first) and accumulates the
    /// shell powers. 128 FFTs of 64 points; no allocation.
    pub fn analyze(&mut self, q: &[f64], mean: f64, out: &mut ShellPower) {
        for (g, s) in self.grid.iter_mut().zip(q.iter()) {
            *g = C64::new(*s - mean, 0.0);
        }
        for row in self.grid.as_chunks_mut::<N>().0 {
            self.fft.process_with_scratch(row, &mut self.scratch);
        }
        for x in 0..N {
            for y in 0..N {
                self.column[y] = self.grid[y * N + x];
            }
            self.fft.process_with_scratch(&mut self.column, &mut self.scratch);
            for y in 0..N {
                self.grid[y * N + x] = self.column[y];
            }
        }
        *out = ShellPower::default();
        let scale = 1.0 / (CELLS as f64 * CELLS as f64);
        for i in 0..CELLS {
            let n = self.shell[i] as usize;
            if n == 0 {
                continue;
            }
            let p = self.grid[i].norm_sqr() * scale;
            out.total[n] += p;
            let px = p * self.wx[i];
            out.x[n] += px;
            out.y[n] += p - px;
        }
    }

    /// The directional shell powers of the last [`analyze`](Self::analyze)
    /// (ADR 0006): `out[n] = (128/35)·Σ|C|²·cos⁸(ψ − α)` over the shell,
    /// `ψ` the bin's direction and `α` the direction of the unit vector
    /// `axis`. `128/35` is one over the mean of `cos⁸`: a field with no
    /// preferred direction gives the radial powers back.
    pub fn lobe(&self, axis: (f64, f64), out: &mut [f64; SHELLS + 1]) {
        *out = [0.0; SHELLS + 1];
        let scale = LOBE_GAIN / (CELLS as f64 * CELLS as f64);
        for i in 0..CELLS {
            let n = self.shell[i] as usize;
            if n == 0 {
                continue;
            }
            let c = self.dir[i].0 * axis.0 + self.dir[i].1 * axis.1;
            // cos⁶⁴ by six squarings.
            let mut w = c * c;
            for _ in 0..5 {
                w *= w;
            }
            out[n] += self.grid[i].norm_sqr() * scale * w;
        }
    }

    /// The harmonic coefficients of one channel: `A_n = √P_n·n^(−tilt)`
    /// with `P_n = (1 − f)·((1 − W)·total + W·directional) + f·lobe`,
    /// scaled by `1/max(1, ΣA_n)`, `C_n = (A_n/2)·e^{iθ_n}`.
    /// `amplitudes[n]` receives the scaled `A_n`. Returns the scale (`≤ 1`).
    /// With `focus` 0 the lobe is not read.
    #[allow(clippy::too_many_arguments)]
    pub fn coefficients(
        &self,
        power: &ShellPower,
        directional: &[f64; SHELLS + 1],
        lobe: &[f64; SHELLS + 1],
        focus: f64,
        width: f64,
        tilt: f64,
        phases: &[(f64, f64); SHELLS + 1],
        amplitudes: &mut [f64; SHELLS + 1],
        out: &mut [C64; MAX_HARMONIC + 1],
    ) -> f64 {
        let mut sum = 0.0;
        amplitudes[0] = 0.0;
        for n in 1..=SHELLS {
            let radial = (1.0 - width) * power.total[n] + width * directional[n];
            let p = if focus == 0.0 { radial } else { (1.0 - focus) * radial + focus * lobe[n] };
            let a = if p > 0.0 { p.sqrt() * (-tilt * self.ln_n[n]).exp() } else { 0.0 };
            amplitudes[n] = a;
            sum += a;
        }
        let scale = if sum > 1.0 { 1.0 / sum } else { 1.0 };
        out.fill(C64::new(0.0, 0.0));
        for n in 1..=SHELLS {
            amplitudes[n] *= scale;
            let half = 0.5 * amplitudes[n];
            out[n] = C64::new(half * phases[n].1, half * phases[n].0);
        }
        scale
    }
}

/// `(sin θ_n, cos θ_n)` of the fixed shell phases of `seed`.
pub fn shell_phases(seed: u16) -> [(f64, f64); SHELLS + 1] {
    std::array::from_fn(|n| if n == 0 { (0.0, 1.0) } else { sin_cos_turns(crate::field::seed::shell_phase(seed, n)) })
}
