//! MOR-09 (and the ABI side of MOR-04 … MOR-07): the built plugin library is
//! loaded with `dlopen` through its real `clap_entry` and driven by a small
//! host (clack-host, in `common`). Nothing here calls the engine directly
//! except to compute the expected output.
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

mod common;

use clack_extensions::audio_ports::{AudioPortFlags, AudioPortInfoBuffer, AudioPortType, PluginAudioPorts};
use clack_extensions::latency::PluginLatency;
use clack_extensions::note_ports::{NoteDialect, NoteDialects, NotePortInfoBuffer, PluginNotePorts};
use clack_extensions::params::{ParamInfoBuffer, ParamInfoFlags, PluginParams};
use clack_extensions::tail::{PluginTail, TailLength};
use clack_host::events::event_types::{
    Midi2Event, MidiEvent, NoteOffEvent, NoteOnEvent, ParamGestureBeginEvent, ParamModEvent, ParamValueEvent,
};
use clack_host::events::io::EventBuffer;
use clack_host::events::Pckn;
use clack_host::prelude::*;
use clack_host::utils::ClapId;
use common::*;
use mor_core::analysis::{render_into, Rng, Stereo, Timeline};
use mor_core::engine::{release_tail_frames, Engine, PrepareSpec};
use mor_core::field::MAX_STEPS;
use mor_core::midi::EventBuffer as CoreEvents;
use mor_core::midi::{EventKind, NoteAddr, Origin, ANY, MAX_EVENTS};
use mor_core::params::{Group, ParamId as P, ParamValues, Unit, DESCRIPTORS, PARAM_COUNT};
use mor_core::presets::FACTORY;
use mor_core::readout::telemetry::FieldFrame;
use mor_core::state::PluginState as MorState;
use std::ffi::CString;
use std::sync::atomic::Ordering;

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;

#[global_allocator]
static ALLOC: alloc_guard::Counting = alloc_guard::Counting;

fn native_on(channel: u8, key: u8, note_id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity }
}

fn native_off(channel: i16, key: i16, note_id: i32) -> EventKind {
    EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel, key, note_id } }
}

/// The IDs of the native notes of [`performance`].
const PERFORMANCE_IDS: [i32; 8] = [1, 2, 3, 4, 5, 6, 7, 9];

/// A performance on all three engines over one shared field: CLAP-native
/// notes (IDs), a MIDI note beside them, sample-offset automation of the
/// chemistry, of the readout geometry and of the latched choices, a Seed
/// change and a Freeze under sounding notes, and controllers.
fn performance() -> Timeline {
    let mut t = Timeline::new();
    // Scan (the patch's engine).
    t.note_id(0, 9_000, 0, 57, 1, 1.0).note_id(700, 6_000, 0, 64, 2, 0.4).note_id(2_048, 12_000, 1, 76, 3, 0.8);
    t.note_id(4_000, 2_000, 0, 57, 4, 0.6); // same key again while the first still sounds: told apart by ID
    t.note(1_500, 5_000, 2, 45, 100.0 / 127.0); // a MIDI note among them
    t.ramp(1_000, 5_000, 37, P::Feed, 0.02, 0.06);
    t.ramp(3_000, 3_000, 1, P::Evolution, 60.0, 480.0);
    t.param(8_191, P::Width, 1.0);
    t.param(8_192, P::ScanX, 0.25);
    t.param(8_500, P::ScanPath, 2.0);
    // The engine is latched at note-on: note 5 plays Spectrum, notes 6, 7 and 9 Colony; the sounding ones keep theirs.
    t.param(9_000, P::Mode, 1.0);
    t.note_id(9_500, 6_000, 3, 52, 5, 0.9);
    // A new seed: the field is written anew on the next tick, under the sounding notes.
    t.param(11_000, P::Seed, 77.0);
    t.param(12_000, P::Mode, 2.0);
    t.note_id(12_100, 4_000, 4, 60, 6, 1.0);
    // Freeze: the chemistry stops and note 7 does not disturb the field; then it runs again.
    t.param(14_000, P::Freeze, 1.0);
    t.note_id(14_500, 1_000, 4, 67, 7, 1.0);
    t.param(18_000, P::Freeze, 0.0);
    t.at(5_000, EventKind::PitchBend { channel: 0, value: 1.0 }); // (values MIDI's 14 bits represent exactly)
    t.at(5_600, EventKind::PitchBend { channel: 0, value: bend_value(-3_000) });
    t.at(6_500, EventKind::Sustain { channel: 1, down: true });
    t.at(15_000, EventKind::Sustain { channel: 1, down: false });
    t.at(16_000, native_on(2, 40, 9, 1.0));
    t.at(17_000, EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: -1, note_id: 9 } });
    t
}

/// `Sleep` is a promise about what follows: from the end of a call that
/// reported it until the next event of the timeline, every sample the host
/// would not have asked for is exactly zero.
fn sleep_means_rest(out: &Stereo, back: &Returned, timeline: &mut Timeline, frames: usize) {
    let events: Vec<usize> = timeline.events().iter().map(|e| e.0 as usize).collect();
    for (i, (pos, status)) in back.statuses.iter().enumerate() {
        if *status == ProcessStatus::Sleep {
            let from = back.statuses.get(i + 1).map_or(frames, |s| s.0);
            let until = events.iter().copied().find(|at| *at >= from).unwrap_or(frames).min(frames);
            assert!(
                out.l[from..until].iter().chain(out.r[from..until].iter()).all(|v| *v == 0.0),
                "the call at frame {pos} reported Sleep, but frames {from}..{until} (no event in between) are not silent"
            );
        }
    }
}

/// The module path a host shows for each parameter group.
fn module_name(group: Group) -> &'static str {
    match group {
        Group::Engine => "Engine",
        Group::Field => "Field",
        Group::Injection => "Injection",
        Group::Scan => "Scan",
        Group::Spectrum => "Spectrum",
        Group::Colony => "Colony",
        Group::Output => "Output",
        Group::Envelope => "Envelope",
        Group::Motion => "Motion",
        Group::World => "World",
    }
}

// ---- Tests ----------------------------------------------------------------

#[test]
fn entry_factory_and_descriptor_have_the_stable_instrument_identity() {
    let entry = load_entry();
    let factory = entry.get_plugin_factory().expect("plugin factory");
    let descriptors: Vec<_> = factory.plugin_descriptors().collect();
    assert_eq!(descriptors.len(), 1, "exactly one plugin in the bundle");
    let d = &descriptors[0];
    assert_eq!(d.id().unwrap().to_str().unwrap(), "com.leo-aa88.morphogenesis");
    assert_eq!(d.id().unwrap().to_str().unwrap(), mor_core::CLAP_ID);
    assert_eq!(d.name().unwrap().to_str().unwrap(), "Morphogenesis");
    assert_eq!(d.vendor().unwrap().to_str().unwrap(), "leo-aa88");
    assert_eq!(d.version().unwrap().to_str().unwrap(), mor_core::VERSION);
    assert_eq!(d.version().unwrap().to_str().unwrap(), env!("CARGO_PKG_VERSION"), "the workspace version");
    assert_eq!(d.url().unwrap().to_str().unwrap(), "https://github.com/rawdawg-audio/morphogenesis");
    assert_eq!(d.description().unwrap().to_str().unwrap(), mor_core::DESCRIPTION);
    let features: Vec<String> = d.features().map(|f| f.to_str().unwrap().to_owned()).collect();
    for f in ["instrument", "synthesizer", "stereo"] {
        assert!(features.iter().any(|x| x == f), "missing feature {f}: {features:?}");
    }
    assert_eq!(features.len(), 3, "nothing else is claimed: {features:?}");
    assert!(!features.iter().any(|x| x == "audio-effect" || x == "note-effect"), "an instrument, not an effect: {features:?}");
    // Not a sibling's identity.
    for other in ["com.leo-aa88.attractor", "com.leo-aa88.mandelbrot", "com.leo-aa88.event-horizon", "com.leo-aa88.mutation"] {
        assert_ne!(mor_core::CLAP_ID, other);
        // A sibling's ID is refused by the factory.
        let info = HostInfo::new("h", "v", "https://example.invalid", "0").unwrap();
        let wrong = CString::new(other).unwrap();
        assert!(PluginInstance::<TestHost>::new(
            |_| HostShared(Default::default()),
            |_| HostMain(Default::default()),
            &entry,
            &wrong,
            &info
        )
        .is_err());
    }
    assert!(!mor_core::CLAP_ID.contains("rawdawg"));
}

