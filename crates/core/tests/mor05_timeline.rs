//! MOR-05 — the event timeline: exact sample offsets, the exact tick
//! schedule of the field clock, partition invariance of the audio and of
//! the field at every named rate, same-sample ordering, the zero-frame
//! flush, block-boundary cases, malformed events and the fail-closed
//! rejection of malformed calls.
//!
//! Adapted from Attractor's `at05_events.rs` (ADR 0001, provenance). What
//! is new here is the shared field: every comparison that Attractor made on
//! audio alone is also made on the committed field, bit for bit.

#[path = "support/mod.rs"]
mod support;

use mor_core::analysis::{Rng, Stereo, Timeline};
use mor_core::engine::{Engine, PrepareSpec};
use mor_core::field::solver::Chemistry;
use mor_core::field::Field;
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use mor_core::params::{Mode, ParamId as P, ParamValues, DESCRIPTORS};
use mor_core::readout::telemetry::flags;
use support::{
    ends_of, engine, field_bits, midi_off, midi_on, midi_on_v, native_on, param, play, render_with_restores, run, same_field, PARTITIONS,
    RATES,
};

const FS: f64 = 48_000.0;
/// Samples between two ticks at 48 kHz; the first tick is on sample 799.
const TICK: usize = 800;

/// A pure sine at full level: Anchor 1 leaves no field-derived signal, so
/// the output of a held note has a closed form.
fn sine_patch() -> ParamValues {
    ParamValues::default()
        .with(P::Anchor, 1.0)
        .with(P::Velocity, 0.0)
        .with(P::Attack, 2.0)
        .with(P::Decay, 2.0)
        .with(P::Sustain, 1.0)
        .with(P::OutputDb, 0.0)
}

fn first_difference(a: &Stereo, b: &Stereo) -> Option<usize> {
    (0..a.len()).find(|i| a.l[*i].to_bits() != b.l[*i].to_bits() || a.r[*i].to_bits() != b.r[*i].to_bits())
}

// ------------------------------------------------------------ the tick clock

#[test]
fn the_field_ticks_on_exactly_the_samples_the_integer_clock_names_at_every_rate() {
    for fs in RATES {
        let rate = fs as u64;
        let mut e = engine(fs, &ParamValues::default());
        assert_eq!((e.ticks(), e.samples(), e.clock().accumulator()), (0, 0, 0));
        // The k-th tick is on the first sample n with 60·(n + 1) ≥ k·fs: n = ⌈k·fs/60⌉ − 1.
        let mut pos = 0u64;
        for k in 1..=60u64 {
            let at = (k * rate).div_ceil(60) - 1;
            if k == 1 {
                assert_eq!(at, rate.div_ceil(60) - 1, "{fs}: the first tick is on sample ⌈fs/60⌉ − 1");
            }
            // The readout ramp that the previous tick started spans exactly the samples up to this one.
            run(&mut e, (at - pos) as usize - 1);
            assert!(k == 1 || !e.readouts().settled(), "{fs}: the ramp before tick {k} ended early");
            run(&mut e, 1);
            assert!(e.readouts().settled(), "{fs}: the ramp before tick {k} is not complete");
            assert_eq!((e.ticks(), e.samples()), (k - 1, at), "{fs}: tick {k} came early");
            // The default rate of 180 model-time units per second is exactly six substeps a tick.
            assert_eq!(e.field().steps(), 6 * (k - 1), "{fs}: the field moved before tick {k}");
            run(&mut e, 1);
            assert_eq!((e.ticks(), e.samples()), (k, at + 1), "{fs}: tick {k} is not on sample {at}");
            assert_eq!(e.field().steps(), 6 * k, "{fs}: tick {k} did not run its six substeps");
            assert_eq!(e.field().model_time(), 3.0 * k as f64);
            let m = e.take_meter();
            assert_eq!((m.ticks, m.steps_last_tick, m.solver_faults), (k as u32, 6, 0));
            // The tick knows the exact distance to the next one (it varies by a sample where fs/60 is not whole).
            let next = ((k + 1) * rate).div_ceil(60) - 1;
            assert_eq!(e.clock().interval() as u64, next - at, "{fs}: the interval after tick {k}");
            assert!(next - at == rate / 60 || next - at == rate / 60 + 1);
            pos = at + 1;
        }
        assert_eq!((pos, e.clock().accumulator()), (rate, 0), "{fs}: sixty ticks in exactly fs samples");
        // However the samples are cut into calls, n samples hold ⌊60·n/fs⌋ ticks.
        let mut e = engine(fs, &ParamValues::default());
        let mut rng = Rng(fs as u64);
        let mut n = 0u64;
        for _ in 0..200 {
            let len = rng.below(3000);
            run(&mut e, len as usize);
            n += len;
            assert_eq!((e.samples(), e.ticks()), (n, 60 * n / rate), "{fs}: after {n} samples");
            assert_eq!(e.clock().accumulator() as u64, 60 * n % rate);
        }
    }
}

// --------------------------------------------------------------- the offsets

#[test]
fn a_note_on_at_offset_k_starts_on_sample_k_with_the_closed_form_sine() {
    for fs in [44_100.0f64, 48_000.0] {
        let attack = (2.0e-3 * fs).round() as usize;
        for k in [0usize, 1, 63, 64, 500, 1023] {
            let mut e = engine(fs, &sine_patch());
            let out = play(&mut e, &[(k as u32, midi_on(0, 69))], 2048);
            assert!((0..=k).all(|i| out.l[i] == 0.0 && out.r[i] == 0.0), "{fs}, offset {k}: sound before the note's first sample");
            assert!(out.l[k + 1] != 0.0, "{fs}, offset {k}: the note is late");
            for j in 0..(2048 - k).min(600) {
                // A4 = 440 Hz; a linear attack from exactly 0; voice gain 1/4; Output 0 dB.
                let envelope = (j as f64 / attack as f64).min(1.0);
                let want = (std::f64::consts::TAU * 440.0 * j as f64 / fs).sin() * envelope * 0.25;
                let got = out.l[k + j] as f64;
                assert!((got - want).abs() < 2.0e-6, "{fs}, offset {k}, sample {j} of the note: {got} vs {want}");
                assert_eq!(out.l[k + j].to_bits(), out.r[k + j].to_bits(), "the sine is the same in both channels");
            }
        }
    }
}

