//! MOR-06 — the audio path does no heap work, and its work is bounded.
//!
//! The counting allocator counts allocations **and** frees made by the
//! thread inside `guarded`. Everything an adapter calls on the audio thread
//! is exercised: `process` with ticks at the sixteen-substep cap, all three
//! engines, eight voices, note storms with steals and residual eviction,
//! zero-frame flushes, rejected calls, reseeds, state restores, freezes,
//! the solver, readout and voice fault paths, a ledger overflow, calls far
//! longer than the prepared block, `reset`, `panic`, `handle`, the meter,
//! note-end draining, the field frame and the transport.
//!
//! Adapted from Attractor's `at06_realtime.rs` (ADR 0001, provenance).

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;
#[path = "support/mod.rs"]
mod support;

use alloc_guard::{guarded, HeapUse};
use mor_core::analysis::Rng;
use mor_core::engine::{Engine, Meter, PrepareSpec, CEILING};
use mor_core::field::clock::Clock;
use mor_core::field::solver::Violation;
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS, RANK_NOTE};
use mor_core::params::{ParamId as P, ParamValues, DESCRIPTORS};
use mor_core::readout::telemetry::{flags, FieldFrame};
use mor_core::rt::{
    settle_untaken_restore, EditEvent, EditKind, EditQueue, RestoreMailbox, SharedMeter, SharedParams, Telemetry, FRAME_RING, SCOPE_RING,
};
use mor_core::voice::LEDGER_CAPACITY;
use support::{midi_on, native_on, param, random_event};

#[global_allocator]
static ALLOCATOR: alloc_guard::Counting = alloc_guard::Counting;

fn prepared(fs: f64, max_block: usize, v: &ParamValues) -> Engine {
    Engine::new(PrepareSpec { sample_rate: fs, max_block }, v).unwrap()
}

/// A random event for the runs that must stay at the heaviest tick: rate
/// automation only ever asks for the cap or more, so that every tick keeps
/// running its sixteen substeps while everything else moves freely.
fn storm_event(rng: &mut Rng) -> EventKind {
    match random_event(rng) {
        EventKind::Param { id: P::Evolution, plain } => param(P::Evolution, plain.max(480.0)),
        EventKind::Param { id: P::Freeze, .. } => param(P::Freeze, (rng.below(8) == 0) as u8 as f64),
        kind => kind,
    }
}

#[test]
fn the_guard_itself_counts() {
    let (_, used) = guarded(|| {
        let v: Vec<u8> = Vec::with_capacity(64);
        drop(v);
    });
    assert_eq!(used, HeapUse { allocs: 1, frees: 1 }, "the allocator sees an allocation and a free on this thread");
    let (kept, used) = guarded(|| Box::new(7u64));
    assert_eq!(used, HeapUse { allocs: 1, frees: 0 }, "an allocation alone is seen");
    let (_, used) = guarded(move || drop(kept));
    assert_eq!(used, HeapUse { allocs: 0, frees: 1 }, "and so is a free alone");
    let (_, used) = guarded(|| std::hint::black_box(3 + 4));
    assert_eq!(used, HeapUse::NONE);
}

