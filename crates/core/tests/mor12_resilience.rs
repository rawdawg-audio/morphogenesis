//! MOR-12 — resilience of the engine, the part that fits an ordinary test
//! run: a compressed soak at 192 kHz and 48 kHz (worst-rate automation of
//! every parameter over its whole range, note storms on all three engines,
//! repeated resets, reseeds and restores), random patches and events at
//! every rate, the legal extremes, injected solver, readout and voice
//! faults with their recovery, damaged documents, and independent
//! instances. The 30-minute soak is `cargo xtask soak`.
//!
//! Adapted from Attractor's `at12_resilience.rs` (ADR 0001, provenance).

#[path = "support/mod.rs"]
mod support;

use mor_core::analysis::{Rng, Stereo, Timeline};
use mor_core::engine::{Engine, Meter, PrepareSpec, CEILING};
use mor_core::field::solver::{Violation, MASS_MAX, U_MAX};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use mor_core::params::{Mode, ParamId as P, ParamValues, DESCRIPTORS};
use mor_core::readout::telemetry::flags;
use mor_core::readout::Bank;
use mor_core::state::PluginState;
use support::{
    engine, field_bits, midi_off, midi_on, native_on, param, play, random_event, random_patch, render_with_restores, run, same_field, RATES,
};

const FS: f64 = 48_000.0;
const TICK: usize = 800;

/// The counters that must stay at zero when nothing was poisoned.
fn faults(m: &Meter) -> (u32, u32, u32, u32) {
    (m.solver_faults, m.readout_faults, m.voice_faults, m.output_faults)
}

fn within_bounds(l: &[f32], r: &[f32]) -> bool {
    l.iter().chain(r.iter()).all(|x| x.is_finite() && x.abs() <= CEILING)
}

/// A whole readout as bit patterns.
fn bank_bits(b: &Bank) -> Vec<u64> {
    let mut bits: Vec<u64> = b.tiles.iter().map(|x| x.to_bits()).collect();
    for set in b.scan.iter().chain(b.spectrum.iter()) {
        for mip in 0..7 {
            bits.extend(set.mip(mip).iter().map(|x| x.to_bits()));
        }
    }
    bits
}

/// Runs `calls` random calls on `e` and checks every output sample and counter.
fn hammer(e: &mut Engine, rng: &mut Rng, calls: usize, what: &str) {
    let mut events = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; 2048], vec![0.0f32; 2048]);
    let sizes = [1usize, 2, 7, 64, 127, 256, 511, 1024, 2048, 0];
    for call in 0..calls {
        let n = sizes[rng.below(sizes.len() as u64) as usize];
        events.clear();
        let count = rng.below(40) as usize;
        let mut offsets: Vec<u32> = (0..count).map(|_| rng.below(n as u64 + 1) as u32).collect();
        offsets.sort();
        for at in offsets {
            events.push(at, random_event(rng));
        }
        let status = e.process(&events, &mut l[..n], &mut r[..n]);
        assert!(!status.rejected, "{what}, call {call}: a valid call was rejected");
        assert!(within_bounds(&l[..n], &r[..n]), "{what}, call {call}: a sample out of bounds");
        let m = e.take_meter();
        assert_eq!(faults(&m), (0, 0, 0, 0), "{what}, call {call}: {m:?}");
        assert_eq!((m.rejected_calls, m.ledger_overflows, m.malformed_events), (0, 0, 0), "{what}, call {call}");
        assert!(m.voices <= 8 && m.residuals <= 16 && m.steps_last_tick <= 16);
        assert!(e.values().is_valid(), "{what}, call {call}: the patch left its ranges");
        e.drain_note_ends(|_| true);
    }
}

// ------------------------------------------------------------------- the soak

#[derive(Default, Debug)]
struct Tally {
    calls: u64,
    events: u64,
    silent_calls: u64,
    /// Calls with nothing sounding in which the field ran substeps.
    silent_while_evolving: u64,
    capped_ticks: u64,
    modes: [u32; 3],
    full_polyphony: u64,
    resets: u32,
    restores: u32,
    reseeds: u32,
    peak: f32,
    last: Meter,
    steals: u64,
    flush_ignored: u64,
}

