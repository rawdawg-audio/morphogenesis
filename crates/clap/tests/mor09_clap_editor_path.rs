//! MOR-07 / MOR-09 (concurrency) at the CLAP adapter: editor edits, host
//! automation and state restores racing each other.
//!
//! The first group drives the adapter's own production functions
//! (`editor_port`, `drain_editor`, `Core::post_restore`, `apply_restore`)
//! with a real engine and real CLAP output event buffers. The second group
//! plays the editor port of an instance against the real `process` and
//! `flush` callbacks of the plugin's C function table (the statically
//! linked adapter, so the instance's core can be reached; see `common`).
//!
//! The rules under test (ADR 0002, ADR 0005): a restore is newer than every
//! edit made before it; every gesture the host saw begin also ends; a full
//! queue is bounded, visible and never breaks a gesture; an editor edit is
//! not part of the host's transaction and survives a rejected call; the
//! panic button silences every note at the next call; whatever needs audio
//! time while the plugin may be asleep asks the host for it; the pictures
//! the editor is given are the plugin's real field and output, and drawing
//! them changes no sample.
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

mod common;

use clack_extensions::params::PluginParams;
use clack_host::events::event_types::{NoteChokeEvent, NoteOnEvent, ParamValueEvent};
use clack_host::events::io::{EventBuffer, OutputEventBuffer, TryPushError};
use clack_host::events::spaces::CoreEventSpace;
use clack_host::events::{Pckn, UnknownEvent};
use clack_host::prelude::{
    AudioPortBuffer, AudioPortBufferType, AudioPorts, InputAudioBuffers, InputEvents, OutputEvents, ProcessStatus,
    StartedPluginAudioProcessor,
};
use clack_host::utils::ClapId;
use common::{call, instantiate_static, load_state, pckn, run, set_patch, silent, start, still, values_of, Returned, TestHost, FS};
use mor_core::analysis::{render_into, Stereo, Timeline};
use mor_core::engine::{Engine, PrepareSpec, FRAME_TICKS, SCOPE_STAGE};
use mor_core::midi::{EventKind, Origin};
use mor_core::params::{ParamId as P, ParamValues, PARAM_COUNT};
use mor_core::readout::telemetry::{at, flags, FieldFrame};
use mor_core::rt::Telemetry;
use mor_core::state::PluginState as MorState;
use morphogenesis_clap::{apply_restore, drain_editor, editor_port, main_thread_flush, settle_restore, Core, GIVE_UP_AFTER};
use std::sync::atomic::Ordering;
use std::sync::Arc;

/// What the host received from one drain, in order.
#[derive(Debug, PartialEq, Clone, Copy)]
enum Out {
    Begin(P),
    Value(P, f64),
    End(P),
}

struct Rig {
    core: Arc<Core>,
    engine: Engine,
    seen: u32,
    epoch: u8,
    renotify: [bool; PARAM_COUNT],
}

impl Rig {
    fn new() -> Rig {
        let core = Arc::new(Core::detached());
        let engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &core.params.snapshot()).unwrap();
        Rig { core, engine, seen: 0, epoch: 0, renotify: [false; PARAM_COUNT] }
    }

    /// One audio block's worth of the adapter's bookkeeping.
    fn block(&mut self) -> Vec<Out> {
        self.block_with(&mut EventBuffer::new())
    }

    fn block_with(&mut self, buffer: &mut EventBuffer) -> Vec<Out> {
        // The plugin's main-thread timer moves backlog entries into the
        // lock-free queue as room appears; here it runs once per block.
        self.core.pump_backlog();
        apply_restore(&self.core, &mut self.engine, &mut self.seen, &mut self.epoch);
        drain_editor(&self.core, &mut self.engine, self.epoch, &mut self.renotify, &mut OutputEvents::from_buffer(buffer));
        buffer
            .iter()
            .filter_map(|e| match e.as_core_event() {
                Some(CoreEventSpace::ParamGestureBegin(g)) => Some(Out::Begin(P::from_id(g.param_id().unwrap().get()).unwrap())),
                Some(CoreEventSpace::ParamGestureEnd(g)) => Some(Out::End(P::from_id(g.param_id().unwrap().get()).unwrap())),
                Some(CoreEventSpace::ParamValue(v)) => Some(Out::Value(P::from_id(v.param_id().unwrap().get()).unwrap(), v.value())),
                _ => None,
            })
            .collect()
    }
}

fn well_formed(events: &[Out]) -> bool {
    let mut open: Option<P> = None;
    for e in events {
        match (*e, open) {
            (Out::Begin(id), None) => open = Some(id),
            (Out::Value(id, _), Some(o)) if id == o => {}
            (Out::End(id), Some(o)) if id == o => open = None,
            _ => return false,
        }
    }
    open.is_none()
}

#[test]
fn an_editor_gesture_reaches_the_engine_and_the_host_exactly_once() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    assert!(port.begin(P::Evolution));
    port.set(P::Evolution, 225.0);
    port.set(P::Evolution, 250.0);
    port.end(P::Evolution);
    // Visible to the host's `get_value` and to a state save at once, before any audio block.
    assert_eq!(rig.core.params.get(P::Evolution), 250.0);
    assert_eq!(rig.engine.values().get(P::Evolution), 180.0, "the engine has not run yet");
    let out = rig.block();
    assert_eq!(
        out,
        vec![Out::Begin(P::Evolution), Out::Value(P::Evolution, 225.0), Out::Value(P::Evolution, 250.0), Out::End(P::Evolution)]
    );
    assert_eq!(rig.engine.values().get(P::Evolution), 250.0);
    assert!(rig.block().is_empty(), "delivered once, not again");
    // Values are exact plain values, and out-of-range ones are clamped on the way in.
    assert!(port.begin(P::Attack));
    port.set(P::Attack, 123.456_789_012_345);
    port.set(P::Attack, 99_999.0);
    port.set(P::Attack, f64::NAN);
    port.end(P::Attack);
    let out = rig.block();
    assert_eq!(
        out,
        vec![Out::Begin(P::Attack), Out::Value(P::Attack, 123.456_789_012_345), Out::Value(P::Attack, 10_000.0), Out::End(P::Attack)]
    );
    assert_eq!(rig.core.params.get(P::Attack), 10_000.0);
    // A choice edited from the editor arrives as a whole step, in the store, the engine and the report alike.
    assert!(port.begin(P::Mode));
    port.set(P::Mode, 1.6);
    port.end(P::Mode);
    assert_eq!(rig.core.params.get(P::Mode), 2.0);
    assert_eq!(rig.block(), vec![Out::Begin(P::Mode), Out::Value(P::Mode, 2.0), Out::End(P::Mode)]);
    assert_eq!(rig.engine.values().get(P::Mode), 2.0);
    // The Reseed button is a Seed gesture like any other (TDD §7): the engine schedules a new field.
    assert!(!rig.engine.reseed_pending());
    assert!(port.begin(P::Seed));
    port.set(P::Seed, 2027.0);
    port.end(P::Seed);
    assert_eq!(rig.block(), vec![Out::Begin(P::Seed), Out::Value(P::Seed, 2027.0), Out::End(P::Seed)]);
    assert!(rig.engine.reseed_pending(), "a new seed from the editor reseeds on the next tick");
}