#[test]
fn ports_latency_and_parameters_match_the_schema() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut handle = inst.plugin.plugin_handle();
    let ports = handle.get_extension::<PluginAudioPorts>().expect("audio-ports extension");
    assert_eq!(ports.count(&mut handle, true), 0, "an instrument has no audio input");
    assert_eq!(ports.count(&mut handle, false), 1);
    let mut buf = AudioPortInfoBuffer::new();
    assert!(ports.get(&mut handle, 0, true, &mut buf).is_none());
    let info = ports.get(&mut handle, 0, false, &mut buf).expect("output port info");
    assert_eq!(info.channel_count, 2);
    assert!(info.flags.contains(AudioPortFlags::IS_MAIN));
    assert!(!info.flags.contains(AudioPortFlags::SUPPORTS_64BITS), "32-bit float only; 64-bit buffers are not advertised");
    assert_eq!(info.port_type, Some(AudioPortType::STEREO));
    assert_eq!(info.in_place_pair, None);
    assert!(ports.get(&mut handle, 1, false, &mut buf).is_none());

    let notes = handle.get_extension::<PluginNotePorts>().expect("note-ports extension");
    assert_eq!(notes.count(&mut handle, true), 1);
    assert_eq!(notes.count(&mut handle, false), 0, "no note output");
    let mut buf = NotePortInfoBuffer::new();
    let port = notes.get(&mut handle, 0, true, &mut buf).expect("note port info");
    assert_eq!(port.supported_dialects, NoteDialects::CLAP | NoteDialects::MIDI, "CLAP notes and MIDI 1.0: no MPE, no MIDI 2");
    assert_eq!(port.preferred_dialect, Some(NoteDialect::Clap));
    assert!(notes.get(&mut handle, 1, true, &mut buf).is_none());
    assert!(notes.get(&mut handle, 0, false, &mut buf).is_none());

    // No latency: declared before and (below) after activation.
    assert_eq!(handle.get_extension::<PluginLatency>().expect("latency extension").get(&mut handle), 0);
    assert_eq!(mor_core::LATENCY_FRAMES, 0);

    let params = handle.get_extension::<PluginParams>().expect("params extension");
    assert_eq!(params.count(&mut handle) as usize, PARAM_COUNT);
    assert_eq!(PARAM_COUNT, 41);
    for (i, d) in DESCRIPTORS.iter().enumerate() {
        let mut buf = ParamInfoBuffer::new();
        let info = params.get_info(&mut handle, i as u32, &mut buf).expect("param info");
        assert_eq!(info.id.get(), d.id.id(), "{}", d.key);
        assert_eq!(info.id.get(), 100 + i as u32);
        assert_eq!(std::str::from_utf8(info.name).unwrap().trim_end_matches('\0'), d.label);
        assert_eq!(std::str::from_utf8(info.module).unwrap().trim_end_matches('\0'), module_name(d.group), "{}: module", d.key);
        assert_eq!((info.min_value, info.max_value, info.default_value), (d.min, d.max, d.default), "{}", d.key);
        assert!(info.flags.contains(ParamInfoFlags::IS_AUTOMATABLE), "{}", d.key);
        // The schema's whole-number parameters, and no other.
        let stepped = matches!(d.id, P::Mode | P::Freeze | P::Seed | P::InjectRadius | P::ScanPath | P::World);
        assert_eq!(d.is_stepped(), stepped, "{}: the schema", d.key);
        assert_eq!(info.flags.contains(ParamInfoFlags::IS_STEPPED), stepped, "{}: stepped flag", d.key);
        let named = matches!(d.id, P::Mode | P::ScanPath | P::World);
        assert_eq!(matches!(d.unit, Unit::ModeName | Unit::PathName | Unit::WorldName), named, "{}: the schema", d.key);
        assert_eq!(info.flags.contains(ParamInfoFlags::IS_ENUM), named, "{}: the three name choices are enumerations", d.key);
        assert!(!info.flags.intersects(ParamInfoFlags::IS_BYPASS | ParamInfoFlags::IS_READONLY | ParamInfoFlags::IS_HIDDEN));
        // No polyphonic modulation or per-note automation is advertised.
        assert!(!info.flags.intersects(
            ParamInfoFlags::IS_MODULATABLE
                | ParamInfoFlags::IS_MODULATABLE_PER_NOTE_ID
                | ParamInfoFlags::IS_MODULATABLE_PER_KEY
                | ParamInfoFlags::IS_MODULATABLE_PER_CHANNEL
                | ParamInfoFlags::IS_AUTOMATABLE_PER_NOTE_ID
                | ParamInfoFlags::IS_AUTOMATABLE_PER_KEY
                | ParamInfoFlags::IS_AUTOMATABLE_PER_CHANNEL
        ));
        assert_eq!(params.get_value(&mut handle, info.id), Some(d.default), "{}", d.key);
        // Text both ways, over the whole range (every step of the stepped ones but Seed).
        let mut text = [0u8; 128];
        let points: Vec<f64> = if stepped && d.id != P::Seed {
            (0..=d.step_count()).map(|k| d.min + k as f64).collect()
        } else {
            (0..=16).map(|k| d.to_plain(k as f64 / 16.0)).chain([d.default]).collect()
        };
        for v in points {
            let shown = params.value_to_text(&mut handle, info.id, v, &mut text).expect("value_to_text");
            let shown = std::str::from_utf8(shown).unwrap().to_owned();
            assert_eq!(shown, d.format_plain(v), "{}", d.key);
            assert!(!shown.trim().is_empty(), "{}: no value has blank text", d.key);
            let back = params.text_to_value(&mut handle, info.id, &CString::new(shown.clone()).unwrap()).expect("text_to_value");
            assert_eq!(Some(back), d.parse_plain(&shown), "{} {shown}", d.key);
            assert!((d.min..=d.max).contains(&back), "{} {shown} -> {back}", d.key);
            if stepped {
                assert_eq!(back, v, "{} {shown}: a step's text names that step", d.key);
            } else {
                assert!((back - v).abs() <= (d.max - d.min) * 0.01, "{} {shown} -> {back}", d.key);
            }
        }
        assert!(params.value_to_text(&mut handle, info.id, f64::NAN, &mut text).is_err());
        assert!(params.text_to_value(&mut handle, info.id, c"not a value").is_none());
    }
    // The names a host shows for the choices and the switch.
    let mut text = [0u8; 128];
    let mut shown = |id: P, v: f64| -> String {
        let t = params.value_to_text(&mut handle, ClapId::new(id.id()), v, &mut text).unwrap();
        std::str::from_utf8(t).unwrap().to_owned()
    };
    assert_eq!([shown(P::Mode, 0.0), shown(P::Mode, 1.0), shown(P::Mode, 2.0)], ["Scan", "Spectrum", "Colony"]);
    assert_eq!([shown(P::ScanPath, 0.0), shown(P::ScanPath, 1.0), shown(P::ScanPath, 2.0)], ["Circle", "Figure Eight", "Trefoil Trace"]);
    assert_eq!([shown(P::Freeze, 0.0), shown(P::Freeze, 1.0)], ["Off", "On"]);
    assert_eq!([shown(P::Seed, 2026.0), shown(P::InjectRadius, 4.0)], ["2026", "4 cells"]);
    assert_eq!(params.text_to_value(&mut handle, ClapId::new(P::Mode.id()), c"Colony"), Some(2.0));
    assert_eq!(params.text_to_value(&mut handle, ClapId::new(P::ScanPath.id()), c"figure eight"), Some(1.0));
    assert_eq!(params.text_to_value(&mut handle, ClapId::new(P::Freeze.id()), c"On"), Some(1.0));
    assert_eq!(params.text_to_value(&mut handle, ClapId::new(P::Release.id()), c"1.5 s"), Some(1_500.0));
    let mut buf = ParamInfoBuffer::new();
    assert!(params.get_info(&mut handle, PARAM_COUNT as u32, &mut buf).is_none());
    assert_eq!(params.get_value(&mut handle, ClapId::new(999)), None);
    assert_eq!(params.get_value(&mut handle, ClapId::new(1)), None);
    assert_eq!(params.get_value(&mut handle, ClapId::new(99)), None);
    assert_eq!(params.get_value(&mut handle, ClapId::new(141)), None);

    // Activated, the latency is the same, at another rate too.
    let proc_ = start_at(&mut inst, 96_000.0, 256);
    let mut handle = inst.plugin.plugin_handle();
    assert_eq!(handle.get_extension::<PluginLatency>().unwrap().get(&mut handle), 0);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn notes_automation_and_controllers_match_the_engine_at_every_rate_and_block_size() {
    let entry = load_entry();
    let frames = 24_000;
    let mut timeline = performance();
    for rate in [44_100.0, 48_000.0, 96_000.0] {
        let (expected, expected_ends) = reference_at(&quick(), rate, &mut timeline, frames);
        assert!(expected.peak() > 0.02, "{rate}: the reference really plays: {}", expected.peak());
        assert_eq!(expected_ends.len(), PERFORMANCE_IDS.len(), "{rate}: every native note ends: {expected_ends:?}");
        let partitions: &[&[usize]] = if rate == 48_000.0 {
            &[&[7], &[64], &[127], &[256], &[511], &[1024], &[8192], &[1, 5, 64, 3, 480, 2, 31, 1000]]
        } else {
            &[&[64], &[511], &[1, 5, 64, 3, 480, 2, 31, 1000]]
        };
        for blocks in partitions {
            let mut inst = instantiate(&entry);
            set_patch(&mut inst, &quick());
            let mut proc_ = start_at(&mut inst, rate, 8192);
            let (out, back) = run(&mut proc_, &mut timeline, frames, blocks);
            assert!(
                out.bit_equal(&expected),
                "{rate} Hz, blocks {blocks:?}: the CLAP binary is not bit-identical to the engine (difference {:?})",
                out.difference(&expected)
            );
            assert_eq!(back.note_ends, expected_ends, "{rate} Hz, blocks {blocks:?}: NOTE_END events differ from the engine's");
            assert!(back.values.is_empty() && back.gestures.is_empty(), "host automation must not be echoed back");
            sleep_means_rest(&out, &back, &mut timeline, frames);
            // The host reads back the last value of everything it automated.
            let v = values_of(&mut inst);
            assert_eq!(
                (v.get(P::Feed), v.get(P::Evolution), v.get(P::Width), v.get(P::ScanX), v.get(P::ScanPath), v.get(P::Mode)),
                (0.06, 480.0, 1.0, 0.25, 2.0, 2.0)
            );
            assert_eq!((v.get(P::Seed), v.get(P::Freeze)), (77.0, 0.0));
            inst.plugin.deactivate(proc_.stop_processing());
        }
        // Every NOTE_END names the note it belongs to, once; the MIDI note (key 45) is not among them.
        let mut ids: Vec<i32> = expected_ends.iter().map(|e| e.3).collect();
        ids.sort();
        assert_eq!(ids, PERFORMANCE_IDS, "{expected_ends:?}");
        assert!(expected_ends.iter().all(|e| e.2 != 45));
    }
}

#[test]
fn each_engine_a_seed_change_and_a_freeze_match_the_engine_sample_for_sample() {
    let entry = load_entry();
    let frames = 14_400;
    for mode in [0.0, 1.0, 2.0] {
        // One engine per run, with a chord, so nothing but that readout sounds; then the two
        // field events on their own: a new seed (the field is written anew on the next tick)
        // and a freeze with a note that must not disturb the field.
        let patch = quick().with(P::Mode, mode).with(P::Anchor, 0.0);
        let mut t = Timeline::new();
        t.note_id(0, 9_000, 0, 48, 1, 1.0).note_id(300, 9_000, 0, 55, 2, 0.8).note_id(900, 9_000, 0, 64, 3, 0.9);
        t.param(3_333, P::Seed, 4_242.0);
        t.param(6_001, P::Freeze, 1.0);
        t.note_id(7_000, 2_000, 5, 71, 4, 1.0);
        t.param(10_001, P::Freeze, 0.0);
        t.note_id(11_000, 2_000, 5, 33, 5, 1.0);
        let (expected, expected_ends) = reference(&patch, &mut t, frames);
        assert!(expected.peak() > 0.001, "engine {mode}: the field alone (Anchor 0) sounds: {}", expected.peak());
        for blocks in [&[64usize][..], &[800], &[1, 799, 13, 4096]] {
            let mut inst = instantiate(&entry);
            set_patch(&mut inst, &patch);
            let mut proc_ = start(&mut inst, 4096);
            let (out, back) = run(&mut proc_, &mut t, frames, blocks);
            assert!(out.bit_equal(&expected), "engine {mode}, blocks {blocks:?}: {:?}", out.difference(&expected));
            assert_eq!(back.note_ends, expected_ends, "engine {mode}, blocks {blocks:?}");
            inst.plugin.deactivate(proc_.stop_processing());
        }
        // Neither field event is a no-op the comparison could not see: without it the audio differs.
        for (name, dropped) in [("the Seed change", P::Seed), ("the Freeze", P::Freeze)] {
            let mut without = Timeline::new();
            for (at, kind) in t.events().to_vec() {
                if !matches!(kind, EventKind::Param { id, .. } if id == dropped) {
                    without.at(at, kind);
                }
            }
            let (other, _) = reference(&patch, &mut without, frames);
            assert!(!other.bit_equal(&expected), "engine {mode}: {name} changes what is heard");
        }
    }
    // The three engines read the same field differently.
    let mut t = Timeline::new();
    t.note_id(0, 4_000, 0, 57, 1, 1.0);
    let heard: Vec<Stereo> = [0.0, 1.0, 2.0].iter().map(|m| reference(&quick().with(P::Mode, *m), &mut t, 4_800).0).collect();
    assert!(!heard[0].bit_equal(&heard[1]) && !heard[1].bit_equal(&heard[2]) && !heard[0].bit_equal(&heard[2]));
}

