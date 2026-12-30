//! MOR-05 — voices, note ownership and lifecycles on the production engine:
//! allocation and steal order, the 32-sample residual, the ledger and its
//! tombstones, both note dialects, pedals and channel-mode messages, chokes,
//! reset, note ends, and what a note latches when it starts.
//!
//! Adapted from Attractor's `at04_voices.rs` (ADR 0001, provenance). Frames
//! are host samples here (there is no oversampling), and every note also
//! disturbs the shared field, which the cuts and resets below must respect.

#[path = "support/mod.rs"]
mod support;

use mor_core::analysis::Rng;
use mor_core::engine::{release_tail_frames, Tail};
use mor_core::envelope::Stage;
use mor_core::midi::{decode_midi1, EventBuffer, EventKind, NoteAddr, Origin};
use mor_core::params::{Mode, ParamId as P, ParamValues};
use mor_core::voice::{LEDGER_CAPACITY, MAX_VOICES, RESIDUALS, STEAL_FADE};
use std::collections::BTreeMap;
use support::{engine, field_bits, midi_off, midi_on, native_off, native_on, native_on_v, param, play, quick, run, same_field, Rig};

const FS: f64 = 48_000.0;

/// `quick()` as a pure sine at Output 0 dB with full velocity sensitivity:
/// a note of velocity 0 is held and exactly silent.
fn sine() -> ParamValues {
    quick().with(P::Anchor, 1.0).with(P::Velocity, 1.0).with(P::OutputDb, 0.0)
}

#[test]
fn polyphony_grows_to_eight_and_the_ninth_note_steals_the_oldest() {
    let mut rig = Rig::new(&quick());
    for n in 1..=MAX_VOICES {
        rig.play(&[midi_on(0, 40 + n as u8)], 64);
        assert_eq!(rig.voices(), n);
        assert_eq!(rig.e.bank().voices[n - 1].key, 40 + n as u8, "notes take the lowest free slot");
    }
    assert_eq!(rig.e.take_meter().steals, 0);
    // The ninth: the oldest voice (slot 0, key 41) gives way; its sound fades in a residual for
    // 32 samples and then its note is reported as ended.
    rig.play(&[midi_on(0, 60)], 8);
    assert_eq!((rig.voices(), rig.e.bank().active_residuals()), (8, 1));
    assert_eq!(rig.e.bank().voices[0].key, 60, "the new note took the stolen slot");
    assert!(rig.ends.is_empty(), "the stolen note has not ended yet: it is still fading");
    rig.run(23);
    assert_eq!(rig.e.bank().active_residuals(), 1, "31 samples after the steal the fade still runs");
    rig.run(1);
    assert_eq!(rig.e.bank().active_residuals(), 0);
    assert_eq!(rig.ends.len(), 1);
    let (at, end) = rig.ends[0];
    assert_eq!((end.key, end.channel, end.note_id, end.origin), (41, 0, -1, Origin::Midi));
    assert_eq!(at, 8 * 64 + STEAL_FADE as u64 - 1, "the fade's last (zero) sample is the 32nd from the steal");
    let m = rig.e.take_meter();
    assert_eq!((m.steals, m.voices, m.residuals), (1, 8, 0));
    // The ledger still knows the stolen key (a tombstone), so nine logical notes are held.
    assert_eq!(rig.e.bank().held_notes(), 9);
    // A freed slot in the middle is the next one used.
    let mut gap = Rig::new(&quick());
    let ons: Vec<EventKind> = (0..8).map(|k| native_on(0, 50 + k, k as i32)).collect();
    gap.play(&ons, 64).play(&[EventKind::note_choke(0, 53, 3).unwrap(), EventKind::note_choke(0, 56, 6).unwrap()], 64);
    gap.play(&[native_on(0, 70, 70)], 1).play(&[native_on(0, 71, 71)], 1);
    assert_eq!((gap.e.bank().voices[3].key, gap.e.bank().voices[6].key), (70, 71), "the lowest free slot first");
    assert_eq!(gap.e.take_meter().steals, 0);
    // A tombstone cannot sound again, so it does not keep the tail open: once the eight voices
    // are released the tail is finite although that key-up has not arrived.
    let mut other = Rig::new(&quick());
    let nine: Vec<EventKind> = (0..9).map(|k| midi_on(0, 41 + k)).collect();
    other.play(&nine, 64);
    assert_eq!(other.e.tail(), Tail::Infinite);
    let offs: Vec<EventKind> = (1..9).map(|k| midi_off(0, 41 + k)).collect();
    other.play(&offs, 4000);
    assert_eq!((other.voices(), other.e.bank().held_notes()), (0, 1), "one tombstone is left");
    assert_eq!(other.e.tail(), Tail::Frames(release_tail_frames(FS)), "a tombstone does not hold the tail open");
    assert_eq!(release_tail_frames(FS), 960_000 + 1 + 32, "ceil(20·fs) + 1 + 32");
    // Its late note-off consumes the tombstone and releases nothing.
    rig.play(&[midi_off(0, 41)], 64);
    assert_eq!((rig.e.bank().held_notes(), rig.held_keys().len()), (8, 8));
}

#[test]
fn a_stolen_voice_fades_linearly_over_thirty_two_samples_under_its_own_identity() {
    let mut rig = Rig::new(&sine());
    // One audible note, then seven silent ones: all eight slots are busy and only slot 0 sounds.
    rig.play(&[native_on_v(3, 69, 100, 1.0)], 300);
    let silent: Vec<EventKind> = (1..8).map(|k| native_on_v(0, 40 + k, 100 + k as i32, 0.0)).collect();
    rig.play(&silent, 313);
    assert_eq!(rig.voices(), 8);
    let at = rig.now as usize;
    let last = (rig.l[at - 1] as f64, rig.r[at - 1] as f64);
    assert!(last.0.abs() > 0.1, "the voice is well away from a zero crossing: {}", last.0);
    // A ninth, silent, note steals the oldest voice: the audible one.
    rig.play(&[native_on_v(1, 90, 200, 0.0)], 64);
    assert_eq!((rig.e.bank().voices[0].key, rig.e.bank().voices[0].note_id, rig.e.take_meter().steals), (90, 200, 1));
    for j in 0..STEAL_FADE as usize {
        // The last contribution, scaled by 31/32, 30/32, … 0: nothing else sounds.
        let g = (STEAL_FADE as usize - 1 - j) as f64 / STEAL_FADE as f64;
        for (got, want) in [(rig.l[at + j] as f64, last.0 * g), (rig.r[at + j] as f64, last.1 * g)] {
            assert!((got - want).abs() <= 2.0e-7 * last.0.abs(), "sample {j} of the fade: {got} vs {want}");
        }
    }
    assert!(rig.l[at + 30] != 0.0, "the 31st sample still carries 1/32 of the voice");
    assert!((STEAL_FADE as usize - 1..64).all(|j| rig.l[at + j] == 0.0 && rig.r[at + j] == 0.0), "exactly zero from the 32nd sample");
    // The residual ended under the stolen note's address, on the fade's last sample, once.
    assert_eq!(rig.ends.len(), 1);
    let (ended_at, end) = rig.ends[0];
    assert_eq!((ended_at, end.channel, end.key, end.note_id, end.origin), (at as u64 + 31, 3, 69, 100, Origin::Native));
    rig.run(200);
    assert_eq!(rig.ends.len(), 1);
}

