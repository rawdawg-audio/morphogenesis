//! The motion clock (ADR 0006): eleven phases that move the chemistry, the
//! scan path, the second probe and the spectral angle by themselves.
//!
//! Every phase advances on the field tick by `Motion Rate · ρ_j / 60`
//! turns, so on processed samples only. They restart from the seed
//! whenever the field is initialized: the same seed and the same notes
//! still give the same performance. Nothing here is random and nothing is
//! saved. With every depth at 0 the values that reach the solver and the
//! readouts are the parameters themselves, bit for bit.

use crate::field::seed;
use crate::field::TICK_HZ;
use crate::trig::sin_turns;

/// Number of phases.
pub const PHASES: usize = 11;

pub const FEED: usize = 0;
pub const KILL: usize = 1;
pub const DIFFUSION: usize = 2;
pub const ORBIT_X: usize = 3;
pub const ORBIT_Y: usize = 4;
pub const BREATHE: usize = 5;
pub const MORPH: usize = 6;
/// The path angle: accumulated turns, not a sine phase.
pub const PATH_ANGLE: usize = 7;
/// The spectral angle offset: accumulated half turns, not a sine phase.
pub const SPECTRAL_ANGLE: usize = 8;
pub const PROBE_X: usize = 9;
pub const PROBE_Y: usize = 10;

/// `ρ_j`: each phase's fixed fraction of the Motion Rate. Powers of the
/// reciprocals of the golden ratio and of the plastic number: pairwise
/// incommensurate, so the combination does not repeat.
pub const RATIOS: [f64; PHASES] = [
    1.0,
    0.618_033_988_749_894_9,
    0.381_966_011_250_105_1,
    0.754_877_666_246_692_7,
    0.569_840_290_998_053_2,
    0.430_159_709_001_946_8,
    0.236_067_977_499_789_7,
    0.5,
    0.324_717_957_244_746,
    0.877_438_833_123_346_4,
    0.682_327_803_828_019_3,
];

/// Largest swing of Feed, Kill and Diffusion U at drift 1.
pub const FEED_SWING: f64 = 0.012;
pub const KILL_SWING: f64 = 0.005;
pub const DIFFUSION_SWING: f64 = 0.08;
/// Largest wander of a path centre at Path Orbit 1, as a fraction of the field.
pub const ORBIT: f64 = 0.25;
/// Largest relative change of the radius at Path Breathe 1.
pub const BREATHE_DEPTH: f64 = 0.5;
/// The radius a breathing path never goes below or above.
pub const RADIUS_FLOOR: f64 = 0.04;
pub const RADIUS_CEILING: f64 = 0.45;
/// Offset of the second probe's centre from the first, on both axes.
pub const PROBE_OFFSET: f64 = 0.5;

/// The phases and their sines.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Motion {
    phase: [f64; PHASES],
    sine: [f64; PHASES],
}

impl Motion {
    /// The clock at the start of the field of `seed`.
    pub fn new(seed: u16) -> Motion {
        let mut m = Motion { phase: [0.0; PHASES], sine: [0.0; PHASES] };
        m.restart(seed);
        m
    }

    /// The field was initialized: every phase starts over from the seed.
    /// The two angles start at 0, so a path or a spectral angle that is
    /// not spun is exactly where its parameter puts it.
    pub fn restart(&mut self, seed: u16) {
        for j in 0..PHASES {
            self.phase[j] = if j == PATH_ANGLE || j == SPECTRAL_ANGLE { 0.0 } else { seed::motion_phase(seed, j) };
        }
        self.refresh();
    }

    fn refresh(&mut self) {
        for j in 0..PHASES {
            self.sine[j] = sin_turns(self.phase[j]);
        }
    }

    /// One field tick at Motion Rate `rate` (hertz); the two angles turn by
    /// their spin (`−1..=1`).
    pub fn advance(&mut self, rate: f64, path_spin: f64, spectral_spin: f64) {
        let step = rate / TICK_HZ as f64;
        for j in 0..PHASES {
            let gain = match j {
                PATH_ANGLE => path_spin,
                SPECTRAL_ANGLE => spectral_spin,
                _ => 1.0,
            };
            let p = self.phase[j] + step * RATIOS[j] * gain;
            // Into [0, 1): the step is far below one turn.
            self.phase[j] = p - p.floor();
        }
        self.refresh();
    }

    /// Phase `j` in turns, `0..1`.
    #[inline]
    pub fn phase(&self, j: usize) -> f64 {
        self.phase[j]
    }

    /// `sin(2π·φ_j)`.
    #[inline]
    pub fn sine(&self, j: usize) -> f64 {
        self.sine[j]
    }

    /// A value swung around `base` by `swing·depth·sin φ_j`, kept in `min..=max`.
    #[inline]
    pub fn swung(&self, j: usize, base: f64, swing: f64, depth: f64, min: f64, max: f64) -> f64 {
        let v = base + swing * depth * self.sine[j];
        if v < min {
            min
        } else if v > max {
            max
        } else {
            v
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn phases_start_from_the_seed_and_advance_by_their_ratio() {
        let mut m = Motion::new(2026);
        let start = m;
        assert_eq!(m.phase(PATH_ANGLE), 0.0);
        assert_eq!(m.phase(SPECTRAL_ANGLE), 0.0);
        assert_ne!(Motion::new(1).phase(FEED), m.phase(FEED));
        for _ in 0..60 {
            m.advance(0.5, 1.0, -1.0);
        }
        // One second at 0.5 Hz: half a turn times the ratio.
        for j in 0..PHASES {
            let gain = if j == SPECTRAL_ANGLE { -1.0 } else { 1.0 };
            let want = start.phase(j) + 0.5 * RATIOS[j] * gain;
            let want = want - want.floor();
            let d = (m.phase(j) - want).abs();
            assert!(d.min(1.0 - d) < 1e-12, "phase {j}");
            assert!((m.sine(j) - (std::f64::consts::TAU * m.phase(j)).sin()).abs() < 1e-14);
        }
        // Depth 0 leaves the base value alone, bit for bit.
        assert_eq!(m.swung(FEED, 0.035, FEED_SWING, 0.0, 0.01, 0.08).to_bits(), 0.035f64.to_bits());
        assert_eq!(m.swung(FEED, 0.079, FEED_SWING, 1.0, 0.01, 0.08).min(0.08), m.swung(FEED, 0.079, FEED_SWING, 1.0, 0.01, 0.08));
        m.restart(2026);
        assert_eq!(m, start);
    }
}