#[test]
fn single_sample_blocks_and_blocks_longer_than_announced_match_the_engine_too() {
    let entry = load_entry();
    let mut timeline = performance();
    let (expected, _) = reference(&quick(), &mut timeline, 6_000);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 64);
    let (out, _) = run(&mut proc_, &mut timeline, 6_000, &[1]);
    assert!(out.bit_equal(&expected));
    inst.plugin.deactivate(proc_.stop_processing());
    // A host that hands over more frames than it announced at activation is
    // still rendered: neither the engine nor the adapter keeps per-block scratch.
    let (expected, expected_ends) = reference(&quick(), &mut timeline, 24_000);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 32);
    let (out, back) = run(&mut proc_, &mut timeline, 24_000, &[4096, 20_000]);
    assert!(out.bit_equal(&expected), "{:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn the_midi_dialect_plays_the_same_notes_with_midi_semantics_and_without_note_ends() {
    let entry = load_entry();
    let frames = 16_000;
    // MIDI has no note IDs: same-key overlaps release first in, first out.
    let mut canonical = Timeline::new();
    canonical.note(0, 6_000, 0, 60, 1.0).note(1_000, 6_000, 0, 60, 64.0 / 127.0).note(2_000, 3_000, 3, 72, 32.0 / 127.0);
    canonical.at(500, EventKind::PitchBend { channel: 0, value: -1.0 });
    canonical.at(3_500, EventKind::Sustain { channel: 3, down: true });
    canonical.at(9_000, EventKind::ResetControllers { channel: 3 });
    canonical.at(10_000, EventKind::NoteOn { origin: Origin::Midi, channel: 5, key: 48, note_id: ANY, velocity: 1.0 });
    canonical.at(10_500, EventKind::AllNotesOff { channel: 5 });
    canonical.at(11_000, EventKind::NoteOn { origin: Origin::Midi, channel: 5, key: 50, note_id: ANY, velocity: 1.0 });
    canonical.at(11_500, EventKind::AllSoundOff { channel: 5 });
    // Once with the field evolving (the MIDI notes disturb it) and once with it frozen.
    for (name, patch) in [("evolving", quick()), ("frozen", still())] {
        let (expected, expected_ends) = reference(&patch, &mut canonical, frames);
        assert!(expected.peak() > 0.02, "{name}: {}", expected.peak());
        assert!(expected_ends.is_empty(), "the engine ended five MIDI notes; none of them answers a CLAP note-on");
        let mut inst = instantiate(&entry);
        set_patch(&mut inst, &patch);
        let mut proc_ = start(&mut inst, 512);
        let (out, back) = run(&mut proc_, &mut canonical, frames, &[512, 100]);
        assert!(out.bit_equal(&expected), "{name}: MIDI dialect differs from the engine: {:?}", out.difference(&expected));
        assert!(back.note_ends.is_empty(), "NOTE_END is not sent for notes that arrived as MIDI: {:?}", back.note_ends);
        sleep_means_rest(&out, &back, &mut canonical, frames);
        if name == "frozen" {
            // The notes did end: the plugin goes to sleep, which it never does with an end still queued.
            assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep);
        } else {
            assert!(back.statuses.iter().all(|s| s.1 == ProcessStatus::Continue), "an evolving field is never at rest");
        }
        inst.plugin.deactivate(proc_.stop_processing());
    }

    // A MIDI note-on with velocity 0 is a note-off; a CLAP note-on with velocity 0 is a note.
    // A native off does not release a MIDI note of the same key, and the other way round.
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let mut ev = EventBuffer::new();
    ev.push(&MidiEvent::new(0, 0, [0x90, 60, 100]));
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 5), 0.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, 72, 6), 1.0));
    ev.push(&MidiEvent::new(10, 0, [0x80, 72, 0])); // MIDI off for a key only a native note holds: nothing
    ev.push(&MidiEvent::new(20, 0, [0x90, 60, 0])); // releases the MIDI note on key 60, not the native one

    // MIDI this instrument does not implement is ignored without harm.
    for data in [[0xB0, 1, 127], [0xC0, 5, 0], [0xD0, 100, 0], [0xA0, 60, 100], [0xF8, 0, 0], [0x90, 0xFF, 0x40]] {
        ev.push(&MidiEvent::new(30, 0, data));
    }
    // MIDI on a port this plugin does not have.
    ev.push(&MidiEvent::new(40, 1, [0x90, 80, 127]));
    let mut out = Stereo::silence(4_800);
    let mut back = Returned::default();
    call(&mut proc_, &ev, &mut out, 0, &mut back);
    assert!(back.note_ends.is_empty(), "the two native notes are still held: {:?}", back.note_ends);
    // The same call as the engine hears it: three note-ons, the MIDI key-up that matches nothing, the MIDI key-up of key 60.
    let mut want = Timeline::new();
    want.at(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key: 60, note_id: ANY, velocity: 100.0 / 127.0 });
    want.at(0, native_on(0, 60, 5, 0.0));
    want.at(0, native_on(0, 72, 6, 1.0));
    want.at(10, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, 72) });
    want.at(20, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, 60) });
    let (expected, _) = reference(&quick(), &mut want, 4_800);
    assert!(out.bit_equal(&expected), "{:?}", out.difference(&expected));
    // Releasing the native notes by ID ends exactly those two.
    let mut ev = EventBuffer::new();
    ev.push(&NoteOffEvent::new(0, pckn(0, 60, 5), 0.0));
    ev.push(&NoteOffEvent::new(0, pckn(0, 72, 6), 0.0));
    call(&mut proc_, &ev, &mut out, 4_800, &mut back);
    let mut ended: Vec<(i16, i32)> = back.note_ends.iter().map(|e| (e.2, e.3)).collect();
    ended.sort();
    assert_eq!(ended, vec![(60, 5), (72, 6)]);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn events_at_the_edges_of_a_block_and_ties_keep_their_order() {
    let entry = load_entry();
    // Notes exactly on block boundaries, at offset 0 and at the last sample,
    // and same-sample ties: pedal before key-up holds, key-up before pedal releases.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    t.at(255, native_on(0, 64, 2, 1.0));
    t.at(256, native_on(0, 67, 3, 1.0));
    t.at(1_023, EventKind::Sustain { channel: 0, down: true });
    t.at(1_023, native_off(0, 60, 1)); // held by the pedal
    t.at(1_024, native_off(1, 60, 1)); // other channel: no-op
    t.at(2_047, native_off(0, 64, 2));
    t.at(2_047, EventKind::Sustain { channel: 0, down: false }); // releases 60 and 64
    t.at(2_048, EventKind::Param { id: P::OutputDb, plain: -30.0 });
    t.at(2_048, EventKind::Param { id: P::OutputDb, plain: 0.0 }); // the later one wins
                                                                   // The same tie on a field switch, exactly on a field tick (frame 3 199 at 48 kHz).
    t.at(3_199, EventKind::Param { id: P::Freeze, plain: 1.0 });
    t.at(3_199, EventKind::Param { id: P::Seed, plain: 9.0 });
    t.at(3_199, EventKind::Param { id: P::Freeze, plain: 0.0 });
    let frames = 8_192;
    let (expected, expected_ends) = reference(&quick(), &mut t, frames);
    for blocks in [&[256usize][..], &[1024], &[255, 1, 768], &[3_199, 1, 800]] {
        let mut inst = instantiate(&entry);
        set_patch(&mut inst, &quick());
        let mut proc_ = start(&mut inst, 4096);
        let (out, back) = run(&mut proc_, &mut t, frames, blocks);
        assert!(out.bit_equal(&expected), "blocks {blocks:?}");
        assert_eq!(back.note_ends, expected_ends);
        assert!(back.statuses.iter().all(|s| s.1 == ProcessStatus::Continue), "note 3 is held: the plugin must not ask to sleep");
        let v = values_of(&mut inst);
        assert_eq!((v.get(P::OutputDb), v.get(P::Freeze), v.get(P::Seed)), (0.0, 0.0, 9.0), "the host reads back the last value it sent");
        inst.plugin.deactivate(proc_.stop_processing());
    }
    assert_eq!(expected_ends.iter().map(|e| e.3).collect::<Vec<_>>(), vec![1, 2], "notes 1 and 2 ended; 3 is still held");
}

