//! MOR-04: the instrument as sound (TDD §5.3, §6).
//!
//! Tuning of the pitch reference and of the bend, the harmonic structure of
//! the field-only engines with their measured sidebands and aliases against
//! a direct additive reference, Colony's ratios and decay, exact dual mono,
//! that the three engines are three different sounds from one field, the
//! output bound, exact silence, an audible default, and continuity across
//! ticks and reseeds.
//!
//! The figures these tests print are the measured limits recorded in
//! `docs/verification/acceptance.md`.

mod common;

use mor_core::analysis::{blackman_harris, db, features, render, render_into, spectral_distance, spectrum, tone, Stereo, Timeline};
use mor_core::engine::{Engine, PrepareSpec, CEILING};
use mor_core::midi::EventKind;
use mor_core::params::{Mode, ParamId as P, ParamValues};
use mor_core::readout::colony;
use mor_core::readout::wavetable::{MipBlend, CUTOFFS, MAX_HARMONIC, MIPS, TABLE};
use std::f64::consts::PI;

const FS: f64 = 48_000.0;

fn engine_at(values: &ParamValues, fs: f64) -> Engine {
    Engine::new(PrepareSpec { sample_rate: fs, max_block: 1024 }, values).unwrap()
}

/// A patch that plays at a fixed level: 2 ms attack, full sustain, no
/// velocity sensitivity, unity output. One voice then has gain ¼.
fn flat(mode: Mode, anchor: f64) -> ParamValues {
    ParamValues::default()
        .with(P::Mode, mode.index() as f64)
        .with(P::Anchor, anchor)
        .with(P::Attack, 2.0)
        .with(P::Sustain, 1.0)
        .with(P::Velocity, 0.0)
        .with(P::OutputDb, 0.0)
}

fn mono(a: &Stereo, from: usize, len: usize) -> Vec<f64> {
    a.l[from..from + len].iter().map(|x| *x as f64).collect()
}

fn rms(x: &[f64]) -> f64 {
    (x.iter().map(|s| s * s).sum::<f64>() / x.len() as f64).sqrt()
}

/// Anchor 1 is a sine at the key's equal-tempered frequency, at every rate.
#[test]
fn the_pitch_reference_is_in_tune() {
    let mut worst = 0.0f64;
    for fs in [44_100.0, 48_000.0, 96_000.0, 192_000.0] {
        for key in [24u8, 36, 57, 69, 84, 108] {
            let mut t = Timeline::new();
            let frames = (fs * 1.2) as usize;
            t.note(0, frames as u64, 0, key, 1.0);
            let (audio, _) = render(&flat(Mode::Scan, 1.0), fs, &mut t, frames, &[512]);
            let hz = common::key_hz(key as f64);
            let x = mono(&audio, (fs * 0.1) as usize, (fs * 1.0) as usize);
            let measured = common::measure_hz(&x, fs, hz * 1.001);
            let cents = common::cents(measured, hz);
            worst = worst.max(cents.abs());
            assert!(cents.abs() < 2.0, "{fs} Hz key {key}: {measured} vs {hz} ({cents} cents)");
            // And it is the sine alone at the stated level: ¼ of full scale.
            let (amplitude, _) = tone(&x, fs, hz);
            assert!((amplitude - 0.25).abs() < 1e-3, "{fs} Hz key {key}: amplitude {amplitude}");
            assert!((rms(&x) - 0.25 / 2f64.sqrt()).abs() < 1e-3, "nothing but the sine");
        }
    }
    println!("pitch reference: worst deviation {worst:.4} cents");
    assert!(worst < 0.05, "in fact it is exact to a few hundredths of a cent: {worst}");
}