#[test]
fn events_take_effect_on_their_own_sample_not_at_the_block_boundary() {
    let v = sine_patch();
    let frames = 8192;
    let mut reference = engine(FS, &v);
    let plain = play(&mut reference, &[(0, midi_on(0, 69))], frames);
    // (event, how many samples after its offset the output first differs).
    // A release, a new note and a bend change the sample after theirs: the release starts from
    // the value the envelope had anyway, an attack starts from exactly 0, and the phase a bend
    // moves is read before it advances. Gains and cuts act on their own sample.
    let cases: [(&str, EventKind, usize); 6] = [
        ("output automation", param(P::OutputDb, -12.0), 0),
        ("anchor automation", param(P::Anchor, 0.5), 0),
        ("all sound off", EventKind::AllSoundOff { channel: 0 }, 0),
        ("note off", midi_off(0, 69), 1),
        ("second note", midi_on(0, 76), 1),
        ("pitch bend", EventKind::PitchBend { channel: 0, value: 1.0 }, 1),
    ];
    for (name, kind, delay) in cases {
        for at in [1000usize, 1001, 2777, 4095, 4096] {
            for block in [frames, 4096, 333] {
                let mut e = engine(FS, &v);
                let mut t = Timeline::new();
                t.at(0, midi_on(0, 69)).at(at as u64, kind);
                let (got, _) = render_with_restores(&mut e, &mut t, frames, &[block], &[]);
                assert_eq!(first_difference(&got, &plain), Some(at + delay), "{name} at {at} in blocks of {block}");
            }
        }
    }
    // The exact shape of an automated gain: the one-pole smoother (20 ms) has taken j + 1 steps
    // on sample `at + j`. One step more or less would be off by a thousandth.
    let at = 2777usize;
    let mut e = engine(FS, &v);
    let got = play(&mut e, &[(0, midi_on(0, 69)), (at as u32, param(P::OutputDb, -12.0))], frames);
    let k = 1.0 - (-1.0f64 / (0.020 * FS)).exp();
    let target = 10f64.powf(-12.0 / 20.0);
    for j in 0..2000 {
        let gain = target + (1.0 - target) * (1.0 - k).powi(j as i32 + 1);
        let want = plain.l[at + j] as f64 * gain;
        assert!((got.l[at + j] as f64 - want).abs() < 1.0e-7, "sample {j} after the automation point: {} vs {want}", got.l[at + j]);
    }
    // All Sound Off is a cut on its own sample.
    let mut e = engine(FS, &v);
    let cut = play(&mut e, &[(0, midi_on(0, 69)), (1001, EventKind::AllSoundOff { channel: 0 })], 2048);
    assert!(cut.l[1000] != 0.0 && (1001..2048).all(|i| cut.l[i] == 0.0 && cut.r[i] == 0.0));
    // The last frame of a block is a valid offset.
    let mut e = engine(FS, &v);
    play(&mut e, &[(63, midi_on(0, 60))], 64);
    assert_eq!(e.active_voices(), 1);
}

#[test]
fn with_the_field_frozen_a_shifted_timeline_is_a_pure_delay_in_every_engine() {
    // A frozen field gives the same readout on every tick, so what a note sounds like depends
    // only on the time since its own events: a shift by any number of samples, whole ticks or
    // not, must move the output and change nothing.
    for mode in Mode::ALL {
        let v = ParamValues::default().with(P::Mode, mode.index() as f64).with(P::Freeze, 1.0).with(P::Release, 30.0);
        let frames = 4000usize;
        let mut base = Timeline::new();
        base.at(10, midi_on_v(0, 57, 0.9))
            .at(300, EventKind::PitchBend { channel: 0, value: 0.5 })
            .at(700, native_on(0, 64, 7))
            .at(800, EventKind::Sustain { channel: 0, down: true })
            .at(1500, midi_off(0, 57))
            .at(1600, param(P::Anchor, 0.6))
            .at(2000, param(P::OutputDb, -3.0))
            .at(2500, EventKind::Sustain { channel: 0, down: false })
            .at(3200, EventKind::NoteChoke { addr: NoteAddr { channel: 0, key: 64, note_id: 7 } });
        let (a, _) = render_with_restores(&mut engine(FS, &v), &mut base, frames, &[512], &[]);
        assert!(a.peak() > 0.01, "{mode:?}: the frozen seed field sounds");
        for shift in [1usize, 37, 511, 800, 1234] {
            let mut shifted = Timeline::new();
            for (at, kind) in base.events().to_vec() {
                shifted.at(at + shift as u64, kind);
            }
            let (b, _) = render_with_restores(&mut engine(FS, &v), &mut shifted, frames + shift, &[512], &[]);
            assert!((0..shift + 10).all(|i| b.l[i] == 0.0 && b.r[i] == 0.0), "{mode:?}: silence before the first event");
            let moved = Stereo { l: b.l[shift..].to_vec(), r: b.r[shift..].to_vec() };
            assert!(moved.bit_equal(&a), "{mode:?}: a shift of {shift} samples is not a pure delay");
        }
    }
}

// ------------------------------------------------------- partition invariance

