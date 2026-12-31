//! ABI smoke test of *packaged* plugin binaries: loads each artifact from
//! disk the way a host does, checks the exported entry points, the
//! instrument identity, the version, the port layout and the zero latency,
//! then plays a deterministic performance on all three engines (native
//! notes, sample-offset automation, a reseed, pedal, bend, freeze,
//! release), saves and reloads state (also while a note sounds), and
//! compares everything with the core engine fed the same canonical events,
//! bit for bit and block by block: audio, silence flags, sleep, tail.
//!
//! It fails on a wrong version, a wrong shape (an effect, an audio input, a
//! missing note input), a latency other than zero, a state that is not the
//! core document, a tail or silence statement that differs from the
//! engine's, and audio that is silent or differs from the engine in a
//! single bit.
//!
//! Exit codes of `cargo xtask abi-smoke`: 0 passed; 2 bad arguments;
//! 3 the package is not exactly the payload (missing, extra or changed
//! file, wrong folder name, e.g. named for another version than
//! `--expect-version`); 4 the CLAP binary failed; 5 the VST3 binary failed.
//!
//! Adapted from Attractor's `xtask/src/abi.rs` (ADR 0001, provenance).
#![allow(clippy::unnecessary_cast)] // binding integer types differ per platform
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

use crate::host::{text, vst3_binary, Block, ClapHost, Ev, Instrument, Vst3Host};
use crate::package::{self, CLAP_NAME, VST3_NAME};
use crate::{Args, Res};
use clack_extensions::audio_ports::{AudioPortInfoBuffer, AudioPortType, PluginAudioPorts};
use clack_extensions::note_ports::{NoteDialects, NotePortInfoBuffer, PluginNotePorts};
use clack_extensions::params::{ParamInfoBuffer, PluginParams};
use mor_core::analysis::Stereo;
use mor_core::engine::{release_tail_frames, Engine, PrepareSpec, Tail};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
use mor_core::params::{Mode, ParamId as P, ParamValues, DESCRIPTORS, PARAM_COUNT};
use mor_core::state::PluginState;
use morphogenesis_vst3::MIDI_PARAM_COUNT;
use std::path::{Path, PathBuf};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;

const FS: f64 = 48_000.0;
const BLOCK: usize = 480;

/// A performance: events at absolute frames, and state loads at call
/// boundaries (multiples of [`BLOCK`]).
struct Script {
    events: Vec<(u64, EventKind)>,
    loads: Vec<(u64, ParamValues)>,
    frames: usize,
}

/// The patch both formats start from, loaded through the plugin's own state
/// call: the default field at the largest Evolution Rate (16 substeps per
/// tick), full Stereo Width, a little Pitch Anchor and a short release.
fn start_patch() -> ParamValues {
    ParamValues::default().with(P::Evolution, 480.0).with(P::Width, 1.0).with(P::Anchor, 0.1).with(P::Release, 50.0).with(P::Attack, 5.0)
}

fn note_on(key: u8, id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel: 0, key, note_id: id, velocity }
}

fn note_off(key: u8, id: i32) -> EventKind {
    EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel: 0, key: key as i16, note_id: id } }
}

/// Points of each sweep.
const SWEEP: u64 = 64;

/// The first performance: one native note on each engine (Scan, then
/// Spectrum, then Colony: the engine is latched per note), sweeps of Scan
/// Center X and Field Blend at sample offsets, a new Seed while the notes
/// sound, the pedal holding a released key, a pitch bend, Freeze, and the
/// releases, followed by silence. No two event classes share a sample, so
/// CLAP and VST3 order them identically.
///
/// Every automated value survives both formats exactly (linear `0..=1`
/// parameters, whose normalized value is the plain value; whole numbers of
/// stepped ones; the ends of the bend and pedal ranges), which
/// [`check_exact`] verifies: both formats deliver exactly these events.
fn performance() -> Script {
    let mut e: Vec<(u64, EventKind)> = vec![
        (0, note_on(57, 1, 0.75)),
        (481, EventKind::Param { id: P::Mode, plain: Mode::Spectrum.index() as f64 }),
        (600, note_on(64, 2, 0.5)),
        (1_201, EventKind::Param { id: P::Mode, plain: Mode::Colony.index() as f64 }),
        (1_300, note_on(45, 3, 1.0)),
    ];
    for k in 0..=SWEEP {
        e.push((2_400 + k * 64, EventKind::Param { id: P::ScanX, plain: 0.25 + 0.5 * k as f64 / SWEEP as f64 }));
        e.push((2_417 + k * 64, EventKind::Param { id: P::FieldBlend, plain: k as f64 / SWEEP as f64 }));
    }
    e.extend([
        (7_001, EventKind::Param { id: P::Seed, plain: 2027.0 }),
        (8_001, EventKind::Sustain { channel: 0, down: true }),
        (9_003, note_off(57, 1)),
        (11_005, EventKind::PitchBend { channel: 0, value: 1.0 }),
        (13_007, EventKind::Sustain { channel: 0, down: false }),
        (14_001, EventKind::Param { id: P::Freeze, plain: 1.0 }),
        (15_009, note_off(64, 2)),
        (16_011, note_off(45, 3)),
    ]);
    e.sort_by_key(|x| x.0);
    // The smoothed controls reach their targets 0.74 s (18.4 time constants of 40 ms) after the
    // last sweep point; only then is the engine idle. One second covers it.
    Script { events: e, loads: Vec::new(), frames: 48_000 }
}

