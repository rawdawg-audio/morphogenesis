//! MOR-14 — the World engine in the instrument (ADR 0009).
//!
//! Everything here drives the production [`Engine`] with the ten World
//! presets: a note makes every world sound, inside the ceiling; the output
//! does not depend on how the host cuts the timeline; the audio path does
//! no heap work; the body rings out to exact silence inside the tail the
//! engine states; Freeze stops the medium and that is heard; the key and
//! the bend of the note's channel set the body's pitch, up to the stated
//! ceiling; a state load, a reset and a Seed start medium and body anew;
//! older documents load with World off; the picture the audio thread
//! publishes is the medium; cuts stop the body; a pile of notes on one key
//! cannot push the medium out of its stable range.

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;
#[path = "support/mod.rs"]
mod support;

use alloc_guard::{guarded, HeapUse};
use mor_core::analysis::{render_into, tone, Stereo, Timeline};
use mor_core::engine::{key_hz, semitone_ratio, Engine, Tail, CEILING};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, BEND_RANGE};
use mor_core::params::{ParamId as P, ParamValues};
use mor_core::presets::WORLD;
use mor_core::readout::telemetry::{flags, FieldFrame};
use mor_core::state::PluginState;
use mor_core::world::{NAMES, WORLDS};
use support::{ends_of, engine, midi_off, midi_on, midi_on_v, native_on, param, play, render_with_restores, run};

#[global_allocator]
static ALLOCATOR: alloc_guard::Counting = alloc_guard::Counting;

const FS: f64 = 48_000.0;
/// Frames after which a released note of a World preset has ended (their Release is four seconds).
const RELEASED: usize = 201_600;

/// The preset of world `w` (1 … 10).
fn patch(w: usize) -> ParamValues {
    WORLD[w - 1].values()
}

/// Runs `work` for every world, each on its own thread (the worlds are heavy).
fn each_world<R: Send>(work: impl Fn(usize) -> R + Sync) -> Vec<R> {
    std::thread::scope(|s| {
        let jobs: Vec<_> = (1..=WORLDS)
            .map(|w| {
                let work = &work;
                s.spawn(move || work(w))
            })
            .collect();
        jobs.into_iter().enumerate().map(|(i, j)| j.join().unwrap_or_else(|_| panic!("{} failed", NAMES[i + 1]))).collect()
    })
}

fn all_zero(out: &Stereo) -> bool {
    out.l.iter().chain(out.r.iter()).all(|x| *x == 0.0)
}

fn energy(x: &[f32]) -> f64 {
    x.iter().map(|v| (*v as f64) * (*v as f64)).sum()
}

fn faults(e: &mut Engine) -> u32 {
    let m = e.take_meter();
    m.solver_faults + m.readout_faults + m.voice_faults + m.output_faults
}

#[test]
fn every_world_sounds_from_a_note_and_stays_inside_the_ceiling() {
    let peaks = each_world(|w| {
        let name = NAMES[w];
        let mut e = engine(FS, &patch(w));
        assert_eq!((e.world().kind(), e.world().name()), (w, name));
        // Nothing has been played: exactly silent, though the medium runs (so the engine is not idle).
        assert!(all_zero(&run(&mut e, 4_800)), "{name}: sound without a note");
        assert!(!e.is_idle(), "{name}: the medium runs");
        let mut t = Timeline::new();
        // Three seconds of a key, and the four seconds of the presets' release after it.
        t.note(0, 144_000, 0, 45, 1.0);
        let (out, log) = render_into(&mut e, &mut t, 144_000 + RELEASED, &[256]);
        assert!(out.is_finite(), "{name}");
        assert!(out.peak() <= CEILING, "{name}: peak {}", out.peak());
        assert!(energy(&out.l) > 0.0 && energy(&out.r) > 0.0, "{name}: both pickups are heard");
        assert_eq!(log.note_ends.len(), 1, "{name}: the note's end is reported, as for any engine");
        assert_ne!(log.last.field_flags & flags::WORLD, 0, "{name}: the meter says a world plays");
        assert_eq!(faults(&mut e), 0, "{name}");
        out.peak()
    });
    for (i, peak) in peaks.iter().enumerate() {
        assert!(*peak > 0.02, "{}: a note at full velocity peaks at {peak}", NAMES[i + 1]);
    }
    // World off: the same call plays the classic engines, and the flag is clear.
    let mut e = engine(FS, &ParamValues::default());
    let out = play(&mut e, &[(0, midi_on(0, 45))], 4_800);
    assert!(out.peak() > 0.0 && e.world().kind() == 0 && e.take_meter().field_flags & flags::WORLD == 0);
}