#[test]
fn the_heaviest_tick_with_all_three_engines_and_eight_voices_never_allocates_or_frees() {
    for fs in [32_000.0, 48_000.0, 192_000.0] {
        // Evolution 480: sixteen substeps on every tick, the most a tick may run.
        let v = ParamValues::default().with(P::Evolution, 480.0).with(P::Sustain, 1.0);
        let mut e = prepared(fs, 64, &v);
        let mut events = EventBuffer::new();
        let (mut l, mut r) = (vec![0.0f32; 64], vec![0.0f32; 64]);
        let blocks = (fs as usize * 2) / 64;
        let mut by_mode = [0u32; 3];
        let (mut capped_ticks, mut last_tick, mut peak) = (0u32, 0u32, 0.0f32);
        let (_, used) = guarded(|| {
            for k in 0..8u8 {
                events.push(0, param(P::Mode, (k % 3) as f64));
                events.push(0, midi_on(k % 4, 36 + 7 * k));
            }
            for _ in 0..blocks {
                let status = e.process(&events, &mut l, &mut r);
                events.clear();
                assert!(!status.rejected && !status.idle);
                let m = e.take_meter();
                assert_eq!(m.voices, 8);
                by_mode = [m.scan_voices, m.spectrum_voices, m.colony_voices];
                if m.ticks != last_tick {
                    assert_eq!(m.steps_last_tick, 16, "a tick below the cap at Evolution 480");
                    capped_ticks += m.ticks - last_tick;
                    last_tick = m.ticks;
                }
                peak = peak.max(m.peak_l).max(m.peak_r);
            }
        });
        assert_eq!(used, HeapUse::NONE, "{fs} Hz: heap activity on the audio path");
        assert_eq!(by_mode, [3, 3, 2], "{fs}: Scan, Spectrum and Colony voices sounded together");
        let frames = (blocks * 64) as u64;
        assert_eq!((capped_ticks as u64, e.ticks()), (60 * frames / fs as u64, 60 * frames / fs as u64), "{fs}: every tick was counted");
        assert_eq!(e.field().steps(), 16 * e.ticks(), "{fs}: sixteen substeps on each");
        assert_eq!((e.field().model_time(), e.effective_rate()), (8.0 * e.ticks() as f64, 480.0));
        assert!(peak > 0.01 && peak <= CEILING, "{fs}: the eight voices are audible: {peak}");
    }
}

#[test]
fn note_storms_automation_flushes_resets_and_restores_never_allocate_or_free() {
    for (i, fs) in [44_100.0, 48_000.0, 192_000.0].iter().enumerate() {
        let v = ParamValues::default().with(P::Mode, (i % 3) as f64).with(P::Evolution, 480.0);
        // Prepared for 256 frames; calls of up to 16 384 follow.
        let mut e = prepared(*fs, 256, &v);
        let mut events = EventBuffer::new();
        let telemetry = Telemetry::default();
        telemetry.set_enabled(true);
        let meter = SharedMeter::default();
        let other = ParamValues::default().with(P::Seed, 9.0).with(P::Mode, 2.0).with(P::Evolution, 480.0);
        let (mut l, mut r) = (vec![0.0f32; 16_384], vec![0.0f32; 16_384]);
        let mut rng = Rng(5 + i as u64);
        let sizes = [1usize, 7, 64, 256, 511, 1024, 4096, 16_384, 0];
        let (mut ended, mut most_steps, mut flushes, mut modes) = (0u64, 0u32, 0u32, [0u32; 3]);
        let (_, used) = guarded(|| {
            for block in 0..360 {
                let n = sizes[block % sizes.len()];
                events.clear();
                if n == 0 {
                    for _ in 0..40 {
                        events.push(0, storm_event(&mut rng));
                    }
                    flushes += 1;
                } else if block % 2 == 0 {
                    // Dense, in host order: up to 300 events in a block.
                    let count = rng.below(300) as usize;
                    let mut at = 0u32;
                    for _ in 0..count {
                        at = (at + rng.below(1 + (2 * n / count.max(1)) as u64) as u32).min(n as u32);
                        events.push(at, storm_event(&mut rng));
                    }
                } else {
                    // Several streams in any order, merged by the buffer's own sort (the VST3 shape).
                    for _ in 0..rng.below(300) {
                        let kind = storm_event(&mut rng);
                        let rank = if kind.is_param() { rng.below(27) as u32 } else { RANK_NOTE };
                        events.push_ranked(rng.below(n as u64 + 1) as u32, rank, kind);
                    }
                    events.sort();
                }
                let status = e.process(&events, &mut l[..n], &mut r[..n]);
                assert!(!status.rejected);
                assert!(l[..n].iter().chain(r[..n].iter()).all(|x| x.is_finite() && x.abs() <= CEILING));
                telemetry.publish(&mut e);
                let m = e.take_meter();
                most_steps = most_steps.max(m.steps_last_tick);
                modes[0] |= m.scan_voices;
                modes[1] |= m.spectrum_voices;
                modes[2] |= m.colony_voices;
                assert_eq!((m.solver_faults, m.readout_faults, m.voice_faults, m.output_faults, m.rejected_calls), (0, 0, 0, 0, 0));
                meter.publish(&m);
                e.drain_note_ends(|_| {
                    ended += 1;
                    true
                });
                // Nobody reads the telemetry for the first half: the rings fill and records are dropped.
                if block > 180 {
                    telemetry.drain_scope(|_, _| {});
                }
                if block % 97 == 96 {
                    e.reset();
                }
                if block % 131 == 130 {
                    e.panic();
                }
                if block % 53 == 52 {
                    e.restore(if block % 2 == 0 { &other } else { &v });
                }
                if block % 61 == 60 {
                    e.release_all();
                }
            }
        });
        assert_eq!(used, HeapUse::NONE, "{fs} Hz: heap activity on the audio path");
        assert!(ended > 100 && flushes == 40, "the run played and ended notes");
        assert!(most_steps == 16, "{fs}: the run reached the substep cap, and never passed it: {most_steps}");
        assert!(modes.iter().all(|n| *n > 0), "{fs}: all three engines sounded: {modes:?}");
        let m = e.take_meter();
        assert!(m.steals > 0 && m.flush_ignored > 0, "steals and ignored flush events were part of the run");
        assert!(telemetry.dropped().0 > 0 && telemetry.dropped().1 > 0, "and so was telemetry pressure on both rings");
    }
}