#[test]
fn a_steal_takes_the_quietest_releasing_voice_first_with_the_lowest_slot_on_ties() {
    // A long linear release, so levels are easy to order.
    let v = quick().with(P::Release, 1000.0);
    let mut rig = Rig::new(&v);
    let ons: Vec<EventKind> = (0..8).map(|k| midi_on(0, 50 + k)).collect();
    rig.play(&ons, 1000);
    // Slots 5 and 2 are released together (equal levels), slot 6 a little later (louder).
    rig.play(&[midi_off(0, 55), midi_off(0, 52)], 2000);
    rig.play(&[midi_off(0, 56)], 100);
    let level = |rig: &Rig, slot: usize| rig.e.bank().voices[slot].env.peek(1.0);
    assert!(level(&rig, 2) == level(&rig, 5) && level(&rig, 6) > level(&rig, 5));
    assert_eq!((level(&rig, 5), level(&rig, 6)), (1.0 - 2100.0 / 48_000.0, 1.0 - 100.0 / 48_000.0), "linear releases of 48 000 samples");
    rig.play(&[midi_on(0, 70)], 1);
    assert_eq!(rig.e.bank().voices[2].key, 70, "equal envelopes: the lower slot is stolen");
    rig.play(&[midi_on(0, 71)], 1);
    assert_eq!(rig.e.bank().voices[5].key, 71, "then the other quiet one");
    rig.play(&[midi_on(0, 72)], 1);
    assert_eq!(rig.e.bank().voices[6].key, 72, "then the remaining releasing voice");
    // No releasing voice left: the oldest note goes (slot 0, the first note-on).
    rig.play(&[midi_on(0, 73)], 1);
    assert_eq!(rig.e.bank().voices[0].key, 73);
    rig.play(&[midi_on(0, 74)], 1);
    assert_eq!(rig.e.bank().voices[1].key, 74, "then the next oldest");
    assert_eq!(rig.e.take_meter().steals, 5);
    // A louder releasing voice is taken before any held voice, however old that one is.
    let mut rig2 = Rig::new(&v);
    rig2.play(&ons, 1000).play(&[midi_off(0, 57)], 10).play(&[midi_on(0, 80)], 1);
    assert_eq!(rig2.e.bank().voices[7].key, 80, "the one releasing voice, not the oldest held one");
    // The same sequence again gives the same slots: nothing here depends on anything but the events.
    let mut again = Rig::new(&v);
    again.play(&ons, 1000).play(&[midi_off(0, 55), midi_off(0, 52)], 2000).play(&[midi_off(0, 56)], 100);
    for key in 70..=74 {
        again.play(&[midi_on(0, key)], 1);
    }
    let slots = |r: &Rig| r.e.bank().voices.iter().map(|v| v.key).collect::<Vec<_>>();
    assert_eq!(slots(&rig), slots(&again));
    assert_eq!(rig.l, again.l);
}

#[test]
fn repeated_keys_pair_first_in_first_out_and_a_late_off_never_releases_a_newer_note() {
    let mut rig = Rig::new(&quick().with(P::Release, 200.0));
    // Three presses of the same key: each off ends the oldest press still down.
    rig.play(&[midi_on(0, 60)], 100).play(&[midi_on(0, 60)], 100).play(&[midi_on(0, 60)], 100);
    assert_eq!(rig.voices(), 3);
    let releasing = |rig: &Rig| -> Vec<bool> { rig.e.bank().voices[..3].iter().map(|v| v.env.stage() == Stage::Release).collect() };
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(releasing(&rig), [true, false, false]);
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(releasing(&rig), [true, true, false]);
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(releasing(&rig), [true, true, true]);
    // A fourth off has nothing to pair with and does nothing.
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(rig.e.bank().held_notes(), 0);

    // A stolen press keeps its place in the queue: its off is consumed by the tombstone.
    let mut rig = Rig::new(&quick());
    rig.play(&[midi_on(0, 60)], 50);
    let fill: Vec<EventKind> = (0..7).map(|k| midi_on(0, 70 + k)).collect();
    rig.play(&fill, 50);
    // The ninth note is the same key again: it steals the first press (the oldest voice).
    rig.play(&[midi_on(0, 60)], 50);
    assert_eq!((rig.voices(), rig.e.bank().held_notes()), (8, 9));
    assert_eq!(rig.e.bank().voices[0].key, 60);
    let newer_serial = rig.e.bank().voices[0].serial;
    rig.play(&[midi_off(0, 60)], 50);
    assert_ne!(rig.stage(0), Stage::Release, "the off belonged to the stolen press; the newer press still sounds");
    assert_eq!((rig.e.bank().voices[0].serial, rig.e.bank().held_notes()), (newer_serial, 8));
    rig.play(&[midi_off(0, 60)], 50);
    assert_eq!(rig.stage(0), Stage::Release, "the second off is the newer press's own");
}

#[test]
fn velocity_zero_follows_each_dialect() {
    // MIDI: a note-on with velocity 0 is a note-off.
    let mut rig = Rig::new(&quick());
    rig.play(&[decode_midi1([0x90, 60, 100]).unwrap()], 500);
    assert_eq!(rig.voices(), 1);
    let injections = rig.e.take_meter().injections;
    rig.play(&[decode_midi1([0x90, 60, 0]).unwrap()], 10);
    assert_eq!((rig.stage(0), rig.e.bank().held_notes()), (Stage::Release, 0));
    assert_eq!(rig.e.take_meter().injections, injections, "a release does not disturb the field");
    // A note-off message (0x80) is a release too, whatever its release velocity.
    rig.play(&[decode_midi1([0x93, 62, 1]).unwrap()], 500).play(&[decode_midi1([0x83, 62, 127]).unwrap()], 10);
    assert_eq!((rig.e.bank().voices[1].key, rig.stage(1), rig.e.bank().held_notes()), (62, Stage::Release, 0));
    // Native: velocity 0 is a note that sounds at the level the Velocity control leaves it,
    // and that injects nothing (the dose is velocity times Injection).
    let mut rig = Rig::new(&sine());
    rig.play(&[EventKind::note_on(0, 60, 5, 0.0).unwrap()], 2000);
    assert_eq!((rig.voices(), rig.stage(0)), (1, Stage::Sustain));
    assert_eq!(rig.peak_of_last(2000), 0.0, "full sensitivity and velocity 0: a silent, held note");
    assert!(same_field(&rig.e, &{
        let mut plain = engine(FS, &sine());
        run(&mut plain, 2000);
        plain
    }));
    assert_eq!(rig.e.take_meter().injections, 0);
    // level = (1 − s) + s·velocity, exactly: with no injection the two fields are the same field.
    let v = quick().with(P::Velocity, 0.5).with(P::Injection, 0.0);
    let mut half = Rig::new(&v);
    half.play(&[EventKind::note_on(0, 60, 5, 0.0).unwrap()], 2000);
    let mut full = Rig::new(&v);
    full.play(&[EventKind::note_on(0, 60, 5, 1.0).unwrap()], 2000);
    assert!(full.peak_of_last(500) > 0.01);
    for i in 0..2000 {
        assert!((half.l[i] as f64 - 0.5 * full.l[i] as f64).abs() <= 1.0e-8, "sample {i}: {} vs half of {}", half.l[i], full.l[i]);
    }
}