#[test]
fn an_event_stamped_at_the_block_length_is_the_first_of_the_next_call() {
    let entry = load_entry();
    // Some hosts stamp end-of-block events with `frames_count`. It is admitted and is exactly
    // the event at offset 0 of the next call.
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(512, pckn(0, 60, 1), 1.0));
    ev.push(&ParamValueEvent::new(512, ClapId::new(P::Width.id()), Pckn::match_all(), 1.0));
    let mut first = Stereo::silence(512);
    let mut back = Returned::default();
    call(&mut proc_, &ev, &mut first, 0, &mut back);
    assert!(silent(&first), "nothing of the note is in the call that only announced it");
    let mut second = Stereo::silence(512);
    call(&mut proc_, &EventBuffer::new(), &mut second, 512, &mut back);
    assert_eq!(values_of(&mut inst).get(P::Width), 1.0);
    let mut t = Timeline::new();
    t.at(512, native_on(0, 60, 1, 1.0));
    t.param(512, P::Width, 1.0);
    let (expected, _) = reference(&quick(), &mut t, 1_024);
    assert!(
        second.peak() > 0.0 && first.l[..] == expected.l[..512] && second.l[..] == expected.l[512..] && second.r[..] == expected.r[512..]
    );
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn note_ends_follow_steals_chokes_wildcards_and_note_ids() {
    let entry = load_entry();
    let mut t = Timeline::new();
    // Ten held notes on eight voices: notes 9 and 10 steal the two oldest.
    for k in 0..10u8 {
        t.at(100 * k as u64, native_on(0, 50 + k, 1 + k as i32, 0.9));
    }
    // A key-up that names only a note ID, a choke of one key on any channel, a late off for a stolen note
    // (which must not touch anything), a same-key pair told apart by ID, and a wildcard choke of everything.
    t.at(3_000, native_off(-1, -1, 7));
    t.at(3_500, EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: 55, note_id: -1 } });
    t.at(3_600, native_off(0, 50, 1));
    t.at(4_000, native_on(1, 70, 21, 1.0));
    t.at(4_010, native_on(1, 70, 22, 1.0));
    t.at(4_500, native_off(1, 70, 22));
    t.at(8_000, EventKind::NoteChoke { addr: NoteAddr::ALL });
    let frames = 12_000;
    // The field is frozen here, so that rest (and with it `Sleep`) follows the last note.
    let (expected, expected_ends) = reference(&still(), &mut t, frames);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &still());
    let mut proc_ = start(&mut inst, 512);
    let (out, back) = run(&mut proc_, &mut t, frames, &[512, 77]);
    assert!(out.bit_equal(&expected), "{:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    let end_of = |id: i32| -> u64 {
        let all: Vec<_> = back.note_ends.iter().filter(|e| e.3 == id).collect();
        assert_eq!(all.len(), 1, "note {id} ends exactly once: {:?}", back.note_ends);
        assert_eq!(
            (all[0].1, all[0].2),
            if id > 20 { (1, 70) } else { (0, 49 + id as i16) },
            "note {id}: the channel and key of its note-on"
        );
        all[0].0
    };
    // The stolen notes end with the last sample of their 32-sample residual fade.
    assert_eq!((end_of(1), end_of(2)), (800 + 31, 900 + 31), "stolen notes end with their residual fades");
    // The release by ID ends note 7 after its release (20 ms = 960 frames).
    assert_eq!(end_of(7), 3_000 + 960);
    // The choke ends key 55 (note 6) in the frame of the choke.
    assert_eq!(end_of(6), 3_500);
    // Same key, two IDs: the off for 22 ended 22, not 21.
    assert_eq!(end_of(22), 4_500 + 960);
    // Everything else ends at the wildcard choke; nothing ends twice, no ID is left over.
    for id in [3, 4, 5, 8, 9, 10, 21] {
        assert_eq!(end_of(id), 8_000, "note {id}");
    }
    assert_eq!(back.note_ends.len(), 12);
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep, "nothing is left sounding or queued");
    sleep_means_rest(&out, &back, &mut t, frames);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn note_ends_of_notes_without_ids_follow_the_header_one_voice_per_port_channel_and_key() {
    // `clap/events.h` (CLAP 1.2.2): "NOTE_END is sent by the plugin to the host. The port, channel,
    // key and note_id are those given by the host in the NOTE_ON event" and "CLAP assumes that the
    // host will allocate a unique voice on NOTE_ON event for a given port, channel and key. This
    // voice will run until the plugin will instruct the host to terminate it by sending a NOTE_END
    // event." A host that sends no note IDs therefore has one voice per port, channel and key.
    let entry = load_entry();
    let on = |at: u32, channel: i16, key: i16| NoteOnEvent::new(at, pckn(channel, key, -1), 1.0);
    let off = |at: u32, channel: i16, key: i16| NoteOffEvent::new(at, pckn(channel, key, -1), 0.0);
    let fresh = || {
        let mut inst = instantiate(&entry);
        set_patch(&mut inst, &still());
        let proc_ = start(&mut inst, 4_096);
        (inst, proc_)
    };
    // What the engine itself counts as ended for the same events: every note, once.
    let engine_ends = |timeline: &mut Timeline, frames: usize| reference(&still(), timeline, frames).1;

    // The header's own sequence, in one process call: two notes start at t0, both keys go up at t1,
    // both notes have ended at t2 (the 20 ms release), and key 64 is struck again at t3. "Here the
    // plugin finished processing all the frames and will tell the host to terminate the voice on key
    // 16 but not 64, because a note has been started at t3".
    let (mut inst, mut proc_) = fresh();
    let mut ev = EventBuffer::new();
    ev.push(&on(0, 0, 16));
    ev.push(&on(0, 0, 64));
    ev.push(&off(100, 0, 16));
    ev.push(&off(100, 0, 64));
    ev.push(&on(2_000, 0, 64));
    let mut out = Stereo::silence(4_096);
    let mut back = Returned::default();
    call(&mut proc_, &ev, &mut out, 0, &mut back);
    assert_eq!(back.note_ends, vec![(100 + 960, 0, 16, -1)], "key 16 is ended; key 64 sounds again and is not");
    assert!(out.l[2_000..].iter().any(|v| *v != 0.0));
    // The engine ended three notes over the whole stretch; the host is told about its two voices, once each.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 16, -1, 1.0)).at(0, native_on(0, 64, -1, 1.0));
    t.at(100, native_off(0, 16, -1)).at(100, native_off(0, 64, -1));
    t.at(2_000, native_on(0, 64, -1, 1.0)).at(4_096, native_off(0, 64, -1));
    assert_eq!(engine_ends(&mut t, 8_192), vec![(1_060, 0, 16, -1), (1_060, 0, 64, -1), (4_096 + 960, 0, 64, -1)]);
    // The second note on key 64 goes: now the host's voice for that key is ended, once.
    let mut ev = EventBuffer::new();
    ev.push(&off(0, 0, 64));
    let mut rest = Stereo::silence(4_096);
    call(&mut proc_, &ev, &mut rest, 4_096, &mut back);
    assert_eq!(back.note_ends, vec![(1_060, 0, 16, -1), (4_096 + 960, 0, 64, -1)]);
    assert_eq!(back.statuses.last().unwrap().1, ProcessStatus::Sleep, "nothing is left sounding or owed");
    // The audio is the engine's all along: only the reports differ.
    let (want, _) = reference(&still(), &mut t, 8_192);
    assert!(out.l[..] == want.l[..4_096] && rest.l[..] == want.l[4_096..] && rest.r[..] == want.r[4_096..]);
    inst.plugin.deactivate(proc_.stop_processing());

    // The same key struck twice and released twice, across many calls: the first note to end leaves
    // the other sounding, so the key's voice is ended when the second one has ended.
    let mut twice = Timeline::new();
    twice.at(0, native_on(0, 64, -1, 1.0)).at(500, native_on(0, 64, -1, 0.5));
    twice.at(1_000, native_off(0, 64, -1)).at(3_000, native_off(0, 64, -1));
    assert_eq!(engine_ends(&mut twice, 6_000), vec![(1_960, 0, 64, -1), (3_960, 0, 64, -1)]);
    for blocks in [&[256usize][..], &[1, 77, 500], &[2_048], &[4_096]] {
        let (mut inst, mut proc_) = fresh();
        let (_, back) = run(&mut proc_, &mut twice, 6_000, blocks);
        // One NOTE_END for the key's one voice, whatever the block size. When both notes end inside
        // one call it carries the frame of the first of them (the header's example marks the time of
        // a NOTE_END as ignored: what counts is which voices the host is told to end by the end of the call).
        let want = if blocks[0] == 4_096 { 1_960 } else { 3_960 };
        assert_eq!(back.note_ends, vec![(want, 0, 64, -1)], "blocks {blocks:?}");
        inst.plugin.deactivate(proc_.stop_processing());
    }
    // With note IDs the host can tell the two apart, and each is ended when it ends.
    let mut named = Timeline::new();
    named.at(0, native_on(0, 64, 1, 1.0)).at(500, native_on(0, 64, 2, 0.5));
    named.at(1_000, native_off(0, 64, 1)).at(3_000, native_off(0, 64, 2));
    let (mut inst, mut proc_) = fresh();
    let (_, back) = run(&mut proc_, &mut named, 6_000, &[256]);
    assert_eq!(back.note_ends, vec![(1_960, 0, 64, 1), (3_960, 0, 64, 2)]);
    inst.plugin.deactivate(proc_.stop_processing());

    // The header's other example: "a host may choose to issue a note id only at note on. So you may
    // see a message stream like NOTE_ON [0,0,60,184], NOTE_OFF [0,0,60,-1] and the host will expect
    // the first voice to be released." Each end names the ID its note-on carried.
    let (mut inst, mut proc_) = fresh();
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 184), 1.0));
    ev.push(&NoteOnEvent::new(200, pckn(0, 60, 185), 1.0));
    ev.push(&off(1_000, 0, 60));
    ev.push(&off(2_000, 0, 60));
    let mut out = Stereo::silence(4_096);
    let mut back = Returned::default();
    call(&mut proc_, &ev, &mut out, 0, &mut back);
    assert_eq!(back.note_ends, vec![(1_960, 0, 60, 184), (2_960, 0, 60, 185)], "first in, first out; ended by their own IDs");
    inst.plugin.deactivate(proc_.stop_processing());

    // Another channel, another key and a MIDI note on the same key are other voices (the MIDI note is
    // none of the host's CLAP voices at all): they hold nothing back.
    let mut others = Timeline::new();
    others.at(0, native_on(0, 64, -1, 1.0)).at(0, native_on(1, 64, -1, 1.0)).at(0, native_on(0, 65, -1, 1.0));
    others.note(0, 5_000, 0, 64, 1.0);
    others.at(1_000, native_off(0, 64, -1));
    let (mut inst, mut proc_) = fresh();
    let (_, back) = run(&mut proc_, &mut others, 4_000, &[256]);
    assert_eq!(back.note_ends, vec![(1_960, 0, 64, -1)]);
    inst.plugin.deactivate(proc_.stop_processing());

    // Two notes of one key that end in the same call, with nothing of that key left: one NOTE_END.
    let mut both = Timeline::new();
    both.at(0, native_on(3, 70, -1, 1.0)).at(10, native_on(3, 70, -1, 1.0)).at(20, native_on(3, 71, -1, 1.0));
    both.at(500, EventKind::NoteChoke { addr: NoteAddr::ALL });
    assert_eq!(engine_ends(&mut both, 1_024).len(), 3);
    let (mut inst, mut proc_) = fresh();
    let (_, back) = run(&mut proc_, &mut both, 1_024, &[1_024]);
    assert_eq!(back.note_ends, vec![(500, 3, 70, -1), (500, 3, 71, -1)]);
    inst.plugin.deactivate(proc_.stop_processing());

    // A stolen note without an ID is ended when its residual fade is over, like one with an ID,
    // unless its key was struck again meanwhile.
    let mut stolen = Timeline::new();
    for k in 0..9u8 {
        stolen.at(100 * k as u64, native_on(0, 40 + k, -1, 0.9));
    }
    stolen.at(1_000, native_on(0, 41, -1, 0.9)); // steals the oldest left (key 41 itself): its key sounds on
    let (mut inst, mut proc_) = fresh();
    let (_, back) = run(&mut proc_, &mut stolen, 2_048, &[512]);
    assert_eq!(back.note_ends, vec![(800 + 31, 0, 40, -1)], "key 40 was stolen and is over; key 41 was stolen and struck again");
    inst.plugin.deactivate(proc_.stop_processing());
}

/// Patches that between them use every engine, both ends of ranges and
/// values that need all of a `f64`.
fn patches() -> Vec<ParamValues> {
    let mut all: Vec<ParamValues> = FACTORY.iter().map(|p| p.values()).collect();
    all.push(ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].min)));
    all.push(ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].max)));
    all.push(
        ParamValues::default()
            .with(P::Mode, 1.0)
            .with(P::Feed, 0.030_000_000_000_000_002)
            .with(P::Kill, 0.057)
            .with(P::Seed, 65_535.0)
            .with(P::ScanPath, 1.0)
            .with(P::ColonyDecay, 0.1 + 0.2)
            .with(P::OutputDb, -0.000_001),
    );
    all.push(ParamValues::default().with(P::Mode, 2.0).with(P::Freeze, 1.0).with(P::InjectRadius, 6.0).with(P::Evolution, 0.0));
    all
}