#[test]
fn faults_rejections_overflows_reseeds_and_resets_do_not_allocate_either() {
    let v = ParamValues::default().with(P::Mode, 2.0).with(P::Evolution, 480.0);
    let mut e = prepared(48_000.0, 512, &v);
    let mut events = EventBuffer::new();
    let mut overflow = EventBuffer::new();
    let mut disorder = EventBuffer::new();
    let mut beyond = EventBuffer::new();
    let mut frame = FieldFrame::new();
    let loaded = ParamValues::default().with(P::Seed, 123.0).with(P::Feed, 0.03).with(P::Evolution, 480.0);
    let (mut l, mut r) = (vec![0.0f32; 1024], vec![0.0f32; 1024]);
    let on = |key: u8, id: i32| native_on(0, key, id);
    let mut seen: Vec<(&str, Meter)> = Vec::with_capacity(16);
    let mut checks = [false; 8];
    let mut captured_at = (0, 0);
    let (_, used) = guarded(|| {
        // A voice fault and its fade.
        for k in 0..8 {
            events.push(0, on(40 + k, k as i32));
        }
        e.process(&events, &mut l, &mut r);
        e.bank_mut().poison(3);
        events.clear();
        e.process(&events, &mut l, &mut r);
        seen.push(("voice fault", e.take_meter()));
        // A burst that exhausts the residual pool.
        for k in 0..40 {
            events.push(1, on(50 + k, 100 + k as i32));
        }
        e.process(&events, &mut l, &mut r);
        // More events than the budget (the buffer refuses to grow), offsets out of order, an offset outside.
        for _ in 0..MAX_EVENTS + 10 {
            overflow.push(0, param(P::Evolution, 2.0));
        }
        checks[0] = e.process(&overflow, &mut l, &mut r).rejected;
        disorder.push(9, on(60, 1));
        disorder.push(8, on(61, 2));
        checks[1] = e.process(&disorder, &mut l, &mut r).rejected;
        beyond.push(5000, on(60, 1));
        checks[2] = e.process(&beyond, &mut l, &mut r).rejected;
        // A flush with automation and notes; a flush over budget.
        events.clear();
        events.push(0, param(P::Width, 0.9));
        events.push(0, on(70, 7));
        events.push(3, param(P::Seed, 5.0));
        e.process(&events, &mut [], &mut []);
        checks[3] = e.process(&overflow, &mut [], &mut []).rejected && e.reseed_pending();
        seen.push(("rejections and flushes", e.take_meter()));
        // The reseed tick, notes into the new field, freeze on and off, a state restore and its tick.
        events.clear();
        for k in 0..8 {
            events.push(k as u32, param(P::Mode, (k % 3) as f64));
            events.push(k as u32, on(40 + 3 * k, 300 + k as i32));
        }
        e.process(&events, &mut l, &mut r);
        checks[4] = e.field().seed() == 5 && !e.reseed_pending();
        events.clear();
        events.push(10, param(P::Freeze, 1.0));
        events.push(900, param(P::Freeze, 0.0));
        e.process(&events, &mut l, &mut r);
        e.restore(&loaded);
        events.clear();
        e.process(&events, &mut l, &mut r);
        checks[5] = e.field().seed() == 123 && *e.values() == loaded;
        // A refused solver candidate: latched, paused; notes keep playing; then a reseed clears it.
        e.field_mut().poison();
        e.process(&events, &mut l, &mut r);
        checks[6] = e.field().fault() == Some(Violation::NonFinite);
        events.push(0, on(90, 400));
        e.process(&events, &mut l, &mut r);
        seen.push(("solver fault", e.take_meter()));
        events.clear();
        events.push(0, param(P::Seed, 6.0));
        e.process(&events, &mut l, &mut r);
        checks[7] = e.field().fault().is_none() && e.field().seed() == 6;
        // A refused readout: the last good one stays.
        e.readouts_mut().poison();
        events.clear();
        e.process(&events, &mut l, &mut r);
        seen.push(("readout fault", e.take_meter()));
        // The ledger filled to the brim and over.
        for round in 0..=(LEDGER_CAPACITY / 512) {
            events.clear();
            for k in 0..512 {
                events.push(0, on((k % 128) as u8, (round * 512 + k) as i32));
            }
            e.process(&events, &mut l, &mut r);
        }
        // Nobody collects the ended notes: the queue drops its oldest, without growing.
        for _ in 0..6 {
            e.process(&events, &mut l, &mut r);
        }
        seen.push(("ledger and note ends", e.take_meter()));
        // Events applied one by one, the frame of the field, the panic button, release-all and the host reset.
        for kind in [
            on(60, 1),
            midi_on(1, 61),
            EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(1, 61) },
            EventKind::Sustain { channel: 0, down: true },
            EventKind::PitchBend { channel: 0, value: -0.5 },
            EventKind::AllNotesOff { channel: 0 },
            EventKind::ResetControllers { channel: 0 },
            EventKind::NoteChoke { addr: NoteAddr::ALL },
            EventKind::AllSoundOff { channel: 3 },
            param(P::Seed, 8.0),
            EventKind::NoteOn { origin: Origin::Midi, channel: 77, key: 1, note_id: -1, velocity: 1.0 },
        ] {
            e.handle(&kind);
        }
        e.capture_frame(&mut frame);
        captured_at = (e.samples(), e.ticks());
        let mut sum = 0u32;
        e.write_frame(|_, word| sum = sum.wrapping_add(word));
        std::hint::black_box(sum);
        e.process(&events, &mut l, &mut r);
        e.panic();
        e.release_all();
        e.drain_note_ends(|_| true);
        seen.push(("before the reset", e.take_meter()));
        e.reset();
        e.process(&events, &mut l, &mut r);
        seen.push(("after the reset", e.take_meter()));
    });
    assert_eq!(used, HeapUse::NONE);
    assert_eq!(checks, [true; 8], "each path was really taken: {checks:?}");
    let at = |name: &str| seen.iter().find(|(n, _)| *n == name).unwrap().1;
    assert_eq!((at("voice fault").voice_faults, at("voice fault").voices), (1, 7), "the faulted voice ended, the other seven play");
    let m = at("rejections and flushes");
    assert!(m.residual_evictions > 0 && m.rejected_calls == 4 && m.flush_ignored == 1, "{m:?}");
    let m = at("solver fault");
    assert!(m.solver_faults == 1 && m.field_flags & flags::FAULT != 0 && m.steps_last_tick == 0 && m.voices > 0, "{m:?}");
    assert_eq!(at("readout fault").readout_faults, 1);
    let m = at("ledger and note ends");
    assert!(m.ledger_overflows >= 1 && m.note_ends_dropped > 0, "{m:?}");
    assert_eq!(at("before the reset").malformed_events, 1);
    let m = at("after the reset");
    assert_eq!((m.solver_faults, m.readout_faults, m.voice_faults, m.rejected_calls, m.ledger_overflows, m.voices), (0, 0, 0, 0, 0, 8));
    assert!(
        (frame.sample(), frame.tick()) == captured_at && captured_at.1 > 0,
        "the frame is the engine's own, of the moment it was taken"
    );
    assert!(l.iter().chain(r.iter()).all(|x| x.is_finite() && x.abs() <= CEILING));
}