/// A timeline with everything the hook touches: notes of both dialects on several channels, bends, a pedal,
/// Freeze on and off with a note inside, a Seed change and a note at the same sample, another world and back,
/// World off and on under a held note, gain automation.
fn busy(w: usize) -> Timeline {
    let other = (w % WORLDS + 1) as f64;
    let mut t = Timeline::new();
    t.note(100, 9_000, 0, 45, 0.9);
    t.note_id(3_000, 6_000, 3, 57, 7, 0.6);
    t.at(4_000, EventKind::PitchBend { channel: 3, value: 0.5 });
    t.at(5_000, EventKind::PitchBend { channel: 0, value: -1.0 });
    t.at(6_000, EventKind::Sustain { channel: 0, down: true });
    t.at(12_000, EventKind::Sustain { channel: 0, down: false });
    t.param(13_000, P::Freeze, 1.0);
    t.note(14_000, 2_500, 1, 64, 1.0);
    t.param(15_000, P::Freeze, 0.0);
    t.param(17_001, P::Seed, 4_242.0);
    t.note(17_001, 4_000, 2, 52, 0.8);
    t.ramp(18_000, 3_000, 37, P::OutputDb, -3.0, -12.0);
    t.param(20_000, P::World, other);
    t.note(20_000, 3_000, 0, 40, 1.0);
    t.note(24_000, 4_000, 5, 60, 0.7);
    t.param(25_000, P::World, 0.0);
    t.param(26_500, P::World, w as f64);
    t.note(26_500, 1_000, 0, 33, 1.0);
    t
}

#[test]
fn output_and_note_ends_do_not_depend_on_the_block_partition() {
    each_world(|w| {
        let name = NAMES[w];
        const FRAMES: usize = 28_800;
        let restores = [(22_000usize, patch(w).with(P::Seed, 7.0))];
        let render = |partition: &[usize]| {
            let mut e = engine(FS, &patch(w));
            let (out, log) = render_with_restores(&mut e, &mut busy(w), FRAMES, partition, &restores);
            assert_eq!(faults(&mut e), 0, "{name}");
            (out, ends_of(&log), *e.values())
        };
        let (reference, ends, values) = render(&[FRAMES]);
        assert!(reference.is_finite() && reference.peak() <= CEILING && reference.peak() > 0.0, "{name}");
        assert_eq!(values.world(), w);
        for partition in [&[1usize][..], &[7], &[64], &[127], &[256, 1, 511], &[1024]] {
            let (out, e, v) = render(partition);
            assert!(out.bit_equal(&reference), "{name}: blocks of {partition:?} change the audio");
            assert!(e == ends && v == values, "{name}: blocks of {partition:?} change the note ends or the patch");
        }
    });
}