#[test]
fn state_is_the_core_document_round_trips_and_rejects_bad_input_untouched() {
    let entry = load_entry();
    let mut a = instantiate(&entry);
    // A fresh instance saves exactly the core's default document.
    assert_eq!(save_state(&mut a), MorState::default().to_bytes(), "CLAP state bytes are the core state document");
    let text = String::from_utf8(save_state(&mut a)).unwrap();
    assert!(text.contains("\"kind\": \"morphogenesis-state\"") && text.contains("\"version\": 3"), "{text}");
    for d in DESCRIPTORS.iter() {
        assert!(text.contains(&format!("\"{}\": ", d.key)), "the document names {}", d.key);
    }
    // A recipe, not a snapshot: the document is the 41 parameters and nothing of the field.
    assert!(text.len() < 1_024, "{} bytes", text.len());
    // Every factory preset and a few extreme patches survive a round trip through the ABI bit for bit.
    for (i, patch) in patches().iter().enumerate() {
        let doc = MorState::new(*patch).to_bytes();
        let rescans = a.counters.rescans.load(Ordering::Relaxed);
        assert!(load_state(&mut a, &doc), "patch {i}");
        assert_eq!(a.counters.rescans.load(Ordering::Relaxed), rescans + 1, "after a state load the host is asked to rescan values");
        assert_eq!(values_of(&mut a), *patch, "patch {i}");
        assert_eq!(save_state(&mut a), doc, "patch {i}: saved bytes differ from what was loaded");
    }
    // A second instance loads what the first saved.
    let mut b = instantiate(&entry);
    assert!(load_state(&mut b, &save_state(&mut a)));
    assert_eq!(values_of(&mut b), values_of(&mut a));

    // Rejections: nothing changes, no rescan is requested.
    assert!(load_state(&mut a, &MorState::default().to_bytes()));
    let good = save_state(&mut a);
    let before = values_of(&mut a);
    let rescans = a.counters.rescans.load(Ordering::Relaxed);
    let text = String::from_utf8(good.clone()).unwrap();
    let mut oversized = good.clone();
    oversized.resize(64 * 1024 + 1, b' ');
    let changed = |from: &str, to: &str| -> Vec<u8> {
        assert!(text.contains(from), "the default document has no {from:?}");
        text.replacen(from, to, 1).into_bytes()
    };
    let bad: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"not json".to_vec(),
        good[..good.len() / 2].to_vec(),
        oversized,
        vec![0xFF, 0xFE, b'{', b'}'],
        changed("\"version\": 3", "\"version\": 4"),
        changed("\"version\": 3", "\"version\": 3.0"),
        changed("morphogenesis-state", "morphogenesis-preset"),
        changed("morphogenesis-state", "attractor-state"),
        changed("\"evolution\"", "\"evolutionn\""),
        changed("\"params\": {", "\"params\": {\n    \"extra\": 1,"),
        changed("\"evolution\":", "\"evolution\": 1.0,\n    \"evolution\":"),
        changed("\"output_db\": -6.0", "\"output_db\": 6.5"),
        changed("\"feed\": 0.035", "\"feed\": 0.0099"),
        changed("\"feed\": 0.035", "\"feed\": \"0.035\""),
        changed("\"sustain\": ", "\"sustain\": 1e999, \"x\": "),
        changed("\"mode\": 0", "\"mode\": 0.5"),
        changed("\"mode\": 0", "\"mode\": 3"),
        changed("\"freeze\": 0", "\"freeze\": 0.5"),
        changed("\"scan_path\": 0", "\"scan_path\": 3"),
        changed("\"inject_radius\": 4", "\"inject_radius\": 1"),
        changed("\"seed\": 2026", "\"seed\": 70000"),
        changed("\"seed\": 2026", "\"seed\": 2026.5"),
        changed("\"mode\": 0,\n", ""),
        [good.as_slice(), b"{}"].concat(),
    ];
    for (i, doc) in bad.iter().enumerate() {
        assert!(!load_state(&mut a, doc), "bad document {i} was accepted: {:?}", String::from_utf8_lossy(&doc[..doc.len().min(80)]));
        assert_eq!(values_of(&mut a), before, "bad document {i} changed the patch");
        assert_eq!(save_state(&mut a), good, "bad document {i} changed the saved state");
    }
    assert_eq!(a.counters.rescans.load(Ordering::Relaxed), rescans, "a rejected state must not trigger a rescan");

    // An invalid document offered while notes play changes nothing that is heard either.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    let (expected, _) = reference(&before, &mut t, 4_096);
    let mut proc_ = start(&mut a, 256);
    let (first, _) = run(&mut proc_, &mut t, 2_048, &[256]);
    for doc in &bad {
        assert!(!load_state(&mut a, doc));
    }
    let mut none = Timeline::new();
    let (second, back) = run(&mut proc_, &mut none, 2_048, &[256]);
    assert!(back.note_ends.is_empty());
    assert!(first.l[..] == expected.l[..2_048] && second.l[..] == expected.l[2_048..] && second.r[..] == expected.r[2_048..]);
    a.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn a_state_loaded_while_playing_replaces_the_patch_restarts_the_field_and_keeps_the_notes_sounding() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut proc_ = start(&mut inst, 256);
    let mut held = Timeline::new();
    held.at(0, native_on(0, 60, 7, 1.0));
    held.at(0, native_on(0, 67, 8, 1.0));
    let (playing, _) = run(&mut proc_, &mut held, 4_096, &[256]);
    assert!(playing.peak() > 0.01);
    // The host loads a state from its main thread while audio runs: another engine, another seed, other controls.
    let restored =
        ParamValues::default().with(P::Mode, 2.0).with(P::Seed, 31.0).with(P::OutputDb, 0.0).with(P::Feed, 0.03).with(P::Kill, 0.057);
    let processes = inst.counters.processes.load(Ordering::Relaxed);
    assert!(load_state(&mut inst, &MorState::new(restored).to_bytes()));
    assert_eq!(values_of(&mut inst), restored, "visible to the host at once");
    assert_eq!(
        inst.counters.processes.load(Ordering::Relaxed),
        processes + 1,
        "an active plugin asks to be processed so it takes the load"
    );
    let mut none = Timeline::new();
    let (after, back) = run(&mut proc_, &mut none, 1_024, &[256]);
    assert!(back.note_ends.is_empty(), "a state load does not end notes: {:?}", back.note_ends);
    assert!(after.peak() > 0.01, "the held notes keep sounding");
    // A new note plays the restored patch.
    let mut note = Timeline::new();
    note.at(0, native_on(0, 69, 9, 1.0));
    let (new_note, _) = run(&mut proc_, &mut note, 2_048, &[256]);
    // The same document again: the seed did not change, and the field is written anew all the same.
    assert!(load_state(&mut inst, &MorState::new(restored).to_bytes()));
    let (again, _) = run(&mut proc_, &mut none, 2_048, &[256]);
    // All of it is exactly the engine: the patch replaced at the call boundary, the field written
    // anew from the patch's seed on the next tick, the held notes with the engine, phase and
    // envelope they started with, the controls gliding.
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, &ParamValues::default()).unwrap();
    let (want_playing, _) = render_into(&mut engine, &mut held, 4_096, &[256]);
    engine.restore(&restored);
    assert!(engine.reseed_pending());
    let (want_after, _) = render_into(&mut engine, &mut none, 1_024, &[256]);
    let (want_new, _) = render_into(&mut engine, &mut note, 2_048, &[256]);
    engine.restore(&restored);
    assert!(engine.reseed_pending(), "the same patch again still asks for a new field");
    let (want_again, _) = render_into(&mut engine, &mut none, 2_048, &[256]);
    assert!(playing.bit_equal(&want_playing));
    assert!(after.bit_equal(&want_after), "after the load: {:?}", after.difference(&want_after));
    assert!(new_note.bit_equal(&want_new), "a note of the restored patch: {:?}", new_note.difference(&want_new));
    assert!(again.bit_equal(&want_again), "after the second load: {:?}", again.difference(&want_again));
    // The second load is audible: a reference that skips it plays something else.
    let mut skipped = Engine::new(PrepareSpec { sample_rate: FS, max_block: 256 }, &ParamValues::default()).unwrap();
    let _ = render_into(&mut skipped, &mut held, 4_096, &[256]);
    skipped.restore(&restored);
    let _ = render_into(&mut skipped, &mut none, 1_024, &[256]);
    let _ = render_into(&mut skipped, &mut note, 2_048, &[256]);
    let (not_reloaded, _) = render_into(&mut skipped, &mut none, 2_048, &[256]);
    assert!(!again.bit_equal(&not_reloaded), "loading the same state again restarts the field: a state is a recipe");
    inst.plugin.deactivate(proc_.stop_processing());
    // The state survives deactivation.
    assert_eq!(values_of(&mut inst), restored);
}

#[test]
fn reset_silences_everything_restarts_the_field_and_the_tail_follows_held_notes() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let counters = inst.counters.clone();
    let mut proc_ = start(&mut inst, 256);
    let tail = |proc_: &mut StartedPluginAudioProcessor<TestHost>| {
        let mut h = proc_.plugin_handle();
        h.get_extension::<PluginTail>().expect("tail extension").get(&mut h)
    };
    // Nothing held: a finite, conservative tail: the 20 s release, its last sample and a 32-frame residual fade.
    let finite = TailLength::Finite(release_tail_frames(FS) as u32);
    assert_eq!(finite, TailLength::Finite(20 * 48_000 + 1 + 32));
    assert_eq!(tail(&mut proc_), finite);
    let mut t = Timeline::new();
    t.at(10, native_on(0, 60, 1, 1.0));
    let (out, _) = run(&mut proc_, &mut t, 1_024, &[256]);
    assert!(out.peak() > 0.01);
    assert_eq!(tail(&mut proc_), TailLength::Infinite, "a held note does not end by itself");
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 1, "the host is told the tail changed");
    // The pedal holds it after the key is up; with both up the tail is finite again while the release still sounds.
    let mut t = Timeline::new();
    t.at(0, EventKind::Sustain { channel: 0, down: true });
    t.at(10, native_off(0, 60, 1));
    let _ = run(&mut proc_, &mut t, 256, &[256]);
    assert_eq!(tail(&mut proc_), TailLength::Infinite, "a pedal holds the note");
    let mut t = Timeline::new();
    t.at(0, EventKind::Sustain { channel: 0, down: false });
    let (releasing, _) = run(&mut proc_, &mut t, 256, &[256]);
    assert!(releasing.peak() > 0.0, "the one-second release is sounding");
    assert_eq!(tail(&mut proc_), finite, "nothing is held: the release is the tail");
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 2);
    let mut t = Timeline::new();
    t.at(0, native_on(0, 62, 2, 1.0));
    let _ = run(&mut proc_, &mut t, 2_048, &[256]);
    assert_eq!(tail(&mut proc_), TailLength::Infinite);
    // Host reset: silence at once, no tail, nothing held. The tail is right at once: no block has to
    // run first (a host may reset a plugin and then leave it alone).
    proc_.reset();
    assert_eq!(tail(&mut proc_), finite, "the reset removed the held note, and the tail says so before any block");
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 4);
    let mut none = Timeline::new();
    let (after, back) = run(&mut proc_, &mut none, 512, &[256]);
    assert!(after.l.iter().chain(after.r.iter()).all(|v| v.to_bits() == 0), "exact silence after reset");
    assert!(back.note_ends.is_empty(), "a reset reports no note ends: the host dropped the notes itself");
    assert_eq!(tail(&mut proc_), finite);
    assert_eq!(counters.tail_changed.load(Ordering::Relaxed), 4);
    // A stale off for the note that the reset removed is harmless; a new note plays, and it plays
    // what a fresh engine plays 512 frames after it was prepared: the reset wrote the field anew
    // from the patch's seed and restarted the clock, so nothing of the two disturbed notes is left.
    let mut t = Timeline::new();
    t.at(0, native_off(0, 62, 2));
    t.at(0, native_on(0, 72, 3, 1.0));
    let (again, _) = run(&mut proc_, &mut t, 1_024, &[256]);
    let mut later = Timeline::new();
    later.at(512, native_off(0, 62, 2));
    later.at(512, native_on(0, 72, 3, 1.0));
    let (fresh, _) = reference(&ParamValues::default(), &mut later, 512 + 1_024);
    assert!(again.peak() > 0.01);
    assert!(again.l[..] == fresh.l[512..] && again.r[..] == fresh.r[512..], "after a reset the plugin replays like a fresh engine");
    inst.plugin.deactivate(proc_.stop_processing());

    // The tail at every rate is the engine's.
    for rate in [32_000.0, 44_100.0, 192_000.0] {
        let mut inst = instantiate(&entry);
        let mut proc_ = start_at(&mut inst, rate, 256);
        assert_eq!(tail(&mut proc_), TailLength::Finite((20.0 * rate) as u32 + 33), "{rate}");
        inst.plugin.deactivate(proc_.stop_processing());
    }
}