/// The bend is ±2 semitones, smoothed, per channel.
#[test]
fn the_bend_is_two_semitones_either_way() {
    let mut worst = 0.0f64;
    for key in [36u8, 69, 96] {
        for (value, semitones) in [(1.0f32, 2.0), (-1.0, -2.0), (0.5, 1.0), (-0.25, -0.5)] {
            let mut t = Timeline::new();
            t.note(0, 96_000, 0, key, 1.0);
            t.at(4_800, EventKind::PitchBend { channel: 0, value });
            // Another channel's bend must not move this note.
            t.at(4_800, EventKind::PitchBend { channel: 3, value: -value });
            let (audio, _) = render(&flat(Mode::Spectrum, 1.0), FS, &mut t, 96_000, &[256]);
            let hz = common::key_hz(key as f64 + semitones);
            // 5 ms time constant: settled long before 0.5 s.
            let measured = common::measure_hz(&mono(&audio, 24_000, 48_000), FS, hz * 0.999);
            let cents = common::cents(measured, hz);
            worst = worst.max(cents.abs());
            assert!(cents.abs() < 3.0, "key {key} bend {value}: {measured} vs {hz} ({cents} cents)");
        }
    }
    println!("pitch bend: worst deviation {worst:.4} cents");
    // The glide is continuous: no sample jumps while the bend moves.
    let mut t = Timeline::new();
    t.note(0, 48_000, 0, 69, 1.0);
    t.at(9_600, EventKind::PitchBend { channel: 0, value: 1.0 });
    let (audio, _) = render(&flat(Mode::Scan, 1.0), FS, &mut t, 24_000, &[256]);
    let step = |n: usize| (audio.l[n] - audio.l[n - 1]).abs();
    let before = (2_000..9_600).map(step).fold(0.0f32, f32::max);
    let during = (9_600..14_000).map(step).fold(0.0f32, f32::max);
    assert!(during < before * 1.2, "the bend glides: largest step {during} vs {before}");
}

/// The share of a signal's power that sits on multiples of `f0` (±`bins`
/// bins of a Blackman–Harris spectrum), and what is not, in dB below it.
fn harmonic_fit(x: &[f64], fs: f64, f0: f64) -> (f64, f64) {
    let n = x.len();
    let s = spectrum(x, &blackman_harris(n));
    let width = 8usize;
    let (mut on, mut total) = (0.0, 0.0);
    for (k, a) in s.iter().enumerate() {
        let hz = k as f64 * fs / n as f64;
        let harmonic = (hz / f0).round();
        let near = harmonic >= 1.0 && (hz - harmonic * f0).abs() <= width as f64 * fs / n as f64;
        total += a * a;
        if near {
            on += a * a;
        }
    }
    (on / total, 10.0 * ((total - on) / on).max(1e-30).log10())
}

/// Field-only Scan and Spectrum are harmonic series on the note: with the
/// field frozen everything but interpolation images sits on multiples of
/// the fundamental; with the field evolving at the default and at the
/// highest rate, the 60 Hz table ramp adds sidebands whose level is
/// measured here.
#[test]
fn field_only_scan_and_spectrum_are_harmonic_on_the_note() {
    let n = 1 << 16;
    let mut report = String::new();
    let (mut worst, mut failed) = (f64::MIN, false);
    for mode in [Mode::Scan, Mode::Spectrum] {
        for (label, freeze, rate) in [("frozen", 1.0, 180.0), ("evolving 180", 0.0, 180.0), ("evolving 480", 0.0, 480.0)] {
            for key in [33u8, 57, 81] {
                let values = flat(mode, 0.0).with(P::Freeze, freeze).with(P::Evolution, rate).with(P::Injection, 0.0);
                let mut e = engine_at(&values, FS);
                // Let an unfrozen field develop for two seconds first.
                let mut none = Timeline::new();
                render_into(&mut e, &mut none, 96_000, &[512]);
                let mut t = Timeline::new();
                t.note(0, 200_000, 0, key, 1.0);
                let (audio, _) = render_into(&mut e, &mut t, 4_800 + n, &[512]);
                let x = mono(&audio, 4_800, n);
                let f0 = common::key_hz(key as f64);
                let (share, residual_db) = harmonic_fit(&x, FS, f0);
                report += &format!("{mode:?} {label} key {key}: rms {:.1} dBFS, off-harmonic {residual_db:.1} dB\n", db(rms(&x)));
                assert!(rms(&x) > 1e-4, "{mode:?} {label} key {key}: field-only sound is there");
                // Frozen: what is off the harmonics is interpolation images folded back (aliases).
                // Evolving: plus the sidebands of the 60 Hz table ramp. Measured limits with a margin.
                let limit = if freeze == 1.0 { -45.0 } else { -30.0 };
                worst = worst.max(residual_db - limit);
                failed |= residual_db >= limit;
                let _ = share;
            }
        }
    }
    println!("{report}");
    assert!(!failed, "off-harmonic content above the measured limits (worst by {worst:.1} dB)\n{report}");
}

/// The exact partials the oscillator is meant to play for a frozen readout:
/// the table's own coefficients, the blend weights of the note's frequency
/// and the fundamental's taper, summed directly.
struct Additive {
    coefficients: Vec<(f64, f64)>,
    weights: Vec<f64>,
}

