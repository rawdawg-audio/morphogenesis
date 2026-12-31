//! Motion (ADR 0006): the drifting chemistry, the moving scan path, the
//! second probe, the directional spectrum and the disturbances of held
//! notes, each against a reference written here from the ADR's formulas
//! with the library's own sine, the published SplitMix64 and a direct 2-D
//! DFT (`common`), and the invariants the ADR lists: defaults are the old
//! instrument, nothing depends on the block partition, a flat field stays
//! silent, the pitch is untouched.

mod common;
#[path = "support/mod.rs"]
mod support;

use mor_core::analysis::{self, render, Stereo, Timeline};
use mor_core::field::{Chemistry, Field, CELLS, N};
use mor_core::motion::{self, RATIOS};
use mor_core::params::{Mode, ParamId as P, ParamValues, ScanPath};
use mor_core::readout::scan::{PathMotion, ScanGeometry, WARP};
use mor_core::readout::spectrum::{LOBE_GAIN, SHELLS};
use mor_core::readout::telemetry::{at, FieldFrame};
use mor_core::readout::wavetable::TABLE;
use mor_core::readout::{ReadoutInput, Readouts};
use std::f64::consts::TAU;
use support::{engine, field_bits, midi_off, midi_on, param, play, run};

const FS: f64 = 48_000.0;
const TICK: usize = 800;
/// ASCII "MOTIONMO".
const MOTION_DOMAIN: u64 = 0x4D4F_5449_4F4E_4D4F;

fn frac(x: f64) -> f64 {
    x - x.floor()
}

/// The starting phases of `seed`, from the published generator.
fn start_phases(seed: u16) -> [f64; 11] {
    let mut g = common::SplitMix(seed as u64 ^ MOTION_DOMAIN);
    std::array::from_fn(|j| {
        let u = g.unit();
        if j == 7 || j == 8 {
            0.0
        } else {
            u
        }
    })
}

/// A field with a developed pattern.
fn developed() -> Field {
    let mut f = Field::new(2026);
    let c = Chemistry::new(0.035, 0.060, 0.16, 0.5);
    for _ in 0..1500 {
        f.step(&c).unwrap();
    }
    f
}

fn q_of_field(f: &Field, blend: f64) -> Vec<f64> {
    (0..CELLS).map(|i| common::q_of(f.u()[i], f.v()[i], blend)).collect()
}

fn frame_of(e: &mor_core::engine::Engine) -> FieldFrame {
    let mut frame = FieldFrame::new();
    e.capture_frame(&mut frame);
    frame
}

// ------------------------------------------------------------------ the clock

#[test]
fn the_clock_starts_from_the_seed_and_counts_field_ticks() {
    assert_eq!(
        RATIOS,
        [
            1.0,
            0.6180339887498949,
            0.3819660112501051,
            0.7548776662466927,
            0.5698402909980532,
            0.4301597090019468,
            0.2360679774997897,
            0.5,
            1.324717957244746,
            0.8774388331233464,
            0.6823278038280193
        ]
    );
    // Pairwise different: no two destinations move together.
    for a in 0..11 {
        for b in 0..a {
            assert!((RATIOS[a] - RATIOS[b]).abs() > 0.03, "{a} {b}");
        }
    }
    let (rate, path_spin, spectral_spin) = (0.37, -0.5, 1.0);
    let v = ParamValues::default()
        .with(P::Seed, 77.0)
        .with(P::MotionRate, rate)
        .with(P::ScanSpin, path_spin)
        .with(P::SpectrumSpin, spectral_spin);
    let mut e = engine(FS, &v);
    let start = start_phases(77);
    for j in 0..11 {
        assert_eq!(e.motion().phase(j), start[j], "phase {j} at the start");
    }
    assert!(
        start_phases(78) != start && start.iter().enumerate().all(|(j, p)| (0.0..1.0).contains(p) && (*p == 0.0) == (j == 7 || j == 8))
    );
    // 250 ticks, in blocks that do not line up with them.
    for _ in 0..250 {
        run(&mut e, 317);
        run(&mut e, TICK - 317);
    }
    assert_eq!(e.ticks(), 250);
    for j in 0..11 {
        let gain = match j {
            7 => path_spin,
            8 => spectral_spin,
            _ => 1.0,
        };
        let want = frac(start[j] + 250.0 * rate * RATIOS[j] * gain / 60.0);
        let d = (e.motion().phase(j) - want).abs();
        assert!(d.min(1.0 - d) < 1e-12, "phase {j}: {} for {want}", e.motion().phase(j));
        assert!((e.motion().sine(j) - (TAU * e.motion().phase(j)).sin()).abs() < 1e-14);
    }
    // A Seed change, a state load and a reset start the clock over with the field.
    let before = *e.motion();
    play(&mut e, &[(0, param(P::Seed, 78.0))], TICK);
    let after_reseed = start_phases(78);
    for j in 0..7 {
        let want = frac(after_reseed[j] + rate * RATIOS[j] / 60.0);
        assert!((e.motion().phase(j) - want).abs() < 1e-12, "phase {j} one tick after the reseed");
    }
    assert!(*e.motion() != before);
    e.restore(&v);
    run(&mut e, TICK);
    assert!((e.motion().phase(0) - frac(start[0] + rate / 60.0)).abs() < 1e-12, "a load restarts the clock, same seed or not");
    run(&mut e, 5 * TICK);
    e.reset();
    assert_eq!(e.motion().phase(0), start[0]);
    // A host pause is no time at all: nothing is caught up.
    let paused = *e.motion();
    let mut silent = mor_core::midi::EventBuffer::new();
    silent.clear();
    e.process(&silent, &mut [], &mut []);
    assert_eq!(*e.motion(), paused);
}