#[test]
fn the_audio_side_of_the_transport_never_allocates_or_frees() {
    let v = ParamValues::default().with(P::Evolution, 480.0);
    let mut e = prepared(48_000.0, 1024, &v);
    let mut events = EventBuffer::new();
    let capacities = events.capacities();
    let telemetry = Telemetry::default();
    telemetry.set_enabled(true);
    let meter = SharedMeter::default();
    let queue = EditQueue::new(256);
    let mailbox = RestoreMailbox::default();
    let shared = SharedParams::new(&v);
    let loaded = v.with(P::Seed, 31.0).with(P::Mode, 1.0);
    let (mut l, mut r) = (vec![0.0f32; 4096], vec![0.0f32; 4096]);
    let mut rng = Rng(11);
    let mut seen_restores = 0u32;
    let (mut applied_edits, mut restores, mut full_pushes) = (0u32, 0u32, 0u32);
    let (_, used) = guarded(|| {
        for block in 0..200u32 {
            // The main thread's side, between blocks: edits and now and then a whole patch.
            for _ in 0..3 {
                let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
                let edit = EditEvent { kind: EditKind::Value, id: d.id, value: d.to_plain(rng.unit()), epoch: 0 };
                if !queue.push(edit) {
                    full_pushes += 1;
                }
            }
            if block % 40 == 39 {
                mailbox.post(&loaded, block);
            }
            // The audio thread's block: a restore first, then the edits, then the host's events.
            if let Some((patch, _tag)) = mailbox.take(&mut seen_restores) {
                e.restore(&patch);
                shared.set_all(&patch);
                restores += 1;
            }
            events.clear();
            while let Some(edit) = queue.peek() {
                queue.pop();
                if edit.kind == EditKind::Value {
                    events.push_checked(0, EventKind::param(edit.id, edit.value));
                    shared.set(edit.id, edit.value);
                    applied_edits += 1;
                }
            }
            // A full buffer every tenth block: filled out of order, sorted in place, played.
            let count = if block % 10 == 0 { MAX_EVENTS } else { 64 };
            for _ in events.len()..count {
                let kind = random_event(&mut rng);
                let rank = if kind.is_param() { 3 } else { RANK_NOTE };
                events.push_ranked(rng.below(4097) as u32, rank, kind);
            }
            events.sort();
            let status = e.process(&events, &mut l, &mut r);
            assert!(!status.rejected && events.capacities() == capacities);
            // Nobody reads: after four frames and 16 384 scope frames everything published is dropped.
            telemetry.publish(&mut e);
            meter.publish(&e.take_meter());
            std::hint::black_box(shared.snapshot());
            shared.replace_if(P::Width, shared.get(P::Width), 0.5);
            e.drain_note_ends(|_| true);
        }
        // Deactivation with nothing untaken, and the mailbox skipped at activation.
        std::hint::black_box(settle_untaken_restore(&mailbox, &shared, &mut seen_restores));
        mailbox.skip(&mut seen_restores);
    });
    assert_eq!(used, HeapUse::NONE);
    assert_eq!((restores, applied_edits + full_pushes), (5, 600));
    assert!(applied_edits > 500);
    let (frames_dropped, scope_dropped) = telemetry.dropped();
    assert!(
        frames_dropped > 100 && scope_dropped as usize > 200 * 2048 - SCOPE_RING - 2048,
        "the rings were full: {frames_dropped} {scope_dropped}"
    );
    assert_eq!(meter.seq(), 200);
    // What was published is real: four frames of this engine's field, in order.
    let mut frame = FieldFrame::new();
    let mut taken = 0;
    let mut last_tick = 0;
    while telemetry.take_frame(&mut frame) {
        assert!(taken == 0 || frame.tick() > last_tick);
        last_tick = frame.tick();
        taken += 1;
    }
    assert_eq!(taken, FRAME_RING);
}