/// The patch as it stands after [`performance`].
fn patch_after() -> ParamValues {
    start_patch().with(P::Mode, 2.0).with(P::ScanX, 0.75).with(P::FieldBlend, 1.0).with(P::Seed, 2027.0).with(P::Freeze, 1.0)
}

/// The second patch, loaded while the plugin is deactivated: Colony on another regime and seed.
fn second_patch() -> ParamValues {
    ParamValues::default()
        .with(P::Mode, 2.0)
        .with(P::Feed, 0.030)
        .with(P::Kill, 0.057)
        .with(P::Seed, 7.0)
        .with(P::Evolution, 480.0)
        .with(P::ColonyDecay, 0.3)
        .with(P::Release, 50.0)
}

/// The third patch, loaded while a note of the second one sounds.
fn third_patch() -> ParamValues {
    ParamValues::default()
        .with(P::Mode, 1.0)
        .with(P::Seed, 99.0)
        .with(P::Evolution, 360.0)
        .with(P::SpectralTilt, 0.5)
        .with(P::Anchor, 0.0)
        .with(P::OutputDb, 0.0)
        .with(P::Release, 50.0)
}

/// A Colony note of the second patch; the third patch arrives through the
/// state call while it sounds (the field starts again from the new seed on
/// the next tick, the held note keeps its engine); then a Spectrum note of
/// the third patch.
fn second_performance() -> Script {
    Script {
        events: vec![(0, note_on(45, 7, 1.0)), (5_281, note_on(69, 8, 0.8)), (9_003, note_off(45, 7)), (9_601, note_off(69, 8))],
        loads: vec![(4_800, third_patch())],
        frames: 14_400,
    }
}

/// The events of one block of a script, with their offsets inside it.
fn block_events(script: &Script, pos: usize, len: usize) -> Vec<Ev> {
    script
        .events
        .iter()
        .filter(|(at, _)| (*at as usize) >= pos && (*at as usize) < pos + len)
        .map(|(at, k)| ((*at as usize - pos) as u32, *k))
        .collect()
}

/// Refuses to go on if an event of the smoke performances would reach the
/// engine through `instrument`'s format as anything but itself: the test
/// needs both formats to deliver the very same events.
fn check_exact(instrument: &dyn Instrument) -> Res<()> {
    for script in [performance(), second_performance()] {
        for pos in (0..script.frames).step_by(BLOCK) {
            let events = block_events(&script, pos, BLOCK);
            if instrument.canonical(&events) != events {
                return Err(format!(
                    "{}: the events of the block at frame {pos} do not survive the format exactly; the smoke test needs values that do",
                    instrument.label()
                )
                .into());
            }
        }
    }
    Ok(())
}

/// What a script produced, block by block.
struct Played {
    audio: Stereo,
    blocks: Vec<Block>,
    /// The tail reported after each block (`None`: infinite).
    tails: Vec<Option<u64>>,
}