// ------------------------------------------------------------------ defaults

/// With every depth at 0 the rates and angles do nothing: the same bits as
/// the default patch, in the audio and in the field.
#[test]
fn defaults_are_the_instrument_before_motion() {
    for mode in Mode::ALL {
        let base = support::patch(mode).with(P::Anchor, 0.0);
        let idle_motion = base.with(P::MotionRate, 2.0).with(P::ScanSpin, 1.0).with(P::SpectrumSpin, -1.0).with(P::SpectrumAngle, 77.0);
        let mut t = Timeline::new();
        t.note(100, 30_000, 0, 57, 0.9).note(9_000, 20_000, 1, 64, 0.6);
        let (a, la) = render(&base, FS, &mut t.clone(), 40_000, &[512]);
        let (b, lb) = render(&idle_motion, FS, &mut t, 40_000, &[512]);
        assert!(a.peak() > 0.001 && a.bit_equal(&b), "{mode:?}: a motion rate without a depth changed the sound");
        assert_eq!(la.last.model_time, lb.last.model_time);
    }
    // The defaults themselves: every depth is 0 and the documented rate is in place.
    let d = ParamValues::default();
    for id in [P::DriftFeed, P::DriftKill, P::DriftDiffusion, P::ScanOrbit, P::ScanSpin, P::ScanBreathe, P::ScanMorph, P::ProbeCross] {
        assert_eq!(d.get(id), 0.0, "{id:?}");
    }
    for id in [P::SpectrumFocus, P::SpectrumAngle, P::SpectrumSpin, P::DisturbRate] {
        assert_eq!(d.get(id), 0.0, "{id:?}");
    }
    assert_eq!(d.get(P::MotionRate), 0.05);
}

// ----------------------------------------------------------------- chemistry

#[test]
fn the_drifts_swing_the_chemistry_the_solver_uses_and_stay_in_range() {
    let v = ParamValues::default()
        .with(P::Feed, 0.075)
        .with(P::Kill, 0.047)
        .with(P::DiffusionU, 0.20)
        .with(P::MotionRate, 2.0)
        .with(P::DriftFeed, 1.0)
        .with(P::DriftKill, 0.6)
        .with(P::DriftDiffusion, 1.0);
    let mut e = engine(FS, &v);
    let (mut clamped_high, mut clamped_low, mut moved) = (0, 0, 0);
    let mut last = f32::NAN;
    for _ in 0..240 {
        run(&mut e, TICK);
        let frame = frame_of(&e);
        let m = e.motion();
        let feed = (0.075 + 0.012 * (TAU * m.phase(motion::FEED)).sin()).clamp(0.01, 0.08);
        let kill = (0.047 + 0.005 * 0.6 * (TAU * m.phase(motion::KILL)).sin()).clamp(0.045, 0.075);
        let du = (0.20 + 0.08 * (TAU * m.phase(motion::DIFFUSION)).sin()).clamp(0.08, 0.24);
        let word = |i: usize| f32::from_bits(frame.word(i));
        assert!((word(at::FEED) as f64 - feed).abs() < 1e-7, "Feed {} for {feed}", word(at::FEED));
        assert!((word(at::KILL) as f64 - kill).abs() < 1e-7, "Kill {} for {kill}", word(at::KILL));
        assert!((word(at::DU) as f64 - du).abs() < 1e-7 && (word(at::DV) as f64 - 0.5 * du).abs() < 1e-7, "Du {}", word(at::DU));
        clamped_high += (feed == 0.08) as u32 + (du == 0.24) as u32;
        clamped_low += (kill == 0.045) as u32;
        moved += (word(at::FEED) != last) as u32;
        last = word(at::FEED);
        assert!(e.field().fault().is_none());
    }
    assert!(clamped_high > 20 && clamped_low > 5 && moved > 150, "{clamped_high} {clamped_low} {moved}: the swing reached the range ends");
    // The drifted chemistry is what the field was stepped with: the same run without drift differs.
    let mut still = engine(FS, &v.with(P::DriftFeed, 0.0).with(P::DriftKill, 0.0).with(P::DriftDiffusion, 0.0));
    run(&mut still, 240 * TICK);
    assert!(field_bits(&still) != field_bits(&e));
}