#[test]
fn an_edit_queued_before_a_restore_cannot_override_it() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    // The editor is in the middle of a drag; its values are still queued.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.80);
    port.set(P::Width, 0.85);
    // The host restores a state (main thread) before the audio thread ran.
    let restored = ParamValues::default().with(P::Width, 0.10).with(P::Evolution, 290.0);
    rig.core.post_restore(&restored);
    assert_eq!(rig.core.params.snapshot(), restored, "the host reads the restored patch at once");
    assert_eq!(port.restore_generation(), 1);
    // The editor (which has not noticed yet) ends its drag.
    port.end(P::Width);
    let out = rig.block();
    assert_eq!(out, vec![Out::Begin(P::Width), Out::End(P::Width)], "the stale values are dropped; the gesture still opens and closes");
    assert_eq!(*rig.engine.values(), restored, "the engine holds the restored patch, untouched by the older edits");
    assert_eq!(rig.core.params.snapshot(), restored);
    // An edit made after the restore is newer and does apply.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.33);
    port.end(P::Width);
    let out = rig.block();
    assert_eq!(out, vec![Out::Begin(P::Width), Out::Value(P::Width, 0.33), Out::End(P::Width)]);
    assert_eq!(rig.engine.values().get(P::Width), 0.33);
}

#[test]
fn an_edit_made_after_a_restore_waits_for_the_restore_to_arrive() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    let restored = ParamValues::default().with(P::ScanX, 0.9);
    rig.core.post_restore(&restored);
    // The user edits on top of the restored patch before the audio thread has taken it.
    assert!(port.begin(P::ScanX));
    port.set(P::ScanX, 0.25);
    port.end(P::ScanX);
    // Drain *without* taking the restore first (as if the mailbox read lost a race this block).
    let mut buffer = EventBuffer::new();
    drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut buffer));
    assert_eq!(buffer.len(), 0, "an edit from a newer generation is not applied to the older patch");
    assert_eq!(rig.engine.values().get(P::ScanX), 0.5);
    assert!(!rig.engine.reseed_pending(), "the restore has not arrived");
    // Next block the restore arrives (and with it the request for a new field), then the edit lands on top of it.
    let out = rig.block();
    assert_eq!(out, vec![Out::Begin(P::ScanX), Out::Value(P::ScanX, 0.25), Out::End(P::ScanX)]);
    assert_eq!(rig.engine.values().get(P::ScanX), 0.25);
    assert_eq!(rig.core.params.get(P::ScanX), 0.25);
    assert!(rig.engine.reseed_pending(), "a restore asks for the field to be written anew on the next tick");
}

#[test]
fn many_restores_and_edits_interleaved_always_end_on_the_newest_writer() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    let mut expected = 180.0;
    for round in 0..200u32 {
        let from_editor = 50.0 + (round % 19) as f64 * 10.0;
        let from_state = 55.0 + (round % 17) as f64 * 10.0;
        match round % 4 {
            // edit, then restore: the restore wins
            0 => {
                assert!(port.begin(P::Evolution));
                port.set(P::Evolution, from_editor);
                port.end(P::Evolution);
                rig.core.post_restore(&ParamValues::default().with(P::Evolution, from_state));
                expected = from_state;
            }
            // restore, then edit: the edit wins
            1 => {
                rig.core.post_restore(&ParamValues::default().with(P::Evolution, from_state));
                assert!(port.begin(P::Evolution));
                port.set(P::Evolution, from_editor);
                port.end(P::Evolution);
                expected = from_editor;
            }
            // two restores back to back: the later one wins
            2 => {
                rig.core.post_restore(&ParamValues::default().with(P::Evolution, from_editor));
                rig.core.post_restore(&ParamValues::default().with(P::Evolution, from_state));
                expected = from_state;
            }
            // nothing but an audio block
            _ => {}
        }
        let out = rig.block();
        assert!(well_formed(&out), "round {round}: {out:?}");
        assert_eq!(rig.engine.values().get(P::Evolution), expected, "round {round}: the engine");
        assert_eq!(rig.core.params.get(P::Evolution), expected, "round {round}: what the host reads back");
    }
    // The generation counter wrapped (more than 64 restores) without confusing old and new.
    assert!(rig.core.restores() > 64);
}

#[test]
fn a_flood_of_edits_is_bounded_visible_and_never_breaks_a_gesture() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    // No audio block runs: 20 000 gestures on several parameters pile up.
    let ids = [P::Evolution, P::Feed, P::Width, P::ScanX];
    let mut accepted = 0;
    for i in 0..20_000usize {
        let id = ids[i % ids.len()];
        if port.begin(id) {
            accepted += 1;
            port.set(id, id.desc().to_plain((i % 100) as f64 / 100.0));
            port.end(id);
        }
    }
    assert!(accepted > 1_000 && accepted < 20_000, "some gestures fit, the rest were refused: {accepted}");
    assert!(port.rejected_edits() > 0, "the refusals are counted for the editor to show");
    // Everything that was accepted comes out as whole gestures, in order, over as many blocks as it takes.
    let mut all = Vec::new();
    let mut blocks = 0;
    loop {
        let out = rig.block();
        if out.is_empty() {
            break;
        }
        all.extend(out);
        blocks += 1;
        assert!(blocks < 100, "the queue never emptied");
    }
    assert!(well_formed(&all), "a gesture was split or left open");
    assert_eq!(all.iter().filter(|e| matches!(e, Out::Begin(_))).count(), accepted, "every accepted gesture reached the host, no other");
    assert!(blocks > 1, "more than one block was needed: the lock-free queue is smaller than the backlog");
    // The editor works normally afterwards.
    assert!(port.begin(P::Evolution));
    port.set(P::Evolution, 150.0);
    port.end(P::Evolution);
    assert_eq!(rig.block(), vec![Out::Begin(P::Evolution), Out::Value(P::Evolution, 150.0), Out::End(P::Evolution)]);
    assert_eq!(rig.engine.values().get(P::Evolution), 150.0);
}