fn play(instrument: &mut dyn Instrument, script: &Script) -> Res<Played> {
    let mut out = Played { audio: Stereo::silence(script.frames), blocks: Vec::new(), tails: Vec::new() };
    for pos in (0..script.frames).step_by(BLOCK) {
        let len = BLOCK.min(script.frames - pos);
        for (_, values) in script.loads.iter().filter(|(at, _)| *at as usize == pos) {
            instrument.load(values)?;
        }
        let events = block_events(script, pos, len);
        out.blocks.push(instrument.process(&events, &mut out.audio.l[pos..pos + len], &mut out.audio.r[pos..pos + len])?);
        out.tails.push(instrument.tail()?);
    }
    Ok(out)
}

/// The same script through a fresh core engine prepared with `start`.
fn reference(start: &ParamValues, script: &Script) -> Res<(Played, ParamValues)> {
    let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: BLOCK }, start)?;
    let mut out = Played { audio: Stereo::silence(script.frames), blocks: Vec::new(), tails: Vec::new() };
    let mut buffer = EventBuffer::new();
    for pos in (0..script.frames).step_by(BLOCK) {
        let len = BLOCK.min(script.frames - pos);
        for (_, values) in script.loads.iter().filter(|(at, _)| *at as usize == pos) {
            engine.restore(values);
        }
        buffer.clear();
        for (at, kind) in block_events(script, pos, len) {
            buffer.push(at, kind);
        }
        let status = engine.process(&buffer, &mut out.audio.l[pos..pos + len], &mut out.audio.r[pos..pos + len]);
        engine.drain_note_ends(|_| true);
        if status.rejected {
            return Err("the reference engine rejected a call".into());
        }
        out.blocks.push(Block { silent: Some(status.silent), idle: Some(status.idle) });
        out.tails.push(match engine.tail() {
            Tail::Infinite => None,
            Tail::Frames(n) => Some(n),
        });
    }
    let meter = engine.take_meter();
    if crate::scenario::fault_count(&meter) != 0 {
        return Err("the reference engine reported a fault".into());
    }
    Ok((out, *engine.values()))
}

/// Compares a plugin's rendition of a script with the engine's: every
/// sample of both channels must have the same bits, and what the plugin
/// says about silence, sleep and tail must be what the engine says, block
/// by block. Silence throughout is a failure: a placeholder that outputs
/// nothing must not pass.
fn compare(what: &str, got: &Played, want: &Played, engines: &str) -> Res<()> {
    if want.audio.peak() < 0.01 {
        return Err(format!("{what}: the reference performance is silent (peak {})", want.audio.peak()).into());
    }
    if got.audio.peak() < 0.5 * want.audio.peak() {
        return Err(format!(
            "{what}: the plugin's output is silent or far too quiet (peak {} against {})",
            got.audio.peak(),
            want.audio.peak()
        )
        .into());
    }
    if !got.audio.bit_equal(&want.audio) {
        let (peak, rms) = got.audio.difference(&want.audio);
        let first = (0..got.audio.len())
            .find(|i| got.audio.l[*i].to_bits() != want.audio.l[*i].to_bits() || got.audio.r[*i].to_bits() != want.audio.r[*i].to_bits());
        return Err(format!(
            "{what}: audio differs from the engine: first at frame {}, peak difference {peak:e}, RMS {rms:e}",
            first.unwrap_or(0)
        )
        .into());
    }
    let (mut silent_blocks, mut idle_blocks, mut infinite) = (0, 0, 0);
    for (i, ((g, w), (gt, wt))) in got.blocks.iter().zip(want.blocks.iter()).zip(got.tails.iter().zip(want.tails.iter())).enumerate() {
        if g.silent.is_some() && g.silent != w.silent {
            return Err(format!("{what}: block {i}: the plugin's silence flag is {:?}, the engine's {:?}", g.silent, w.silent).into());
        }
        if g.idle.is_some() && g.idle != w.idle {
            return Err(
                format!("{what}: block {i}: the plugin's sleep status is {:?}, the engine's idle status {:?}", g.idle, w.idle).into()
            );
        }
        if gt != wt {
            return Err(format!("{what}: block {i}: the plugin reports the tail {gt:?}, the engine {wt:?} (None is infinite)").into());
        }
        silent_blocks += usize::from(w.silent == Some(true));
        idle_blocks += usize::from(w.idle == Some(true));
        infinite += usize::from(wt.is_none());
    }
    println!(
        "  ok  {what}: {} frames ({engines}), peak {:.4}, bit-identical to the engine; silence, sleep and tail agree on all {} blocks ({silent_blocks} silent, {idle_blocks} idle, {infinite} with a held note)",
        got.audio.len(),
        got.audio.peak(),
        got.blocks.len(),
    );
    Ok(())
}