// ------------------------------------------------------------------ the path

/// The unit offset of a path at `t` turns, from the ADR's formulas.
fn shape(path: ScanPath, t: f64) -> (f64, f64) {
    let a = TAU * t;
    match path {
        ScanPath::Circle => (a.cos(), a.sin()),
        ScanPath::FigureEight => (a.sin(), (2.0 * a).sin()),
        ScanPath::Trefoil => ((2.0 * a).cos(), (3.0 * a).sin()),
    }
}

fn next(path: ScanPath) -> ScanPath {
    match path {
        ScanPath::Circle => ScanPath::FigureEight,
        ScanPath::FigureEight => ScanPath::Trefoil,
        ScanPath::Trefoil => ScanPath::Circle,
    }
}

/// The moved path's offset at `t`: each shape turned (a circle is not), then blended.
fn moved(path: ScanPath, m: &PathMotion, t: f64) -> (f64, f64) {
    let turn = |p: ScanPath, (x, y): (f64, f64)| {
        if p == ScanPath::Circle {
            (x, y)
        } else {
            let (s, c) = (TAU * m.angle).sin_cos();
            (x * c - y * s, x * s + y * c)
        }
    };
    let (a, b) = (turn(path, shape(path, t)), turn(next(path), shape(next(path), t)));
    (a.0 + m.morph * (b.0 - a.0), a.1 + m.morph * (b.1 - a.1))
}

/// The centred samples the moved path must read, by the reference's own bilinear.
fn reference_samples(q: &[f64], g: &ScanGeometry, m: &PathMotion, shift: f64) -> Vec<f64> {
    let read = |cx: f64, cy: f64, t: f64| {
        let p = moved(g.path, m, t);
        common::bilinear(q, N, cx + shift + g.radius * p.0, cy + g.radius * p.1)
    };
    let mut out: Vec<f64> = if m.cross > 0.0 {
        let b: Vec<f64> = (0..TABLE).map(|i| read(m.probe_x, m.probe_y, i as f64 / TABLE as f64)).collect();
        let mean = b.iter().sum::<f64>() / TABLE as f64;
        (0..TABLE).map(|i| read(g.x, g.y, i as f64 / TABLE as f64 + WARP * m.cross * (b[i] - mean))).collect()
    } else {
        (0..TABLE).map(|i| read(g.x, g.y, i as f64 / TABLE as f64)).collect()
    };
    let mean = out.iter().sum::<f64>() / TABLE as f64;
    out.iter_mut().for_each(|s| *s -= mean);
    out
}

#[test]
fn a_bent_turned_and_cross_read_path_is_read_where_the_law_says() {
    let field = developed();
    let blend = 0.65;
    let q = q_of_field(&field, blend);
    let mut largest: f64 = 0.0;
    let mut cases = 0;
    for path in ScanPath::ALL {
        for (morph, angle, cross) in
            [(0.0, 0.0, 0.0), (0.4, 0.0, 0.0), (0.0, 0.13, 0.0), (1.0, 0.61, 0.0), (0.0, 0.0, 0.7), (0.35, 0.27, 1.0)]
        {
            let geometry = ScanGeometry { path, x: 0.93, y: 0.07, radius: 0.31 };
            let motion = PathMotion { morph, angle, cross, probe_x: 1.43, probe_y: 0.57 };
            let input = ReadoutInput { blend, width: 0.5, geometry, motion, ..ReadoutInput::default() };
            let mut r = Readouts::new(FS);
            r.prepare(&field, &input);
            for (c, shift) in [(0, -0.05), (1, 0.05)] {
                let want = reference_samples(&q, &geometry, &motion, shift);
                let got = &r.measured().scan_samples[c];
                let worst = want.iter().zip(got.iter()).map(|(a, b)| (a - b).abs()).fold(0.0, f64::max);
                assert!(worst < 1e-11, "{path:?} morph {morph} angle {angle} cross {cross} channel {c}: {worst}");
                largest = largest.max(worst);
                assert!(want.iter().map(|s| s.abs()).fold(0.0, f64::max) > 0.05, "the reference read a pattern");
            }
            cases += 1;
        }
    }
    println!("{cases} moved paths against the reference: largest difference {largest:.2e}");
    // Each control does something: the still path and the moved ones read different samples.
    let read = |motion: PathMotion, path: ScanPath| {
        let input = ReadoutInput {
            blend,
            width: 0.0,
            geometry: ScanGeometry { path, x: 0.5, y: 0.5, radius: 0.3 },
            motion,
            ..ReadoutInput::default()
        };
        let mut r = Readouts::new(FS);
        r.prepare(&field, &input);
        r.measured().scan_samples[0].to_vec()
    };
    let still = read(PathMotion::default(), ScanPath::FigureEight);
    let differs = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max) > 0.01;
    assert!(differs(&still, &read(PathMotion { morph: 0.5, ..PathMotion::default() }, ScanPath::FigureEight)));
    assert!(differs(&still, &read(PathMotion { angle: 0.1, ..PathMotion::default() }, ScanPath::FigureEight)));
    assert!(differs(&still, &read(PathMotion { cross: 0.5, probe_x: 1.0, probe_y: 1.0, ..PathMotion::default() }, ScanPath::FigureEight)));
    // A circle is the same path whichever way it is turned: the same bits.
    let circle = read(PathMotion::default(), ScanPath::Circle);
    assert_eq!(circle, read(PathMotion { angle: 0.37, ..PathMotion::default() }, ScanPath::Circle));
}

