//! MOR-03: the three readouts of the one field (TDD §4.2, §5).
//!
//! Scan's bilinear sampling, paths, mean removal and known waveforms;
//! Spectrum's 2-D transform against a direct DFT, Parseval, plane waves,
//! shells, stereo weights and phases; the table builder's scaling, cutoffs
//! and blend law; Colony's tiles, ratios, damping, rotation, excitation and
//! bound; the ramp between two readouts; and that nothing sounds that the
//! field did not put there.

mod common;

use mor_core::analysis::{render_into, Timeline};
use mor_core::engine::{Engine, PrepareSpec};
use mor_core::field::seed::shell_phase;
use mor_core::field::{Field, CELLS, N};
use mor_core::params::{Mode, ParamId as P, ParamValues, ScanPath};
use mor_core::readout::colony::{self, ColonyFrame, Resonators, TILES};
use mor_core::readout::scan::{self, ScanGeometry};
use mor_core::readout::spectrum::{signed_k, ShellPower, SpectrumAnalyzer, SHELLS};
use mor_core::readout::wavetable::{MipBlend, TableBuilder, TableSet, C64, CUTOFFS, MAX_HARMONIC, MIPS, STORED, TABLE};
use mor_core::readout::{self, ReadoutInput, Readouts};
use mor_core::trig::nyquist_mask;
use std::f64::consts::PI;

const FS: f64 = 48_000.0;

fn max_abs(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
}

/// A field whose readout quantity is exactly `q(x, y)` at Field Blend 0
/// (`q = 1 − 2u`, `v = 0`). `q` must stay in `[−1, 1]`.
fn field_with_q(q: impl Fn(usize, usize) -> f64) -> Field {
    let mut field = Field::new(0);
    let u: Vec<f64> = (0..CELLS).map(|i| 0.5 * (1.0 - q(i % N, i / N))).collect();
    assert!(u.iter().all(|x| (0.0..=1.0).contains(x)));
    field.set_cells(&u, &vec![0.0; CELLS]);
    field
}

fn input(blend: f64, width: f64) -> ReadoutInput {
    ReadoutInput { blend, width, ..ReadoutInput::default() }
}

fn prepared(field: &Field, input: &ReadoutInput) -> Readouts {
    let mut r = Readouts::new(FS);
    r.prepare(field, input);
    r
}

/// The normalized harmonic coefficients of a stored table, by direct DFT.
fn table_coefficients(table: &[f64]) -> Vec<(f64, f64)> {
    assert_eq!(table.len(), STORED);
    common::dft(&table[..TABLE]).iter().map(|c| (c.0 / TABLE as f64, c.1 / TABLE as f64)).collect()
}

