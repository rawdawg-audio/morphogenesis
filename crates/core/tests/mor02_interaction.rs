//! MOR-02: playing the field (TDD §4.1, §6).
//!
//! The injection kernel against a brute-force reference, mass preservation,
//! composition of simultaneous notes, radius, velocity, zero and Freeze,
//! the tick the transfer lands on, the chronological rules for Seed, state
//! load and reset, what must never inject, and the point of the instrument:
//! notes change the shared field, so a later note sounds different than it
//! would have without them.

mod common;

use common::{Chem, Grid};
use mor_core::analysis::{render_into, Stereo, Timeline};
use mor_core::engine::{Engine, PrepareSpec};
use mor_core::field::injection::{key_position, Pending, MARKS};
use mor_core::field::{Field, CELLS, DT, N};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use mor_core::params::{ParamId as P, ParamValues};

const FS: f64 = 48_000.0;
/// The first field tick at 48 kHz happens on this sample (60·800 reaches 48 000).
const FIRST_TICK: usize = 799;

fn engine(values: &ParamValues) -> Engine {
    Engine::new(PrepareSpec { sample_rate: FS, max_block: 1024 }, values).unwrap()
}

fn run(e: &mut Engine, t: &mut Timeline, frames: usize) -> Stereo {
    render_into(e, t, frames, &[256]).0
}

fn note_on(key: u8, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Midi, channel: 0, key, note_id: -1, velocity }
}

fn max_abs(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b.iter()).map(|(x, y)| (x - y).abs()).fold(0.0, f64::max)
}

const DEFAULT_CHEM: Chem = Chem { f: 0.035, k: 0.060, du: 0.16, dv: 0.08 };

/// What the first tick of the default patch must leave behind, from the
/// independent reference: the seed field, the notes' transfer, six substeps
/// (180 model-time units per second is 3 per tick, dt = ½).
fn reference_after_first_tick(seed: u16, notes: &[(u8, f64)], amount: f64, radius: f64) -> Grid {
    let mut g = common::initial_field(seed, N);
    let mut p = vec![0.0; CELLS];
    for (key, velocity) in notes {
        let alpha = common::injection_alpha(*key, *velocity, amount, radius, N);
        for i in 0..CELLS {
            p[i] = 1.0 - (1.0 - p[i]) * (1.0 - alpha[i]);
        }
    }
    for i in 0..CELLS {
        let d = p[i] * g.u[i];
        g.u[i] -= d;
        g.v[i] += d;
    }
    for _ in 0..6 {
        g = common::split_step(&g, &DEFAULT_CHEM, DT);
    }
    g
}

fn assert_field(e: &Engine, want: &Grid, what: &str) {
    let (du, dv) = (max_abs(e.field().u(), &want.u), max_abs(e.field().v(), &want.v));
    assert!(du < 1e-12 && dv < 1e-12, "{what}: field differs from the reference by {du:e} / {dv:e}");
}

#[test]
fn every_key_has_its_place() {
    for key in 0..=127u8 {
        let (x, y) = key_position(key);
        let want = common::key_position(key, N);
        assert!((x - want.0).abs() < 1e-12 && (y - want.1).abs() < 1e-12, "key {key}");
        assert!(x > 0.0 && x < N as f64 && y > 0.0 && y < N as f64);
    }
    // The pitch class moves along x, the octave along y.
    assert_eq!(key_position(0), (64.0 * 0.5 / 12.0, 64.0 * 0.5 / 11.0));
    assert_eq!(key_position(69), (64.0 * 9.5 / 12.0, 64.0 * 5.5 / 11.0));
    assert_eq!(key_position(127).1, 64.0 * 10.5 / 11.0);
    assert_eq!(key_position(60).1, key_position(71).1, "one octave is one row");
    assert_eq!(key_position(60).0, key_position(72).0, "one pitch class is one column");
}