/// A host output list that takes `room` events and refuses the rest.
struct Limited {
    room: usize,
    taken: Vec<Out>,
}

impl OutputEventBuffer for Limited {
    fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
        if self.room == 0 {
            return Err(TryPushError::new());
        }
        self.room -= 1;
        let id = |raw: Option<clack_plugin::utils::ClapId>| P::from_id(raw.unwrap().get()).unwrap();
        match event.as_core_event() {
            Some(CoreEventSpace::ParamGestureBegin(g)) => self.taken.push(Out::Begin(id(g.param_id()))),
            Some(CoreEventSpace::ParamGestureEnd(g)) => self.taken.push(Out::End(id(g.param_id()))),
            Some(CoreEventSpace::ParamValue(v)) => self.taken.push(Out::Value(id(v.param_id()), v.value())),
            _ => {}
        }
        Ok(())
    }
}

#[test]
fn a_full_host_output_queue_delays_events_but_loses_none_and_keeps_their_order() {
    let edits = [(P::Evolution, 250.0), (P::Feed, 0.04), (P::Width, 0.2)];
    let want: Vec<Out> = edits.iter().flat_map(|(id, v)| [Out::Begin(*id), Out::Value(*id, *v), Out::End(*id)]).collect();
    // `room` events are accepted per block, the rest refused: 0 for the
    // first blocks, then every pattern from one event per block upwards.
    for room in 1..=4usize {
        let mut rig = Rig::new();
        let port = editor_port(&rig.core);
        for (id, v) in edits {
            assert!(port.begin(id));
            port.set(id, v);
            port.end(id);
        }
        // What the host reads back is the edit, at once.
        assert_eq!(rig.core.params.get(P::Evolution), 250.0);
        // The host's output list refuses everything: nothing is consumed and nothing is lost.
        for _ in 0..3 {
            let mut full = Limited { room: 0, taken: Vec::new() };
            drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut full));
            assert!(full.taken.is_empty());
        }
        let mut seen = Vec::new();
        for _ in 0..40 {
            let mut some = Limited { room, taken: Vec::new() };
            drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut some));
            seen.extend(some.taken);
        }
        assert_eq!(seen, want, "room for {room} per block: every gesture begins, carries its value and ends, in order");
        assert_eq!(
            (rig.engine.values().get(P::Evolution), rig.engine.values().get(P::Feed), rig.engine.values().get(P::Width)),
            (250.0, 0.04, 0.2)
        );
        assert!(rig.renotify.iter().all(|r| !r), "nothing is owed to the host any more");
        assert!(rig.block().is_empty());
    }
}

#[test]
fn a_value_the_audio_thread_published_after_a_restore_was_posted_does_not_survive_it() {
    let mut rig = Rig::new();
    rig.block();
    // Block k is running. The main thread loads a state...
    rig.core.post_restore(&ParamValues::default().with(P::Feed, 0.06));
    // ...and the audio thread, which has not seen it yet, publishes an
    // automation point of the old patch (what it does after an accepted call).
    rig.core.params.set(P::Feed, 0.02);
    // Block k+1 takes the restore.
    rig.block();
    assert_eq!(rig.engine.values().get(P::Feed), 0.06);
    assert_eq!(rig.core.params.get(P::Feed), 0.06, "what the host reads back and saves is what the engine plays");
}

#[test]
fn a_restore_the_audio_thread_never_took_survives_deactivation() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    rig.block();
    // Block k is running and has already looked for a restore. The main
    // thread loads a state...
    rig.core.post_restore(&ParamValues::default().with(P::Feed, 0.06));
    // ...block k publishes an automation point of the old patch...
    rig.core.params.set(P::Feed, 0.02);
    // ...and the user moves Pitch Anchor after the load.
    assert!(port.begin(P::Anchor));
    port.set(P::Anchor, 0.9);
    port.end(P::Anchor);
    // No further block: the host deactivates (the audio thread has stopped).
    settle_restore(&rig.core, &mut rig.seen);
    assert_eq!(rig.core.params.get(P::Feed), 0.06, "the restore is what the host reads back, not the older automation");
    // While inactive the host flushes: the edit made after the restore is reported and stands.
    let mut out = EventBuffer::new();
    main_thread_flush(&rig.core, &InputEvents::from_buffer(&EventBuffer::new()), &mut OutputEvents::from_buffer(&mut out));
    assert_eq!(rig.core.params.get(P::Anchor), 0.9, "the edit made after the restore is newer than it");
    // Activation builds the engine from the store: the restored patch with the later edit.
    let engine = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &rig.core.params.snapshot()).unwrap();
    assert_eq!((engine.values().get(P::Feed), engine.values().get(P::Anchor)), (0.06, 0.9));
}

#[test]
fn a_host_that_keeps_refusing_reports_does_not_hold_back_the_edits() {
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    let edits = [(P::Evolution, 250.0), (P::Feed, 0.04), (P::Width, 0.2)];
    for (id, v) in edits {
        assert!(port.begin(id));
        port.set(id, v);
        port.end(id);
    }
    // The host refuses every output event, for good. After at most 16 blocks
    // per stuck report (about 85 ms at 48 kHz and 256 frames), the edits flow.
    const { assert!(GIVE_UP_AFTER <= 16, "the stall a refusing host can cause is bounded") };
    for _ in 0..48 {
        let mut none = Limited { room: 0, taken: Vec::new() };
        drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut none));
    }
    for (id, v) in edits {
        assert_eq!(rig.engine.values().get(id), v, "{id:?}: the engine plays the edit");
        assert_eq!(rig.core.params.get(id), v, "{id:?}: and the host reads back what it plays");
    }
    assert_eq!(port.refused_reports(), 6, "the three gestures' begin and end reports were dropped, and counted");
    // When the host takes events again the values it missed are reported, and new gestures are whole.
    assert!(port.begin(P::Anchor));
    port.set(P::Anchor, 0.7);
    port.end(P::Anchor);
    let seen = rig.block();
    assert!(seen.contains(&Out::Value(P::Evolution, 250.0)) && seen.contains(&Out::Value(P::Feed, 0.04)));
    assert!(seen.ends_with(&[Out::Begin(P::Anchor), Out::Value(P::Anchor, 0.7), Out::End(P::Anchor)]), "{seen:?}");
    assert_eq!(port.refused_reports(), 6);
}