/// A compressed soak of `seconds` of audio at `fs`, in four phases of half
/// a second each, over and over: a storm of random events at the highest
/// evolution rate; every parameter
/// automated on every sample between the ends of its range while notes
/// keep stealing; silence with the field evolving; a storm with resets,
/// restores, reseeds and panics.
fn soak(fs: f64, seconds: f64, seed: u64) -> Tally {
    let mut rng = Rng(seed);
    let mut e = engine(fs, &ParamValues::default());
    let mut events = EventBuffer::new();
    let capacities = events.capacities();
    let (mut l, mut r) = (vec![0.0f32; 2048], vec![0.0f32; 2048]);
    let sizes = [1usize, 2, 7, 64, 127, 256, 511, 1024, 2048, 0];
    let phase_len = (fs * 0.5) as u64;
    let total = (fs * seconds) as u64;
    let mut tally = Tally::default();
    let (mut done, mut last_phase, mut key) = (0u64, u64::MAX, 0u32);
    while done < total {
        let phase = (done / phase_len) % 4;
        let entering = phase != last_phase;
        last_phase = phase;
        events.clear();
        let n = match phase {
            1 => 96,
            2 => 1024,
            _ => sizes[rng.below(sizes.len() as u64) as usize],
        };
        match phase {
            1 => {
                // The worst rate there is: one event per parameter per sample, end to end of
                // each range (now and then anywhere inside it), 3840 events in 96 frames.
                // Two new notes per call on top of that: the voices never stop being stolen.
                let anywhere = tally.calls % 3 == 0;
                for at in 0..n as u32 {
                    for d in DESCRIPTORS.iter() {
                        let plain = if anywhere {
                            d.to_plain(rng.unit())
                        } else if (at as usize + d.id.index()).is_multiple_of(2) {
                            d.min
                        } else {
                            d.max
                        };
                        events.push(at, param(d.id, plain));
                    }
                    if at % 64 == 17 {
                        key = (key + 7) % 128;
                        events.push(
                            at,
                            EventKind::NoteOn {
                                origin: Origin::Midi,
                                channel: (key % 16) as u8,
                                key: key as u8,
                                note_id: -1,
                                velocity: 1.0,
                            },
                        );
                    }
                }
            }
            2 => {
                // Everything is cut; the chemistry runs on at a rate that is not a whole number of substeps.
                if entering {
                    events.push(0, EventKind::NoteChoke { addr: NoteAddr::ALL });
                    events.push(0, param(P::Freeze, 0.0));
                    events.push(0, param(P::Evolution, 333.0));
                }
            }
            _ => {
                // The first storm keeps the rate at the cap (its rate automation only ever asks
                // for 480 or more), so the heaviest ticks fall under full polyphony; the second
                // one moves the rate like everything else.
                if entering && phase == 0 {
                    events.push(0, param(P::Evolution, 480.0));
                }
                let count = rng.below(40) as usize;
                let mut offsets: Vec<u32> = (0..count).map(|_| rng.below(n as u64 + 1) as u32).collect();
                offsets.sort();
                for at in offsets {
                    let kind = match random_event(&mut rng) {
                        EventKind::Param { id: P::Evolution, plain } if phase == 0 => param(P::Evolution, plain.max(480.0)),
                        kind => kind,
                    };
                    events.push(at, kind);
                }
            }
        }
        if phase == 3 && tally.calls % 16 == 0 {
            match (tally.calls / 16) % 5 {
                0 => {
                    e.reset();
                    tally.resets += 1;
                }
                1 => {
                    e.restore(&random_patch(&mut rng));
                    tally.restores += 1;
                }
                2 => {
                    events.push(n as u32, param(P::Seed, rng.below(65_536) as f64));
                    tally.reseeds += 1;
                }
                3 => e.panic(),
                _ => e.release_all(),
            }
        }
        let sounding = e.bank().is_sounding();
        let note_on = events.events().iter().any(|ev| matches!(ev.kind, EventKind::NoteOn { .. }));
        let steps_before = e.field().steps();
        let status = e.process(&events, &mut l[..n], &mut r[..n]);
        assert!(!status.rejected, "{fs}, call {}: a valid call was rejected", tally.calls);
        assert!(within_bounds(&l[..n], &r[..n]), "{fs}, call {}: a sample is not finite or above 0.99", tally.calls);
        if !sounding && !note_on {
            // No voice, no residual: exact zero, whatever the field and the automation do.
            assert!(
                status.silent && l[..n].iter().chain(r[..n].iter()).all(|x| *x == 0.0),
                "{fs}, call {}: sound out of nothing",
                tally.calls
            );
            tally.silent_calls += 1;
            tally.silent_while_evolving += (e.field().steps() > steps_before) as u64;
        }
        let m = e.take_meter();
        assert_eq!(faults(&m), (0, 0, 0, 0), "{fs}, call {}: an ordinary fault: {m:?}", tally.calls);
        assert_eq!(
            (m.rejected_calls, m.ledger_overflows, m.note_ends_dropped, m.malformed_events),
            (0, 0, 0, 0),
            "{fs}, call {}",
            tally.calls
        );
        assert!(m.voices <= 8 && m.residuals <= 16 && m.steps_last_tick <= 16, "{fs}: {m:?}");
        assert!(m.field_flags & flags::FAULT == 0 && e.field().fault().is_none());
        assert!(e.values().is_valid(), "{fs}, call {}: the patch left its ranges", tally.calls);
        assert!(e.clock().credit() >= 0.0 && e.clock().credit() < 1.0);
        e.drain_note_ends(|_| true);
        tally.calls += 1;
        tally.events += events.len() as u64;
        tally.capped_ticks += (m.steps_last_tick == 16) as u64;
        tally.full_polyphony += (m.voices == 8) as u64;
        for (seen, now) in tally.modes.iter_mut().zip([m.scan_voices, m.spectrum_voices, m.colony_voices]) {
            *seen |= now;
        }
        tally.peak = tally.peak.max(m.peak_l).max(m.peak_r);
        if m.steals < tally.last.steals {
            // A reset started the counters over.
            tally.steals += tally.last.steals as u64;
            tally.flush_ignored += tally.last.flush_ignored as u64;
        }
        tally.last = m;
        done += n as u64;
    }
    tally.steals += tally.last.steals as u64;
    tally.flush_ignored += tally.last.flush_ignored as u64;
    assert_eq!(events.capacities(), capacities, "the event buffer never grew");
    // The field is still a Gray–Scott field: finite, non-negative, inside the admitted envelope.
    let stats = e.field().stats();
    assert!(stats.mass.is_finite() && stats.mass <= MASS_MAX && e.field().u().iter().all(|u| (0.0..=U_MAX).contains(u)));
    assert!(e.field().v().iter().all(|v| *v >= 0.0 && v.is_finite()));
    tally
}