#[test]
fn the_audio_path_of_a_world_does_no_heap_work() {
    each_world(|w| {
        let name = NAMES[w];
        let mut e = engine(FS, &patch(w));
        let other = patch(w % WORLDS + 1).with(P::Seed, 99.0);
        // Everything is prepared before the guard: buffers, the frame, the patch to restore.
        let mut calls: Vec<EventBuffer> = Vec::new();
        let mut events = busy(w);
        let list: Vec<(u64, EventKind)> = events.events().to_vec();
        for block in 0..57usize {
            let mut b = EventBuffer::new();
            for (at, kind) in list.iter().filter(|(at, _)| (*at as usize) / 512 == block) {
                b.push((*at as usize % 512) as u32, *kind);
            }
            calls.push(b);
        }
        let mut cuts = EventBuffer::new();
        cuts.push(0, midi_on(0, 45));
        cuts.push(100, EventKind::AllSoundOff { channel: 0 });
        cuts.push(200, native_on(1, 50, 3));
        cuts.push(300, EventKind::NoteChoke { addr: NoteAddr::ALL });
        let mut refused = EventBuffer::new();
        refused.push(10, midi_on(0, 60));
        refused.push(5, midi_on(0, 62));
        let flush = {
            let mut b = EventBuffer::new();
            b.push(0, param(P::World, (w % WORLDS + 1) as f64));
            b.push(0, param(P::Seed, 5.0));
            b
        };
        let mut out = Stereo::silence(512);
        let mut frame = FieldFrame::new();
        let (rejected, used) = guarded(|| {
            for b in calls.iter() {
                e.process(b, &mut out.l, &mut out.r);
                e.drain_note_ends(|_| true);
                let _ = e.take_meter();
                let _ = e.take_frame_due();
                e.capture_frame(&mut frame);
            }
            e.process(&cuts, &mut out.l, &mut out.r);
            let rejected = e.process(&refused, &mut out.l, &mut out.r).rejected;
            e.process(&flush, &mut out.l[..0], &mut out.r[..0]);
            e.restore(&other);
            e.process(&calls[0], &mut out.l, &mut out.r);
            e.handle(&midi_on(0, 45));
            e.process(&calls[1], &mut out.l[..1], &mut out.r[..1]);
            e.panic();
            e.release_all();
            e.reset();
            e.process(&calls[0], &mut out.l, &mut out.r);
            let _ = (e.is_idle(), e.tail());
            rejected
        });
        assert!(rejected, "{name}: the refused call was meant to be refused");
        assert_eq!(used, HeapUse { allocs: 0, frees: 0 }, "{name}: the audio path touched the heap");
    });
}

#[test]
fn the_body_rings_out_to_exact_silence_inside_the_stated_tail() {
    each_world(|w| {
        let name = NAMES[w];
        let mut e = engine(FS, &patch(w));
        play(&mut e, &[(0, midi_on(0, 45))], 24_000);
        assert_eq!(e.tail(), Tail::Infinite, "{name}: a key is down");
        play(&mut e, &[(0, midi_off(0, 45))], 256);
        let Tail::Frames(tail) = e.tail() else { panic!("{name}: no key is down") };
        // Until a whole second is exactly zero.
        let (mut frames, mut quiet) = (256u64, 0u64);
        while quiet < 48_000 {
            let out = run(&mut e, 4_800);
            assert!(out.is_finite() && out.peak() <= CEILING, "{name}");
            quiet = if all_zero(&out) { quiet + 4_800 } else { 0 };
            frames += 4_800;
            assert!(frames - quiet <= tail, "{name}: still sounding {frames} frames after the key went up; the tail says {tail}");
        }
        assert!(!e.world().ringing(), "{name}");
        // Silent, but the medium runs: the host is asked to keep processing.
        assert!(!e.is_idle(), "{name}: a running medium is not idle");
        // With the medium frozen and the body still nothing changes any more: idle, once the freeze has settled.
        play(&mut e, &[(0, param(P::Freeze, 1.0))], 4_800);
        assert!(e.is_idle(), "{name}: frozen and still is idle");
        // A note wakes it: not idle while the note sounds, nor while the body it plucked still rings; then idle
        // again, frozen as it is.
        play(&mut e, &[(0, midi_on(0, 45)), (2_000, midi_off(0, 45))], 4_800);
        assert!(!e.is_idle(), "{name}: a note in its release is not idle");
        run(&mut e, RELEASED);
        let mut frames = 0;
        while e.world().ringing() {
            assert!(!e.is_idle(), "{name}: a ringing body is not idle");
            run(&mut e, 4_800);
            frames += 4_800;
            assert!(frames <= tail, "{name}: the frozen world never came to rest");
        }
        assert!(e.is_idle(), "{name}: idle again once the body is still");
        assert_eq!(faults(&mut e), 0, "{name}");
    });
}