impl Additive {
    fn new(full_table: &[f64], x: f64) -> Additive {
        let coefficients: Vec<(f64, f64)> =
            common::dft(&full_table[..TABLE]).iter().map(|c| (c.0 / TABLE as f64, c.1 / TABLE as f64)).collect();
        let b = MipBlend::for_frequency(x);
        let weights = (0..=MAX_HARMONIC)
            .map(|n| {
                let (low, high) = (f64::from(n <= CUTOFFS[b.lower]), f64::from(n <= CUTOFFS[b.upper]));
                (low + b.weight * (high - low)) * b.taper
            })
            .collect();
        Additive { coefficients, weights }
    }

    fn at(&self, phase: f64) -> f64 {
        let mut out = 0.0;
        for n in 1..=MAX_HARMONIC {
            if self.weights[n] > 0.0 {
                let a = 2.0 * PI * n as f64 * phase;
                out += self.weights[n] * 2.0 * (self.coefficients[n].0 * a.cos() - self.coefficients[n].1 * a.sin());
            }
        }
        out
    }
}

/// The table oscillator against direct additive synthesis of the same
/// band-limited partials, across the keyboard, on a frozen field. The
/// difference is what linear interpolation of a 256-point table adds
/// (images, some of which fold back as aliases) and the droop it causes.
/// Conservative masks mitigate aliasing; they do not remove it (TDD §5.3).
#[test]
fn alias_and_interpolation_error_against_direct_additive_synthesis() {
    let mut report = String::new();
    let mut worst = [f64::MIN; 2];
    for (m, mode) in [Mode::Scan, Mode::Spectrum].iter().enumerate() {
        for key in (21..=120u8).step_by(9) {
            let values = flat(*mode, 0.0).with(P::Freeze, 1.0).with(P::Width, 0.0);
            let mut e = engine_at(&values, FS);
            let table = if *mode == Mode::Scan {
                e.readouts().target().scan[0].mip(MIPS - 1).to_vec()
            } else {
                e.readouts().target().spectrum[0].mip(MIPS - 1).to_vec()
            };
            let hz = common::key_hz(key as f64);
            let reference = Additive::new(&table, hz / FS);
            let mut t = Timeline::new();
            t.note(0, 60_000, 0, key, 1.0);
            let (audio, _) = render_into(&mut e, &mut t, 30_000, &[256]);
            // After the attack the level is exactly ¼.
            let (mut error, mut signal) = (0.0, 0.0);
            let mut phase = 0.0f64;
            for n in 0..30_000 {
                let want = 0.25 * reference.at(phase);
                if n >= 200 {
                    error += (audio.l[n] as f64 - want).powi(2);
                    signal += want * want;
                }
                phase += hz / FS;
                phase -= phase.floor();
            }
            let snr = if signal > 0.0 { 10.0 * (signal / error.max(1e-30)).log10() } else { f64::INFINITY };
            let b = MipBlend::for_frequency(hz / FS);
            report += &format!(
                "{mode:?} key {key} ({hz:.1} Hz, tables {}→{} w {:.2}): signal {:.1} dBFS, error {:.1} dB below it\n",
                CUTOFFS[b.lower],
                CUTOFFS[b.upper],
                b.weight,
                10.0 * (signal / 29_800.0).max(1e-30).log10(),
                snr
            );
            if signal > 0.0 {
                worst[m] = worst[m].max(-snr);
            }
        }
    }
    println!("{report}");
    println!("worst error: Scan {:.1} dB, Spectrum {:.1} dB below the signal", -worst[0], -worst[1]);
    // The measured limits, with a margin: see acceptance.md for what they mean.
    assert!(worst[0] < -30.0, "Scan: error {:.1} dB below the signal\n{report}", -worst[0]);
    assert!(worst[1] < -45.0, "Spectrum: error {:.1} dB below the signal\n{report}", -worst[1]);
}

