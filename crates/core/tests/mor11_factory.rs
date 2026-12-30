//! MOR-11: the factory presets (TDD §9).
//!
//! Eighteen distinct presets, six per engine; every one valid, bounded and
//! fault-free; every one audible, the field-led ones from the field alone;
//! the default immediate; and the two things the presets are meant to
//! demonstrate: notes that change later notes, and keys that disturb
//! different places.
//!
//! These are measurements. Whether a preset is *good* is the owner's
//! listening (MOR-15), not something a test can say.

use mor_core::analysis::{db, features, render_into, spectral_distance, Stereo, Timeline};
use mor_core::engine::{Engine, PrepareSpec};
use mor_core::params::{Mode, ParamId as P, ParamValues};
use mor_core::presets::{find, FactoryPreset, DIAGNOSTIC, FACTORY, FACTORY_COUNT};

const FS: f64 = 48_000.0;

/// One key struck at 0 s, 4 s and 8 s (held 3 s each): 11 s.
fn perform(values: &ParamValues, key: u8) -> (Stereo, mor_core::engine::Meter) {
    let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, values).unwrap();
    let mut t = Timeline::new();
    t.note(0, (3.0 * FS) as u64, 0, key, 0.8);
    t.note((4.0 * FS) as u64, (3.0 * FS) as u64, 0, key, 0.8);
    t.note((8.0 * FS) as u64, (3.0 * FS) as u64, 0, key, 0.8);
    let (audio, log) = render_into(&mut e, &mut t, (11.0 * FS) as usize, &[512]);
    (audio, log.last)
}

/// The renders every test here reads: each factory preset on a low and a
/// middle key as it is, and on a third key with the Anchor forced to 0.
/// Rendered once, on a few threads.
struct Rendered {
    low: (Stereo, mor_core::engine::Meter),
    mid: (Stereo, mor_core::engine::Meter),
    field_alone: Stereo,
}

fn rendered() -> &'static Vec<Rendered> {
    static CACHE: std::sync::OnceLock<Vec<Rendered>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = FACTORY
                .iter()
                .map(|p| {
                    scope.spawn(move || {
                        let values = p.values();
                        Rendered {
                            low: perform(&values, 45),
                            mid: perform(&values, 69),
                            field_alone: perform(&values.with(P::Anchor, 0.0), 57).0,
                        }
                    })
                })
                .collect();
            jobs.into_iter().map(|j| j.join().unwrap()).collect()
        })
    })
}

fn window(a: &Stereo, from: f64, to: f64) -> Stereo {
    let (i, j) = ((from * FS) as usize, (to * FS) as usize);
    Stereo { l: a.l[i..j].to_vec(), r: a.r[i..j].to_vec() }
}

#[test]
fn eighteen_presets_six_per_engine_all_different() {
    assert_eq!(FACTORY_COUNT, 18);
    assert!(FACTORY.len() >= 18);
    for mode in Mode::ALL {
        assert!(FACTORY.iter().filter(|p| p.mode() == mode).count() >= 6, "{mode:?}");
    }
    // No two presets are the same patch, and no two differ in the envelope or level only.
    let sound_shaping = [
        P::Mode,
        P::Feed,
        P::Kill,
        P::DiffusionU,
        P::DiffusionRatio,
        P::Evolution,
        P::FieldBlend,
        P::ScanPath,
        P::ScanRadius,
        P::SpectralTilt,
        P::ColonyDecay,
        P::ColonyInharm,
        P::ColonyExcite,
        P::Injection,
    ];
    for (i, a) in FACTORY.iter().enumerate() {
        for b in FACTORY.iter().skip(i + 1) {
            let (va, vb) = (a.values(), b.values());
            assert!(
                sound_shaping.iter().filter(|id| va.get(**id) != vb.get(**id)).count() >= 2,
                "{} and {} are nearly the same patch",
                a.name,
                b.name
            );
        }
    }
    // Several chemistries, not one field with eighteen envelopes.
    let mut chemistries: Vec<(u64, u64)> =
        FACTORY.iter().map(|p| (p.values().get(P::Feed).to_bits(), p.values().get(P::Kill).to_bits())).collect();
    chemistries.sort_unstable();
    chemistries.dedup();
    assert!(chemistries.len() >= 12, "{} distinct Feed/Kill pairs", chemistries.len());
    assert!(DIAGNOSTIC.iter().all(|d| FACTORY.iter().all(|p| p.name != d.name)));
    assert!(find("Bioluminescence").is_some() && find("Diagnostic: Extinction").is_some());
}