/// What the engine hands the readout on a tick: the ADR's laws for the
/// centre, the radius, the morph, the angle and the second probe.
#[test]
fn the_engine_moves_the_path_by_the_clock() {
    let v = ParamValues::default()
        .with(P::ScanPath, 1.0)
        .with(P::ScanX, 0.3)
        .with(P::ScanY, 0.8)
        .with(P::ScanRadius, 0.4)
        .with(P::MotionRate, 1.3)
        .with(P::ScanOrbit, 0.8)
        .with(P::ScanBreathe, 1.0)
        .with(P::ScanMorph, 0.6)
        .with(P::ScanSpin, 0.75)
        .with(P::ProbeCross, 0.5);
    let mut e = engine(FS, &v);
    let (mut smallest, mut largest) = (f64::MAX, 0.0f64);
    for _ in 0..300 {
        run(&mut e, TICK);
        let m = *e.motion();
        let s = |j: usize| (TAU * m.phase(j)).sin();
        let frame = frame_of(&e);
        let word = |i: usize| f32::from_bits(frame.word(i)) as f64;
        let radius = (0.4 * (1.0 + 0.5 * s(motion::BREATHE))).clamp(0.04, 0.45);
        assert!((word(at::SCAN_X) - (0.3 + 0.25 * 0.8 * s(motion::ORBIT_X))).abs() < 1e-6);
        assert!((word(at::SCAN_Y) - (0.8 + 0.25 * 0.8 * s(motion::ORBIT_Y))).abs() < 1e-6);
        assert!((word(at::SCAN_RADIUS) - radius).abs() < 1e-6);
        let morph = 0.6 * (0.5 - 0.5 * (TAU * m.phase(motion::MORPH)).cos());
        assert!((word(at::PATH_MORPH) - morph).abs() < 1e-6 && (word(at::PATH_ANGLE) - m.phase(motion::PATH_ANGLE)).abs() < 1e-6);
        assert!((word(at::PROBE_X) - (0.3 + 0.5 + 0.25 * 0.8 * s(motion::PROBE_X))).abs() < 1e-6);
        assert!((word(at::PROBE_Y) - (0.8 + 0.5 + 0.25 * 0.8 * s(motion::PROBE_Y))).abs() < 1e-6);
        assert!((word(at::PROBE_CROSS) - 0.5).abs() < 1e-6);
        smallest = smallest.min(radius);
        largest = largest.max(radius);
    }
    assert!(smallest < 0.25 && largest == 0.45, "the radius breathed from {smallest} to {largest} (the ceiling)");
    // 300 ticks at 1.3 Hz: the angle turned by 0.75 · 1.3 · ½ · 5 turns.
    let turned = frac(0.75 * 1.3 * 0.5 * 5.0);
    assert!((e.motion().phase(motion::PATH_ANGLE) - turned).abs() < 1e-9);
}

// -------------------------------------------------------------- the spectrum