#[test]
fn a_compressed_soak_at_192_khz_and_48_khz_never_breaks_an_invariant() {
    for (fs, seconds) in [(192_000.0, 20.0), (48_000.0, 40.0)] {
        let t = soak(fs, seconds, fs as u64);
        println!("{fs} Hz: {seconds} s in {} calls with {} events; {} steals, peak {:.3}", t.calls, t.events, t.steals, t.peak);
        println!(
            "    {} silent calls ({} with the field evolving), {} calls after a capped tick",
            t.silent_calls, t.silent_while_evolving, t.capped_ticks
        );
        assert!(t.events > 1_000_000 && t.steals > 1000, "{fs}: {t:?}");
        assert!(t.modes.iter().all(|n| *n > 0) && t.full_polyphony > 100, "{fs}: all three engines, eight voices: {t:?}");
        assert!(t.capped_ticks > 10, "{fs}: ticks at the sixteen-substep cap: {t:?}");
        assert!(t.silent_calls > 100 && t.silent_while_evolving > 50, "{fs}: silence while the field evolves: {t:?}");
        assert!(t.resets > 3 && t.restores > 3 && t.reseeds > 3 && t.flush_ignored > 0, "{fs}: {t:?}");
        assert!(t.peak > 0.05 && t.peak <= CEILING, "{fs}: the soak was audible: {}", t.peak);
    }
}

#[test]
fn random_patches_events_and_block_sizes_at_every_rate_never_break_an_invariant() {
    let mut rng = Rng(2026);
    for round in 0..28 {
        let fs = RATES[round % RATES.len()];
        let v = random_patch(&mut rng);
        let mut e = engine(fs, &v);
        hammer(&mut e, &mut rng, 120, &format!("round {round} at {fs} Hz"));
        // Let go of everything and stop the chemistry: the engine becomes exactly silent and idle.
        let mut events = EventBuffer::new();
        events.push(0, EventKind::NoteChoke { addr: NoteAddr::ALL });
        events.push(0, param(P::Freeze, 1.0));
        // A moving readout is not at rest either (ADR 0006): the path and the spectral angle stand still.
        for id in [P::ScanOrbit, P::ScanSpin, P::ScanBreathe, P::ScanMorph, P::SpectrumSpin] {
            events.push(0, param(id, 0.0));
        }
        for c in 0..16 {
            events.push(0, EventKind::PitchBend { channel: c, value: 0.0 });
        }
        let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
        let mut status = e.process(&events, &mut l, &mut r);
        assert!(status.silent && l.iter().chain(r.iter()).all(|x| *x == 0.0), "round {round}: sound after a choke of everything");
        events.clear();
        // The slowest glide (40 ms) needs 18 time constants to land exactly on its target.
        for _ in 0..(fs as usize / 4096 + 4) {
            status = e.process(&events, &mut l, &mut r);
        }
        assert!(status.idle && status.silent && e.controls_settled(), "round {round}: not idle after everything was let go");
        let frozen = field_bits(&e);
        e.process(&events, &mut l, &mut r);
        assert!(field_bits(&e) == frozen, "round {round}: an idle engine changes nothing");
    }
}