struct Lcg(u64);
impl Lcg {
    fn unit(&mut self) -> f64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

// ---------------------------------------------------------------- q and Scan

#[test]
fn q_is_the_bounded_blend_of_depletion_and_saturated_product() {
    let mut rng = Lcg(1);
    for _ in 0..2000 {
        let (u, v, b) = (rng.unit(), 3.0 * rng.unit(), rng.unit());
        let q = readout::q_of(u, v, b);
        assert!((q - common::q_of(u, v, b)).abs() < 1e-15);
        assert!((-1.0..=1.0).contains(&q));
    }
    assert_eq!(readout::q_of(1.0, 0.0, 0.3), -1.0, "the empty field reads −1 everywhere");
    assert_eq!(readout::q_of(0.0, 0.25, 1.0), 0.0, "v = ¼ is half saturation");
    // The production pass over an evolved field.
    let mut field = Field::new(2026);
    let c = mor_core::field::Chemistry::new(0.035, 0.060, 0.16, 0.5);
    for _ in 0..200 {
        field.step(&c).unwrap();
    }
    for blend in [0.0, 0.65, 1.0] {
        let r = prepared(&field, &input(blend, 0.3));
        let want: Vec<f64> = (0..CELLS).map(|i| common::q_of(field.u()[i], field.v()[i], blend)).collect();
        assert!(max_abs(r.q(), &want) < 1e-15, "blend {blend}");
        let mean = want.iter().sum::<f64>() / CELLS as f64;
        let var = want.iter().map(|q| (q - mean) * (q - mean)).sum::<f64>() / CELLS as f64;
        assert!((r.measured().q_mean - mean).abs() < 1e-12 && (r.measured().q_var - var).abs() < 1e-12);
    }
    // The solver never sees the readout: the field is the same after any number of readouts.
    let (u, v) = (field.u().to_vec(), field.v().to_vec());
    let _ = prepared(&field, &input(1.0, 1.0));
    assert_eq!((field.u(), field.v()), (&u[..], &v[..]));
}

#[test]
fn bilinear_sampling_wraps_across_both_seams() {
    let field = Field::new(2026);
    let q: Vec<f64> = (0..CELLS).map(|i| common::q_of(field.u()[i], field.v()[i], 0.65)).collect();
    let mut rng = Lcg(7);
    for _ in 0..5000 {
        // Path points range over about −0.55 … 1.55.
        let (fx, fy) = (-0.6 + 2.2 * rng.unit(), -0.6 + 2.2 * rng.unit());
        assert!((scan::bilinear(&q, fx, fy) - common::bilinear(&q, N, fx, fy)).abs() < 1e-13, "({fx}, {fy})");
    }
    // Exact at cell centres, and 0 and 1 are the same place on both axes.
    for (x, y) in [(0usize, 0usize), (63, 63), (17, 40), (63, 0)] {
        assert_eq!(scan::bilinear(&q, x as f64 / 64.0, y as f64 / 64.0), q[y * N + x]);
    }
    for t in [0.0, 0.123, 0.5, 0.987] {
        assert!((scan::bilinear(&q, 0.0, t) - scan::bilinear(&q, 1.0, t)).abs() < 1e-13);
        assert!((scan::bilinear(&q, t, 0.0) - scan::bilinear(&q, t, 1.0)).abs() < 1e-13);
        assert!((scan::bilinear(&q, t - 1.0, t) - scan::bilinear(&q, t, t)).abs() < 1e-13);
    }
    // Half way between the last and the first column: the mean of the two.
    let mid = scan::bilinear(&q, 63.5 / 64.0, 5.0 / 64.0);
    assert!((mid - 0.5 * (q[5 * N + 63] + q[5 * N])).abs() < 1e-14);
    let mid = scan::bilinear(&q, 9.0 / 64.0, 63.5 / 64.0);
    assert!((mid - 0.5 * (q[63 * N + 9] + q[9])).abs() < 1e-14);
}

#[test]
fn the_three_paths_are_closed_and_as_specified() {
    let r = Readouts::new(FS);
    for (index, path) in ScanPath::ALL.iter().enumerate() {
        let shape = r.shapes().of(*path);
        for m in 0..TABLE {
            let t = 2.0 * PI * m as f64 / TABLE as f64;
            let want = common::path_point(index, 0.0, 0.0, 1.0, t);
            assert!((shape[m].0 - want.0).abs() < 1e-14 && (shape[m].1 - want.1).abs() < 1e-14, "{path:?} point {m}");
        }
        // The end point is not repeated: the last sample is one step before the start, not on it.
        let closing = common::path_point(index, 0.0, 0.0, 1.0, 2.0 * PI);
        assert!((closing.0 - shape[0].0).abs() < 1e-12 && (closing.1 - shape[0].1).abs() < 1e-12, "closed");
        let step = ((shape[255].0 - shape[0].0).powi(2) + (shape[255].1 - shape[0].1).powi(2)).sqrt();
        assert!(step > 1e-3, "{path:?}: the last point is not the first");
    }
    let (a, b, c) = (r.shapes().of(ScanPath::Circle), r.shapes().of(ScanPath::FigureEight), r.shapes().of(ScanPath::Trefoil));
    assert!(a[32] != b[32] && b[32] != c[32] && a[32] != c[32]);
}

#[test]
fn scan_samples_are_the_centred_path_readings_of_each_channel() {
    let mut field = Field::new(2026);
    let c = mor_core::field::Chemistry::new(0.035, 0.060, 0.16, 0.5);
    for _ in 0..300 {
        field.step(&c).unwrap();
    }
    for (index, path) in ScanPath::ALL.iter().enumerate() {
        for (cx, cy, radius, width, blend) in [(0.5, 0.5, 0.32, 0.3, 0.65), (0.0, 1.0, 0.45, 1.0, 0.0), (0.9, 0.05, 0.08, 0.0, 1.0)] {
            let input =
                ReadoutInput { blend, geometry: ScanGeometry { path: *path, x: cx, y: cy, radius }, width, ..ReadoutInput::default() };
            let r = prepared(&field, &input);
            let q: Vec<f64> = (0..CELLS).map(|i| common::q_of(field.u()[i], field.v()[i], blend)).collect();
            for (channel, shift) in [(0usize, -0.10 * width), (1, 0.10 * width)] {
                let mut want: Vec<f64> = (0..TABLE)
                    .map(|m| {
                        let (x, y) = common::path_point(index, cx + shift, cy, radius, 2.0 * PI * m as f64 / TABLE as f64);
                        common::bilinear(&q, N, x, y)
                    })
                    .collect();
                let mean = want.iter().sum::<f64>() / TABLE as f64;
                want.iter_mut().for_each(|s| *s -= mean);
                let got = &r.measured().scan_samples[channel];
                assert!(max_abs(got, &want) < 1e-12, "{path:?} channel {channel}");
                assert!(got.iter().sum::<f64>().abs() < 1e-12, "the mean is removed");
            }
            if width == 0.0 {
                assert_eq!(r.measured().scan_samples[0], r.measured().scan_samples[1], "Width 0: one path");
                for m in 0..MIPS {
                    assert_eq!(r.target().scan[0].mip(m), r.target().scan[1].mip(m), "Width 0: one table, bit for bit");
                }
            } else {
                assert!(max_abs(&r.measured().scan_samples[0], &r.measured().scan_samples[1]) > 1e-3, "Width moves the two paths apart");
            }
        }
    }
}

/// A field that is one cosine across x, read on a circle: the waveform is
/// `−A·cos(2π·r·cos t)`, whose harmonics are Bessel functions (Jacobi–Anger):
/// only even ones, `|C_2k| = A·|J_2k(2πr)|`.
#[test]
fn a_known_field_gives_the_expected_waveform() {
    let amplitude = 0.8;
    let field = field_with_q(|x, _| amplitude * (2.0 * PI * x as f64 / N as f64).cos());
    for radius in [0.2, 0.32, 0.45] {
        let input = ReadoutInput {
            blend: 0.0,
            geometry: ScanGeometry { path: ScanPath::Circle, x: 0.5, y: 0.5, radius },
            width: 0.0,
            ..ReadoutInput::default()
        };
        let r = prepared(&field, &input);
        let z = 2.0 * PI * radius;
        let expected: Vec<f64> = (0..=12).map(|n| if n % 2 == 0 { amplitude * common::bessel_j(n, z).abs() } else { 0.0 }).collect();
        let bound: f64 = 2.0 * expected[1..].iter().sum::<f64>();
        let scale = if bound > 1.0 { 1.0 / bound } else { 1.0 };
        assert!((r.measured().scan_scale[0] - scale).abs() < 5e-3, "radius {radius}: scale {} vs {scale}", r.measured().scan_scale[0]);
        let c = table_coefficients(r.target().scan[0].mip(MIPS - 1));
        for n in 1..=12 {
            let got = (c[n].0 * c[n].0 + c[n].1 * c[n].1).sqrt();
            // Bilinear interpolation of a 64-cell cosine is within 0.2 % of it.
            assert!((got - scale * expected[n]).abs() < 2.5e-3, "radius {radius} harmonic {n}: {got} vs {}", scale * expected[n]);
        }
        assert!(c[0].0.abs() < 1e-15, "no DC");
        // The waveform itself, in time: −A·cos(z·cos t) without its mean.
        let table = r.target().scan[0].mip(MIPS - 1);
        let mean = -amplitude * common::bessel_j(0, z);
        for m in (0..TABLE).step_by(7) {
            let t = 2.0 * PI * m as f64 / TABLE as f64;
            let want = scale * (-amplitude * (z * t.cos()).cos() - mean);
            assert!((table[m] - want).abs() < 4e-3, "radius {radius} sample {m}: {} vs {want}", table[m]);
        }
    }
    // A field that only varies along y is read identically by paths at any x: Scan depends on where it reads.
    let vertical = field_with_q(|_, y| 0.5 * (2.0 * PI * 3.0 * y as f64 / N as f64).sin());
    let at = |x: f64, y: f64| {
        let input = ReadoutInput {
            blend: 0.0,
            geometry: ScanGeometry { path: ScanPath::Circle, x, y, radius: 0.2 },
            width: 0.0,
            ..ReadoutInput::default()
        };
        prepared(&vertical, &input).target().scan[0].mip(MIPS - 1).to_vec()
    };
    assert!(max_abs(&at(0.2, 0.5), &at(0.7, 0.5)) < 1e-12);
    assert!(max_abs(&at(0.5, 0.5), &at(0.5, 0.6)) > 0.05, "moving the centre along the gradient changes the waveform");
}

/// Scan never amplifies: a faint field gives a faint table (scale exactly
/// 1), a harsh one is scaled down to a bounded table, and an offset changes
/// nothing.
#[test]
fn scan_removes_the_mean_bounds_the_peak_and_never_boosts() {
    let pattern = |x: usize, y: usize| ((2.0 * PI * 2.0 * x as f64 / 64.0).sin() + (2.0 * PI * 3.0 * y as f64 / 64.0).cos()) * 0.5;
    let geometry = ReadoutInput { blend: 0.0, width: 0.3, ..ReadoutInput::default() };
    let table = |field: &Field| {
        let r = prepared(field, &geometry);
        (r.target().scan[0].mip(MIPS - 1).to_vec(), r.measured().scan_scale[0])
    };
    let (full, scale_full) = table(&field_with_q(|x, y| 0.4 * pattern(x, y)));
    let (faint, scale_faint) = table(&field_with_q(|x, y| 0.4e-3 * pattern(x, y)));
    let (offset, _) = table(&field_with_q(|x, y| 0.4 * pattern(x, y) + 0.3));
    assert_eq!((scale_full, scale_faint), (1.0, 1.0), "below the bound nothing is scaled");
    let peak = |t: &[f64]| t.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    assert!((peak(&faint) / peak(&full) - 1e-3).abs() < 1e-6, "a thousand times fainter field, a thousand times fainter table");
    assert!(max_abs(&offset, &full) < 1e-12, "an offset is not signal");
    assert!(full.iter().take(TABLE).sum::<f64>().abs() < 1e-12, "no DC in the table");
    // A harsh field: random ±1 cells. The coefficient sum bounds the peak, so the scale is below 1.
    let mut rng = Lcg(99);
    let cells: Vec<f64> = (0..CELLS).map(|_| if rng.unit() < 0.5 { -1.0 } else { 1.0 }).collect();
    let harsh = field_with_q(|x, y| cells[y * N + x]);
    let r = prepared(&harsh, &geometry);
    assert!(r.measured().scan_scale[0] < 1.0);
    for m in 0..MIPS {
        assert!(peak(r.target().scan[0].mip(m)) <= 1.0 + 1e-12, "table {m} is bounded");
    }
    let c = table_coefficients(r.target().scan[0].mip(MIPS - 1));
    let sum: f64 = (1..=MAX_HARMONIC).map(|n| (c[n].0 * c[n].0 + c[n].1 * c[n].1).sqrt()).sum();
    assert!((2.0 * sum - 1.0).abs() < 1e-9, "scaled to exactly the bound: {}", 2.0 * sum);
    assert!((MAX_HARMONIC + 1..TABLE / 2).all(|n| c[n].0.abs() < 1e-13 && c[n].1.abs() < 1e-13), "harmonics above 64 are dropped");
}

// ---------------------------------------------------------------- the table oscillator

#[test]
fn tables_hold_exactly_the_harmonics_up_to_their_cutoff() {
    let mut builder = TableBuilder::new();
    let mut set = TableSet::new();
    // A unit sine: C_1 = −i/2.
    let mut c = [C64::new(0.0, 0.0); MAX_HARMONIC + 1];
    c[1] = C64::new(0.0, -0.5);
    builder.build(&c, &mut set);
    for m in 0..MIPS {
        let t = set.mip(m);
        for j in 0..TABLE {
            // The reference here is the platform's own sine, which differs from one C library to another in the
            // last bit or two: 1e-15 held on Linux and with MinGW and failed by a hair with MSVC (CI, sample 250).
            assert!((t[j] - (2.0 * PI * j as f64 / TABLE as f64).sin()).abs() < 3e-15, "table {m} sample {j}");
        }
        assert_eq!(t[TABLE], t[0], "the stored end wraps to the start");
    }
    // Sixty-four random harmonics.
    let mut rng = Lcg(5);
    let mut c = [C64::new(0.0, 0.0); MAX_HARMONIC + 1];
    for n in 1..=MAX_HARMONIC {
        c[n] = C64::new(rng.unit() - 0.5, rng.unit() - 0.5) * (0.2 / n as f64);
    }
    c[0] = C64::new(9.0, 9.0); // the DC slot is ignored
    builder.build(&c, &mut set);
    let pairs: Vec<(f64, f64)> = c.iter().map(|z| (z.re, z.im)).collect();
    for (m, cutoff) in CUTOFFS.iter().enumerate() {
        let got = table_coefficients(set.mip(m));
        for n in 0..TABLE / 2 {
            let want = if n >= 1 && n <= *cutoff { pairs[n] } else { (0.0, 0.0) };
            assert!((got[n].0 - want.0).abs() < 1e-14 && (got[n].1 - want.1).abs() < 1e-14, "table {m} harmonic {n}");
        }
        // And in time: the direct sum over the kept harmonics.
        for j in (0..TABLE).step_by(5) {
            assert!((set.mip(m)[j] - common::additive(&pairs, *cutoff, j as f64 / TABLE as f64)).abs() < 1e-13);
        }
    }
    assert_eq!(CUTOFFS, [1, 2, 4, 8, 16, 32, 64]);
    // The analysis is the same normalization: C_n = DFT/256.
    let samples: [f64; TABLE] = std::array::from_fn(|j| common::additive(&pairs, 64, j as f64 / TABLE as f64) + 0.25);
    let mut out = [C64::new(0.0, 0.0); MAX_HARMONIC + 1];
    builder.analyze(&samples, &mut out);
    assert!((out[0].re - 0.25).abs() < 1e-14 && out[0].im.abs() < 1e-14);
    for n in 1..=MAX_HARMONIC {
        assert!((out[n].re - pairs[n].0).abs() < 1e-14 && (out[n].im - pairs[n].1).abs() < 1e-14, "harmonic {n}");
    }
    let direct = common::dft(&samples);
    assert!((out[5].re - direct[5].0 / 256.0).abs() < 1e-14 && (out[5].im - direct[5].1 / 256.0).abs() < 1e-14);
    // Reading: periodic linear interpolation.
    let t = set.mip(6);
    assert_eq!(set.read(6, 0.0), t[0]);
    assert!((set.read(6, 10.5 / 256.0) - 0.5 * (t[10] + t[11])).abs() < 1e-15);
    assert!((set.read(6, 255.75 / 256.0) - (0.25 * t[255] + 0.75 * t[0])).abs() < 1e-15, "the last interval wraps");
}

/// The blend law of TDD §5.3: which two tables, with what weight, at every
/// frequency; no included harmonic at or above 0.48·f_s; continuous.
#[test]
fn the_table_blend_follows_the_frequency_and_is_continuous() {
    let at = |s: f64| MipBlend::for_frequency(0.48 / s);
    let b = at(300.0);
    assert_eq!((b.lower, b.upper, b.weight, b.taper), (6, 6, 1.0, 1.0));
    assert_eq!((at(128.0).upper, at(128.0).weight), (6, 1.0));
    let b = at(100.0);
    assert_eq!((b.lower, b.upper), (5, 6));
    assert!((b.weight - (100.0f64 / 64.0).log2()).abs() < 1e-12);
    let b = at(64.0);
    assert_eq!((b.lower, b.upper), (5, 6));
    assert!(b.weight.abs() < 1e-12, "at s = H the new octave has weight 0");
    let b = at(63.9);
    assert_eq!((b.lower, b.upper), (4, 5));
    assert!((b.weight - (63.9f64 / 32.0).log2()).abs() < 1e-12);
    let b = at(2.0);
    assert_eq!((b.lower, b.upper), (0, 1));
    assert!(b.weight.abs() < 1e-12);
    assert_eq!((at(1.99).lower, at(1.99).upper, at(1.99).weight), (0, 0, 0.0));
    assert_eq!((at(1.0).lower, at(1.0).upper), (0, 0));
    assert_eq!(at(1.0).taper, 0.0, "a fundamental at 0.48·f_s is silent");
    assert_eq!(at(0.7).taper, 0.0);
    assert_eq!(MipBlend::for_frequency(0.0), MipBlend::SILENT);
    assert_eq!(MipBlend::for_frequency(f64::NAN), MipBlend::SILENT);
    // The effective weight of harmonic n at s harmonics of headroom.
    let weight = |s: f64, n: usize| {
        let b = at(s);
        let (low, high) = (usize::from(n <= CUTOFFS[b.lower]) as f64, usize::from(n <= CUTOFFS[b.upper]) as f64);
        (low + b.weight * (high - low)) * b.taper
    };
    let mut s = 0.8;
    while s < 400.0 {
        let next = s * 1.0005;
        for n in 1..=MAX_HARMONIC {
            let (w0, w1) = (weight(s, n), weight(next, n));
            // A step of 0.05 % in frequency: the steepest law (the fundamental's taper) moves 0.5 % at most.
            assert!((w1 - w0).abs() < 6e-3, "harmonic {n} jumps at s = {s}: {w0} -> {w1}");
            // Nothing at or above 0.48·f_s: harmonic n needs n ≤ s.
            if w0 > 0.0 {
                assert!(n as f64 <= s, "harmonic {n} plays with only {s} harmonics of headroom");
            }
            // Fully present once the table that first holds it (cutoff: the next power of two) has
            // fully faded in, which is at twice that cutoff.
            if s >= 2.0 * n.next_power_of_two() as f64 && n > 1 {
                assert!((w0 - 1.0).abs() < 1e-12, "harmonic {n} at s = {s}: {w0}");
            }
        }
        s = next;
    }
    // The fundamental's own taper: 1 up to 0.40·f_s, a raised cosine to 0 at 0.48·f_s.
    for x in [0.01, 0.2, 0.40, 0.42, 0.44, 0.47, 0.48, 0.6] {
        let want = if x <= 0.40 {
            1.0
        } else if x >= 0.48 {
            0.0
        } else {
            0.5 * (1.0 + (PI * (x - 0.40) / 0.08).cos())
        };
        assert!((MipBlend::for_frequency(x).taper - want).abs() < 1e-15, "x = {x}");
        assert!((nyquist_mask(x) - want).abs() < 1e-15);
    }
}

// ---------------------------------------------------------------- Spectrum

fn shell_powers(analyzer: &mut SpectrumAnalyzer, q: &[f64]) -> ShellPower {
    let mean = q.iter().sum::<f64>() / CELLS as f64;
    let mut out = ShellPower::default();
    analyzer.analyze(q, mean, &mut out);
    out
}

#[test]
fn the_2d_transform_is_the_direct_dft_and_obeys_parseval() {
    let mut field = Field::new(4242);
    let c = mor_core::field::Chemistry::new(0.03, 0.057, 0.16, 0.5);
    for _ in 0..400 {
        field.step(&c).unwrap();
    }
    let q: Vec<f64> = (0..CELLS).map(|i| common::q_of(field.u()[i], field.v()[i], 0.65)).collect();
    let mean = q.iter().sum::<f64>() / CELLS as f64;
    let centred: Vec<f64> = q.iter().map(|x| x - mean).collect();
    let mut analyzer = SpectrumAnalyzer::new();
    let power = shell_powers(&mut analyzer, &q);
    // Every one of the 4096 coefficients against the direct double sum.
    let direct = common::dft2(&centred, N);
    let mut worst = 0.0f64;
    for jy in 0..N {
        for jx in 0..N {
            let got = analyzer.coefficient(jx, jy);
            let want = direct[jy * N + jx];
            worst = worst.max((got.re - want.0).abs()).max((got.im - want.1).abs());
        }
    }
    assert!(worst < 1e-13, "{worst:e}");
    // Shells: every bin but DC belongs to round(|k|), and their powers add up as the direct ones do.
    let mut want = ShellPower::default();
    for jy in 0..N {
        for jx in 0..N {
            let (kx, ky) = (common::signed_k(jx, N), common::signed_k(jy, N));
            let n = (kx * kx + ky * ky).sqrt().round() as usize;
            assert_eq!(analyzer.shell_of(jx, jy), n, "bin ({jx}, {jy})");
            assert_eq!((signed_k(jx) as f64, signed_k(jy) as f64), (kx, ky));
            if n == 0 {
                continue;
            }
            let p = direct[jy * N + jx].0.powi(2) + direct[jy * N + jx].1.powi(2);
            want.total[n] += p;
            want.x[n] += p * kx * kx / (kx * kx + ky * ky);
            want.y[n] += p * ky * ky / (kx * kx + ky * ky);
        }
    }
    assert_eq!(analyzer.shell_of(0, 0), 0);
    assert_eq!(analyzer.shell_of(32, 32), 45, "the corner of the spectrum is the last shell");
    assert_eq!(SHELLS, 45);
    for n in 0..=SHELLS {
        assert!((power.total[n] - want.total[n]).abs() < 1e-14, "shell {n}");
        assert!((power.x[n] - want.x[n]).abs() < 1e-14 && (power.y[n] - want.y[n]).abs() < 1e-14);
        assert!((power.x[n] + power.y[n] - power.total[n]).abs() < 1e-15, "the two directions share the power");
    }
    assert_eq!(power.total[0], 0.0, "no DC shell");
    // Parseval: the shell powers sum to the mean square of the centred field.
    let mean_square = centred.iter().map(|x| x * x).sum::<f64>() / CELLS as f64;
    assert!((power.sum() - mean_square).abs() < 1e-13 * mean_square.max(1.0), "{} vs {mean_square}", power.sum());
    assert!(mean_square > 1e-3);
    // The mean is not signal; a translation does not move power between shells (the documented limitation).
    let shifted_mean: Vec<f64> = q.iter().map(|x| x * 0.5 + 0.2).collect();
    let half = shell_powers(&mut analyzer, &shifted_mean);
    let translated: Vec<f64> = (0..CELLS).map(|i| q[((i / N + 11) % N) * N + (i % N + 29) % N]).collect();
    let moved = shell_powers(&mut analyzer, &translated);
    for n in 1..=SHELLS {
        assert!((half.total[n] - 0.25 * power.total[n]).abs() < 1e-14);
        assert!((moved.total[n] - power.total[n]).abs() < 1e-13, "shell {n} after a translation");
    }
}

#[test]
fn a_plane_wave_lands_in_its_shell_with_its_power_and_direction() {
    let mut analyzer = SpectrumAnalyzer::new();
    let amplitude = 0.6;
    for (kx, ky) in [(1i32, 0i32), (0, 7), (3, 4), (-3, 4), (5, 12), (30, 30), (20, -21), (31, 0)] {
        let q: Vec<f64> = (0..CELLS)
            .map(|i| amplitude * (2.0 * PI * (kx as f64 * (i % N) as f64 + ky as f64 * (i / N) as f64) / N as f64 + 0.7).cos())
            .collect();
        let p = shell_powers(&mut analyzer, &q);
        let shell = ((kx * kx + ky * ky) as f64).sqrt().round() as usize;
        for n in 1..=SHELLS {
            let want = if n == shell { amplitude * amplitude / 2.0 } else { 0.0 };
            assert!((p.total[n] - want).abs() < 1e-13, "wave ({kx}, {ky}): shell {n} holds {}", p.total[n]);
        }
        let k2 = (kx * kx + ky * ky) as f64;
        assert!((p.x[shell] - p.total[shell] * (kx * kx) as f64 / k2).abs() < 1e-13);
        assert!((p.y[shell] - p.total[shell] * (ky * ky) as f64 / k2).abs() < 1e-13);
    }
    // The Nyquist corner: cos(π(x + y)) is ±1, its mean square is A², and it is shell 45.
    let q: Vec<f64> = (0..CELLS).map(|i| amplitude * if (i % N + i / N) % 2 == 0 { 1.0 } else { -1.0 }).collect();
    let p = shell_powers(&mut analyzer, &q);
    assert!((p.total[45] - amplitude * amplitude).abs() < 1e-13 && (p.sum() - amplitude * amplitude).abs() < 1e-13);
}

#[test]
fn spectrum_amplitudes_tilt_stereo_and_phases() {
    // Two waves: shell 2 along x, shell 8 along y.
    let q = |x: usize, y: usize| 0.3 * (2.0 * PI * 2.0 * x as f64 / 64.0).cos() + 0.2 * (2.0 * PI * 8.0 * y as f64 / 64.0).sin();
    let field = field_with_q(q);
    let run = |width: f64, tilt: f64, seed: u16| {
        let input = ReadoutInput { blend: 0.0, width, tilt, seed, ..ReadoutInput::default() };
        prepared(&field, &input)
    };
    // Tilt 0, Width 0: A_n = √P_n, the same in both channels, nothing else.
    let r = run(0.0, 0.0, 2026);
    let a = &r.measured().amplitudes;
    assert!((a[0][2] - 0.3 / 2f64.sqrt()).abs() < 1e-12 && (a[0][8] - 0.2 / 2f64.sqrt()).abs() < 1e-12);
    assert!((1..=SHELLS).filter(|n| *n != 2 && *n != 8).all(|n| a[0][n].abs() < 1e-12), "amplitudes come from measured power only");
    assert_eq!(a[0], a[1]);
    assert_eq!(r.measured().spectrum_scale, [1.0, 1.0], "the sum is below 1: nothing is scaled, nothing is boosted");
    for m in 0..MIPS {
        assert_eq!(r.target().spectrum[0].mip(m), r.target().spectrum[1].mip(m), "Width 0: one table, bit for bit");
    }
    // Tilt: n^(−tilt).
    let tilted = run(0.0, 1.5, 2026);
    let t = &tilted.measured().amplitudes[0];
    assert!((t[2] - a[0][2] * 2f64.powf(-1.5)).abs() < 1e-12 && (t[8] - a[0][8] * 8f64.powf(-1.5)).abs() < 1e-12);
    // Width 1: left hears structure along x only, right along y only.
    let wide = run(1.0, 0.0, 2026);
    let w = &wide.measured().amplitudes;
    assert!((w[0][2] - a[0][2]).abs() < 1e-12 && w[0][8].abs() < 1e-9, "left: {} {}", w[0][2], w[0][8]);
    assert!(w[1][2].abs() < 1e-9 && (w[1][8] - a[0][8]).abs() < 1e-12, "right: {} {}", w[1][2], w[1][8]);
    // Width ½: P^L = ½·P + ½·P_x.
    let mid = run(0.5, 0.0, 2026);
    let m = &mid.measured().amplitudes;
    assert!((m[0][2] - a[0][2]).abs() < 1e-12 && (m[0][8] - a[0][8] * 0.5f64.sqrt()).abs() < 1e-12);
    assert!((m[1][2] - a[0][2] * 0.5f64.sqrt()).abs() < 1e-12 && (m[1][8] - a[0][8]).abs() < 1e-12);
    // A quarter turn of the field swaps the two channels.
    let turned = field_with_q(|x, y| q(y, (N - x) % N));
    let input = ReadoutInput { blend: 0.0, width: 1.0, tilt: 0.0, ..ReadoutInput::default() };
    let rt = prepared(&turned, &input);
    for n in 1..=SHELLS {
        assert!(
            (rt.measured().amplitudes[0][n] - w[1][n]).abs() < 1e-9 && (rt.measured().amplitudes[1][n] - w[0][n]).abs() < 1e-9,
            "shell {n}"
        );
    }
    // The table: harmonic n with amplitude A_n and the seed's fixed phase, the same in both channels.
    for seed in [2026u16, 7] {
        let r = run(0.4, 0.25, seed);
        for channel in 0..2 {
            let amplitudes = &r.measured().amplitudes[channel];
            let c = table_coefficients(r.target().spectrum[channel].mip(MIPS - 1));
            for n in 1..=SHELLS {
                let theta = 2.0 * PI * shell_phase(seed, n);
                let want = (0.5 * amplitudes[n] * theta.cos(), 0.5 * amplitudes[n] * theta.sin());
                assert!((c[n].0 - want.0).abs() < 1e-13 && (c[n].1 - want.1).abs() < 1e-13, "seed {seed} channel {channel} harmonic {n}");
            }
            assert!(c[0].0.abs() < 1e-15 && (SHELLS + 1..TABLE / 2).all(|n| c[n].0.abs() < 1e-14 && c[n].1.abs() < 1e-14));
            let table = r.target().spectrum[channel].mip(MIPS - 1);
            for j in (0..TABLE).step_by(9) {
                let want: f64 =
                    (1..=SHELLS).map(|n| amplitudes[n] * (2.0 * PI * (n as f64 * j as f64 / 256.0 + shell_phase(seed, n))).cos()).sum();
                assert!((table[j] - want).abs() < 1e-12);
            }
        }
    }
    // Another seed: other phases, the same amplitudes.
    let (s1, s2) = (run(0.4, 0.25, 2026), run(0.4, 0.25, 7));
    assert_eq!(s1.measured().amplitudes, s2.measured().amplitudes);
    assert!(max_abs(s1.target().spectrum[0].mip(6), s2.target().spectrum[0].mip(6)) > 0.05);
    // A dense spectrum is scaled to Σ A_n = 1, never above.
    let mut rng = Lcg(3);
    let cells: Vec<f64> = (0..CELLS).map(|_| 2.0 * rng.unit() - 1.0).collect();
    let noisy = field_with_q(|x, y| cells[y * N + x]);
    let r = prepared(&noisy, &ReadoutInput { blend: 0.0, width: 0.0, tilt: 0.0, ..ReadoutInput::default() });
    let sum: f64 = r.measured().amplitudes[0].iter().sum();
    assert!(r.measured().spectrum_scale[0] < 1.0 && (sum - 1.0).abs() < 1e-12, "{sum}");
    assert!(r.target().spectrum[0].mip(6).iter().all(|x| x.abs() <= 1.0 + 1e-12));
}

// ---------------------------------------------------------------- Colony

#[test]
fn tiles_measure_the_saturated_product_of_their_sixteen_by_sixteen_cells() {
    let mut field = Field::new(2026);
    let c = mor_core::field::Chemistry::new(0.022, 0.051, 0.16, 0.5);
    for _ in 0..500 {
        field.step(&c).unwrap();
    }
    // Brute force: every cell asks which tile it is in.
    let mut want = [0.0f64; TILES];
    for y in 0..N {
        for x in 0..N {
            let v = field.v()[y * N + x];
            want[(y / 16) * 4 + x / 16] += v / (v + 0.25) / 256.0;
        }
    }
    let r = prepared(&field, &input(0.65, 0.3));
    for i in 0..TILES {
        assert!((r.target().tiles[i] - want[i]).abs() < 1e-14, "tile {i}");
        assert!((colony::tile_activities(field.v())[i] - want[i]).abs() < 1e-14);
        assert!((0.0..1.0).contains(&want[i]));
    }
    assert!(want.iter().cloned().fold(0.0, f64::max) > 0.1, "a developed field has active tiles");
    // Field Blend does not touch Colony: it measures V.
    let other = prepared(&field, &input(0.0, 0.3));
    assert_eq!(other.target().tiles, r.target().tiles);
    // One hot cell lights exactly its tile; x is the column.
    let mut v = vec![0.0; CELLS];
    v[5 * N + 40] = 0.75; // x 40 → column 2, y 5 → row 0: tile 2
    let mut single = Field::new(0);
    single.set_cells(&vec![1.0; CELLS], &v);
    let tiles = prepared(&single, &input(0.65, 0.3)).target().tiles;
    for i in 0..TILES {
        assert_eq!(tiles[i], if i == 2 { 0.75 / 256.0 } else { 0.0 }, "tile {i}");
    }
    assert_eq!(colony::tile_of(40, 5), 2);
    assert_eq!(colony::tile_of(63, 63), 15);
}

#[test]
fn resonator_ratios_follow_inharmonicity_and_activity() {
    let mut rng = Lcg(11);
    for inharm in [0.0, 0.35, 1.0] {
        let a: [f64; TILES] = std::array::from_fn(|_| rng.unit());
        let got = colony::ratios(&colony::stretch(inharm), inharm, &a);
        assert_eq!(got[0], 1.0, "the first resonator is the note");
        for i in 1..TILES {
            let n = (i + 1) as f64;
            let want = n * (1.0 + inharm * n * n / 256.0).sqrt() * (1.0 + 0.2 * inharm * (2.0 * a[i] - 1.0));
            assert!((got[i] - want).abs() < 1e-13, "I {inharm} resonator {i}");
        }
        if inharm == 0.0 {
            assert!((0..TILES).all(|i| got[i] == (i + 1) as f64), "Inharmonicity 0 is a harmonic series, whatever the field does");
        }
    }
    // The widest ratio: 16·√2·1.2.
    let top = colony::ratios(&colony::stretch(1.0), 1.0, &[1.0; TILES])[15];
    assert!((top - 16.0 * 2f64.sqrt() * 1.2).abs() < 1e-12);
}

fn frame(ratios: [f64; TILES], rho: f64, width: f64) -> ColonyFrame {
    ColonyFrame { ratios, rho, excite: None, target: [0.0; TILES], pans: colony::column_pans(width) }
}

#[test]
fn a_free_resonator_rotates_at_its_frequency_and_decays_at_its_rate() {
    let fs = 48_000.0;
    let seconds = 0.7;
    let rho = colony::decay_factor(seconds, fs);
    assert!((rho - (-1.0 / (seconds * fs)).exp()).abs() < 1e-16);
    let ratios = colony::ratios(&colony::stretch(0.35), 0.35, &[0.5; TILES]);
    let x = 220.0 / fs;
    let mut r = Resonators::default();
    let start: [f64; TILES] = std::array::from_fn(|i| 0.1 + 0.05 * i as f64);
    r.strike(&start);
    assert_eq!((r.re, r.im), (start, [0.0; TILES]), "a strike starts every resonator on its tile's real activity");
    let f = frame(ratios, rho, 0.0);
    let n = (seconds * fs) as usize; // one decay time
    for _ in 0..n {
        r.tick(x, &f);
    }
    for i in 0..TILES {
        let modulus = (r.re[i] * r.re[i] + r.im[i] * r.im[i]).sqrt();
        assert!((modulus / start[i] - (-1.0f64).exp()).abs() < 1e-9, "resonator {i}: after one decay time the level is 1/e");
        // Phase: n steps of 2π·x·ratio, modulo a turn.
        let turns = (n as f64 * x * ratios[i]).fract();
        let want = (start[i] * rho.powi(n as i32) * (2.0 * PI * turns).cos(), start[i] * rho.powi(n as i32) * (2.0 * PI * turns).sin());
        assert!((r.re[i] - want.0).abs() < 1e-8 && (r.im[i] - want.1).abs() < 1e-8, "resonator {i}: {:?} vs {want:?}", (r.re[i], r.im[i]));
    }
    // The decay range of the parameter: 0.04 s … 4 s, always a contraction.
    for seconds in [0.04, 4.0] {
        for fs in [32_000.0, 192_000.0] {
            let rho = colony::decay_factor(seconds, fs);
            assert!(rho < 1.0 && rho > 0.999);
        }
    }
}

#[test]
fn excitation_moves_a_resonators_modulus_towards_its_tile_by_the_stated_total() {
    assert_eq!(colony::excite_samples(48_000.0), 96);
    assert_eq!(colony::excite_samples(44_100.0), 89, "2 ms rounded up");
    assert_eq!(colony::excite_samples(192_000.0), 384);
    // E = clamp(4·excite·delta, 0, 0.2); e = 1 − (1 − E)^(1/L).
    for (excite, delta, total) in
        [(1.0, 0.01, 0.04), (0.65, 0.02, 0.052), (1.0, 0.05, 0.2), (1.0, 0.9, 0.2), (0.0, 0.5, 0.0), (0.7, 0.0, 0.0)]
    {
        let e = colony::excite_step(excite, delta, 96);
        let reached = 1.0 - (1.0 - e).powi(96);
        assert!((reached - total).abs() < 1e-12, "excite {excite} delta {delta}: total {reached} vs {total}");
        if total == 0.0 {
            assert_eq!(e, 0.0, "no change, exactly no excitation");
        }
    }
    // Through the resonator, with no rotation (x = 0) and no decay: the modulus moves by exactly
    // that total towards the tile's activity, up or down, and the phase stays where it was.
    let mut r = Resonators { re: [0.2; TILES], im: [0.1; TILES] };
    let (start, angle) = (0.05f64.sqrt(), 0.1f64.atan2(0.2));
    let target: [f64; TILES] = std::array::from_fn(|i| i as f64 / 16.0);
    let steps: [f64; TILES] = std::array::from_fn(|i| colony::excite_step(1.0, 0.003 * i as f64, 96));
    let f = ColonyFrame { ratios: [1.0; TILES], rho: 1.0, excite: Some(steps), target, pans: colony::column_pans(0.0) };
    for _ in 0..96 {
        r.tick(0.0, &f);
    }
    for i in 0..TILES {
        let total = (4.0 * 0.003 * i as f64).min(0.2);
        let modulus = start + total * (target[i] - start);
        assert!((r.re[i] - modulus * angle.cos()).abs() < 1e-12 && (r.im[i] - modulus * angle.sin()).abs() < 1e-12, "resonator {i}");
    }
    assert!(target[1] < start && target[15] > start, "tiles below and above the resonators' level were both covered");
    // No change in a tile: its resonator is left alone, bit for bit.
    assert_eq!((r.re[0], r.im[0]), (0.2, 0.1));
}

/// The point of the amendment: the excitation follows the resonator round.
/// Whatever its frequency, 2 ms of excitation move the modulus by the stated
/// total, and the phase is the free rotation's. (Pulled towards the real
/// axis instead, every mode that turns more than about once in 2 ms would
/// receive next to nothing: the test's modes turn up to 31 times.)
#[test]
fn excitation_feeds_every_partial_alike_and_never_moves_a_phase() {
    let fs = 48_000.0;
    let len = colony::excite_samples(fs);
    let mut rng = Lcg(77);
    for (seconds, hz) in [(4.0, 27.5), (0.04, 440.0), (0.7, 3520.0), (2.0, 55.0)] {
        let rho = colony::decay_factor(seconds, fs);
        let x = hz / fs;
        let ratios = colony::ratios(&colony::stretch(0.5), 0.5, &[0.4; TILES]);
        let target: [f64; TILES] = std::array::from_fn(|_| rng.unit());
        let steps: [f64; TILES] = std::array::from_fn(|_| colony::excite_step(1.0, 0.06 * rng.unit(), len));
        let mut r = Resonators { re: std::array::from_fn(|_| 0.6 * rng.unit() - 0.3), im: std::array::from_fn(|_| 0.6 * rng.unit() - 0.3) };
        // The reference keeps a modulus and an angle, and never forms the complex number.
        let mut modulus: [f64; TILES] = std::array::from_fn(|i| r.re[i].hypot(r.im[i]));
        let mut turns: [f64; TILES] = std::array::from_fn(|i| r.im[i].atan2(r.re[i]) / (2.0 * PI));
        let f = ColonyFrame { ratios, rho, excite: Some(steps), target, pans: colony::column_pans(0.0) };
        for _ in 0..len {
            r.tick(x, &f);
            for i in 0..TILES {
                modulus[i] = (1.0 - steps[i]) * rho * modulus[i] + steps[i] * target[i];
                turns[i] += x * ratios[i];
            }
        }
        let free = frame(ratios, rho, 0.0);
        for _ in 0..500 {
            r.tick(x, &free);
            for i in 0..TILES {
                modulus[i] *= rho;
                turns[i] += x * ratios[i];
            }
        }
        for i in 0..TILES {
            let angle = 2.0 * PI * turns[i].fract();
            let want = (modulus[i] * angle.cos(), modulus[i] * angle.sin());
            assert!(
                (r.re[i] - want.0).abs() < 1e-9 && (r.im[i] - want.1).abs() < 1e-9,
                "{hz} Hz, resonator {i}: {:?} vs {want:?}",
                (r.re[i], r.im[i])
            );
        }
        assert!(x * ratios[15] * len as f64 > 1.0 || hz < 100.0, "the top mode turned more than once during the excitation");
    }
    // Without decay the gain of every mode is the stated total, at any frequency.
    for hz in [20.0, 250.0, 500.0, 1000.0, 5000.0, 15_000.0] {
        let mut r = Resonators { re: [0.0; TILES], im: [-0.25; TILES] };
        let step = colony::excite_step(1.0, 0.05, len); // the cap: E = 0.2
        let f = ColonyFrame {
            ratios: [1.0; TILES],
            rho: 1.0,
            excite: Some([step; TILES]),
            target: [0.75; TILES],
            pans: colony::column_pans(0.0),
        };
        for _ in 0..len {
            r.tick(hz / fs, &f);
        }
        let modulus = r.re[5].hypot(r.im[5]);
        assert!((modulus - (0.25 + 0.2 * (0.75 - 0.25))).abs() < 1e-12, "{hz} Hz: {modulus}");
    }
}

/// A resonator with nothing in it has no phase to follow: it starts on the
/// real axis, as a strike does. One that only has an empty tile stays empty.
#[test]
fn excitation_restarts_an_empty_resonator_on_the_real_axis() {
    let len = 96;
    let step = colony::excite_step(1.0, 0.02, len); // E = 0.08
    let mut target = [0.5; TILES];
    target[9] = 0.0;
    let f = ColonyFrame { ratios: [1.0; TILES], rho: 1.0, excite: Some([step; TILES]), target, pans: colony::column_pans(0.0) };
    let mut r = Resonators::default();
    r.im[3] = -1e-31; // below the floor: not a phase
    r.im[4] = 1e-29; // above it: a phase, a quarter turn
    r.tick(0.0, &f);
    assert_eq!((r.re[0], r.im[0]), (step * 0.5, 0.0), "from exactly zero");
    assert!(r.re[3] == step * 0.5 && r.im[3].abs() < 1e-31, "from below the floor: {:?}", (r.re[3], r.im[3]));
    assert!(r.re[4] == 0.0 && (r.im[4] - step * 0.5).abs() < 1e-28, "from just above it, along its own phase: {:?}", (r.re[4], r.im[4]));
    assert_eq!((r.re[9], r.im[9]), (0.0, 0.0), "an empty tile");
    for _ in 1..len {
        r.tick(0.0, &f);
    }
    assert!((r.re[0] - 0.08 * 0.5).abs() < 1e-12 && r.im[0] == 0.0);
    assert!(r.re.iter().chain(r.im.iter()).all(|x| x.is_finite() && !x.is_subnormal()));
}

/// The modulus is rotated (kept), damped (shrunk) and pulled towards an
/// activity in [0, 1] along its own direction (a convex combination): it
/// never passes 1, whatever the field, the note and the decay do. The
/// output of one voice is then at most 16·½·½ = 4 per channel.
#[test]
fn resonators_stay_inside_the_unit_disc() {
    let mut rng = Lcg(21);
    let mut worst = 0.0f64;
    for trial in 0..12 {
        let fs = [32_000.0, 48_000.0, 192_000.0][trial % 3];
        let rho = colony::decay_factor([0.04, 0.7, 4.0][trial % 3], fs);
        let mut r = Resonators::default();
        r.strike(&std::array::from_fn(|_| if trial < 3 { 1.0 } else { rng.unit() }));
        let len = colony::excite_samples(fs);
        for tick in 0..60 {
            let inharm = rng.unit();
            // The hardest case in the first trials: every tile full and every excitation at its cap.
            let a: [f64; TILES] = std::array::from_fn(|_| if trial < 3 { 1.0 } else { rng.unit() });
            let steps: [f64; TILES] = std::array::from_fn(|_| colony::excite_step(1.0, if trial < 3 { 1.0 } else { rng.unit() }, len));
            let ratios = colony::ratios(&colony::stretch(inharm), inharm, &a);
            let x = (20.0 + 14_000.0 * rng.unit()) / fs;
            for n in 0..(fs as usize / 60) {
                let f = ColonyFrame {
                    ratios,
                    rho,
                    excite: (n < len as usize).then_some(steps),
                    target: a,
                    pans: colony::column_pans(rng.unit()),
                };
                let (l, rr) = r.tick(x, &f);
                assert!(l.abs() <= 4.0 + 1e-12 && rr.abs() <= 4.0 + 1e-12, "trial {trial} tick {tick}: output {l} {rr}");
                assert!(r.max_modulus() <= 1.0 + 1e-12, "trial {trial} tick {tick} sample {n}: {}", r.max_modulus());
            }
            worst = worst.max(r.max_modulus());
        }
    }
    assert!(worst <= 1.0 + 1e-12, "{worst}");
    assert!(worst > 0.9, "the bound was approached: {worst}");
}

#[test]
fn colony_output_is_masked_panned_and_scaled_by_a_half() {
    // All sixteen at 1, in phase, well below the mask: the left and right sums at each width.
    for width in [0.0, 0.5, 1.0] {
        let mut r = Resonators::default();
        r.strike(&[1.0; TILES]);
        let (l, rr) = r.tick(1e-4, &frame([1.0; TILES], 1.0, width));
        // Four tiles per column; columns at −¾, −¼, ¼, ¾ of the width.
        let (mut wl, mut wr) = (0.0, 0.0);
        for column in 0..4 {
            let p = ((column as f64 + 0.5) / 4.0 * 2.0 - 1.0) * width;
            wl += 4.0 * (1.0 - p) / 2.0 / 2.0;
            wr += 4.0 * (1.0 + p) / 2.0 / 2.0;
        }
        assert!((l - wl).abs() < 1e-14 && (rr - wr).abs() < 1e-14, "width {width}: {l} {rr}");
        assert!((l - 4.0).abs() < 1e-14 && (rr - 4.0).abs() < 1e-14, "the symmetric sum of sixteen full resonators is 4");
    }
    // One tile: it is heard on the side of its column, and Width 0 is exact dual mono.
    for tile in 0..TILES {
        let mut a = [0.0; TILES];
        a[tile] = 0.8;
        let mut r = Resonators::default();
        r.strike(&a);
        let (l, rr) = r.tick(1e-4, &frame([1.0; TILES], 1.0, 1.0));
        let p = ((tile % 4) as f64 + 0.5) / 4.0 * 2.0 - 1.0;
        assert!((l - 0.8 * (1.0 - p) / 4.0).abs() < 1e-15 && (rr - 0.8 * (1.0 + p) / 4.0).abs() < 1e-15, "tile {tile}");
        let mut r = Resonators::default();
        r.strike(&a);
        let (l, rr) = r.tick(1e-4, &frame([1.0; TILES], 1.0, 0.0));
        assert_eq!(l, rr);
    }
    // The mask: a mode at or above 0.48·f_s adds exactly nothing but keeps turning, bounded.
    let mut r = Resonators::default();
    r.strike(&[1.0; TILES]);
    let mut ratios = [1.0; TILES];
    ratios[3] = 20.0; // 20·0.03 = 0.6 of the sample rate
    ratios[7] = 14.0; // 0.42: inside the taper
    let x = 0.03;
    let (l, _) = r.tick(x, &frame(ratios, 0.999, 0.0));
    let want = (14.0 + nyquist_mask(0.42)) * 0.5 / 2.0;
    assert!((l - want).abs() < 1e-14, "{l} vs {want}");
    assert!(r.re[3] != 1.0 && (r.re[3] * r.re[3] + r.im[3] * r.im[3]).sqrt() <= 1.0, "the masked mode still rotates and decays");
    // An empty tile never sounds, with or without excitation towards its (zero) activity.
    let mut a = [0.5; TILES];
    a[9] = 0.0;
    let mut r = Resonators::default();
    r.strike(&a);
    let f = ColonyFrame { ratios: [1.0; TILES], rho: 0.9999, excite: Some([0.01; TILES]), target: a, pans: colony::column_pans(0.3) };
    for _ in 0..5000 {
        r.tick(0.01, &f);
    }
    assert_eq!((r.re[9], r.im[9]), (0.0, 0.0));
    // What has decayed to nothing becomes exactly nothing on a tick.
    let mut r = Resonators::default();
    r.re[0] = 1e-31;
    r.im[1] = -1e-31;
    r.re[2] = 1e-29;
    r.flush();
    assert_eq!((r.re[0], r.im[1], r.re[2]), (0.0, 0.0, 1e-29));
}

// ---------------------------------------------------------------- the ramp between readouts

#[test]
fn a_tick_ramps_from_the_previous_readout_to_the_new_one() {
    let c = mor_core::field::Chemistry::new(0.035, 0.060, 0.16, 0.5);
    let mut field = Field::new(2026);
    let inp = input(0.65, 0.3);
    let mut r = prepared(&field, &inp);
    assert!(r.settled());
    assert_eq!(r.previous().scan[0].mip(6), r.target().scan[0].mip(6), "prepared: both banks are the readout of the seed field");
    assert_eq!(r.previous().tiles, r.target().tiles);
    assert!(r.excitation().is_none());
    assert!(!r.target().scan[0].is_silent() && !r.target().spectrum[0].is_silent(), "the first note has a real waveform at once");
    let first = (r.target().scan[0].mip(6).to_vec(), r.target().spectrum[1].mip(3).to_vec(), r.target().tiles);
    for _ in 0..6 {
        field.step(&c).unwrap();
    }
    r.tick(&field, &inp, 800);
    // The old target is now where the ramp starts.
    assert_eq!(r.previous().scan[0].mip(6), &first.0[..]);
    assert_eq!(r.previous().spectrum[1].mip(3), &first.1[..]);
    assert_eq!(r.previous().tiles, first.2);
    assert!(max_abs(r.target().scan[0].mip(6), &first.0) > 1e-4, "the new target is the new field's");
    // And the new target is what a fresh measurement of this field gives.
    let fresh = prepared(&field, &inp);
    assert_eq!(r.target().scan[1].mip(2), fresh.target().scan[1].mip(2));
    assert_eq!(r.target().tiles, fresh.target().tiles);
    // The ramp: 0 on the tick's sample, linear, exactly 1 after `interval` samples.
    assert_eq!(r.ramp(), 0.0);
    assert_eq!(r.tiles_now(), first.2);
    let delta: [f64; TILES] = std::array::from_fn(|i| (fresh.target().tiles[i] - first.2[i]).abs());
    assert!(delta.iter().any(|d| *d > 0.0));
    for i in 0..TILES {
        assert!((r.measured().tile_delta[i] - delta[i]).abs() < 1e-16);
    }
    for n in 0..800u32 {
        assert!((r.ramp() - n as f64 / 800.0).abs() < 1e-15);
        // Excitation runs for the first 2 ms only, with the stated per-sample factors.
        match r.excitation() {
            Some(e) => {
                assert!(n < 96);
                for i in 0..TILES {
                    assert!((e[i] - colony::excite_step(0.65, delta[i], 96)).abs() < 1e-16);
                }
            }
            None => assert!(n >= 96, "sample {n}"),
        }
        r.advance();
    }
    assert_eq!(r.ramp(), 1.0);
    assert!(r.settled());
    assert_eq!(r.tiles_now(), r.target().tiles);
    r.advance();
    assert_eq!(r.ramp(), 1.0, "the ramp does not run past its target");
    // The same field again: no tile moved, so nothing is excited.
    r.tick(&field, &inp, 800);
    assert!(r.excitation().is_none());
    assert_eq!(r.measured().tile_delta, [0.0; TILES]);
    assert_eq!(r.previous().scan[0].mip(6), r.target().scan[0].mip(6));
    assert_eq!(r.faults(), 0);
}

#[test]
fn a_readout_that_is_not_finite_is_not_played() {
    let c = mor_core::field::Chemistry::new(0.035, 0.060, 0.16, 0.5);
    let mut field = Field::new(2026);
    let inp = input(0.65, 0.3);
    let mut r = prepared(&field, &inp);
    let good = (r.target().scan[0].mip(6).to_vec(), r.target().tiles);
    for _ in 0..6 {
        field.step(&c).unwrap();
    }
    r.poison();
    r.tick(&field, &inp, 800);
    assert_eq!(r.faults(), 1);
    assert_eq!(r.target().scan[0].mip(6), &good.0[..], "the last good table is kept");
    assert_eq!(r.target().tiles, good.1);
    assert!(r.target().tiles.iter().all(|a| a.is_finite()));
    assert!(r.excitation().is_none());
    // The next tick measures normally again.
    r.tick(&field, &inp, 800);
    assert_eq!(r.faults(), 1);
    assert!(max_abs(r.target().scan[0].mip(6), &good.0) > 1e-4);
}

// ---------------------------------------------------------------- nothing the field did not put there

fn frozen_engine(values: &ParamValues, u: f64, v: f64) -> Engine {
    let values = values.with(P::Freeze, 1.0);
    let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 1024 }, &values).unwrap();
    e.field_mut().set_cells(&vec![u; CELLS], &vec![v; CELLS]);
    // Two ticks: both banks hold the readout of the uniform field.
    let mut none = Timeline::new();
    render_into(&mut e, &mut none, 2400, &[512]);
    e
}