#[test]
fn the_sustain_pedal_holds_its_own_channel_only() {
    let mut rig = Rig::new(&quick());
    rig.play(&[EventKind::Sustain { channel: 0, down: true }, midi_on(0, 60), midi_on(0, 64), midi_on(1, 67)], 500);
    rig.play(&[midi_off(0, 60), midi_off(1, 67)], 100);
    assert_eq!(rig.held_keys(), vec![60, 64], "channel 0's key-up is deferred; channel 1 has no pedal");
    assert!(rig.e.bank().sustain_down(0) && !rig.e.bank().sustain_down(1));
    assert_eq!(rig.e.tail(), Tail::Infinite);
    // Pedal up: the key that is already up is released; the key still down is not.
    rig.play(&[EventKind::Sustain { channel: 0, down: false }], 100);
    assert_eq!(rig.held_keys(), vec![64]);
    // A pedal on another channel changes nothing here.
    rig.play(&[EventKind::Sustain { channel: 5, down: true }, midi_off(0, 64)], 100);
    assert!(rig.held_keys().is_empty());
    rig.run(2000);
    assert_eq!(rig.voices(), 0);
    assert_eq!(rig.ended_keys().len(), 3);
    // The MIDI bytes: CC64 below 64 is up, from 64 it is down.
    assert_eq!(decode_midi1([0xB3, 64, 64]), Some(EventKind::Sustain { channel: 3, down: true }));
    assert_eq!(decode_midi1([0xB3, 64, 63]), Some(EventKind::Sustain { channel: 3, down: false }));
    // Two pedals, one deferred key-up on each channel: lifting one pedal lets go of its own channel only.
    let mut rig = Rig::new(&quick());
    rig.play(
        &[EventKind::Sustain { channel: 0, down: true }, EventKind::Sustain { channel: 1, down: true }, midi_on(0, 60), midi_on(1, 67)],
        300,
    );
    rig.play(&[midi_off(0, 60), midi_off(1, 67)], 100);
    assert_eq!(rig.held_keys(), vec![60, 67]);
    rig.play(&[EventKind::Sustain { channel: 0, down: false }], 100);
    assert_eq!(rig.held_keys(), vec![67], "channel 1's pedal still holds its note");
    assert!(rig.e.bank().sustain_down(1));
    // A note pressed again while the pedal holds its earlier press: two voices, both held.
    let mut rig = Rig::new(&quick());
    rig.play(&[EventKind::Sustain { channel: 0, down: true }, midi_on(0, 60)], 100)
        .play(&[midi_off(0, 60)], 100)
        .play(&[midi_on(0, 60)], 100);
    assert_eq!(rig.held_keys(), vec![60, 60]);
    rig.play(&[EventKind::Sustain { channel: 0, down: false }], 10);
    assert_eq!(rig.held_keys(), vec![60], "the pedal let go of the first press only");
}

#[test]
fn a_release_during_the_attack_starts_from_where_the_envelope_is_and_ends_on_its_exact_sample() {
    let v = sine().with(P::Attack, 100.0).with(P::Release, 50.0);
    let mut rig = Rig::new(&v);
    rig.play(&[midi_on(0, 69)], 2400);
    // Half way up the 100 ms attack: sample 2400 of 4800.
    assert_eq!((rig.e.bank().voices[0].env.peek(1.0), rig.stage(0)), (0.5, Stage::Attack));
    rig.play(&[midi_off(0, 69)], 200);
    assert_eq!(rig.stage(0), Stage::Release);
    // No jump at the release: the step across it is the size of the steps before it.
    let step = |i: usize| (rig.l[i + 1] - rig.l[i]).abs();
    let usual = (2300..2399).map(step).fold(0.0f32, f32::max);
    assert!(step(2399) <= 1.05 * usual && step(2400) <= 1.05 * usual, "a jump at the release");
    // 50 ms is 2400 samples: sample k of the release is A0·(1 − k/2400), its exact zero is the 2401st.
    rig.run(2199);
    assert_eq!((rig.voices(), rig.ends.len()), (1, 0), "one sample before the end the voice still fades");
    rig.run(201);
    assert_eq!(rig.voices(), 0);
    let (at, end) = rig.ends[0];
    assert_eq!((at, end.key, end.note_id, end.origin), (2400 + 2400, 69, -1, Origin::Midi));
    assert!(rig.l[4798] != 0.0 && rig.l[4800..].iter().all(|x| *x == 0.0), "sound up to the sample before the zero, silence from it");
}

#[test]
fn native_note_ids_wildcards_and_chokes() {
    let mut rig = Rig::new(&quick());
    rig.play(&[native_on(0, 60, 10), native_on(0, 60, 11), native_on(1, 64, 12), native_on(2, 67, -1)], 200);
    // Off by ID alone (channel and key wildcards) releases exactly that note.
    rig.play(&[native_off(-1, -1, 11)], 10);
    let stages: Vec<Stage> = rig.e.bank().voices[..4].iter().map(|v| v.env.stage()).collect();
    assert_eq!(stages, vec![Stage::Sustain, Stage::Release, Stage::Sustain, Stage::Sustain]);
    // An off that names key, channel and an ID no note has falls back to an ID-less note of that key only.
    rig.play(&[native_off(2, 67, 99)], 10);
    assert_eq!(rig.stage(3), Stage::Release, "the ID-less note of the key takes it");
    rig.play(&[native_off(0, 60, 99)], 10);
    assert_eq!(rig.stage(0), Stage::Sustain, "never another ID's note");
    // A channel wildcard with a key: every channel's note of that key.
    rig.play(&[native_off(-1, 64, -1)], 10);
    assert_eq!((rig.stage(2), rig.stage(0)), (Stage::Release, Stage::Sustain));
    // A wildcard off is a release of everything it matches, not a panic.
    rig.play(&[native_off(-1, -1, -1)], 10);
    assert!(rig.e.bank().voices[..4].iter().all(|v| v.env.stage() == Stage::Release));
    assert_eq!(rig.voices(), 4, "released, still fading");
    // A choke by key silences that key at once and reports it.
    let mut rig = Rig::new(&quick());
    rig.play(&[native_on(0, 60, 1), native_on(0, 62, 2), native_on(3, 60, 3)], 200);
    rig.play(&[EventKind::note_choke(-1, 60, -1).unwrap()], 1);
    assert_eq!(rig.held_keys(), vec![62]);
    let mut ended: Vec<i32> = rig
        .ends
        .iter()
        .map(|(at, e)| {
            assert_eq!(*at, 200, "a choke ends the note at its own frame");
            e.note_id
        })
        .collect();
    ended.sort();
    assert_eq!(ended, vec![1, 3]);
    // A choke by ID alone.
    rig.play(&[native_on(5, 70, 44)], 100).play(&[EventKind::note_choke(-1, -1, 44).unwrap()], 1);
    assert_eq!(rig.held_keys(), vec![62]);
    // A choke of everything: silence from its own frame, with no tail of any kind.
    assert!(rig.peak_of_last(50) > 0.0);
    rig.play(&[EventKind::note_choke(-1, -1, -1).unwrap()], 40);
    assert_eq!((rig.voices(), rig.e.bank().held_notes()), (0, 0));
    assert_eq!(rig.peak_of_last(40), 0.0, "a choke is a cut: zero from its own frame");
    assert_eq!(rig.ends.len(), 4);
    // A choke reaches the residual of a stolen note too.
    let mut rig = Rig::new(&quick());
    let fill: Vec<EventKind> = (0..8).map(|k| native_on(0, 40 + k, 100 + k as i32)).collect();
    rig.play(&fill, 100);
    rig.play(&[native_on(0, 90, 200)], 2);
    assert_eq!(rig.e.bank().active_residuals(), 1);
    rig.play(&[EventKind::note_choke(0, 40, 100).unwrap()], 2);
    assert_eq!(rig.e.bank().active_residuals(), 0);
    assert_eq!(rig.ends.iter().filter(|(_, e)| e.note_id == 100).count(), 1, "the stolen note ended once, at the choke");
    assert_eq!(rig.ends[0].0, 102);
    rig.run(64);
    assert_eq!(rig.ends.len(), 1);
}