#[test]
fn a_tick_never_runs_more_than_sixteen_substeps_whatever_is_asked() {
    // Through the engine: the rate is automated far outside its range on every block, frozen
    // and stopped stretches come and go, seeds change. No tick passes the cap and nothing is
    // caught up afterwards.
    for fs in [32_000.0, 192_000.0] {
        let mut e = prepared(fs, 64, &ParamValues::default());
        let mut events = EventBuffer::new();
        let mut rng = Rng(fs as u64);
        let block = (fs / 60.0) as usize / 2;
        let (mut l, mut r) = (vec![0.0f32; block], vec![0.0f32; block]);
        let (mut steps, mut ticks, mut capped) = (0u64, 0u64, 0u32);
        let mut kind = 0;
        for call in 0..2400 {
            events.clear();
            // One kind of request for a second at a time (long enough for the 40 ms smoother
            // to arrive), repeated on every call.
            if call % 120 == 0 {
                kind = rng.below(8);
            }
            let plain = match kind {
                0 | 1 => 1.0e12,
                2 => f64::MAX,
                3 => 480.0,
                4 => 0.0,
                5 => -1.0e9,
                _ => rng.range(0.0, 480.0),
            };
            events.push(rng.below(block as u64) as u32, param(P::Evolution, plain));
            if call % 97 == 0 {
                events.push(block as u32 - 1, param(P::Freeze, ((call / 97) % 2) as f64));
            }
            if call % 211 == 0 {
                events.push(block as u32 - 1, param(P::Seed, call as f64));
            }
            let before = (e.field().steps(), e.ticks());
            e.process(&events, &mut l, &mut r);
            let m = e.take_meter();
            assert!(m.steps_last_tick <= 16, "{fs}, call {call}: {} substeps in one tick", m.steps_last_tick);
            assert!(e.clock().credit() >= 0.0 && e.clock().credit() < 1.0, "{fs}, call {call}: a whole substep is owed");
            assert!(e.ticks() - before.1 <= 1, "half a tick interval per call");
            // (A reseed starts the count of substeps over; those ticks are judged by the meter alone.)
            if e.ticks() > before.1 && e.field().steps() >= before.0 {
                assert!(e.field().steps() - before.0 <= 16, "{fs}, call {call}");
                steps += e.field().steps() - before.0;
            }
            ticks = e.ticks();
            capped += (m.steps_last_tick == 16) as u32;
            assert_eq!(m.solver_faults, 0);
        }
        assert!(steps <= 16 * ticks && capped > 20, "{fs}: {steps} substeps in {ticks} ticks, {capped} blocks at the cap");
        assert_eq!(*e.values(), e.values().with(P::Evolution, e.values().get(P::Evolution).clamp(0.0, 480.0)), "the patch stayed in range");
    }
    // The clock itself: any finite or infinite request is cut to the cap and leaves no backlog.
    let mut rng = Rng(1);
    let mut clock = Clock::new(48_000);
    for _ in 0..200_000 {
        let requested = match rng.below(6) {
            0 => f64::INFINITY,
            1 => rng.unit() * 1.0e300,
            2 => 480.0,
            _ => rng.unit() * 2000.0,
        };
        assert!(clock.take_steps(requested) <= 16);
        assert!(clock.credit() >= 0.0 && clock.credit() < 1.0, "{requested}: credit {}", clock.credit());
    }
    assert_eq!(clock.take_steps(0.0), 0, "nothing is owed after any of that");
}