/// The first performance must have exercised what the test claims: a held
/// note (an infinite tail), then the finite tail, exact silence at the end
/// and, the field being frozen, an idle engine.
fn check_first(want: &Played) -> Res<()> {
    let finite = Some(release_tail_frames(FS));
    let tail_frames = 4_800;
    let end = &want.audio;
    let quiet = end.l[end.len() - tail_frames..].iter().chain(end.r[end.len() - tail_frames..].iter()).all(|x| *x == 0.0);
    if !want.tails.contains(&None) || want.tails.last() != Some(&finite) {
        return Err("the reference performance did not go from a held note to the finite tail".into());
    }
    let last = want.blocks.last().map(|b| (b.silent, b.idle));
    if !quiet || last != Some((Some(true), Some(true))) {
        let idle_from = want.blocks.iter().position(|b| b.idle == Some(true));
        let silent_from = want.blocks.iter().rposition(|b| b.silent != Some(true)).map(|i| i + 1);
        return Err(format!(
            "the reference performance does not end silent and idle (last {tail_frames} frames zero: {quiet}; last block (silent, idle): {last:?}; silent from block {silent_from:?}, first idle block {idle_from:?} of {})",
            want.blocks.len()
        )
        .into());
    }
    Ok(())
}

fn expect_state(what: &str, bytes: &[u8], values: &ParamValues) -> Res<()> {
    let state = PluginState::from_bytes(bytes).map_err(|e| format!("{what}: the saved state is not a valid Morphogenesis state: {e}"))?;
    for d in DESCRIPTORS.iter() {
        let (got, want) = (state.params.get(d.id), values.get(d.id));
        if got.to_bits() != want.to_bits() {
            return Err(format!("{what}: saved `{}` is {got}, expected {want}", d.key).into());
        }
    }
    if state.to_bytes() != bytes {
        return Err(format!("{what}: the saved state is not the canonical document").into());
    }
    println!("  ok  {what}: the saved state is the canonical core document with the expected patch");
    Ok(())
}

/// A state document cut off in the middle.
const TRUNCATED: &[u8] = b"{\"kind\":\"morphogenesis-state\",\"version\":1,\"params\":{\"mode\":1";

/// Everything after the identity checks, the same for both formats. The
/// instrument is loaded and not active; `activate` and `deactivate` are the
/// format's own.
fn perform<I: Instrument>(instrument: &mut I, activate: impl Fn(&mut I) -> Res<()>, deactivate: impl Fn(&mut I)) -> Res<()> {
    check_exact(instrument)?;
    // State loaded before activation: the engine is prepared from it.
    instrument.load(&start_patch())?;
    activate(instrument)?;
    let first = performance();
    let (want, after) = reference(&start_patch(), &first)?;
    check_first(&want)?;
    if after != patch_after() {
        return Err("the reference engine does not hold the expected patch after the performance".into());
    }
    let got = play(instrument, &first)?;
    compare(
        "native notes on Scan, Spectrum and Colony, sample-offset automation, reseed, pedal, bend, freeze, release, idle",
        &got,
        &want,
        "three engines",
    )?;
    println!(
        "  ok  tail: infinite while a key or the pedal holds a note, then {} frames; the last {} frames are exact silence",
        release_tail_frames(FS),
        4_800
    );
    expect_state("after the performance", &instrument.save()?, &patch_after())?;
    // A corrupted state is refused and changes nothing.
    if instrument.load_bytes(TRUNCATED)? {
        return Err("a truncated state document was accepted".into());
    }
    expect_state("after a rejected load", &instrument.save()?, &patch_after())?;
    deactivate(instrument);
    // Round trip: another state while inactive, then a third one while a note sounds.
    instrument.load(&second_patch())?;
    expect_state("after loading another state while inactive", &instrument.save()?, &second_patch())?;
    activate(instrument)?;
    let second = second_performance();
    let (want, after) = reference(&second_patch(), &second)?;
    if after != third_patch() {
        return Err("the reference engine does not hold the third patch after the second performance".into());
    }
    let got = play(instrument, &second)?;
    compare("a Colony note, a state load while it sounds, a Spectrum note of the loaded patch", &got, &want, "two engines")?;
    expect_state("after the state load while a note sounded", &instrument.save()?, &third_patch())?;
    deactivate(instrument);
    Ok(())
}