#[test]
fn an_evolving_field_keeps_the_plugin_awake_in_exact_silence_and_only_rest_lets_it_sleep() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 256);
    let mut t = Timeline::new();
    // Nothing for half a second: the default field evolves in silence.
    t.param(24_000, P::Freeze, 1.0); // the field stops: rest
    t.note_id(48_000, 2_000, 0, 60, 1, 1.0); // a note wakes it (and, frozen, does not disturb the field)
    t.param(72_000, P::Sustain, 0.5); // a parameter alone wakes it for its glide
    t.at(84_000, EventKind::PitchBend { channel: 3, value: 1.0 }); // a controller alone too
    t.param(96_000, P::Freeze, 0.0); // the field runs again: awake for as long as it does
    t.param(120_000, P::Evolution, 0.0); // rate 0 stops the chemistry: rest once the rate has arrived
    t.note_id(168_000, 2_000, 0, 64, 2, 1.0); // at rate 0 a note still disturbs the field
    let frames = 192_000;
    let (expected, expected_ends) = reference(&quick(), &mut t, frames);
    let (out, back) = run(&mut proc_, &mut t, frames, &[256]);
    assert!(out.bit_equal(&expected), "neither waking nor sleeping changes what is rendered: {:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    sleep_means_rest(&out, &back, &mut t, frames);
    let status_at = |frame: usize| back.statuses.iter().rev().find(|s| s.0 <= frame).unwrap().1;
    let all = |from: usize, to: usize, want: ProcessStatus| back.statuses.iter().filter(|s| s.0 >= from && s.0 < to).all(|s| s.1 == want);
    let zero = |from: usize, to: usize| out.l[from..to].iter().chain(out.r[from..to].iter()).all(|v| v.to_bits() == 0);
    const TICK: usize = 800; // 48 000 / 60

    // The field evolves and nothing sounds: every call asks to be continued, and every sample is exactly zero.
    assert!(all(0, 24_000, ProcessStatus::Continue), "an evolving field is not at rest, even in silence");
    assert!(zero(0, 48_000), "no voice: exact silence, whatever the field does");
    // Frozen: the call that carries the switch is still awake; a few ticks later the readouts have settled and it rests.
    assert_eq!(status_at(24_000), ProcessStatus::Continue);
    assert!(all(24_000 + 4 * TICK, 47_872, ProcessStatus::Sleep), "frozen and settled: asleep until something arrives");
    // The note: awake from the call that carries the note-on to the one in which its 960-frame release reaches zero.
    for frame in [48_000, 49_000, 50_000, 50_943] {
        assert_eq!(status_at(frame), ProcessStatus::Continue, "frame {frame}");
    }
    let end = back.note_ends[0].0 as usize;
    assert_eq!(end, 50_000 + 960);
    assert_eq!(status_at(end), ProcessStatus::Sleep, "the call in which the note ends and is reported says: nothing more is needed");
    assert!(out.l[48_000..end].iter().any(|v| *v != 0.0) && zero(end + 1, 168_000));
    assert!(all(end + 256, 71_936, ProcessStatus::Sleep));
    // A parameter event alone wakes it: the 10 ms glide of Sustain takes time, during which it must be processed.
    assert_eq!(status_at(72_000), ProcessStatus::Continue);
    assert_eq!(status_at(72_000 + 2_400), ProcessStatus::Continue, "50 ms later the smoother is still closing in");
    assert_eq!(status_at(83_967), ProcessStatus::Sleep, "and then it is at rest");
    // A controller alone wakes it too (the bend glides for a few tens of milliseconds).
    assert_eq!(status_at(84_000), ProcessStatus::Continue);
    assert_eq!(status_at(95_999), ProcessStatus::Sleep);
    // Freeze off: the field evolves again, in silence, and the plugin stays awake for as long as it does.
    assert!(all(96_000, 120_000, ProcessStatus::Continue), "unfrozen: awake again");
    // Evolution Rate 0: still awake while the rate glides down, at rest once it has arrived.
    assert_eq!(status_at(120_000 + 4_800), ProcessStatus::Continue, "100 ms later the rate is still on its way to 0");
    assert!(all(160_000, 167_936, ProcessStatus::Sleep), "rate 0 and settled: at rest");
    // A note at rate 0 disturbs the field (the readouts move) and plays; afterwards: rest.
    assert_eq!(status_at(168_000), ProcessStatus::Continue);
    assert_eq!(status_at(191_999), ProcessStatus::Sleep);
    let sleeping = back.statuses.iter().filter(|s| s.1 == ProcessStatus::Sleep).count();
    assert!(sleeping > 250, "{sleeping} of {} calls", back.statuses.len());
    // Every call of exact zeros came back flagged constant, and no other (checked call by call in `run`).
    let zero_calls = back.statuses.iter().filter(|s| zero(s.0, s.0 + 256)).count();
    assert_eq!(back.constant_calls, zero_calls);
    assert!(zero_calls > 700 && zero_calls < back.statuses.len(), "{zero_calls} of {} calls", back.statuses.len());
    inst.plugin.deactivate(proc_.stop_processing());

    // The silence before the freeze was not idleness: the field moved. The same note on a field that
    // was frozen from the start (still the initial field) sounds different.
    let mut from_start = Timeline::new();
    from_start.note_id(48_000, 2_000, 0, 60, 1, 1.0);
    let (unevolved, _) = reference(&still(), &mut from_start, 52_000);
    assert!(unevolved.l[48_000..51_000].iter().any(|v| *v != 0.0));
    assert!(out.l[48_000..51_000] != unevolved.l[48_000..51_000], "half a second of silent evolution changed what the note plays");

    // An instance that starts at rest (frozen) sleeps from its first call.
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &still());
    let mut proc_ = start(&mut inst, 256);
    let mut none = Timeline::new();
    let (quiet, back) = run(&mut proc_, &mut none, 4_096, &[256]);
    assert!(silent(&quiet) && back.statuses.iter().all(|s| s.1 == ProcessStatus::Sleep));
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn a_zero_frame_flush_applies_parameters_only_and_is_visible_at_once() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &still());
    let mut proc_ = start(&mut inst, 256);
    // At rest: the plugin told the host it may stop calling.
    let mut none = Timeline::new();
    let (_, back) = run(&mut proc_, &mut none, 256, &[256]);
    assert_eq!(back.statuses[0].1, ProcessStatus::Sleep);
    let processes = inst.counters.processes.load(Ordering::Relaxed);
    let flush = |proc_: &mut StartedPluginAudioProcessor<TestHost>, ev: &EventBuffer| {
        let mut handle = proc_.plugin_handle();
        let params = handle.get_extension::<PluginParams>().unwrap();
        let mut out = EventBuffer::new();
        params.flush_active(&mut handle, &InputEvents::from_buffer(ev), &mut OutputEvents::from_buffer(&mut out));
        assert_eq!(out.len(), 0, "nothing to report back");
    };
    {
        let mut ev = EventBuffer::new();
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), 300.0));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), 240.0)); // the later one wins
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Mode.id()), Pckn::match_all(), 1.6)); // stepped: 2
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Width.id()), Pckn::match_all(), f64::NAN)); // ignored
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Attack.id()), Pckn::match_all(), 1.0e9)); // clamped

        // A note in a flush is not played: a flush carries parameters, and no time passes in it.
        ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
        flush(&mut proc_, &ev);
    }
    // Visible to the host and to a state save before any audio is rendered.
    let v = values_of(&mut inst);
    assert_eq!((v.get(P::Evolution), v.get(P::Mode), v.get(P::Width), v.get(P::Attack)), (240.0, 2.0, 0.3, 10_000.0));
    assert_eq!(MorState::from_bytes(&save_state(&mut inst)).unwrap().params, v);
    assert_eq!(
        inst.counters.processes.load(Ordering::Relaxed),
        processes + 1,
        "the flushed Evolution Rate started a glide: the plugin asks to be processed"
    );
    // A flush that sets the field in motion (Freeze off) asks for processing too: no time passes in a flush.
    {
        let mut ev = EventBuffer::new();
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Freeze.id()), Pckn::match_all(), 0.0));
        flush(&mut proc_, &ev);
    }
    assert_eq!(inst.counters.processes.load(Ordering::Relaxed), processes + 2, "the field evolves again: request_process");
    // The next rendered frames are the engine's with those values arriving at frame 256, and no note 60.
    let mut t = Timeline::new();
    t.at(0, native_on(0, 64, 2, 1.0));
    let (got, back) = run(&mut proc_, &mut t, 2_048, &[256]);
    let mut canonical = Timeline::new();
    canonical.param(256, P::Evolution, 240.0).param(256, P::Mode, 2.0).param(256, P::Attack, 10_000.0).param(256, P::Freeze, 0.0);
    canonical.at(256, native_on(0, 64, 2, 1.0));
    let (want, _) = reference(&still(), &mut canonical, 256 + 2_048);
    assert!(got.peak() > 0.0);
    assert!(got.l[..] == want.l[256..] && got.r[..] == want.r[256..], "the flushed values arrive at the next rendered frame");
    assert!(back.note_ends.is_empty());
    assert!(back.statuses.iter().all(|s| s.1 == ProcessStatus::Continue));
    inst.plugin.deactivate(proc_.stop_processing());

    // Inactive: the main-thread flush writes the patch the next activation starts from.
    let mut inst = instantiate(&entry);
    {
        let mut handle = inst.plugin.inactive_plugin_handle().expect("plugin is inactive");
        let params = handle.get_extension::<PluginParams>().unwrap();
        let mut ev = EventBuffer::new();
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), 90.5));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Attack.id()), Pckn::match_all(), 99_999.0));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Feed.id()), Pckn::match_all(), f64::NAN));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Seed.id()), Pckn::match_all(), 77.4));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::Mode.id()), Pckn::match_all(), 1.0));
        ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
        let mut out = EventBuffer::new();
        params.flush(&mut handle, &InputEvents::from_buffer(&ev), &mut OutputEvents::from_buffer(&mut out));
        assert_eq!(out.len(), 0, "nothing to report back");
    }
    let v = values_of(&mut inst);
    assert_eq!(
        (v.get(P::Evolution), v.get(P::Attack), v.get(P::Feed), v.get(P::Seed), v.get(P::Mode)),
        (90.5, 10_000.0, P::Feed.desc().default, 77.0, 1.0)
    );
    let mut proc_ = start(&mut inst, 256);
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    let (got, _) = run(&mut proc_, &mut t, 1_024, &[256]);
    let (want, _) = reference(&v, &mut t, 1_024);
    assert!(got.bit_equal(&want) && got.peak() > 0.0, "the activation starts from the flushed patch: its seed's field, its engine");
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn unsupported_configurations_are_refused_cleanly() {
    let entry = load_entry();
    // Outside 32 kHz … 192 kHz, fractional, or not a number: the field clock counts whole samples against a whole rate.
    for rate in [0.0, 8_000.0, 31_999.0, 192_001.0, 384_000.0, 44_100.5, 47_999.999, -48_000.0, f64::NAN, f64::INFINITY] {
        let mut inst = instantiate(&entry);
        set_patch(&mut inst, &quick());
        let c = inst.counters.clone();
        assert!(inst.plugin.activate(move |_, _| HostAudio(c), config(rate, 256)).is_err(), "activation at {rate} Hz must fail");
        // The instance is still usable: parameters and state work, and a supported activation succeeds.
        assert_eq!(values_of(&mut inst), quick());
        assert_eq!(save_state(&mut inst), MorState::new(quick()).to_bytes());
        let mut proc_ = start(&mut inst, 256);
        let mut t = Timeline::new();
        t.note_id(0, 200, 0, 60, 1, 1.0);
        let (out, back) = run(&mut proc_, &mut t, 2_048, &[256]);
        let (want, want_ends) = reference(&quick(), &mut t, 2_048);
        assert!(out.peak() > 0.0 && out.bit_equal(&want), "{rate}: after the refusal the instance plays like a fresh one");
        assert_eq!(back.note_ends, want_ends);
        inst.plugin.deactivate(proc_.stop_processing());
    }
    // Every documented rate (and a whole rate between them) activates, repeatedly, on one instance.
    let mut inst = instantiate(&entry);
    for round in 0..2 {
        for rate in [32_000.0, 44_100.0, 48_000.0, 50_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0] {
            let c = inst.counters.clone();
            let stopped = inst.plugin.activate(move |_, _| HostAudio(c), config(rate, 8192)).unwrap_or_else(|e| panic!("{rate}: {e}"));
            let mut proc_ = stopped.start_processing().expect("start_processing");
            let mut t = Timeline::new();
            t.note_id(0, 200, 0, 69, 1, 1.0);
            let (out, _) = run(&mut proc_, &mut t, 4_096, &[512]);
            let (want, _) = reference_at(&ParamValues::default(), rate, &mut t, 4_096);
            assert!(out.bit_equal(&want), "round {round}, {rate} Hz");
            inst.plugin.deactivate(proc_.stop_processing());
        }
    }
}

/// One call of `frames` frames with the given wire events on a sounding
/// instance; returns the output and what came back.
fn one_call(proc_: &mut StartedPluginAudioProcessor<TestHost>, ev: &EventBuffer, frames: usize) -> (Stereo, Returned) {
    let mut out = Stereo { l: vec![1.0; frames], r: vec![1.0; frames] };
    let mut back = Returned::default();
    call(proc_, ev, &mut out, 0, &mut back);
    (out, back)
}