#[test]
fn freeze_stops_the_medium_and_that_is_heard() {
    // A frozen medium is not kicked and does not move: the worlds that are never plucked stay exactly silent
    // under a held note, and the picture of the medium does not change.
    for w in [2usize, 5, 10] {
        let name = NAMES[w];
        let mut e = engine(FS, &patch(w).with(P::Freeze, 1.0));
        let (mut before, mut after) = (FieldFrame::new(), FieldFrame::new());
        e.capture_frame(&mut before);
        let out = play(&mut e, &[(100, midi_on(0, 45))], 24_000);
        e.capture_frame(&mut after);
        assert!(all_zero(&out), "{name}: a frozen medium moved the body");
        assert!((0..64 * 64).all(|i| before.v(i % 64, i / 64) == after.v(i % 64, i / 64)), "{name}: a frozen medium changed");
        assert!(before.has(flags::FROZEN | flags::WORLD));
        // The same note with the medium running is heard, and the picture changes.
        let mut live = engine(FS, &patch(w));
        let out = play(&mut live, &[(100, midi_on(0, 45))], 24_000);
        live.capture_frame(&mut after);
        assert!(out.peak() > 0.0, "{name}");
        assert!((0..64 * 64).any(|i| before.v(i % 64, i / 64) != after.v(i % 64, i / 64)), "{name}: the medium did not move");
    }
    // Frozen just after the note began: the body was plucked and rings, and nothing feeds it. What is heard
    // from then on differs from the live world by far more than rounding.
    for w in [1usize, 4, 9] {
        let name = NAMES[w];
        let play_it = |freeze: bool| {
            let mut e = engine(FS, &patch(w));
            let mut t = Timeline::new();
            t.note(100, 60_000, 0, 45, 1.0);
            if freeze {
                t.param(500, P::Freeze, 1.0);
            }
            render_into(&mut e, &mut t, 50_000, &[512]).0
        };
        let (live, still) = (play_it(false), play_it(true));
        assert!(live.l[..500] == still.l[..500], "{name}: the same until the freeze");
        let difference: Vec<f32> = live.l.iter().zip(still.l.iter()).map(|(a, b)| a - b).collect();
        assert!(
            energy(&difference[5_000..]) > 0.05 * energy(&live.l[5_000..]),
            "{name}: freezing the medium changed {:.2e} of {:.2e}",
            energy(&difference[5_000..]),
            energy(&live.l[5_000..])
        );
    }
}

/// The frequencies (whole hertz, 40 … 1200) at which one second of `signal` has a spectral peak of at least a
/// third of its largest: the partials of the body that are heard.
fn partials(signal: &[f32]) -> Vec<f64> {
    let x: Vec<f64> = signal.iter().map(|v| *v as f64).collect();
    let amplitude: Vec<f64> = (40..=1200).map(|f| tone(&x, FS, f as f64).0).collect();
    let top = amplitude.iter().cloned().fold(0.0, f64::max);
    assert!(top > 0.0, "silence has no partial");
    (1..amplitude.len() - 1)
        .filter(|i| amplitude[*i] >= top / 3.0 && amplitude[*i] > amplitude[*i - 1] && amplitude[*i] >= amplitude[*i + 1])
        .map(|i| 40.0 + i as f64)
        .collect()
}

