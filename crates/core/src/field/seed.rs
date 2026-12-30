//! The deterministic initial field (TDD §3.3).
//!
//! `u = 1`, `v = 0`, then six raised-cosine patches on a 3×2 lattice whose
//! positions and radii come from an indexed integer hash of the Seed. No
//! clock, no operating-system randomness, no per-process hash. The field is
//! written directly, in a bounded number of cells: nothing is warmed up.

use super::{wrap_delta, CELLS, MASK, N};
use crate::trig::cos_turns;

/// SplitMix64 increment (the 64-bit golden ratio).
pub const GOLDEN: u64 = 0x9E37_79B9_7F4A_7C15;
/// SplitMix64 first multiplier.
pub const MIX1: u64 = 0xBF58_476D_1CE4_E5B9;
/// SplitMix64 second multiplier.
pub const MIX2: u64 = 0x94D0_49BB_1331_11EB;
/// Domain constant of the spectral phases, so they are independent of the
/// patch layout of the same seed ("MORPHASE" in ASCII).
pub const PHASE_DOMAIN: u64 = 0x4D4F_5250_4841_5345;

/// Patches of the initial field.
pub const PATCHES: usize = 6;
/// Largest jitter of a patch centre, in cells, either way.
pub const JITTER: f64 = 3.0;
/// Patch radius range in cells.
pub const RADIUS_MIN: f64 = 4.0;
pub const RADIUS_MAX: f64 = 6.0;

/// Output number `index` (from 0) of SplitMix64 started at `seed`.
#[inline]
pub fn splitmix64(seed: u64, index: u64) -> u64 {
    let mut z = seed.wrapping_add(GOLDEN.wrapping_mul(index.wrapping_add(1)));
    z = (z ^ (z >> 30)).wrapping_mul(MIX1);
    z = (z ^ (z >> 27)).wrapping_mul(MIX2);
    z ^ (z >> 31)
}

/// The high 53 bits of a hash as a number in `[0, 1)`.
#[inline]
pub fn unit(hash: u64) -> f64 {
    (hash >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)
}

/// One patch of the initial field, in cell coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Patch {
    pub x: f64,
    pub y: f64,
    pub radius: f64,
}

/// The six patches of `seed`: centres `((col + ½)·N/3, (row + ½)·N/2)`
/// moved by up to ±3 cells on each axis, radius 4…6 cells. Patch `i` uses
/// hash outputs `3i`, `3i + 1` and `3i + 2`.
pub fn patches(seed: u16) -> [Patch; PATCHES] {
    std::array::from_fn(|i| {
        let (col, row) = ((i % 3) as f64, (i / 3) as f64);
        let h = |k: u64| unit(splitmix64(seed as u64, 3 * i as u64 + k));
        Patch {
            x: (col + 0.5) * N as f64 / 3.0 + (2.0 * h(0) - 1.0) * JITTER,
            y: (row + 0.5) * N as f64 / 2.0 + (2.0 * h(1) - 1.0) * JITTER,
            radius: RADIUS_MIN + (RADIUS_MAX - RADIUS_MIN) * h(2),
        }
    })
}

/// The fixed phase of spectral shell `n` for `seed`, in turns `[0, 1)`
/// (TDD §5.2). Independent of the patch hashes of the same seed.
#[inline]
pub fn shell_phase(seed: u16, n: usize) -> f64 {
    unit(splitmix64(seed as u64 ^ PHASE_DOMAIN, n as u64))
}

/// Domain of the motion phases (ASCII "MOTIONMO"), apart from the patches and the shell phases.
pub const MOTION_DOMAIN: u64 = 0x4D4F_5449_4F4E_4D4F;

/// The starting phase of motion clock `j` for `seed`, in turns `[0, 1)` (ADR 0006).
#[inline]
pub fn motion_phase(seed: u16, j: usize) -> f64 {
    unit(splitmix64(seed as u64 ^ MOTION_DOMAIN, j as u64))
}

/// Writes the initial field of `seed`: `u = 1 − ½w`, `v = ½w` with
/// `w = max` over the patches of `½(1 + cos(π·d/r))` for `d < r` (periodic
/// shortest distance). Total mass is `N²`. Bounded: six neighbourhoods of
/// at most 14×14 cells after one pass over the grid.
pub fn write_initial(seed: u16, u: &mut [f64], v: &mut [f64], w: &mut [f64]) {
    debug_assert!(u.len() == CELLS && v.len() == CELLS && w.len() == CELLS);
    w.fill(0.0);
    for p in patches(seed) {
        let (bx, by) = (p.x.floor() as i64, p.y.floor() as i64);
        let reach = p.radius.ceil() as i64;
        for dy in -reach..=reach + 1 {
            let y = (by + dy).rem_euclid(N as i64) as usize;
            let ddy = wrap_delta(y as f64 - p.y);
            for dx in -reach..=reach + 1 {
                let x = (bx + dx).rem_euclid(N as i64) as usize;
                let ddx = wrap_delta(x as f64 - p.x);
                let d = (ddx * ddx + ddy * ddy).sqrt();
                if d < p.radius {
                    let weight = 0.5 * (1.0 + cos_turns(0.5 * d / p.radius));
                    let cell = &mut w[(y & MASK) * N + (x & MASK)];
                    if weight > *cell {
                        *cell = weight;
                    }
                }
            }
        }
    }
    for i in 0..CELLS {
        u[i] = 1.0 - 0.5 * w[i];
        v[i] = 0.5 * w[i];
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitmix_matches_the_published_sequence() {
        // The first outputs of SplitMix64 from state 0 and from 1234567 (Vigna's reference code).
        assert_eq!(splitmix64(0, 0), 0xE220_A839_7B1D_CDAF);
        assert_eq!(splitmix64(0, 1), 0x6E78_9E6A_A1B9_65F4);
        assert_eq!(splitmix64(0, 2), 0x06C4_5D18_8009_454F);
        assert_eq!(splitmix64(1_234_567, 0), 6_457_827_717_110_365_317);
        assert_eq!(splitmix64(1_234_567, 1), 3_203_168_211_198_807_973);
        assert_eq!(unit(0), 0.0);
        assert!(unit(u64::MAX) < 1.0 && unit(u64::MAX) > 0.999_999_999);
        assert_eq!(unit(1 << 63), 0.5);
    }

    #[test]
    fn patches_stay_inside_their_jitter_and_radius_ranges() {
        for seed in [0u16, 1, 2026, 4242, 65_535] {
            let ps = patches(seed);
            for (i, p) in ps.iter().enumerate() {
                let (cx, cy) = (((i % 3) as f64 + 0.5) * 64.0 / 3.0, ((i / 3) as f64 + 0.5) * 32.0);
                assert!((p.x - cx).abs() <= JITTER && (p.y - cy).abs() <= JITTER, "seed {seed} patch {i}");
                assert!((RADIUS_MIN..RADIUS_MAX).contains(&p.radius));
            }
            assert_eq!(ps, patches(seed), "a pure function of the seed");
        }
        assert_ne!(patches(2026), patches(2027));
        for n in 1..=45 {
            let t = shell_phase(2026, n);
            assert!((0.0..1.0).contains(&t));
            assert_eq!(t, shell_phase(2026, n));
        }
        assert_ne!(shell_phase(2026, 1), shell_phase(2027, 1));
        assert_ne!(shell_phase(2026, 1), shell_phase(2026, 2));
    }
}