/// A uniform field has no field-derived audio in Scan and Spectrum, exactly;
/// with Anchor 0 there is no carrier to fall back on.
#[test]
fn a_uniform_field_is_exactly_silent_without_the_anchor() {
    for (u, v) in [(1.0, 0.0), (0.4, 0.3), (0.731, 0.011)] {
        for mode in [Mode::Scan, Mode::Spectrum] {
            let values = ParamValues::default().with(P::Mode, mode.index() as f64).with(P::Anchor, 0.0).with(P::OutputDb, 6.0);
            let mut e = frozen_engine(&values, u, v);
            assert!(e.readouts().target().scan[0].is_silent() && e.readouts().target().spectrum[1].is_silent());
            let mut t = Timeline::new();
            t.note(0, 20_000, 0, 57, 1.0);
            t.note(100, 20_000, 0, 64, 1.0);
            t.note(5000, 10_000, 0, 96, 0.7);
            let (audio, log) = render_into(&mut e, &mut t, 24_000, &[256]);
            assert_eq!(e.bank().voices[0].mode, mode);
            assert!(audio.l.iter().chain(audio.r.iter()).all(|x| *x == 0.0), "{mode:?} on uniform ({u}, {v}): the field alone is silent");
            assert_eq!(log.last.voices, 3, "the notes are held; they have nothing to play");
        }
    }
    // Colony on the empty field (no product anywhere): silent too.
    let values = ParamValues::default().with(P::Mode, 2.0).with(P::Anchor, 0.0);
    let mut e = frozen_engine(&values, 1.0, 0.0);
    let mut t = Timeline::new();
    t.note(0, 20_000, 0, 57, 1.0);
    let (audio, _) = render_into(&mut e, &mut t, 24_000, &[256]);
    assert!(audio.l.iter().chain(audio.r.iter()).all(|x| *x == 0.0));
}