/// The kernel of one note is the raised cosine of the TDD at the key's
/// place, wrapping across the seams, in a compact neighbourhood.
#[test]
fn the_kernel_matches_the_reference_for_every_radius_and_across_the_seams() {
    // Keys in the corners and on the edges (0, 11, 120, 127) wrap on one or both axes.
    for key in [0u8, 11, 36, 57, 60, 69, 84, 120, 127] {
        for radius in 2..=6u32 {
            for (velocity, amount) in [(1.0, 1.0), (0.8, 0.35), (0.25, 0.6)] {
                let mut p = Pending::new();
                p.add(key, velocity, amount, radius, 3);
                let want = common::injection_alpha(key, velocity, amount, radius as f64, N);
                assert!(max_abs(p.fractions(), &want) < 1e-14, "key {key} radius {radius}");
                let touched = p.fractions().iter().filter(|a| **a > 0.0).count();
                assert!(touched > 0 && touched <= 15 * 15, "{touched} cells");
                // The peak is `amount·velocity` at most, reached only if a cell sits on the centre.
                let peak = p.fractions().iter().cloned().fold(0.0, f64::max);
                assert!(peak <= amount * velocity + 1e-15 && peak > 0.0);
                let (marks, count) = p.marks();
                assert_eq!(count, 1);
                assert_eq!((marks[0].radius, marks[0].tick), (radius as f32, 3));
                assert!((marks[0].amount as f64 - amount * velocity).abs() < 1e-7);
                assert_eq!((marks[0].x, marks[0].y), (key_position(key).0 as f32, key_position(key).1 as f32));
            }
        }
    }
    // Key 0 with radius 6 really does cross both seams.
    let mut p = Pending::new();
    p.add(0, 1.0, 1.0, 6, 0);
    assert!(p.fractions()[62] > 0.0, "x wraps: cell (62, 0)");
    assert!(p.fractions()[62 * N + 2] > 0.0, "y wraps: cell (2, 62)");
    assert!(p.fractions()[63 * N + 63] > 0.0, "both wrap: cell (63, 63)");
    // The radius is clamped to 2 … 6 cells.
    let (mut a, mut b) = (Pending::new(), Pending::new());
    a.add(60, 1.0, 1.0, 1, 0);
    b.add(60, 1.0, 1.0, 2, 0);
    assert_eq!(a.fractions(), b.fractions());
    let (mut a, mut b) = (Pending::new(), Pending::new());
    a.add(60, 1.0, 1.0, 40, 0);
    b.add(60, 1.0, 1.0, 6, 0);
    assert_eq!(a.fractions(), b.fractions());
}

/// The transfer moves `d = p·u` from u to v in every cell: total mass and
/// each cell's u + v are unchanged, nothing goes negative, and the pending
/// field is cleared by it.
#[test]
fn the_transfer_preserves_mass_cell_by_cell() {
    let field = Field::new(2026);
    let (mut u, mut v) = (field.u().to_vec(), field.v().to_vec());
    let before: Vec<f64> = u.iter().zip(v.iter()).map(|(a, b)| a + b).collect();
    let (u0, v0) = (u.clone(), v.clone());
    let mut p = Pending::new();
    p.add(69, 1.0, 1.0, 6, 0);
    p.add(60, 0.5, 0.8, 4, 0);
    let fractions = p.fractions().to_vec();
    assert!(p.any());
    assert!(p.apply(&mut u, &mut v));
    let mut changed = 0;
    for i in 0..CELLS {
        assert!((u[i] + v[i] - before[i]).abs() < 1e-15, "cell {i}");
        assert!((u0[i] - u[i] - fractions[i] * u0[i]).abs() < 1e-15, "d = p·u in cell {i}");
        assert!(u[i] >= 0.0 && u[i] <= u0[i] && v[i] >= v0[i]);
        changed += usize::from(u[i] != u0[i]);
    }
    assert!(changed > 50);
    assert!((u.iter().sum::<f64>() + v.iter().sum::<f64>() - CELLS as f64).abs() < 1e-9, "total mass is still N²");
    assert!(!p.any() && p.fractions().iter().all(|a| *a == 0.0), "applied once");
    let (u1, v1) = (u.clone(), v.clone());
    assert!(!p.apply(&mut u, &mut v));
    assert_eq!((u, v), (u1, v1), "nothing is pending any more");
}