/// No partial is ever played at or above 0.48·f_s: at the lowest sample
/// rate, at the top of the keyboard, everything that sounds is a multiple of
/// the note below that limit. A partial above it would fold back to a
/// frequency that is not one of them.
#[test]
fn nothing_is_played_at_or_above_the_limit() {
    let fs = 32_000.0;
    let n = 32_768;
    let mut report = String::new();
    for mode in [Mode::Scan, Mode::Spectrum, Mode::Colony] {
        // Key 127 bent up two semitones: 14 080 Hz, 0.44·f_s, inside the fundamental's taper.
        // Key 120: 8 372 Hz: its second partial would be at 0.52·f_s (and fold to 15 256 Hz).
        // Key 108: 4 186 Hz: partials 1 to 3 are below the limit, the fourth is not.
        for (key, bend) in [(127u8, 1.0f32), (120, 0.0), (108, 0.0), (96, 0.0)] {
            let values = flat(mode, 0.0).with(P::Freeze, 1.0).with(P::ColonyInharm, 0.0).with(P::ColonyDecay, 4.0).with(P::OutputDb, 6.0);
            let mut t = Timeline::new();
            t.at(0, EventKind::PitchBend { channel: 0, value: bend });
            t.note(64, 60_000, 0, key, 1.0);
            let (audio, _) = render(&values, fs, &mut t, 4_000 + n, &[256]);
            let x = mono(&audio, 4_000, n);
            let s = spectrum(&x, &blackman_harris(n));
            let f0 = common::key_hz(key as f64 + 2.0 * bend as f64);
            let bin = fs / n as f64;
            let allowed = |hz: f64| {
                let partial = (hz / f0).round();
                partial >= 1.0 && partial * f0 < 0.48 * fs && (hz - partial * f0).abs() <= 10.0 * bin
            };
            let (mut inside, mut outside) = (0.0f64, 0.0f64);
            for (k, a) in s.iter().enumerate() {
                if allowed(k as f64 * bin) {
                    inside = inside.max(*a);
                } else {
                    outside = outside.max(*a);
                }
            }
            if inside < 1e-7 {
                report += &format!("{mode:?} key {key}: nothing to measure (peak {inside:e})\n");
                continue;
            }
            let level = db(outside / inside);
            report += &format!(
                "{mode:?} key {key} bend {bend}: strongest allowed partial {:.1} dBFS, strongest other component {level:.1} dB below it\n",
                db(inside)
            );
            // Table images for Scan and Spectrum; Colony's masks are exact.
            // (Colony's figure is the side-lobe floor of the analysis window, not a component.)
            let limit = if mode == Mode::Colony { -90.0 } else { -60.0 };
            assert!(
                level < limit,
                "{mode:?} key {key}: a component {level:.1} dB below the strongest partial is not a partial below 0.48·f_s\n{report}"
            );
        }
    }
    println!("{report}");
    // A fundamental at 0.48·f_s or above plays nothing at all, the anchor included.
    assert_eq!(MipBlend::for_frequency(0.48).taper, 0.0);
    assert_eq!(mor_core::trig::nyquist_mask(0.48), 0.0);
}

/// Colony rings at the note times each tile's ratio and decays at the set
/// rate, on a real (frozen) field.
#[test]
fn colony_rings_at_its_ratios() {
    let inharm = 0.6;
    let values = flat(Mode::Colony, 0.0)
        .with(P::Freeze, 1.0)
        .with(P::ColonyInharm, inharm)
        .with(P::ColonyDecay, 4.0)
        .with(P::Width, 0.0)
        .with(P::OutputDb, 6.0);
    let mut e = engine_at(&values, FS);
    // Develop the field first so that several tiles are active, then freeze it.
    e.set_param(P::Freeze, 0.0);
    let mut none = Timeline::new();
    render_into(&mut e, &mut none, 96_000, &[512]);
    e.set_param(P::Freeze, 1.0);
    render_into(&mut e, &mut none, 4_800, &[512]);
    let tiles = e.readouts().target().tiles;
    let ratios = colony::ratios(&colony::stretch(inharm), inharm, &tiles);
    let key = 45u8;
    let f0 = common::key_hz(key as f64);
    let mut t = Timeline::new();
    t.note(0, 200_000, 0, key, 1.0);
    let (audio, _) = render_into(&mut e, &mut t, 72_000, &[256]);
    let x = mono(&audio, 2_400, 65_536);
    let mut checked = 0;
    let mut report = String::new();
    for i in 0..colony::TILES {
        let hz = f0 * ratios[i];
        if tiles[i] < 0.02 || hz > 0.4 * FS {
            continue;
        }
        // Independent expected ratio.
        let n = (i + 1) as f64;
        let want = if i == 0 { f0 } else { f0 * n * (1.0 + inharm * n * n / 256.0).sqrt() * (1.0 + 0.2 * inharm * (2.0 * tiles[i] - 1.0)) };
        let measured = common::measure_hz(&x, FS, want * 1.0005);
        let cents = common::cents(measured, want);
        // Its level at the strike: activity/16 (Width 0: half of 1/8), voice gain ¼, +6 dB.
        let (amplitude, _) = tone(&x[..16_384], FS, want);
        report += &format!(
            "tile {i}: activity {:.3}, {want:.2} Hz, measured {measured:.2} Hz ({cents:+.3} cents), level {:.1} dBFS\n",
            tiles[i],
            db(amplitude)
        );
        assert!(cents.abs() < 3.0, "tile {i}: {measured} vs {want}\n{report}");
        checked += 1;
    }
    println!("{report}");
    assert!(checked >= 6, "enough active tiles to check: {checked}\n{report}");
    // Decay: 4 s. Level over two windows one second apart falls by e^(−¼).
    let (a, b) = (rms(&mono(&audio, 4_800, 9_600)), rms(&mono(&audio, 52_800, 9_600)));
    assert!((b / a - (-0.25f64).exp()).abs() < 0.05, "decay over one second: {}", b / a);
}