#[test]
fn a_key_up_only_ends_a_note_of_its_own_dialect() {
    let mut rig = Rig::new(&quick());
    rig.play(&[midi_on(0, 60), native_on(0, 60, 7)], 200);
    rig.play(&[native_off(0, 60, -1)], 10);
    assert_eq!(
        [rig.stage(0), rig.stage(1)],
        [Stage::Sustain, Stage::Release],
        "the native off took the native press, although the MIDI press is older"
    );
    rig.play(&[native_off(-1, -1, -1)], 10);
    assert_eq!(rig.stage(0), Stage::Sustain, "a native wildcard off leaves MIDI presses alone");
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!(rig.stage(0), Stage::Release);
    // MIDI repeats pair among MIDI presses only: a native press of the key in between is not in their queue.
    let mut rig = Rig::new(&quick().with(P::Release, 200.0));
    rig.play(&[midi_on(0, 60)], 200).play(&[native_on(0, 60, 9)], 200).play(&[midi_on(0, 60)], 200);
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!([rig.stage(0), rig.stage(1), rig.stage(2)], [Stage::Release, Stage::Sustain, Stage::Sustain]);
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!([rig.stage(1), rig.stage(2)], [Stage::Sustain, Stage::Release], "the second MIDI off skipped the native press");
    rig.play(&[midi_off(0, 60)], 10);
    assert_eq!((rig.stage(1), rig.e.bank().held_notes()), (Stage::Sustain, 1), "a third MIDI off has no MIDI press left");
    // Controllers and chokes are not dialect-bound.
    let mut rig = Rig::new(&quick());
    rig.play(&[midi_on(0, 60), native_on(0, 62, 7), EventKind::Sustain { channel: 0, down: true }], 100);
    rig.play(&[midi_off(0, 60), native_off(0, 62, 7)], 100);
    assert_eq!(rig.held_keys(), vec![60, 62]);
    rig.play(&[EventKind::NoteChoke { addr: NoteAddr::key(0, 60) }], 10);
    assert_eq!(rig.held_keys(), vec![62]);
}

#[test]
fn channel_mode_messages_do_what_they_say() {
    let hold = |rig: &mut Rig| {
        rig.play(
            &[EventKind::Sustain { channel: 0, down: true }, midi_on(0, 60), midi_on(0, 62), native_on(0, 64, 1), midi_on(1, 72)],
            300,
        );
        rig.play(&[midi_off(0, 60)], 50);
    };
    // CC123 All Notes Off: every note of the channel is released, the pedal-held one too, and the pedal is lifted.
    let mut rig = Rig::new(&quick());
    hold(&mut rig);
    rig.play(&[EventKind::AllNotesOff { channel: 0 }], 10);
    assert_eq!(rig.held_keys(), vec![72], "channel 1 is untouched");
    assert_eq!(rig.voices(), 4, "released, not cut");
    assert!(!rig.e.bank().sustain_down(0));
    assert!(rig.ends.is_empty());
    rig.run(480);
    assert_eq!((rig.voices(), rig.ends.len()), (1, 3), "the 10 ms releases are over");
    assert!(rig.ends.iter().all(|(at, _)| *at == 350 + 480), "each on the exact sample its release reaches zero");
    // CC120 All Sound Off: the channel is silent at once.
    let mut rig = Rig::new(&quick());
    hold(&mut rig);
    rig.play(&[EventKind::AllSoundOff { channel: 0 }], 1);
    assert_eq!((rig.voices(), rig.held_keys()), (1, vec![72]));
    assert_eq!(rig.ends.len(), 3);
    assert!(rig.ends.iter().all(|(at, _)| *at == 350));
    assert!(rig.e.bank().sustain_down(0), "CC120 cuts sound; the pedal is a controller and stays");
    // CC121 Reset Controllers: pedal up, which releases what it held.
    let mut rig = Rig::new(&quick());
    hold(&mut rig);
    rig.play(&[EventKind::ResetControllers { channel: 0 }], 10);
    assert_eq!(rig.held_keys(), vec![62, 64, 72]);
    assert!(!rig.e.bank().sustain_down(0));
    // The decoded MIDI bytes are these events.
    assert_eq!(decode_midi1([0xB0, 123, 0]), Some(EventKind::AllNotesOff { channel: 0 }));
    assert_eq!(decode_midi1([0xB0, 120, 0]), Some(EventKind::AllSoundOff { channel: 0 }));
    assert_eq!(decode_midi1([0xB0, 121, 0]), Some(EventKind::ResetControllers { channel: 0 }));
}