/// Simultaneous notes combine by `p ← 1 − (1 − p)(1 − α)`: in any order, to
/// the same fractions, never above 1, in fixed memory.
#[test]
fn simultaneous_notes_compose_in_any_order_and_stay_bounded() {
    let notes = [(69u8, 1.0, 5u32), (70, 0.7, 6), (69, 0.4, 3), (57, 0.9, 6), (81, 1.0, 6)];
    let build = |order: &[usize]| {
        let mut p = Pending::new();
        for i in order {
            p.add(notes[*i].0, notes[*i].1, 0.9, notes[*i].2, 0);
        }
        p.fractions().to_vec()
    };
    let forward = build(&[0, 1, 2, 3, 4]);
    for order in [[4usize, 3, 2, 1, 0], [2, 0, 4, 1, 3], [1, 4, 0, 3, 2]] {
        assert!(max_abs(&build(&order), &forward) < 1e-15, "commutative up to rounding");
    }
    // Against the closed form 1 − Π(1 − α_i).
    let mut product = vec![1.0; CELLS];
    for (key, velocity, radius) in notes {
        let alpha = common::injection_alpha(key, velocity, 0.9, radius as f64, N);
        for i in 0..CELLS {
            product[i] *= 1.0 - alpha[i];
        }
    }
    let want: Vec<f64> = product.iter().map(|x| 1.0 - x).collect();
    assert!(max_abs(&forward, &want) < 1e-14);
    // A thousand notes on one key: the fraction approaches 1 and never passes it.
    let mut p = Pending::new();
    for _ in 0..1000 {
        p.add(69, 1.0, 1.0, 6, 0);
    }
    let peak = p.fractions().iter().cloned().fold(0.0, f64::max);
    assert!(peak <= 1.0 && peak > 0.999, "{peak}");
    assert_eq!(p.marks().1, 1000);
    assert_eq!(p.marks().0.len(), MARKS, "the overlay remembers a fixed number of marks");
}

/// No dose, no change: velocity 0, Injection 0, and what `discard` and
/// `reset` forget.
#[test]
fn zero_doses_and_discarding() {
    let mut p = Pending::new();
    p.add(60, 0.0, 1.0, 4, 0);
    p.add(60, 1.0, 0.0, 4, 0);
    p.add(60, f64::NAN, 1.0, 4, 0);
    assert!(!p.any() && p.marks().1 == 0 && p.fractions().iter().all(|a| *a == 0.0));
    p.add(60, 1.0, 1.0, 4, 7);
    p.discard();
    assert!(!p.any() && p.fractions().iter().all(|a| *a == 0.0));
    assert_eq!(p.marks().1, 1, "the mark of what was played is kept");
    p.reset();
    assert_eq!(p.marks().1, 0);
}