#[test]
fn a_call_the_engine_rejects_is_silence_publishes_nothing_keeps_the_field_clock_and_the_next_call_plays() {
    let entry = load_entry();
    let rate = |v: f64, at: u32| ParamValueEvent::new(at, ClapId::new(P::Evolution.id()), Pckn::match_all(), v);
    let width = |v: f64, at: u32| ParamValueEvent::new(at, ClapId::new(P::Width.id()), Pckn::match_all(), v);
    // Three ways to be rejected.
    let out_of_order = || {
        let mut ev = EventBuffer::new();
        ev.push(&rate(300.0, 10));
        ev.push(&width(1.0, 5));
        ev
    };
    let outside = || {
        let mut ev = EventBuffer::new();
        ev.push(&rate(300.0, 0));
        ev.push(&width(1.0, 513)); // the block has frames 0 … 511; 512 would be the next call's first frame
        ev
    };
    let too_many = || {
        let mut ev = EventBuffer::with_capacity(MAX_EVENTS + 1);
        for i in 0..=MAX_EVENTS {
            ev.push(&rate(300.0, (i / 9) as u32));
        }
        ev.push(&width(1.0, 500));
        ev
    };
    // The budget is on what the host hands over, not on what the plugin can use: a list of more than
    // 4096 events is not traversed, even if nearly all of it is of types the plugin ignores.
    let too_long = || {
        let mut ev = EventBuffer::with_capacity(MAX_EVENTS + 1);
        ev.push(&rate(300.0, 0));
        for _ in 0..MAX_EVENTS - 1 {
            ev.push(&ParamModEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), 0.1));
        }
        ev.push(&width(1.0, 0));
        ev
    };
    // What the engine does with the same history: a note, a refused call of 512 frames (the field
    // clock runs through it; with `frames` 0 it does not), a silent call, a new note.
    let history = |rejected_frames: usize| -> Stereo {
        let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: 512 }, &ParamValues::default()).unwrap();
        let mut t = Timeline::new();
        t.at(0, native_on(0, 60, 1, 1.0));
        t.param(0, P::OutputDb, 0.0);
        let _ = render_into(&mut engine, &mut t, 512, &[512]);
        let mut refused = CoreEvents::new();
        refused.mark_overflowed();
        let (mut l, mut r) = (vec![1.0f32; rejected_frames], vec![1.0f32; rejected_frames]);
        let status = engine.process(&refused, &mut l, &mut r);
        assert!(status.rejected && status.silent && l.iter().chain(r.iter()).all(|v| *v == 0.0));
        engine.drain_note_ends(|_| true);
        let mut none = Timeline::new();
        let _ = render_into(&mut engine, &mut none, 512, &[512]);
        let mut t = Timeline::new();
        t.at(0, native_on(0, 64, 2, 1.0));
        render_into(&mut engine, &mut t, 512, &[512]).0
    };
    let (want, without_its_frames) = (history(512), history(0));
    assert!(!want.bit_equal(&without_its_frames), "the 512 frames of the rejected call are on the field's timeline");
    for (name, bad) in [
        ("offsets out of order", out_of_order()),
        ("an offset outside the block", outside()),
        ("4098 events", too_many()),
        ("4097 events, 4095 of them ignorable", too_long()),
    ] {
        let mut inst = instantiate(&entry);
        let mut proc_ = start(&mut inst, 512);
        // A sounding native note and an automated value the host can read back.
        let mut ev = EventBuffer::new();
        ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
        ev.push(&ParamValueEvent::new(0, ClapId::new(P::OutputDb.id()), Pckn::match_all(), 0.0));
        let (out, _) = one_call(&mut proc_, &ev, 512);
        assert!(out.peak() > 0.0);
        let before = values_of(&mut inst);
        assert_eq!(before.get(P::OutputDb), 0.0);
        // The rejected call.
        let (out, back) = one_call(&mut proc_, &bad, 512);
        assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0), "{name}: the rejected call is exact silence");
        assert_eq!(back.constant_calls, 1, "{name}: and is flagged as such");
        assert_eq!(values_of(&mut inst), before, "{name}: none of the rejected call's values is published");
        assert_eq!(MorState::from_bytes(&save_state(&mut inst)).unwrap().params, before, "{name}: nor saved");
        assert_eq!(back.note_ends, vec![(0, 0, 60, 1)], "{name}: the sounding note was dropped, and reported as ended");
        assert!(back.values.is_empty() && back.gestures.is_empty());
        assert_eq!(back.statuses[0].1, ProcessStatus::Continue, "{name}: the field still evolves");
        // The next call is normal: silence (the note is gone), and the engine still plays the values
        // from before the rejected call.
        let (out, back) = one_call(&mut proc_, &EventBuffer::new(), 512);
        assert!(silent(&out) && back.note_ends.is_empty(), "{name}: nothing is left of the rejected call");
        let mut ev = EventBuffer::new();
        ev.push(&NoteOnEvent::new(0, pckn(0, 64, 2), 1.0));
        let (out, _) = one_call(&mut proc_, &ev, 512);
        assert!(out.peak() > 0.0, "{name}: the next valid call plays");
        // That note is the engine's second note with Evolution Rate and Width untouched by the rejected
        // call, on a field that is 1536 frames old: the rejected call's events left no trace, its
        // frames did pass.
        assert!(out.bit_equal(&want), "{name}: the note after the rejection plays the patch from before it: {:?}", out.difference(&want));
        inst.plugin.deactivate(proc_.stop_processing());
    }
    // Exactly 4096 events is inside the budget: accepted, played, published.
    let mut inst = instantiate(&entry);
    let mut proc_ = start(&mut inst, 512);
    let mut ev = EventBuffer::with_capacity(MAX_EVENTS);
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), 1.0));
    for i in 1..MAX_EVENTS {
        ev.push(&rate(60.0 + (i % 7) as f64 * 25.0, (i / 9) as u32));
    }
    let (out, back) = one_call(&mut proc_, &ev, 512);
    assert!(out.peak() > 0.0 && back.note_ends.is_empty());
    assert_eq!(values_of(&mut inst).get(P::Evolution), 60.0 + ((MAX_EVENTS - 1) % 7) as f64 * 25.0);
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn malformed_and_unknown_events_are_dropped_without_touching_the_rest() {
    let entry = load_entry();
    let mut inst = instantiate(&entry);
    let mut proc_ = start(&mut inst, 512);
    // Malformed: wildcard note-ons, key and channel out of range, non-finite values, an unknown parameter.
    let mut ev = EventBuffer::new();
    ev.push(&NoteOnEvent::new(0, pckn(-1, 60, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, -1, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, Pckn::from_raw(-1, 0, 60, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(16, 60, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, 128, 1), 1.0));
    ev.push(&NoteOnEvent::new(0, pckn(0, 60, 1), f64::NAN));
    ev.push(&NoteOffEvent::new(0, pckn(99, 60, 1), 0.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), f64::NAN));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), f64::INFINITY));
    ev.push(&ParamValueEvent::new(0, ClapId::new(4242), Pckn::match_all(), 1.0));
    // A note for a port this plugin does not have.
    ev.push(&NoteOnEvent::new(0, Pckn::from_raw(3, 0, 60, 1), 1.0));
    let (out, back) = one_call(&mut proc_, &ev, 512);
    assert!(silent(&out), "no malformed event started a note");
    assert!(back.note_ends.is_empty());
    assert_eq!(values_of(&mut inst), ParamValues::default(), "no malformed value changed the patch");
    // Finite out-of-range automation clamps; stepped values round.
    let mut ev = EventBuffer::new();
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), 9_999.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::OutputDb.id()), Pckn::match_all(), -500.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Seed.id()), Pckn::match_all(), 1234.5));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::InjectRadius.id()), Pckn::match_all(), 0.0));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::ScanPath.id()), Pckn::match_all(), 1.4));
    ev.push(&ParamValueEvent::new(0, ClapId::new(P::Freeze.id()), Pckn::match_all(), 0.7));
    one_call(&mut proc_, &ev, 512);
    let v = values_of(&mut inst);
    assert_eq!((v.get(P::Evolution), v.get(P::OutputDb), v.get(P::Seed)), (480.0, -60.0, 1235.0));
    assert_eq!((v.get(P::InjectRadius), v.get(P::ScanPath), v.get(P::Freeze)), (2.0, 1.0, 1.0));
    inst.plugin.deactivate(proc_.stop_processing());

    // Well-formed events of types this plugin does not implement (parameter modulation, MIDI 2,
    // gesture markers) and events it cannot use, mixed into a performance: the audio and the note
    // ends are exactly those of the performance alone.
    let mut plain = Timeline::new();
    plain.note_id(0, 3_000, 0, 57, 1, 1.0).note_id(300, 2_000, 0, 64, 2, 0.5).param(1_000, P::Evolution, 400.0);
    let frames = 6_000;
    let (expected, expected_ends) = reference(&quick(), &mut plain, frames);
    let mut inst = instantiate(&entry);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let events = plain.events().to_vec();
    let mut out = Stereo::silence(frames);
    let mut back = Returned::default();
    let mut next = 0;
    for pos in (0..frames).step_by(500) {
        let mut ev = EventBuffer::new();
        let noise = |ev: &mut EventBuffer, at: u32| {
            ev.push(&ParamModEvent::new(at, ClapId::new(P::Evolution.id()), Pckn::match_all(), 0.5));
            ev.push(&Midi2Event::new(at, 0, [0x4090_3C00, 0xFFFF_0000, 0, 0]));
            ev.push(&ParamGestureBeginEvent::new(at, ClapId::new(P::Evolution.id())));
            ev.push(&MidiEvent::new(at, 0, [0xB0, 7, 0]));
            ev.push(&NoteOnEvent::new(at, Pckn::from_raw(1, 0, 60, 50), 1.0));
            ev.push(&ParamValueEvent::new(at, ClapId::new(99), Pckn::match_all(), 0.0));
        };
        noise(&mut ev, 0);
        while next < events.len() && (events[next].0 as usize) < pos + 500 {
            let at = (events[next].0 as usize - pos) as u32;
            push_event(&mut ev, at, &events[next].1);
            noise(&mut ev, at);
            next += 1;
        }
        noise(&mut ev, 499);
        let mut block = Stereo::silence(500);
        call(&mut proc_, &ev, &mut block, pos, &mut back);
        out.l[pos..pos + 500].copy_from_slice(&block.l);
        out.r[pos..pos + 500].copy_from_slice(&block.r);
    }
    assert!(out.bit_equal(&expected), "{:?}", out.difference(&expected));
    assert_eq!(back.note_ends, expected_ends);
    assert!(back.values.is_empty() && back.gestures.is_empty());
    inst.plugin.deactivate(proc_.stop_processing());
}

#[test]
fn the_allocation_guard_observes_the_statically_linked_adapter() {
    // Positive control: activation allocates (engine, field, tables, event buffer) and the guard sees it.
    let (mut inst, _core) = instantiate_static();
    let c = inst.counters.clone();
    let (proc_, heap) = alloc_guard::guarded(|| inst.plugin.activate(move |_, _| HostAudio(c), config(FS, 256)).expect("activate"));
    assert!(heap.allocs > 3, "activation must be seen allocating: {heap:?}");
    let (_, heap) = alloc_guard::guarded(|| inst.plugin.deactivate(proc_));
    assert!(heap.frees > 3, "deactivation must be seen freeing: {heap:?}");
    // And it is the same plugin as the shared library: same audio.
    let mut t = performance();
    let (mut inst, _core) = instantiate_static();
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let (out, _) = run(&mut proc_, &mut t, 12_000, &[512]);
    inst.plugin.deactivate(proc_.stop_processing());
    let dynamic = load_entry();
    let mut inst = instantiate(&dynamic);
    set_patch(&mut inst, &quick());
    let mut proc_ = start(&mut inst, 512);
    let (out_dynamic, _) = run(&mut proc_, &mut t, 12_000, &[512]);
    inst.plugin.deactivate(proc_.stop_processing());
    assert!(out.bit_equal(&out_dynamic) && out.peak() > 0.01);
}