#[test]
fn pitch_bend_belongs_to_its_channel_and_cc121_centres_it() {
    let v = sine();
    let note = [(0u32, midi_on(0, 69))];
    let plain = play(&mut engine(FS, &v), &note, 4000);
    // A bend on another channel does not reach the note.
    let mut e = engine(FS, &v);
    play(&mut e, &[(0, EventKind::PitchBend { channel: 1, value: 1.0 })], 100);
    let mut unbent = engine(FS, &v);
    run(&mut unbent, 100);
    assert!(play(&mut e, &note, 4000).bit_equal(&play(&mut unbent, &note, 4000)), "channel 1's bend moved a note on channel 0");
    // A bend on the note's own channel does, by two semitones at full deflection once it has settled.
    let mut e = engine(FS, &v);
    play(&mut e, &[(0, EventKind::PitchBend { channel: 0, value: 1.0 })], 12_000);
    assert!(e.controls_settled(), "the 5 ms glide has reached its target exactly");
    let bent = play(&mut e, &note, 4000);
    assert!(!bent.bit_equal(&plain));
    let want_hz = 440.0 * 2f64.powf(2.0 / 12.0);
    for j in 200..1200 {
        let want = (std::f64::consts::TAU * want_hz * j as f64 / FS).sin() * 0.25;
        assert!((bent.l[j] as f64 - want).abs() < 5.0e-6, "sample {j}: {} vs {want}", bent.l[j]);
    }
    // CC121 on that channel: back to centre. The next note is the unbent one, bit for bit.
    let mut e = engine(FS, &v);
    play(&mut e, &[(0, EventKind::PitchBend { channel: 0, value: 1.0 })], 500);
    play(&mut e, &[(0, EventKind::ResetControllers { channel: 0 })], 11_500);
    assert!(e.controls_settled());
    let mut same_time = engine(FS, &v);
    run(&mut same_time, 12_000);
    assert!(play(&mut e, &note, 4000).bit_equal(&play(&mut same_time, &note, 4000)), "CC121 did not centre the bend");
}

#[test]
fn a_choke_cuts_the_voice_and_its_residual_but_never_the_field() {
    let v = ParamValues::default();
    let chord = [(0u32, native_on(0, 60, 1)), (0, native_on(0, 31, 2)), (0, native_on(1, 100, 3))];
    // Choked before the tick that would apply the injections, and again after it.
    let mut choked = engine(FS, &v);
    play(&mut choked, &chord, 100);
    assert!(choked.field().pending().any());
    let out = play(&mut choked, &[(0, EventKind::note_choke(-1, -1, -1).unwrap())], 1500);
    assert!(out.peak() == 0.0 && choked.active_voices() == 0);
    play(&mut choked, &[(0, native_on(0, 64, 4)), (40, EventKind::AllSoundOff { channel: 0 })], 1600);
    // The same notes, never choked.
    let mut held = engine(FS, &v);
    play(&mut held, &chord, 1600);
    play(&mut held, &[(0, native_on(0, 64, 4))], 1600);
    assert_eq!((choked.ticks(), held.ticks(), held.active_voices()), (4, 4, 4));
    assert!(same_field(&choked, &held), "what a note injected stays, however the note ended");
    // And the injections are really in there: without the notes the field is another one.
    let mut silent = engine(FS, &v);
    run(&mut silent, 3200);
    assert!(!same_field(&choked, &silent));
    assert_eq!(choked.take_meter().injections, 4);
}

#[test]
fn reset_leaves_nothing_behind_and_replays_like_a_new_engine() {
    let v = quick().with(P::Mode, 2.0);
    let mut rig = Rig::new(&v);
    let busy = |rig: &mut Rig| {
        let ons: Vec<EventKind> = (0..12).map(|k| native_on(k % 3, 40 + k, k as i32)).collect();
        rig.play(&ons, 4);
        rig.play(&[EventKind::Sustain { channel: 1, down: true }, EventKind::PitchBend { channel: 2, value: -1.0 }], 4);
    };
    busy(&mut rig);
    assert!(rig.e.bank().active_residuals() > 0 && rig.voices() == 8);
    // Panic (the editor's button): everything ends now and is reported; the field is left alone.
    let field = field_bits(&rig.e);
    rig.e.panic();
    assert!(field_bits(&rig.e) == field);
    rig.run(40);
    assert_eq!((rig.voices(), rig.e.bank().active_residuals(), rig.e.bank().held_notes()), (0, 0, 0));
    assert!(!rig.e.bank().sustain_down(1));
    let mut ids: Vec<i32> = rig.ends.iter().map(|(_, e)| e.note_id).collect();
    ids.sort();
    assert_eq!(ids, (0..12).collect::<Vec<_>>(), "every note that started ended exactly once");
    assert_eq!(rig.peak_of_last(40), 0.0);

    // A long, dirty history: other engines, a new seed, automation, a frozen stretch, faults counted.
    busy(&mut rig);
    rig.play(&[param(P::Seed, 77.0), param(P::Evolution, 480.0), param(P::Feed, 0.02), param(P::Mode, 1.0)], 5000);
    rig.play(&[param(P::Freeze, 1.0), midi_on(0, 50), EventKind::PitchBend { channel: 0, value: 0.7 }], 3000);
    rig.play(&[param(P::Freeze, 0.0), EventKind::NoteOn { origin: Origin::Midi, channel: 99, key: 1, note_id: -1, velocity: 1.0 }], 700);
    rig.e.bank_mut().poison(0);
    rig.run(10);
    let m = rig.e.take_meter();
    assert!(m.voice_faults == 1 && m.malformed_events == 1 && m.steals > 0 && m.injections > 0 && m.ticks > 0 && m.voices > 0);
    assert!(!rig.e.controls_settled() && rig.e.field().steps() > 0);
    rig.ends.clear();
    let patch = *rig.e.values();
    assert_eq!((patch.seed(), patch.get(P::Evolution), patch.mode()), (77, 480.0, Mode::Spectrum));

    // Reset (the host's): silently, at once, and the patch survives.
    rig.e.reset();
    assert_eq!(*rig.e.values(), patch);
    assert_eq!((rig.voices(), rig.e.bank().active_residuals(), rig.e.bank().held_notes(), rig.e.bank().next_serial()), (0, 0, 0, 0));
    assert!((0..16).all(|c| !rig.e.bank().sustain_down(c)) && rig.e.controls_settled());
    assert_eq!((rig.e.ticks(), rig.e.samples(), rig.e.clock().accumulator(), rig.e.clock().credit()), (0, 0, 0, 0.0));
    assert_eq!((rig.e.field().steps(), rig.e.field().seed(), rig.e.field().pending().any(), rig.e.reseed_pending()), (0, 77, false, false));
    let m = rig.e.take_meter();
    assert_eq!(
        (m.steals, m.voice_faults, m.malformed_events, m.injections, m.ticks, m.voices, m.residuals, m.rejected_calls, m.flush_ignored),
        (0, 0, 0, 0, 0, 0, 0, 0, 0),
        "counters start over"
    );
    assert_eq!((m.peak_l, m.pre_peak, m.protection, m.model_time), (0.0, 0.0, 0, 0.0));
    // The field is the seed field of the patch, written anew; the readouts were measured on it.
    let mut fresh = Rig::new(&patch);
    assert!(same_field(&rig.e, &fresh.e));
    let (a, b) = (rig.e.readouts().target(), fresh.e.readouts().target());
    assert!(a.tiles == b.tiles && (0..7).all(|m| a.scan[0].mip(m) == b.scan[0].mip(m) && a.spectrum[1].mip(m) == b.spectrum[1].mip(m)));
    rig.run(8);
    fresh.run(8);
    assert!(rig.ends.is_empty(), "a reset reports nothing: the host knows");
    assert_eq!(rig.peak_of_last(8), 0.0, "no tail after a reset");
    // From here on the reset engine is a new engine: the same performance, in all three
    // engines with steals, bends and a reseed, is the same audio and the same field.
    let from = rig.l.len();
    for r in [&mut rig, &mut fresh] {
        for (k, mode) in [2.0, 0.0, 1.0, 2.0].iter().enumerate() {
            let ons: Vec<EventKind> = (0..5).map(|j| native_on(j % 2, 36 + 7 * j + k as u8, (10 * k) as i32 + j as i32)).collect();
            r.play(&[param(P::Mode, *mode)], 0).play(&ons, 1500);
            r.play(&[EventKind::PitchBend { channel: 1, value: 0.5 }, native_off(0, -1, -1)], 900);
        }
        r.play(&[param(P::Seed, 78.0), midi_on(3, 64)], 3000);
    }
    assert_eq!(rig.l[from..], fresh.l[8..], "after a reset the same timeline is the same audio");
    assert_eq!(rig.r[from..], fresh.r[8..]);
    assert!(same_field(&rig.e, &fresh.e) && rig.e.ticks() == fresh.e.ticks());
    assert!(rig.peak_of_last(2000) > 0.001 && rig.e.take_meter().steals > 0);
    assert_eq!(rig.ends, fresh.ends.iter().map(|(at, e)| (*at + from as u64 - 8, *e)).collect::<Vec<_>>());

    // Release-all (what a processing restart asks for): every key and pedal let go, nothing cut.
    let mut soft = Rig::new(&quick().with(P::Release, 100.0));
    soft.play(&[EventKind::Sustain { channel: 1, down: true }, midi_on(0, 60), native_on(1, 64, 5), midi_on(1, 67)], 500);
    soft.play(&[midi_off(1, 67)], 10);
    soft.e.release_all();
    assert_eq!((soft.voices(), soft.e.bank().held_notes(), soft.held_keys().len()), (3, 0, 0), "all three are releasing, none was cut");
    assert!(!soft.e.bank().sustain_down(1) && soft.e.bank().next_serial() == 3);
    soft.run(200);
    assert!(soft.peak_of_last(100) > 0.0, "the release is audible, not a cut");
    soft.run(6000);
    assert_eq!((soft.voices(), soft.ends.len()), (0, 3));
}