/// A note-on changes nothing until the next field tick; on that tick its
/// transfer is applied before the substeps. The tick falls on sample 799.
#[test]
fn the_transfer_lands_on_the_next_tick_before_the_substeps() {
    let values = ParamValues::default();
    let (mut played, mut silent) = (engine(&values), engine(&values));
    let mut t = Timeline::new();
    t.at(100, note_on(69, 0.8));
    let mut none = Timeline::new();
    run(&mut played, &mut t, FIRST_TICK);
    run(&mut silent, &mut none, FIRST_TICK);
    assert_eq!((played.ticks(), played.samples()), (0, FIRST_TICK as u64));
    assert_eq!(played.field().u(), silent.field().u(), "the committed field is untouched before the tick");
    assert_eq!(played.field().u(), Field::new(2026).u());
    assert!(played.field().pending().any());
    // One more sample: the tick.
    let events = EventBuffer::new();
    let (mut l, mut r) = ([0.0f32; 1], [0.0f32; 1]);
    played.process(&events, &mut l, &mut r);
    silent.process(&events, &mut l, &mut r);
    assert_eq!((played.ticks(), silent.ticks()), (1, 1));
    assert!(!played.field().pending().any());
    assert_eq!(played.field().steps(), 6, "180 model-time units per second is six substeps per tick");
    assert_field(&played, &reference_after_first_tick(2026, &[(69, 0.8f32 as f64)], 0.35, 4.0), "with the note");
    assert_field(&silent, &reference_after_first_tick(2026, &[], 0.35, 4.0), "without");
    assert!(max_abs(played.field().v(), silent.field().v()) > 0.05, "the note changed the field");
    // The mark the editor draws is the note's.
    let (marks, count) = played.field().pending().marks();
    assert_eq!(count, 1);
    assert_eq!((marks[0].x, marks[0].y, marks[0].radius, marks[0].tick), (key_position(69).0 as f32, key_position(69).1 as f32, 4.0, 0));
    assert!((marks[0].amount - 0.35 * 0.8).abs() < 1e-6);
}

/// Velocity, Injection and Injection Radius are read at the note-on.
#[test]
fn velocity_amount_and_radius_are_the_notes_own() {
    let values = ParamValues::default().with(P::Injection, 0.9).with(P::InjectRadius, 6.0);
    let mut e = engine(&values);
    let mut t = Timeline::new();
    t.at(10, note_on(57, 0.5));
    // Changed after the note-on: must not matter for that note.
    t.param(20, P::Injection, 0.1);
    t.param(20, P::InjectRadius, 2.0);
    run(&mut e, &mut t, FIRST_TICK + 1);
    assert_field(&e, &reference_after_first_tick(2026, &[(57, 0.5)], 0.9, 6.0), "the values at the note-on");
    // Two notes on one sample combine.
    let mut e = engine(&ParamValues::default());
    let mut t = Timeline::new();
    t.at(5, note_on(69, 1.0));
    t.at(5, note_on(70, 0.6f32));
    run(&mut e, &mut t, FIRST_TICK + 1);
    assert_field(&e, &reference_after_first_tick(2026, &[(69, 1.0), (70, 0.6f32 as f64)], 0.35, 4.0), "two notes at one sample");
    // Injection 0 plays the field without changing it.
    let mut e = engine(&ParamValues::default().with(P::Injection, 0.0));
    let mut t = Timeline::new();
    t.at(5, note_on(69, 1.0));
    run(&mut e, &mut t, FIRST_TICK + 1);
    assert_field(&e, &reference_after_first_tick(2026, &[], 0.35, 4.0), "Injection 0");
    assert_eq!(e.field().pending().marks().1, 0);
    assert_eq!(e.active_voices(), 1, "the note still plays");
}