// ------------------------------------------------------------------ extremes

#[test]
fn every_corner_of_the_chemistry_at_the_highest_rate_stays_inside_the_envelope() {
    let ends = |id: P| [id.desc().min, id.desc().max];
    for feed in ends(P::Feed) {
        for kill in ends(P::Kill) {
            for du in ends(P::DiffusionU) {
                for ratio in ends(P::DiffusionRatio) {
                    let v = ParamValues::default()
                        .with(P::Feed, feed)
                        .with(P::Kill, kill)
                        .with(P::DiffusionU, du)
                        .with(P::DiffusionRatio, ratio)
                        .with(P::Evolution, 480.0)
                        .with(P::Injection, 1.0)
                        .with(P::InjectRadius, 6.0);
                    let mut e = engine(32_000.0, &v);
                    let mut events = EventBuffer::new();
                    let (mut l, mut r) = (vec![0.0f32; 4000], vec![0.0f32; 4000]);
                    for call in 0..16u8 {
                        // Full-strength injections all over the field, again and again.
                        events.clear();
                        for k in 0..8u8 {
                            events.push(k as u32, midi_on(k, (call * 8 + k) % 128));
                        }
                        e.process(&events, &mut l, &mut r);
                        let what = format!("F {feed} k {kill} Du {du} R {ratio}, call {call}");
                        let stats = e.field().stats();
                        assert!(stats.mass <= MASS_MAX && stats.mass > 0.0, "{what}: mass {}", stats.mass);
                        assert!(e.field().u().iter().all(|u| (0.0..=U_MAX).contains(u)), "{what}: u left [0, 1]");
                        assert!(e.field().v().iter().all(|x| *x >= 0.0 && x.is_finite()), "{what}: v is negative or not finite");
                        let m = e.take_meter();
                        assert_eq!((faults(&m), m.steps_last_tick), ((0, 0, 0, 0), 16), "{what}");
                        assert!(within_bounds(&l, &r), "{what}");
                    }
                    assert_eq!(e.field().steps(), 16 * e.ticks());
                }
            }
        }
    }
}

#[test]
fn legal_extremes_of_every_control_with_full_polyphony() {
    let mut rng = Rng(7);
    for mode in Mode::ALL {
        for extreme in [false, true] {
            // Every control at its minimum, then at its maximum; the field neither frozen nor stopped.
            let mut v = ParamValues::default();
            for d in DESCRIPTORS.iter() {
                v.set(d.id, if extreme { d.max } else { d.min });
            }
            let v = v.with(P::Mode, mode.index() as f64).with(P::Freeze, 0.0).with(P::Evolution, 480.0);
            for fs in [32_000.0, 192_000.0] {
                let mut e = engine(fs, &v);
                let mut events = EventBuffer::new();
                for k in 0..8 {
                    events.push(
                        0,
                        EventKind::NoteOn {
                            origin: Origin::Midi,
                            channel: k,
                            key: if extreme { 120 + k } else { k },
                            note_id: -1,
                            velocity: 1.0,
                        },
                    );
                    events.push(0, EventKind::PitchBend { channel: k, value: if extreme { 1.0 } else { -1.0 } });
                }
                let (mut l, mut r) = (vec![0.0f32; 1024], vec![0.0f32; 1024]);
                for _ in 0..40 {
                    e.process(&events, &mut l, &mut r);
                    events.clear();
                    assert!(within_bounds(&l, &r), "{mode:?} extreme {extreme} at {fs}");
                }
                let m = e.take_meter();
                assert_eq!((faults(&m), m.voices, m.steps_last_tick), ((0, 0, 0, 0), 8, 16), "{mode:?} extreme {extreme} at {fs}");
                hammer(&mut e, &mut rng, 30, &format!("{mode:?} extreme {extreme}"));
            }
        }
    }
    // The loudest the instrument can be asked to be: eight pure sines in phase at +6 dB.
    let loud = ParamValues::default()
        .with(P::Anchor, 1.0)
        .with(P::OutputDb, 6.0)
        .with(P::Velocity, 0.0)
        .with(P::Sustain, 1.0)
        .with(P::Attack, 2.0);
    let mut e = engine(FS, &loud);
    let chord: Vec<(u32, EventKind)> = (0..8).map(|k| (0, midi_on(k, 57))).collect();
    let out = play(&mut e, &chord, 9600);
    let m = e.take_meter();
    assert!(out.is_finite() && out.peak() <= CEILING && out.peak() > 0.98, "the ceiling holds at {}", out.peak());
    assert!(m.pre_peak > 3.9 && m.protection > 1000 && faults(&m) == (0, 0, 0, 0), "eight voices at 1/4 each and +6 dB ask for 4.0: {m:?}");
}