#[test]
fn a_full_ledger_fails_closed_drops_the_pending_injection_and_keeps_the_committed_field() {
    // Injection 0 while the ledger fills: 3840 presses that never disturb the field.
    let v = quick().with(P::Injection, 0.0);
    let fill = |rig: &mut Rig, upto: usize| {
        let mut pressed = 0usize;
        while pressed < upto {
            let n = (upto - pressed).min(256);
            let batch: Vec<EventKind> = (0..n).map(|k| native_on((k % 16) as u8, (k % 128) as u8, (pressed + k) as i32)).collect();
            rig.play(&batch, 16);
            pressed += n;
        }
    };
    let last_batch = |from: usize, n: usize| -> Vec<EventKind> {
        let mut batch = vec![param(P::Injection, 0.35)];
        batch.extend((0..n).map(|k| native_on((k % 16) as u8, (k % 128) as u8, (from + k) as i32)));
        batch
    };
    let mut rig = Rig::new(&v);
    fill(&mut rig, LEDGER_CAPACITY - 256);
    assert_eq!(rig.e.take_meter().injections, 0);
    // The last 256 presses do inject: the ledger is full and a transfer waits for the next tick.
    rig.play(&last_batch(LEDGER_CAPACITY - 256, 256), 16);
    assert_eq!((rig.e.bank().held_notes(), rig.voices()), (LEDGER_CAPACITY, 8));
    assert!(rig.e.field().pending().any() && rig.e.ticks() == 0 && rig.now == 256);
    assert_eq!(rig.e.take_meter().ledger_overflows, 0);
    let committed = field_bits(&rig.e);
    // One more: ownership can no longer be tracked. Everything is dropped and reported; this note is not played.
    rig.play(&[native_on(0, 60, 50_000)], 64);
    let m = rig.e.take_meter();
    assert_eq!((m.ledger_overflows, m.voices, m.residuals), (1, 0, 0));
    assert_eq!(rig.e.bank().held_notes(), 0);
    assert_eq!(rig.ends.len(), LEDGER_CAPACITY, "every note that started has ended: stolen, evicted or dropped here");
    let mut ids: Vec<i32> = rig.ends.iter().map(|(_, e)| e.note_id).collect();
    ids.sort();
    assert!(ids.iter().enumerate().all(|(i, id)| *id == i as i32), "each exactly once, and never the refused note");
    assert_eq!(rig.peak_of_last(64), 0.0, "silence from the overflow's own frame");
    assert!(!rig.e.field().pending().any(), "the pending injection is forgotten");
    assert!(field_bits(&rig.e) == committed, "the committed field is not touched");
    assert!(rig.e.controls_settled());
    // The tick that follows runs on the undisturbed field: the field of an engine nobody played.
    rig.run(1600 - 256 - 64);
    let mut nobody = engine(FS, &v);
    run(&mut nobody, 1600);
    assert!(rig.e.ticks() == 2 && same_field(&rig.e, &nobody), "an injection survived the overflow");
    // One press fewer and no overflow: the last batch's injection is applied, and the field shows it.
    let mut under = Rig::new(&v);
    fill(&mut under, LEDGER_CAPACITY - 256);
    under.play(&last_batch(LEDGER_CAPACITY - 256, 255), 16).run(1600 - 256);
    assert_eq!((under.e.bank().held_notes(), under.e.take_meter().ledger_overflows), (LEDGER_CAPACITY - 1, 0));
    assert!(!same_field(&under.e, &nobody), "the comparison can tell");
    // After the overflow the next note-on is a normal note, and it injects.
    rig.play(&[native_on(0, 60, 50_001)], 500);
    assert_eq!((rig.voices(), rig.e.bank().held_notes()), (1, 1));
    assert!(rig.peak_of_last(100) > 0.001 && rig.e.field().pending().any());
}