/// Freeze stops the chemistry and ignores injections; entering it forgets
/// what was pending; nothing is caught up afterwards.
#[test]
fn freeze_ignores_and_forgets_injections() {
    let seed_field = Field::new(2026);
    // Frozen from the start: notes do nothing to the field, for as long as it lasts.
    let mut e = engine(&ParamValues::default().with(P::Freeze, 1.0));
    let mut t = Timeline::new();
    t.note(10, 2000, 0, 69, 1.0);
    t.note(3000, 2000, 0, 60, 1.0);
    run(&mut e, &mut t, 9600);
    assert_eq!(e.ticks(), 12);
    assert_eq!(e.field().u(), seed_field.u());
    assert_eq!(e.field().v(), seed_field.v());
    assert_eq!((e.field().steps(), e.field().pending().marks().1), (0, 0));
    // Unfreezing later does not replay them and does not catch up on model time.
    let mut t = Timeline::new();
    t.param(0, P::Freeze, 0.0);
    run(&mut e, &mut t, 800);
    assert_eq!(e.field().steps(), 6, "one tick's worth, not thirteen");
    let mut plain = Field::new(2026);
    let c = mor_core::field::Chemistry::new(0.035, 0.060, 0.16, 0.5);
    for _ in 0..6 {
        plain.step(&c).unwrap();
    }
    assert_eq!(e.field().v(), plain.v());
    // A note, then Freeze before the tick: the pending transfer is forgotten at once,
    // and releasing Freeze before the tick does not bring it back.
    let mut e = engine(&ParamValues::default());
    let mut t = Timeline::new();
    t.at(10, note_on(69, 1.0));
    t.param(20, P::Freeze, 1.0);
    t.param(30, P::Freeze, 0.0);
    run(&mut e, &mut t, FIRST_TICK + 1);
    assert_field(&e, &reference_after_first_tick(2026, &[], 0.35, 4.0), "note, freeze, unfreeze");
    // A note after the release does inject.
    let mut e = engine(&ParamValues::default());
    let mut t = Timeline::new();
    t.param(20, P::Freeze, 1.0);
    t.param(30, P::Freeze, 0.0);
    t.at(40, note_on(69, 1.0));
    run(&mut e, &mut t, FIRST_TICK + 1);
    assert_field(&e, &reference_after_first_tick(2026, &[(69, 1.0)], 0.35, 4.0), "freeze, unfreeze, note");
}

/// Evolution Rate 0 stops the chemistry but notes still inject.
#[test]
fn rate_zero_keeps_injections() {
    let mut e = engine(&ParamValues::default().with(P::Evolution, 0.0));
    let mut t = Timeline::new();
    t.at(10, note_on(69, 1.0));
    run(&mut e, &mut t, 4000);
    assert_eq!(e.field().steps(), 0);
    let mut g = common::initial_field(2026, N);
    let alpha = common::injection_alpha(69, 1.0, 0.35, 4.0, N);
    for i in 0..CELLS {
        let d = alpha[i] * g.u[i];
        g.u[i] -= d;
        g.v[i] += d;
    }
    assert_field(&e, &g, "rate 0");
}

/// Seed changes, notes and the tick, in order (TDD §6): a new seed forgets
/// the injections before it; notes after it disturb the new field; several
/// changes leave only the last seed and the notes after it; the same seed
/// again changes nothing.
#[test]
fn seed_changes_and_notes_are_chronological() {
    let cases: [(&[(u64, i32, f64)], u16, &[(u8, f64)]); 5] = [
        // (time, key or −1 for a seed change, velocity or seed), expected seed, surviving notes
        (&[(10, 69, 1.0), (20, -1, 7.0), (30, 57, 1.0)], 7, &[(57, 1.0)]),
        (&[(10, 69, 1.0), (20, -1, 7.0)], 7, &[]),
        (&[(10, -1, 7.0), (20, 69, 1.0), (30, -1, 8.0)], 8, &[]),
        (&[(10, -1, 7.0), (20, 69, 1.0), (30, -1, 8.0), (30, 57, 0.5)], 8, &[(57, 0.5)]),
        // The same offset: buffer order decides.
        (&[(10, 69, 1.0), (10, -1, 9.0), (10, 57, 1.0)], 9, &[(57, 1.0)]),
    ];
    for (events, seed, notes) in cases {
        let mut e = engine(&ParamValues::default());
        // Let the field evolve first, so that a reseed is visible as a restart.
        let mut none = Timeline::new();
        run(&mut e, &mut none, 800);
        assert_eq!(e.field().steps(), 6);
        let mut t = Timeline::new();
        for (at, key, x) in events {
            if *key < 0 {
                t.param(*at, P::Seed, *x);
            } else {
                t.at(*at, note_on(*key as u8, *x as f32));
            }
        }
        run(&mut e, &mut t, 800);
        assert_eq!((e.ticks(), e.field().seed()), (2, seed));
        assert_eq!(e.field().steps(), 6, "the field restarted: only this tick's substeps");
        assert_field(&e, &reference_after_first_tick(seed, notes, 0.35, 4.0), &format!("{events:?}"));
        assert!(!e.reseed_pending());
    }
    // Setting the seed it already has is not a reseed: the field keeps evolving, the note stays pending.
    let mut e = engine(&ParamValues::default());
    let mut t = Timeline::new();
    t.at(10, note_on(69, 1.0));
    t.param(20, P::Seed, 2026.0);
    run(&mut e, &mut t, 1600);
    assert_eq!(e.field().steps(), 12);
    let mut want = reference_after_first_tick(2026, &[(69, 1.0)], 0.35, 4.0);
    for _ in 0..6 {
        want = common::split_step(&want, &DEFAULT_CHEM, DT);
    }
    assert_field(&e, &want, "the same seed again");
}