/// A dense admissible performance of `frames` samples at `fs`: MIDI and
/// native notes on several channels on all three engines, more notes than
/// voices, bends, pedals, channel-mode messages, automation of every
/// continuous parameter, ramps, a Seed change, Freeze on and off, and one
/// state restore (returned separately: it happens between two calls).
fn performance(seed: u64, fs: f64, frames: u64) -> (Timeline, Vec<(usize, ParamValues)>) {
    let mut rng = Rng(seed);
    let mut t = Timeline::new();
    let mut id = 0i32;
    let mut at = 0u64;
    let ms = |x: f64| (x * fs / 1000.0) as u64;
    while at < frames * 4 / 5 {
        at += rng.below(ms(2.5));
        let channel = rng.below(3) as u8;
        let key = 30 + rng.below(70) as u8;
        match rng.below(24) {
            0..=6 => {
                t.note(at, ms(4.0) + rng.below(ms(120.0)), channel, key, rng.range(0.1, 1.0) as f32);
            }
            7..=11 => {
                id += 1;
                t.note_id(at, ms(4.0) + rng.below(ms(120.0)), channel, key, id, rng.range(0.1, 1.0) as f32);
            }
            12 => {
                t.at(at, EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 });
            }
            13 => {
                t.at(at, EventKind::Sustain { channel, down: rng.below(2) == 0 });
            }
            14 => {
                let kind = match rng.below(5) {
                    0 => EventKind::AllNotesOff { channel },
                    1 => EventKind::AllSoundOff { channel },
                    2 => EventKind::ResetControllers { channel },
                    3 => EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: key as i16, note_id: -1 } },
                    _ => EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel: channel as i16, key: -1, note_id: -1 } },
                };
                t.at(at, kind);
            }
            15..=17 => {
                // The engine of the next notes.
                t.param(at, P::Mode, rng.below(3) as f64);
            }
            _ => {
                // Seed, Freeze and the rate are placed deliberately below, so that the field has
                // time to grow in between and the rate stays at the cap for a while.
                let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
                if !matches!(d.id, P::Seed | P::Freeze | P::Mode | P::Evolution) {
                    t.param(at, d.id, d.to_plain(rng.unit()));
                }
            }
        }
    }
    let part = |x: f64| (frames as f64 * x) as u64;
    // Ramps of the chemistry, the rate (up to the sixteen-substep cap) and the scan geometry.
    t.ramp(part(0.05), part(0.15), ms(1.0), P::Evolution, 180.0, 480.0);
    t.ramp(part(0.10), part(0.20), ms(0.5), P::Feed, 0.035, 0.022);
    t.ramp(part(0.12), part(0.30), ms(0.25), P::ScanX, 0.1, 0.9);
    t.param(part(0.25), P::Evolution, 480.0);
    // A new seed in the middle of everything, on an arbitrary sample.
    t.param(part(0.30) + 7, P::Seed, 777.0);
    // Freeze across a few ticks, then on again and off inside one tick interval.
    t.param(part(0.45) + 3, P::Freeze, 1.0);
    t.param(part(0.55) + 11, P::Freeze, 0.0);
    t.param(part(0.58), P::Freeze, 1.0);
    t.param(part(0.58) + 5, P::Freeze, 0.0);
    // Let everything go before the end, so the tails are part of the comparison.
    for origin in [Origin::Native, Origin::Midi] {
        t.at(part(0.8), EventKind::NoteOff { origin, addr: NoteAddr::ALL });
    }
    for c in 0..3 {
        t.at(part(0.8), EventKind::Sustain { channel: c, down: false });
    }
    // A state load on an arbitrary sample while notes sound: another engine, seed and chemistry.
    let loaded = ParamValues::default()
        .with(P::Mode, 2.0)
        .with(P::Seed, 4242.0)
        .with(P::Feed, 0.030)
        .with(P::Kill, 0.057)
        .with(P::Evolution, 300.0)
        .with(P::Release, 120.0)
        .with(P::ScanPath, 2.0)
        .with(P::Width, 0.8);
    (t, vec![(part(0.65) as usize + 13, loaded)])
}

#[test]
fn audio_and_field_are_bit_identical_for_every_block_partition_at_every_named_rate() {
    for (i, fs) in RATES.iter().enumerate() {
        let frames = (*fs * 0.75) as usize;
        let v = ParamValues::default().with(P::Mode, (i % 3) as f64).with(P::Release, 120.0).with(P::Attack, 3.0);
        let (mut timeline, restores) = performance(40 + i as u64, *fs, frames as u64);
        assert!(timeline.len() > 300);
        // The reference is two calls (the restore sits between them), each far longer than the
        // block size the engine was prepared for.
        let mut e = Engine::new(PrepareSpec { sample_rate: *fs, max_block: 16 }, &v).unwrap();
        let (reference, log) = render_with_restores(&mut e, &mut timeline, frames, &[frames], &restores);
        let reference_ends = ends_of(&log);
        let reference_field = field_bits(&e);
        let reference_clock = (e.ticks(), e.samples(), *e.clock(), e.field().steps());
        assert_eq!(e.samples(), frames as u64);
        assert!(reference.peak() > 0.01 && reference_ends.len() > 10, "{fs}: the performance sounds and notes end");
        assert_eq!(
            (log.last.solver_faults, log.last.readout_faults, log.last.voice_faults, log.last.output_faults, log.last.rejected_calls),
            (0, 0, 0, 0, 0)
        );
        assert_eq!(log.last.malformed_events, 0);
        assert!(log.last.steals > 0, "{fs}: the performance steals voices");
        assert!(log.last.injections > 20, "{fs}: notes disturbed the field");
        assert_eq!(e.field().seed(), 4242, "{fs}: the field grew from the restored seed");
        assert!(*e.values() != restores[0].1 && e.values().seed() == 4242, "{fs}: automation went on after the load");

        // What the performance exercised, seen through the meters of a run in small blocks.
        let mut probe = engine(*fs, &v);
        let (small, probe_log) = render_with_restores(&mut probe, &mut timeline, frames, &[64], &restores);
        let seen = |f: &dyn Fn(&mor_core::engine::Meter) -> bool| probe_log.meters.iter().any(f);
        assert!(seen(&|m| m.scan_voices > 0) && seen(&|m| m.spectrum_voices > 0) && seen(&|m| m.colony_voices > 0), "{fs}: three engines");
        assert!(seen(&|m| m.voices == 8) && seen(&|m| m.residuals > 0), "{fs}: full polyphony and residual fades");
        assert!(seen(&|m| m.steps_last_tick == 16), "{fs}: a tick at the sixteen-substep cap");
        assert!(seen(&|m| m.field_flags & flags::FROZEN != 0), "{fs}: frozen ticks");
        assert!(probe_log.meters.iter().all(|m| m.steps_last_tick <= 16));
        assert!(small.bit_equal(&reference), "{fs} Hz, blocks of 64: the audio differs");

        let mut rng = Rng(7 + i as u64);
        let random: Vec<usize> = (0..97).map(|_| 1 + rng.below(1500) as usize).collect();
        let mut partitions: Vec<Vec<usize>> = PARTITIONS.iter().map(|n| vec![*n]).collect();
        partitions.push(random);
        partitions.push(vec![1, 5, 64, 3, 480, 2, 31, 1000]);
        for partition in &partitions {
            let name = &partition[..partition.len().min(8)];
            let mut e = engine(*fs, &v);
            let (got, log) = render_with_restores(&mut e, &mut timeline, frames, partition, &restores);
            assert!(got.bit_equal(&reference), "{fs} Hz, partition {name:?}: the audio differs");
            assert!(field_bits(&e) == reference_field, "{fs} Hz, partition {name:?}: the final field differs");
            assert_eq!((e.ticks(), e.samples(), *e.clock(), e.field().steps()), reference_clock, "{fs} Hz, partition {name:?}: the clock");
            assert_eq!(ends_of(&log), reference_ends, "{fs} Hz, partition {name:?}: note ends differ");
            assert_eq!(log.last.injections, probe_log.last.injections);
        }
    }
}

