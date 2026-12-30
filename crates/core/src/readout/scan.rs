//! Scan (TDD §5.1): one closed path through the field, read once per cycle.
//!
//! 256 points `t = 2π·m/256` (the end point is not repeated) of
//!
//! * Circle: `(cx + r·cos t, cy + r·sin t)`
//! * Figure Eight: `(cx + r·sin t, cy + r·sin 2t)`
//! * Trefoil Trace: `(cx + r·cos 2t, cy + r·sin 3t)`
//!
//! in field fractions (`0…1`, wrapping), sampled from `q` bilinearly on the
//! torus. The mean is removed, the samples are analysed, harmonics above 64
//! are dropped and the rest is scaled by `1/max(1, 2·Σ|C_n|)`: a bound on
//! the peak, never a boost.

use super::wavetable::{TableBuilder, C64, MAX_HARMONIC, TABLE};
use crate::field::{MASK, N};
use crate::params::ScanPath;
use crate::trig::sin_cos_turns;

/// Offset of the left and right path centres at full Width, as a fraction of the field.
pub const STEREO_OFFSET: f64 = 0.10;

/// The unit shapes of the three paths: `(x, y)` offsets for radius 1.
#[derive(Debug)]
pub struct PathShapes {
    points: Box<[[(f64, f64); TABLE]; 3]>,
}

impl Default for PathShapes {
    fn default() -> Self {
        Self::new()
    }
}

impl PathShapes {
    /// Allocates and fills the three shapes. Not for the audio thread.
    pub fn new() -> PathShapes {
        let mut points = Box::new([[(0.0, 0.0); TABLE]; 3]);
        for m in 0..TABLE {
            let t = m as f64 / TABLE as f64;
            let (s1, c1) = sin_cos_turns(t);
            let (s2, c2) = sin_cos_turns(2.0 * t);
            let (s3, _) = sin_cos_turns(3.0 * t);
            points[ScanPath::Circle.index()][m] = (c1, s1);
            points[ScanPath::FigureEight.index()][m] = (s1, s2);
            points[ScanPath::Trefoil.index()][m] = (c2, s3);
        }
        PathShapes { points }
    }

    /// The unit offsets of `path`.
    #[inline]
    pub fn of(&self, path: ScanPath) -> &[(f64, f64); TABLE] {
        &self.points[path.index()]
    }
}

/// Where and how Scan reads on one tick.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScanGeometry {
    pub path: ScanPath,
    /// Centre, `0..=1` of the field.
    pub x: f64,
    pub y: f64,
    /// Radius, `0.08..=0.45` of the field.
    pub radius: f64,
}

/// `q` at field fraction `(fx, fy)`: bilinear between the four cells around
/// it, wrapping across both seams. `fx`, `fy` may be anywhere in `(−2, 2)`.
#[inline(always)]
pub fn bilinear(q: &[f64], fx: f64, fy: f64) -> f64 {
    // Shifted by two periods so the cast is a floor.
    let (gx, gy) = ((fx + 2.0) * N as f64, (fy + 2.0) * N as f64);
    let (ix, iy) = (gx as usize, gy as usize);
    let (tx, ty) = (gx - ix as f64, gy - iy as f64);
    let (x0, x1, y0, y1) = (ix & MASK, (ix + 1) & MASK, (iy & MASK) * N, ((iy + 1) & MASK) * N);
    let top = q[y0 + x0] + tx * (q[y0 + x1] - q[y0 + x0]);
    let bottom = q[y1 + x0] + tx * (q[y1 + x1] - q[y1 + x0]);
    top + ty * (bottom - top)
}

/// Path samples whose centred magnitude stays below this are a flat path:
/// what is left is the rounding of the mean, not a waveform, and the
/// readout is exactly silent (TDD §4.2: a uniform field has no field audio).
pub const FLAT: f64 = 1.0e-9;

/// Reads the 256 path samples of `geometry` with its centre moved by
/// `shift` on x, and removes their mean. Returns `false` for a flat path
/// (every centred sample below [`FLAT`]): `out` is then all zeros.
pub fn sample_path(q: &[f64], shapes: &PathShapes, geometry: &ScanGeometry, shift: f64, out: &mut [f64; TABLE]) -> bool {
    let shape = shapes.of(geometry.path);
    let (cx, cy, r) = (geometry.x + shift, geometry.y, geometry.radius);
    let mut sum = 0.0;
    for m in 0..TABLE {
        let s = bilinear(q, cx + r * shape[m].0, cy + r * shape[m].1);
        out[m] = s;
        sum += s;
    }
    let mean = sum / TABLE as f64;
    let mut peak = 0.0f64;
    for s in out.iter_mut() {
        *s -= mean;
        let a = s.abs();
        peak = if a > peak { a } else { peak };
    }
    if peak < FLAT {
        out.fill(0.0);
        return false;
    }
    true
}

/// The Scan coefficients of centred `samples`: `C_n = DFT/256` for
/// `n = 1 … 64`, DC zero, scaled by `1/max(1, 2·Σ|C_n|)`. Returns the
/// scale that was applied (`≤ 1`).
pub fn coefficients(builder: &mut TableBuilder, samples: &[f64; TABLE], out: &mut [C64; MAX_HARMONIC + 1]) -> f64 {
    builder.analyze(samples, out);
    out[0] = C64::new(0.0, 0.0);
    let mut sum = 0.0;
    for c in out[1..].iter() {
        sum += c.norm();
    }
    let bound = 2.0 * sum;
    let scale = if bound > 1.0 { 1.0 / bound } else { 1.0 };
    if scale != 1.0 {
        for c in out[1..].iter_mut() {
            *c *= scale;
        }
    }
    scale
}