/// A state load reinitializes the field on the next tick even when the seed
/// is the same, forgets earlier injections, and notes after it inject.
#[test]
fn a_state_load_restarts_the_field_and_orders_injections() {
    let values = ParamValues::default();
    let mut e = engine(&values);
    let mut t = Timeline::new();
    t.at(10, note_on(60, 1.0));
    run(&mut e, &mut t, 2400);
    assert_eq!(e.field().steps(), 18);
    // A note waits for the next tick; then the same patch is loaded: the note's injection is gone.
    let mut t = Timeline::new();
    t.at(0, note_on(57, 1.0));
    run(&mut e, &mut t, 100);
    assert!(e.field().pending().any());
    e.restore(&values);
    assert!(e.reseed_pending() && !e.field().pending().any());
    // After the load, a new note.
    let mut t = Timeline::new();
    t.at(5, note_on(69, 0.5));
    run(&mut e, &mut t, 700);
    assert_eq!(e.ticks(), 4);
    assert_eq!(e.field().steps(), 6, "restarted although the seed did not change");
    assert_field(&e, &reference_after_first_tick(2026, &[(69, 0.5)], 0.35, 4.0), "load then note");
    assert_eq!(e.active_voices(), 3, "held notes survive the load");
}

/// A full reset rebuilds the seed field at once and clears what was pending.
#[test]
fn reset_rebuilds_the_field_immediately() {
    let mut e = engine(&ParamValues::default().with(P::Seed, 77.0));
    let mut t = Timeline::new();
    t.at(10, note_on(69, 1.0));
    run(&mut e, &mut t, 5000);
    let mut t = Timeline::new();
    t.at(0, note_on(57, 1.0));
    run(&mut e, &mut t, 10);
    assert!(e.field().pending().any() && e.field().steps() > 0);
    e.reset();
    let fresh = Field::new(77);
    assert_eq!(e.field().u(), fresh.u());
    assert_eq!(e.field().v(), fresh.v());
    assert!(!e.field().pending().any());
    assert_eq!((e.ticks(), e.samples(), e.field().steps(), e.active_voices()), (0, 0, 0, 0));
    assert_eq!(e.field().pending().marks().1, 0);
    assert_eq!(e.clock().accumulator(), 0);
    assert_eq!(e.clock().credit(), 0.0);
}