#[test]
fn process_flush_and_reset_do_not_allocate_or_free_under_worst_case_load() {
    let (mut inst, core) = instantiate_static();
    // Worst case for the adapter and the engine behind it: Evolution Rate 480 (16 substeps on every
    // field tick), eight voices spread over the three engines with constant stealing, dense
    // automation of everything else (new seeds included), state loads taken on the audio thread,
    // telemetry on as with an open editor (drained, and for a while not), and the editor editing.
    let worst = ParamValues::default().with(P::Evolution, 480.0).with(P::Release, 50.0).with(P::Injection, 1.0).with(P::InjectRadius, 6.0);
    set_patch(&mut inst, &worst);
    let port = morphogenesis_clap::editor_port(&core);
    let telemetry = port.telemetry().expect("the adapter has telemetry");
    telemetry.set_enabled(true);
    // Announced blocks of 1024 frames; some calls are longer than that.
    let mut started = start(&mut inst, 1024);
    let mut rng = Rng(5);
    let mut out = Stereo::silence(8192);
    let mut out_ports = AudioPorts::with_capacity(2, 1);
    let mut out_buf = EventBuffer::with_capacity(16_384);
    let mut frame = FieldFrame::new();
    let mut total = alloc_guard::HeapUse::NONE;
    let mut heard = 0.0f32;
    // What the meter and the frames showed: ticks at the full 16 substeps, all eight voices on all three engines at once.
    let (mut full_ticks, mut full_house, mut frames_seen, mut last_tick) = (0u32, 0u32, 0u32, 0u32);
    let automated: Vec<P> = P::ALL.into_iter().filter(|id| !matches!(id, P::Evolution | P::Freeze | P::Mode)).collect();
    for round in 0..96 {
        let frames = [1usize, 7, 64, 127, 256, 511, 1024, 8192][round % 8];
        let mut ev = EventBuffer::with_capacity(4_200);
        // Rounds 9, 19, …: the full 4096 events; round 35: one more than admitted (a rejected call);
        // round 45: offsets out of order (rejected too).
        let count = if round == 35 {
            4_097
        } else if round % 10 == 9 {
            4_096
        } else {
            60 + round
        };
        let mut offsets: Vec<u32> = (0..count).map(|_| rng.below(frames as u64) as u32).collect();
        offsets.sort();
        if round == 45 {
            offsets.reverse();
        }
        let mut note = 0;
        for (i, at) in offsets.into_iter().enumerate() {
            match rng.below(8) {
                // The engine of the next note-on: consecutive notes take the three engines in turn.
                0 => {
                    note += 1;
                    ev.push(&ParamValueEvent::new(at, ClapId::new(P::Mode.id()), Pckn::match_all(), (note % 3) as f64));
                }
                // Some with note IDs, some without (their ends take the other path of the report).
                1 | 2 => ev.push(&NoteOnEvent::new(
                    at,
                    pckn(rng.below(16) as i16, 30 + rng.below(70) as i16, if i % 4 == 0 { -1 } else { (round * 10_000 + i) as i32 }),
                    rng.unit(),
                )),
                3 => ev.push(&NoteOffEvent::new(at, pckn(-1, 30 + rng.below(70) as i16, -1), 0.0)),
                4 => ev.push(&MidiEvent::new(at, 0, [0xB0 | rng.below(16) as u8, 64, rng.below(128) as u8])),
                5 => ev.push(&MidiEvent::new(at, 0, [0x90 | rng.below(16) as u8, 30 + rng.below(70) as u8, rng.below(128) as u8])),
                6 => ev.push(&MidiEvent::new(at, 0, [0xE0 | rng.below(16) as u8, rng.below(128) as u8, rng.below(128) as u8])),
                _ => {
                    // Everything but the rate, the freeze and the engine, so the load stays the worst one.
                    let d = automated[rng.below(automated.len() as u64) as usize].desc();
                    ev.push(&ParamValueEvent::new(at, ClapId::new(d.id.id()), Pckn::match_all(), d.to_plain(rng.unit())));
                }
            }
        }
        // The editor edits and presses its panic button now and then (queued outside the guarded call).
        if round % 6 == 3 {
            assert!(port.begin(P::Width));
            port.set(P::Width, rng.unit());
            port.end(P::Width);
        }
        if round == 50 {
            port.panic();
        }
        // The host loads a state on its main thread (which allocates, there); the audio thread takes it in the guarded call.
        if round % 16 == 13 {
            assert!(load_state(&mut inst, &MorState::new(worst.with(P::Seed, round as f64).with(P::Mode, (round % 3) as f64)).to_bytes()));
        }
        out_buf.clear();
        let mut out_audio = out_ports.with_output_buffers([AudioPortBuffer {
            latency: 0,
            channels: AudioPortBufferType::f32_output_only([&mut out.l[..frames], &mut out.r[..frames]]),
        }]);
        let in_events = InputEvents::from_buffer(&ev);
        let mut out_events = OutputEvents::from_buffer(&mut out_buf);
        let (status, heap) =
            alloc_guard::guarded(|| started.process(&InputAudioBuffers::empty(), &mut out_audio, &in_events, &mut out_events, None, None));
        assert_eq!(status.expect("process"), ProcessStatus::Continue, "round {round}: the field evolves");
        assert_eq!(
            heap,
            alloc_guard::HeapUse::NONE,
            "round {round} ({frames} frames, {count} events): heap activity inside clap_plugin.process"
        );
        total = alloc_guard::HeapUse { allocs: total.allocs + heap.allocs, frees: total.frees + heap.frees };
        heard = heard.max(out.l[..frames].iter().fold(0.0f32, |a, v| a.max(v.abs())));
        assert!(out.l[..frames].iter().chain(out.r[..frames].iter()).all(|v| v.is_finite() && v.abs() <= 0.99));
        // A zero-frame flush on the audio thread, with automation, under the guard.
        if round % 5 == 2 {
            let mut handle = started.plugin_handle();
            let params = handle.get_extension::<PluginParams>().unwrap();
            let mut flush_in = EventBuffer::with_capacity(64);
            for k in 0..40 {
                let d = automated[k % automated.len()].desc();
                flush_in.push(&ParamValueEvent::new(0, ClapId::new(d.id.id()), Pckn::match_all(), d.to_plain(rng.unit())));
            }
            flush_in.push(&ParamValueEvent::new(0, ClapId::new(P::Evolution.id()), Pckn::match_all(), 480.0));
            out_buf.clear();
            let flush_events = InputEvents::from_buffer(&flush_in);
            let mut flush_out = OutputEvents::from_buffer(&mut out_buf);
            let (_, heap) = alloc_guard::guarded(|| params.flush_active(&mut handle, &flush_events, &mut flush_out));
            assert_eq!(heap, alloc_guard::HeapUse::NONE, "round {round}: heap activity inside clap_plugin_params.flush");
            total = alloc_guard::HeapUse { allocs: total.allocs + heap.allocs, frees: total.frees + heap.frees };
        }
        // A host reset in the middle of the storm, under the guard: the field is written anew there.
        if round == 60 {
            let (_, heap) = alloc_guard::guarded(|| started.reset());
            assert_eq!(heap, alloc_guard::HeapUse::NONE, "clap_plugin.reset touched the heap");
        }
        // The editor's side of the rings is drained off the audio thread, as an open editor does;
        // for some rounds it is not (a stalled editor: the rings fill and records are dropped).
        let (meter, _) = port.meter().expect("a meter path").expect("a complete reading");
        if meter.ticks != last_tick {
            last_tick = meter.ticks;
            full_ticks += (meter.steps_last_tick == MAX_STEPS) as u32;
        }
        full_house += (meter.voices == 8 && meter.scan_voices > 0 && meter.spectrum_voices > 0 && meter.colony_voices > 0) as u32;
        assert_eq!((meter.solver_faults, meter.readout_faults, meter.voice_faults, meter.output_faults), (0, 0, 0, 0), "round {round}");
        if !(24..72).contains(&round) {
            while telemetry.take_frame(&mut frame) {
                frames_seen += 1;
            }
            telemetry.drain_scope(|_, _| {});
        }
    }
    assert_eq!(core.rejected_calls(), 2, "the two malformed rounds were rejected, under the guard like the rest");
    assert!(heard > 0.01, "the load really played: peak {heard}");
    assert!(full_ticks >= 20, "ticks ran the full 16 substeps under the guard: {full_ticks} seen at the end of a call");
    assert!(full_house >= 10, "eight voices on all three engines at once: seen after {full_house} calls");
    assert!(frames_seen >= 10, "field frames were published under the guard: {frames_seen}");
    assert!(telemetry.dropped().0 > 0 && telemetry.dropped().1 > 0, "and dropped while the editor stalled: {:?}", telemetry.dropped());
    assert!(core.restores() >= 5, "state loads were taken under the guard");
    let (_, heap) = alloc_guard::guarded(|| started.reset());
    assert_eq!(heap, alloc_guard::HeapUse::NONE, "clap_plugin.reset touched the heap");
    assert_eq!(total, alloc_guard::HeapUse::NONE);
    inst.plugin.deactivate(started.stop_processing());
}

#[test]
fn instances_are_independent() {
    let entry = load_entry();
    let mut a = instantiate(&entry);
    let mut b = instantiate(&entry);
    let mut pa = start(&mut a, 256);
    let mut pb = start(&mut b, 256);
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    t.at(0, EventKind::Sustain { channel: 0, down: true });
    t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
    t.at(0, EventKind::Param { id: P::Evolution, plain: 400.0 });
    t.at(0, EventKind::Param { id: P::Seed, plain: 7.0 });
    let (out_a, _) = run(&mut pa, &mut t, 2_048, &[256]);
    let mut none = Timeline::new();
    let (out_b, back_b) = run(&mut pb, &mut none, 2_048, &[256]);
    assert!(out_a.peak() > 0.01);
    assert!(silent(&out_b), "the second instance heard nothing of the first");
    assert!(back_b.statuses.iter().all(|s| s.1 == ProcessStatus::Continue), "its own field evolves, in silence");
    assert_eq!(values_of(&mut b), ParamValues::default());
    assert_eq!((values_of(&mut a).get(P::Evolution), values_of(&mut a).get(P::Seed)), (400.0, 7.0));
    // b plays the plain default patch on its own field, which the first instance's note, seed and rate
    // never touched: the same as a fresh engine after the same silence.
    let mut note = Timeline::new();
    note.note_id(0, 500, 0, 60, 1, 1.0);
    let (got, _) = run(&mut pb, &mut note, 4_096, &[256]);
    let mut later = Timeline::new();
    later.note_id(2_048, 500, 0, 60, 1, 1.0);
    let (want, _) = reference(&ParamValues::default(), &mut later, 2_048 + 4_096);
    assert!(got.peak() > 0.01 && got.l[..] == want.l[2_048..] && got.r[..] == want.r[2_048..]);
    a.plugin.deactivate(pa.stop_processing());
    b.plugin.deactivate(pb.stop_processing());
}

#[test]
fn instances_tear_down_cleanly_in_every_state_and_the_library_loads_again() {
    for round in 0..3 {
        let entry = load_entry();
        // Never activated; a state loaded and never activated.
        drop(instantiate(&entry));
        let mut inst = instantiate(&entry);
        set_patch(&mut inst, &still());
        drop(inst);
        // Activated and never processed.
        let mut inst = instantiate(&entry);
        let c = inst.counters.clone();
        let stopped = inst.plugin.activate(move |_, _| HostAudio(c), config(FS, 256)).expect("activate");
        inst.plugin.deactivate(stopped);
        drop(inst);
        // Stopped in the middle of held notes, with a state load the audio thread never took.
        let mut inst = instantiate(&entry);
        let mut other = instantiate(&entry);
        let mut proc_ = start(&mut inst, 256);
        let mut t = Timeline::new();
        t.at(0, native_on(0, 60, 1, 1.0));
        t.at(5, native_on(3, 67, 2, 1.0));
        t.at(9, EventKind::Sustain { channel: 3, down: true });
        let (out, back) = run(&mut proc_, &mut t, 2_048, &[256]);
        assert!(out.peak() > 0.0 && back.note_ends.is_empty(), "round {round}");
        let pending = quick().with(P::Mode, 1.0).with(P::Seed, 5.0 + round as f64);
        assert!(load_state(&mut inst, &MorState::new(pending).to_bytes()));
        inst.plugin.deactivate(proc_.stop_processing());
        assert_eq!(values_of(&mut inst), pending, "round {round}: the load nobody processed is the patch");
        // Activated again it starts from that patch, with no note left over.
        let mut proc_ = start(&mut inst, 256);
        let mut none = Timeline::new();
        let (out, back) = run(&mut proc_, &mut none, 1_024, &[256]);
        assert!(silent(&out) && back.note_ends.is_empty(), "round {round}: a new activation has no notes");
        let mut note = Timeline::new();
        note.note_id(0, 300, 0, 60, 1, 1.0);
        let (got, _) = run(&mut proc_, &mut note, 2_048, &[256]);
        let mut later = Timeline::new();
        later.note_id(1_024, 300, 0, 60, 1, 1.0);
        let (want, _) = reference(&pending, &mut later, 1_024 + 2_048);
        assert!(got.l[..] == want.l[1_024..] && got.r[..] == want.r[1_024..], "round {round}");
        inst.plugin.deactivate(proc_.stop_processing());
        // Destroyed in the other order than created; then the library is let go.
        drop(inst);
        assert_eq!(values_of(&mut other), ParamValues::default());
        drop(other);
        drop(entry);
    }
}