// ------------------------------------------------------- same-sample ordering

/// One call of 64 frames with `events` all on frame 5.
fn on_frame_five(v: &ParamValues, events: &[EventKind]) -> Engine {
    let mut e = engine(FS, v);
    let list: Vec<(u32, EventKind)> = events.iter().map(|k| (5, *k)).collect();
    play(&mut e, &list, 64);
    e
}

#[test]
fn events_on_one_frame_apply_in_buffer_order() {
    let v = ParamValues::default();
    let colony = param(P::Mode, 2.0);
    let on = midi_on(0, 60);
    // Automation before the note on the same frame: the note is latched to the new engine.
    let e = on_frame_five(&v, &[colony, on]);
    assert_eq!(e.bank().voices[0].mode, Mode::Colony);
    // The note first: it keeps what was there; the patch has changed for the next note.
    let e = on_frame_five(&v, &[on, colony]);
    assert_eq!((e.bank().voices[0].mode, e.values().mode()), (Mode::Scan, Mode::Colony));
    // Two values of one parameter: the later one stands.
    let e = on_frame_five(&v, &[param(P::Width, 0.1), param(P::Width, 0.9)]);
    assert_eq!(e.values().get(P::Width), 0.9);
    // Injection is read at the note-on: a later change on the same frame does not reach back.
    let early = on_frame_five(&v, &[param(P::Injection, 1.0), on]);
    let late = on_frame_five(&v, &[on, param(P::Injection, 1.0)]);
    let (marks, count) = early.field().pending().marks();
    assert_eq!((count, marks[0].amount), (1, 1.0));
    assert_eq!(late.field().pending().marks().0[0].amount, 0.35);
    // On then off on one frame: pressed and let go, released from amplitude 0, so it ended there.
    let mut e = on_frame_five(&v, &[on, midi_off(0, 60)]);
    assert_eq!(e.active_voices(), 0);
    let mut ended = Vec::new();
    e.drain_note_ends(|end| {
        ended.push((end.offset, end.key));
        true
    });
    assert_eq!(ended, vec![(5, 60)]);
    assert!(e.field().pending().any(), "the note was admitted: it still disturbs the field");
    // Off then on: the off has nothing to end, the note sounds.
    assert_eq!(on_frame_five(&v, &[midi_off(0, 60), on]).active_voices(), 1);
}

#[test]
fn a_seed_change_discards_the_injections_before_it_and_keeps_the_ones_after_it() {
    let v = ParamValues::default();
    let on = midi_on(0, 60);
    let seed = param(P::Seed, 5.0);
    let after_tick = |events: &[(u32, EventKind)], v: &ParamValues| -> Engine {
        let mut e = engine(FS, v);
        play(&mut e, events, TICK - 1);
        assert_eq!(e.ticks(), 0);
        e
    };
    // Seed, then the note, on one frame: the note's injection waits for the new field.
    let mut a = after_tick(&[(5, seed), (5, on)], &v);
    assert!(a.reseed_pending() && a.field().pending().any() && a.field().seed() == 2026, "nothing happens to the field before the tick");
    // The note, then Seed: the injection belonged to the field that is being replaced.
    let mut b = after_tick(&[(5, on), (5, seed)], &v);
    assert!(b.reseed_pending() && !b.field().pending().any());
    // Engines built to the two expected results: prepared with seed 5, with and without the note.
    let mut with_note = after_tick(&[(5, on)], &v.with(P::Seed, 5.0));
    let mut without = after_tick(&[], &v.with(P::Seed, 5.0));
    for e in [&mut a, &mut b, &mut with_note, &mut without] {
        run(e, 1);
        assert_eq!((e.ticks(), e.field().seed(), e.reseed_pending(), e.field().steps()), (1, 5, false, 6));
    }
    assert!(same_field(&a, &with_note), "seed then note: the new field carries the note's injection");
    assert!(same_field(&b, &without), "note then seed: the injection is gone");
    assert!(!same_field(&a, &b), "the two orders differ");
    // The same result from the field's own parts, in the order of TDD §6: the newest seed, the
    // surviving injection, then the tick's six substeps.
    let mut f = Field::new(5);
    f.inject(60, 1.0, 0.35, 4, 0);
    assert!(f.apply_pending());
    let chemistry = Chemistry::new(0.035, 0.060, 0.16, 0.5);
    for _ in 0..6 {
        f.step(&chemistry).unwrap();
    }
    assert!(a.field().u() == f.u() && a.field().v() == f.v(), "reseed, inject, step: in that order");
    // The tick after: both keep evolving like their references.
    for e in [&mut a, &mut b, &mut with_note, &mut without] {
        run(e, 3 * TICK);
    }
    assert!(same_field(&a, &with_note) && same_field(&b, &without));

    // Several seeds on one frame: each discards what came before it; the last one is the field.
    let mut c = after_tick(&[(9, seed), (9, midi_on(0, 48)), (9, param(P::Seed, 6.0)), (9, midi_on(0, 64))], &v);
    let mut want = after_tick(&[(9, midi_on(0, 64))], &v.with(P::Seed, 6.0));
    run(&mut c, 1);
    run(&mut want, 1);
    assert!(c.field().seed() == 6 && same_field(&c, &want));
    // A Seed event that names the current seed is not a change: nothing is discarded or reset.
    let mut d = after_tick(&[(5, on), (5, param(P::Seed, 2026.0))], &v);
    assert!(!d.reseed_pending() && d.field().pending().any());
    let mut plain = after_tick(&[(5, on)], &v);
    run(&mut d, 1);
    run(&mut plain, 1);
    assert!(same_field(&d, &plain));
}