#[test]
fn full_range_sweeps_of_every_control_while_eight_voices_sound() {
    for mode in Mode::ALL {
        let v = ParamValues::default().with(P::Mode, mode.index() as f64).with(P::Sustain, 1.0).with(P::Evolution, 480.0);
        let mut t = Timeline::new();
        for k in 0..8u8 {
            t.note(0, 400_000, 0, 30 + 11 * k, 1.0);
        }
        // Each control in turn: bottom to top and back in 16-frame steps, then in 1-frame jumps.
        let mut at = 2000u64;
        for d in DESCRIPTORS.iter().filter(|d| d.id != P::Mode) {
            t.ramp(at, 2400, 16, d.id, d.min, d.max);
            t.ramp(at + 2400, 2400, 16, d.id, d.max, d.min);
            for k in 0..40 {
                t.param(at + 4800 + k, d.id, if k % 2 == 0 { d.max } else { d.min });
            }
            t.param(at + 4900, d.id, v.get(d.id));
            at += 5000;
        }
        let mut e = engine(FS, &v);
        let (a, log) = render_with_restores(&mut e, &mut t, at as usize + 4000, &[333], &[]);
        assert!(a.is_finite() && a.peak() <= CEILING && a.peak() > 0.01, "{mode:?}");
        assert!(
            log.meters.iter().all(|m| faults(m) == (0, 0, 0, 0) && m.rejected_calls == 0 && m.steps_last_tick <= 16),
            "{mode:?}: a sweep faulted"
        );
        assert_eq!((log.last.voices, *e.values()), (8, v), "{mode:?}: the notes are still held and the patch is back");
    }
}

#[test]
fn repeated_presses_restores_and_invalid_documents() {
    let mut rng = Rng(99);
    let mut e = engine(FS, &ParamValues::default());
    let mut current = *e.values();
    let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
    let mut events = EventBuffer::new();
    let (mut accepted, mut refused) = (0, 0);
    for round in 0..600 {
        events.clear();
        // The same key, again and again, on and off in the same call or not at all.
        for _ in 0..rng.below(6) {
            events.push(0, midi_on(0, 60));
        }
        if rng.below(3) == 0 {
            events.push(0, midi_off(0, 60));
        }
        e.process(&events, &mut l, &mut r);
        // A state document: valid ones are restored, damaged ones must leave the patch alone.
        let candidate = random_patch(&mut rng);
        let mut bytes = PluginState::new(candidate).to_bytes();
        let damaged = rng.below(2) == 0;
        if damaged {
            match rng.below(5) {
                0 => bytes.truncate(rng.below(bytes.len() as u64) as usize),
                1 => {
                    let at = rng.below(bytes.len() as u64) as usize;
                    bytes[at] = b'#';
                }
                2 => bytes.extend_from_slice(b"junk"),
                3 => bytes = String::from_utf8(bytes).unwrap().replace("\"seed\"", "\"sede\"").into_bytes(),
                _ => bytes = String::from_utf8(bytes).unwrap().replace("\"version\": 1", "\"version\": 3").into_bytes(),
            }
        }
        let pending = e.reseed_pending();
        match PluginState::from_bytes(&bytes) {
            Ok(state) => {
                // (A flipped byte can land in whitespace or keep a number valid.)
                assert!(state.params.is_valid());
                e.restore(&state.params);
                current = state.params;
                accepted += 1;
                assert!(e.reseed_pending(), "round {round}: every load asks for the seed field");
            }
            Err(_) => {
                assert!(damaged, "round {round}: a canonical document was rejected");
                assert_eq!(e.reseed_pending(), pending, "round {round}: a rejected document asked for a reseed");
                refused += 1;
            }
        }
        assert_eq!(*e.values(), current, "round {round}: the patch is the last valid document, whole");
        assert!(within_bounds(&l, &r));
        let m = e.take_meter();
        assert_eq!(faults(&m), (0, 0, 0, 0), "round {round}");
        e.drain_note_ends(|_| true);
    }
    assert!(accepted > 250 && refused > 200, "{accepted} loads, {refused} refusals");
    assert!(e.take_meter().steals > 100, "the repeated key stole voices");
}