/// Stereo Width 0 is exact dual mono in every engine, with everything
/// moving; any other width is not mono.
#[test]
fn width_zero_is_exact_dual_mono() {
    for mode in Mode::ALL {
        let perform = |width: f64| {
            let values = ParamValues::default()
                .with(P::Mode, mode.index() as f64)
                .with(P::Width, width)
                .with(P::Evolution, 480.0)
                .with(P::Injection, 0.8);
            let mut t = Timeline::new();
            t.note(0, 30_000, 0, 57, 0.9);
            t.note(3_000, 30_000, 1, 64, 0.6);
            t.note(9_000, 20_000, 0, 81, 1.0);
            t.at(12_000, EventKind::PitchBend { channel: 0, value: 0.7 });
            t.ramp(5_000, 20_000, 500, P::ScanX, 0.1, 0.9);
            t.param(15_000, P::ScanPath, 2.0);
            t.param(20_000, P::Seed, 99.0);
            render(&values, FS, &mut t, 48_000, &[256]).0
        };
        let mono = perform(0.0);
        assert!(mono.peak() > 1e-3);
        assert_eq!(mono.l, mono.r, "{mode:?}: Width 0 is bit-identical left and right");
        let wide = perform(1.0);
        let difference: f64 = wide.l.iter().zip(wide.r.iter()).map(|(a, b)| ((a - b) as f64).powi(2)).sum::<f64>().sqrt();
        let level: f64 = wide.l.iter().map(|a| (*a as f64).powi(2)).sum::<f64>().sqrt();
        assert!(difference > 0.05 * level, "{mode:?}: Width 1 is not mono ({difference} vs {level})");
    }
}

/// One field, three readouts, three different sounds: the spectra have
/// little in common, measured independently of level.
#[test]
fn the_three_engines_are_three_different_sounds() {
    let render_mode = |mode: Mode| {
        let values = flat(mode, 0.0).with(P::OutputDb, 6.0).with(P::ColonyDecay, 2.0);
        let mut e = engine_at(&values, FS);
        let mut none = Timeline::new();
        render_into(&mut e, &mut none, 96_000, &[512]);
        let mut t = Timeline::new();
        t.note(0, 96_000, 0, 57, 1.0);
        let (audio, _) = render_into(&mut e, &mut t, 72_000, &[256]);
        Stereo { l: audio.l[2_400..].to_vec(), r: audio.r[2_400..].to_vec() }
    };
    let (scan, spec, colony) = (render_mode(Mode::Scan), render_mode(Mode::Spectrum), render_mode(Mode::Colony));
    let f = |a: &Stereo| features(a, FS, 4096);
    let (fs_, fp, fc) = (f(&scan), f(&spec), f(&colony));
    println!(
        "Scan:     rms {:.1} dBFS, A-weighted {:.1}, centroid {:.0} Hz, flatness {:.4}, level motion {:.2} dB",
        fs_.rms_db, fs_.a_weighted_db, fs_.centroid_hz, fs_.flatness, fs_.level_motion_db
    );
    println!(
        "Spectrum: rms {:.1} dBFS, A-weighted {:.1}, centroid {:.0} Hz, flatness {:.4}, level motion {:.2} dB",
        fp.rms_db, fp.a_weighted_db, fp.centroid_hz, fp.flatness, fp.level_motion_db
    );
    println!(
        "Colony:   rms {:.1} dBFS, A-weighted {:.1}, centroid {:.0} Hz, flatness {:.4}, level motion {:.2} dB",
        fc.rms_db, fc.a_weighted_db, fc.centroid_hz, fc.flatness, fc.level_motion_db
    );
    let (d1, d2, d3) =
        (spectral_distance(&scan, &spec, 4096), spectral_distance(&scan, &colony, 4096), spectral_distance(&spec, &colony, 4096));
    println!(
        "spectral distance (0 same shape … 1.414 nothing in common): Scan–Spectrum {d1:.3}, Scan–Colony {d2:.3}, Spectrum–Colony {d3:.3}"
    );
    for (name, d) in [("Scan–Spectrum", d1), ("Scan–Colony", d2), ("Spectrum–Colony", d3)] {
        assert!(d > 0.3, "{name}: {d}");
    }
    for a in [&scan, &spec, &colony] {
        assert!(a.rms() > 1e-4, "each engine is audible from the same field");
    }
    // Colony is a struck sound (its level falls), the other two are sustained.
    assert!(fc.level_motion_db > 3.0 * fs_.level_motion_db.max(0.2) && fc.level_motion_db > 3.0 * fp.level_motion_db.max(0.2));
    // The same engine twice is the same sound.
    assert!(spectral_distance(&scan, &render_mode(Mode::Scan), 4096) < 1e-9);
}