/// Every preset, on a low and a middle key: bounded, fault-free, audible;
/// the field-led ones audible from the field alone.
#[test]
fn every_preset_is_bounded_faultless_and_audible() {
    let mut report = String::new();
    for (p, r) in FACTORY.iter().zip(rendered().iter()) {
        let field_led = p.values().get(P::Anchor) <= 0.1;
        for (key, (audio, meter)) in [(45u8, &r.low), (69, &r.mid)] {
            assert!(audio.is_finite(), "{}", p.name);
            assert!(audio.peak() < 0.85, "{} key {key}: a single note reaches {}", p.name, audio.peak());
            assert_eq!(meter.protection, 0, "{} key {key}", p.name);
            assert_eq!(
                (meter.solver_faults, meter.readout_faults, meter.voice_faults, meter.output_faults),
                (0, 0, 0, 0),
                "{} key {key}",
                p.name
            );
            // The third note: by then every preset's field has developed. The first: on the fresh field.
            let (third, third_peak) = (features(&window(audio, 8.0, 10.5), FS, 4096), window(audio, 8.0, 10.5).peak());
            let (first, first_peak) = (features(&window(audio, 0.0, 2.5), FS, 4096), window(audio, 0.0, 2.5).peak());
            report += &format!(
                "{:18} {:8} key {key}: first note {:6.1} dB(A) peak {:.4}, third note {:6.1} dB(A) peak {:.4}\n",
                p.name,
                p.mode().name(),
                first.a_weighted_db,
                first_peak,
                third.a_weighted_db,
                third_peak
            );
            // Audible: a strike of at least −34 dBFS peak once the field has developed.
            assert!(third_peak > 0.02, "{} key {key}: third note peaks at {third_peak}\n{report}", p.name);
            if p.mode() != Mode::Colony {
                // Sustained engines: a steady level, at once.
                assert!(third.a_weighted_db > -45.0 && first.a_weighted_db > -45.0, "{} key {key}\n{report}", p.name);
                assert!(first_peak > 0.02, "{} key {key}: the first note peaks at {first_peak}\n{report}", p.name);
            }
        }
        // The field alone (Anchor forced to 0), on A3.
        let (field_first, field_third) = (window(&r.field_alone, 0.0, 2.5).peak(), window(&r.field_alone, 8.0, 10.5).peak());
        report += &format!(
            "{:18} {:8} field alone, key 57: peak {field_first:.4} on the new field, {field_third:.4} at the third note\n",
            p.name,
            p.mode().name()
        );
        if field_led {
            assert!(field_third > 0.02, "{}: the field alone peaks at {field_third}\n{report}", p.name);
        }
    }
    println!("{report}");
}

/// Recorded, not hidden: on a freshly seeded field a Colony strike is
/// faint, because there is little product to strike on yet (ADR 0004). The
/// same key a few seconds later is at least four times stronger.
#[test]
fn colony_presets_are_faint_on_a_new_field_and_this_is_measured() {
    for (p, r) in FACTORY.iter().zip(rendered().iter()).filter(|(p, _)| p.mode() == Mode::Colony) {
        let audio = &r.field_alone;
        let (first, later) = (window(audio, 0.0, 2.5).peak(), window(audio, 8.0, 10.5).peak());
        println!(
            "{:18}: field-only strike on the new field {:.4} ({:.1} dBFS), eight seconds later {:.4} ({:.1} dBFS)",
            p.name,
            first,
            db(first as f64),
            later,
            db(later as f64)
        );
        assert!(later > 4.0 * first, "{}: {first} then {later}", p.name);
        assert!(first > 0.0, "{}: faint, not absent", p.name);
    }
}

