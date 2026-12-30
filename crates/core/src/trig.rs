//! The one sine and cosine of the audio path: pure double arithmetic, no
//! table, no library call, the same bits on every machine that runs the
//! same build.
//!
//! [`sin_cos_turns`] takes its argument in **turns** (cycles): the phase of
//! an oscillator, a frequency per sample, a fraction of a path. The
//! argument is reduced exactly to an eighth of a turn either side of a
//! quadrant boundary and two Taylor polynomials (degree 15 and 16) are
//! evaluated there; their truncation error is below 5e-17, so the result is
//! within a few units in the last place of the mathematical value
//! (`trig::tests` measure 7e-16 against the library within one turn of the
//! origin, a figure that includes the rounding of the library's own
//! argument `2πx`).

/// 2π.
pub const TAU: f64 = std::f64::consts::TAU;

// 1/n! for the two series.
const S3: f64 = -1.0 / 6.0;
const S5: f64 = 1.0 / 120.0;
const S7: f64 = -1.0 / 5_040.0;
const S9: f64 = 1.0 / 362_880.0;
const S11: f64 = -1.0 / 39_916_800.0;
const S13: f64 = 1.0 / 6_227_020_800.0;
const S15: f64 = -1.0 / 1_307_674_368_000.0;
const C2: f64 = -1.0 / 2.0;
const C4: f64 = 1.0 / 24.0;
const C6: f64 = -1.0 / 720.0;
const C8: f64 = 1.0 / 40_320.0;
const C10: f64 = -1.0 / 3_628_800.0;
const C12: f64 = 1.0 / 479_001_600.0;
const C14: f64 = -1.0 / 87_178_291_200.0;
const C16: f64 = 1.0 / 20_922_789_888_000.0;

/// `(sin(2πx), cos(2πx))` for a finite `x` with `|x| < 2^40`.
///
/// Exact at the quadrant points: `sin_cos_turns(0.25) == (1.0, 0.0)`.
#[inline(always)]
pub fn sin_cos_turns(x: f64) -> (f64, f64) {
    // Nearest quarter turn (halves away from zero); `x − k/4` is exact.
    let k = (4.0 * x + if x >= 0.0 { 0.5 } else { -0.5 }) as i64;
    let a = (x - k as f64 * 0.25) * TAU;
    let a2 = a * a;
    let s = a * (1.0 + a2 * (S3 + a2 * (S5 + a2 * (S7 + a2 * (S9 + a2 * (S11 + a2 * (S13 + a2 * S15)))))));
    let c = 1.0 + a2 * (C2 + a2 * (C4 + a2 * (C6 + a2 * (C8 + a2 * (C10 + a2 * (C12 + a2 * (C14 + a2 * C16)))))));
    match k & 3 {
        0 => (s, c),
        1 => (c, -s),
        2 => (-s, -c),
        _ => (-c, s),
    }
}

/// `sin(2πx)`.
#[inline(always)]
pub fn sin_turns(x: f64) -> f64 {
    sin_cos_turns(x).0
}

/// `cos(2πx)`.
#[inline(always)]
pub fn cos_turns(x: f64) -> f64 {
    sin_cos_turns(x).1
}

/// The gain mask of one partial at `x = f / f_s` (TDD §5.3, §5.4): 1 up to
/// 0.40, a raised cosine down to exactly 0 at 0.48, 0 above. `x` is not
/// negative.
#[inline(always)]
pub fn nyquist_mask(x: f64) -> f64 {
    if x <= MASK_FULL {
        1.0
    } else if x >= MASK_ZERO {
        0.0
    } else {
        // ½(1 + cos(π·m)), m = 0…1 across the taper.
        0.5 * (1.0 + cos_turns(0.5 * (x - MASK_FULL) / (MASK_ZERO - MASK_FULL)))
    }
}

/// Up to this fraction of the sample rate a partial is at full level.
pub const MASK_FULL: f64 = 0.40;
/// From this fraction of the sample rate on a partial is silent.
pub const MASK_ZERO: f64 = 0.48;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_the_library_over_the_range_the_engine_uses() {
        let mut worst = 0.0f64;
        // Phases, frequencies per sample of masked Colony modes (up to ~12 turns), negative path offsets.
        for k in -400_000..=400_000 {
            let x = k as f64 * 3.1e-5 + 1.0e-7;
            let (s, c) = sin_cos_turns(x);
            let a = x * TAU;
            worst = worst.max((s - a.sin()).abs()).max((c - a.cos()).abs());
        }
        // The reference itself carries the rounding of x·2π (|x| ≤ 12.4: about 1e-14 at the far end);
        // near the origin, where that error vanishes, the agreement is to the last places.
        assert!(worst < 2.0e-14, "{worst:e}");
        let mut near = 0.0f64;
        for k in -20_000..=20_000 {
            let x = k as f64 * 5.0e-5;
            let (s, c) = sin_cos_turns(x);
            near = near.max((s - (x * TAU).sin()).abs()).max((c - (x * TAU).cos()).abs());
        }
        assert!(near < 1.0e-15, "{near:e}");
    }

    #[test]
    fn exact_points_and_unit_modulus() {
        assert_eq!(sin_cos_turns(0.0), (0.0, 1.0));
        assert_eq!(sin_cos_turns(0.25), (1.0, 0.0));
        assert_eq!(sin_cos_turns(0.5), (0.0, -1.0));
        assert_eq!(sin_cos_turns(0.75), (-1.0, 0.0));
        assert_eq!(sin_cos_turns(-0.25), (-1.0, 0.0));
        assert_eq!(sin_cos_turns(3.0), (0.0, 1.0));
        let mut worst = 0.0f64;
        for k in 0..100_000 {
            let (s, c) = sin_cos_turns(k as f64 * 1.234_567e-4);
            worst = worst.max((s * s + c * c - 1.0).abs());
        }
        assert!(worst < 5.0e-16, "{worst:e}");
        assert_eq!(sin_turns(0.25), 1.0);
        assert_eq!(cos_turns(0.5), -1.0);
    }

    #[test]
    fn mask_is_flat_then_a_raised_cosine_then_zero() {
        assert_eq!(nyquist_mask(0.0), 1.0);
        assert_eq!(nyquist_mask(0.40), 1.0);
        assert_eq!(nyquist_mask(0.48), 0.0);
        assert_eq!(nyquist_mask(0.5), 0.0);
        assert_eq!(nyquist_mask(11.0), 0.0);
        assert!((nyquist_mask(0.44) - 0.5).abs() < 1e-15);
        let mut last = 1.0;
        for k in 0..=800 {
            let m = nyquist_mask(0.40 + k as f64 * 1.0e-4);
            assert!(m <= last + 1e-16 && (0.0..=1.0).contains(&m));
            last = m;
        }
        let x = 0.42;
        let want = 0.5 * (1.0 + (std::f64::consts::PI * (x - 0.40) / 0.08).cos());
        assert!((nyquist_mask(x) - want).abs() < 1e-15);
    }
}