/// `true` if `peaks` are partials of a membrane on a torus whose lowest mode is `hz`: mode `(m, n)` sounds at
/// `hz·√(m² + n²)`, so every peak up to 2.3 times `hz` is at √1, √2, √4 or √5 times it (which of them are loud
/// depends on where the membrane was plucked and where the pickup is), nothing sounds below `hz`, and at least
/// one of them is there. A pitch a semitone off fails: its √2 partial would be at 2.25 on this scale.
fn tuned_to(peaks: &[f64], hz: f64) -> bool {
    let low: Vec<f64> = peaks.iter().cloned().filter(|f| *f <= 2.3 * hz).collect();
    !low.is_empty() && low.iter().all(|f| [1.0f64, 2.0, 4.0, 5.0].iter().any(|k| ((f / hz).powi(2) - k).abs() <= 0.03 * k + 0.04))
}

#[test]
fn the_key_and_the_bend_of_its_channel_tune_the_body() {
    // Sinking Drum with the medium frozen is a plucked membrane and nothing else: its lowest partial is one
    // wavelength across the 64 cells, which is the key's pitch.
    let frozen = patch(6).with(P::Freeze, 1.0);
    let heard = |key: u8, bend: Option<(u8, f32)>| {
        let mut e = engine(FS, &frozen);
        let mut t = Timeline::new();
        if let Some((channel, value)) = bend {
            t.at(0, EventKind::PitchBend { channel, value });
        }
        t.at(4_800, midi_on_v(2, key, 1.0));
        let (out, _) = render_into(&mut e, &mut t, 4_800 + 2_400 + 48_000, &[512]);
        out.l[7_200..].to_vec()
    };
    let plain = heard(45, None);
    let a2 = partials(&plain);
    assert!(tuned_to(&a2, 110.0), "A2 plays {a2:?}");
    assert!(!tuned_to(&a2, key_hz(46.0)) && !tuned_to(&a2, key_hz(44.0)), "the measure tells a semitone: {a2:?}");
    let a3 = partials(&heard(57, None));
    assert!(tuned_to(&a3, 220.0) && !tuned_to(&a3, 110.0), "A3 plays {a3:?}");
    // The bend of the note's channel scales the pitch; another channel's does not touch it.
    let up = key_hz(45.0) * semitone_ratio(BEND_RANGE);
    let bent = partials(&heard(45, Some((2, 1.0))));
    assert!(tuned_to(&bent, up) && !tuned_to(&bent, 110.0), "A2 bent all the way up plays {bent:?}, not modes of {up:.1}");
    assert!(heard(45, Some((3, 1.0))) == plain, "a bend on another channel changed the body");
    // The ceiling (ADR 0009): the tension the step carries ends near 500 Hz at 48 kHz; higher keys play that.
    let ceiling = 750.0 * 0.45f64.sqrt();
    for key in [84u8, 108] {
        let top = partials(&heard(key, None));
        assert!(tuned_to(&top, ceiling) && !tuned_to(&top, key_hz(key as f64)), "key {key} plays {top:?}; the ceiling is {ceiling:.1}");
    }
}