/// Colony on a uniform field with product in it: one strike at the note-on
/// that decays at the set rate, and no later excitation, because no tile
/// changes.
#[test]
fn colony_on_a_steady_field_is_one_strike_that_decays() {
    let decay = 0.25;
    let values = ParamValues::default()
        .with(P::Mode, 2.0)
        .with(P::Anchor, 0.0)
        .with(P::ColonyDecay, decay)
        .with(P::ColonyInharm, 0.0)
        .with(P::Attack, 2.0)
        .with(P::Sustain, 1.0)
        .with(P::Width, 0.0);
    let mut e = frozen_engine(&values, 0.5, 0.25);
    assert!(e.readouts().target().tiles.iter().all(|a| (*a - 0.5).abs() < 1e-15), "v = ¼ everywhere is activity ½");
    let mut t = Timeline::new();
    t.note(0, 60_000, 0, 45, 1.0);
    let (audio, _) = render_into(&mut e, &mut t, 60_000, &[256]);
    let level = |from: usize| (audio.l[from..from + 2400].iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / 2400.0).sqrt();
    // RMS over 50 ms windows one decay time apart falls by 1/e.
    let (a, b, c) = (level(2400), level(2400 + 12_000), level(2400 + 24_000));
    assert!(a > 1e-3, "the strike is audible: {a}");
    assert!((b / a - (-1.0f64).exp()).abs() < 0.03 && (c / b - (-1.0f64).exp()).abs() < 0.03, "decay: {a} {b} {c}");
    // Much later it is still on the same exponential: nothing re-excites a steady field.
    let late = level(57_000) / a;
    let want = (-(57_000.0 - 2400.0) / (decay * FS)).exp();
    assert!((late / want - 1.0).abs() < 0.05, "after 4.5 decay times: {late} vs {want}");
    assert_eq!(audio.l, audio.r, "Width 0");
}