// --------------------------------------------------------- faults and recovery

#[test]
fn a_solver_fault_keeps_the_last_good_field_pauses_and_recovers_on_seed_load_or_reset() {
    let v = ParamValues::default().with(P::Sustain, 1.0);
    let chord = [(0u32, midi_on(0, 60)), (0, midi_on(0, 64)), (0, midi_on(0, 67))];
    let faulted = || {
        let mut e = engine(FS, &v);
        play(&mut e, &chord, 3 * TICK);
        assert_eq!((e.field().steps(), e.field().fault(), e.take_meter().solver_faults), (18, None, 0));
        let good = field_bits(&e);
        // The next candidate holds a NaN: the production check refuses it.
        e.field_mut().poison();
        let out = run(&mut e, TICK);
        assert_eq!(e.field().fault(), Some(Violation::NonFinite));
        assert!(field_bits(&e) == good, "the last committed field is kept, bit for bit");
        assert_eq!((e.field().steps(), e.ticks()), (18, 4), "the refused step does not count; the clock goes on");
        let m = e.take_meter();
        assert_eq!((m.solver_faults, m.steps_last_tick, m.voices, m.readout_faults, m.voice_faults, m.output_faults), (1, 0, 3, 0, 0, 0));
        assert!(m.field_flags & flags::FAULT != 0 && !e.field_evolving());
        assert!(out.is_finite() && out.peak() > 0.001 && out.peak() <= CEILING, "the sounding notes play on, from the frozen field");
        (e, good)
    };
    // Latched: tick after tick nothing moves and nothing more is counted. Notes play and do
    // not inject; rate, chemistry and Freeze changes do not wake the field.
    let (mut e, good) = faulted();
    let out = play(
        &mut e,
        &[
            (10, midi_on(1, 72)),
            (900, param(P::Evolution, 480.0)),
            (1700, param(P::Freeze, 1.0)),
            (2500, param(P::Freeze, 0.0)),
            (2600, param(P::Feed, 0.02)),
        ],
        6 * TICK,
    );
    let m = e.take_meter();
    assert!(field_bits(&e) == good && e.field().fault().is_some() && !e.field().pending().any());
    assert_eq!((m.solver_faults, m.steps_last_tick, m.voices, m.injections, e.field().steps()), (1, 0, 4, 3, 18));
    assert!(out.is_finite() && out.peak() <= CEILING && !e.field_evolving());
    assert_eq!((m.readout_faults, e.readouts().faults()), (0, 0), "the readout of the kept field is a good readout");

    // A new seed clears the latch on the next tick; a note between the two disturbs the new field.
    let (mut e, _) = faulted();
    play(&mut e, &[(0, param(P::Seed, 7.0)), (5, midi_on(1, 76))], TICK - 1);
    assert!(e.field().fault().is_some() && e.reseed_pending() && e.field().pending().any(), "still latched until the tick");
    run(&mut e, 1);
    let m = e.take_meter();
    assert_eq!((e.field().fault(), e.field().seed(), e.field().steps(), m.steps_last_tick), (None, 7, 6, 6));
    assert!(m.solver_faults == 1 && m.field_flags & flags::FAULT == 0 && e.field_evolving(), "the count stays; the latch is gone");
    let mut fresh = engine(FS, &v.with(P::Seed, 7.0));
    play(&mut fresh, &[(5, midi_on(1, 76))], TICK);
    assert!(same_field(&e, &fresh), "the recovered field is the new seed's field with the note's injection");
    for _ in 0..4 {
        run(&mut e, TICK);
        run(&mut fresh, TICK);
    }
    assert!(same_field(&e, &fresh) && e.field().steps() == 30, "and evolution has resumed");

    // A state load clears it, also with the seed unchanged.
    let (mut e, good) = faulted();
    e.restore(&v);
    assert!(e.field().fault().is_some() && field_bits(&e) == good);
    run(&mut e, 2 * TICK);
    let mut fresh = engine(FS, &v);
    run(&mut fresh, 2 * TICK);
    assert!(e.field().fault().is_none() && same_field(&e, &fresh) && e.take_meter().solver_faults == 1);

    // A host reset clears the latch and the count at once.
    let (mut e, _) = faulted();
    e.reset();
    assert!(e.field().fault().is_none() && same_field(&e, &engine(FS, &v)));
    run(&mut e, TICK);
    let m = e.take_meter();
    assert_eq!((m.solver_faults, m.steps_last_tick, m.field_flags & flags::FAULT, e.field().steps()), (0, 6, 0, 6));

    // A second fault after a recovery is a second count.
    let (mut e, _) = faulted();
    play(&mut e, &[(0, param(P::Seed, 8.0))], 2 * TICK);
    e.field_mut().poison();
    run(&mut e, TICK);
    assert_eq!((e.take_meter().solver_faults, e.field().fault()), (2, Some(Violation::NonFinite)));
}