#[test]
fn a_burst_of_steals_evicts_the_oldest_residual_and_still_ends_every_note_once() {
    let mut rig = Rig::new(&quick());
    // Forty notes on one frame: 8 sound, 32 were stolen, but only 16 residuals exist.
    let burst: Vec<EventKind> = (0..40).map(|k| native_on(0, 30 + k, k as i32)).collect();
    rig.play(&burst, 1);
    let m = rig.e.take_meter();
    assert_eq!((m.steals, m.residual_evictions, m.residuals, m.voices), (32, 16, RESIDUALS as u32, 8));
    assert_eq!(m.injections, 40, "a stolen note has still disturbed the field");
    // The evicted ones ended at once, in the order they were stolen.
    let early: Vec<(u64, i32)> = rig.ends.iter().map(|(at, e)| (*at, e.note_id)).collect();
    assert_eq!(early, (0..16).map(|id| (0, id)).collect::<Vec<_>>());
    rig.run(30);
    assert_eq!(rig.ends.len(), 16);
    rig.run(1);
    assert_eq!(rig.ends.len(), 32, "the sixteen fades end together on their 32nd sample");
    assert!(rig.ends[16..].iter().all(|(at, _)| *at == 31));
    rig.play(&[native_off(-1, -1, -1)], 2000);
    let mut ids: Vec<i32> = rig.ends.iter().map(|(_, e)| e.note_id).collect();
    ids.sort();
    assert_eq!(ids, (0..40).collect::<Vec<_>>(), "forty notes, forty ends, none twice");
    assert!(!rig.e.bank().is_sounding() && rig.e.bank().held_notes() == 0);
}

#[test]
fn every_note_that_starts_ends_exactly_once_and_nothing_hangs() {
    // Random admissible performances, then everything is let go.
    for seed in 0..12u64 {
        let mut rng = Rng(100 + seed);
        let mut rig = Rig::new(&quick().with(P::Mode, (seed % 3) as f64).with(P::Release, 30.0));
        let mut started: BTreeMap<i32, u32> = BTreeMap::new();
        let mut next_id = 0i32;
        for _ in 0..400 {
            let channel = rng.below(4) as u8;
            let key = 40 + rng.below(24) as u8;
            let e = match rng.below(17) {
                0..=6 => {
                    next_id += 1;
                    *started.entry(next_id).or_default() += 1;
                    native_on(channel, key, next_id)
                }
                7..=9 => native_off(channel as i16, key as i16, -1),
                10 => native_off(-1, -1, 1 + rng.below(next_id.max(1) as u64) as i32),
                11 => EventKind::Sustain { channel, down: rng.below(2) == 0 },
                12 => EventKind::note_choke(channel as i32, key as i32, -1).unwrap(),
                13 => EventKind::AllNotesOff { channel },
                14 => EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 },
                15 => param(P::Mode, rng.below(3) as f64),
                _ => EventKind::AllSoundOff { channel },
            };
            rig.play(&[e], 1 + rng.below(200) as usize);
            assert!(rig.voices() <= MAX_VOICES && rig.e.bank().active_residuals() <= RESIDUALS);
        }
        // Keys up, pedals up, on every channel.
        let mut all: Vec<EventKind> = vec![native_off(-1, -1, -1)];
        all.extend((0..16).map(|c| EventKind::Sustain { channel: c, down: false }));
        rig.play(&all, 1441);
        assert_eq!(
            (rig.voices(), rig.e.bank().active_residuals()),
            (0, 0),
            "seed {seed}: something sounds 30 ms and a sample after the release"
        );
        assert_eq!((rig.e.bank().held_notes(), rig.e.tail()), (0, Tail::Frames(release_tail_frames(FS))), "seed {seed}");
        let mut ended: BTreeMap<i32, u32> = BTreeMap::new();
        for (_, e) in &rig.ends {
            *ended.entry(e.note_id).or_default() += 1;
        }
        assert_eq!(ended, started, "seed {seed}: starts and ends do not pair up");
        assert!(started.len() > 100 && started.values().all(|n| *n == 1));
        let m = rig.e.take_meter();
        assert_eq!(
            (
                m.solver_faults,
                m.readout_faults,
                m.voice_faults,
                m.output_faults,
                m.ledger_overflows,
                m.note_ends_dropped,
                m.malformed_events
            ),
            (0, 0, 0, 0, 0, 0, 0)
        );
        assert!(m.steals > 0, "seed {seed}: the performance steals");
        assert!(rig.l.iter().chain(rig.r.iter()).all(|x| x.is_finite() && x.abs() <= 0.99));
        // Nothing sounds: exact silence, although the field keeps evolving.
        let steps = rig.e.field().steps();
        rig.run(4000);
        assert!(rig.peak_of_last(4000) == 0.0 && rig.e.field().steps() > steps && !rig.e.is_idle(), "seed {seed}");
    }
}

#[test]
fn ended_notes_wait_for_a_sink_that_refuses_and_are_never_reported_twice() {
    let mut e = engine(FS, &quick());
    play(&mut e, &[(0, native_on(0, 60, 1)), (0, native_on(0, 62, 2)), (0, native_on(0, 64, 3))], 100);
    play(&mut e, &[(5, EventKind::note_choke(0, 60, 1).unwrap()), (9, EventKind::note_choke(0, 62, 2).unwrap())], 64);
    assert_eq!(e.bank().pending_note_ends(), 2);
    // The host's queue takes one and is full.
    let mut got = Vec::new();
    e.drain_note_ends(|end| {
        if got.is_empty() {
            got.push((end.offset, end.note_id));
            true
        } else {
            false
        }
    });
    assert_eq!((got.clone(), e.bank().pending_note_ends()), (vec![(5, 1)], 1));
    // The one that stayed is reported in the next call, at that call's first frame, before a new one.
    play(&mut e, &[(30, EventKind::note_choke(0, 64, 3).unwrap())], 64);
    e.drain_note_ends(|end| {
        got.push((end.offset, end.note_id));
        true
    });
    assert_eq!(got, vec![(5, 1), (0, 2), (30, 3)]);
    assert_eq!((e.bank().pending_note_ends(), e.take_meter().note_ends_dropped), (0, 0));
    e.drain_note_ends(|_| panic!("nothing is left to report"));
}

#[test]
fn the_engine_of_a_note_is_latched_when_it_starts() {
    let v = ParamValues::default().with(P::Sustain, 1.0);
    let mut rig = Rig::new(&v);
    rig.play(&[midi_on(0, 57)], 1000);
    rig.play(&[param(P::Mode, 2.0)], 1000);
    assert_eq!((rig.e.bank().voices[0].mode, rig.e.values().mode()), (Mode::Scan, Mode::Colony), "the sounding note keeps its engine");
    rig.play(&[midi_on(0, 64)], 1000);
    rig.play(&[param(P::Mode, 1.0), midi_on(0, 69)], 1000);
    rig.play(&[param(P::Mode, 0.0)], 1000);
    let modes: Vec<Mode> = rig.e.bank().voices[..3].iter().map(|v| v.mode).collect();
    assert_eq!(modes, vec![Mode::Scan, Mode::Colony, Mode::Spectrum]);
    let m = rig.e.take_meter();
    assert_eq!((m.scan_voices, m.spectrum_voices, m.colony_voices), (1, 1, 1));
    // The voice the editor traces is the newest one, wherever its slot is.
    assert_eq!(rig.e.bank().newest_voice(), Some(2));
    rig.play(&[EventKind::NoteChoke { addr: NoteAddr::key(0, 57) }], 10).play(&[midi_on(0, 72)], 10);
    assert_eq!((rig.e.bank().voices[0].key, rig.e.bank().newest_voice()), (72, Some(0)), "the newest note took the freed slot 0");
    rig.play(&[EventKind::NoteChoke { addr: NoteAddr::key(0, 72) }], 10);
    assert_eq!(rig.e.bank().newest_voice(), Some(2));
    rig.play(&[EventKind::NoteChoke { addr: NoteAddr::ALL }], 10);
    assert_eq!(rig.e.bank().newest_voice(), None);
    // The Engine parameter alone changes no sample of a sounding note: with and without the
    // automation the one held Scan note is the same audio.
    let mut with = engine(FS, &v);
    let a = play(&mut with, &[(0, midi_on(0, 57)), (700, param(P::Mode, 2.0)), (1900, param(P::Mode, 1.0))], 4000);
    let mut without = engine(FS, &v);
    let b = play(&mut without, &[(0, midi_on(0, 57))], 4000);
    assert!(a.bit_equal(&b) && a.peak() > 0.01 && same_field(&with, &without));
    // The three engines read the same field differently: the same note is three different sounds.
    let render = |mode: f64| play(&mut engine(FS, &v.with(P::Mode, mode).with(P::Anchor, 0.0)), &[(0, midi_on(0, 57))], 4000);
    let (scan, spectrum, colony) = (render(0.0), render(1.0), render(2.0));
    assert!(scan.peak() > 0.001 && spectrum.peak() > 0.001 && colony.peak() > 0.001);
    assert!(!scan.bit_equal(&spectrum) && !scan.bit_equal(&colony) && !spectrum.bit_equal(&colony));
}