#[test]
fn freeze_discards_pending_injections_and_ignores_notes_whatever_the_order_on_a_frame() {
    let v = ParamValues::default();
    let on = midi_on(0, 60);
    let (freeze, thaw) = (param(P::Freeze, 1.0), param(P::Freeze, 0.0));
    let tick_with = |events: &[EventKind]| -> Engine {
        let mut e = engine(FS, &v);
        let list: Vec<(u32, EventKind)> = events.iter().map(|k| (5, *k)).collect();
        play(&mut e, &list, TICK);
        assert_eq!(e.ticks(), 1);
        e
    };
    let untouched = tick_with(&[]);
    let injected = tick_with(&[on]);
    assert!(!same_field(&untouched, &injected), "an ordinary note disturbs the field");
    // Frozen on the same frame, before or after the note: the note plays, the field never hears of it.
    for (name, events) in
        [("note, freeze, thaw", [on, freeze, thaw]), ("freeze, note, thaw", [freeze, on, thaw]), ("freeze, thaw, note", [freeze, thaw, on])]
    {
        let e = tick_with(&events);
        assert_eq!(e.active_voices(), 1, "{name}");
        let want = if name == "freeze, thaw, note" { &injected } else { &untouched };
        assert!(same_field(&e, want), "{name}");
        assert_eq!(e.field().steps(), 6, "{name}: thawed before the tick, so the tick ran");
    }
    // Still frozen at the tick: no chemistry and no injection.
    let frozen = tick_with(&[on, freeze]);
    assert_eq!((frozen.field().steps(), frozen.field().pending().any()), (0, false));
    assert!(same_field(&frozen, &engine(FS, &v)), "a frozen tick leaves the seed field as it was");
}

// ------------------------------------------------------------------- the flush

#[test]
fn a_zero_frame_call_is_a_parameter_flush_and_nothing_else() {
    let v = patch_with_release();
    let mut flushed = engine(FS, &v);
    let mut direct = engine(FS, &v);
    let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    let (mut l2, mut r2) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    let mut b = EventBuffer::new();
    b.push(0, midi_on(0, 57));
    flushed.process(&b, &mut l[..1000], &mut r[..1000]);
    direct.process(&b, &mut l2[..1000], &mut r2[..1000]);
    let before = (flushed.samples(), flushed.ticks(), *flushed.clock(), field_bits(&flushed));
    // A flush between two blocks: automation in order (the last value of a parameter wins), with
    // a note-on, a pedal and a bend in it that must be ignored.
    b.clear();
    b.push(0, param(P::Width, 0.1));
    b.push(0, midi_on(0, 90));
    b.push(7, param(P::Width, 1.0));
    b.push(7, EventKind::Sustain { channel: 0, down: true });
    b.push(8, EventKind::PitchBend { channel: 0, value: 1.0 });
    b.push(9, param(P::OutputDb, 3.0));
    b.push(9, param(P::Mode, 2.0));
    let status = flushed.process(&b, &mut [], &mut []);
    assert!(!status.rejected && status.silent);
    assert_eq!(
        (flushed.values().get(P::Width), flushed.values().get(P::OutputDb), flushed.values().mode()),
        (1.0, 3.0, Mode::Colony),
        "visible to a state query at once"
    );
    assert_eq!(flushed.active_voices(), 1, "no note was started by the flush");
    assert!(!flushed.bank().sustain_down(0) && flushed.bank().held_notes() == 1);
    assert_eq!(flushed.take_meter().flush_ignored, 3, "the note-on, the pedal and the bend were ignored, and that is counted");
    assert!(
        (flushed.samples(), flushed.ticks(), *flushed.clock(), field_bits(&flushed)) == before,
        "no time passed: not a sample, not a tick, not a cell"
    );
    // The same values as ordinary automation on the first frame of the next block.
    b.clear();
    flushed.process(&b, &mut l[1000..], &mut r[1000..]);
    b.push(0, param(P::Width, 1.0));
    b.push(0, param(P::OutputDb, 3.0));
    b.push(0, param(P::Mode, 2.0));
    direct.process(&b, &mut l2[1000..], &mut r2[1000..]);
    assert!(l == l2 && r == r2, "a flush is the automation at the next rendered frame");
    assert!(same_field(&flushed, &direct));
    // A Seed in a flush schedules the reseed for the next tick; Freeze in a flush forgets the pending injection.
    let mut e = engine(FS, &v);
    play(&mut e, &[(0, midi_on(0, 60))], 100);
    assert!(e.field().pending().any());
    let seed_field = field_bits(&e);
    b.clear();
    b.push(0, param(P::Seed, 9.0));
    e.process(&b, &mut [], &mut []);
    assert!(e.reseed_pending() && !e.field().pending().any() && field_bits(&e) == seed_field && e.samples() == 100);
    run(&mut e, TICK - 100);
    assert_eq!((e.field().seed(), e.reseed_pending()), (9, false));
    play(&mut e, &[(0, midi_on(0, 62))], 10);
    b.clear();
    b.push(0, param(P::Freeze, 1.0));
    e.process(&b, &mut [], &mut []);
    assert!(!e.field().pending().any() && e.values().frozen());
    // A flush of nothing is nothing.
    b.clear();
    let before = (*e.values(), e.samples());
    assert!(!e.process(&b, &mut [], &mut []).rejected);
    assert_eq!((*e.values(), e.samples()), before);
}

fn patch_with_release() -> ParamValues {
    ParamValues::default().with(P::Release, 50.0)
}

// ------------------------------------------------------------ block boundaries