#[test]
fn a_readout_fault_keeps_the_last_good_tables() {
    let v = ParamValues::default().with(P::Sustain, 1.0);
    let mut e = engine(FS, &v);
    play(
        &mut e,
        &[(0, midi_on(0, 57)), (1, param(P::Mode, 1.0)), (1, midi_on(0, 64)), (2, param(P::Mode, 2.0)), (2, midi_on(0, 45))],
        3 * TICK,
    );
    let good = bank_bits(e.readouts().target());
    assert!(good != bank_bits(e.readouts().previous()), "the readout moves from tick to tick");
    // The next analysis comes out non-finite.
    e.readouts_mut().poison();
    let out = run(&mut e, TICK);
    let m = e.take_meter();
    assert_eq!((m.readout_faults, e.readouts().faults(), m.solver_faults, m.voice_faults, m.output_faults, m.voices), (1, 1, 0, 0, 0, 3));
    assert!(bank_bits(e.readouts().target()) == good, "the refused readout is not played: the target is the last good one");
    assert!(bank_bits(e.readouts().previous()) == good, "and so is the bank the ramp starts from");
    assert!(out.is_finite() && out.peak() > 0.001 && out.peak() <= CEILING);
    assert_eq!(e.field().steps(), 24, "the field itself went on");
    // The tick after is an ordinary one.
    let held = run(&mut e, TICK);
    let m = e.take_meter();
    assert!(m.readout_faults == 1 && bank_bits(e.readouts().target()) != good, "a new readout, and no second count");
    assert!(held.is_finite() && held.peak() <= CEILING);
    // A reset starts the count over.
    e.reset();
    assert_eq!((e.readouts().faults(), e.take_meter().readout_faults), (0, 0));
}