/// The other half: while the field keeps changing, a held Colony note is fed
/// by it and does not die after its strike, in every register. Key 93 is
/// 1760 Hz: each of its modes turns at least three and a half times during
/// the 2 ms of an excitation.
#[test]
fn a_held_colony_note_is_fed_by_a_changing_field() {
    let decay = 0.25;
    let values = ParamValues::default()
        .with(P::Mode, 2.0)
        .with(P::Anchor, 0.0)
        .with(P::ColonyDecay, decay)
        .with(P::ColonyExcite, 1.0)
        .with(P::ColonyInharm, 0.0)
        .with(P::Evolution, 240.0)
        .with(P::Attack, 2.0)
        .with(P::Sustain, 1.0)
        .with(P::Width, 0.0);
    let mut lates = Vec::new();
    for key in [33u8, 57, 93] {
        let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 1024 }, &values).unwrap();
        let mut t = Timeline::new();
        let frames = 6 * 48_000;
        t.note(0, frames as u64, 0, key, 1.0);
        let (audio, _) = render_into(&mut e, &mut t, frames, &[256]);
        let level = |from: usize| (audio.l[from..from + 24_000].iter().map(|x| (*x as f64).powi(2)).sum::<f64>() / 24_000.0).sqrt();
        let (strike, late) = (level(0), level(frames - 24_000));
        assert!(e.readouts().measured().tile_delta.iter().any(|d| *d > 0.0), "the field is still changing at the end");
        // Left alone the strike would be 20 decay times down by then: nothing.
        let unfed = (-5.0 / decay).exp();
        println!("key {key}: first half second {strike:.5}, last half second {late:.5} (unfed: {:.1e} of the strike)", unfed);
        assert!(late > 0.05 * strike && late > 1e7 * unfed * strike, "key {key}: {late} after {strike}");
        assert!(audio.peak() < 0.99);
        lates.push(late);
    }
    // The same field feeds the three registers alike (measured: within 4 %).
    let (low, high) = (lates.iter().cloned().fold(f64::MAX, f64::min), lates.iter().cloned().fold(0.0, f64::max));
    assert!(high < 1.25 * low, "{lates:?}");
}