/// Whatever is played, the output is finite and inside ±0.99; the ceiling
/// only acts above 0.85 and says so.
#[test]
fn the_output_is_bounded_and_the_default_does_not_reach_the_ceiling() {
    // Eight full-scale sines at +6 dB: 8 × ¼ × 2 = 4 before the ceiling.
    let values = flat(Mode::Scan, 1.0).with(P::OutputDb, 6.0);
    let mut t = Timeline::new();
    for (i, key) in [45u8, 52, 57, 60, 64, 69, 72, 76].iter().enumerate() {
        t.note(i as u64 * 10, 40_000, 0, *key, 1.0);
    }
    let (audio, log) = render(&values, FS, &mut t, 48_000, &[256]);
    assert!(audio.is_finite());
    assert!(audio.peak() <= CEILING && audio.peak() > 0.95, "peak {}", audio.peak());
    assert!(log.last.protection > 1000 && log.meters.iter().any(|m| m.pre_peak > 2.0), "the protection worked and was counted");
    assert_eq!(log.last.output_faults, 0);
    // The default patch, a four-note chord at velocity 0.8: nowhere near it.
    for mode in Mode::ALL {
        let values = ParamValues::default().with(P::Mode, mode.index() as f64);
        let mut t = Timeline::new();
        for key in [45u8, 57, 64, 69] {
            t.note(0, 96_000, 0, key, 0.8);
        }
        let (audio, log) = render(&values, FS, &mut t, 120_000, &[256]);
        assert_eq!(log.last.protection, 0, "{mode:?}: the default chord never touches the protection");
        assert!(audio.peak() < 0.85 && audio.peak() > 0.01, "{mode:?}: peak {}", audio.peak());
        assert_eq!((log.last.solver_faults, log.last.readout_faults, log.last.voice_faults, log.last.output_faults), (0, 0, 0, 0));
    }
}

/// No voice, no sound: the output is exactly zero before the first note,
/// after the last release, and for as long as only the field evolves.
#[test]
fn silence_is_exact_while_the_field_evolves() {
    let values = ParamValues::default().with(P::Release, 50.0).with(P::Evolution, 480.0);
    let mut e = engine_at(&values, FS);
    let mut t = Timeline::new();
    t.note(48_000, 4_800, 0, 57, 1.0);
    let (audio, log) = render_into(&mut e, &mut t, 144_000, &[256]);
    assert!(audio.l[..48_000].iter().chain(audio.r[..48_000].iter()).all(|x| *x == 0.0), "exact silence before the first note");
    assert_eq!(audio.l[48_000], 0.0, "the attack starts at exactly zero");
    assert!(audio.l[48_001] != 0.0, "and the very next sample sounds: there is no latency");
    // Release: 50 ms = 2 400 samples, ending on an exact zero one sample later.
    let end = 48_000 + 4_800 + 2_400;
    assert!(audio.l[end - 1] != 0.0 || audio.r[end - 1] != 0.0);
    assert!(audio.l[end..].iter().chain(audio.r[end..].iter()).all(|x| *x == 0.0), "exact silence after the release");
    assert_eq!(audio.last_nonzero(), Some(end - 1));
    // All the while the field kept evolving.
    assert_eq!(e.ticks(), 180);
    assert_eq!(e.field().steps(), 180 * 16);
    assert!(log.silent_blocks > 300);
    assert!(!e.is_idle(), "an evolving field is not idle even in silence");
}