#[test]
fn the_directional_reading_is_the_weighted_transform_and_an_average_over_all_angles_is_the_radial_one() {
    // 2⁶⁴/C(64, 32): one over the mean of cos⁶⁴.
    let mean: f64 = (1..=32).map(|i| (2.0 * i as f64 - 1.0) / (2.0 * i as f64)).product();
    assert!((LOBE_GAIN * mean - 1.0).abs() < 1e-14, "{LOBE_GAIN} {mean}");
    let field = developed();
    let q = q_of_field(&field, 0.0);
    let mean_q = q.iter().sum::<f64>() / CELLS as f64;
    let centred: Vec<f64> = q.iter().map(|x| x - mean_q).collect();
    let c = common::dft2(&centred, N);
    let lobe = |axis_turns: f64| -> Vec<f64> {
        let mut out = vec![0.0; SHELLS + 1];
        for ky in 0..N {
            for kx in 0..N {
                let (fx, fy) = (common::signed_k(kx, N), common::signed_k(ky, N));
                let k = (fx * fx + fy * fy).sqrt();
                if k == 0.0 {
                    continue;
                }
                let cos = (fx * (TAU * axis_turns).cos() + fy * (TAU * axis_turns).sin()) / k;
                let (re, im) = c[ky * N + kx];
                out[k.round() as usize] += (re * re + im * im) * LOBE_GAIN * cos.powi(64);
            }
        }
        out
    };
    let mut r = Readouts::new(FS);
    let mut largest: f64 = 0.0;
    for (axis, width) in [(0.0, 0.0), (0.25, 0.0), (0.4, 0.6), (0.9, 1.0)] {
        let input = ReadoutInput { blend: 0.0, width, tilt: 0.0, focus: 1.0, axis, ..ReadoutInput::default() };
        r.prepare(&field, &input);
        for (ch, side) in [(0, -0.25 * width), (1, 0.25 * width)] {
            let want = lobe(0.5 * (axis + side));
            let total: f64 = want.iter().sum();
            for n in 1..=SHELLS {
                let d = (r.measured().lobes[ch][n] - want[n]).abs();
                assert!(d < 1e-12 * total.max(1e-12) + 1e-15, "axis {axis} width {width} channel {ch} shell {n}: {d}");
                largest = largest.max(d / total);
            }
            // At full focus the harmonic amplitudes are the lobe's: √P, scaled by 1/max(1, ΣA).
            let sum: f64 = want.iter().map(|p| p.sqrt()).sum();
            let scale = if sum > 1.0 { 1.0 / sum } else { 1.0 };
            for n in 1..=SHELLS {
                assert!((r.measured().amplitudes[ch][n] - want[n].sqrt() * scale).abs() < 1e-12, "amplitude {n}");
            }
        }
    }
    println!("lobes against the direct weighted transform: largest relative difference {largest:.2e}");
    // The pattern is not isotropic: two directions give different spectra …
    let (a, b) = (lobe(0.0), lobe(0.125));
    let apart = a.iter().zip(&b).map(|(x, y)| (x.sqrt() - y.sqrt()).powi(2)).sum::<f64>().sqrt() / a.iter().sum::<f64>().sqrt();
    assert!(apart > 0.2, "0° and 45° are {apart} apart");
    // … and the average over all directions is the radial power: nothing is gained or lost by focusing.
    let mut average = vec![0.0; SHELLS + 1];
    for i in 0..128 {
        for (slot, p) in average.iter_mut().zip(lobe(0.5 * i as f64 / 128.0)) {
            *slot += p / 128.0;
        }
    }
    r.prepare(&field, &ReadoutInput { blend: 0.0, width: 0.0, tilt: 0.0, ..ReadoutInput::default() });
    for n in 1..=SHELLS {
        let total = r.measured().shells.total[n];
        assert!((average[n] - total).abs() < 1e-12 * total.max(1e-9), "shell {n}: {} for {total}", average[n]);
    }
    // Focus blends the two: halfway is the mean of the powers.
    let half = ReadoutInput { blend: 0.0, width: 0.0, tilt: 0.0, focus: 0.5, axis: 0.25, ..ReadoutInput::default() };
    r.prepare(&field, &half);
    let want: Vec<f64> = lobe(0.125).iter().enumerate().map(|(n, l)| 0.5 * l + 0.5 * r.measured().shells.total[n]).collect();
    let sum: f64 = want.iter().map(|p| p.sqrt()).sum();
    for n in 1..=SHELLS {
        assert!((r.measured().amplitudes[0][n] - want[n].sqrt() / sum.max(1.0)).abs() < 1e-12, "half focus, shell {n}");
    }
}