#[test]
fn envelope_stage_lengths_are_latched_when_the_stage_is_entered() {
    // Attack 100 ms (4800 samples), Decay 10 ms (480), Release 10 ms (480).
    let v = sine().with(P::Attack, 100.0).with(P::Decay, 10.0).with(P::Sustain, 0.5).with(P::Release, 10.0);
    let mut rig = Rig::new(&v);
    rig.play(&[midi_on(0, 69)], 100);
    // A new Attack while the attack runs: the running stage keeps its length.
    rig.play(&[param(P::Attack, 2.0)], 2300);
    assert_eq!((rig.stage(0), rig.e.bank().voices[0].env.peek(0.5)), (Stage::Attack, 0.5), "sample 2400 of 4800, not of 96");
    // A new Decay before the decay is entered: read at entry, so it counts.
    rig.play(&[param(P::Decay, 20.0)], 2399);
    assert_eq!(rig.stage(0), Stage::Attack, "the attack's last sample");
    rig.run(1);
    assert_eq!(
        (rig.stage(0), rig.e.bank().voices[0].env.peek(0.5)),
        (Stage::Decay, 1.0),
        "the decay starts at exactly 1 after 4800 samples"
    );
    // A new Decay while the decay runs: ignored by the running stage.
    rig.play(&[param(P::Decay, 2.0)], 480);
    assert_eq!(
        (rig.stage(0), rig.e.bank().voices[0].env.peek(0.5)),
        (Stage::Decay, 0.75),
        "half way through 960 samples, not finished after 96 or 480"
    );
    rig.run(479);
    assert_eq!(rig.stage(0), Stage::Decay);
    rig.run(1);
    assert_eq!((rig.stage(0), rig.now), (Stage::Sustain, 4800 + 960));
    // Release is read when the release starts; a change during the release does not move its end.
    rig.play(&[param(P::Release, 20.0)], 40);
    rig.play(&[midi_off(0, 69)], 100);
    let off_at = rig.now - 100;
    rig.play(&[param(P::Release, 2.0)], 860);
    assert_eq!((rig.stage(0), rig.ends.len()), (Stage::Release, 0), "960 samples and the zero after them, not 96");
    rig.run(1);
    assert_eq!(rig.ends.iter().map(|(at, e)| (*at, e.key)).collect::<Vec<_>>(), vec![(off_at + 960, 69)]);
    // The next note enters its stages with the values of now: Attack 2 ms, Decay 2 ms.
    rig.play(&[midi_on(0, 69)], 96);
    assert_eq!(rig.stage(0), Stage::Decay);
    rig.run(96);
    assert_eq!(rig.stage(0), Stage::Sustain);
    // Sustain is not latched: it moves a held note (smoothed over 10 ms).
    rig.run(200);
    let before = rig.peak_of_last(200);
    rig.play(&[param(P::Sustain, 1.0)], 9600);
    assert!((rig.peak_of_last(200) / before - 2.0).abs() < 0.01, "the held note followed Sustain from 0.5 to 1");
}

#[test]
fn the_engine_is_exactly_silent_within_the_declared_tail() {
    for fs in [44_100.0, 48_000.0] {
        // The longest release, from full level.
        let v = sine().with(P::Release, 20_000.0);
        let mut e = engine(fs, &v);
        let mut buffer = EventBuffer::new();
        buffer.push(0, midi_on(0, 69));
        let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
        e.process(&buffer, &mut l, &mut r);
        assert_eq!(e.tail(), Tail::Infinite, "a held note has no end");
        buffer.clear();
        buffer.push(0, midi_off(0, 69));
        let tail = release_tail_frames(fs);
        assert_eq!(tail, (20.0 * fs).ceil() as u64 + 33, "ceil(20·fs) + 1 + 32");
        let mut frames_after_off = 0u64;
        let mut last_nonzero = 0u64;
        let mut silent_at = None;
        while frames_after_off < tail + 8192 {
            let status = e.process(&buffer, &mut l, &mut r);
            if frames_after_off == 0 {
                assert_eq!(e.tail(), Tail::Frames(tail), "released: the tail is finite from the key-up on");
            }
            buffer.clear();
            for i in 0..l.len() {
                if l[i] != 0.0 || r[i] != 0.0 {
                    last_nonzero = frames_after_off + i as u64;
                }
            }
            frames_after_off += l.len() as u64;
            assert!(!status.idle, "{fs}: the field evolves, so the instrument is never idle");
            if status.silent && silent_at.is_none() {
                silent_at = Some(frames_after_off);
            }
        }
        // Sample k of the release is A0·(1 − k/N), N = 20·fs: the last sound is at k = N − 1.
        assert!(last_nonzero < tail, "{fs}: sound after the declared tail");
        assert!(last_nonzero as f64 > 19.99 * fs && last_nonzero < (20.0 * fs) as u64, "{fs}: last sound at {last_nonzero}");
        assert!(silent_at.is_some_and(|at| at <= tail + 8192), "{fs}: never silent");
        assert_eq!(e.active_voices(), 0);
    }
    // With the chemistry stopped the engine also comes to rest: silent and idle.
    let mut e = engine(FS, &quick().with(P::Evolution, 0.0));
    assert!(e.is_idle(), "a stopped field with nothing playing is at rest from the start");
    play(&mut e, &[(0, midi_on(0, 60)), (2000, midi_off(0, 60))], 4096);
    let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    let status = e.process(&EventBuffer::new(), &mut l, &mut r);
    assert!(status.silent && status.idle, "the note ended, its injection was applied and the readouts settled");
    assert_eq!(e.field().steps(), 0);
}