/// The default patch and the first factory preset sound at once and are
/// mostly the field.
#[test]
fn the_default_is_immediate_and_field_derived() {
    for values in [ParamValues::default(), FACTORY[0].values()] {
        let (audio, _) = perform(&values, 57);
        let first = features(&window(&audio, 0.0, 0.5), FS, 2048);
        assert!(first.a_weighted_db > -45.0, "audible within the first half second: {}", first.a_weighted_db);
        let (alone, _) = perform(&values.with(P::Anchor, 0.0), 57);
        let (with, without) = (window(&audio, 0.5, 2.5).rms(), window(&alone, 0.5, 2.5).rms());
        assert!(without > 0.5 * with, "most of the level is the field: {without} of {with}");
    }
}

/// The presets of one engine are different sounds, and the engines differ
/// from each other more than their presets do on average.
#[test]
fn presets_are_distinct_sounds() {
    let sounds: Vec<(&FactoryPreset, Stereo)> =
        FACTORY.iter().zip(rendered().iter()).map(|(p, r)| (p, window(&r.mid.0, 8.0, 10.5))).collect();
    let mut closest = (f64::MAX, "", "");
    for (i, (a, sa)) in sounds.iter().enumerate() {
        for (b, sb) in sounds.iter().skip(i + 1) {
            let d = spectral_distance(sa, sb, 4096);
            if d < closest.0 {
                closest = (d, a.name, b.name);
            }
        }
    }
    println!("the two most alike presets: {} and {} (spectral distance {:.3} of 1.414)", closest.1, closest.2, closest.0);
    assert!(closest.0 > 0.1, "{} and {} are spectrally the same sound ({})", closest.1, closest.2, closest.0);
}

/// The memory preset: what was played stays in the field and is heard in
/// later notes. The same performance with Injection 0 is the comparison.
#[test]
fn blooming_glass_remembers_what_was_played() {
    let preset = find("Blooming Glass").unwrap().values();
    let perform = |injection: f64| {
        let values = preset.with(P::Injection, injection).with(P::Anchor, 0.0);
        let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, &values).unwrap();
        let mut t = Timeline::new();
        // Keys whose places lie on the preset's scan circle (radius 0.4): the row of octave 5.
        for (i, key) in [60u8, 71, 60, 71].iter().enumerate() {
            t.note((i as f64 * 1.5 * FS) as u64, (0.5 * FS) as u64, 0, *key, 1.0);
        }
        t.note((8.0 * FS) as u64, (3.0 * FS) as u64, 0, 57, 0.8);
        let (audio, _) = render_into(&mut e, &mut t, (11.0 * FS) as usize, &[512]);
        (window(&audio, 8.5, 10.5), e.field().stats())
    };
    let (played, stats_played) = perform(0.8);
    let (untouched, stats_untouched) = perform(0.0);
    let distance = spectral_distance(&played, &untouched, 4096);
    let difference: f64 = played.l.iter().zip(untouched.l.iter()).map(|(a, b)| ((a - b) as f64).powi(2)).sum::<f64>().sqrt();
    let level: f64 = untouched.l.iter().map(|a| (*a as f64).powi(2)).sum::<f64>().sqrt();
    println!(
        "Blooming Glass: the probe note after four strikes differs from the same note without injection by {:.0} % rms, spectral distance {distance:.3}; mean product {:.4} vs {:.4}",
        100.0 * difference / level,
        stats_played.mean_v,
        stats_untouched.mean_v
    );
    assert!(difference > 0.2 * level, "the later note is another waveform");
    assert!(stats_played.mean_v > stats_untouched.mean_v * 1.02, "what the notes injected is still in the field eight seconds on");
}