#[test]
fn a_state_load_a_reset_and_a_seed_start_the_world_anew() {
    each_world(|w| {
        let name = NAMES[w];
        let note = [(0u32, midi_on(0, 45))];
        // A fresh engine with the preset: a second of nothing, then a note.
        let mut fresh = engine(FS, &patch(w));
        run(&mut fresh, 48_000);
        let want = play(&mut fresh, &note, 12_000);
        assert!(want.peak() > 0.0 || [2, 3, 5, 10].contains(&w), "{name}");
        // The same patch arriving as a saved document in an engine that was playing something else.
        let bytes = PluginState::new(patch(w)).to_bytes();
        let mut loaded = engine(FS, &ParamValues::default());
        play(&mut loaded, &[(0, midi_on(0, 60)), (2_000, midi_off(0, 60))], 4_800);
        run(&mut loaded, 96_000);
        assert_eq!(loaded.active_voices(), 0);
        loaded.restore(&PluginState::from_bytes(&bytes).expect("its own document").params);
        assert_eq!((loaded.world().kind(), *loaded.values()), (w, patch(w)), "{name}: the world survives save and reload");
        run(&mut loaded, 48_000);
        assert!(play(&mut loaded, &note, 12_000).bit_equal(&want), "{name}: a loaded world is not the world of a fresh engine");
        // A reset starts it anew, and so does loading the same patch again, whatever the medium had become.
        fresh.reset();
        run(&mut fresh, 48_000);
        assert!(play(&mut fresh, &note, 12_000).bit_equal(&want), "{name}: a reset world is not a fresh one");
        // (The key goes up and its release ends first: a note that is still sounding lets the medium push.)
        play(&mut loaded, &[(0, midi_off(0, 45))], 4_800);
        run(&mut loaded, RELEASED);
        loaded.restore(&patch(w));
        run(&mut loaded, 48_000);
        assert!(play(&mut loaded, &note, 12_000).bit_equal(&want), "{name}: loading the same patch did not start the world again");
        // A new Seed starts it anew at that sample; the same Seed again changes nothing.
        let mut seeded = engine(FS, &patch(w).with(P::Seed, 1.0));
        play(&mut seeded, &[(0, midi_on(0, 70)), (3_000, midi_off(0, 70))], 9_600);
        run(&mut seeded, RELEASED);
        play(&mut seeded, &[(0, param(P::Seed, 2026.0))], 48_000);
        play(&mut seeded, &[(0, param(P::Seed, 2026.0))], 1);
        run(&mut seeded, 96_000 - 1);
        let mut twin = engine(FS, &patch(w));
        run(&mut twin, 48_000 + 96_000);
        assert!(
            play(&mut seeded, &note, 12_000).bit_equal(&play(&mut twin, &note, 12_000)),
            "{name}: the Seed did not start the world anew"
        );
    });
    // A version 2 document (forty parameters) loads with World off, into an engine that had a world.
    let v2 = String::from_utf8(PluginState::default().to_bytes())
        .unwrap()
        .replace("\"version\": 3", "\"version\": 2")
        .replace(",\n    \"world\": 0", "");
    let mut e = engine(FS, &patch(1));
    e.restore(&PluginState::from_bytes(v2.as_bytes()).expect("a version 2 document").params);
    assert_eq!((e.world().kind(), e.values().world()), (0, 0));
    let mut classic = engine(FS, &ParamValues::default());
    classic.restore(&ParamValues::default());
    // A second for the controls that differed (Output, Sustain) to arrive; both fields restart on the same tick.
    run(&mut e, 48_000);
    run(&mut classic, 48_000);
    let note = [(0u32, midi_on(0, 57))];
    assert!(play(&mut e, &note, 9_600).bit_equal(&play(&mut classic, &note, 9_600)), "with World off the classic engines play, unchanged");
}

#[test]
fn the_published_picture_is_the_medium() {
    let mut frame = FieldFrame::new();
    // Struck Rooms has walls: cells that do not conduct.
    let mut e = engine(FS, &patch(1));
    e.capture_frame(&mut frame);
    assert!(frame.has(flags::WORLD));
    let cells = || (0..64 * 64).map(|i| (i % 64, i / 64));
    assert!(cells().all(|(x, y)| frame.u(x, y) == 0.0 || frame.u(x, y) == 1.0), "u says where the medium conducts");
    let walls = cells().filter(|(x, y)| frame.u(*x, *y) == 0.0).count();
    assert!(walls > 100 && walls < 400, "{walls} closed cells");
    assert!(cells().all(|(x, y)| frame.v(x, y) == 0.0), "a medium at rest is nowhere raised");
    // A note raises the medium round its key's place, and the picture is the engine's own medium.
    play(&mut e, &[(0, midi_on(0, 45))], 48);
    e.capture_frame(&mut frame);
    let raised = cells().filter(|(x, y)| frame.v(*x, *y) > 0.5).count();
    assert!(raised > 10, "{raised} cells are raised after a note");
    assert!(cells().all(|(x, y)| frame.v(x, y) == e.world().raised(x, y) && (0.0..=1.0).contains(&frame.v(x, y))));
    assert!(cells().all(|(x, y)| (frame.u(x, y) == 1.0) == e.world().is_open(x, y)));
    // World off: the frame is the Gray–Scott field again.
    play(&mut e, &[(0, param(P::World, 0.0))], 1);
    e.capture_frame(&mut frame);
    assert!(!frame.has(flags::WORLD));
    assert!(cells().all(|(x, y)| frame.u(x, y) == e.field().u()[y * 64 + x] as f32));
}