#[test]
fn the_engine_turns_the_spectral_angle_and_ignores_it_without_focus() {
    let v = support::patch(Mode::Spectrum)
        .with(P::SpectrumAngle, 45.0)
        .with(P::SpectrumSpin, -1.0)
        .with(P::MotionRate, 0.5)
        .with(P::Anchor, 0.0);
    let mut e = engine(FS, &v.with(P::SpectrumFocus, 1.0));
    run(&mut e, 120 * TICK);
    let frame = frame_of(&e);
    // Two seconds at 0.5 Hz backwards: 0.25 − 1.3247… half turns, wrapped.
    let want = 0.25 + frac(-RATIOS[8]);
    assert!(
        (f32::from_bits(frame.word(at::SPECTRAL_AXIS)) as f64 - want).abs() < 1e-6,
        "{}",
        f32::from_bits(frame.word(at::SPECTRAL_AXIS))
    );
    assert_eq!(f32::from_bits(frame.word(at::SPECTRAL_FOCUS)), 1.0);
    // Without focus the angle and its spin change nothing.
    let mut t = Timeline::new();
    t.note(0, 40_000, 0, 57, 0.8);
    let (a, _) = render(&v, FS, &mut t.clone(), 48_000, &[512]);
    let (b, _) = render(&v.with(P::SpectrumAngle, 0.0).with(P::SpectrumSpin, 0.0), FS, &mut t.clone(), 48_000, &[512]);
    let (c, _) = render(&v.with(P::SpectrumFocus, 1.0), FS, &mut t, 48_000, &[512]);
    assert!(a.peak() > 0.001 && a.bit_equal(&b) && !a.bit_equal(&c));
}

// -------------------------------------------------------------- disturbances

#[test]
fn a_held_note_disturbs_the_field_again_on_a_spiral_around_its_key() {
    let rate = 7.5;
    let v = support::quick().with(P::DisturbRate, rate).with(P::Injection, 0.6).with(P::InjectRadius, 3.0).with(P::Evolution, 0.0);
    let mut e = engine(FS, &v);
    let key = 64u8;
    play(&mut e, &[(0, midi_on(2, key))], 1);
    let (cx, cy) = common::key_position(key, N);
    let mut pulses = 0u32;
    let mut counter = 0.0;
    let mut seen = Vec::new();
    for tick in 1..=200u32 {
        run(&mut e, TICK);
        // The reference counter: Disturbance Rate / 60 a tick, one pulse when it reaches 1.
        counter += rate / 60.0;
        if counter >= 1.0 {
            counter -= 1.0;
            pulses += 1;
            let j = pulses as f64;
            let (x, y) =
                (cx + 3.0 * j.sqrt() * (TAU * j * 0.3819660112501051).cos(), cy + 3.0 * j.sqrt() * (TAU * j * 0.3819660112501051).sin());
            let (x, y) = (x.rem_euclid(N as f64), y.rem_euclid(N as f64));
            let frame = frame_of(&e);
            let newest = (0..8).map(|i| frame.mark(i)).max_by_key(|m| m.4).unwrap();
            assert!((newest.0 as f64 - x).abs() < 1e-4 && (newest.1 as f64 - y).abs() < 1e-4, "pulse {pulses}: {newest:?} for ({x}, {y})");
            assert_eq!((newest.2, newest.4), (3.0, tick), "its radius, and the tick it was added and applied on");
            assert!((newest.3 as f64 - 0.6).abs() < 1e-6, "Injection × the note's velocity (1): {}", newest.3);
            seen.push((x, y));
        }
        assert_eq!(e.take_meter().injections, 1 + pulses, "tick {tick}");
    }
    assert_eq!(pulses, 25, "7.5 a second for 200 ticks");
    // The pulses land in different places: no two closer than a cell and a half.
    for a in 0..seen.len() {
        for b in 0..a {
            let d = common::ring_distance(seen[a].0, seen[b].0, N as f64).hypot(common::ring_distance(seen[a].1, seen[b].1, N as f64));
            assert!(d > 1.5, "pulses {a} and {b} are {d} apart");
        }
    }
    // Mass is conserved by every one of them (Evolution Rate 0: nothing else touched the field).
    let mass: f64 = e.field().u().iter().chain(e.field().v().iter()).sum();
    assert!((mass - CELLS as f64).abs() < 1e-9, "{mass}");
    // Released: no more pulses. Frozen: none either, and nothing is caught up afterwards.
    // (A five-second release: the voice is still sounding for all of this second.)
    play(&mut e, &[(0, param(P::Release, 5000.0)), (0, midi_off(2, key))], 60 * TICK);
    assert_eq!((e.take_meter().injections, e.active_voices()), (26, 1), "a note in its release does not disturb the field");
    play(&mut e, &[(0, param(P::Freeze, 1.0)), (1, midi_on(0, 40))], 120 * TICK);
    assert_eq!(e.take_meter().injections, 26, "a frozen field takes neither the note-on nor its pulses");
    let before = field_bits(&e);
    play(&mut e, &[(0, param(P::Freeze, 0.0))], 4);
    assert_eq!(field_bits(&e), before);
    run(&mut e, 60 * TICK);
    assert!(e.take_meter().injections > 26 && field_bits(&e) != before, "released from Freeze, the held note disturbs again");
    // Rate 0: the note-on only.
    let mut once = engine(FS, &v.with(P::DisturbRate, 0.0));
    play(&mut once, &[(0, midi_on(0, key))], 200 * TICK);
    assert_eq!(once.take_meter().injections, 1);
}