/// The extinction diagnostic does what its name says, and silence is exact.
#[test]
fn the_extinction_diagnostic_fades_to_exact_silence() {
    let values = find("Diagnostic: Extinction").unwrap().values();
    let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, &values).unwrap();
    let mut t = Timeline::new();
    t.note(0, (14.0 * FS) as u64, 0, 57, 0.8);
    let (audio, log) = render_into(&mut e, &mut t, (14.0 * FS) as usize, &[512]);
    assert!(window(&audio, 0.0, 0.5).rms() > 1e-3, "it sounds while the pattern lives");
    assert!(window(&audio, 11.0, 14.0).l.iter().all(|x| *x == 0.0), "and is exactly silent once the field is flat");
    assert_eq!(log.last.voices, 1, "the note is still held");
    assert_eq!(log.last.solver_faults, 0, "extinction is not a fault");
    assert!(log.last.field_flags & mor_core::readout::telemetry::flags::LOW_CONTRAST != 0, "and it is shown as low contrast");
}

// ------------------------------------------------- timbral evolution (ADR 0006)

/// The key and the length of the owner's acceptance measure: one note held
/// for a minute on a field that is one second old.
const HELD_KEY: u8 = 45;
const HELD_SECONDS: f64 = 60.0;

/// The evolution of one held note of `values`: the note starts at second 1
/// and its first second (the attack) is left out of the measurement.
fn held_note(values: &ParamValues) -> mor_core::analysis::Evolution {
    let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, values).unwrap();
    let mut t = Timeline::new();
    let on = FS as u64;
    let length = (HELD_SECONDS * FS) as u64;
    t.note(on, length, 0, HELD_KEY, 0.8);
    let (audio, log) = render_into(&mut e, &mut t, (on + length) as usize, &[512]);
    let m = log.last;
    assert_eq!((m.solver_faults, m.readout_faults, m.voice_faults, m.output_faults, m.protection), (0, 0, 0, 0, 0));
    let from = 2 * FS as usize;
    let part = Stereo { l: audio.l[from..].to_vec(), r: audio.r[from..].to_vec() };
    mor_core::analysis::evolution(&part, FS, mor_core::engine::key_hz(HELD_KEY as f64))
}

/// Every factory preset on one held note, measured once.
fn held() -> &'static Vec<mor_core::analysis::Evolution> {
    static CACHE: std::sync::OnceLock<Vec<mor_core::analysis::Evolution>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        std::thread::scope(|scope| {
            let jobs: Vec<_> = FACTORY.iter().map(|p| scope.spawn(move || held_note(&p.values()))).collect();
            jobs.into_iter().map(|j| j.join().unwrap()).collect()
        })
    })
}

fn evolution_row(name: &str, m: &mor_core::analysis::Evolution) -> String {
    format!(
        "{name:18} {:6.1} dB(A) (quietest {:6.1})  flux {:.3}  2 s {:.3}  8 s {:.3}  harmonics {:.3} (spread {:.3})  centroid {:5.0} Hz over {:4.1} st\n",
        m.level_dba, m.quietest_dba, m.flux, m.flux_2s, m.flux_8s, m.harmonic_change, m.harmonic_spread, m.centroid_hz, m.centroid_range
    )
}