#[test]
fn an_offset_equal_to_the_block_length_is_offset_zero_of_the_next_call() {
    let v = ParamValues::default();
    let two_calls = |at_end: bool| -> (Stereo, Vec<u32>, Engine) {
        let mut e = engine(FS, &v);
        let mut b = EventBuffer::new();
        let mut out = Stereo::silence(1024);
        b.push(0, EventKind::note_on(0, 60, 7, 1.0).unwrap());
        let edge = [
            EventKind::note_on(0, 67, 8, 1.0).unwrap(),
            EventKind::note_choke(0, 60, 7).unwrap(),
            param(P::Seed, 31.0),
            EventKind::note_on(0, 72, 9, 0.5).unwrap(),
        ];
        if at_end {
            for k in edge {
                b.push(256, k);
            }
        }
        assert!(!e.process(&b, &mut out.l[..256], &mut out.r[..256]).rejected, "an offset at the block length is admitted");
        assert_eq!(e.samples(), 256);
        let mut ends = Vec::new();
        e.drain_note_ends(|end| {
            ends.push(end.offset);
            true
        });
        b.clear();
        if !at_end {
            for k in edge {
                b.push(0, k);
            }
        }
        e.process(&b, &mut out.l[256..], &mut out.r[256..]);
        e.drain_note_ends(|end| {
            ends.push(256 + end.offset);
            true
        });
        (out, ends, e)
    };
    let (at_end, ends_at_end, a) = two_calls(true);
    let (at_start, ends_at_start, b) = two_calls(false);
    assert!(at_end.bit_equal(&at_start), "offset == frames is offset 0 of the next call");
    assert!(at_end.peak() > 0.0);
    assert!(same_field(&a, &b) && a.field().seed() == 31, "and the field agrees: the reseed and the last note's injection");
    assert_eq!(
        (ends_at_end, ends_at_start),
        (vec![255], vec![256]),
        "an end at the block's edge is stamped inside the block it was reported in"
    );
}

#[test]
fn reseed_and_freeze_on_block_boundaries_and_on_tick_samples() {
    let v = ParamValues::default().with(P::Evolution, 100.0);
    // 100 model-time units per second is 3⅓ substeps a tick: 3, 3, 4, …, and the credit carries.
    let last_tick = (TICK - 1) as u32;
    // A Seed event on the very sample of a tick is applied before that tick: the tick reseeds.
    let mut e = engine(FS, &v);
    play(&mut e, &[(last_tick, param(P::Seed, 3.0))], TICK);
    assert_eq!((e.field().seed(), e.reseed_pending(), e.field().steps()), (3, false, 3));
    // One sample later it waits a whole tick interval.
    let mut e = engine(FS, &v);
    play(&mut e, &[(TICK as u32, param(P::Seed, 3.0))], 2 * TICK - 1);
    assert_eq!((e.field().seed(), e.reseed_pending(), e.field().steps(), e.ticks()), (2026, true, 3, 1));
    let credit = e.clock().credit();
    assert!(credit > 0.3 && credit < 0.34, "a third of a substep is carried: {credit}");
    run(&mut e, 1);
    assert_eq!((e.field().seed(), e.reseed_pending(), e.field().steps(), e.ticks()), (3, false, 3, 2));
    assert!(e.clock().credit() > 0.3 && e.clock().credit() < 0.34, "a reseed starts the credit over: this is one tick's third again");

    // Freeze on a tick sample: that tick runs no chemistry. One sample later: the tick has run.
    let mut e = engine(FS, &v);
    play(&mut e, &[(last_tick, param(P::Freeze, 1.0))], TICK);
    assert_eq!((e.field().steps(), e.ticks(), e.take_meter().steps_last_tick), (0, 1, 0));
    assert_eq!(e.clock().credit(), 0.0, "a frozen tick earns no credit");
    let mut e = engine(FS, &v);
    play(&mut e, &[(TICK as u32, param(P::Freeze, 1.0))], TICK + 1);
    assert_eq!(e.field().steps(), 3);
    let (credit, frozen_field) = (e.clock().credit(), field_bits(&e));
    // Frozen for three ticks: nothing moves, nothing is owed.
    run(&mut e, 3 * TICK);
    assert_eq!((e.ticks(), e.field().steps(), e.clock().credit()), (4, 3, credit), "the fractional credit is kept, and only that");
    assert!(field_bits(&e) == frozen_field);
    assert!(e.take_meter().field_flags & flags::FROZEN != 0);
    // The frozen field was measured once more, so the ramp runs between two equal readouts:
    // nothing moves under a held note and no Colony tile is re-excited.
    let (previous, target) = (e.readouts().previous(), e.readouts().target());
    assert!(previous.tiles == target.tiles, "the readout of a frozen field still ramps");
    assert!((0..7).all(|m| previous.scan[0].mip(m) == target.scan[0].mip(m) && previous.spectrum[1].mip(m) == target.spectrum[1].mip(m)));
    assert!(e.readouts().measured().tile_delta.iter().all(|d| *d == 0.0) && e.readouts().excitation().is_none());
    // Thawed on the sample of the next tick: that tick runs, with one tick's worth of steps and no catch-up.
    play(&mut e, &[((TICK - 2) as u32, param(P::Freeze, 0.0))], TICK - 1);
    assert_eq!((e.ticks(), e.field().steps()), (5, 6), "3⅓ + ⅓ carried: three substeps, not the twelve that were skipped");
    run(&mut e, TICK);
    assert_eq!((e.ticks(), e.field().steps()), (6, 10), "the carried thirds add up to the fourth substep here");

    // The same events delivered at a block start, in the middle of a block and at a block's end
    // (offset == length) give the same audio and the same field.
    let mut t = Timeline::new();
    t.at(100, midi_on(0, 57))
        .param(800, P::Seed, 11.0)
        .at(900, midi_on(1, 64))
        .param(1600, P::Freeze, 1.0)
        .at(1700, midi_on(2, 70))
        .param(3199, P::Freeze, 0.0)
        .param(3200, P::Seed, 12.0)
        .param(3200, P::Mode, 1.0)
        .at(3200, midi_on(0, 45));
    let mut reference = engine(FS, &v);
    let (want, _) = render_with_restores(&mut reference, &mut t, 6400, &[6400], &[]);
    for partition in [vec![800usize], vec![100, 700], vec![799, 1], vec![1600], vec![3200], vec![3199, 1, 3200], vec![801, 799]] {
        let mut e = engine(FS, &v);
        let (got, _) = render_with_restores(&mut e, &mut t, 6400, &partition, &[]);
        assert!(got.bit_equal(&want) && same_field(&e, &reference), "partition {partition:?}");
        assert_eq!(e.field().seed(), 12);
    }
    // Events handed over one call early, as offset == length, are the same timeline too.
    let mut e = engine(FS, &v);
    let mut out = Stereo::silence(6400);
    let mut b = EventBuffer::new();
    let events = t.events().to_vec();
    for block in 0..8usize {
        b.clear();
        for (at, kind) in events.iter().filter(|(at, _)| (*at as usize).div_ceil(800).max(1) - 1 == block) {
            b.push((*at as usize - block * 800) as u32, *kind);
        }
        assert!(!e.process(&b, &mut out.l[block * 800..(block + 1) * 800], &mut out.r[block * 800..(block + 1) * 800]).rejected);
    }
    assert!(out.bit_equal(&want) && same_field(&e, &reference), "events at the end of the previous block");
}