#[test]
fn cuts_stop_the_body_and_world_off_gives_the_voices_back() {
    for w in [1usize, 4, 6] {
        let name = NAMES[w];
        let ringing = || {
            let mut e = engine(FS, &patch(w));
            let out = play(&mut e, &[(0, midi_on(0, 45))], 9_600);
            assert!(out.peak() > 0.0 && e.world().ringing(), "{name}");
            e
        };
        // The panic button, all-sound-off, a choke of everything, a refused call: silence from the next sample.
        let mut e = ringing();
        e.panic();
        assert!(all_zero(&run(&mut e, 4_800)) && !e.world().ringing(), "{name}: panic");
        for cut in [EventKind::AllSoundOff { channel: 0 }, EventKind::NoteChoke { addr: NoteAddr::ALL }] {
            let mut e = ringing();
            let out = play(&mut e, &[(100, cut)], 4_800);
            assert!(
                out.l[..100].iter().any(|x| *x != 0.0) && out.l[100..].iter().chain(out.r[100..].iter()).all(|x| *x == 0.0),
                "{name}: {cut:?}"
            );
        }
        let mut e = ringing();
        let mut refused = EventBuffer::new();
        refused.push(10, midi_on(0, 60));
        refused.push(5, midi_on(0, 62));
        let mut out = Stereo::silence(512);
        assert!(e.process(&refused, &mut out.l, &mut out.r).rejected && all_zero(&out));
        assert!(all_zero(&run(&mut e, 4_800)), "{name}: a refused call drops the body with the notes");
        // A key that goes up is not a cut: the body rings on by itself.
        let mut e = ringing();
        let out = play(&mut e, &[(0, midi_off(0, 45))], 4_800);
        assert!(out.l[2_400..].iter().any(|x| *x != 0.0), "{name}: a released note rings out");
        // World off under a held note: the voice that carried the note is heard from that sample.
        let mut e = ringing();
        let mut classic = engine(FS, &patch(w).with(P::World, 0.0));
        play(&mut classic, &[(0, midi_on(0, 45))], 9_600);
        let off = [(0u32, param(P::World, 0.0))];
        assert!(play(&mut e, &off, 4_800).bit_equal(&play(&mut classic, &off, 4_800)), "{name}: World off is the classic engine");
    }
}