// ---------------------------------------------------------------- invariants

/// Every motion control up, all three engines, notes, a reseed and a
/// freeze: the same bits however the host cuts the blocks.
#[test]
fn motion_does_not_depend_on_the_block_partition() {
    let v = ParamValues::default()
        .with(P::MotionRate, 1.7)
        .with(P::DriftFeed, 0.7)
        .with(P::DriftKill, 0.5)
        .with(P::DriftDiffusion, 0.9)
        .with(P::ScanPath, 2.0)
        .with(P::ScanOrbit, 0.8)
        .with(P::ScanSpin, -0.6)
        .with(P::ScanBreathe, 0.7)
        .with(P::ScanMorph, 0.9)
        .with(P::ProbeCross, 0.8)
        .with(P::SpectrumFocus, 0.9)
        .with(P::SpectrumAngle, 33.0)
        .with(P::SpectrumSpin, 1.0)
        .with(P::DisturbRate, 6.0)
        .with(P::Evolution, 300.0)
        .with(P::Anchor, 0.05);
    let mut t = Timeline::new();
    t.note(37, 40_000, 0, 45, 0.9);
    t.param(5_000, P::Mode, 1.0).note(5_001, 30_000, 1, 62, 0.7);
    t.param(9_000, P::Mode, 2.0).note(9_003, 25_000, 2, 69, 1.0);
    t.param(20_000, P::Seed, 9.0).param(26_000, P::Freeze, 1.0).param(31_000, P::Freeze, 0.0).param(33_333, P::MotionRate, 0.2);
    let frames = 48_000;
    let (reference, log) = render(&v, FS, &mut t.clone(), frames, &[frames]);
    assert!(reference.peak() > 0.01 && log.last.injections > 6, "{} injections", log.last.injections);
    for partition in [&[1usize][..], &[7], &[64], &[511], &[1024], &[3, 800, 1, 257]] {
        let (audio, other) = render(&v, FS, &mut t.clone(), frames, partition);
        assert!(audio.bit_equal(&reference), "blocks of {partition:?}");
        assert_eq!((other.last.injections, other.last.model_time), (log.last.injections, log.last.model_time));
    }
}

/// No normalization and no fallback: a flat field is exactly silent with
/// every motion control up, in every engine.
#[test]
fn a_flat_field_stays_exactly_silent_with_every_motion_control_up() {
    for mode in Mode::ALL {
        let v = support::patch(mode)
            .with(P::Anchor, 0.0)
            .with(P::Evolution, 0.0)
            .with(P::Injection, 0.0)
            .with(P::MotionRate, 2.0)
            .with(P::DriftFeed, 1.0)
            .with(P::DriftKill, 1.0)
            .with(P::DriftDiffusion, 1.0)
            .with(P::ScanPath, 1.0)
            .with(P::ScanOrbit, 1.0)
            .with(P::ScanSpin, 1.0)
            .with(P::ScanBreathe, 1.0)
            .with(P::ScanMorph, 1.0)
            .with(P::ProbeCross, 1.0)
            .with(P::SpectrumFocus, 1.0)
            .with(P::SpectrumSpin, 1.0)
            .with(P::DisturbRate, 8.0);
        let mut e = engine(FS, &v);
        let (u, flat) = (vec![1.0; CELLS], vec![0.0; CELLS]);
        e.field_mut().set_cells(&u, &flat);
        run(&mut e, 2 * TICK);
        let audio = play(&mut e, &[(0, midi_on(0, 57)), (5, midi_on(1, 64))], 48_000);
        assert!(audio.l.iter().chain(audio.r.iter()).all(|x| *x == 0.0), "{mode:?}: a flat field made a sound");
        assert!(e.active_voices() == 2 && e.motion().phase(0) != start_phases(2026)[0]);
    }
}