#[test]
fn a_host_that_refuses_for_a_while_still_gets_every_gesture() {
    // Up to GIVE_UP_AFTER - 1 refused attempts in a row lose nothing.
    let mut rig = Rig::new();
    let port = editor_port(&rig.core);
    assert!(port.begin(P::Evolution));
    port.set(P::Evolution, 200.0);
    port.end(P::Evolution);
    for _ in 0..GIVE_UP_AFTER - 1 {
        let mut none = Limited { room: 0, taken: Vec::new() };
        drain_editor(&rig.core, &mut rig.engine, rig.epoch, &mut rig.renotify, &mut OutputEvents::from_buffer(&mut none));
    }
    assert_eq!(rig.block(), vec![Out::Begin(P::Evolution), Out::Value(P::Evolution, 200.0), Out::End(P::Evolution)]);
    assert_eq!(port.refused_reports(), 0);
}

#[test]
fn a_value_the_full_backlog_refuses_is_not_published_either() {
    let rig = Rig::new();
    let port = editor_port(&rig.core);
    let before = rig.core.params.get(P::Evolution);
    assert!(port.begin(P::Evolution));
    // Nobody drains: fill the backlog with other gestures until it refuses.
    let mut rounds = 0;
    while port.rejected_edits() == 0 {
        for id in P::ALL {
            if id != P::Evolution && port.begin(id) {
                port.set(id, id.desc().min);
                port.end(id);
            }
        }
        rounds += 1;
        assert!(rounds < 100_000, "the backlog never filled");
    }
    let refused = port.rejected_edits();
    port.set(P::Evolution, 290.0);
    assert!(port.rejected_edits() > refused, "the value was expected to be refused by the full backlog");
    assert_eq!(rig.core.params.get(P::Evolution), before, "a refused edit must not be what the host reads back");
    // The gesture that was begun can still be ended.
    port.end(P::Evolution);
}

#[test]
fn editor_threads_and_restores_running_concurrently_stay_consistent() {
    // A real second thread plays the editor while this thread plays the
    // host main thread (restores) and the audio thread (blocks).
    let mut rig = Rig::new();
    let core = rig.core.clone();
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let made = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let editor = {
        let (stop, made) = (stop.clone(), made.clone());
        std::thread::spawn(move || {
            let port = editor_port(&core);
            let mut n = 0u64;
            while !stop.load(Ordering::Relaxed) {
                if port.begin(P::Evolution) {
                    port.set(P::Evolution, 50.0 + (n % 100) as f64 * 1.9);
                    port.end(P::Evolution);
                }
                n += 1;
                made.store(n, Ordering::Relaxed);
                if n % 64 == 0 {
                    std::thread::yield_now();
                }
            }
            n
        })
    };
    // The two threads have to overlap: wait until the editor is editing.
    while made.load(Ordering::Relaxed) == 0 {
        std::thread::yield_now();
    }
    let mut all = Vec::new();
    // At least 3000 blocks, and on until the editor thread has made a few hundred gestures: on a
    // machine with few cores (a CI runner) it gets little time while this thread runs blocks, and
    // a fixed number of rounds says nothing about how much the two overlapped.
    let mut round = 0u32;
    while round < 3_000 || (made.load(Ordering::Relaxed) < 500 && round < 2_000_000) {
        round += 1;
        if round % 64 == 0 {
            std::thread::yield_now();
        }
        if round % 7 == 0 {
            rig.core.post_restore(&ParamValues::default().with(P::Evolution, 60.0 + (round % 13) as f64 * 10.0));
        }
        all.extend(rig.block());
        // After every block the engine and the published value are each one of the rates somebody wrote.
        let (engine, shown) = (rig.engine.values().get(P::Evolution), rig.core.params.get(P::Evolution));
        assert!((50.0..=240.0).contains(&engine) && (50.0..=240.0).contains(&shown), "{engine} {shown}");
    }
    stop.store(true, Ordering::Relaxed);
    let edits = editor.join().unwrap();
    // Drain what is left; once everything is quiet the engine and the host-visible value agree.
    for _ in 0..100 {
        all.extend(rig.block());
    }
    assert!(well_formed(&all), "gestures were torn by the race");
    assert_eq!(rig.engine.values().get(P::Evolution), rig.core.params.get(P::Evolution), "engine and host-visible value agree at rest");
    assert!(edits >= 500, "the editor thread really ran ({edits} gestures in {round} blocks)");
}

// ---- The editor port against the real callbacks ---------------------------

fn native_on(channel: u8, key: u8, note_id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity }
}

/// One real `process` call of `frames` frames.
fn block(proc_: &mut StartedPluginAudioProcessor<TestHost>, ev: &EventBuffer, frames: usize) -> (Stereo, Returned) {
    let mut out = Stereo::silence(frames);
    let mut back = Returned::default();
    call(proc_, ev, &mut out, 0, &mut back);
    (out, back)
}

/// One real zero-frame `flush` on the audio thread; what the plugin sent back.
fn flush(proc_: &mut StartedPluginAudioProcessor<TestHost>, ev: &EventBuffer) -> Returned {
    let mut out = EventBuffer::new();
    {
        let mut handle = proc_.plugin_handle();
        let params = handle.get_extension::<PluginParams>().unwrap();
        params.flush_active(&mut handle, &InputEvents::from_buffer(ev), &mut OutputEvents::from_buffer(&mut out));
    }
    let mut back = Returned::default();
    common::collect(&out, 0, &mut back);
    back
}