/// The default patch makes a useful sound at once.
#[test]
fn the_default_patch_is_audible_immediately() {
    let mut t = Timeline::new();
    t.note(0, 48_000, 0, 57, 0.8);
    let (audio, _) = render(&ParamValues::default(), FS, &mut t, 48_000, &[256]);
    let f = features(&Stereo { l: audio.l[..9_600].to_vec(), r: audio.r[..9_600].to_vec() }, FS, 2048);
    println!("default patch, first 200 ms of A3: rms {:.1} dBFS, A-weighted {:.1} dB, peak {:.3}", f.rms_db, f.a_weighted_db, f.peak);
    assert!(f.rms_db > -45.0 && f.a_weighted_db > -50.0, "audible in the first 200 ms: {} dBFS", f.rms_db);
    // And it is the field that is heard, not only the anchor: without the anchor it is still there.
    let mut t = Timeline::new();
    t.note(0, 48_000, 0, 57, 0.8);
    let (field_only, _) = render(&ParamValues::default().with(P::Anchor, 0.0), FS, &mut t, 48_000, &[256]);
    assert!(db(field_only.rms()) > -45.0, "{}", db(field_only.rms()));
}

/// Ticks, table ramps, a path change and a reseed never reset a phase or
/// swap a table under a note: the largest sample-to-sample step on those
/// samples is no larger than anywhere else.
#[test]
fn no_discontinuity_at_ticks_path_changes_or_reseeds() {
    for mode in [Mode::Scan, Mode::Spectrum] {
        let values = flat(mode, 0.0).with(P::Evolution, 480.0).with(P::Injection, 1.0);
        let mut t = Timeline::new();
        t.note(0, 200_000, 0, 45, 1.0);
        // Notes that disturb the field, a path change, two reseeds and a geometry jump, mid-note.
        t.note(20_000, 2_000, 1, 69, 1.0);
        t.param(40_000, P::ScanPath, 1.0);
        t.param(60_000, P::Seed, 7.0);
        t.param(80_000, P::ScanRadius, 0.45);
        t.param(100_000, P::Seed, 8.0);
        t.param(110_000, P::FieldBlend, 0.0);
        let (audio, _) = render(&values.with(P::Velocity, 0.0), FS, &mut t, 130_000, &[256]);
        // Only the held voice on channel 0 matters; the short note on channel 1 adds its own attack.
        let step = |n: usize| (audio.l[n] - audio.l[n - 1]).abs() as f64;
        // Ticks fall on samples 799, 1599, …
        let (mut at_ticks, mut elsewhere) = (0.0f64, 0.0f64);
        for n in 400..130_000 {
            if (20_000..24_000).contains(&n) {
                continue;
            }
            if n % 800 == 799 || n % 800 == 0 {
                at_ticks = at_ticks.max(step(n));
            } else {
                elsewhere = elsewhere.max(step(n));
            }
        }
        println!("{mode:?}: largest step at a tick {at_ticks:.5}, elsewhere {elsewhere:.5}");
        assert!(at_ticks <= elsewhere * 1.05, "{mode:?}: a tick is audible as a step: {at_ticks} vs {elsewhere}");
        assert!(elsewhere > 0.0);
    }
    // Colony: a reseed changes activities and ratios through the ramp; the resonators are not reset.
    let values = flat(Mode::Colony, 0.0).with(P::ColonyDecay, 4.0).with(P::Evolution, 480.0).with(P::OutputDb, 6.0);
    let mut e = engine_at(&values, FS);
    let mut t = Timeline::new();
    t.note(0, 200_000, 0, 45, 1.0);
    t.param(30_000, P::Seed, 7.0);
    let (audio, _) = render_into(&mut e, &mut t, 60_000, &[256]);
    let step = |n: usize| (audio.l[n] - audio.l[n - 1]).abs() as f64;
    let before = (2_000..30_000).map(step).fold(0.0, f64::max);
    let around = (30_000..34_000).map(step).fold(0.0, f64::max);
    assert!(around < before * 1.5, "Colony across a reseed: {around} vs {before}");
}