/// What must never disturb the field: releases, chokes, controllers,
/// malformed events, a refused call.
#[test]
fn nothing_but_an_admitted_note_on_injects() {
    let untouched = reference_after_first_tick(2026, &[], 0.35, 4.0);
    let kinds = [
        EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, 69) },
        EventKind::NoteChoke { addr: NoteAddr::ALL },
        EventKind::Sustain { channel: 0, down: true },
        EventKind::PitchBend { channel: 0, value: 1.0 },
        EventKind::AllNotesOff { channel: 0 },
        EventKind::AllSoundOff { channel: 0 },
        EventKind::ResetControllers { channel: 0 },
        // Malformed: a channel and a key that do not exist, a velocity that is not a number.
        EventKind::NoteOn { origin: Origin::Midi, channel: 16, key: 69, note_id: -1, velocity: 1.0 },
        EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 200, note_id: -1, velocity: 1.0 },
        EventKind::NoteOn { origin: Origin::Native, channel: 0, key: 69, note_id: -1, velocity: f32::NAN },
        // A parameter change that is not a seed or a load.
        EventKind::Param { id: P::Mode, plain: 2.0 },
        EventKind::Param { id: P::Injection, plain: 1.0 },
    ];
    for kind in kinds {
        let mut e = engine(&ParamValues::default());
        let mut t = Timeline::new();
        t.at(10, kind);
        run(&mut e, &mut t, FIRST_TICK + 1);
        assert_field(&e, &untouched, &format!("{kind:?}"));
        assert!(!e.field().pending().any());
    }
    // A note-on followed by its choke still injected: the choke is about the voice.
    let mut e = engine(&ParamValues::default());
    let mut t = Timeline::new();
    t.at(10, note_on(69, 1.0));
    t.at(11, EventKind::NoteChoke { addr: NoteAddr::ALL });
    run(&mut e, &mut t, FIRST_TICK + 1);
    assert_field(&e, &reference_after_first_tick(2026, &[(69, 1.0)], 0.35, 4.0), "a choked note");
    assert_eq!(e.active_voices(), 0);
    // A refused call: its note-ons are not applied, and what was pending before it is forgotten.
    let mut e = engine(&ParamValues::default());
    let mut t = Timeline::new();
    t.at(10, note_on(69, 1.0));
    run(&mut e, &mut t, 100);
    assert!(e.field().pending().any());
    let mut events = EventBuffer::new();
    for _ in 0..=MAX_EVENTS {
        events.push(0, note_on(57, 1.0));
    }
    let (mut l, mut r) = (vec![0.0f32; 64], vec![0.0f32; 64]);
    let status = e.process(&events, &mut l, &mut r);
    assert!(status.rejected && status.silent);
    assert!(!e.field().pending().any());
    let mut none = Timeline::new();
    run(&mut e, &mut none, FIRST_TICK + 1 - 164);
    assert_eq!(e.ticks(), 1, "the refused call's frames still counted on the field clock");
    assert_field(&e, &untouched, "after a refused call");
}