/// What motion does to the pitch, measured. The oscillator still reads one
/// cycle of the table per period of the key, so the sound is a harmonic
/// series on the key's frequency at every instant; but a waveform that
/// changes moves the phases of its partials, and a partial whose phase
/// moves is momentarily sharp or flat by the speed of that movement. With
/// Spectrum the phases are fixed by the seed and only amplitudes change:
/// its partials stay exactly in place.
#[test]
fn motion_keeps_the_harmonic_series_and_bends_scan_partials_only_as_fast_as_it_moves() {
    let key = 57u8;
    let f0 = common::key_hz(key as f64);
    let mut report = String::new();
    for (mode, rate, share_floor, drift_ceiling) in [
        (Mode::Scan, 0.06, 0.995, 2.0),
        (Mode::Scan, 0.5, 0.97, 12.0),
        (Mode::Spectrum, 0.06, 0.999, 0.002),
        (Mode::Spectrum, 0.5, 0.995, 0.002),
    ] {
        let v = support::patch(mode)
            .with(P::ScanPath, 2.0)
            .with(P::SpectrumFocus, 1.0)
            .with(P::Anchor, 0.0)
            .with(P::Width, 0.0)
            .with(P::Evolution, 60.0)
            .with(P::MotionRate, rate)
            .with(P::ScanOrbit, 0.6)
            .with(P::ScanSpin, 1.0)
            .with(P::ScanBreathe, 0.6)
            .with(P::ScanMorph, 0.8)
            .with(P::ProbeCross, 0.6)
            .with(P::SpectrumSpin, 1.0)
            .with(P::Attack, 2.0)
            .with(P::Sustain, 1.0);
        let mut t = Timeline::new();
        t.note(0, 960_000, 0, key, 1.0);
        let (audio, _) = render(&v, FS, &mut t, 960_000, &[512]);
        let part = Stereo { l: audio.l[48_000..].to_vec(), r: audio.r[48_000..].to_vec() };
        let mono = part.mono();
        // The power in the lines at multiples of the key's frequency, against all of it.
        let window = analysis::blackman_harris(32_768);
        let (mut on, mut all) = (0.0, 0.0);
        let mut start = 0;
        while start + 32_768 <= mono.len() {
            let s = analysis::spectrum(&mono[start..start + 32_768], &window);
            for (k, a) in s.iter().enumerate().skip(4) {
                let harmonic = k as f64 * FS / 32_768.0 / f0;
                all += a * a;
                if (harmonic - harmonic.round()).abs() * f0 < 6.0 {
                    on += a * a;
                }
            }
            start += 16_384;
        }
        let share = on / all;
        // How far the strongest low partial is from its place, in two-second stretches.
        let mut worst: f64 = 0.0;
        for chunk in mono.as_chunks::<96_000>().0 {
            let strongest =
                (1..=8).map(|h| (analysis::tone(chunk, FS, h as f64 * f0).0, h)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a });
            let measured = common::measure_hz(chunk, FS, strongest.1 as f64 * f0);
            worst = worst.max((measured - strongest.1 as f64 * f0).abs());
        }
        report += &format!(
            "{mode:?} at Motion Rate {rate} Hz: {:.2} % of the power within 6 Hz of the harmonics; strongest low partial at most {worst:.4} Hz from its place\n",
            100.0 * share
        );
        assert!(share > share_floor && worst < drift_ceiling, "{report}");
    }
    println!("{report}");
}

/// The same measurement on the factory Scan presets as they ship, on A3:
/// recorded so that the owner knows what the motion costs in pitch
/// steadiness. Their own pitch anchors are left in.
#[test]
fn the_scan_presets_keep_their_partials_in_place_except_the_one_meant_to_be_unstable() {
    let key = 57u8;
    let f0 = common::key_hz(key as f64);
    let mut report = String::new();
    let mut steadiest = f64::MAX;
    for p in mor_core::presets::FACTORY.iter().filter(|p| p.mode() == Mode::Scan) {
        let mut t = Timeline::new();
        t.note(0, 30 * 48_000, 0, key, 0.8);
        let (audio, _) = render(&p.values(), FS, &mut t, 30 * 48_000, &[512]);
        let mono = Stereo { l: audio.l[96_000..].to_vec(), r: audio.r[96_000..].to_vec() }.mono();
        let mut worst: f64 = 0.0;
        for chunk in mono.as_chunks::<96_000>().0 {
            let strongest =
                (1..=8).map(|h| (analysis::tone(chunk, FS, h as f64 * f0).0, h)).fold((0.0, 0), |a, b| if b.0 > a.0 { b } else { a });
            if strongest.0 > 1e-4 {
                worst = worst.max((common::measure_hz(chunk, FS, strongest.1 as f64 * f0) - strongest.1 as f64 * f0).abs());
            }
        }
        report +=
            &format!("{:18} strongest low partial at most {worst:.3} Hz from its place (two-second stretches of a 30 s note)\n", p.name);
        // Rupture is the unstable drone: its restless field and full-depth motion are meant to bend it.
        let ceiling = if p.name == "Rupture" { 12.0 } else { 0.5 };
        assert!(worst < ceiling, "{}: {worst} Hz\n{report}", p.name);
        steadiest = steadiest.min(worst);
    }
    println!("{report}");
    assert!(steadiest < 0.1);
}