#[test]
fn an_extinct_field_and_decayed_resonators_never_reach_subnormal_numbers() {
    let fs = 32_000.0;
    let block = 4096usize;
    // Field-only sound (Anchor 0), the shortest resonator decay, the fastest evolution.
    let base = ParamValues::default().with(P::Evolution, 480.0).with(P::Anchor, 0.0).with(P::ColonyDecay, 0.04).with(P::Sustain, 1.0);
    let chord = |events: &mut EventBuffer| {
        for k in 0..8u8 {
            events.push(0, param(P::Mode, (2 - k % 3) as f64));
            events.push(0, midi_on(0, 36 + 5 * k));
        }
    };
    let (mut l, mut r) = (vec![0.0f32; block], vec![0.0f32; block]);
    // The usual case: the default chemistry keeps its pattern.
    let mut e = prepared(fs, block, &base);
    let mut events = EventBuffer::new();
    chord(&mut events);
    let mut usual = Vec::new();
    for _ in 0..40 {
        let start = std::time::Instant::now();
        e.process(&events, &mut l, &mut r);
        usual.push(start.elapsed().as_secs_f64());
        events.clear();
    }
    assert!(e.field().stats().var_v > 1.0e-4 && e.take_meter().voices == 8, "the usual field is alive");
    usual.sort_by(f64::total_cmp);
    let usual = usual[usual.len() / 2];

    // F = 0.014, k = 0.054: the pattern dies. Without the solver's floor V would spend more
    // than a second of this run below 2.2e-308 (it decays by e^-0.034 per substep: 1e-30 after
    // about 3 s, the subnormal range 22 s in), and a resonator of 40 ms would be there after 28 s.
    let extinct = base.with(P::Feed, 0.014).with(P::Kill, 0.054);
    let mut e = prepared(fs, block, &extinct);
    chord(&mut events);
    let mut took = Vec::new();
    let mut silent_from = None;
    for index in 0..240 {
        let start = std::time::Instant::now();
        let status = e.process(&events, &mut l, &mut r);
        took.push(start.elapsed().as_secs_f64());
        events.clear();
        assert!(e.field().v().iter().all(|x| !x.is_subnormal()), "block {index}: the field holds a subnormal V");
        assert!(e.field().u().iter().all(|x| !x.is_subnormal()), "block {index}: the field holds a subnormal U");
        assert!(!e.bank().has_subnormal(), "block {index}: a resonator holds a subnormal number");
        assert!(l.iter().chain(r.iter()).all(|x| !x.is_subnormal() && x.is_finite()), "block {index}: a subnormal output sample");
        if status.silent && silent_from.is_none() {
            silent_from = Some(index);
        } else if !status.silent {
            silent_from = None;
        }
    }
    let m = e.take_meter();
    assert_eq!((m.voices, m.steps_last_tick, m.solver_faults, m.readout_faults, m.voice_faults), (8, 16, 0, 0, 0));
    assert!(e.field().v().iter().all(|x| *x == 0.0), "the product is exactly extinct, not almost");
    assert!(e.field().u().iter().all(|x| (*x - 1.0).abs() < 1.0e-12), "and the reactant is replenished");
    assert!(m.field_flags & flags::LOW_CONTRAST != 0 && m.contrast == 0.0);
    assert!(e.bank().voices.iter().all(|v| v.resonators().max_modulus() == 0.0), "decayed resonators are exactly zero");
    assert!(silent_from.is_some_and(|at| at < 200), "eight held field-only voices on a flat field are exactly silent: {silent_from:?}");
    // The cost of a block stays what it is. (Subnormal arithmetic would slow a run of blocks
    // tenfold or more; a scheduler hiccup slows one. The slowest stretch of six consecutive
    // blocks, taken by its fastest block, is compared with the usual median.)
    let worst_stretch = took.windows(6).map(|w| w.iter().copied().fold(f64::INFINITY, f64::min)).fold(0.0f64, f64::max);
    println!("blocks of {block} frames at Evolution 480: usual {:.0} µs, worst extinct stretch {:.0} µs", usual * 1e6, worst_stretch * 1e6);
    assert!(
        worst_stretch <= 4.0 * usual,
        "an extinct field costs {:.0} µs a block against the usual {:.0} µs",
        worst_stretch * 1e6,
        usual * 1e6
    );

    // Tiny control values are zero at admission, so they cannot seed subnormal arithmetic.
    let mut e = prepared(48_000.0, 64, &ParamValues::default());
    for id in [P::Injection, P::FieldBlend, P::Width, P::Anchor, P::Sustain, P::Velocity, P::Evolution, P::ColonyExcite, P::ScanX] {
        e.set_param(id, 1.0e-300);
        assert_eq!(e.values().get(id).to_bits(), 0f64.to_bits(), "{id:?}");
    }
    events.push(0, midi_on(0, 60));
    events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 64, note_id: -1, velocity: 1.0e-40 });
    e.process(&events, &mut l[..64], &mut r[..64]);
    assert!(l[..64].iter().all(|x| !x.is_subnormal()));
    assert_eq!(e.take_meter().injections, 0, "a dose of nothing is no injection");
}