/// The point of the instrument. The same notes are played twice, once with
/// the default Injection and once with Injection 0. The later note of the
/// first performance is heard through a field the earlier notes changed.
#[test]
fn earlier_notes_change_how_a_later_note_sounds() {
    let probe_at = 96_000usize;
    let frames = probe_at + 24_000;
    let perform = |injection: f64| {
        // Pure field sound (no anchor), Scan, so the waveform is the field's.
        let values = ParamValues::default().with(P::Anchor, 0.0).with(P::Injection, injection);
        let mut e = engine(&values);
        let mut t = Timeline::new();
        // A4 sits on the default scan circle; three strikes, then the probe.
        t.note(0, 9_600, 0, 69, 1.0);
        t.note(24_000, 9_600, 0, 69, 1.0);
        t.note(48_000, 9_600, 0, 69, 1.0);
        t.note(probe_at as u64, 20_000, 0, 69, 1.0);
        let audio = run(&mut e, &mut t, frames);
        (audio, e.field().v().to_vec(), e.field().pending().marks().1)
    };
    let (with, field_with, marks_with) = perform(0.8);
    let (without, field_without, marks_without) = perform(0.0);
    assert_eq!((marks_with, marks_without), (4, 0));
    // The same performance twice is the same sound: the memory is deterministic.
    let (again, field_again, _) = perform(0.8);
    assert!(with.bit_equal(&again));
    assert_eq!(field_with, field_again);
    // The fields differ, and most where the key sits.
    let (kx, ky) = key_position(69);
    let near = |i: usize| {
        let (dx, dy) = (common::ring_distance((i % N) as f64, kx, 64.0), common::ring_distance((i / N) as f64, ky, 64.0));
        (dx * dx + dy * dy).sqrt() < 12.0
    };
    let diff = |pick: &dyn Fn(usize) -> bool| -> f64 {
        let cells: Vec<usize> = (0..CELLS).filter(|i| pick(*i)).collect();
        (cells.iter().map(|i| (field_with[*i] - field_without[*i]).powi(2)).sum::<f64>() / cells.len() as f64).sqrt()
    };
    let (local, far) = (diff(&near), diff(&|i| !near(i)));
    assert!(local > 0.02, "the field near the key changed: rms {local}");
    assert!(local > 4.0 * far, "and it changed there, not everywhere: {local} vs {far}");
    // The probe note: the same key, velocity, time and patch, a different waveform.
    let segment = |a: &Stereo| a.l[probe_at + 4_800..probe_at + 19_200].iter().map(|x| *x as f64).collect::<Vec<f64>>();
    let (a, b) = (segment(&with), segment(&without));
    let rms = |x: &[f64]| (x.iter().map(|s| s * s).sum::<f64>() / x.len() as f64).sqrt();
    let difference: Vec<f64> = a.iter().zip(b.iter()).map(|(x, y)| x - y).collect();
    let relative = rms(&difference) / rms(&b);
    println!("probe note: rms with {:.5}, without {:.5}, difference {:.1} % of the unperturbed note", rms(&a), rms(&b), 100.0 * relative);
    assert!(rms(&a) > 1e-3 && rms(&b) > 1e-3, "both are audible field sound");
    assert!(relative > 0.10, "the later note is audibly another waveform: {relative}");
    // Before the first tick nothing differs: the difference is the field's doing, not the parameter's.
    assert_eq!(&with.l[..FIRST_TICK], &without.l[..FIRST_TICK]);
}

/// Two keys disturb two different places.
#[test]
fn different_keys_disturb_different_regions() {
    let after = |key: u8| {
        let mut e = engine(&ParamValues::default().with(P::Injection, 1.0).with(P::InjectRadius, 6.0));
        let mut t = Timeline::new();
        t.at(0, note_on(key, 1.0));
        run(&mut e, &mut t, FIRST_TICK + 1);
        e.field().v().to_vec()
    };
    let base = after_none();
    fn after_none() -> Vec<f64> {
        let mut e = engine(&ParamValues::default());
        let mut t = Timeline::new();
        run(&mut e, &mut t, FIRST_TICK + 1);
        e.field().v().to_vec()
    }
    let centroid = |v: &[f64]| {
        // Where the change is, as the cell of the largest difference.
        let i = (0..CELLS).max_by(|a, b| (v[*a] - base[*a]).abs().total_cmp(&(v[*b] - base[*b]).abs())).unwrap();
        ((i % N) as f64, (i / N) as f64)
    };
    for key in [36u8, 57, 69, 84, 100] {
        let (x, y) = centroid(&after(key));
        let (kx, ky) = key_position(key);
        assert!(
            common::ring_distance(x, kx, 64.0) <= 4.0 && common::ring_distance(y, ky, 64.0) <= 4.0,
            "key {key}: change at ({x}, {y}), key at ({kx}, {ky})"
        );
    }
}

/// The field's time is counted in processed samples only: stalling between
/// blocks changes nothing.
#[test]
fn the_field_does_not_know_the_wall_clock() {
    let values = ParamValues::default().with(P::Evolution, 480.0);
    let (mut a, mut b) = (engine(&values), engine(&values));
    let events = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; 480], vec![0.0f32; 480]);
    for block in 0..40 {
        a.process(&events, &mut l, &mut r);
        if block % 8 == 0 {
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
    }
    for _ in 0..40 {
        b.process(&events, &mut l, &mut r);
    }
    assert_eq!((a.ticks(), a.field().steps()), (24, 24 * 16));
    assert_eq!(a.field().v(), b.field().v());
    assert_eq!(a.field().model_time(), 192.0);
}