/// Anchor 1 is the sine alone, on any field and in any engine.
#[test]
fn anchor_one_is_the_pure_reference_tone() {
    for mode in 0..3 {
        let values = ParamValues::default()
            .with(P::Mode, mode as f64)
            .with(P::Anchor, 1.0)
            .with(P::Attack, 2.0)
            .with(P::Sustain, 1.0)
            .with(P::Velocity, 0.0)
            .with(P::OutputDb, 0.0);
        let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 1024 }, &values).unwrap();
        let mut t = Timeline::new();
        t.note(0, 30_000, 0, 69, 0.3);
        let (audio, _) = render_into(&mut e, &mut t, 30_000, &[256]);
        // After the 2 ms attack: ¼·sin(2π·440·n/f_s), the phase counted from the note-on.
        let mut worst = 0.0f64;
        for n in 200..30_000 {
            let want = 0.25 * (2.0 * PI * 440.0 * n as f64 / FS).sin();
            worst = worst.max((audio.l[n] as f64 - want).abs()).max((audio.r[n] as f64 - want).abs());
        }
        assert!(worst < 2e-6, "mode {mode}: {worst:e}");
    }
}

/// The fixed spectral phases are SplitMix64 outputs of the seed in their own
/// domain ("MORPHASE"), against the sequential reference generator.
#[test]
fn shell_phases_are_the_documented_hash() {
    for seed in [0u16, 7, 2026, 65_535] {
        let mut reference = common::SplitMix(seed as u64 ^ 0x4D4F_5250_4841_5345);
        // Output n of the generator is shell n's phase: output 0 is not used by any shell.
        let _ = reference.unit();
        for n in 1..=SHELLS {
            assert_eq!(shell_phase(seed, n), reference.unit(), "seed {seed} shell {n}");
        }
    }
    // The values for the default seed, as the dependency-free Python reference computes them.
    assert_eq!(shell_phase(2026, 1), 0.3027455891148163);
    assert_eq!(shell_phase(2026, 2), 0.7901998046470803);
    assert_eq!(shell_phase(2026, 45), 0.14817349048812856);
}