/// The files of the audio path contain no lock, no I/O, no formatting, no
/// clock, no thread and no explicit panic outside their tests. (The counting
/// allocator catches heap work at run time; this catches what it cannot see,
/// also on paths the tests above do not reach.)
#[test]
fn audio_path_sources_use_no_locks_io_formatting_threads_or_panics() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let files = [
        "engine.rs",
        "voice.rs",
        "envelope.rs",
        "trig.rs",
        "midi.rs",
        "field/mod.rs",
        "field/clock.rs",
        "field/injection.rs",
        "field/seed.rs",
        "field/solver.rs",
        "readout/mod.rs",
        "readout/colony.rs",
        "readout/scan.rs",
        "readout/spectrum.rs",
        "readout/wavetable.rs",
        "readout/telemetry.rs",
        "rt.rs",
    ];
    let locks = ["Mutex", "RwLock", "Condvar", "try_lock", ".lock()", "Barrier", "park("];
    let forbidden = [
        "println!",
        "eprintln!",
        "print!(",
        "dbg!(",
        "format!(",
        "std::fs",
        "std::io",
        "std::net",
        "std::process",
        "std::env",
        "std::time",
        "Instant::",
        "SystemTime",
        "thread::",
        "panic!(",
        "unreachable!(",
        "todo!(",
        "unimplemented!(",
        ".unwrap()",
        ".expect(",
        "assert!(",
        "assert_eq!(",
        "assert_ne!(",
        "HashMap",
        "HashSet",
        "RandomState",
        "to_string()",
    ];
    let mut scanned = 0;
    for file in files {
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        let code = text.split("#[cfg(test)]").next().unwrap();
        for (n, line) in code.lines().enumerate() {
            let line = line.trim();
            if line.starts_with("//") {
                continue;
            }
            scanned += 1;
            for word in locks {
                assert!(!line.contains(word), "{file}:{}: `{word}`: {line}", n + 1);
            }
            // The transport also holds the editor's side (a bounded backlog, a reader that
            // retries): only its locks are checked here.
            if file == "rt.rs" {
                continue;
            }
            for word in forbidden {
                if line.contains(word) {
                    // Checks that exist only in debug builds or at compile time are not on the audio path.
                    let allowed = line.contains("debug_assert!") || line.starts_with("const { assert!(");
                    assert!(allowed, "{file}:{}: `{word}` on the audio path: {line}", n + 1);
                }
            }
        }
    }
    assert!(scanned > 2000, "the sources were read: {scanned} lines");
}