// ---- CLAP -------------------------------------------------------------------

fn smoke_clap(path: &Path, version: &str) -> Res<()> {
    println!("CLAP  {}", path.display());
    let mut host = ClapHost::load(path)?;
    println!("  ok  clap_entry exported and initialised");
    {
        let factory = host.entry.get_plugin_factory().ok_or("no plugin factory")?;
        let descriptors: Vec<_> = factory.plugin_descriptors().collect();
        let ids: Vec<String> = descriptors.iter().filter_map(|d| d.id().map(|i| i.to_string_lossy().into_owned())).collect();
        if ids != [mor_core::CLAP_ID] {
            return Err(format!("unexpected plugin IDs {ids:?}").into());
        }
        let reported: Vec<String> = descriptors.iter().filter_map(|d| d.version().map(|v| v.to_string_lossy().into_owned())).collect();
        if reported != [version] {
            return Err(format!("the plugin reports version {reported:?}, expected {version}").into());
        }
        let names: Vec<String> = descriptors.iter().filter_map(|d| d.name().map(|v| v.to_string_lossy().into_owned())).collect();
        let vendors: Vec<String> = descriptors.iter().filter_map(|d| d.vendor().map(|v| v.to_string_lossy().into_owned())).collect();
        if names != [mor_core::PRODUCT_NAME] || vendors != [mor_core::VENDOR] {
            return Err(format!("unexpected name {names:?} or vendor {vendors:?}").into());
        }
        let features: Vec<String> = descriptors[0].features().map(|f| f.to_string_lossy().into_owned()).collect();
        if !features.iter().any(|f| f == "instrument") || features.iter().any(|f| f == "audio-effect") {
            return Err(format!("not an instrument: features {features:?}").into());
        }
        println!("  ok  one plugin, id {}, name {}, vendor {}, version {version}, features {features:?}", ids[0], names[0], vendors[0]);
    }
    let latency = host.latency()?;
    if latency != mor_core::LATENCY_FRAMES {
        return Err(format!("the plugin reports a latency of {latency} frames, expected {}", mor_core::LATENCY_FRAMES).into());
    }
    {
        let mut h = host.plugin.plugin_handle();
        let audio = h.get_extension::<PluginAudioPorts>().ok_or("no audio-ports extension")?;
        let mut buf = AudioPortInfoBuffer::new();
        let out = audio.get(&mut h, 0, false, &mut buf);
        if audio.count(&mut h, true) != 0
            || audio.count(&mut h, false) != 1
            || out.map(|o| (o.channel_count, o.port_type)) != Some((2, Some(AudioPortType::STEREO)))
        {
            return Err("wrong audio ports: expected no input and one stereo output".into());
        }
        let notes = h.get_extension::<PluginNotePorts>().ok_or("no note-ports extension: not playable")?;
        let mut buf = NotePortInfoBuffer::new();
        let port = notes.get(&mut h, 0, true, &mut buf).ok_or("no note input port")?;
        if notes.count(&mut h, true) != 1
            || notes.count(&mut h, false) != 0
            || !port.supported_dialects.contains(NoteDialects::CLAP | NoteDialects::MIDI)
        {
            return Err("wrong note ports: expected one input with the CLAP and MIDI dialects and no output".into());
        }
        let params = h.get_extension::<PluginParams>().ok_or("no params extension")?;
        if params.count(&mut h) as usize != PARAM_COUNT {
            return Err(format!("{} parameters, expected {PARAM_COUNT}", params.count(&mut h)).into());
        }
        for (i, d) in DESCRIPTORS.iter().enumerate() {
            let mut buf = ParamInfoBuffer::new();
            let info = params.get_info(&mut h, i as u32, &mut buf).ok_or("missing parameter info")?;
            if info.id.get() != d.id.id() || (info.min_value, info.max_value, info.default_value) != (d.min, d.max, d.default) {
                return Err(format!("parameter {i} does not match the schema (`{}`)", d.key).into());
            }
        }
    }
    println!(
        "  ok  no audio input, one note input (CLAP + MIDI), no note output, one stereo output, {PARAM_COUNT} schema parameters, latency {latency} frames"
    );
    perform(&mut host, |h| h.activate(FS, BLOCK), |h| h.deactivate())
}

// ---- VST3 -------------------------------------------------------------------