/// In the renders the worlds come from, the medium pushed the body all the time and the body's ring followed
/// the key. Here the ring follows the key too, and the medium pushes until the note's release has ended.
#[test]
fn the_ring_follows_the_key_and_the_push_follows_the_release() {
    assert!(WORLD.iter().all(|p| p.values().get(P::Release) == 4000.0), "the presets feed the body for four seconds after a key");
    // Sinking Drum with a frozen medium is a membrane that rings three seconds while the key is down and 0.9 s
    // after it: its energy falls to e^(-2/0.9) = 0.11 in a second once the key is up, although the note's
    // release lasts four seconds (if the ring followed the release it would be e^(-2/3) = 0.51).
    let mut e = engine(FS, &patch(6).with(P::Freeze, 1.0));
    play(&mut e, &[(0, midi_on(0, 45)), (12_000, midi_off(0, 45))], 12_000 + 24_000);
    let (first, second) = (run(&mut e, 24_000), {
        run(&mut e, 24_000);
        run(&mut e, 24_000)
    });
    let fall = energy(&second.l) / energy(&first.l);
    assert!(fall > 0.03 && fall < 0.25, "a second after the key the membrane holds {fall:.3} of its energy");
    // Held, it rings its three seconds: e^(-2/3) in a second.
    let mut e = engine(FS, &patch(6).with(P::Freeze, 1.0));
    play(&mut e, &[(0, midi_on(0, 45))], 36_000);
    let (first, second) = (run(&mut e, 24_000), {
        run(&mut e, 24_000);
        run(&mut e, 24_000)
    });
    let fall = energy(&second.l) / energy(&first.l);
    assert!(fall > 0.35 && fall < 0.7, "held, the membrane holds {fall:.3} of its energy after a second");
    // Footsteps is never plucked: all it sounds is its pacemakers' rings pushing the membrane. Two to three
    // seconds after a short note they still do, because the release is four seconds; with the shortest release
    // the same note is exactly silent by then.
    let short = [(0u32, midi_on(0, 45)), (24_000u32, midi_off(0, 45))];
    let mut fed = engine(FS, &patch(10));
    play(&mut fed, &short, 24_000 + 96_000);
    assert!(run(&mut fed, 48_000).peak() > 1e-3, "the medium pushes until the release has ended");
    let mut cut = engine(FS, &patch(10).with(P::Release, 2.0));
    play(&mut cut, &short, 24_000 + 96_000);
    assert!(all_zero(&run(&mut cut, 48_000)), "with no release nothing pushes after the key");
}

/// In Struck Rooms, Struck Sheet and Burst the medium is clocked by the key, and its rate carries the pitch and
/// the level of what it pushes. Burst is nothing but the medium's pushes: while the medium keeps the key's pace
/// its level hardly depends on the key (in the scene it comes from, and here, within 3 dB from A2 to C5). When
/// the medium was held to one step per sample it fell behind above A2 and Burst was 30 dB down on A4.
#[test]
fn the_medium_keeps_the_pace_of_the_key() {
    let level = |key: u8| {
        let mut e = engine(FS, &patch(9));
        let out = play(&mut e, &[(0, midi_on(0, key))], 72_000);
        assert_eq!(faults(&mut e), 0);
        10.0 * ((energy(&out.l) + energy(&out.r)) / 144_000.0).log10()
    };
    let a2 = level(45);
    for (key, name) in [(57u8, "A3"), (69, "A4"), (72, "C5")] {
        let here = level(key);
        assert!(here > a2 - 8.0, "Burst on {name} is at {here:.1} dB, on A2 at {a2:.1} dB: the medium fell behind the key");
    }
}

#[test]
fn a_pile_of_notes_on_one_key_cannot_break_the_medium() {
    each_world(|w| {
        let name = NAMES[w];
        let mut e = engine(FS, &patch(w));
        // Sixty-four note-ons on one key at one sample, sixteen calls in a row: a thousand kicks in one place.
        let mut pile = EventBuffer::new();
        for i in 0..64 {
            pile.push(0, native_on((i % 16) as u8, 45, i));
        }
        let mut out = Stereo::silence(2_048);
        for _ in 0..16 {
            assert!(!e.process(&pile, &mut out.l, &mut out.r).rejected);
            assert!(out.is_finite() && out.peak() <= CEILING, "{name}");
        }
        let m = e.take_meter();
        assert_eq!(m.output_faults, 0, "{name}: the medium or the body left its range");
        assert!((0..64 * 64).all(|i| (0.0..=1.0).contains(&e.world().raised(i % 64, i / 64))), "{name}");
        // And it still plays: the medium answers a note as before.
        let out = run(&mut e, 48_000);
        assert!(out.is_finite() && out.peak() <= CEILING && e.take_meter().output_faults == 0, "{name}");
    });
}