/// The path shape and radius change the timbre, never the pitch.
#[test]
fn scan_geometry_changes_timbre_not_pitch() {
    let n = 1 << 15;
    let mut shapes = Vec::new();
    for (path, radius) in [(0.0, 0.32), (0.0, 0.12), (1.0, 0.32), (2.0, 0.45)] {
        let values = flat(Mode::Scan, 0.0).with(P::Freeze, 1.0).with(P::ScanPath, path).with(P::ScanRadius, radius);
        let mut t = Timeline::new();
        t.note(0, 100_000, 0, 57, 1.0);
        let (audio, _) = render(&values, FS, &mut t, 4_800 + n, &[256]);
        let x = mono(&audio, 4_800, n);
        let (_, residual) = harmonic_fit(&x, FS, 220.0);
        println!("path {path} radius {radius}: rms {:.1} dBFS, off-harmonic {residual:.1} dB", db(rms(&x)));
        // The brightest readout (the three-lobed trace at full radius over the six seed patches) is the
        // worst case measured for table images: about −35 dB. See acceptance.md.
        assert!(residual < -30.0, "path {path} radius {radius}: still a harmonic series on 220 Hz ({residual} dB off it)");
        shapes.push(Stereo { l: audio.l[4_800..].to_vec(), r: audio.r[4_800..].to_vec() });
    }
    for i in 0..shapes.len() {
        for j in i + 1..shapes.len() {
            assert!(spectral_distance(&shapes[i], &shapes[j], 4096) > 0.05, "geometries {i} and {j} sound different");
        }
    }
}

/// Inside the taper (0.40 … 0.48 of the sample rate) the fundamental is at
/// the raised cosine's level, for the anchor sine and for field audio alike:
/// key 127 bent up two semitones at 32 kHz is 14 080 Hz, 0.44·f_s, half level.
#[test]
fn the_fundamental_taper_scales_anchor_and_field_alike() {
    let fs = 32_000.0;
    let hz = common::key_hz(129.0);
    assert!((hz / fs - 0.44).abs() < 1e-12);
    let play = |values: &ParamValues| {
        let mut e = engine_at(&values.with(P::Freeze, 1.0).with(P::Width, 0.0), fs);
        let first = e.readouts().target().scan[0].mip(0).to_vec();
        let mut t = Timeline::new();
        t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
        t.note(64, 60_000, 0, 127, 1.0);
        let (audio, _) = render_into(&mut e, &mut t, 4_000 + 16_384, &[256]);
        (tone(&mono(&audio, 4_000, 16_384), fs, hz).0, first)
    };
    // The anchor alone: ¼ of full scale times the taper of ½.
    let (anchor, _) = play(&flat(Mode::Scan, 1.0));
    assert!((anchor - 0.125).abs() < 5e-4, "anchor at 0.44·f_s: {anchor}");
    // The field alone: only the first harmonic is below the limit; its level is the
    // single-harmonic table's amplitude, times ¼, times the same ½.
    let (field, table) = play(&flat(Mode::Scan, 0.0));
    let amplitude = table.iter().fold(0.0f64, |m, x| m.max(x.abs()));
    assert!(amplitude > 1e-3, "the seed field has a first harmonic on the default path: {amplitude}");
    // (Linear interpolation of a 256-point table at 0.44 cycles per sample costs a further
    // sinc²(1/256): 0.005 %.)
    assert!((field / (0.25 * amplitude * 0.5) - 1.0).abs() < 5e-3, "field at 0.44·f_s: {field} vs {}", 0.125 * amplitude);
    // Well below the taper nothing is scaled: the same anchor an octave down is at ¼.
    let mut t = Timeline::new();
    t.note(0, 60_000, 0, 117, 1.0);
    let (audio, _) = render(&flat(Mode::Scan, 1.0), fs, &mut t, 20_384, &[256]);
    let (level, _) = tone(&mono(&audio, 4_000, 16_384), fs, common::key_hz(117.0));
    assert!((level - 0.25).abs() < 5e-4, "{level}");
}

/// The scope the editor draws is the output itself: the first frames of the
/// call, exactly as they were written to the host's buffers.
#[test]
fn the_scope_is_the_output() {
    let mut e = engine_at(&ParamValues::default().with(P::Width, 1.0), FS);
    let mut events = mor_core::midi::EventBuffer::new();
    events.push(0, EventKind::NoteOn { origin: mor_core::midi::Origin::Midi, channel: 0, key: 57, note_id: -1, velocity: 1.0 });
    let (mut l, mut r) = (vec![0.0f32; 3000], vec![0.0f32; 3000]);
    e.process(&events, &mut l, &mut r);
    let scope = e.scope();
    assert_eq!(scope.len(), mor_core::engine::SCOPE_STAGE);
    assert!(scope.iter().enumerate().all(|(i, f)| f[0] == l[i] && f[1] == r[i]));
    assert!(scope.iter().any(|f| f[0] != 0.0) && scope.iter().any(|f| f[0] != f[1]), "a real, stereo signal");
    // A short call stages exactly its own frames.
    events.clear();
    e.process(&events, &mut l[..100], &mut r[..100]);
    assert_eq!(e.scope().len(), 100);
    assert!(e.scope().iter().enumerate().all(|(i, f)| f[0] == l[i] && f[1] == r[i]));
}
