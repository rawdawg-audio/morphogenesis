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

/// How the path is bent, turned and cross-read on one tick (ADR 0006).
/// The default is the path of TDD §5.1 as it stands.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PathMotion {
    /// `0..=1`: how far the path is bent towards the next shape.
    pub morph: f64,
    /// Turns by which the Figure Eight and the Trefoil are rotated.
    pub angle: f64,
    /// Probe Cross `c`.
    pub cross: f64,
    /// Centre of the second probe, field fractions.
    pub probe_x: f64,
    pub probe_y: f64,
}

impl PathMotion {
    /// `true` when the path is the plain one of TDD §5.1.
    #[inline]
    pub fn is_still(&self, path: ScanPath) -> bool {
        self.morph == 0.0 && self.cross == 0.0 && (self.angle == 0.0 || path == ScanPath::Circle)
    }
}

/// How far the second probe displaces the first one's reading at Probe
/// Cross 1, in turns of the path per unit of the centred field quantity.
pub const WARP: f64 = 0.25;

/// The shape a path morphs towards: Circle → Figure Eight → Trefoil → Circle.
#[inline]
pub fn next_path(path: ScanPath) -> ScanPath {
    match path {
        ScanPath::Circle => ScanPath::FigureEight,
        ScanPath::FigureEight => ScanPath::Trefoil,
        ScanPath::Trefoil => ScanPath::Circle,
    }
}

/// The unit offset of `path` at parameter `t` (turns), from the same
/// formulas the tables hold.
#[inline]
pub fn unit_point(path: ScanPath, t: f64) -> (f64, f64) {
    match path {
        ScanPath::Circle => {
            let (s, c) = sin_cos_turns(t);
            (c, s)
        }
        ScanPath::FigureEight => (sin_cos_turns(t).0, sin_cos_turns(2.0 * t).0),
        ScanPath::Trefoil => (sin_cos_turns(2.0 * t).1, sin_cos_turns(3.0 * t).0),
    }
}

/// The offset of the moved path for radius 1: each shape turned by the
/// angle (a circle is not turned: that would only shift the waveform's
/// phase), then blended by the morph.
#[derive(Clone, Copy, Debug)]
pub struct MovedShape {
    from: ScanPath,
    to: ScanPath,
    morph: f64,
    /// `(sin, cos)` of the angle.
    turn: (f64, f64),
}

impl MovedShape {
    pub fn new(path: ScanPath, motion: &PathMotion) -> MovedShape {
        MovedShape { from: path, to: next_path(path), morph: motion.morph, turn: sin_cos_turns(motion.angle) }
    }

    #[inline(always)]
    fn turned(&self, path: ScanPath, p: (f64, f64)) -> (f64, f64) {
        if path == ScanPath::Circle {
            p
        } else {
            (p.0 * self.turn.1 - p.1 * self.turn.0, p.0 * self.turn.0 + p.1 * self.turn.1)
        }
    }

    /// The offset built from the two shapes' own offsets `a` and `b`.
    #[inline(always)]
    pub fn blend(&self, a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
        let (a, b) = (self.turned(self.from, a), self.turned(self.to, b));
        (a.0 + self.morph * (b.0 - a.0), a.1 + self.morph * (b.1 - a.1))
    }

    /// The offset at path parameter `t` (turns).
    #[inline(always)]
    pub fn at(&self, t: f64) -> (f64, f64) {
        self.blend(unit_point(self.from, t), unit_point(self.to, t))
    }
}

/// `x` wrapped into `[0, 1)`.
#[inline]
fn wrap_unit(x: f64) -> f64 {
    x - x.floor()
}

/// [`sample_path`] for a path that is bent, turned or cross-read (ADR
/// 0006). Table point `m` of the moved shape is read at the first probe's
/// centre; with Probe Cross the second probe is read first at its own
/// centre, its mean is removed, and sample `m` of the first is taken at
/// path parameter `m/256 + WARP·c·b_m` instead. `scratch` holds the second
/// probe's samples. Returns `false` for a flat reading, as [`sample_path`].
pub fn sample_moved_path(
    q: &[f64],
    shapes: &PathShapes,
    geometry: &ScanGeometry,
    motion: &PathMotion,
    shift: f64,
    scratch: &mut [f64; TABLE],
    out: &mut [f64; TABLE],
) -> bool {
    let moved = MovedShape::new(geometry.path, motion);
    let (from, to) = (shapes.of(geometry.path), shapes.of(next_path(geometry.path)));
    let (cx, cy, r) = (wrap_unit(geometry.x + shift), wrap_unit(geometry.y), geometry.radius);
    let mut sum = 0.0;
    if motion.cross > 0.0 {
        let (bx, by) = (wrap_unit(motion.probe_x + shift), wrap_unit(motion.probe_y));
        let mut b_sum = 0.0;
        for m in 0..TABLE {
            let p = moved.blend(from[m], to[m]);
            let s = bilinear(q, bx + r * p.0, by + r * p.1);
            scratch[m] = s;
            b_sum += s;
        }
        let b_mean = b_sum / TABLE as f64;
        let depth = WARP * motion.cross;
        for m in 0..TABLE {
            let p = moved.at(m as f64 / TABLE as f64 + depth * (scratch[m] - b_mean));
            let s = bilinear(q, cx + r * p.0, cy + r * p.1);
            out[m] = s;
            sum += s;
        }
    } else {
        for m in 0..TABLE {
            let p = moved.blend(from[m], to[m]);
            let s = bilinear(q, cx + r * p.0, cy + r * p.1);
            out[m] = s;
            sum += s;
        }
    }
    centre(out, sum)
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

/// Removes the mean (`sum / 256`) from the path samples. Returns `false`
/// for a flat reading (every centred sample below [`FLAT`]): `out` is then
/// all zeros.
#[inline]
fn centre(out: &mut [f64; TABLE], sum: f64) -> bool {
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
    centre(out, sum)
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