/// "Flat" is a threshold, not only exact equality: a field whose contrast is
/// rounding-sized gives exactly silent Scan and Spectrum tables, and one
/// just above the threshold does not.
#[test]
fn a_nearly_flat_field_is_exactly_silent_and_a_faint_one_is_not() {
    let pattern = |x: usize, y: usize| (2.0 * PI * 3.0 * x as f64 / 64.0).sin() * (2.0 * PI * 2.0 * y as f64 / 64.0).cos();
    let run = |amplitude: f64| {
        let field = field_with_q(|x, y| amplitude * pattern(x, y));
        prepared(&field, &ReadoutInput { blend: 0.0, width: 0.4, ..ReadoutInput::default() })
    };
    let below = run(1.0e-11);
    for c in 0..2 {
        assert!(below.target().scan[c].is_silent() && below.target().spectrum[c].is_silent(), "channel {c}");
    }
    assert_eq!(below.measured().amplitudes, [[0.0; SHELLS + 1]; 2]);
    let above = run(1.0e-7);
    for c in 0..2 {
        assert!(!above.target().scan[c].is_silent() && !above.target().spectrum[c].is_silent(), "channel {c}");
    }
    // And it is still not boosted: seven orders of magnitude below a full-contrast field.
    let peak = above.target().scan[0].mip(MIPS - 1).iter().fold(0.0f64, |m, x| m.max(x.abs()));
    assert!(peak < 1.0e-6 && peak > 1.0e-9, "{peak:e}");
}