fn smoke_vst3(path: &Path, version: &str) -> Res<()> {
    println!("VST3  {}", vst3_binary(path)?.display());
    let mut host = Vst3Host::load(path)?;
    println!("  ok  module entry and exit exported, GetPluginFactory returns a factory, processor and controller created and initialized");
    // SAFETY: plain queries on valid interfaces with valid out-pointers to live locals.
    unsafe {
        let factory = &host.factory;
        if factory.countClasses() != 2 {
            return Err("expected two classes".into());
        }
        let mut factory_info: PFactoryInfo = std::mem::zeroed();
        if factory.getFactoryInfo(&mut factory_info) != kResultOk || text(&factory_info.vendor) != mor_core::VENDOR {
            return Err(format!("the factory's vendor is {:?}, expected {:?}", text(&factory_info.vendor), mor_core::VENDOR).into());
        }
        let mut info: PClassInfo = std::mem::zeroed();
        factory.getClassInfo(0, &mut info);
        if info.cid != morphogenesis_vst3::PROCESSOR_CID || text(&info.name) != mor_core::PRODUCT_NAME {
            return Err("the processor class ID or name differs from the recorded one".into());
        }
        factory.getClassInfo(1, &mut info);
        if info.cid != morphogenesis_vst3::CONTROLLER_CID {
            return Err("controller class ID differs from the recorded constant".into());
        }
        let factory2 = factory.cast::<IPluginFactory2>().ok_or("no IPluginFactory2")?;
        for index in 0..2 {
            let mut info2: PClassInfo2 = std::mem::zeroed();
            if factory2.getClassInfo2(index, &mut info2) != kResultOk {
                return Err("getClassInfo2 failed".into());
            }
            if text(&info2.version) != version {
                return Err(format!("class {index} reports version {:?}, expected {version}", text(&info2.version)).into());
            }
            if index == 0 && (!text(&info2.subCategories).contains("Instrument") || text(&info2.subCategories).contains("Fx")) {
                return Err(format!("not an instrument: sub-categories {:?}", text(&info2.subCategories)).into());
            }
        }
        println!(
            "  ok  2 classes with the recorded class IDs, name {}, vendor {}, version {version}, sub-categories {}",
            mor_core::PRODUCT_NAME,
            mor_core::VENDOR,
            morphogenesis_vst3::SUBCATEGORIES
        );
        let (audio, event) = (MediaTypes_::kAudio as i32, MediaTypes_::kEvent as i32);
        let (input, output) = (BusDirections_::kInput as i32, BusDirections_::kOutput as i32);
        let buses = (
            host.component.getBusCount(audio, input),
            host.component.getBusCount(audio, output),
            host.component.getBusCount(event, input),
            host.component.getBusCount(event, output),
        );
        if buses != (0, 1, 1, 0) {
            return Err(format!("wrong buses (audio in, audio out, event in, event out) = {buses:?}, expected (0, 1, 1, 0)").into());
        }
        if host.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample64 as i32) == kResultTrue {
            return Err("the processor claims 64-bit processing".into());
        }
        if host.controller.getParameterCount() as u32 != PARAM_COUNT as u32 + MIDI_PARAM_COUNT {
            return Err("unexpected parameter count".into());
        }
        if host.controller.cast::<IMidiMapping>().is_none() {
            return Err("the controller has no IMidiMapping".into());
        }
    }
    let latency = host.latency();
    if latency != mor_core::LATENCY_FRAMES {
        return Err(format!("the processor reports a latency of {latency} samples, expected {}", mor_core::LATENCY_FRAMES).into());
    }
    println!(
        "  ok  no audio input, one event input, one stereo 32-bit output, {PARAM_COUNT} parameters + {MIDI_PARAM_COUNT} hidden MIDI controllers, IMidiMapping, latency {latency} samples"
    );
    perform(&mut host, |h| h.activate(FS, BLOCK), |h| h.deactivate())
}

/// Exit codes (see the module documentation).
pub const EXIT_USAGE: i32 = 2;
pub const EXIT_PACKAGE: i32 = 3;
pub const EXIT_CLAP: i32 = 4;
pub const EXIT_VST3: i32 = 5;