#[test]
fn the_panic_button_silences_sounding_notes_through_the_real_process_callback() {
    let (mut inst, core) = instantiate_static();
    // Frozen, so that rest follows the panic and the plugin can be seen going to sleep.
    set_patch(&mut inst, &still());
    let port = editor_port(&core);
    let mut proc_ = start(&mut inst, 256);
    // Three native notes and a MIDI note under a held pedal, with a bend.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 57, 1, 1.0));
    t.at(0, native_on(0, 64, 2, 1.0));
    t.at(0, native_on(3, 72, 3, 1.0));
    t.note(0, 100, 5, 40, 1.0);
    t.at(0, EventKind::Sustain { channel: 5, down: true });
    t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
    let (playing, back) = run(&mut proc_, &mut t, 4_096, &[256]);
    assert!(playing.peak() > 0.02 && back.note_ends.is_empty());
    let processes = inst.counters.processes.load(Ordering::Relaxed);
    // The user presses the panic button (the editor's thread).
    port.panic();
    assert_eq!(inst.counters.processes.load(Ordering::Relaxed), processes + 1, "the host is asked to process, should it be idling");
    // The very next call: every native note is reported as ended at its first frame, and the output
    // is exact silence from that frame on (there is no latency and nothing to drain).
    let (after, back) = block(&mut proc_, &EventBuffer::new(), 256);
    let mut ended: Vec<(u64, i32)> = back.note_ends.iter().map(|e| (e.0, e.3)).collect();
    ended.sort();
    assert_eq!(ended, vec![(0, 1), (0, 2), (0, 3)], "the three native notes ended at the panic; the MIDI note ends unreported");
    assert!(after.l.iter().chain(after.r.iter()).all(|v| v.to_bits() == 0), "exact silence from the panic on");
    assert_eq!(back.statuses[0].1, ProcessStatus::Continue, "the bend is still on its way back to centre");
    // The pedal was lifted and ownership forgotten: nothing comes back, and the plugin goes to sleep once the bend is back at centre.
    let mut none = Timeline::new();
    let (quiet, back) = run(&mut proc_, &mut none, 48_000, &[256]);
    assert_eq!(quiet.peak(), 0.0);
    assert!(back.note_ends.is_empty());
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep);
    // The patch is untouched and a new note plays; the panic happens once, not on every call.
    assert_eq!(values_of(&mut inst), still());
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 9), 1.0));
    let (again, _) = block(&mut proc_, &ev, 2_048);
    let (held, back) = block(&mut proc_, &EventBuffer::new(), 2_048);
    assert!(again.peak() > 0.01 && held.peak() > 0.01 && back.note_ends.is_empty());
    // The field is not the panic button's business: the whole run is the engine's with `Engine::panic`
    // at that call boundary, the note after it included (same field, same clock).
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, &still()).unwrap();
    let (want_playing, _) = render_into(&mut engine, &mut t, 4_096, &[256]);
    engine.panic();
    let (want_quiet, _) = render_into(&mut engine, &mut none, 256 + 48_000, &[256]);
    let mut note = Timeline::new();
    note.at(0, native_on(0, 60, 9, 1.0));
    let (want_again, _) = render_into(&mut engine, &mut note, 2_048, &[2_048]);
    assert!(playing.bit_equal(&want_playing) && want_quiet.peak() == 0.0);
    assert!(again.bit_equal(&want_again), "{:?}", again.difference(&want_again));
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn an_editor_edit_wakes_a_sleeping_plugin_and_survives_a_rejected_call() {
    let (mut inst, core) = instantiate_static();
    // A frozen field: at rest from the start, the plugin tells the host it may stop calling.
    set_patch(&mut inst, &still());
    let port = editor_port(&core);
    let mut proc_ = start(&mut inst, 256);
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);
    assert_eq!(core.sleeps(), 1);
    let blocks = core.blocks_processed();
    // The host stops calling `process`. The user turns a knob.
    let (callbacks, flushes, processes) = (
        inst.counters.get(&inst.counters.callbacks),
        inst.counters.get(&inst.counters.flushes),
        inst.counters.get(&inst.counters.processes),
    );
    assert!(port.begin(P::Evolution));
    port.set(P::Evolution, 300.0);
    port.end(P::Evolution);
    assert_eq!(values_of(&mut inst).get(P::Evolution), 300.0, "the host reads the edit back at once");
    assert!(
        inst.counters.get(&inst.counters.callbacks) > callbacks,
        "no audio block is taking the edits: the plugin asks for its main thread"
    );
    // The host answers on its main thread; the plugin asks for a flush there.
    inst.plugin.call_on_main_thread_callback();
    assert!(inst.counters.get(&inst.counters.flushes) > flushes, "with edits waiting and no audio running, a flush is requested");
    assert_eq!(core.blocks_processed(), blocks, "no process call happened in between");
    // The host flushes on the audio thread (the plugin is active): the gesture is reported whole, exactly once.
    let back = flush(&mut proc_, &EventBuffer::new());
    assert_eq!(back.gestures, vec![(true, P::Evolution), (false, P::Evolution)]);
    assert_eq!(back.values, vec![(P::Evolution, 300.0)]);
    // No time passes in a flush and the rate now glides: the plugin asks to be processed.
    assert!(inst.counters.get(&inst.counters.processes) > processes, "the flushed edit needs audio time: request_process");
    // Processed again, it stays awake while the control glides and then, the field still frozen, sleeps again.
    let mut none = Timeline::new();
    let (quiet, back) = run(&mut proc_, &mut none, 48_000, &[256]);
    assert_eq!(quiet.peak(), 0.0);
    assert_eq!(back.statuses[0].1, ProcessStatus::Continue);
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep);
    assert!(back.values.is_empty() && back.gestures.is_empty(), "reported once, not again");

    // The user lets the field run (Freeze off) while the plugin sleeps: the same path, and from then on
    // the plugin stays awake, in exact silence, for as long as the field evolves.
    let (sleeps, processes) = (core.sleeps(), inst.counters.get(&inst.counters.processes));
    assert!(port.begin(P::Freeze));
    port.set(P::Freeze, 0.0);
    port.end(P::Freeze);
    inst.plugin.call_on_main_thread_callback();
    let back = flush(&mut proc_, &EventBuffer::new());
    assert_eq!((back.gestures, back.values), (vec![(true, P::Freeze), (false, P::Freeze)], vec![(P::Freeze, 0.0)]));
    assert!(
        inst.counters.get(&inst.counters.processes) > processes,
        "the field is in motion and no time passes in a flush: request_process"
    );
    let (quiet, back) = run(&mut proc_, &mut none, 48_000, &[256]);
    assert!(quiet.l.iter().chain(quiet.r.iter()).all(|v| v.to_bits() == 0), "nothing sounds");
    assert!(back.statuses.iter().all(|s| s.1 == ProcessStatus::Continue), "an evolving field keeps the plugin awake");
    assert_eq!(core.sleeps(), sleeps);

    // An editor edit is not part of the host's transaction: a call the engine rejects
    // discards the host's values and keeps the editor's.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.9);
    port.end(P::Width);
    let mut ev = EventBuffer::new();
    ev.push(&ParamValueEvent::new(20, ClapId::new(P::ScanX.id()), Pckn::match_all(), 0.7));
    ev.push(&ParamValueEvent::new(10, ClapId::new(P::Evolution.id()), Pckn::match_all(), 60.0)); // out of order
    let rejected = core.rejected_calls();
    let (out, back) = block(&mut proc_, &ev, 256);
    assert_eq!(core.rejected_calls(), rejected + 1);
    assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0));
    assert_eq!(back.gestures, vec![(true, P::Width), (false, P::Width)], "the editor's gesture is reported in the rejected call too");
    assert_eq!(back.values, vec![(P::Width, 0.9)]);
    let v = values_of(&mut inst);
    assert_eq!(
        (v.get(P::Width), v.get(P::ScanX), v.get(P::Evolution)),
        (0.9, 0.5, 300.0),
        "the edit stands; the host's values were discarded"
    );
    assert_eq!(v, still().with(P::Evolution, 300.0).with(P::Freeze, 0.0).with(P::Width, 0.9));
    // And the engine plays exactly that patch: Width 0.9 is in effect for a note now.
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
    let (got, _) = block(&mut proc_, &ev, 4_096);
    assert!(got.peak() > 0.01);
    assert_ne!(got.l, got.r, "Width 0.9 is in effect");
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn the_field_frames_scope_and_meter_the_editor_reads_are_the_plugin_s_real_field_and_output() {
    let (mut inst, core) = instantiate_static();
    let port = editor_port(&core);
    let telemetry = port.telemetry().expect("the adapter gives the editor its telemetry");
    assert!(!telemetry.is_enabled(), "nothing is published while no editor is open");
    let mut proc_ = start(&mut inst, 512);
    // The same calls through the engine, published through a telemetry of its own exactly as the adapter does.
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, &ParamValues::default()).unwrap();
    let reference = Telemetry::default();
    let mut note = Timeline::new();
    note.at(0, native_on(0, 57, 1, 1.0));
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 57, 1), 1.0));
    let (_, _) = block(&mut proc_, &ev, 512);
    let _ = render_into(&mut engine, &mut note, 512, &[512]);
    reference.publish(&mut engine);
    let mut frame = FieldFrame::new();
    let mut scope_frames = 0;
    telemetry.drain_scope(|_, _| scope_frames += 1);
    assert!(!telemetry.take_frame(&mut frame) && scope_frames == 0, "closed editor: nothing published");
    // The editor opens.
    telemetry.set_enabled(true);
    reference.set_enabled(true);
    let mut heard = Vec::new();
    let mut scope = Vec::new();
    let mut frames = Vec::new();
    let mut want_frame = FieldFrame::new();
    let mut none = Timeline::new();
    let calls = 96_000 / 512;
    for call in 0..calls {
        // Half way: the host loads a state with another seed. The field in the pictures starts over.
        if call == calls / 2 {
            let restored = ParamValues::default().with(P::Seed, 4.0);
            assert!(load_state(&mut inst, &MorState::new(restored).to_bytes()));
            engine.restore(&restored);
        }
        let (out, _) = block(&mut proc_, &EventBuffer::new(), 512);
        heard.extend(out.l.iter().zip(out.r.iter()).map(|(l, r)| (*l, *r)));
        telemetry.drain_scope(|l, r| scope.push((l, r)));
        let _ = render_into(&mut engine, &mut none, 512, &[512]);
        reference.publish(&mut engine);
        reference.drain_scope(|_, _| {});
        let mut published = 0;
        while telemetry.take_frame(&mut frame) {
            published += 1;
            assert!(reference.take_frame(&mut want_frame), "call {call}: the engine published no frame here");
            assert!(frame == want_frame, "call {call}: the published frame is not the engine's field, word for word");
            frames.push(frame.clone());
        }
        assert!(published <= 1, "call {call}: at most one frame per call");
        assert!(!reference.take_frame(&mut want_frame), "call {call}: the engine published a frame the plugin did not");
    }
    const { assert!(SCOPE_STAGE >= 512, "a 512-frame call is staged whole") };
    assert_eq!(scope.len(), calls * 512);
    assert!(
        scope.iter().zip(heard.iter()).all(|(a, b)| a.0.to_bits() == b.0.to_bits() && a.1.to_bits() == b.1.to_bits()),
        "the scope is the output, sample for sample"
    );
    assert!(heard.iter().any(|s| s.0 != 0.0));
    // At most 30 frames a second (every second 60 Hz tick), and that many: two seconds were rendered.
    assert_eq!(FRAME_TICKS, 2);
    assert!((58..=61).contains(&frames.len()), "{} frames in two seconds", frames.len());
    assert!(frames.windows(2).all(|w| w[1].tick() > w[0].tick() && w[1].sample() > w[0].sample()), "frames are in tick order");
    // The first one is the picture an editor gets as it opens (the frame that was due and nobody had
    // taken); from then on never more often than every second tick.
    assert_eq!(frames[0].sample(), 1_024, "a picture at the end of the first call after the editor opened");
    assert!(frames[1..].windows(2).all(|w| w[1].tick() - w[0].tick() >= FRAME_TICKS as u64), "never more often than every second tick");
    // The pictures are a live field: it evolves at the patch's rate (6 substeps a tick), its cells move,
    // and it is not flagged frozen, faulted or a preview.
    let reloaded = frames.iter().position(|f| f.word(at::SEED) == 4).expect("frames of the loaded state's field");
    let (first, middle, restarted, last) = (&frames[0], &frames[reloaded - 1], &frames[reloaded], &frames[frames.len() - 1]);
    assert_eq!((first.word(at::SEED), middle.word(at::SEED)), (2026, 2026));
    assert_eq!(first.word(at::STEPS), 6);
    assert_eq!(first.flags() & (flags::FROZEN | flags::FAULT | flags::STOPPED | flags::PREVIEW | flags::AFTER_GAP), 0);
    assert!(middle.model_time() > first.model_time() + 100.0, "model time advances: {} -> {}", first.model_time(), middle.model_time());
    assert!((0..64).any(|x| (0..64).any(|y| middle.v(x, y) != first.v(x, y))), "the field moved");
    assert!((0..64).all(|x| (0..64).all(|y| (0.0..=1.0).contains(&middle.u(x, y)) && middle.v(x, y) >= 0.0)));
    // The state load wrote the field anew from the new seed on the next tick: model time started
    // over (at most two ticks of 6 substeps of 0.5 by the time of its first picture) and runs on from there.
    assert!(
        restarted.model_time() <= 6.0 && restarted.model_time() < middle.model_time(),
        "the loaded state restarted the field: {} then {}",
        middle.model_time(),
        restarted.model_time()
    );
    assert!(last.word(at::SEED) == 4 && last.model_time() > restarted.model_time() + 100.0);
    assert_eq!(telemetry.dropped(), (0, 0));
    // The meter is real too: the one voice on Scan, the rate, the field's clock.
    let (meter, seq) = port.meter().expect("a meter path").expect("a complete reading");
    assert!(seq > 0 && meter.voices == 1 && meter.sample_rate == FS as f32);
    assert_eq!((meter.scan_voices, meter.spectrum_voices, meter.colony_voices), (1, 0, 0));
    assert_eq!((meter.ticks, meter.steps_last_tick), ((512 + 96_000) / 800, 6));
    assert!(meter.model_time > 0.0 && meter.contrast > 0.0 && meter.injections >= 1);
    assert_eq!((meter.solver_faults, meter.readout_faults, meter.voice_faults, meter.output_faults, meter.rejected_calls), (0, 0, 0, 0, 0));
    inst.plugin.deactivate(proc_.stop_processing());

    // Audio is the same with the editor open or closed (telemetry on or off, drained or full).
    let render = |enabled: bool, drain: bool| -> Stereo {
        let (mut inst, core) = instantiate_static();
        let port = editor_port(&core);
        port.telemetry().unwrap().set_enabled(enabled);
        let mut proc_ = start(&mut inst, 512);
        let mut t = Timeline::new();
        t.note_id(0, 20_000, 0, 57, 1, 1.0).note_id(3_000, 9_000, 0, 64, 2, 0.6);
        t.param(10_000, P::Mode, 1.0).note_id(12_000, 9_000, 1, 52, 3, 0.9);
        t.param(22_000, P::Mode, 2.0).note_id(24_000, 9_000, 1, 45, 4, 0.9);
        t.param(30_000, P::Seed, 11.0);
        let mut frame = FieldFrame::new();
        let mut out = Stereo::silence(0);
        let mut pos = 0;
        while pos < 40_000 {
            let mut shifted = Timeline::new();
            for (at, kind) in t.events().to_vec() {
                if (pos..pos + 4_000).contains(&(at as usize)) {
                    shifted.at(at - pos as u64, kind);
                }
            }
            let (part, _) = run(&mut proc_, &mut shifted, 4_000, &[512]);
            out.l.extend_from_slice(&part.l);
            out.r.extend_from_slice(&part.r);
            if drain {
                port.telemetry().unwrap().drain_scope(|_, _| {});
                while port.telemetry().unwrap().take_frame(&mut frame) {}
            }
            pos += 4_000;
        }
        if enabled && !drain {
            let (frames, scope) = port.telemetry().unwrap().dropped();
            assert!(frames > 0 && scope > 0, "the undrained rings filled and dropped records: {frames} frames, {scope} scope frames");
        }
        inst.plugin.deactivate(proc_.stop_processing());
        out
    };
    let closed = render(false, false);
    assert!(closed.peak() > 0.02);
    assert!(render(true, true).bit_equal(&closed), "an open, drawing editor changes no sample");
    assert!(render(true, false).bit_equal(&closed), "a stalled editor (full rings, dropped records) changes no sample");
}