// -------------------------------------------------- malformed events and calls

#[test]
fn malformed_single_events_are_dropped_and_counted_without_rejecting_the_call() {
    let v = ParamValues::default();
    let mut e = engine(FS, &v);
    let mut clean = engine(FS, &v);
    let mut b = EventBuffer::new();
    b.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 16, key: 60, note_id: -1, velocity: 1.0 });
    b.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 128, note_id: -1, velocity: 1.0 });
    b.push(0, EventKind::NoteOn { origin: Origin::Native, channel: 0, key: 60, note_id: -5, velocity: 1.0 });
    b.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: -1, velocity: f32::NAN });
    b.push(1, EventKind::PitchBend { channel: 0, value: f32::INFINITY });
    b.push(1, EventKind::Sustain { channel: 200, down: true });
    b.push(2, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr { channel: 99, key: 3, note_id: -1 } });
    b.push(2, EventKind::NoteChoke { addr: NoteAddr { channel: 0, key: 300, note_id: -1 } });
    b.push(2, param(P::Evolution, 1.0e9));
    b.push(3, midi_on(0, 62));
    b.push_checked(4, EventKind::note_on(0, 300, -1, 1.0));
    b.push_checked(4, EventKind::param(P::Width, f64::INFINITY));
    b.count_malformed();
    let mut out = Stereo::silence(1024);
    let status = e.process(&b, &mut out.l, &mut out.r);
    assert!(!status.rejected, "bad events do not make a bad call");
    assert_eq!(e.active_voices(), 1, "the one good note plays");
    assert_eq!(e.bank().voices[0].key, 62);
    assert_eq!(e.values().get(P::Evolution), 480.0, "finite out-of-range automation is clamped, not dropped");
    let m = e.take_meter();
    assert_eq!(m.malformed_events, 8 + 3, "eight malformed events in the buffer, three counted while filling it");
    assert_eq!((m.rejected_calls, m.injections), (0, 1), "only the good note disturbed the field");
    assert!(out.is_finite() && out.peak() > 0.0);
    // The same call without the malformed events is the same audio and the same field.
    let want = play(&mut clean, &[(2, param(P::Evolution, 480.0)), (3, midi_on(0, 62))], 1024);
    assert!(out.bit_equal(&want) && same_field(&e, &clean), "a dropped event leaves no trace");
    // Automation that is not a number changes nothing: no value, no reseed, no glide.
    let before = *e.values();
    let nan = [
        (0u32, param(P::Evolution, f64::NAN)),
        (1, param(P::Seed, f64::INFINITY)),
        (2, param(P::Freeze, f64::NEG_INFINITY)),
        (3, param(P::Mode, f64::NAN)),
        (4, param(P::OutputDb, f64::NAN)),
    ];
    let (got, want) = (play(&mut e, &nan, 2048), run(&mut clean, 2048));
    assert_eq!((*e.values(), e.reseed_pending(), e.values().frozen()), (before, false, false));
    assert!(got.bit_equal(&want) && same_field(&e, &clean) && e.take_meter().rejected_calls == 0);
}

/// Two notes, a pedal and a bend, in a call of `frames` frames. The note at
/// `late` (if any) is still a pending injection when the call returns.
fn prelude(e: &mut Engine, frames: usize, late: Option<u32>) {
    let mut events = vec![
        (0, EventKind::note_on(0, 60, 1, 1.0).unwrap()),
        (0, EventKind::note_on(1, 64, 2, 1.0).unwrap()),
        (0, EventKind::Sustain { channel: 0, down: true }),
        (0, EventKind::PitchBend { channel: 1, value: 1.0 }),
    ];
    if let Some(at) = late {
        events.push((at, EventKind::note_on(2, 40, 3, 1.0).unwrap()));
    }
    play(e, &events, frames);
    e.drain_note_ends(|_| true);
    assert_eq!(e.active_voices(), 2 + late.is_some() as usize);
    assert!(e.bank().sustain_down(0) && !e.controls_settled());
}

type Fill = Box<dyn Fn(&mut EventBuffer)>;

fn bad_calls() -> Vec<(&'static str, Fill)> {
    vec![
        (
            "offsets that go backwards",
            Box::new(|b| {
                b.push(10, param(P::Width, 1.0));
                b.push(9, param(P::Evolution, 4.0));
            }),
        ),
        (
            "an offset past the block length",
            Box::new(|b| {
                b.push(3, param(P::Width, 1.0));
                b.push(1025, param(P::Seed, 4.0));
            }),
        ),
        ("an offset far outside", Box::new(|b| b.push(u32::MAX, param(P::Width, 1.0)))),
        (
            "more events than the budget",
            Box::new(|b| {
                b.push(0, param(P::Seed, 99.0));
                b.push(0, midi_on(5, 80));
                for _ in 0..MAX_EVENTS - 1 {
                    b.push(0, param(P::Width, 1.0));
                }
            }),
        ),
    ]
}