/// The acceptance measure the owner asked for after the first listening
/// (ADR 0006): a note held for 60 seconds changes its harmonic
/// distribution, moves its spectral centroid and shows spectral flux, in
/// every Scan and Spectrum preset, and does not die away. The floors are
/// what separates this set from the first one, which the owner heard as
/// static: eight of its twelve Scan and Spectrum presets were below 0.10 at
/// two seconds (four of them below 0.03).
#[test]
fn a_held_note_keeps_evolving_in_every_scan_and_spectrum_preset() {
    let mut report = String::new();
    for (p, m) in FACTORY.iter().zip(held().iter()) {
        report += &evolution_row(p.name, m);
    }
    println!("{report}");
    for (p, m) in FACTORY.iter().zip(held().iter()).filter(|(p, _)| p.mode() != Mode::Colony) {
        assert!(m.frames >= 110, "{}: {} frames", p.name, m.frames);
        // Spectral flux: half a second, two seconds and eight seconds apart.
        assert!(m.flux > 0.02 && m.flux_2s > 0.10 && m.flux_8s > 0.20, "{}: spectral flux\n{report}", p.name);
        // The harmonic distribution changes within two seconds and wanders in all.
        assert!(m.harmonic_change > 0.10 && m.harmonic_spread > 0.15, "{}: harmonic distribution\n{report}", p.name);
        // The centroid moves over at least two semitones.
        assert!(m.centroid_range > 2.0, "{}: spectral centroid\n{report}", p.name);
        // Audible throughout: no frame more than 12 dB under the average, none inaudible.
        assert!(m.level_dba > -42.0 && m.quietest_dba > m.level_dba - 12.0, "{}: level\n{report}", p.name);
    }
}

/// Recorded, not hidden: Colony on a held note. The disturbances and the
/// drifting chemistry move its tone as far as its re-excitation law lets
/// them, but with the TDD's constants the field part stays far below the
/// other engines (ADR 0004, amendment 1, the owner's decision). The three
/// presets with a pitch anchor are mostly the anchor's sine. This pins the
/// measured state so that a change of it is noticed.
#[test]
fn colony_on_a_held_note_is_measured_and_is_still_faint() {
    let mut report = String::new();
    let mut field_only = 0;
    for (p, m) in FACTORY.iter().zip(held().iter()).filter(|(p, _)| p.mode() == Mode::Colony) {
        report += &evolution_row(p.name, m);
        if p.values().get(P::Anchor) == 0.0 {
            field_only += 1;
            // The field-only ones: moving, and below −60 dB(A).
            assert!(m.flux_2s > 0.3 && m.level_dba < -60.0, "{}\n{report}", p.name);
        } else {
            // The anchored ones: the sine at the note, about −45 dB(A), hardly moving.
            assert!(m.level_dba > -50.0 && m.level_dba < -40.0 && m.centroid_hz < 200.0, "{}\n{report}", p.name);
        }
    }
    assert_eq!(field_only, 3);
    println!("{report}");
}

/// No two presets are near-duplicates. The average band shape of the held
/// note is scaled to unit energy, so the comparison is loudness-matched: 0
/// would be the same average tone, 1.41 nothing in common. A pair closer
/// than 0.2 would be the same tone at a different level.
#[test]
fn no_two_presets_are_near_duplicates_after_loudness_matching() {
    let m = held();
    let mut report = String::new();
    let mut closest = (f64::MAX, 0, 0);
    for i in 0..FACTORY_COUNT {
        let (mut best, mut at) = (f64::MAX, i);
        for j in 0..FACTORY_COUNT {
            let d = mor_core::analysis::shape_distance(&m[i].shape, &m[j].shape);
            if j != i && d < best {
                best = d;
                at = j;
            }
        }
        report += &format!("{:18} nearest {:18} {best:.3}\n", FACTORY[i].name, FACTORY[at].name);
        if best < closest.0 {
            closest = (best, i, at);
        }
    }
    println!("{report}");
    assert!(closest.0 > 0.2, "{} and {} are {:.3} apart\n{report}", FACTORY[closest.1].name, FACTORY[closest.2].name, closest.0);
    // The measure finds a duplicate when there is one: the same preset 12 dB quieter.
    let quieter = held_note(&FACTORY[0].values().with(P::OutputDb, -12.0));
    assert!(
        mor_core::analysis::shape_distance(&m[0].shape, &quieter.shape) < 0.01 && (m[0].level_dba - quieter.level_dba - 12.0).abs() < 0.2
    );
}