/// Runs the smoke test. `Err` carries the exit code that names the stage
/// that failed and the message.
pub fn smoke(args: &Args) -> Result<(), (i32, String)> {
    let at = |code: i32| move |e: Box<dyn std::error::Error>| (code, e.to_string());
    let package = args.get("--package").map(PathBuf::from);
    let clap = args.get("--clap").map(PathBuf::from).or_else(|| package.as_ref().map(|p| p.join(CLAP_NAME)));
    let vst3 = args.get("--vst3").map(PathBuf::from).or_else(|| package.as_ref().map(|p| p.join(VST3_NAME)));
    if clap.is_none() && vst3.is_none() {
        return Err((EXIT_USAGE, "give --package <dir>, or --clap <file> and/or --vst3 <bundle or file>".into()));
    }
    // The version the binaries must report: the release version when given,
    // otherwise the version of this workspace.
    let version = args.get("--expect-version").unwrap_or(mor_core::VERSION);
    if let Some(dir) = &package {
        let plat = package::platform(None).map_err(at(EXIT_PACKAGE))?;
        package::verify(dir, &plat).map_err(at(EXIT_PACKAGE))?;
        // The folder's own name, whatever form the path was given in.
        let name = dir.canonicalize().ok().and_then(|d| d.file_name().map(|n| n.to_string_lossy().into_owned())).unwrap_or_default();
        let expected = package::package_name(version, plat.os);
        if name != expected {
            return Err((EXIT_PACKAGE, format!("the package directory is called `{name}`, expected `{expected}`")));
        }
        println!("PACKAGE {}\n  ok  exactly the payload, every checksum matches, named for version {version}", dir.display());
    }
    if let Some(p) = clap {
        smoke_clap(&p, version).map_err(at(EXIT_CLAP))?;
    }
    if let Some(p) = vst3 {
        smoke_vst3(&p, version).map_err(at(EXIT_VST3))?;
    }
    println!("ABI smoke test passed");
    Ok(())
}

/// The `abi-smoke` command: prints the failure and exits with its code.
pub fn run(args: &Args) -> Res<()> {
    if let Err((code, message)) = smoke(args) {
        eprintln!("xtask abi-smoke: {message}");
        std::process::exit(code);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::CoreHost;

    /// The smoke performances through the core host: what the packaged
    /// binaries are compared with is itself consistent, exercises all three
    /// engines, and ends silent and idle.
    #[test]
    fn the_reference_performances_do_what_the_smoke_test_claims() {
        let first = performance();
        let (want, after) = reference(&start_patch(), &first).unwrap();
        check_first(&want).unwrap();
        assert_eq!(after, patch_after());
        let mut core = CoreHost::new(FS, BLOCK, &start_patch(), false).unwrap();
        check_exact(&core).unwrap();
        let got = play(&mut core, &first).unwrap();
        compare("core", &got, &want, "three engines").unwrap();
        // All three engines sounded at once.
        let mut engine = Engine::new(PrepareSpec { sample_rate: FS, max_block: BLOCK }, &start_patch()).unwrap();
        let mut buffer = EventBuffer::new();
        for (at, kind) in block_events(&first, 0, 2_400) {
            buffer.push(at, kind);
        }
        let (mut l, mut r) = (vec![0.0; 2_400], vec![0.0; 2_400]);
        engine.process(&buffer, &mut l, &mut r);
        let m = engine.take_meter();
        assert_eq!((m.scan_voices, m.spectrum_voices, m.colony_voices), (1, 1, 1));
        // The second performance: the load in the middle changes what follows.
        let second = second_performance();
        let (with_load, after) = reference(&second_patch(), &second).unwrap();
        assert_eq!(after, third_patch());
        let without = Script { loads: Vec::new(), ..second_performance() };
        let (plain, _) = reference(&second_patch(), &without).unwrap();
        assert!(with_load.audio.l[..4_800] == plain.audio.l[..4_800] && !with_load.audio.bit_equal(&plain.audio));
        // A different engine is told apart: one bit is enough.
        let mut wrong = Played { audio: want.audio.clone(), blocks: want.blocks.clone(), tails: want.tails.clone() };
        wrong.audio.l[1_000] = f32::from_bits(wrong.audio.l[1_000].to_bits() ^ 1);
        assert!(compare("one bit", &wrong, &want, "").unwrap_err().to_string().contains("first at frame 1000"));
        let silent = Played { audio: Stereo::silence(first.frames), blocks: want.blocks.clone(), tails: want.tails.clone() };
        assert!(compare("silent", &silent, &want, "").unwrap_err().to_string().contains("silent"));
    }
}