/// One real `process` call of `frames` frames whose output events go to a
/// host output list of the test's own.
fn process_into(
    proc_: &mut StartedPluginAudioProcessor<TestHost>,
    ev: &EventBuffer,
    frames: usize,
    sink: &mut impl OutputEventBuffer,
) -> (Stereo, ProcessStatus) {
    let mut out = Stereo::silence(frames);
    let mut ports = AudioPorts::with_capacity(2, 1);
    let status = {
        let mut audio = ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only([&mut out.l[..], &mut out.r[..]]),
        }]);
        proc_
            .process(
                &InputAudioBuffers::empty(),
                &mut audio,
                &InputEvents::from_buffer(ev),
                &mut OutputEvents::from_buffer(sink),
                None,
                None,
            )
            .expect("process")
    };
    (out, status)
}

/// A host output list that refuses parameter values, or everything.
struct Refusing {
    everything: bool,
}

impl OutputEventBuffer for Refusing {
    fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
        if self.everything || matches!(event.as_core_event(), Some(CoreEventSpace::ParamValue(_))) {
            return Err(TryPushError::new());
        }
        Ok(())
    }
}

#[test]
fn what_the_host_refused_keeps_the_plugin_awake_until_it_is_delivered() {
    let (mut inst, core) = instantiate_static();
    // A frozen field: but for what is owed to the host, every call below ends at rest.
    set_patch(&mut inst, &still());
    let port = editor_port(&core);
    let mut proc_ = start(&mut inst, 256);
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);
    // A note that starts and is choked in one call, and a host whose output list is full: the
    // note's end could not be reported. Asleep, the plugin would sit on it until the next event.
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(2, 61, 7), 1.0));
    ev.push(&NoteChokeEvent::new(50, pckn(2, 61, 7)));
    let (out, status) = process_into(&mut proc_, &ev, 256, &mut Refusing { everything: true });
    assert!(out.l[50..].iter().chain(out.r[50..].iter()).all(|v| *v == 0.0), "the note is over");
    assert_eq!(status, ProcessStatus::Continue, "the note's end is still owed to the host");
    let (_, status) = process_into(&mut proc_, &EventBuffer::new(), 256, &mut Refusing { everything: true });
    assert_eq!(status, ProcessStatus::Continue, "and still is");
    // The host takes events again: the end arrives, once, at the start of that call, and the plugin rests.
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!(back.note_ends, vec![(0, 2, 61, 7)]);
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert!(back.note_ends.is_empty() && back.statuses[0].1 == ProcessStatus::Sleep);

    // An editor edit whose value the host's list refused (its gesture events were taken): the engine
    // has the value, the host has not been told. The engine itself is at rest (the engine choice does
    // not glide).
    assert!(port.begin(P::Mode));
    port.set(P::Mode, 2.0);
    port.end(P::Mode);
    let (_, status) = process_into(&mut proc_, &EventBuffer::new(), 256, &mut Refusing { everything: false });
    assert_eq!(status, ProcessStatus::Continue, "the value is still owed to the host");
    assert_eq!(values_of(&mut inst).get(P::Mode), 2.0);
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!((back.values, back.gestures), (vec![(P::Mode, 2.0)], vec![]), "the value arrives in the next call the host takes it in");
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);

    // A whole gesture the host's list refused stays queued, in order, behind its begin: not applied
    // yet, not lost, and not slept on.
    assert!(port.begin(P::Mode));
    port.set(P::Mode, 1.0);
    port.end(P::Mode);
    let (_, status) = process_into(&mut proc_, &EventBuffer::new(), 256, &mut Refusing { everything: true });
    assert_eq!(status, ProcessStatus::Continue, "the gesture is still queued for the host");
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!((back.gestures, back.values), (vec![(true, P::Mode), (false, P::Mode)], vec![(P::Mode, 1.0)]));
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);

    // The panic button pressed while a call runs is taken by the next one: no sleep before that.
    let (_, status) = process_into(&mut proc_, &EventBuffer::new(), 256, &mut PressesPanic { core: &core, pressed: false });
    assert_eq!(status, ProcessStatus::Sleep, "nothing was pushed, so nothing was pressed: the control case");
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
    ev.push(&NoteChokeEvent::new(10, pckn(0, 60, 1)));
    let (_, status) = process_into(&mut proc_, &ev, 256, &mut PressesPanic { core: &core, pressed: false });
    assert_eq!(status, ProcessStatus::Continue, "the panic button is waiting for the next call");
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);
    inst.plugin.deactivate(proc_.stop_processing());
}