/// A Colony note is struck on the tile activities of the most recent
/// completed readout: the field as it is when the key goes down, not as it
/// was when the engine was prepared.
#[test]
fn a_colony_strike_reads_the_latest_readout() {
    use mor_core::midi::{EventKind, Origin};
    let values = ParamValues::default().with(P::Mode, 2.0).with(P::Evolution, 480.0);
    let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 1024 }, &values).unwrap();
    let prepared_tiles = e.readouts().target().tiles;
    let mut none = Timeline::new();
    render_into(&mut e, &mut none, 48_000, &[512]);
    let now = e.readouts().target().tiles;
    assert!((0..TILES).any(|i| (now[i] - prepared_tiles[i]).abs() > 0.01), "the field has moved on");
    e.handle(&EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 57, note_id: -1, velocity: 1.0 });
    let voice = &e.bank().voices[0];
    assert_eq!(voice.mode, Mode::Colony);
    assert_eq!(voice.resonators().re, now);
    assert_eq!(voice.resonators().im, [0.0; TILES]);
    // A Scan voice holds no resonator state.
    e.set_param(P::Mode, 0.0);
    e.handle(&EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: 1.0 });
    assert_eq!(e.bank().voices[1].mode, Mode::Scan);
    assert_eq!(e.bank().voices[1].resonators().re, [0.0; TILES]);
}