#[test]
fn a_malformed_call_is_rejected_as_a_whole_and_the_field_keeps_its_place_on_the_timeline() {
    let v = ParamValues::default();
    for (name, fill) in bad_calls().iter() {
        // Before the first tick: the prelude's injections are still pending when the bad call comes.
        let mut e = engine(FS, &v);
        prelude(&mut e, 512, None);
        assert!(e.field().pending().any() && e.ticks() == 0);
        let mut b = EventBuffer::new();
        fill(&mut b);
        let (mut l, mut r) = (vec![0.5f32; 1024], vec![0.5f32; 1024]);
        let status = e.process(&b, &mut l, &mut r);
        assert!(status.rejected && status.silent, "{name}");
        assert!(l.iter().chain(r.iter()).all(|x| x.to_bits() == 0), "{name}: the output is exact silence, whatever the buffers held");
        assert_eq!(*e.values(), v, "{name}: none of the call's automation was applied");
        assert!(!e.reseed_pending(), "{name}: nor its Seed");
        assert_eq!(
            (e.active_voices(), e.bank().active_residuals(), e.bank().held_notes(), e.bank().sustain_down(0)),
            (0, 0, 0, false),
            "{name}: notes and pedals are dropped"
        );
        assert!(e.controls_settled(), "{name}: the bend is back at centre, at once");
        assert!(!e.field().pending().any(), "{name}: the pending injection is forgotten");
        let mut ended = Vec::new();
        e.drain_note_ends(|end| {
            ended.push(end.note_id);
            true
        });
        ended.sort();
        assert_eq!(ended, vec![1, 2], "{name}: the dropped notes are reported as ended");
        let m = e.take_meter();
        assert_eq!((m.rejected_calls, m.solver_faults, m.voices, m.residuals), (1, 0, 0, 0), "{name}");
        // The clock ran for the call's frames, and the tick inside them ran without the
        // discarded injection: the field is the field of an engine that never saw an event.
        let mut untouched = engine(FS, &v);
        run(&mut untouched, 512 + 1024);
        assert_eq!((e.samples(), e.ticks(), *e.clock()), (1536, 1, *untouched.clock()), "{name}: the clock advanced by the call's frames");
        assert_eq!(e.field().steps(), 6, "{name}: the tick inside the rejected call ran");
        assert!(same_field(&e, &untouched), "{name}: the committed field is the eventless field");
        // The next valid call is an ordinary one, and nothing of what was dropped leaks into it:
        // bit for bit the call of the engine that never played.
        let next = [(17u32, EventKind::note_on(1, 67, 9, 0.8).unwrap())];
        let (got, want) = (play(&mut e, &next, 2048), play(&mut untouched, &next, 2048));
        assert!(got.peak() > 0.001 && (0..=17).all(|i| got.l[i] == 0.0), "{name}: the next call sounds, from its note on");
        assert!(got.bit_equal(&want), "{name}: bend, pedal or a residual leaked into the next call");
        assert!(same_field(&e, &untouched));
        assert_eq!((e.active_voices(), e.take_meter().rejected_calls), (1, 1), "{name}");

        // After a tick: the injections of the first two notes are in the committed field and stay
        // there; the late note's is pending and goes.
        let mut e = engine(FS, &v);
        prelude(&mut e, 1024, Some(900));
        assert!(e.field().pending().any() && e.ticks() == 1);
        let mut b = EventBuffer::new();
        fill(&mut b);
        assert!(e.process(&b, &mut l, &mut r).rejected, "{name}");
        // Same notes, no late one, then the same frames with no events at all.
        let mut same_frames = engine(FS, &v);
        prelude(&mut same_frames, 1024, None);
        run(&mut same_frames, 1024);
        assert_eq!((e.samples(), e.ticks(), *e.clock()), (2048, 2, *same_frames.clock()), "{name}");
        assert!(same_field(&e, &same_frames), "{name}: the committed injections stay, the pending one is discarded");
        // Had the late note's injection survived, the field would be another one.
        let mut with_late = engine(FS, &v);
        prelude(&mut with_late, 1024, Some(900));
        run(&mut with_late, 1024);
        assert!(!same_field(&e, &with_late), "{name}: the comparison can tell");
    }
}

#[test]
fn a_rejected_zero_frame_call_drops_the_notes_and_no_time_passes() {
    let v = ParamValues::default();
    let mut e = engine(FS, &v);
    prelude(&mut e, 512, None);
    let field = field_bits(&e);
    let mut b = EventBuffer::new();
    for _ in 0..=MAX_EVENTS {
        b.push(0, param(P::Width, 1.0));
    }
    assert!(b.overflowed());
    let status = e.process(&b, &mut [], &mut []);
    assert!(status.rejected && status.silent);
    assert_eq!((*e.values(), e.active_voices(), e.bank().held_notes()), (v, 0, 0));
    assert!(!e.field().pending().any() && e.controls_settled());
    assert!((e.samples(), e.ticks()) == (512, 0) && field_bits(&e) == field, "a flush is not time");
    assert_eq!(e.take_meter().rejected_calls, 1);
    // Exactly the budget is not an overflow.
    let mut b = EventBuffer::new();
    for _ in 0..MAX_EVENTS {
        b.push(0, param(P::Width, 0.9));
    }
    assert!(!b.overflowed());
    let (mut l, mut r) = ([0.0f32; 64], [0.0f32; 64]);
    assert!(!e.process(&b, &mut l, &mut r).rejected);
    assert_eq!(e.values().get(P::Width), 0.9);
    // Channels of different length: the shorter one is the call.
    let (mut l, mut r) = ([0.5f32; 64], [0.5f32; 48]);
    let before = e.samples();
    e.process(&EventBuffer::new(), &mut l, &mut r);
    assert_eq!(e.samples(), before + 48);
}

#[test]
fn a_call_far_longer_than_the_prepared_block_is_an_ordinary_call() {
    for fs in [44_100.0, 192_000.0] {
        let v = ParamValues::default().with(P::Evolution, 480.0);
        let frames = 60_000usize;
        let mut t = Timeline::new();
        for k in 0..12u64 {
            t.param(k * 4000, P::Mode, (k % 3) as f64);
            t.note(k * 4000 + 1, 9000, (k % 4) as u8, 36 + 5 * k as u8, 0.9);
            t.at(k * 4000 + 2000, EventKind::PitchBend { channel: (k % 4) as u8, value: 0.25 * (k % 5) as f32 - 0.5 });
        }
        let mut small = Engine::new(PrepareSpec { sample_rate: fs, max_block: 1 }, &v).unwrap();
        let (one_call, _) = render_with_restores(&mut small, &mut t, frames, &[frames], &[]);
        let mut usual = Engine::new(PrepareSpec { sample_rate: fs, max_block: 4096 }, &v).unwrap();
        let (blocks, log) = render_with_restores(&mut usual, &mut t, frames, &[64], &[]);
        assert!(one_call.bit_equal(&blocks) && same_field(&small, &usual), "{fs}: one call of {frames} frames prepared for 1");
        assert!(one_call.peak() > 0.01 && log.last.steals > 0);
        assert_eq!((small.ticks(), small.samples()), (usual.ticks(), frames as u64));
    }
}