/// A host output list during whose first push the editor's panic button is pressed.
struct PressesPanic<'a> {
    core: &'a Core,
    pressed: bool,
}

impl OutputEventBuffer for PressesPanic<'_> {
    fn try_push(&mut self, _event: &UnknownEvent) -> Result<(), TryPushError> {
        if !std::mem::replace(&mut self.pressed, true) {
            self.core.request_panic();
        }
        Ok(())
    }
}

/// A host output list during whose first push the host's main thread loads
/// a state: a load that arrives while a call is running, after the call
/// looked for one.
struct LoadsDuringTheCall<'a> {
    core: &'a Core,
    patch: ParamValues,
    loaded: bool,
    note_ends: usize,
}

impl OutputEventBuffer for LoadsDuringTheCall<'_> {
    fn try_push(&mut self, event: &UnknownEvent) -> Result<(), TryPushError> {
        if !std::mem::replace(&mut self.loaded, true) {
            self.core.post_restore(&self.patch);
        }
        self.note_ends += matches!(event.as_core_event(), Some(CoreEventSpace::NoteEnd(_))) as usize;
        Ok(())
    }
}

#[test]
fn a_state_loaded_while_a_call_runs_keeps_the_plugin_awake_until_it_is_taken() {
    let (mut inst, core) = instantiate_static();
    set_patch(&mut inst, &still());
    let mut proc_ = start(&mut inst, 256);
    let (_, back) = block(&mut proc_, &EventBuffer::new(), 256);
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep, "a frozen field: at rest");
    // A call in which a note starts and is choked ends at rest again. While it runs (here: as the
    // plugin reports the note's end, after it looked for a restore) the main thread loads a state.
    let restored = still().with(P::Seed, 99.0).with(P::Mode, 2.0);
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
    ev.push(&NoteChokeEvent::new(100, pckn(0, 60, 1)));
    let mut sink = LoadsDuringTheCall { core: &core, patch: restored, loaded: false, note_ends: 0 };
    let (choked, status) = process_into(&mut proc_, &ev, 256, &mut sink);
    assert_eq!(sink.note_ends, 1, "the choked note was reported");
    assert!(choked.l[..100].iter().any(|v| *v != 0.0) && choked.l[100..].iter().all(|v| *v == 0.0));
    assert_eq!(values_of(&mut inst), restored, "the host reads the loaded state back at once");
    assert_eq!(
        status,
        ProcessStatus::Continue,
        "nothing sounds and the old field is at rest, but a loaded state is waiting: the plugin must not go to sleep on it"
    );
    // The next call takes it; the field is written anew from the new seed on the next tick, the
    // readouts settle on it, and then the plugin rests.
    let mut none = Timeline::new();
    let (quiet, back) = run(&mut proc_, &mut none, 9_600, &[256]);
    assert!(silent(&quiet));
    assert_eq!(back.statuses[0].1, ProcessStatus::Continue, "the new field is not there yet");
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep);
    // A note now plays the loaded patch on its seed's field, exactly as the engine does.
    let mut note = Timeline::new();
    note.at(0, native_on(0, 64, 2, 1.0));
    let (got, _) = run(&mut proc_, &mut note, 2_048, &[256]);
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, &still()).unwrap();
    let _ = render_into(&mut engine, &mut none, 256, &[256]);
    let mut first = Timeline::new();
    first.at(0, native_on(0, 60, 1, 1.0));
    first.at(100, EventKind::NoteChoke { addr: mor_core::midi::NoteAddr { channel: 0, key: 60, note_id: 1 } });
    let (want_choked, _) = render_into(&mut engine, &mut first, 256, &[256]);
    engine.restore(&restored);
    let _ = render_into(&mut engine, &mut none, 9_600, &[256]);
    assert_eq!(engine.field().seed(), 99);
    let (want, _) = render_into(&mut engine, &mut note, 2_048, &[256]);
    assert!(choked.bit_equal(&want_choked));
    assert!(got.peak() > 0.0 && got.bit_equal(&want), "{:?}", got.difference(&want));
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn a_reset_shows_the_editor_the_new_field_and_the_meter_at_once() {
    let (mut inst, core) = instantiate_static();
    let port = editor_port(&core);
    let telemetry = port.telemetry().expect("telemetry");
    telemetry.set_enabled(true);
    let mut proc_ = start(&mut inst, 512);
    // A second of a held note, the editor drawing all the while (the frame ring holds four pictures).
    let mut frame = FieldFrame::new();
    let (mut seen, mut peak) = (0, 0.0f32);
    for chunk in 0..10 {
        let mut t = Timeline::new();
        if chunk == 0 {
            t.at(0, native_on(0, 57, 1, 1.0));
        }
        let (part, _) = run(&mut proc_, &mut t, 4_608, &[512]);
        peak = peak.max(part.peak());
        while telemetry.take_frame(&mut frame) {
            seen += 1;
        }
        telemetry.drain_scope(|_, _| {});
    }
    assert!(peak > 0.01);
    assert!(seen > 20 && frame.model_time() > 100.0 && frame.sample() > 40_000, "the field grew for a second: {}", frame.model_time());
    assert_eq!(telemetry.dropped(), (0, 0));
    telemetry.drain_scope(|_, _| {});
    let (meter, published) = port.meter().unwrap().unwrap();
    assert_eq!(meter.voices, 1);
    // Host reset, and then no block at all.
    proc_.reset();
    assert!(telemetry.take_frame(&mut frame), "the reset published the picture of the new field");
    assert_eq!((frame.tick(), frame.sample(), frame.model_time(), frame.word(at::SEED)), (0, 0, 0.0, 2026));
    assert!(!telemetry.take_frame(&mut frame), "one picture");
    // It is the initial field of the patch's seed: what a freshly prepared engine holds.
    let engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, &ParamValues::default()).unwrap();
    let mut fresh = FieldFrame::new();
    engine.capture_frame(&mut fresh);
    assert!(frame == fresh, "the picture after a reset is the prepared initial field, word for word");
    let (meter, after) = port.meter().unwrap().unwrap();
    assert!(after != published && meter.voices == 0 && meter.ticks == 0 && meter.model_time == 0.0, "the meter is the reset engine's");
    assert_eq!(core.blocks_processed(), 10 * 4_608 / 512, "a reset is not a block");
    inst.plugin.deactivate(proc_.stop_processing());
}