#[test]
fn a_voice_fault_in_a_chord_costs_one_voice_through_a_residual_and_nothing_else() {
    for mode in Mode::ALL {
        let v = ParamValues::default().with(P::Mode, mode.index() as f64).with(P::Sustain, 1.0);
        let chord: Vec<(u32, EventKind)> = (0..6u8).map(|k| (0, native_on(0, 48 + 4 * k, k as i32))).collect();
        let mut e = engine(FS, &v);
        play(&mut e, &chord, 4800);
        // The next sample of voice 2 is not a number.
        e.bank_mut().poison(2);
        let out = run(&mut e, 4800);
        let m = e.take_meter();
        assert_eq!((m.voice_faults, m.voices, m.output_faults, m.solver_faults, m.residuals), (1, 5, 0, 0, 0), "{mode:?}");
        assert!(out.is_finite() && out.peak() <= CEILING && out.peak() > 0.001);
        let mut ended = Vec::new();
        e.drain_note_ends(|end| {
            ended.push((end.note_id, end.offset));
            true
        });
        assert_eq!(ended, vec![(2, 31)], "{mode:?}: only the faulted note ended, when its 32-sample fade did");
        // The other five are untouched: bit-identical to a run in which voice 2 was choked on
        // the same frame, once the fade is over. During the fade the difference is the residual:
        // the voice's last good contribution going linearly to zero.
        let mut reference = engine(FS, &v);
        play(&mut reference, &chord, 4800);
        let want = play(&mut reference, &[(0, EventKind::NoteChoke { addr: NoteAddr { channel: 0, key: 56, note_id: 2 } })], 4800);
        assert!(out.l[31..] == want.l[31..] && out.r[31..] == want.r[31..], "{mode:?}: the fault disturbed another voice");
        let residual: Vec<f32> = (0..31).map(|j| out.l[j] - want.l[j]).collect();
        if residual[0] != 0.0 {
            for (j, d) in residual.iter().enumerate() {
                let line = residual[0] * (31 - j) as f32 / 31.0;
                assert!((d - line).abs() <= 1.0e-6 + 1.0e-3 * residual[0].abs(), "{mode:?}: sample {j} of the fade: {d} vs {line}");
            }
        }
        assert!(same_field(&e, &reference), "{mode:?}: a voice fault is nothing to the field");
        // The key can be played again at once.
        play(&mut e, &[(0, native_on(0, 56, 9))], 64);
        assert_eq!(e.take_meter().voices, 6);
    }
    // The faulted note's key is still down in the ledger (a tombstone). A new press of the
    // same key must not be released by the old press's key-up.
    let mut e = engine(FS, &support::quick());
    play(&mut e, &[(0, midi_on(0, 60)), (0, midi_on(0, 64))], 4000);
    e.bank_mut().poison(0);
    run(&mut e, 100);
    let held = |e: &Engine| e.bank().voices.iter().filter(|v| !v.is_idle() && v.env.stage() != mor_core::envelope::Stage::Release).count();
    play(&mut e, &[(0, midi_on(0, 60))], 100);
    play(&mut e, &[(0, midi_off(0, 60))], 100);
    assert_eq!(held(&e), 2, "the first off belonged to the faulted press");
    play(&mut e, &[(0, midi_off(0, 60))], 100);
    assert_eq!((held(&e), e.take_meter().voice_faults), (1, 1));
}

// ------------------------------------------------------------------ instances

#[test]
fn instances_are_independent_and_can_run_on_any_thread() {
    fn performance(seed: u64) -> Timeline {
        let mut rng = Rng(seed);
        let mut t = Timeline::new();
        for k in 0..300u64 {
            t.at(k * 97, random_event(&mut rng));
        }
        t
    }
    fn render(e: &mut Engine, i: usize) -> (Stereo, Vec<u64>) {
        let (out, _) = render_with_restores(e, &mut performance(i as u64), 30_000, &[256], &[]);
        (out, field_bits(e))
    }
    // Reference renders, one after another on this thread.
    let patches: Vec<ParamValues> = {
        let mut rng = Rng(5);
        (0..8).map(|_| random_patch(&mut rng).with(P::Freeze, 0.0)).collect()
    };
    let alone: Vec<_> = patches.iter().enumerate().map(|(i, v)| render(&mut engine(FS, v), i)).collect();
    // The same eight, each on its own thread, all at once, each engine built on one thread and
    // moved to another.
    let handles: Vec<_> = patches
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let mut e = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, v).unwrap();
            std::thread::spawn(move || render(&mut e, i))
        })
        .collect();
    for (i, h) in handles.into_iter().enumerate() {
        let (out, field) = h.join().unwrap();
        assert!(out.bit_equal(&alone[i].0), "instance {i} was influenced by another instance or by its thread");
        assert!(field == alone[i].1, "instance {i}: the field too");
    }
    // An over-budget call, a fault and a reset on one instance do not touch another.
    let mut a = engine(FS, &patches[0]);
    let mut b = engine(FS, &patches[0]);
    let mut events = EventBuffer::new();
    events.push(0, midi_on(0, 60));
    let (mut l, mut r) = (vec![0.0f32; 512], vec![0.0f32; 512]);
    a.process(&events, &mut l, &mut r);
    b.process(&events, &mut l, &mut r);
    let mut flood = EventBuffer::new();
    for _ in 0..=MAX_EVENTS {
        flood.push(0, param(P::Evolution, 2.0));
    }
    assert!(a.process(&flood, &mut l, &mut r).rejected);
    a.field_mut().poison();
    a.bank_mut().poison(0);
    run(&mut a, 2 * TICK);
    assert_eq!((a.active_voices(), b.active_voices()), (0, 1));
    let mut twin = engine(FS, &patches[0]);
    twin.process(&events, &mut l, &mut r);
    run(&mut twin, 512);
    run(&mut b, 512);
    assert!(run(&mut b, 4 * TICK).bit_equal(&run(&mut twin, 4 * TICK)) && same_field(&b, &twin));
    assert_eq!((faults(&b.take_meter()), b.take_meter().rejected_calls), ((0, 0, 0, 0), 0));
}
