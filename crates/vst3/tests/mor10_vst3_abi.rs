//! MOR-10 (and the ABI side of MOR-02, MOR-05 … MOR-07): the built module
//! is loaded with `dlopen`, its factory is obtained from the exported
//! `GetPluginFactory`, and the processor and controller are driven through
//! their COM interfaces by a small host written in this file.
//!
//! The audio a host gets through the ABI is compared bit for bit with the
//! core engine fed the same canonical event sequence (`mor_core::analysis`),
//! on the same build and target. VST3 automation travels normalized: the
//! conversion is tested by itself (`wire`), and the engine reference is fed
//! the plain value that conversion yields.
//!
//! The host objects, the loading code and the structure of the suite are
//! adapted from Attractor's `at10_vst3_abi.rs` (same owner, same licence).
#![allow(clippy::unnecessary_cast)] // binding integer types differ per platform
#![allow(non_snake_case)]

use mor_core::analysis::{render, render_into, Rng, Stereo, Timeline};
use mor_core::engine::{release_tail_frames, Engine, Meter, PrepareSpec};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin, MAX_EVENTS};
use mor_core::params::{ParamId as P, ParamValues, DESCRIPTORS, PARAM_COUNT};
use mor_core::presets::FACTORY;
use mor_core::readout::telemetry::{at, flags as field_flags, FieldFrame};
use mor_core::state::PluginState;
use morphogenesis_vst3::{
    midi_param, midi_param_id, MidiKind, CONTROLLER_CID, MIDI_PARAM_BASE, MIDI_PARAM_COUNT, PROCESSOR_CID, SUBCATEGORIES,
};
use std::cell::{Cell, RefCell};
use std::ffi::{c_char, c_void, CStr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper, Interface};

#[path = "../../../test-support/alloc_guard.rs"]
mod alloc_guard;

#[global_allocator]
static ALLOC: alloc_guard::Counting = alloc_guard::Counting;

const FS: f64 = 48_000.0;

// ---- Host-side objects ------------------------------------------------------

/// In-memory `IBStream`.
struct MemStream {
    data: RefCell<Vec<u8>>,
    pos: Cell<usize>,
}

impl Class for MemStream {
    type Interfaces = (IBStream,);
}

impl IBStreamTrait for MemStream {
    unsafe fn read(&self, buffer: *mut c_void, numBytes: int32, numBytesRead: *mut int32) -> tresult {
        let data = self.data.borrow();
        let n = (numBytes.max(0) as usize).min(data.len() - self.pos.get());
        // SAFETY: the plugin passes a buffer of at least `numBytes` bytes.
        unsafe { std::ptr::copy_nonoverlapping(data[self.pos.get()..].as_ptr(), buffer as *mut u8, n) };
        self.pos.set(self.pos.get() + n);
        if !numBytesRead.is_null() {
            // SAFETY: checked for null.
            unsafe { *numBytesRead = n as int32 };
        }
        kResultOk
    }
    unsafe fn write(&self, buffer: *mut c_void, numBytes: int32, numBytesWritten: *mut int32) -> tresult {
        let n = numBytes.max(0) as usize;
        // SAFETY: the plugin passes a buffer of `numBytes` readable bytes.
        let src = unsafe { std::slice::from_raw_parts(buffer as *const u8, n) };
        self.data.borrow_mut().extend_from_slice(src);
        if !numBytesWritten.is_null() {
            // SAFETY: checked for null.
            unsafe { *numBytesWritten = n as int32 };
        }
        kResultOk
    }
    unsafe fn seek(&self, _pos: int64, _mode: int32, _result: *mut int64) -> tresult {
        kNotImplemented
    }
    unsafe fn tell(&self, _pos: *mut int64) -> tresult {
        kNotImplemented
    }
}

fn stream(bytes: &[u8]) -> (ComWrapper<MemStream>, ComPtr<IBStream>) {
    let w = ComWrapper::new(MemStream { data: RefCell::new(bytes.to_vec()), pos: Cell::new(0) });
    let p = w.to_com_ptr::<IBStream>().unwrap();
    (w, p)
}

struct Queue {
    id: u32,
    points: Vec<(i32, f64)>,
    /// When not zero, the point count the queue claims to have (a host that lies).
    claim: i32,
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id
    }
    unsafe fn getPointCount(&self) -> int32 {
        if self.claim != 0 {
            self.claim
        } else {
            self.points.len() as int32
        }
    }
    unsafe fn getPoint(&self, index: int32, sampleOffset: *mut int32, value: *mut ParamValue) -> tresult {
        match usize::try_from(index).ok().and_then(|i| self.points.get(i)) {
            Some((o, v)) => {
                // SAFETY: the plugin passes valid out-pointers.
                unsafe {
                    *sampleOffset = *o;
                    *value = *v;
                }
                kResultOk
            }
            None => kResultFalse,
        }
    }
    unsafe fn addPoint(&self, _sampleOffset: int32, _value: ParamValue, _index: *mut int32) -> tresult {
        kNotImplemented
    }
}

struct Changes {
    queues: Vec<ComPtr<IParamValueQueue>>,
}

impl Class for Changes {
    type Interfaces = (IParameterChanges,);
}

impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.queues.len() as int32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        self.queues.get(index as usize).map(|q| q.as_ptr()).unwrap_or(std::ptr::null_mut())
    }
    unsafe fn addParameterData(&self, _id: *const ParamID, _index: *mut int32) -> *mut IParamValueQueue {
        // A host that accepts no output parameter changes (the plugin sends none).
        std::ptr::null_mut()
    }
}

/// The host's event list for one block.
struct Events {
    events: Vec<Event>,
}

impl Class for Events {
    type Interfaces = (IEventList,);
}

impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        self.events.len() as int32
    }
    unsafe fn getEvent(&self, index: int32, e: *mut Event) -> tresult {
        match self.events.get(index as usize) {
            Some(event) => {
                // SAFETY: the plugin passes a valid out-pointer.
                unsafe { *e = *event };
                kResultOk
            }
            None => kResultFalse,
        }
    }
    unsafe fn addEvent(&self, _e: *mut Event) -> tresult {
        kNotImplemented
    }
}

fn note_on_event(offset: i32, channel: i16, pitch: i16, note_id: i32, velocity: f32) -> Event {
    Event {
        busIndex: 0,
        sampleOffset: offset,
        ppqPosition: 0.0,
        flags: 0,
        r#type: Event_::EventTypes_::kNoteOnEvent as u16,
        __field0: Event__type0 { noteOn: NoteOnEvent { channel, pitch, tuning: 0.0, velocity, length: 0, noteId: note_id } },
    }
}

fn note_off_event(offset: i32, channel: i16, pitch: i16, note_id: i32) -> Event {
    Event {
        busIndex: 0,
        sampleOffset: offset,
        ppqPosition: 0.0,
        flags: 0,
        r#type: Event_::EventTypes_::kNoteOffEvent as u16,
        __field0: Event__type0 { noteOff: NoteOffEvent { channel, pitch, velocity: 0.0, noteId: note_id, tuning: 0.0 } },
    }
}

// ---- Loading ------------------------------------------------------------------

fn library_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap();
    let name = if cfg!(windows) { "morphogenesis_vst3.dll" } else { "libmorphogenesis_vst3.so" };
    let path = exe.parent().unwrap().join(name);
    assert!(path.is_file(), "plugin module not found at {}", path.display());
    path
}

struct Module {
    factory: ComPtr<IPluginFactory>,
    _lib: Option<libloading::Library>,
}

/// The same module, linked into this test executable instead of loaded
/// from the shared library.
///
/// A dynamically loaded Rust library carries its own allocator: what it
/// allocates never passes through this executable's counting allocator, so
/// a "no allocation" check through `dlopen` would observe nothing. The
/// adapter's code is therefore also linked statically (the crate is built
/// as a library too) and driven through the same `GetPluginFactory` and
/// the same COM interfaces; then every allocation and every free inside
/// `IAudioProcessor::process` is counted.
fn static_module() -> Module {
    // SAFETY: the crate's own factory function; it returns an owned reference.
    let factory = unsafe { ComPtr::from_raw(morphogenesis_vst3::GetPluginFactory()) }.expect("in-process factory");
    Module { factory, _lib: None }
}

fn load_module() -> Module {
    // SAFETY: loads this repository's own freshly built VST3 module and
    // calls its documented entry points with the documented signatures.
    unsafe {
        let lib = libloading::Library::new(library_path()).expect("module must load");
        #[cfg(target_os = "linux")]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn(*mut c_void) -> bool> =
                lib.get(b"ModuleEntry\0").expect("ModuleEntry export");
            // A host may pass NULL here; the module must not depend on the handle.
            assert!(entry(std::ptr::null_mut()));
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ModuleExit\0").expect("ModuleExit export");
        }
        #[cfg(target_os = "windows")]
        {
            let entry: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"InitDll\0").expect("InitDll export");
            assert!(entry());
            let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ExitDll\0").expect("ExitDll export");
        }
        let get: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> =
            lib.get(b"GetPluginFactory\0").expect("GetPluginFactory export");
        let factory = ComPtr::from_raw(get()).expect("factory");
        Module { factory, _lib: Some(lib) }
    }
}

fn iid<I: Interface>() -> FIDString {
    std::ptr::from_ref(&I::IID).cast()
}

fn create<I: Interface>(factory: &ComPtr<IPluginFactory>, cid: &TUID) -> Option<ComPtr<I>> {
    let mut obj: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid class and interface IDs and a valid out-pointer.
    let r = unsafe { factory.createInstance(cid.as_ptr(), iid::<I>(), &mut obj) };
    if r != kResultOk {
        return None;
    }
    // SAFETY: on success `obj` is an owned reference to the requested interface.
    unsafe { ComPtr::from_raw(obj as *mut I) }
}

fn cstr(buf: &[c_char]) -> String {
    // SAFETY: the plugin NUL-terminates every fixed string it fills.
    unsafe { CStr::from_ptr(buf.as_ptr()) }.to_str().unwrap().to_owned()
}

fn wstr(buf: &[TChar]) -> String {
    let end = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16(&buf[..end]).unwrap()
}

struct Plugin {
    component: ComPtr<IComponent>,
    processor: ComPtr<IAudioProcessor>,
    controller: ComPtr<IEditController>,
}

fn instantiate(module: &Module) -> Plugin {
    let component = create::<IComponent>(&module.factory, &PROCESSOR_CID).expect("processor instance");
    let processor = component.cast::<IAudioProcessor>().expect("IAudioProcessor");
    // The host asks the component which controller class to create.
    let mut cid: TUID = [0; 16];
    // SAFETY: valid out-pointer.
    assert_eq!(unsafe { component.getControllerClassId(&mut cid) }, kResultOk);
    assert_eq!(cid, CONTROLLER_CID);
    let controller = create::<IEditController>(&module.factory, &cid).expect("controller instance");
    // SAFETY: plain lifecycle calls with a null host context.
    unsafe {
        assert_eq!(component.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.initialize(std::ptr::null_mut()), kResultOk);
    }
    Plugin { component, processor, controller }
}

/// The activation sequence of a host for an instrument: no input
/// arrangement (a dangling, non-null pointer and a count of zero), one
/// stereo output, 32-bit samples, real-time mode.
fn activate(p: &Plugin, rate: f64, max_block: i32) -> tresult {
    // SAFETY: valid pointers to locals; documented call order.
    unsafe {
        let mut o = SpeakerArr::kStereo;
        let dangling = std::ptr::NonNull::<SpeakerArrangement>::dangling().as_ptr();
        let r = p.processor.setBusArrangements(dangling, 0, &mut o, 1);
        if r != kResultTrue && r != kResultOk {
            return kResultFalse;
        }
        if p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as i32) != kResultOk {
            return kResultFalse;
        }
        let mut setup = ProcessSetup {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: max_block,
            sampleRate: rate,
        };
        let r = p.processor.setupProcessing(&mut setup);
        if r != kResultOk {
            return r;
        }
        assert_eq!(p.component.activateBus(MediaTypes_::kAudio as i32, BusDirections_::kOutput as i32, 0, 1), kResultOk);
        assert_eq!(p.component.activateBus(MediaTypes_::kEvent as i32, BusDirections_::kInput as i32, 0, 1), kResultOk);
        let r = p.component.setActive(1);
        if r != kResultOk {
            return r;
        }
        // A host may require exactly kResultOk here.
        assert_eq!(p.processor.setProcessing(1), kResultOk);
        kResultOk
    }
}

fn deactivate(p: &Plugin) {
    // SAFETY: plain lifecycle calls.
    unsafe {
        p.processor.setProcessing(0);
        assert_eq!(p.component.setActive(0), kResultOk);
    }
}

/// One block's input in host form.
#[derive(Default)]
struct BlockInput {
    /// `(parameter ID, sample offset, normalized value)`, grouped into queues by ID in first-seen order.
    points: Vec<(u32, i32, f64)>,
    events: Vec<Event>,
}

/// Calls `IAudioProcessor::process` once and returns the result and the
/// output bus's silence flags.
fn process_block(proc_: &ComPtr<IAudioProcessor>, input: &BlockInput, ol: &mut [f32], or: &mut [f32]) -> (tresult, u64) {
    let n = ol.len();
    let mut order: Vec<u32> = Vec::new();
    for (id, _, _) in input.points.iter() {
        if !order.contains(id) {
            order.push(*id);
        }
    }
    let queues: Vec<ComPtr<IParamValueQueue>> = order
        .iter()
        .map(|id| {
            let points = input.points.iter().filter(|p| p.0 == *id).map(|p| (p.1, p.2)).collect();
            ComWrapper::new(Queue { id: *id, points, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap()
        })
        .collect();
    let changes = ComWrapper::new(Changes { queues }).to_com_ptr::<IParameterChanges>().unwrap();
    let events = ComWrapper::new(Events { events: input.events.clone() }).to_com_ptr::<IEventList>().unwrap();
    let mut out_ptrs = [ol.as_mut_ptr(), or.as_mut_ptr()];
    let mut output =
        AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs.as_mut_ptr() } };
    let mut data = ProcessData {
        processMode: ProcessModes_::kRealtime as i32,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        numSamples: n as i32,
        numInputs: 0,
        numOutputs: 1,
        inputs: std::ptr::null_mut(),
        outputs: &mut output,
        inputParameterChanges: changes.as_ptr(),
        outputParameterChanges: std::ptr::null_mut(),
        inputEvents: events.as_ptr(),
        outputEvents: std::ptr::null_mut(),
        processContext: std::ptr::null_mut(),
    };
    // SAFETY: every pointer in `data` refers to a live local for the duration of the call.
    let r = unsafe { proc_.process(&mut data) };
    (r, output.silenceFlags)
}

/// Puts one canonical event into the block input the way a VST3 host
/// delivers it: notes on the event bus, automation as normalized parameter
/// points, controllers as points of the mapped hidden parameters.
fn push_event(input: &mut BlockInput, offset: i32, kind: &EventKind) {
    match *kind {
        // VST3 has one note dialect: every note is a native one.
        EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity } => {
            input.events.push(note_on_event(offset, channel as i16, key as i16, note_id, velocity))
        }
        EventKind::NoteOff { origin: Origin::Native, addr } => {
            input.events.push(note_off_event(offset, addr.channel, addr.key, addr.note_id))
        }
        EventKind::NoteOn { .. } | EventKind::NoteOff { .. } => panic!("a VST3 host has no MIDI note dialect"),
        EventKind::Param { id, plain } => input.points.push((id.id(), offset, id.desc().to_normalized(plain))),
        EventKind::PitchBend { channel, value } => {
            input.points.push((midi_param_id(channel, MidiKind::PitchBend), offset, (value as f64 + 1.0) / 2.0))
        }
        EventKind::Sustain { channel, down } => {
            input.points.push((midi_param_id(channel, MidiKind::Sustain), offset, if down { 1.0 } else { 0.0 }))
        }
        EventKind::AllNotesOff { channel } => input.points.push((midi_param_id(channel, MidiKind::AllNotesOff), offset, 0.0)),
        EventKind::AllSoundOff { channel } => input.points.push((midi_param_id(channel, MidiKind::AllSoundOff), offset, 0.0)),
        EventKind::ResetControllers { channel } => input.points.push((midi_param_id(channel, MidiKind::ResetControllers), offset, 0.0)),
        EventKind::NoteChoke { .. } => panic!("VST3 has no choke event"),
    }
}

/// Renders `frames` samples of `timeline` through an activated processor.
fn run(proc_: &ComPtr<IAudioProcessor>, timeline: &mut Timeline, frames: usize, blocks: &[usize]) -> (Stereo, Vec<u64>) {
    let mut out = Stereo::silence(frames);
    let mut flags = Vec::new();
    let events = timeline.events().to_vec();
    let (mut pos, mut b, mut next) = (0usize, 0usize, 0usize);
    while pos < frames {
        let len = blocks[b % blocks.len()].min(frames - pos);
        b += 1;
        let mut input = BlockInput::default();
        while next < events.len() && (events[next].0 as usize) < pos + len {
            push_event(&mut input, (events[next].0 as usize - pos) as i32, &events[next].1);
            next += 1;
        }
        let (r, silence) = process_block(proc_, &input, &mut out.l[pos..pos + len], &mut out.r[pos..pos + len]);
        assert_eq!(r, kResultOk);
        // Both channels are flagged silent exactly when every sample of the call is exactly zero.
        let zero = out.l[pos..pos + len].iter().chain(out.r[pos..pos + len].iter()).all(|v| v.to_bits() == 0);
        assert_eq!(silence, if zero { 0b11 } else { 0 }, "silence flags of the call at frame {pos}");
        flags.push(silence);
        pos += len;
    }
    (out, flags)
}

/// VST3 automation is normalized: the plain value the plugin ends up with
/// is `to_plain(n)`, and `to_plain(to_normalized(x))` can differ from `x` in
/// the last bit. The canonical timeline is written in values that survive
/// the wire exactly: a plain value `w` with `to_plain(to_normalized(w)) == w`
/// (found by going round until it stops moving, which takes a step or two),
/// so the host's normalized point maps back to exactly the plain value the
/// engine reference is given.
fn wire(id: P, plain: f64) -> f64 {
    let d = id.desc();
    let round_trip = |v: f64| d.to_plain(d.to_normalized(v));
    let mut on_the_wire = round_trip(plain);
    for _ in 0..16 {
        let again = round_trip(on_the_wire);
        if again.to_bits() == on_the_wire.to_bits() {
            break;
        }
        on_the_wire = again;
    }
    assert_eq!(round_trip(on_the_wire).to_bits(), on_the_wire.to_bits(), "{}: {plain} has no exact wire value", d.key);
    // What the adapter stores for that normalized value is exactly this plain value.
    assert_eq!(d.sanitize_normalized(d.to_normalized(on_the_wire)), Some(on_the_wire), "{}", d.key);
    on_the_wire
}

/// The tie rank the adapter gives an event (TDD §8): patch parameters by
/// ID, then controller parameters by ID, then notes.
fn rank(kind: &EventKind) -> u32 {
    match *kind {
        EventKind::Param { id, .. } => id.id(),
        EventKind::PitchBend { channel, .. } => midi_param_id(channel, MidiKind::PitchBend),
        EventKind::Sustain { channel, .. } => midi_param_id(channel, MidiKind::Sustain),
        EventKind::AllSoundOff { channel } => midi_param_id(channel, MidiKind::AllSoundOff),
        EventKind::ResetControllers { channel } => midi_param_id(channel, MidiKind::ResetControllers),
        EventKind::AllNotesOff { channel } => midi_param_id(channel, MidiKind::AllNotesOff),
        EventKind::NoteOn { .. } | EventKind::NoteOff { .. } | EventKind::NoteChoke { .. } => u32::MAX,
    }
}

/// Canonical tie order of VST3: at one sample, patch parameters first in
/// ascending ID, then controllers in ascending controller-parameter ID,
/// then notes in list order. The timeline is rewritten in that order (and
/// in the values the wire carries) so the engine reference applies ties the
/// way the adapter defines.
fn canonical(timeline: &mut Timeline) -> Timeline {
    let events = timeline.events().to_vec();
    let mut sorted: Vec<(u64, EventKind)> = events
        .iter()
        .map(|(at, k)| match k {
            EventKind::Param { id, plain } => (*at, EventKind::Param { id: *id, plain: wire(*id, *plain) }),
            other => (*at, *other),
        })
        .collect();
    sorted.sort_by_key(|(at, k)| (*at, rank(k)));
    let mut t = Timeline::new();
    for (at, k) in sorted {
        t.at(at, k);
    }
    t
}

fn quick() -> ParamValues {
    ParamValues::default().with(P::Release, 20.0)
}

fn set_component_state(p: &Plugin, values: &ParamValues) -> tresult {
    let (_w, s) = stream(&PluginState::new(*values).to_bytes());
    // SAFETY: valid stream for the call.
    unsafe { p.component.setState(s.as_ptr()) }
}

fn native_on(channel: u8, key: u8, note_id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id, velocity }
}

fn native_off(channel: u8, key: u8, note_id: i32) -> EventKind {
    EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel: channel as i16, key: key as i16, note_id } }
}

/// A core engine prepared like an activated processor.
fn engine(rate: f64, values: &ParamValues) -> Engine {
    Engine::new(PrepareSpec { sample_rate: rate, max_block: 1024 }, values).unwrap()
}

/// Notes with IDs on several channels and on all three engines, dense
/// automation of every kind of parameter (smoothed per sample, read on the
/// field tick, stage-latched, note-latched), a new Seed, Freeze on and off,
/// another Scan path, and every mapped controller.
fn performance() -> Timeline {
    let mut t = Timeline::new();
    // Scan (the patch's engine), then Spectrum, then Colony: the three sound together.
    t.note_id(0, 9_000, 0, 57, 1, 1.0).note_id(700, 6_000, 0, 64, 2, 0.5);
    t.param(2_000, P::Mode, 1.0);
    t.note_id(2_048, 12_000, 1, 76, 3, 0.75);
    t.param(3_900, P::Mode, 2.0);
    t.note_id(4_000, 2_000, 0, 57, 4, 0.25);
    t.ramp(500, 4_000, 64, P::Feed, 0.02, 0.06);
    t.ramp(1_000, 5_000, 37, P::Evolution, 60.0, 480.0);
    t.ramp(3_000, 3_000, 1, P::ScanX, 0.2, 0.8);
    t.param(4_500, P::Kill, 0.055).param(4_500, P::DiffusionRatio, 0.4).param(4_500, P::Injection, 0.9).param(4_500, P::InjectRadius, 6.0);
    t.param(8_191, P::Width, 1.0);
    t.param(8_192, P::Anchor, 0.9);
    t.param(8_192, P::Sustain, 0.5);
    t.param(9_500, P::OutputDb, -3.0);
    t.at(5_000, EventKind::PitchBend { channel: 0, value: 1.0 });
    t.at(6_500, EventKind::Sustain { channel: 1, down: true });
    t.at(15_000, EventKind::Sustain { channel: 1, down: false });
    // Another field (a new seed, on the next tick), read along another path, played by Scan again.
    t.param(15_500, P::Seed, 77.0).param(15_500, P::Mode, 0.0).param(15_500, P::ScanPath, 1.0);
    t.at(16_000, native_on(2, 40, 9, 1.0));
    t.at(17_000, EventKind::AllSoundOff { channel: 2 });
    // Frozen: the next note plays but does not disturb the field.
    t.param(17_200, P::Freeze, 1.0);
    t.at(17_300, native_on(4, 50, 11, 0.8));
    t.at(18_000, EventKind::PitchBend { channel: 0, value: -0.5 });
    t.param(18_500, P::Freeze, 0.0).param(18_500, P::Mode, 1.0).param(18_500, P::SpectralTilt, 1.2);
    t.at(19_000, native_on(3, 52, 10, 0.9));
    t.at(19_500, EventKind::ResetControllers { channel: 0 });
    t.at(20_000, EventKind::AllNotesOff { channel: 3 });
    t.param(20_500, P::Mode, 2.0).param(20_500, P::ColonyDecay, 2.0).param(20_500, P::ColonyInharm, 0.8);
    t.at(21_000, native_on(5, 64, 12, 1.0));
    t
}

// ---- Tests ----------------------------------------------------------------

/// The 16 bytes of a class ID given as four big-endian words, in the Linux
/// layout (the digits in order) and in the Windows (COM GUID) layout.
fn layouts(words: [u32; 4]) -> (String, String) {
    let be: Vec<u8> = words.iter().flat_map(|w| w.to_be_bytes()).collect();
    let mut com = be.clone();
    com[0..4].reverse();
    com[4..6].reverse();
    com[6..8].reverse();
    let hex = |b: &[u8]| b.iter().map(|x| format!("{x:02X}")).collect::<String>();
    (hex(&be), hex(&com))
}

/// This product's class IDs as four big-endian words each (ADR 0001):
/// processor, controller. Generated once for Morphogenesis.
const OWN_CLASS_IDS: [[u32; 4]; 2] = [[0x29DADC96, 0xD6A74DAD, 0xAFBB2990, 0x77E6F839], [0x9A3AD32F, 0x71CC4D95, 0xA2309DB1, 0x52DEE1E7]];

/// The class IDs of every sibling plugin of the same owner, read from their
/// repositories (processor, then controller).
const SIBLING_CLASS_IDS: [(&str, [u32; 4]); 8] = [
    ("Attractor (processor)", [0x1CD9111E, 0x93BB470F, 0xB82722B8, 0xB3ABC044]),
    ("Attractor (controller)", [0x2697D44A, 0xE54047DB, 0x9B1E3E6B, 0xE6DAB6FA]),
    ("Mandelbrot (processor)", [0x7F68D91F, 0x9BEB4C72, 0x92F650C3, 0xA016EF83]),
    ("Mandelbrot (controller)", [0x27C5C640, 0x2B5141BD, 0xB621C5CE, 0x6E5AABC0]),
    ("Event Horizon (processor)", [0x00414361, 0x6AAF28E0, 0xB1A796E7, 0x250F1D1B]),
    ("Event Horizon (controller)", [0x637F70B6, 0x675F1420, 0x4F65D500, 0xEEF03D78]),
    ("Mutation (processor)", [0xCEEB768E, 0x753BEF14, 0x55CB6EBB, 0xE98DEA0F]),
    ("Mutation (controller)", [0x0C88D8EB, 0xC26B04EE, 0x3300AAF0, 0xF40AC3E6]),
];

#[test]
fn class_ids_are_this_products_own_and_no_siblings() {
    let uid = |w: [u32; 4]| vst3::uid(w[0], w[1], w[2], w[3]);
    // The constants the adapter exports are the recorded ones, in this platform's byte layout.
    assert_eq!(PROCESSOR_CID, uid(OWN_CLASS_IDS[0]));
    assert_eq!(CONTROLLER_CID, uid(OWN_CLASS_IDS[1]));
    assert_ne!(PROCESSOR_CID, CONTROLLER_CID, "two classes, two IDs");
    assert_ne!(OWN_CLASS_IDS[0], OWN_CLASS_IDS[1]);
    for (name, words) in SIBLING_CLASS_IDS {
        // Compared as the four words (independent of the byte layout) and as the bytes a host sees.
        assert!(words != OWN_CLASS_IDS[0] && words != OWN_CLASS_IDS[1], "a class ID of {name} is reused");
        assert!(uid(words) != PROCESSOR_CID && uid(words) != CONTROLLER_CID, "a class ID of {name} is reused");
        // Not a byte-order variant of a sibling's ID either (a GUID written in the other layout).
        for own in OWN_CLASS_IDS {
            assert!(layouts(own).0 != layouts(words).1 && layouts(own).1 != layouts(words).0, "{name}");
        }
    }
    // The sibling list itself has no duplicates (eight distinct IDs were compared).
    for (i, a) in SIBLING_CLASS_IDS.iter().enumerate() {
        assert!(SIBLING_CLASS_IDS[i + 1..].iter().all(|b| a.1 != b.1), "{} is listed twice", a.0);
    }
    // Neither ID is a degenerate value.
    for own in OWN_CLASS_IDS {
        assert!(own.iter().all(|w| *w != 0 && *w != u32::MAX));
    }
}

#[test]
fn factory_exports_two_classes_with_the_stable_instrument_identity() {
    let module = load_module();
    let f = &module.factory;
    // SAFETY: plain factory queries with valid out-pointers.
    unsafe {
        let mut info: PFactoryInfo = std::mem::zeroed();
        assert_eq!(f.getFactoryInfo(&mut info), kResultOk);
        assert_eq!(cstr(&info.vendor), "leo-aa88");
        assert_eq!(cstr(&info.url), "https://github.com/rawdawg-audio/morphogenesis");
        assert_eq!(f.countClasses(), 2);
        let mut c0: PClassInfo = std::mem::zeroed();
        let mut c1: PClassInfo = std::mem::zeroed();
        assert_eq!(f.getClassInfo(0, &mut c0), kResultOk);
        assert_eq!(f.getClassInfo(1, &mut c1), kResultOk);
        assert_eq!(c0.cid, PROCESSOR_CID);
        assert_eq!(c1.cid, CONTROLLER_CID);
        assert_eq!(cstr(&c0.category), "Audio Module Class");
        assert_eq!(cstr(&c1.category), "Component Controller Class");
        assert_eq!(cstr(&c0.name), "Morphogenesis");
        assert_ne!(f.getClassInfo(2, &mut c0), kResultOk);
        assert_ne!(f.getClassInfo(0, std::ptr::null_mut()), kResultOk);
        let f2 = f.cast::<IPluginFactory2>().expect("IPluginFactory2 (hosts read the sub-categories from it)");
        let mut i2: PClassInfo2 = std::mem::zeroed();
        assert_eq!(f2.getClassInfo2(0, &mut i2), kResultOk);
        assert_eq!(cstr(&i2.subCategories), "Instrument|Synth");
        assert_eq!(cstr(&i2.subCategories), SUBCATEGORIES);
        assert!(!cstr(&i2.subCategories).contains("Fx"), "an instrument, not an effect");
        assert_eq!(cstr(&i2.name), mor_core::PRODUCT_NAME);
        assert_eq!(cstr(&i2.version), mor_core::VERSION);
        assert_eq!(cstr(&i2.vendor), "leo-aa88");
        assert_eq!(f2.getClassInfo2(1, &mut i2), kResultOk);
        assert_eq!(cstr(&i2.version), mor_core::VERSION);
        assert_eq!(cstr(&i2.subCategories), "");
    }
    // The canonical class IDs of ADR 0001, pinned in both byte layouts.
    let processor = layouts(OWN_CLASS_IDS[0]);
    let controller = layouts(OWN_CLASS_IDS[1]);
    assert_eq!(processor, ("29DADC96D6A74DADAFBB299077E6F839".to_owned(), "96DCDA29A7D6AD4DAFBB299077E6F839".to_owned()));
    assert_eq!(controller, ("9A3AD32F71CC4D95A2309DB152DEE1E7".to_owned(), "2FD33A9ACC71954DA2309DB152DEE1E7".to_owned()));
    let hex = |cid: &TUID| cid.iter().map(|b| format!("{:02X}", *b as u8)).collect::<String>();
    if cfg!(windows) {
        assert_eq!((hex(&PROCESSOR_CID), hex(&CONTROLLER_CID)), (processor.1, controller.1), "Windows: COM GUID layout");
    } else {
        assert_eq!((hex(&PROCESSOR_CID), hex(&CONTROLLER_CID)), (processor.0, controller.0), "Linux: the digits in order");
    }
    // What the built module exports is not a sibling's class either.
    for (name, words) in SIBLING_CLASS_IDS {
        let sibling = vst3::uid(words[0], words[1], words[2], words[3]);
        // SAFETY: plain factory queries with valid out-pointers.
        unsafe {
            for index in 0..2 {
                let mut info: PClassInfo = std::mem::zeroed();
                assert_eq!(f.getClassInfo(index, &mut info), kResultOk);
                assert!(info.cid != sibling, "class {index} of the module has the class ID of {name}");
            }
        }
        assert!(create::<FUnknown>(f, &sibling).is_none(), "the module instantiates a class of {name}");
    }
    // An unknown class is refused.
    let unknown: TUID = [7; 16];
    assert!(create::<IComponent>(f, &unknown).is_none());
    // The processor does not pretend to be a controller and vice versa.
    assert!(create::<IEditController>(f, &PROCESSOR_CID).is_none());
    assert!(create::<IAudioProcessor>(f, &CONTROLLER_CID).is_none());
}

#[test]
fn buses_are_an_event_input_and_a_stereo_output_and_nothing_else() {
    let module = load_module();
    let p = instantiate(&module);
    let (audio, event) = (MediaTypes_::kAudio as i32, MediaTypes_::kEvent as i32);
    let (input, output) = (BusDirections_::kInput as i32, BusDirections_::kOutput as i32);
    // SAFETY: plain queries with valid out-pointers.
    unsafe {
        assert_eq!(p.component.getBusCount(audio, input), 0, "no audio input");
        assert_eq!(p.component.getBusCount(audio, output), 1);
        assert_eq!(p.component.getBusCount(event, input), 1);
        assert_eq!(p.component.getBusCount(event, output), 0, "no event output");
        let mut bus: BusInfo = std::mem::zeroed();
        assert_eq!(p.component.getBusInfo(audio, output, 0, &mut bus), kResultOk);
        assert_eq!((bus.channelCount, wstr(&bus.name).as_str()), (2, "Output"));
        assert_eq!(bus.busType, BusTypes_::kMain as i32);
        assert!(bus.flags & BusInfo_::BusFlags_::kDefaultActive as u32 != 0);
        assert_eq!(p.component.getBusInfo(event, input, 0, &mut bus), kResultOk);
        assert_eq!((bus.channelCount, wstr(&bus.name).as_str()), (16, "Notes"));
        assert_eq!(bus.mediaType, event);
        for (media, dir, index) in [(audio, input, 0), (audio, output, 1), (event, output, 0), (event, input, 1), (7, input, 0)] {
            assert_ne!(p.component.getBusInfo(media, dir, index, &mut bus), kResultOk, "bus {media}/{dir}/{index} must not exist");
            assert_ne!(p.component.activateBus(media, dir, index, 1), kResultOk);
        }

        // Arrangements: exactly "no inputs, one stereo output".
        let dangling = std::ptr::NonNull::<SpeakerArrangement>::dangling().as_ptr();
        let (mut stereo, mut mono) = (SpeakerArr::kStereo, SpeakerArr::kMono);
        assert_eq!(p.processor.setBusArrangements(dangling, 0, &mut stereo, 1), kResultTrue);
        assert_eq!(p.processor.setBusArrangements(std::ptr::null_mut(), 0, &mut stereo, 1), kResultTrue);
        assert_ne!(p.processor.setBusArrangements(dangling, 0, &mut mono, 1), kResultTrue, "mono output");
        let mut one_in = SpeakerArr::kStereo;
        assert_ne!(p.processor.setBusArrangements(&mut one_in, 1, &mut stereo, 1), kResultTrue, "an audio input");
        let mut two = [SpeakerArr::kStereo, SpeakerArr::kStereo];
        assert_ne!(p.processor.setBusArrangements(dangling, 0, two.as_mut_ptr(), 2), kResultTrue, "two outputs");
        assert_ne!(p.processor.setBusArrangements(dangling, 0, std::ptr::null_mut(), 0), kResultTrue, "no output");
        assert_ne!(p.processor.setBusArrangements(dangling, 0, std::ptr::null_mut(), 1), kResultTrue, "a null output array");
        let mut surround = SpeakerArr::k51;
        assert_ne!(p.processor.setBusArrangements(dangling, 0, &mut surround, 1), kResultTrue, "5.1 output");
        let mut arr: SpeakerArrangement = 0;
        assert_eq!(p.processor.getBusArrangement(output, 0, &mut arr), kResultOk);
        assert_eq!(arr, SpeakerArr::kStereo);
        assert_ne!(p.processor.getBusArrangement(input, 0, &mut arr), kResultOk);
        assert_ne!(p.processor.getBusArrangement(output, 1, &mut arr), kResultOk);

        // 32-bit samples only, at every stage (the engine's 64-bit arithmetic is not a 64-bit ABI).
        assert_eq!(p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample32 as i32), kResultTrue);
        assert_ne!(p.processor.canProcessSampleSize(SymbolicSampleSizes_::kSample64 as i32), kResultTrue);
        let mut setup64 = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: SymbolicSampleSizes_::kSample64 as i32,
            maxSamplesPerBlock: 512,
            sampleRate: FS,
        };
        assert_ne!(p.processor.setupProcessing(&mut setup64), kResultOk);
        assert_ne!(p.processor.setupProcessing(std::ptr::null_mut()), kResultOk);
        assert_eq!(p.processor.getLatencySamples(), 0, "no latency");
        assert_eq!(mor_core::LATENCY_FRAMES, 0);
        let req = p.processor.cast::<IProcessContextRequirements>().expect("IProcessContextRequirements");
        assert_eq!(req.getProcessContextRequirements(), 0, "no transport dependency");
    }
}

#[test]
fn parameters_are_the_schema_plus_hidden_midi_controllers() {
    let module = load_module();
    let p = instantiate(&module);
    let c = &p.controller;
    // SAFETY: plain controller queries with valid out-pointers.
    unsafe {
        assert_eq!(c.getParameterCount() as usize, PARAM_COUNT + MIDI_PARAM_COUNT as usize);
        assert_eq!((PARAM_COUNT, MIDI_PARAM_COUNT), (41, 80));
        // The stepped parameters and their step counts (TDD §7); everything else is continuous.
        let stepped = [(P::Mode, 2), (P::Freeze, 1), (P::Seed, 65_535), (P::InjectRadius, 4), (P::ScanPath, 2), (P::World, 10)];
        // The three short lists of named values are shown as lists.
        let lists = [P::Mode, P::ScanPath, P::World];
        for (i, d) in DESCRIPTORS.iter().enumerate() {
            let mut info: ParameterInfo = std::mem::zeroed();
            assert_eq!(c.getParameterInfo(i as i32, &mut info), kResultOk);
            assert_eq!(info.id, d.id.id(), "{}", d.key);
            assert_eq!(info.id, 100 + i as u32);
            assert_eq!(wstr(&info.title), d.label);
            assert_eq!(wstr(&info.shortTitle), d.label);
            assert!(!d.label.is_empty() && d.label.encode_utf16().count() < 128, "{}: the title fits", d.key);
            // The value text carries the unit; a second one here would be shown twice.
            assert_eq!(wstr(&info.units), "", "{}", d.key);
            assert_eq!(info.unitId, kRootUnitId, "{}", d.key);
            let steps = stepped.iter().find(|(id, _)| *id == d.id).map(|(_, n)| *n).unwrap_or(0);
            assert_eq!(info.stepCount, steps, "{}", d.key);
            assert_eq!(info.stepCount as u32, d.step_count(), "{}: the schema's step count", d.key);
            let list = if lists.contains(&d.id) { ParameterInfo_::ParameterFlags_::kIsList as i32 } else { 0 };
            assert_eq!(
                info.flags,
                ParameterInfo_::ParameterFlags_::kCanAutomate as i32 | list,
                "{}: automatable, visible, writable; a list only where the values are names",
                d.key
            );
            assert!((info.defaultNormalizedValue - d.default_normalized()).abs() < 1e-15);
            // The controller's mapping is the schema's.
            assert_eq!(c.getParamNormalized(info.id), d.default_normalized());
            for n in [0.0, 0.25, 0.5, 0.8, 1.0] {
                assert_eq!(c.normalizedParamToPlain(info.id, n), d.to_plain(n), "{}", d.key);
                let back_n = c.plainParamToNormalized(info.id, d.to_plain(n));
                assert_eq!(back_n, d.to_normalized(d.to_plain(n)), "{}", d.key);
                if !d.is_stepped() {
                    assert!((back_n - n).abs() < 1e-12, "{}", d.key);
                }
                let mut text: String128 = [0; 128];
                assert_eq!(c.getParamStringByValue(info.id, n, &mut text), kResultOk);
                assert_eq!(wstr(&text), d.format_normalized(n), "{}", d.key);
                let mut back = -1.0;
                assert_eq!(c.getParamValueByString(info.id, text.as_mut_ptr(), &mut back), kResultOk);
                assert_eq!(back, d.to_normalized(d.parse_plain(&wstr(&text)).unwrap()), "{}: the schema's parser", d.key);
                let tolerance = if d.is_stepped() { 0.0 } else { (d.max - d.min) * 0.006 + 1e-9 };
                assert!((d.to_plain(back) - d.to_plain(n)).abs() <= tolerance, "{} {} -> {back}", d.key, wstr(&text));
            }
            // Set from the host, read back: what is stored is what the engine would play.
            assert_eq!(c.setParamNormalized(info.id, 0.75), kResultOk);
            let stored = d.to_normalized(d.sanitize_normalized(0.75).unwrap());
            assert_eq!(c.getParamNormalized(info.id), stored, "{}", d.key);
            assert_ne!(c.setParamNormalized(info.id, f64::NAN), kResultOk);
            assert_eq!(c.getParamNormalized(info.id), stored, "a non-finite value changes nothing");
            let mut text: String128 = [0; 128];
            assert_ne!(c.getParamStringByValue(info.id, f64::NAN, &mut text), kResultOk);
            assert_ne!(c.getParamStringByValue(info.id, 0.5, std::ptr::null_mut()), kResultOk);
        }
        // The names of the discrete values come from the schema, both ways.
        let mut text: String128 = [0; 128];
        for (id, n, name) in [
            (P::Mode, 0.0, "Scan"),
            (P::Mode, 0.5, "Spectrum"),
            (P::Mode, 1.0, "Colony"),
            (P::ScanPath, 0.0, "Circle"),
            (P::ScanPath, 0.5, "Figure Eight"),
            (P::ScanPath, 1.0, "Trefoil Trace"),
            (P::Freeze, 0.0, "Off"),
            (P::Freeze, 1.0, "On"),
            (P::InjectRadius, 0.0, "2 cells"),
            (P::InjectRadius, 0.5, "4 cells"),
            (P::InjectRadius, 1.0, "6 cells"),
            (P::Seed, 0.0, "0"),
            (P::Seed, 1.0, "65535"),
        ] {
            assert_eq!(c.getParamStringByValue(id.id(), n, &mut text), kResultOk);
            assert_eq!(wstr(&text), name);
            let mut back = -1.0;
            assert_eq!(c.getParamValueByString(id.id(), text.as_mut_ptr(), &mut back), kResultOk);
            assert_eq!(back, n, "{name}");
        }
        // Every step of the small stepped parameters is reachable at k / stepCount and reads back as that step.
        for (id, steps) in [(P::Mode, 2), (P::Freeze, 1), (P::InjectRadius, 4), (P::ScanPath, 2)] {
            for k in 0..=steps {
                let n = k as f64 / steps as f64;
                let plain = c.normalizedParamToPlain(id.id(), n);
                assert_eq!(plain, id.desc().min + k as f64, "{}", id.desc().key);
                assert_eq!(c.plainParamToNormalized(id.id(), plain), n, "{}", id.desc().key);
            }
        }
        // The seed is a whole number at every normalized value, and every seed has its own normalized value.
        for seed in [0u32, 1, 2, 77, 2026, 32_767, 32_768, 65_534, 65_535] {
            let n = c.plainParamToNormalized(P::Seed.id(), seed as f64);
            assert_eq!(c.normalizedParamToPlain(P::Seed.id(), n), seed as f64, "seed {seed} does not survive the normalized form");
        }
        assert_eq!(c.normalizedParamToPlain(P::Seed.id(), 0.123_456), (0.123_456f64 * 65_535.0).round());
        // A value text with its unit, as the schema writes it.
        for (id, plain, shown) in [
            (P::Evolution, 180.0, "180.0 t/s"),
            (P::Attack, 25.0, "25.0 ms"),
            (P::Release, 1_500.0, "1.50 s"),
            (P::OutputDb, -6.0, "-6.0 dB"),
            (P::ColonyDecay, 0.7, "0.70 s"),
        ] {
            let n = c.plainParamToNormalized(id.id(), plain);
            assert_eq!(c.getParamStringByValue(id.id(), n, &mut text), kResultOk);
            assert_eq!(wstr(&text), id.desc().format_normalized(n), "{}", id.desc().key);
            assert_eq!(wstr(&text), shown, "{}", id.desc().key);
        }
        let mut garbage: Vec<u16> = "not a value".encode_utf16().chain(std::iter::once(0)).collect();
        let mut back = -1.0;
        assert_ne!(c.getParamValueByString(P::Evolution.id(), garbage.as_mut_ptr(), &mut back), kResultOk);
        assert_eq!(back, -1.0);
        assert_ne!(c.getParamValueByString(P::Evolution.id(), std::ptr::null_mut(), &mut back), kResultOk);
        assert_ne!(c.getParamValueByString(P::Evolution.id(), garbage.as_mut_ptr(), std::ptr::null_mut()), kResultOk);
        assert_ne!(c.getParamValueByString(99, garbage.as_mut_ptr(), &mut back), kResultOk, "an unknown parameter");
        assert_ne!(c.getParamStringByValue(141, 0.5, &mut text), kResultOk, "an unknown parameter");
        // The hidden controller parameters: not patch settings.
        for i in 0..MIDI_PARAM_COUNT {
            let mut info: ParameterInfo = std::mem::zeroed();
            assert_eq!(c.getParameterInfo((PARAM_COUNT as u32 + i) as i32, &mut info), kResultOk);
            assert_eq!(info.id, MIDI_PARAM_BASE + i);
            assert_eq!(info.flags, ParameterInfo_::ParameterFlags_::kIsHidden as i32, "hidden and not automatable");
            assert_eq!(info.stepCount, 0);
            let (channel, kind) = midi_param(info.id).unwrap();
            assert_eq!(midi_param_id(channel, kind), info.id);
            assert!(wstr(&info.title).starts_with(&format!("MIDI Ch {} ", channel + 1)), "{}", wstr(&info.title));
            let rest = if kind == MidiKind::PitchBend { 0.5 } else { 0.0 };
            assert_eq!((info.defaultNormalizedValue, c.getParamNormalized(info.id)), (rest, rest));
        }
        // Their text and conversions: the normalized value itself.
        let bend = midi_param_id(2, MidiKind::PitchBend);
        assert_eq!(c.getParamStringByValue(bend, 0.25, &mut text), kResultOk);
        assert_eq!(wstr(&text), "0.250");
        let mut back = -1.0;
        assert_eq!(c.getParamValueByString(bend, text.as_mut_ptr(), &mut back), kResultOk);
        assert_eq!(back, 0.25);
        assert_eq!((c.normalizedParamToPlain(bend, 0.25), c.plainParamToNormalized(bend, 0.25)), (0.25, 0.25));
        assert_eq!(c.setParamNormalized(bend, 3.0), kResultOk);
        assert_eq!(c.getParamNormalized(bend), 1.0, "clamped to the normalized range");
        assert_ne!(c.setParamNormalized(bend, f64::NAN), kResultOk);
        assert_eq!(c.getParamNormalized(bend), 1.0);
        assert_eq!(c.setParamNormalized(bend, 0.5), kResultOk);
        let mut info: ParameterInfo = std::mem::zeroed();
        assert_ne!(c.getParameterInfo((PARAM_COUNT as u32 + MIDI_PARAM_COUNT) as i32, &mut info), kResultOk);
        assert_ne!(c.getParameterInfo(-1, &mut info), kResultOk);
        assert_ne!(c.getParameterInfo(0, std::ptr::null_mut()), kResultOk);
        assert_eq!(c.getParamNormalized(5), 0.0);
        assert_ne!(c.setParamNormalized(5, 0.5), kResultOk);
        assert_ne!(c.setParamNormalized(MIDI_PARAM_BASE + MIDI_PARAM_COUNT, 0.5), kResultOk);
    }
    assert_eq!(midi_param(999), None);
    assert_eq!(midi_param(MIDI_PARAM_BASE + MIDI_PARAM_COUNT), None);
    assert_eq!(midi_param_id(0, MidiKind::PitchBend), 1000);
    assert_eq!(midi_param_id(15, MidiKind::AllNotesOff), 1079);
    assert_eq!((MIDI_PARAM_BASE, MIDI_PARAM_COUNT), (1000, 80), "the recorded controller-parameter IDs are 1000…1079");
    // The whole map, as recorded in ADR 0001: 1000 + 5·channel + kind.
    for channel in 0..16u8 {
        let base = 1000 + 5 * channel as u32;
        assert_eq!(midi_param_id(channel, MidiKind::PitchBend), base);
        assert_eq!(midi_param_id(channel, MidiKind::Sustain), base + 1);
        assert_eq!(midi_param_id(channel, MidiKind::AllSoundOff), base + 2);
        assert_eq!(midi_param_id(channel, MidiKind::ResetControllers), base + 3);
        assert_eq!(midi_param_id(channel, MidiKind::AllNotesOff), base + 4);
    }
    // No overlap between the two ID ranges, and the hidden parameters are never in a state document.
    assert!(DESCRIPTORS.iter().all(|d| midi_param(d.id.id()).is_none()));
    // SAFETY: plain controller call.
    assert_eq!(unsafe { c.setParamNormalized(midi_param_id(3, MidiKind::PitchBend), 1.0) }, kResultOk);
    let (w, s) = stream(&[]);
    // SAFETY: valid stream for the call.
    assert_eq!(unsafe { c.getState(s.as_ptr()) }, kResultOk);
    let text = String::from_utf8(w.data.borrow().clone()).unwrap();
    assert!(PluginState::from_bytes(text.as_bytes()).is_ok() && !text.contains("MIDI") && !text.contains("1015"));
}

#[test]
fn midi_mapping_assigns_bend_pedal_and_channel_modes_on_every_channel() {
    let module = load_module();
    let p = instantiate(&module);
    let mapping = p.controller.cast::<IMidiMapping>().expect("IMidiMapping");
    // SAFETY: plain queries with a valid out-pointer.
    unsafe {
        for channel in 0..16i16 {
            for (cc, kind) in [
                (ControllerNumbers_::kPitchBend, MidiKind::PitchBend),
                (ControllerNumbers_::kCtrlSustainOnOff, MidiKind::Sustain),
                (ControllerNumbers_::kCtrlAllSoundsOff, MidiKind::AllSoundOff),
                (ControllerNumbers_::kCtrlResetAllCtrlers, MidiKind::ResetControllers),
                (ControllerNumbers_::kCtrlAllNotesOff, MidiKind::AllNotesOff),
            ] {
                let mut id: ParamID = 0;
                assert_eq!(
                    mapping.getMidiControllerAssignment(0, channel, cc as i16, &mut id),
                    kResultTrue,
                    "channel {channel} controller {cc}"
                );
                assert_eq!(id, 1000 + channel as u32 * 5 + kind as u32);
                assert_eq!(midi_param(id), Some((channel as u8, kind)));
            }
            // Controllers the instrument does not implement are not assigned.
            for cc in [1i16, 7, 10, 11, 74, 128 /* aftertouch */, 130] {
                let mut id: ParamID = 4242;
                assert_ne!(mapping.getMidiControllerAssignment(0, channel, cc, &mut id), kResultTrue, "controller {cc}");
                assert_eq!(id, 4242);
            }
        }
        // The numbers VST3 gives these controllers (pinned bindings): CC64, CC120, CC121, CC123 and 129 for pitch bend.
        assert_eq!(
            (
                ControllerNumbers_::kCtrlSustainOnOff,
                ControllerNumbers_::kCtrlAllSoundsOff,
                ControllerNumbers_::kCtrlResetAllCtrlers,
                ControllerNumbers_::kCtrlAllNotesOff,
                ControllerNumbers_::kPitchBend
            ),
            (64, 120, 121, 123, 129)
        );
        let mut id: ParamID = 0;
        assert_ne!(mapping.getMidiControllerAssignment(1, 0, 64, &mut id), kResultTrue, "there is one event bus");
        assert_ne!(mapping.getMidiControllerAssignment(0, 16, 64, &mut id), kResultTrue);
        assert_ne!(mapping.getMidiControllerAssignment(0, -1, 64, &mut id), kResultTrue);
        assert_ne!(mapping.getMidiControllerAssignment(0, 0, 64, std::ptr::null_mut()), kResultTrue);
    }
}

#[test]
fn the_wire_conversion_is_the_schemas_and_survives_the_round_trip() {
    // What travels is the normalized value. For every parameter: the value
    // the adapter stores for a normalized point is the schema's plain value
    // for it, a second trip changes nothing, and the performance's values
    // are within a rounding error of what the timeline asked for.
    for d in DESCRIPTORS.iter() {
        for k in 0..=1000 {
            let n = k as f64 / 1000.0;
            let plain = d.sanitize_normalized(n).unwrap();
            assert!(plain >= d.min && plain <= d.max, "{} {n}", d.key);
            if d.is_stepped() {
                assert_eq!(plain.fract(), 0.0, "{} {n}: a stepped parameter is a whole number", d.key);
            }
            let w = wire(d.id, plain);
            assert!((w - plain).abs() <= 1e-12 * (d.max - d.min).abs().max(1.0), "{} {n}: {plain} became {w}", d.key);
        }
        for plain in [d.min, d.max] {
            assert_eq!(wire(d.id, plain), plain, "{}: the ends of the range are exact on the wire", d.key);
            assert_eq!(d.sanitize_normalized(d.to_normalized(plain)), Some(plain), "{}", d.key);
        }
        // A default comes back from its normalized form exactly where the mapping is linear or
        // stepped, and within a rounding error where it is logarithmic (0.7 s returns as
        // 0.7000000000000001 s, 1000 ms as 999.9999999999989 ms): a host that sends
        // `defaultNormalizedValue` sets that value. The tolerance is one part in 10^12.
        let default = d.sanitize_normalized(d.default_normalized()).unwrap();
        if d.mapping == mor_core::params::Mapping::Log {
            assert!((default - d.default).abs() <= 1e-12 * d.default, "{}: {default}", d.key);
        } else {
            assert_eq!(default, d.default, "{}", d.key);
        }
    }
    let mut original = performance();
    let mut converted = canonical(&mut performance());
    let (mut a, mut b): (Vec<_>, Vec<_>) = (original.events().to_vec(), converted.events().to_vec());
    assert_eq!(a.len(), b.len());
    let key = |e: &(u64, EventKind)| (e.0, rank(&e.1));
    a.sort_by_key(key);
    b.sort_by_key(key);
    let mut automation = 0;
    for (x, y) in a.iter().zip(b.iter()) {
        match (x.1, y.1) {
            (EventKind::Param { id, plain }, EventKind::Param { id: other, plain: on_the_wire }) => {
                assert_eq!((x.0, id), (y.0, other));
                let d = id.desc();
                let asked = d.sanitize_plain(plain).unwrap();
                assert!((on_the_wire - asked).abs() <= 1e-12 * (d.max - d.min).abs().max(1.0), "{}: {asked} became {on_the_wire}", d.key);
                automation += 1;
            }
            (p, q) => assert_eq!((x.0, p), (y.0, q), "notes and controllers are not converted"),
        }
    }
    assert!(automation > 3_000, "{automation} automation points");
}

#[test]
fn notes_automation_and_mapped_controllers_match_the_engine_for_any_block_size() {
    let module = load_module();
    let frames = 24_000;
    let mut timeline = canonical(&mut performance());
    for (rate, partitions) in [
        (32_000.0, vec![&[512usize][..]]),
        (44_100.0, vec![&[64usize][..], &[127], &[1, 5, 64, 3, 480, 2, 31, 1000]]),
        (48_000.0, vec![&[7usize][..], &[64], &[256], &[511], &[1024], &[8192], &[1, 5, 64, 3, 480, 2, 31, 1000]]),
        (88_200.0, vec![&[441usize][..]]),
        (96_000.0, vec![&[256usize][..], &[1024], &[17, 4096]]),
        (192_000.0, vec![&[2048usize][..]]),
    ] {
        let (expected, log) = render(&quick(), rate, &mut timeline, frames, &[64]);
        assert!(expected.peak() > 0.03, "{rate}: the performance is audible ({})", expected.peak());
        assert_eq!((log.last.solver_faults, log.last.readout_faults, log.last.voice_faults, log.last.output_faults), (0, 0, 0, 0));
        assert_eq!((log.last.rejected_calls, log.last.malformed_events, log.last.steals), (0, 0, 0));
        // The performance is what it says: the field ticked, was reseeded and took injections,
        // and the three engines sounded together at some point.
        assert!(log.last.ticks as f64 >= (frames as f64 * 60.0 / rate).floor() && log.last.model_time > 0.0, "{rate}: {:?}", log.last);
        assert!(log.meters.iter().any(|m| m.scan_voices > 0 && m.spectrum_voices > 0 && m.colony_voices > 0), "{rate}: all three engines");
        assert!(log.meters.iter().any(|m| m.field_flags & field_flags::FROZEN != 0), "{rate}: the field was frozen for a while");
        for blocks in partitions {
            let p = instantiate(&module);
            assert_eq!(set_component_state(&p, &quick()), kResultOk);
            assert_eq!(activate(&p, rate, 8192), kResultOk);
            let (out, flags) = run(&p.processor, &mut timeline, frames, blocks);
            assert!(
                out.bit_equal(&expected),
                "{rate} Hz, blocks {blocks:?}: the VST3 module is not bit-identical to the engine (difference {:?})",
                out.difference(&expected)
            );
            assert!(flags.contains(&0), "sounding blocks are not flagged silent");
            deactivate(&p);
        }
    }
    // Single-sample blocks.
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &quick()), kResultOk);
    assert_eq!(activate(&p, FS, 64), kResultOk);
    let (expected, _) = render(&quick(), FS, &mut timeline, 6_000, &[64]);
    let (out, _) = run(&p.processor, &mut timeline, 6_000, &[1]);
    assert!(out.bit_equal(&expected));
    deactivate(&p);
}

/// Renders `timeline` through a fresh instance of the loaded module with `patch`.
fn through_the_module(
    module: &Module,
    patch: &ParamValues,
    timeline: &mut Timeline,
    frames: usize,
    blocks: &[usize],
) -> (Stereo, Vec<u64>) {
    let p = instantiate(module);
    assert_eq!(set_component_state(&p, patch), kResultOk);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    let result = run(&p.processor, timeline, frames, blocks);
    deactivate(&p);
    result
}

#[test]
fn each_engine_plays_the_evolving_field_exactly_as_the_core_does() {
    // One and a half seconds per engine (90 field ticks), no pitch anchor:
    // everything heard is read from the field. Two keys, the second after the
    // field has grown and taken the first key's injection.
    let module = load_module();
    let frames = 72_000;
    let mut outputs = Vec::new();
    for mode in 0..3 {
        let patch = ParamValues::default().with(P::Mode, mode as f64).with(P::Anchor, 0.0).with(P::Release, 300.0);
        let mut t = Timeline::new();
        t.note_id(0, 20_000, 0, 57, 1, 1.0).note_id(36_000, 30_000, 0, 64, 2, 0.8);
        let (want, log) = render(&patch, FS, &mut t, frames, &[64]);
        assert!(want.peak() > 0.005, "engine {mode}: the field alone is audible ({})", want.peak());
        assert_eq!((log.last.ticks, log.last.solver_faults, log.last.readout_faults), (90, 0, 0), "engine {mode}");
        for blocks in [&[512usize][..], &[1, 799, 800, 801, 3]] {
            let (got, flags) = through_the_module(&module, &patch, &mut t, frames, blocks);
            assert!(got.bit_equal(&want), "engine {mode}, blocks {blocks:?}: {:?}", got.difference(&want));
            assert!(flags.contains(&0));
        }
        // The field is what is heard: with the chemistry stopped the same notes sound different.
        let (still, _) = through_the_module(&module, &patch.with(P::Evolution, 0.0), &mut t, frames, &[512]);
        assert!(!still.bit_equal(&want), "engine {mode}: the evolving field is not audible through the ABI");
        // And the first key's injection is part of the field the second key plays.
        let mut alone = Timeline::new();
        alone.note_id(36_000, 30_000, 0, 64, 2, 0.8);
        let (second_alone, _) = through_the_module(&module, &patch, &mut alone, frames, &[512]);
        let tail = |s: &Stereo| Stereo { l: s.l[36_000..].to_vec(), r: s.r[36_000..].to_vec() };
        let first_released =
            want.l[20_000 + 14_400 + 64..36_000].iter().chain(want.r[20_000 + 14_400 + 64..36_000].iter()).all(|v| v.to_bits() == 0);
        assert!(first_released, "engine {mode}: the first note has ended before the second starts");
        assert!(!tail(&second_alone).bit_equal(&tail(&want)), "engine {mode}: an earlier note leaves no trace in the field");
        outputs.push(want);
    }
    assert!(!outputs[0].bit_equal(&outputs[1]) && !outputs[1].bit_equal(&outputs[2]) && !outputs[0].bit_equal(&outputs[2]));
}

#[test]
fn seed_freeze_and_reset_by_activation_follow_the_core_timeline() {
    let module = load_module();
    let patch = ParamValues::default().with(P::Anchor, 0.0).with(P::Release, 100.0);
    let frames = 48_000;
    let note = |t: &mut Timeline| {
        t.note_id(100, 20_000, 0, 60, 1, 1.0).note_id(26_000, 15_000, 0, 67, 2, 1.0);
    };
    // A new seed mid-stream: the field starts over from it on the next tick.
    let mut reseeded = Timeline::new();
    note(&mut reseeded);
    reseeded.param(12_345, P::Seed, 4_242.0);
    let mut reseeded = canonical(&mut reseeded);
    let (want, log) = render(&patch, FS, &mut reseeded, frames, &[64]);
    let (got, _) = through_the_module(&module, &patch, &mut reseeded, frames, &[333]);
    assert!(got.bit_equal(&want) && got.peak() > 0.005, "a Seed change: {:?}", got.difference(&want));
    assert_eq!(log.last.solver_faults, 0);
    let mut plain = Timeline::new();
    note(&mut plain);
    let (unchanged, _) = through_the_module(&module, &patch, &mut plain, frames, &[333]);
    assert!(unchanged.l[..12_345] == got.l[..12_345], "before the change the two are the same performance");
    assert!(!unchanged.bit_equal(&got), "the new seed is audible");
    // The same seed again is not a change: nothing restarts (TDD §7).
    let mut same = Timeline::new();
    note(&mut same);
    same.param(12_345, P::Seed, 2_026.0);
    let (same_seed, _) = through_the_module(&module, &patch, &mut canonical(&mut same), frames, &[333]);
    assert!(same_seed.bit_equal(&unchanged), "setting the seed it already has reseeded the field");

    // Freeze: the chemistry stops and notes stop injecting; unfreezing goes on from there.
    let mut frozen = Timeline::new();
    note(&mut frozen);
    frozen.param(6_000, P::Freeze, 1.0).param(30_000, P::Freeze, 0.0);
    let mut frozen = canonical(&mut frozen);
    let (want, log) = render(&patch, FS, &mut frozen, frames, &[64]);
    let (got, _) = through_the_module(&module, &patch, &mut frozen, frames, &[256]);
    assert!(got.bit_equal(&want), "Freeze: {:?}", got.difference(&want));
    assert!(!got.bit_equal(&unchanged), "Freeze is audible");
    assert!(log.meters.iter().any(|m| m.field_flags & field_flags::FROZEN != 0) && log.last.field_flags & field_flags::FROZEN == 0);

    // Deactivating and activating is the host's reset: the field starts over from the seed, and
    // the same performance is the same audio again. (Without the reset it would go on evolving.)
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &patch), kResultOk);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    let (first, _) = run(&p.processor, &mut plain, frames, &[512]);
    let (carried_on, _) = run(&p.processor, &mut plain, frames, &[512]);
    deactivate(&p);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    let (again, _) = run(&p.processor, &mut plain, frames, &[512]);
    deactivate(&p);
    assert!(first.bit_equal(&unchanged) && again.bit_equal(&first), "activation did not start the field over");
    assert!(!carried_on.bit_equal(&first), "without a reset the field keeps what the performance did to it");
}

/// Renders two 1024-frame blocks: `first` then `second`, through a fresh
/// instance with the `quick` patch. Returns the second block.
fn two_blocks(module: &Module, first: &BlockInput, second: &BlockInput) -> Stereo {
    let p = instantiate(module);
    assert_eq!(set_component_state(&p, &quick()), kResultOk);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    let mut scratch = Stereo::silence(1024);
    assert_eq!(process_block(&p.processor, first, &mut scratch.l, &mut scratch.r).0, kResultOk);
    let mut got = Stereo::silence(1024);
    assert_eq!(process_block(&p.processor, second, &mut got.l, &mut got.r).0, kResultOk);
    deactivate(&p);
    got
}

/// The second 1024 frames of the engine playing `events` (absolute frames, in the order given).
fn engine_second_block(events: &[(u64, EventKind)]) -> Stereo {
    let mut t = Timeline::new();
    for (at, kind) in events {
        t.at(*at, *kind);
    }
    let (all, log) = render(&quick(), FS, &mut t, 2048, &[1024]);
    assert_eq!(log.last.rejected_calls, 0);
    Stereo { l: all.l[1024..].to_vec(), r: all.r[1024..].to_vec() }
}

#[test]
fn the_tie_order_between_queues_and_the_event_list_is_the_documented_one() {
    let module = load_module();
    let n = |id: P, plain: f64| id.desc().to_normalized(plain);
    let param = |id: P, plain: f64| EventKind::Param { id, plain: wire(id, plain) };
    let mut first = BlockInput::default();
    first.events.push(note_on_event(0, 0, 60, 1, 1.0));
    let start = (0u64, native_on(0, 60, 1, 1.0));

    // 1. Parameters and controllers before notes. At one sample: a pedal, a
    // note-off, a note-on and an attack change, delivered by the host as
    // events first and queues after. The note-off must find the pedal down,
    // and the note-on must read the attack set at this same sample.
    let mut tie = BlockInput::default();
    tie.events.push(note_off_event(500, 0, 60, 1)); // listed first, applied last: the pedal holds it
    tie.events.push(note_on_event(500, 0, 72, 2, 1.0)); // reads the attack set at this same sample
    tie.points.push((midi_param_id(0, MidiKind::Sustain), 500, 1.0));
    tie.points.push((P::Attack.id(), 500, n(P::Attack, 500.0)));
    let got = two_blocks(&module, &first, &tie);
    let want = engine_second_block(&[
        start,
        (1524, param(P::Attack, 500.0)),
        (1524, EventKind::Sustain { channel: 0, down: true }),
        (1524, native_off(0, 60, 1)),
        (1524, native_on(0, 72, 2, 1.0)),
    ]);
    assert!(got.bit_equal(&want), "ties were applied in another order");
    // And it matters: notes before parameters and controllers gives different audio.
    let notes_first = engine_second_block(&[
        start,
        (1524, native_off(0, 60, 1)),
        (1524, native_on(0, 72, 2, 1.0)),
        (1524, EventKind::Sustain { channel: 0, down: true }),
        (1524, param(P::Attack, 500.0)),
    ]);
    assert!(!notes_first.bit_equal(&want), "the test's tie would not distinguish the orders");
    // So does each half alone: the parameter after the note-on, or the pedal after the note-off.
    let param_last = engine_second_block(&[
        start,
        (1524, EventKind::Sustain { channel: 0, down: true }),
        (1524, native_off(0, 60, 1)),
        (1524, native_on(0, 72, 2, 1.0)),
        (1524, param(P::Attack, 500.0)),
    ]);
    assert!(!param_last.bit_equal(&want), "a parameter applied after the note at its offset is heard");

    // 2. Patch parameters before controllers: at one sample the release time
    // changes and the pedal comes up. The pedal-held note must release with
    // the *new* time, although the host lists the controller queue first.
    let mut setup = BlockInput::default();
    setup.events.push(note_on_event(0, 0, 60, 1, 1.0));
    setup.points.push((midi_param_id(0, MidiKind::Sustain), 10, 1.0));
    setup.events.push(note_off_event(20, 0, 60, 1)); // held by the pedal
    let mut tie = BlockInput::default();
    tie.points.push((midi_param_id(0, MidiKind::Sustain), 100, 0.0)); // listed first, applied second
    tie.points.push((P::Release.id(), 100, n(P::Release, 500.0)));
    let got = two_blocks(&module, &setup, &tie);
    let held = [start, (10, EventKind::Sustain { channel: 0, down: true }), (20, native_off(0, 60, 1))];
    let (release, pedal_up) = ((1124, param(P::Release, 500.0)), (1124, EventKind::Sustain { channel: 0, down: false }));
    let param_first = engine_second_block(&[held[0], held[1], held[2], release, pedal_up]);
    let controller_first = engine_second_block(&[held[0], held[1], held[2], pedal_up, release]);
    assert!(!param_first.bit_equal(&controller_first), "the two orders must differ for this to be a test");
    assert!(got.bit_equal(&param_first), "parameters are applied before controllers at one sample");

    // 3. Controllers in ascending controller-parameter ID: the pedal (…+1)
    // before All Notes Off (…+4), although the host lists them the other way
    // round. All Notes Off then lifts the pedal it finds down, and the note
    // that follows is released by its note-off instead of being held.
    let mut tie = BlockInput::default();
    tie.points.push((midi_param_id(0, MidiKind::AllNotesOff), 100, 1.0));
    tie.points.push((midi_param_id(0, MidiKind::Sustain), 100, 1.0));
    tie.events.push(note_on_event(300, 0, 64, 2, 1.0));
    tie.events.push(note_off_event(400, 0, 64, 2));
    let got = two_blocks(&module, &first, &tie);
    let (pedal, all_off) = ((1124, EventKind::Sustain { channel: 0, down: true }), (1124, EventKind::AllNotesOff { channel: 0 }));
    let after = [(1324, native_on(0, 64, 2, 1.0)), (1424, native_off(0, 64, 2))];
    let ascending = engine_second_block(&[start, pedal, all_off, after[0], after[1]]);
    let descending = engine_second_block(&[start, all_off, pedal, after[0], after[1]]);
    assert!(!ascending.bit_equal(&descending), "the two orders must differ for this to be a test");
    assert!(got.bit_equal(&ascending), "controllers are applied in ascending controller-parameter ID");

    // 4. Points of one queue at one offset keep their queue order: the last one stands.
    let mut tie = BlockInput::default();
    tie.points.push((P::Mode.id(), 500, n(P::Mode, 2.0)));
    tie.points.push((P::Mode.id(), 500, n(P::Mode, 0.0)));
    tie.events.push(note_on_event(500, 0, 72, 2, 1.0));
    let got = two_blocks(&module, &first, &tie);
    let scan = engine_second_block(&[start, (1524, param(P::Mode, 2.0)), (1524, param(P::Mode, 0.0)), (1524, native_on(0, 72, 2, 1.0))]);
    let colony = engine_second_block(&[start, (1524, param(P::Mode, 0.0)), (1524, param(P::Mode, 2.0)), (1524, native_on(0, 72, 2, 1.0))]);
    assert!(!scan.bit_equal(&colony));
    assert!(got.bit_equal(&scan), "two points of one parameter at one offset: the later one in the queue stands");

    // 4b. The same rule decides which field a note meets: Seed (ID 107) is applied before the
    // note-on at its offset, so the note's injection goes into the new field and survives the
    // reseed at the next tick; a seed applied after the note would discard that injection.
    let mut tie = BlockInput::default();
    tie.events.push(note_on_event(100, 0, 72, 2, 1.0)); // listed first
    tie.points.push((P::Seed.id(), 100, n(P::Seed, 31.0)));
    let third = |module: &Module| -> Stereo {
        let p = instantiate(module);
        assert_eq!(set_component_state(&p, &quick().with(P::Anchor, 0.0)), kResultOk);
        assert_eq!(activate(&p, FS, 1024), kResultOk);
        let mut out = Stereo::silence(3 * 1024);
        let (a, rest) = out.l.split_at_mut(1024);
        let (ar, rest_r) = out.r.split_at_mut(1024);
        assert_eq!(process_block(&p.processor, &tie, a, ar).0, kResultOk);
        assert_eq!(process_block(&p.processor, &BlockInput::default(), rest, rest_r).0, kResultOk);
        deactivate(&p);
        out
    };
    let engine_three = |events: &[(u64, EventKind)]| -> Stereo {
        let mut t = Timeline::new();
        for (at, kind) in events {
            t.at(*at, *kind);
        }
        render(&quick().with(P::Anchor, 0.0), FS, &mut t, 3 * 1024, &[1024]).0
    };
    let seed_first = engine_three(&[(100, param(P::Seed, 31.0)), (100, native_on(0, 72, 2, 1.0))]);
    let note_first = engine_three(&[(100, native_on(0, 72, 2, 1.0)), (100, param(P::Seed, 31.0))]);
    assert!(!seed_first.bit_equal(&note_first), "the two orders must differ for this to be a test");
    assert!(third(&module).bit_equal(&seed_first), "a Seed change and a note at one sample: the seed first, then the note's injection");

    // 5. Unsorted entries of the event list are put in time order too.
    let mut scrambled = BlockInput::default();
    scrambled.events.push(note_off_event(900, 0, 62, 5));
    scrambled.events.push(note_on_event(100, 0, 62, 5, 1.0));
    let got = two_blocks(&module, &BlockInput::default(), &scrambled);
    let want = engine_second_block(&[(1124, native_on(0, 62, 5, 1.0)), (1924, native_off(0, 62, 5))]);
    assert!(got.bit_equal(&want) && got.peak() > 0.0, "an out-of-order event list must still be applied in time order");
}

/// A named patch.
struct Named<'a> {
    name: &'a str,
    values: ParamValues,
}

impl Named<'_> {
    fn values(&self) -> ParamValues {
        self.values
    }
}

/// Patches for the state tests: every factory patch, the defaults, every
/// parameter at its lowest and at its highest value, and two patches with
/// every parameter away from its default (values that need all the digits a
/// double has, and whole numbers where the parameter is stepped).
fn patches() -> Vec<(String, ParamValues)> {
    let mut all: Vec<(String, ParamValues)> = FACTORY.iter().map(|f| (format!("factory patch {}", f.name), f.values())).collect();
    all.push(("defaults".into(), ParamValues::default()));
    all.push(("every minimum".into(), ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].min))));
    all.push(("every maximum".into(), ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].max))));
    for (name, seed) in [("scattered A", 11u64), ("scattered B", 12)] {
        let mut rng = Rng(seed);
        let values = ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].sanitize_normalized(rng.unit()).unwrap()));
        all.push((name.into(), values));
    }
    for (_, values) in all.iter() {
        assert!(values.is_valid());
    }
    all
}

/// A patch that differs from the defaults in every kind of parameter:
/// another engine, another seed, a frozen-off field with other chemistry,
/// another scan path, other envelope times and levels.
fn other_patch() -> ParamValues {
    ParamValues::default()
        .with(P::Mode, 2.0)
        .with(P::Feed, 0.03)
        .with(P::Kill, 0.057)
        .with(P::Evolution, 300.0)
        .with(P::Seed, 4_242.0)
        .with(P::InjectRadius, 6.0)
        .with(P::ScanPath, 2.0)
        .with(P::Width, 1.0)
        .with(P::Anchor, 0.0)
        .with(P::ColonyDecay, 1.25)
        .with(P::Attack, 5.0)
        .with(P::Release, 250.0)
        .with(P::OutputDb, 0.0)
}

#[test]
fn an_offset_equal_to_the_block_length_is_the_next_calls_first_sample() {
    // The engine admits an event stamped with the block's length: it is
    // applied after the call's last frame, exactly where it would be as
    // offset 0 of the next call. One past that is outside the block.
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &quick()), kResultOk);
    assert_eq!(activate(&p, FS, 512), kResultOk);
    let attack = P::Attack.desc().to_normalized(300.0);
    let stored_attack = P::Attack.desc().sanitize_normalized(attack).unwrap();
    let mut end = BlockInput::default();
    end.events.push(note_on_event(512, 0, 60, 1, 1.0));
    end.points.push((midi_param_id(0, MidiKind::PitchBend), 512, 1.0));
    end.points.push((P::Attack.id(), 512, attack));
    let mut out = Stereo::silence(1024);
    let (first_l, second_l) = out.l.split_at_mut(512);
    let (first_r, second_r) = out.r.split_at_mut(512);
    assert_eq!(process_block(&p.processor, &end, first_l, first_r), (kResultOk, 0b11), "nothing sounds before the call's end");
    assert_eq!(saved(&p).get(P::Attack), stored_attack, "the point at the block's length was admitted and applied");
    // SAFETY: plain query.
    assert_eq!(unsafe { p.processor.getTailSamples() }, kInfiniteTail, "and so was the note-on: a key is held");
    assert_eq!(process_block(&p.processor, &BlockInput::default(), second_l, second_r), (kResultOk, 0));
    deactivate(&p);
    let mut t = Timeline::new();
    t.at(512, EventKind::Param { id: P::Attack, plain: stored_attack });
    t.at(512, EventKind::PitchBend { channel: 0, value: 1.0 });
    t.at(512, native_on(0, 60, 1, 1.0));
    let (want, _) = render(&quick(), FS, &mut t, 1_024, &[512]);
    assert!(out.bit_equal(&want) && out.peak() > 0.0, "{:?}", out.difference(&want));
    // The tie order holds there too: the note read the attack set at its own sample.
    let mut late_attack = Timeline::new();
    late_attack.at(512, native_on(0, 60, 1, 1.0));
    late_attack.at(512, EventKind::PitchBend { channel: 0, value: 1.0 });
    late_attack.at(512, EventKind::Param { id: P::Attack, plain: stored_attack });
    assert!(!render(&quick(), FS, &mut late_attack, 1_024, &[512]).0.bit_equal(&want));
}

fn component_state(p: &Plugin) -> Vec<u8> {
    let (w, s) = stream(&[]);
    // SAFETY: valid stream for the call.
    assert_eq!(unsafe { p.component.getState(s.as_ptr()) }, kResultOk);
    let bytes = w.data.borrow().clone();
    bytes
}

fn saved(p: &Plugin) -> ParamValues {
    PluginState::from_bytes(&component_state(p)).expect("the component writes a valid document").params
}

fn controller_values(p: &Plugin) -> ParamValues {
    // SAFETY: plain queries.
    ParamValues(std::array::from_fn(|i| unsafe {
        let id = DESCRIPTORS[i].id.id();
        p.controller.normalizedParamToPlain(id, p.controller.getParamNormalized(id))
    }))
}

#[test]
fn state_is_the_core_document_in_both_streams_and_rejections_change_nothing() {
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(component_state(&p), PluginState::default().to_bytes(), "component state bytes are the core state document");
    assert!(String::from_utf8(component_state(&p)).unwrap().contains("\"kind\": \"morphogenesis-state\""));
    // The same bytes a CLAP instance saves: one format for both plugin formats.
    for (name, values) in patches() {
        let preset = Named { name: &name, values };
        let doc = PluginState::new(preset.values()).to_bytes();
        assert_eq!(set_component_state(&p, &preset.values()), kResultOk, "{}", preset.name);
        assert_eq!(component_state(&p), doc, "{}: component state does not round-trip bit for bit", preset.name);
        // Host hand-off: the component's state goes to the controller.
        let (_w, s) = stream(&doc);
        // SAFETY: valid stream for the call.
        assert_eq!(unsafe { p.controller.setComponentState(s.as_ptr()) }, kResultOk);
        let shown = controller_values(&p);
        for d in DESCRIPTORS.iter() {
            let (got, want) = (shown.get(d.id), preset.values().get(d.id));
            assert!(
                (got - want).abs() <= 1e-12 * want.abs().max(1.0),
                "{} {}: controller shows {got}, state has {want}",
                preset.name,
                d.key
            );
        }
        // The controller's own stream is the same document.
        let (w, s) = stream(&[]);
        // SAFETY: valid stream for the call.
        assert_eq!(unsafe { p.controller.getState(s.as_ptr()) }, kResultOk);
        assert_eq!(*w.data.borrow(), doc, "{}: controller state bytes", preset.name);
        let (_w, s) = stream(&doc);
        // SAFETY: valid stream for the call.
        assert_eq!(unsafe { p.controller.setState(s.as_ptr()) }, kResultOk);
    }
    // Rejections on every entry point: nothing changes.
    let good = component_state(&p);
    let shown = controller_values(&p);
    let text = String::from_utf8(good.clone()).unwrap();
    let mut oversized = good.clone();
    oversized.resize(64 * 1024 + 1, b' ');
    let replaced = |from: &str, to: &str| {
        assert!(text.contains(from), "the test's edit `{from}` does not apply");
        text.replacen(from, to, 1).into_bytes()
    };
    let bad: Vec<Vec<u8>> = vec![
        Vec::new(),
        b"not json".to_vec(),
        good[..good.len() - 9].to_vec(),
        oversized,
        replaced("\"version\": 3", "\"version\": 4"),
        replaced("\"version\": 3", "\"version\": 0"),
        replaced("\"version\": 3", "\"version\": \"1\""),
        replaced("morphogenesis-state", "attractor-state"),
        replaced("morphogenesis-state", "mandelbrot-state"),
        replaced("morphogenesis-state", "morphogenesis-preset"),
        replaced("\"width\"", "\"spread\""),
        replaced("\"params\": {", "\"params\": {\n    \"extra\": 1,"),
        replaced("\"output_db\": ", "\"output_db\": 1e9, \"output_db\": "),
        replaced("\"output_db\": ", "\"output_db\": 60"),
        replaced("\"mode\": ", "\"mode\": 0.5, \"was\": "),
        replaced("\"mode\": ", "\"mode\": 3, \"was\": "),
        replaced("\"freeze\": ", "\"freeze\": true, \"was\": "),
        replaced("\"seed\": ", "\"seed\": 65536, \"was\": "),
        replaced("\"seed\": ", "\"seed\": -1, \"was\": "),
        replaced("\"inject_radius\": ", "\"inject_radius\": 4.5, \"was\": "),
        replaced("\"scan_path\": ", "\"scan_path\": 1.25, \"was\": "),
        replaced("\"evolution\": ", "\"evolution\": null, \"was\": "),
        replaced("\"evolution\": ", "\"evolution\": 480.5, \"was\": "),
        replaced("\"feed\": ", "\"feed\": 1e999, \"was\": "),
        text.lines().filter(|l| !l.contains("\"kill\"")).collect::<Vec<_>>().join("\n").into_bytes(),
        [good.as_slice(), b"{}"].concat(),
    ];
    for (i, doc) in bad.iter().enumerate() {
        assert!(PluginState::from_bytes(doc).is_err(), "bad document {i} is not bad");
        for target in 0..3 {
            let (_w, s) = stream(doc);
            // SAFETY: valid stream for each call.
            let r = unsafe {
                match target {
                    0 => p.component.setState(s.as_ptr()),
                    1 => p.controller.setComponentState(s.as_ptr()),
                    _ => p.controller.setState(s.as_ptr()),
                }
            };
            assert_ne!(r, kResultOk, "bad document {i} accepted by entry point {target}");
        }
        assert_eq!(component_state(&p), good, "bad document {i} changed the component");
        assert_eq!(controller_values(&p), shown, "bad document {i} changed the controller");
    }
    // SAFETY: null streams are refused, not dereferenced.
    unsafe {
        assert_ne!(p.component.setState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.component.getState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.controller.setComponentState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.controller.setState(std::ptr::null_mut()), kResultOk);
        assert_ne!(p.controller.getState(std::ptr::null_mut()), kResultOk);
    }
}

#[test]
fn a_controller_without_a_processor_is_a_complete_parameter_store() {
    let module = load_module();
    let controller = create::<IEditController>(&module.factory, &CONTROLLER_CID).expect("a controller on its own");
    let patch = other_patch();
    // SAFETY: plain controller calls with valid arguments; no component exists.
    unsafe {
        assert_eq!(controller.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.getParameterCount() as usize, PARAM_COUNT + MIDI_PARAM_COUNT as usize);
        let (_w, s) = stream(&PluginState::new(patch).to_bytes());
        assert_eq!(controller.setComponentState(s.as_ptr()), kResultOk);
        for d in DESCRIPTORS.iter() {
            let shown = controller.normalizedParamToPlain(d.id.id(), controller.getParamNormalized(d.id.id()));
            assert!((shown - patch.get(d.id)).abs() <= 1e-12 * patch.get(d.id).abs().max(1.0), "{}", d.key);
        }
        let (w, s) = stream(&[]);
        assert_eq!(controller.getState(s.as_ptr()), kResultOk);
        assert_eq!(*w.data.borrow(), PluginState::new(patch).to_bytes());
        assert_eq!(controller.setParamNormalized(P::Width.id(), 0.0), kResultOk);
        assert_eq!(controller.getParamNormalized(P::Width.id()), 0.0);
        assert!(controller.cast::<IMidiMapping>().is_some() && controller.cast::<IConnectionPoint>().is_some());
        assert!(controller.cast::<IAudioProcessor>().is_none() && controller.cast::<IComponent>().is_none());
        // No note expression and no MPE mapping is advertised (TDD §6).
        assert!(controller.cast::<INoteExpressionController>().is_none());
        assert!(controller.cast::<INoteExpressionPhysicalUIMapping>().is_none());
        assert_eq!(controller.setComponentHandler(std::ptr::null_mut()), kResultOk);
        assert_eq!(controller.terminate(), kResultOk);
    }
    // And its editor port says honestly that there is no telemetry path.
    let alone = ComWrapper::new(morphogenesis_vst3::Controller::new());
    let port = morphogenesis_vst3::editor_port(alone.shared());
    assert!(port.meter().is_none() && port.telemetry().is_none());
    port.panic(); // nothing to reach; must not fail
    assert_eq!(port.param(P::Evolution), 180.0);
    assert_eq!(port.param(P::Seed), 2_026.0);
}

#[test]
fn a_state_set_while_playing_replaces_the_patch_at_the_next_call_without_cutting_notes() {
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut held = Timeline::new();
    held.at(0, native_on(0, 60, 7, 1.0));
    let (playing, _) = run(&p.processor, &mut held, 4_096, &[256]);
    assert!(playing.peak() > 0.01);
    // A Colony patch from another seed, louder, with other continuous controls.
    let restored = other_patch();
    assert!(restored.mode() != ParamValues::default().mode() && restored.seed() != ParamValues::default().seed());
    assert_eq!(set_component_state(&p, &restored), kResultOk);
    assert_eq!(component_state(&p), PluginState::new(restored).to_bytes(), "a saved state is the restored patch at once");
    let mut none = Timeline::new();
    let (after, flags) = run(&p.processor, &mut none, 2_048, &[256]);
    let mut next = Timeline::new();
    next.at(0, native_on(0, 69, 9, 1.0));
    let (new_note, _) = run(&p.processor, &mut next, 2_048, &[256]);

    // The engine doing the same: the held note keeps its engine (Scan), its
    // phase and its envelope, the continuous controls glide, the field is
    // written anew from the restored seed on the next tick, and the next
    // note is a Colony voice.
    let mut e = engine(FS, &ParamValues::default());
    let (want_playing, _) = render_into(&mut e, &mut held, 4_096, &[256]);
    e.restore(&restored);
    assert!(e.reseed_pending());
    let (want_after, _) = render_into(&mut e, &mut none, 2_048, &[256]);
    assert!(!e.reseed_pending() && e.field().seed() == 4_242, "the restore re-created the field from the restored seed");
    let (want_new, log) = render_into(&mut e, &mut next, 2_048, &[256]);
    assert!(playing.bit_equal(&want_playing));
    assert!(after.bit_equal(&want_after), "the restore is the engine's restore at the call boundary: {:?}", after.difference(&want_after));
    assert!(new_note.bit_equal(&want_new));
    assert_eq!((log.last.voices, log.last.scan_voices, log.last.colony_voices), (2, 1, 1), "the held note was not cut and kept its engine");
    assert!(flags.iter().all(|f| *f == 0), "no silent block: nothing was cut");
    // Without the restore the audio is different (the restore is audible).
    let mut plain = engine(FS, &ParamValues::default());
    render_into(&mut plain, &mut held, 4_096, &[256]);
    assert!(!render_into(&mut plain, &mut none, 2_048, &[256]).0.bit_equal(&after));
    deactivate(&p);
    assert_eq!(component_state(&p), PluginState::new(restored).to_bytes());
}

#[test]
fn loading_the_patch_it_already_has_still_starts_the_field_over() {
    // A state is a recipe, not a snapshot (TDD §9): a load re-creates the
    // field from the seed on the next tick even when no value changes. One
    // second in, with a note held and its injection grown into the field, the
    // same document is set again.
    let module = load_module();
    let patch = ParamValues::default().with(P::Anchor, 0.0);
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &patch), kResultOk);
    assert_eq!(activate(&p, FS, 512), kResultOk);
    let mut held = Timeline::new();
    held.at(0, native_on(0, 57, 1, 1.0));
    let (before, _) = run(&p.processor, &mut held, 48_000, &[512]);
    assert_eq!(set_component_state(&p, &patch), kResultOk);
    assert_eq!(saved(&p), patch);
    let (after, flags) = run(&p.processor, &mut Timeline::new(), 24_000, &[512]);
    deactivate(&p);

    let mut e = engine(FS, &patch);
    let (want_before, _) = render_into(&mut e, &mut held, 48_000, &[512]);
    let model_time = e.field().model_time();
    e.restore(&patch);
    let (want_after, log) = render_into(&mut e, &mut Timeline::new(), 24_000, &[512]);
    assert!(before.bit_equal(&want_before) && after.bit_equal(&want_after), "{:?}", after.difference(&want_after));
    assert!(
        model_time > 100.0 && e.field().model_time() < model_time,
        "the field's own time started over: {model_time} then {}",
        e.field().model_time()
    );
    assert_eq!(log.last.voices, 1, "the held note plays on");
    assert!(flags.iter().all(|f| *f == 0) && after.peak() > 0.005);
    // An engine that was not handed the state goes on with the grown field, and sounds different.
    let mut carried = engine(FS, &patch);
    render_into(&mut carried, &mut held, 48_000, &[512]);
    let (carried_on, _) = render_into(&mut carried, &mut Timeline::new(), 24_000, &[512]);
    assert!(!carried_on.bit_equal(&after), "the load did not start the field over");
}

/// A core engine driven call for call like the processor under test: a
/// state set from the UI thread is taken at the start of the next call,
/// before that call's automation.
struct Mirror {
    engine: Engine,
    pending: Option<ParamValues>,
}

impl Mirror {
    /// One 256-frame call with automation points at offset 0 (normalized, as the host sends them).
    fn call(&mut self, points: &[(P, f64)], note: Option<EventKind>) -> Stereo {
        if let Some(values) = self.pending.take() {
            self.engine.restore(&values);
        }
        let mut sorted = points.to_vec();
        sorted.sort_by_key(|(id, _)| id.id());
        let mut events = EventBuffer::new();
        for (id, normalized) in sorted {
            events.push(0, EventKind::Param { id, plain: id.desc().sanitize_normalized(normalized).unwrap() });
        }
        if let Some(note) = note {
            events.push(0, note);
        }
        let mut out = Stereo::silence(256);
        assert!(!self.engine.process(&events, &mut out.l, &mut out.r).rejected);
        out
    }
}

#[test]
fn state_and_automation_are_ordered_by_arrival() {
    let module = load_module();
    let n = |id: P, plain: f64| id.desc().to_normalized(plain);
    let a = ParamValues::default().with(P::Evolution, 300.0).with(P::Width, 0.9).with(P::Mode, 2.0);
    let b = ParamValues::default().with(P::Evolution, 60.0).with(P::Width, 0.1).with(P::Seed, 9.0);

    // Active: every call is mirrored on a core engine, so what the engine
    // inside the processor holds is checked as well as what the store says.
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut mirror = Mirror { engine: engine(FS, &ParamValues::default()), pending: None };
    let call = |mirror: &mut Mirror, points: &[(P, f64)], note: Option<(i16, i32)>| {
        let mut input = BlockInput::default();
        // The host lists the queues in the order given, which is not ascending ID.
        let normalized: Vec<(P, f64)> = points.iter().map(|(id, plain)| (*id, n(*id, *plain))).collect();
        for (id, value) in normalized.iter() {
            input.points.push((id.id(), 0, *value));
        }
        if let Some((key, id)) = note {
            input.events.push(note_on_event(0, 0, key, id, 1.0));
        }
        let mut got = Stereo::silence(256);
        assert_eq!(process_block(&p.processor, &input, &mut got.l, &mut got.r).0, kResultOk);
        let want = mirror.call(&normalized, note.map(|(key, id)| native_on(0, key as u8, id, 1.0)));
        assert!(got.bit_equal(&want), "the processor's engine is not where the mirrored engine is");
    };
    let set_state = |mirror: &mut Mirror, values: &ParamValues| {
        assert_eq!(set_component_state(&p, values), kResultOk);
        assert_eq!(saved(&p), *values, "a state is what a save returns from the moment it is set");
        mirror.pending = Some(*values);
    };
    call(&mut mirror, &[], Some((57, 1)));
    // A state, then automation: the automation is the newer value of what it touches.
    set_state(&mut mirror, &a);
    call(&mut mirror, &[(P::Evolution, 420.0)], None);
    assert_eq!(saved(&p), a.with(P::Evolution, wire(P::Evolution, 420.0)), "automation after a state wins, the rest is the state");
    // Automation, then a state: the state replaces everything, at once and after the next call.
    call(&mut mirror, &[(P::Width, 0.5), (P::Evolution, 120.0)], None);
    assert_eq!(saved(&p).get(P::Width), 0.5);
    set_state(&mut mirror, &b);
    call(&mut mirror, &[], None);
    assert_eq!(saved(&p), b, "a state after automation wins, and still does after the audio thread took it");
    // A state and, in the very next call, automation: the automation wins.
    set_state(&mut mirror, &a);
    call(&mut mirror, &[(P::Width, 0.25), (P::Mode, 0.0)], Some((64, 2)));
    assert_eq!(saved(&p), a.with(P::Width, 0.25).with(P::Mode, 0.0));
    // Two states with no call between them: the later one.
    set_state(&mut mirror, &b);
    set_state(&mut mirror, &a);
    call(&mut mirror, &[], Some((69, 3)));
    assert_eq!(saved(&p), a);
    // A state and a Seed point in the same call: the state first (the call's start), then the seed.
    set_state(&mut mirror, &b);
    call(&mut mirror, &[(P::Seed, 1_234.0)], None);
    assert_eq!(saved(&p), b.with(P::Seed, 1_234.0));
    set_state(&mut mirror, &a);
    // Enough calls for the field to tick several times after the last restore (a tick every 800 frames).
    for _ in 0..16 {
        call(&mut mirror, &[], None);
    }
    assert!(!mirror.engine.reseed_pending() && mirror.engine.ticks() >= 5);
    assert_eq!(mirror.engine.values(), &a, "and the engine holds the same patch as the store");
    assert_eq!(mirror.engine.active_voices(), 3, "none of the restores cut a note");
    deactivate(&p);
    assert_eq!(saved(&p), a, "deactivation keeps the patch");

    // Never activated: the state is simply the patch, and it survives activation.
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &a), kResultOk);
    assert_eq!(saved(&p), a);
    assert_eq!(set_component_state(&p, &b), kResultOk);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut note = Timeline::new();
    note.at(0, native_on(0, 57, 1, 1.0));
    let (got, _) = run(&p.processor, &mut note, 1_024, &[256]);
    let (want, _) = render(&b, FS, &mut note, 1_024, &[256]);
    assert!(got.bit_equal(&want), "activation starts from the last state");
    // A state set while active and never taken by a call is not lost by deactivation.
    assert_eq!(set_component_state(&p, &a), kResultOk);
    deactivate(&p);
    assert_eq!(saved(&p), a);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let (got, _) = run(&p.processor, &mut note, 1_024, &[256]);
    let (want, _) = render(&a, FS, &mut note, 1_024, &[256]);
    assert!(got.bit_equal(&want) && got.peak() > 0.0);
    deactivate(&p);
}

#[test]
fn a_normalized_value_too_small_to_mean_anything_is_stored_as_zero() {
    // The engine takes |v| < 1e-30 as 0 (`params::flush_tiny`). What the
    // processor and the controller store, and so what a saved state holds,
    // must be the same 0, not the 1e-33 the host sent.
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let mut input = BlockInput::default();
    input.points.push((P::ScanX.id(), 0, 1.0e-33));
    input.points.push((P::Width.id(), 0, 1.0e-40));
    let (mut l, mut r) = (vec![0.0f32; 256], vec![0.0f32; 256]);
    assert_eq!(process_block(&p.processor, &input, &mut l, &mut r).0, kResultOk);
    let stored = saved(&p);
    assert_eq!(stored.get(P::ScanX).to_bits(), 0f64.to_bits(), "processor: scan centre");
    assert_eq!(stored.get(P::Width).to_bits(), 0f64.to_bits(), "processor: width");
    // SAFETY: plain controller calls.
    unsafe {
        assert_eq!(p.controller.setParamNormalized(P::Width.id(), 1.0e-33), kResultOk);
        assert_eq!(p.controller.getParamNormalized(P::Width.id()).to_bits(), 0f64.to_bits(), "controller: width");
    }
    assert_eq!(controller_values(&p).get(P::Width).to_bits(), 0f64.to_bits());
    // A stepped parameter stores the whole number the engine plays.
    let mut input = BlockInput::default();
    input.points.push((P::Mode.id(), 0, 0.8));
    input.points.push((P::Seed.id(), 0, 0.123_456));
    input.points.push((P::Freeze.id(), 0, 0.7));
    input.points.push((P::InjectRadius.id(), 0, 0.6));
    input.points.push((P::ScanPath.id(), 0, 0.2));
    assert_eq!(process_block(&p.processor, &input, &mut l, &mut r).0, kResultOk);
    let stored = saved(&p);
    assert_eq!(stored.get(P::Mode), 2.0);
    assert_eq!(stored.get(P::Seed), (0.123_456f64 * 65_535.0).round());
    assert_eq!((stored.get(P::Freeze), stored.get(P::InjectRadius), stored.get(P::ScanPath)), (1.0, 4.0, 0.0));
    assert!(stored.is_valid(), "what automation stored is a patch a state document accepts");
    deactivate(&p);
}

/// A `ProcessData` for a call without buses.
fn bare(frames: i32, changes: *mut IParameterChanges, events: *mut IEventList) -> ProcessData {
    ProcessData {
        processMode: ProcessModes_::kOffline as i32,
        symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
        numSamples: frames,
        numInputs: 0,
        numOutputs: 0,
        inputs: std::ptr::null_mut(),
        outputs: std::ptr::null_mut(),
        inputParameterChanges: changes,
        outputParameterChanges: std::ptr::null_mut(),
        inputEvents: events,
        outputEvents: std::ptr::null_mut(),
        processContext: std::ptr::null_mut(),
    }
}

fn one_queue(id: u32, points: Vec<(i32, f64)>) -> ComPtr<IParameterChanges> {
    let queue = ComWrapper::new(Queue { id, points, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap();
    ComWrapper::new(Changes { queues: vec![queue] }).to_com_ptr::<IParameterChanges>().unwrap()
}

#[test]
fn lifecycle_tail_latency_and_sample_rate_changes() {
    let module = load_module();
    let p = instantiate(&module);
    let setup = |rate: f64, max: i32| -> tresult {
        let mut setup = ProcessSetup {
            processMode: 0,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            maxSamplesPerBlock: max,
            sampleRate: rate,
        };
        // SAFETY: valid pointer to a local.
        unsafe { p.processor.setupProcessing(&mut setup) }
    };
    // Unsupported setups are refused: rates outside 32…192 kHz, rates that
    // are not a whole number of hertz (the field clock counts whole samples
    // against a whole rate; nothing is rounded), non-finite rates, no block.
    // After a refusal the processor cannot be activated (it would otherwise
    // run at an older rate the host no longer means), and it stays usable.
    for (rate, max) in [
        (8_000.0, 256),
        (31_999.0, 256),
        (192_001.0, 256),
        (384_000.0, 256),
        (44_100.5, 256),
        (47_999.999_999, 256),
        (48_000.000_001, 256),
        (44_055.944_055_944, 256),
        (0.0, 256),
        (-48_000.0, 256),
        (f64::NAN, 256),
        (f64::INFINITY, 256),
        (f64::NEG_INFINITY, 256),
        (FS, 0),
        (FS, -4),
    ] {
        assert_eq!(setup(FS, 256), kResultOk);
        assert_ne!(setup(rate, max), kResultOk, "setup {rate} Hz / {max} frames must be refused");
        // SAFETY: plain lifecycle calls; the plugin must fail cleanly, not prepare anything.
        unsafe {
            assert_ne!(p.component.setActive(1), kResultOk, "activated after the refused setup {rate} Hz / {max} frames");
            assert_eq!(p.processor.setProcessing(1), kResultOk);
        }
        let mut out = Stereo { l: vec![0.25; 64], r: vec![0.25; 64] };
        let mut input = BlockInput::default();
        input.events.push(note_on_event(0, 0, 60, 1, 1.0));
        assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0b11), "{rate} Hz / {max}: not active, silent");
        assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0));
        deactivate(&p);
    }
    // Every whole rate inside the range is admitted, the ends included, not only the common ones.
    for rate in [32_000.0, 37_800.0, 47_952.0, 50_000.0, 191_999.0, 192_000.0] {
        assert_eq!(activate(&p, rate, 256), kResultOk, "{rate} Hz");
        let mut t = Timeline::new();
        t.at(0, native_on(0, 69, 1, 1.0));
        let (out, _) = run(&p.processor, &mut t, 1_024, &[256]);
        assert!(out.bit_equal(&render(&ParamValues::default(), rate, &mut t, 1_024, &[256]).0) && out.peak() > 0.0, "{rate} Hz");
        deactivate(&p);
    }
    // The engine keeps no per-block scratch: any positive maximum block is fine.
    assert_eq!(setup(FS, 1 << 20), kResultOk);
    assert_eq!(setup(FS, 512), kResultOk);
    // Processing while inactive renders silence and says so: every supplied sample is overwritten.
    let mut out = Stereo { l: vec![0.25; 64], r: vec![0.25; 64] };
    let mut input = BlockInput::default();
    input.events.push(note_on_event(0, 0, 60, 1, 1.0));
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0b11));
    assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0));

    // SAFETY: plain queries.
    let tail = || unsafe { p.processor.getTailSamples() };
    assert_eq!(release_tail_frames(48_000.0), 960_033, "20 s, the sample the release ends on, and a 32-sample residual fade");
    for rate in [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0] {
        assert_eq!(activate(&p, rate, 512), kResultOk, "{rate}");
        let finite = release_tail_frames(rate) as u32;
        assert_eq!(finite, (20.0 * rate).ceil() as u32 + 1 + 32);
        assert_eq!(tail(), finite, "nothing held: the longest release at {rate} Hz");
        // A held note: not a finite tail.
        let mut t = Timeline::new();
        t.at(0, native_on(0, 69, 1, 1.0));
        let (out, _) = run(&p.processor, &mut t, 2_048, &[512]);
        assert_eq!(tail(), kInfiniteTail, "a held key is not a finite tail");
        // The pitch is right at this rate: the same samples as the engine prepared for it.
        let (want, _) = render(&ParamValues::default(), rate, &mut t, 2_048, &[512]);
        assert!(out.bit_equal(&want) && out.peak() > 0.0, "{rate} Hz");
        // Pedal down, key up: still held. Pedal up: finite again.
        let mut input = BlockInput::default();
        input.points.push((midi_param_id(0, MidiKind::Sustain), 0, 1.0));
        input.events.push(note_off_event(10, 0, 69, 1));
        let mut scratch = Stereo::silence(512);
        process_block(&p.processor, &input, &mut scratch.l, &mut scratch.r);
        assert_eq!(tail(), kInfiniteTail, "a pedal-held note is not a finite tail");
        let mut input = BlockInput::default();
        input.points.push((midi_param_id(0, MidiKind::Sustain), 0, 0.0));
        process_block(&p.processor, &input, &mut scratch.l, &mut scratch.r);
        assert_eq!(tail(), finite);
        // SAFETY: plain query.
        assert_eq!(unsafe { p.processor.getLatencySamples() }, 0, "no latency at any rate");
        // Deactivate before the rate changes (the VST3 lifecycle); the next activation starts clean.
        deactivate(&p);
        assert_eq!(tail(), finite, "deactivated: nothing is held");
    }

    // A zero-sample call without buses applies parameter changes and nothing else (how a host flushes parameters while it is not processing).
    assert_eq!(activate(&p, FS, 64), kResultOk);
    let (attack, evolution) = (P::Attack.desc().to_normalized(400.0), P::Evolution.desc().to_normalized(480.0));
    let queue =
        |id: P, points: Vec<(i32, f64)>| ComWrapper::new(Queue { id: id.id(), points, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap();
    let changes =
        ComWrapper::new(Changes { queues: vec![queue(P::Evolution, vec![(0, evolution)]), queue(P::Attack, vec![(0, 0.1), (0, attack)])] })
            .to_com_ptr::<IParameterChanges>()
            .unwrap();
    let notes = ComWrapper::new(Events { events: vec![note_on_event(0, 0, 60, 1, 1.0)] }).to_com_ptr::<IEventList>().unwrap();
    let mut data = bare(0, changes.as_ptr(), notes.as_ptr());
    // SAFETY: valid `ProcessData` with null buses and zero samples.
    assert_eq!(unsafe { p.processor.process(&mut data) }, kResultOk);
    // What is stored is the schema's plain value of the normalized point (one conversion, not the
    // 400 the host started from: the mapping is logarithmic).
    let flushed_attack = P::Attack.desc().sanitize_normalized(attack).unwrap();
    assert!((flushed_attack - 400.0).abs() < 1e-9);
    assert_eq!(saved(&p).get(P::Attack), flushed_attack, "the flushed value (the last of its queue) is in the saved state at once");
    assert_eq!(saved(&p).get(P::Evolution), 480.0);
    // No note changed and no time passed: the next call is silent, and a note
    // after it is the engine that was flushed the same way before its first frame.
    let mut silent = Stereo::silence(64);
    assert_eq!(process_block(&p.processor, &BlockInput::default(), &mut silent.l, &mut silent.r), (kResultOk, 0b11));
    let mut note = Timeline::new();
    note.at(0, native_on(0, 64, 2, 1.0));
    let (got, _) = run(&p.processor, &mut note, 4_096, &[64]);
    let mut e = engine(FS, &ParamValues::default());
    let mut flush = EventBuffer::new();
    // Ascending parameter ID: Evolution (105), then the two Attack points (121) in queue order.
    flush.push(0, EventKind::Param { id: P::Evolution, plain: 480.0 });
    flush.push(0, EventKind::Param { id: P::Attack, plain: P::Attack.desc().sanitize_normalized(0.1).unwrap() });
    flush.push(0, EventKind::Param { id: P::Attack, plain: flushed_attack });
    flush.push(0, native_on(0, 60, 1, 1.0));
    let status = e.process(&flush, &mut [], &mut []);
    assert!(!status.rejected && status.silent);
    assert_eq!((e.samples(), e.ticks(), e.active_voices()), (0, 0, 0), "a flush: no time passes, no note starts");
    render_into(&mut e, &mut Timeline::new(), 64, &[64]);
    let (want, _) = render_into(&mut e, &mut note, 4_096, &[64]);
    assert!(got.bit_equal(&want) && got.peak() > 0.0, "the flushed values are in effect for the next rendered frame");
    // The flush is audible: the engine that was not flushed plays the note with the 25 ms attack.
    let mut unflushed = engine(FS, &ParamValues::default());
    render_into(&mut unflushed, &mut Timeline::new(), 64, &[64]);
    assert!(!render_into(&mut unflushed, &mut note, 4_096, &[64]).0.bit_equal(&got));
    deactivate(&p);

    // Samples asked for with nowhere to put them: the call fails and takes nothing.
    assert_eq!(activate(&p, FS, 64), kResultOk);
    let before = component_state(&p);
    let changes = one_queue(P::Evolution.id(), vec![(0, 0.0)]);
    let mut data = bare(64, changes.as_ptr(), std::ptr::null_mut());
    // SAFETY: a `ProcessData` whose bus pointers are null; the plugin must not dereference them.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk, "64 samples and no output bus");
    let mut one = [0.0f32; 64];
    let mut ptrs = [one.as_mut_ptr(), std::ptr::null_mut()];
    let mut bus =
        AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: ptrs.as_mut_ptr() } };
    data.numOutputs = 1;
    data.outputs = &mut bus;
    // SAFETY: valid structures; the right channel pointer is null and must not be written.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk, "a null channel");
    // SAFETY: `data.outputs` points to `bus`, a live local; as above, with a mono bus.
    let mono = unsafe {
        (*data.outputs).numChannels = 1;
        p.processor.process(&mut data)
    };
    assert_ne!(mono, kResultOk, "a mono bus");
    assert_eq!(component_state(&p), before, "a failed call applied none of its automation");
    data.numSamples = -1;
    // SAFETY: as above.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk, "a negative sample count");
    // 64-bit processing is refused at process time too.
    let mut data = bare(0, std::ptr::null_mut(), std::ptr::null_mut());
    data.symbolicSampleSize = SymbolicSampleSizes_::kSample64 as i32;
    // SAFETY: as above.
    assert_ne!(unsafe { p.processor.process(&mut data) }, kResultOk);
    // SAFETY: a null `ProcessData` is refused, not dereferenced.
    assert_ne!(unsafe { p.processor.process(std::ptr::null_mut()) }, kResultOk);

    // setProcessing(true) after a pause lets go of every key and pedal: held notes fade with their
    // release, nothing is cut, the patch stays, and the field goes on from where it was (a fresh
    // engine and a fresh field come only with setActive).
    let mut t = Timeline::new();
    t.at(0, native_on(0, 69, 1, 1.0));
    t.at(0, EventKind::Sustain { channel: 0, down: true });
    let (sounding, _) = run(&p.processor, &mut t, 4_800, &[64]);
    assert!(sounding.peak() > 0.0 && tail() == kInfiniteTail);
    let patch = component_state(&p);
    // SAFETY: plain lifecycle calls.
    unsafe {
        assert_eq!(p.processor.setProcessing(0), kResultOk);
        assert_eq!(p.processor.setProcessing(1), kResultOk);
    }
    let (after, _) = run(&p.processor, &mut Timeline::new(), 256, &[64]);
    assert!(after.peak() > 0.5 * sounding.peak(), "the note is releasing, not cut");
    assert!(tail() != kInfiniteTail, "nothing is held any more: key and pedal were let go");
    assert_eq!(component_state(&p), patch);
    // The default release is one second: two seconds later the output is exact silence and flagged so.
    let (later, flags) = run(&p.processor, &mut Timeline::new(), 2 * FS as usize, &[512]);
    assert!(later.l[later.len() - 512..].iter().all(|v| v.to_bits() == 0) && flags.last() == Some(&0b11), "the released note ended");
    // The same on the engine: `release_all` at that call boundary, and the field never restarted.
    // (The patch is the one the flush above left: a 400 ms attack, the fastest evolution.)
    let current = saved(&p);
    assert_eq!((current.get(P::Attack), current.get(P::Evolution)), (flushed_attack, 480.0));
    let mut e = engine(FS, &current);
    let (want_sounding, _) = render_into(&mut e, &mut t, 4_800, &[64]);
    e.release_all();
    let (want_after, _) = render_into(&mut e, &mut Timeline::new(), 256, &[64]);
    let (want_later, log) = render_into(&mut e, &mut Timeline::new(), 2 * FS as usize, &[512]);
    assert!(sounding.bit_equal(&want_sounding) && after.bit_equal(&want_after) && later.bit_equal(&want_later));
    assert!(log.last.ticks >= 120 && log.last.model_time > 300.0, "the field kept evolving through the restart: {:?}", log.last);
    // And it goes on evolving in the silence that follows: the next note meets the grown field.
    let mut note = Timeline::new();
    note.at(0, native_on(0, 57, 2, 1.0));
    let (got, _) = run(&p.processor, &mut note, 2_048, &[512]);
    assert!(got.bit_equal(&render_into(&mut e, &mut note, 2_048, &[512]).0) && got.peak() > 0.0);
    assert!(!got.bit_equal(&render(&current, FS, &mut note, 2_048, &[512]).0), "the field did not evolve in silence");
    deactivate(&p);

    // Activation, deactivation and termination in any number and order.
    for _ in 0..3 {
        assert_eq!(activate(&p, FS, 64), kResultOk);
        assert_eq!(activate(&p, 96_000.0, 64), kResultOk, "activating twice re-prepares");
        let mut t = Timeline::new();
        t.at(0, native_on(0, 69, 1, 1.0));
        let (out, _) = run(&p.processor, &mut t, 512, &[64]);
        let (want, _) = render(&saved(&p), 96_000.0, &mut t, 512, &[64]);
        assert!(out.bit_equal(&want) && out.peak() > 0.0, "the second activation's rate, a fresh engine and a fresh field");
        deactivate(&p);
        deactivate(&p);
    }
    // SAFETY: plain lifecycle calls.
    unsafe {
        assert_eq!(p.controller.terminate(), kResultOk);
        assert_eq!(p.component.terminate(), kResultOk);
        assert_eq!(p.component.terminate(), kResultOk, "terminating twice is harmless");
    }
}

#[test]
fn malformed_events_are_dropped_and_over_budget_calls_are_rejected_whole() {
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(activate(&p, FS, 512), kResultOk);
    let mut out = Stereo::silence(512);
    // Malformed notes and values: nothing sounds, nothing changes, and the call is not rejected.
    let mut input = BlockInput::default();
    input.events.push(note_on_event(0, 16, 60, 1, 1.0));
    input.events.push(note_on_event(0, -1, 60, 1, 1.0));
    input.events.push(note_on_event(0, 0, 128, 1, 1.0));
    input.events.push(note_on_event(0, 0, -5, 1, 1.0));
    input.events.push(note_on_event(0, 0, 60, 1, f32::NAN));
    input.events.push(note_off_event(0, 0, -1, 1));
    input.events.push(note_off_event(0, 99, 60, 1));
    let mut other_bus = note_on_event(0, 0, 60, 1, 1.0);
    other_bus.busIndex = 3;
    input.events.push(other_bus);
    let mut unknown_type = note_on_event(0, 0, 60, 1, 1.0);
    unknown_type.r#type = Event_::EventTypes_::kDataEvent as u16;
    input.events.push(unknown_type);
    input.points.push((P::Evolution.id(), 0, f64::NAN));
    input.points.push((P::Seed.id(), 0, f64::INFINITY));
    input.points.push((4242, 0, 0.5));
    input.points.push((99, 0, 0.5));
    input.points.push((141, 0, 0.5));
    input.points.push((midi_param_id(0, MidiKind::PitchBend), 0, f64::INFINITY));
    let before = component_state(&p);
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0b11));
    assert_eq!(out.peak(), 0.0);
    assert_eq!(component_state(&p), before);
    // Normalized values outside 0..1 clamp to the range ends.
    let mut input = BlockInput::default();
    input.points.push((P::Evolution.id(), 0, 7.0));
    input.points.push((P::OutputDb.id(), 0, -3.0));
    process_block(&p.processor, &input, &mut out.l, &mut out.r);
    let v = saved(&p);
    assert_eq!((v.get(P::Evolution), v.get(P::OutputDb)), (480.0, -60.0));
    // A well-formed event of a type the instrument does not implement is ignored; the note beside it plays.
    let mut input = BlockInput::default();
    input.points.push((P::OutputDb.id(), 0, P::OutputDb.desc().to_normalized(0.0)));
    input.events.push(unknown_type);
    input.events.push(note_on_event(0, 0, 60, 1, 1.0));
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0));
    assert!(out.peak() > 0.0);
    let good = saved(&p);

    // Exactly 4096 points and events: the admission limit, accepted.
    let ramp = |count: usize| -> BlockInput {
        let mut input = BlockInput::default();
        for i in 0..count {
            input.points.push((P::ScanX.id(), (i * 512 / count) as i32, i as f64 / (count - 1) as f64));
        }
        input
    };
    assert_eq!(MAX_EVENTS, 4096);
    assert_eq!(process_block(&p.processor, &ramp(4096), &mut out.l, &mut out.r), (kResultOk, 0));
    assert_eq!(saved(&p), good.with(P::ScanX, 1.0), "4096 points are all applied");
    assert!(out.peak() > 0.0, "and the note is still sounding");
    let good = saved(&p);

    // Every kind of call the engine refuses: silence, flagged so, nothing
    // of the call applied, every note dropped; the next note plays.
    let rejected = |what: &str, input: &BlockInput| {
        let mut out = Stereo { l: vec![0.5; 512], r: vec![0.5; 512] };
        let mut note = BlockInput::default();
        note.events.push(note_on_event(0, 1, 62, 5, 1.0));
        assert_eq!(process_block(&p.processor, &note, &mut out.l, &mut out.r), (kResultOk, 0), "{what}: a note sounds first");
        out.l.fill(0.5);
        assert_eq!(process_block(&p.processor, input, &mut out.l, &mut out.r), (kResultOk, 0b11), "{what}: silent and flagged so");
        assert!(out.l.iter().chain(out.r.iter()).all(|v| v.to_bits() == 0), "{what}: every sample is zero");
        assert_eq!(saved(&p), good, "{what}: none of the call's automation reached the store");
        assert_eq!(process_block(&p.processor, &BlockInput::default(), &mut out.l, &mut out.r), (kResultOk, 0b11), "{what}: notes dropped");
        // SAFETY: plain query.
        assert_ne!(unsafe { p.processor.getTailSamples() }, kInfiniteTail, "{what}: nothing is held any more");
    };
    rejected("4097 points", &ramp(4097));
    let mut flood = BlockInput::default();
    for i in 0..3_000 {
        flood.events.push(note_on_event(i % 512, 0, 40 + (i % 40) as i16, 100 + i, 1.0));
        flood.points.push((P::Width.id(), i % 512, (i % 10) as f64 / 10.0));
    }
    rejected("3000 notes and 3000 points", &flood);
    let mut late = BlockInput::default();
    late.points.push((P::Width.id(), 3, 0.9));
    late.points.push((P::Width.id(), 513, 0.1));
    rejected("a point past the block's length", &late);
    let mut early = BlockInput::default();
    early.points.push((P::Width.id(), -1, 0.9));
    rejected("a point at a negative offset", &early);
    let mut late = BlockInput::default();
    late.points.push((P::Width.id(), 0, 0.9));
    late.events.push(note_on_event(100_000, 0, 60, 8, 1.0));
    rejected("a note far past the block", &late);
    let mut early = BlockInput::default();
    early.events.push(note_off_event(-7, 0, 60, 8));
    rejected("a note-off at a negative offset", &early);
    let mut controller = BlockInput::default();
    controller.points.push((midi_param_id(0, MidiKind::Sustain), 513, 1.0));
    rejected("a controller point past the block's length", &controller);

    // More queues than there are parameters: refused without reading them all.
    let call = |changes: &ComPtr<IParameterChanges>, out: &mut Stereo| -> (tresult, u64) {
        let mut ptrs = [out.l.as_mut_ptr(), out.r.as_mut_ptr()];
        let mut bus =
            AudioBusBuffers { numChannels: 2, silenceFlags: 0, __field0: AudioBusBuffers__type0 { channelBuffers32: ptrs.as_mut_ptr() } };
        let mut data = bare(out.l.len() as i32, changes.as_ptr(), std::ptr::null_mut());
        data.numOutputs = 1;
        data.outputs = &mut bus;
        // SAFETY: every pointer in `data` refers to a live local for the duration of the call.
        let r = unsafe { p.processor.process(&mut data) };
        (r, bus.silenceFlags)
    };
    let queue = |points: Vec<(i32, f64)>, claim: i32| {
        ComWrapper::new(Queue { id: P::Width.id(), points, claim }).to_com_ptr::<IParamValueQueue>().unwrap()
    };
    // One queue per parameter the plugin has: 41 patch parameters and 80 controller parameters.
    assert_eq!(PARAM_COUNT + MIDI_PARAM_COUNT as usize, 121);
    let many = ComWrapper::new(Changes { queues: (0..122).map(|_| queue(vec![(0, 0.9)], 0)).collect() })
        .to_com_ptr::<IParameterChanges>()
        .unwrap();
    let mut note = BlockInput::default();
    note.events.push(note_on_event(0, 1, 62, 5, 1.0));
    assert_eq!(process_block(&p.processor, &note, &mut out.l, &mut out.r), (kResultOk, 0));
    assert_eq!(call(&many, &mut out), (kResultOk, 0b11), "122 queues");
    assert_eq!(saved(&p), good);
    let exactly = ComWrapper::new(Changes { queues: (0..121).map(|_| queue(vec![(0, 0.9)], 0)).collect() })
        .to_com_ptr::<IParameterChanges>()
        .unwrap();
    assert_eq!(process_block(&p.processor, &note, &mut out.l, &mut out.r), (kResultOk, 0));
    assert_eq!(call(&exactly, &mut out), (kResultOk, 0), "121 queues are within the bound");
    assert_eq!(saved(&p), good.with(P::Width, 0.9));
    let good = saved(&p);
    // A host that declares two billion points and delivers three: the
    // traversal stops at the budget, and the call is refused.
    let liar = ComWrapper::new(Changes { queues: vec![queue(vec![(0, 0.1), (1, 0.2), (2, 0.3)], i32::MAX)] })
        .to_com_ptr::<IParameterChanges>()
        .unwrap();
    let started = std::time::Instant::now();
    assert_eq!(call(&liar, &mut out), (kResultOk, 0b11), "a queue that lies about its length");
    assert!(started.elapsed() < std::time::Duration::from_secs(2), "the traversal is bounded: {:?}", started.elapsed());
    assert_eq!(saved(&p), good);

    // After all of that the instrument still plays, and the engine counted no fault.
    let mut input = BlockInput::default();
    input.events.push(note_on_event(0, 0, 60, 1, 1.0));
    assert_eq!(process_block(&p.processor, &input, &mut out.l, &mut out.r), (kResultOk, 0));
    assert!(out.peak() > 0.0 && out.is_finite(), "and the next note plays");
    deactivate(&p);
}

/// The processor and the controller as COM objects of this executable (the
/// crate linked statically), connected the way a host connects them.
struct Linked {
    plugin: Plugin,
    port: Arc<dyn mor_editor::HostPort>,
    connections: (ComPtr<IConnectionPoint>, ComPtr<IConnectionPoint>),
}

fn linked() -> Linked {
    let processor = ComWrapper::new(morphogenesis_vst3::Processor::new());
    let controller = ComWrapper::new(morphogenesis_vst3::Controller::new());
    let component = processor.to_com_ptr::<IComponent>().unwrap();
    let plugin = Plugin {
        processor: component.cast::<IAudioProcessor>().unwrap(),
        component,
        controller: controller.to_com_ptr::<IEditController>().unwrap(),
    };
    let early = morphogenesis_vst3::editor_port(controller.shared());
    assert!(early.meter().is_none() && early.telemetry().is_none(), "not connected yet: no telemetry path");
    let a = plugin.component.cast::<IConnectionPoint>().expect("processor IConnectionPoint");
    let b = plugin.controller.cast::<IConnectionPoint>().expect("controller IConnectionPoint");
    // SAFETY: valid connection points; the order a host uses.
    unsafe {
        assert_eq!(a.connect(b.as_ptr()), kResultOk);
        assert_eq!(b.connect(a.as_ptr()), kResultOk);
        assert_ne!(a.connect(std::ptr::null_mut()), kResultOk);
    }
    let port = morphogenesis_vst3::editor_port(controller.shared());
    assert!(port.meter().is_some() && port.telemetry().is_some(), "connected: the editor has a telemetry path");
    assert!(early.telemetry().is_none(), "a port keeps the link it was made with (the editor is opened after connecting)");
    Linked { plugin, port, connections: (a, b) }
}

/// One call on a core engine, as the processor makes it: the call, the note
/// ends drained, a frame of the field if one is due and telemetry is on, the
/// meter taken.
fn mirror_call(e: &mut Engine, events: &[(u32, EventKind)], frames: usize, telemetry: bool) -> (Stereo, Option<FieldFrame>, Meter) {
    let mut buffer = EventBuffer::new();
    for (at, kind) in events {
        buffer.push(*at, *kind);
    }
    let mut out = Stereo::silence(frames);
    e.process(&buffer, &mut out.l, &mut out.r);
    e.drain_note_ends(|_| true);
    let frame = (telemetry && e.take_frame_due()).then(|| {
        let mut frame = FieldFrame::new();
        e.capture_frame(&mut frame);
        frame
    });
    (out, frame, e.take_meter())
}

/// A meter without its peaks (which accumulate over the calls between two readings).
fn counters(m: &Meter) -> Meter {
    Meter { peak_l: 0.0, peak_r: 0.0, pre_peak: 0.0, ..*m }
}

#[test]
fn telemetry_meter_and_panic_cross_the_processor_controller_link() {
    let Linked { plugin: p, port, connections } = linked();
    assert_eq!(activate(&p, FS, 256), kResultOk);
    let telemetry = port.telemetry().unwrap();
    let mut mirror = engine(FS, &ParamValues::default());
    let note = [(0u32, native_on(0, 57, 1, 1.0))];
    // Editor closed: nothing is published.
    let mut first = BlockInput::default();
    first.events.push(note_on_event(0, 0, 57, 1, 1.0));
    let mut out = Stereo::silence(256);
    assert_eq!(process_block(&p.processor, &first, &mut out.l, &mut out.r), (kResultOk, 0));
    let (want, _, _) = mirror_call(&mut mirror, &note, 256, false);
    assert!(out.bit_equal(&want));
    let mut frame = FieldFrame::new();
    let mut count = 0;
    telemetry.drain_scope(|_, _| count += 1);
    assert!(!telemetry.take_frame(&mut frame) && count == 0, "telemetry is off until an editor turns it on");

    // Editor open: pictures of the real field (one for every second tick, 30 a second) with what
    // its readouts measured, and the output itself. Each one is the core engine's picture at the
    // same call boundary, word for word: the field the host's audio was read from.
    telemetry.set_enabled(true);
    let (mut all, mut frames, mut last_meter) = (Stereo::default(), Vec::new(), Meter::default());
    let (mut scope_l, mut scope_r) = (Vec::new(), Vec::new());
    for call in 0..75 {
        let mut out = Stereo::silence(256);
        assert_eq!(process_block(&p.processor, &BlockInput::default(), &mut out.l, &mut out.r), (kResultOk, 0), "call {call}");
        let (want, want_frame, meter) = mirror_call(&mut mirror, &[], 256, true);
        assert!(out.bit_equal(&want), "call {call}");
        let got_frame = telemetry.take_frame(&mut frame).then(|| frame.clone());
        assert_eq!(got_frame.is_some(), want_frame.is_some(), "call {call}: a frame is published exactly when one is due");
        if let (Some(got), Some(want)) = (got_frame, want_frame) {
            assert!(got.words() == want.words(), "call {call}: the published field is not the engine's field");
            frames.push(got);
        }
        assert!(!telemetry.take_frame(&mut frame), "at most one frame per call");
        telemetry.drain_scope(|a, b| {
            scope_l.push(a);
            scope_r.push(b);
        });
        all.l.extend_from_slice(&out.l);
        all.r.extend_from_slice(&out.r);
        last_meter = meter;
    }
    assert!(scope_l == all.l && scope_r == all.r, "the scope is the samples the host received");
    // 19 456 frames at 48 kHz: 24 ticks, a picture for every second one and the one that was due at activation.
    assert_eq!(frames.len(), 13, "{:?}", frames.iter().map(|f| f.tick()).collect::<Vec<_>>());
    assert_eq!(frames.iter().map(|f| f.tick()).collect::<Vec<_>>(), (0..13).map(|k| 2 * k).collect::<Vec<u64>>());
    assert!(frames.windows(2).all(|w| w[1].model_time() > w[0].model_time() && w[1].sample() > w[0].sample()), "the field's time advances");
    assert_eq!(frames[12].model_time(), 24.0 * 6.0 * 0.5, "24 ticks of 6 substeps of 0.5 at the default rate");
    for f in frames.iter() {
        assert_eq!((f.word(at::SEED), f.word(at::STEPS)), (2_026, if f.tick() == 0 { 0 } else { 6 }));
        assert_eq!(f.flags() & (field_flags::FAULT | field_flags::FROZEN | field_flags::PREVIEW | field_flags::AFTER_GAP), 0);
        assert!(f.words()[at::U..at::END].iter().all(|w| f32::from_bits(*w).is_finite()));
    }
    let cells = |f: &FieldFrame| f.words()[at::U..at::END].to_vec();
    assert!(cells(&frames[0]) != cells(&frames[1]) && cells(&frames[1]) != cells(&frames[12]), "the field in the pictures evolves");
    assert_eq!(frames[0].word(at::INJECTIONS), 1, "the note's injection is marked in the first picture");
    let (meter, seq) = port.meter().unwrap().expect("a complete reading");
    assert_eq!(counters(&meter), counters(&last_meter), "the meter is the engine's meter");
    assert_eq!(seq, 76, "one publication per call");
    assert!(meter.voices == 1 && meter.scan_voices == 1 && meter.sample_rate == 48_000.0);
    assert_eq!((meter.ticks, meter.steps_last_tick, meter.model_time), (24, 6, 72.0));
    let peak = |s: &[f32]| s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
    assert_eq!(
        (meter.peak_l, meter.peak_r),
        (peak(&all.l).max(peak(&out.l)), peak(&all.r).max(peak(&out.r))),
        "peaks accumulate until they are read"
    );
    assert!(meter.peak_l > 0.0 && meter.contrast > 0.0);
    assert_eq!((meter.solver_faults, meter.readout_faults, meter.rejected_calls, meter.malformed_events), (0, 0, 0, 0));
    assert_eq!(telemetry.dropped(), (0, 0));

    // The panic button: only a flag from the editor's side; the next call silences everything,
    // at once (there is nothing to drain), and leaves the field alone.
    // SAFETY: plain query.
    assert_eq!(unsafe { p.processor.getTailSamples() }, kInfiniteTail);
    port.panic();
    let (after, flags) = run(&p.processor, &mut Timeline::new(), 512, &[256]);
    assert!(after.l.iter().chain(after.r.iter()).all(|v| v.to_bits() == 0), "silent from the first frame");
    assert_eq!(flags, vec![0b11, 0b11]);
    // SAFETY: plain query.
    assert_ne!(unsafe { p.processor.getTailSamples() }, kInfiniteTail);
    let (meter, _) = port.meter().unwrap().expect("a complete reading");
    assert_eq!(meter.voices, 0);
    assert!(meter.ticks >= 24 && meter.model_time >= 72.0, "the panic did not restart the field");
    mirror.panic();
    mirror_call(&mut mirror, &[], 256, true);
    mirror_call(&mut mirror, &[], 256, true);
    // One press is one panic: the next note plays, on the field as it has grown.
    let mut next = BlockInput::default();
    next.events.push(note_on_event(0, 0, 60, 2, 1.0));
    let mut out = Stereo::silence(256);
    assert_eq!(process_block(&p.processor, &next, &mut out.l, &mut out.r), (kResultOk, 0));
    assert!(out.bit_equal(&mirror_call(&mut mirror, &[(0, native_on(0, 60, 2, 1.0))], 256, true).0) && out.peak() > 0.0);

    // A rejected call counts in the meter the editor shows.
    let mut late = BlockInput::default();
    late.events.push(note_on_event(999, 0, 60, 3, 1.0));
    let mut out = Stereo::silence(256);
    assert_eq!(process_block(&p.processor, &late, &mut out.l, &mut out.r), (kResultOk, 0b11));
    assert_eq!(port.meter().unwrap().unwrap().0.rejected_calls, 1);

    // Disconnected: the editor is told there is no telemetry path any more.
    // SAFETY: valid connection points.
    unsafe {
        assert_eq!(connections.1.disconnect(connections.0.as_ptr()), kResultOk);
        assert_eq!(connections.0.disconnect(connections.1.as_ptr()), kResultOk);
    }
    assert!(port.meter().is_none() && port.telemetry().is_none());
    port.panic();
    deactivate(&p);
}

#[test]
fn opening_the_editors_telemetry_does_not_change_the_audio() {
    // The same performance with telemetry off, on and drained, and on and never drained (the rings
    // fill and drop): the same samples (TDD §10).
    let mut t = canonical(&mut performance());
    let mut renders = Vec::new();
    for mode in 0..3 {
        let Linked { plugin: p, port, .. } = linked();
        assert_eq!(set_component_state(&p, &quick()), kResultOk);
        assert_eq!(activate(&p, FS, 512), kResultOk);
        let telemetry = port.telemetry().unwrap();
        telemetry.set_enabled(mode > 0);
        let mut out = Stereo::default();
        let mut frame = FieldFrame::new();
        for chunk in 0..24 {
            let mut part = Timeline::new();
            for (at, kind) in t.events().iter().filter(|(at, _)| (*at as usize) / 1_000 == chunk) {
                part.at(*at - chunk as u64 * 1_000, *kind);
            }
            let (piece, _) = run(&p.processor, &mut part, 1_000, &[500]);
            out.l.extend_from_slice(&piece.l);
            out.r.extend_from_slice(&piece.r);
            if mode == 1 {
                while telemetry.take_frame(&mut frame) {}
                telemetry.drain_scope(|_, _| {});
            }
        }
        let dropped = telemetry.dropped();
        match mode {
            0 => assert!(!telemetry.take_frame(&mut frame) && dropped == (0, 0)),
            1 => assert_eq!(dropped, (0, 0), "a drained ring drops nothing"),
            _ => assert!(dropped.0 > 0 && dropped.1 > 0, "an undrained ring drops and counts: {dropped:?}"),
        }
        deactivate(&p);
        renders.push(out);
    }
    let (want, _) = render(&quick(), FS, &mut t, 24_000, &[500]);
    assert!(renders.iter().all(|r| r.bit_equal(&want)) && want.peak() > 0.03);
}

#[test]
fn a_rejected_call_keeps_the_field_on_its_timeline() {
    // A call the engine refuses is silent and applies nothing, but its frames
    // still pass for the field: the clock and the chemistry go on (TDD §8).
    let module = load_module();
    let patch = ParamValues::default().with(P::Anchor, 0.0).with(P::Release, 50.0);
    let mut held = Timeline::new();
    held.at(0, native_on(0, 57, 1, 1.0));
    let mut next = Timeline::new();
    next.at(0, native_on(0, 64, 3, 1.0));
    for over_budget in [false, true] {
        let p = instantiate(&module);
        assert_eq!(set_component_state(&p, &patch), kResultOk);
        assert_eq!(activate(&p, FS, 512), kResultOk);
        let (before, _) = run(&p.processor, &mut held, 10_240, &[512]);
        // Refused: a note far outside the block, or more points than a call may carry. Both come
        // with automation (a seed, a stopped field) that must not be applied.
        let mut bad = BlockInput::default();
        bad.points.push((P::Seed.id(), 0, 0.5));
        bad.points.push((P::Evolution.id(), 3, 0.0));
        if over_budget {
            for i in 0..4_200 {
                bad.points.push((P::ScanX.id(), i % 512, (i % 7) as f64 / 7.0));
            }
        } else {
            bad.events.push(note_on_event(9_999, 0, 60, 2, 1.0));
        }
        let mut refused = Stereo { l: vec![0.5; 512], r: vec![0.5; 512] };
        assert_eq!(process_block(&p.processor, &bad, &mut refused.l, &mut refused.r), (kResultOk, 0b11));
        assert!(refused.l.iter().chain(refused.r.iter()).all(|v| v.to_bits() == 0));
        assert_eq!(saved(&p), patch, "none of the refused call's automation was stored");
        let (after, _) = run(&p.processor, &mut next, 8_192, &[512]);
        deactivate(&p);

        let mut e = engine(FS, &patch);
        let (want_before, _) = render_into(&mut e, &mut held, 10_240, &[512]);
        let mut call = EventBuffer::new();
        if over_budget {
            call.mark_overflowed();
        } else {
            call.push(0, EventKind::Param { id: P::Seed, plain: 32_768.0 });
            call.push(3, EventKind::Param { id: P::Evolution, plain: 0.0 });
            call.push(9_999, native_on(0, 60, 2, 1.0));
        }
        let mut scratch = Stereo::silence(512);
        let status = e.process(&call, &mut scratch.l, &mut scratch.r);
        assert!(status.rejected && status.silent);
        assert_eq!(e.samples(), 10_240 + 512, "the refused call's frames passed for the field");
        let (want_after, log) = render_into(&mut e, &mut next, 8_192, &[512]);
        assert!(before.bit_equal(&want_before) && after.bit_equal(&want_after), "{over_budget}: {:?}", after.difference(&want_after));
        assert_eq!((log.last.rejected_calls, log.last.voices), (1, 1));
        assert!(after.peak() > 0.005);
        // An engine for which those 512 frames never happened (notes dropped the same way) is
        // 512 samples behind on the field's clock, and the note that follows sounds different.
        let mut skipped = engine(FS, &patch);
        render_into(&mut skipped, &mut held, 10_240, &[512]);
        skipped.panic();
        let (behind, _) = render_into(&mut skipped, &mut next, 8_192, &[512]);
        assert!(!behind.bit_equal(&after), "{over_budget}: the test would not notice a field clock that stopped for the refused call");
    }
}

#[test]
fn note_ids_the_legacy_key_fallback_and_the_mapped_controllers() {
    let module = load_module();
    let p = instantiate(&module);
    assert_eq!(set_component_state(&p, &quick()), kResultOk);
    assert_eq!(activate(&p, FS, 256), kResultOk);
    // SAFETY: plain query.
    let held = || unsafe { p.processor.getTailSamples() } == kInfiniteTail;
    let mut mirror = engine(FS, &quick());
    // One 256-frame call with note events at offset 0, on the plugin and on the engine.
    let mut call = |events: Vec<Event>, points: Vec<(u32, f64)>, canonical: Vec<EventKind>| {
        let input = BlockInput { events, points: points.into_iter().map(|(id, v)| (id, 0, v)).collect() };
        let mut got = Stereo::silence(256);
        assert_eq!(process_block(&p.processor, &input, &mut got.l, &mut got.r).0, kResultOk);
        let events: Vec<(u32, EventKind)> = canonical.into_iter().map(|k| (0, k)).collect();
        let (want, _, meter) = mirror_call(&mut mirror, &events, 256, false);
        assert!(got.bit_equal(&want), "the plugin and the engine disagree: {:?}", got.difference(&want));
        meter
    };
    // Two notes on one key, told apart by their IDs: each note-off ends its own note.
    let m = call(
        vec![note_on_event(0, 0, 60, 10, 1.0), note_on_event(0, 0, 60, 11, 0.5)],
        vec![],
        vec![native_on(0, 60, 10, 1.0), native_on(0, 60, 11, 0.5)],
    );
    assert_eq!(m.voices, 2);
    call(vec![note_off_event(0, 0, 60, 11)], vec![], vec![native_off(0, 60, 11)]);
    assert!(held(), "the note with the other ID is still held");
    // An ID that names no note releases nothing; neither does the same key on another channel.
    call(vec![note_off_event(0, 0, 60, 99), note_off_event(0, 1, 60, 10)], vec![], vec![native_off(0, 60, 99), native_off(1, 60, 10)]);
    assert!(held());
    call(vec![note_off_event(0, 0, 60, 10)], vec![], vec![native_off(0, 60, 10)]);
    assert!(!held(), "both notes were released by their own IDs");
    // The legacy form: no IDs at all (-1). Keys match by channel and key, oldest first.
    call(
        vec![note_on_event(0, 2, 64, -1, 1.0), note_on_event(0, 2, 64, -1, 1.0)],
        vec![],
        vec![native_on(2, 64, -1, 1.0), native_on(2, 64, -1, 1.0)],
    );
    call(vec![note_off_event(0, 2, 64, -1)], vec![], vec![native_off(2, 64, -1)]);
    assert!(held(), "one key-up ends one of the two note-ons");
    call(vec![note_off_event(0, 2, 64, -1)], vec![], vec![native_off(2, 64, -1)]);
    assert!(!held());
    // A host that numbers only one side: an ID-less key-up ends the note that has an ID, and a
    // key-up with an ID ends the ID-less note of that key (never a note with another ID).
    call(vec![note_on_event(0, 3, 67, 21, 1.0)], vec![], vec![native_on(3, 67, 21, 1.0)]);
    call(vec![note_off_event(0, 3, 67, -1)], vec![], vec![native_off(3, 67, -1)]);
    assert!(!held());
    call(vec![note_on_event(0, 3, 67, -1, 1.0)], vec![], vec![native_on(3, 67, -1, 1.0)]);
    call(vec![note_off_event(0, 3, 67, 33)], vec![], vec![native_off(3, 67, 33)]);
    assert!(!held());
    // IDs below -1 are "no ID" as well.
    call(vec![note_on_event(0, 3, 70, -5, 1.0)], vec![], vec![native_on(3, 70, -1, 1.0)]);
    call(vec![note_off_event(0, 3, 70, i32::MIN)], vec![], vec![native_off(3, 70, -1)]);
    assert!(!held());

    // The mapped controllers, as the host sends them after `IMidiMapping`: normalized points.
    // Sustain: 0.5 and above is down (CC64 value 64 of 127 and above).
    for value in 0..=127u8 {
        let down = matches!(
            morphogenesis_vst3::midi_event(5, MidiKind::Sustain, value as f64 / 127.0),
            Some(EventKind::Sustain { channel: 5, down: true })
        );
        assert_eq!(Some(EventKind::Sustain { channel: 5, down }), mor_core::midi::decode_midi1([0xB5, 64, value]), "CC64 = {value}");
    }
    assert_eq!(
        morphogenesis_vst3::midi_event(5, MidiKind::Sustain, 0.5),
        Some(EventKind::Sustain { channel: 5, down: true }),
        "0.5 is down"
    );
    assert_eq!(morphogenesis_vst3::midi_event(5, MidiKind::Sustain, f64::INFINITY), None);
    let pedal = |ch: u8| midi_param_id(ch, MidiKind::Sustain);
    call(
        vec![note_on_event(0, 4, 72, 40, 1.0)],
        vec![(pedal(4), 1.0)],
        vec![EventKind::Sustain { channel: 4, down: true }, native_on(4, 72, 40, 1.0)],
    );
    call(vec![note_off_event(0, 4, 72, 40)], vec![], vec![native_off(4, 72, 40)]);
    assert!(held(), "the pedal holds the released key");
    call(vec![], vec![(pedal(5), 0.0)], vec![EventKind::Sustain { channel: 5, down: false }]);
    assert!(held(), "another channel's pedal is another pedal");
    call(vec![], vec![(pedal(4), 0.49)], vec![EventKind::Sustain { channel: 4, down: false }]);
    assert!(!held());
    // Pitch bend: normalized 0…1 is −1…+1 of ±2 semitones, 0.5 the centre. A 14-bit MIDI bend a
    // host normalizes as raw / 16383 lands within one 14-bit step of the value the MIDI decoder
    // gives the same message (the two scales differ by construction; that step is the tolerance).
    assert_eq!(morphogenesis_vst3::midi_event(0, MidiKind::PitchBend, 0.5), Some(EventKind::PitchBend { channel: 0, value: 0.0 }));
    assert_eq!(morphogenesis_vst3::midi_event(0, MidiKind::PitchBend, 0.0), Some(EventKind::PitchBend { channel: 0, value: -1.0 }));
    assert_eq!(morphogenesis_vst3::midi_event(0, MidiKind::PitchBend, 1.0), Some(EventKind::PitchBend { channel: 0, value: 1.0 }));
    assert_eq!(
        morphogenesis_vst3::midi_event(0, MidiKind::PitchBend, 7.0),
        Some(EventKind::PitchBend { channel: 0, value: 1.0 }),
        "clamped"
    );
    assert_eq!(morphogenesis_vst3::midi_event(0, MidiKind::PitchBend, f64::NAN), None);
    for raw in (0..16_384u32).step_by(7).chain([8_191, 8_192, 16_383]) {
        let Some(EventKind::PitchBend { value: mapped, .. }) =
            morphogenesis_vst3::midi_event(0, MidiKind::PitchBend, raw as f64 / 16_383.0)
        else {
            panic!("no bend for {raw}")
        };
        assert_eq!(mapped, (raw as f64 / 16_383.0 * 2.0 - 1.0) as f32);
        let Some(EventKind::PitchBend { value: midi, .. }) = mor_core::midi::decode_midi1([0xE0, (raw & 0x7F) as u8, (raw >> 7) as u8])
        else {
            panic!("no MIDI bend for {raw}")
        };
        assert!((mapped - midi).abs() <= 1.0 / 8_191.0, "bend {raw}: {mapped} through the mapping, {midi} from MIDI");
    }
    let bend = |ch: u8| midi_param_id(ch, MidiKind::PitchBend);
    call(
        vec![note_on_event(0, 6, 57, 50, 1.0)],
        vec![(bend(6), 1.0)],
        vec![EventKind::PitchBend { channel: 6, value: 1.0 }, native_on(6, 57, 50, 1.0)],
    );
    for _ in 0..8 {
        call(vec![], vec![], vec![]);
    }
    // CC121 centres the bend and lifts the pedal; CC123 releases the channel's notes; CC120 cuts them.
    call(vec![], vec![(midi_param_id(6, MidiKind::ResetControllers), 1.0)], vec![EventKind::ResetControllers { channel: 6 }]);
    assert!(held());
    call(vec![], vec![(midi_param_id(7, MidiKind::AllNotesOff), 1.0)], vec![EventKind::AllNotesOff { channel: 7 }]);
    assert!(held(), "CC123 on another channel");
    call(vec![], vec![(midi_param_id(6, MidiKind::AllNotesOff), 0.0)], vec![EventKind::AllNotesOff { channel: 6 }]);
    assert!(!held(), "CC123 released the note (any value of the controller is the message)");
    let m = call(vec![], vec![], vec![]);
    assert_eq!(m.voices, 1, "released, still sounding");
    let m = call(vec![], vec![(midi_param_id(6, MidiKind::AllSoundOff), 1.0)], vec![EventKind::AllSoundOff { channel: 6 }]);
    assert_eq!(m.voices, 0, "CC120 cut it");
    drop(call);
    let mut silent = Stereo::silence(256);
    assert_eq!(process_block(&p.processor, &BlockInput::default(), &mut silent.l, &mut silent.r), (kResultOk, 0b11));
    deactivate(&p);
    // The bend is heard, and only on its own channel.
    let bent_note = |bend: Option<u8>| {
        let mut t = Timeline::new();
        t.at(0, native_on(6, 57, 50, 1.0));
        if let Some(channel) = bend {
            t.at(0, EventKind::PitchBend { channel, value: 1.0 });
        }
        through_the_module(&module, &quick(), &mut canonical(&mut t), 4_096, &[256]).0
    };
    let (straight, bent, other_channel) = (bent_note(None), bent_note(Some(6)), bent_note(Some(7)));
    assert!(straight.peak() > 0.0 && !bent.bit_equal(&straight), "a bend of the note's channel is heard");
    assert!(other_channel.bit_equal(&straight), "a bend on another channel is not");
}

#[test]
fn the_allocation_guard_observes_the_statically_linked_adapter() {
    // Positive control: activation allocates (the field, the plans, the tables) and the guard sees it.
    let module = static_module();
    let p = instantiate(&module);
    let (r, heap) = alloc_guard::guarded(|| activate(&p, FS, 256));
    assert_eq!(r, kResultOk);
    assert!(heap.allocs > 1, "activation must be seen allocating: {heap:?}");
    let (_, heap) = alloc_guard::guarded(|| deactivate(&p));
    assert!(heap.frees > 1, "deactivation must be seen freeing: {heap:?}");
    // And it is the same plugin as the shared library: same audio.
    let mut t = canonical(&mut performance());
    let render_with = |module: &Module, t: &mut Timeline| {
        let p = instantiate(module);
        assert_eq!(set_component_state(&p, &quick()), kResultOk);
        assert_eq!(activate(&p, FS, 512), kResultOk);
        let (out, _) = run(&p.processor, t, 12_000, &[512]);
        deactivate(&p);
        out
    };
    let a = render_with(&module, &mut t);
    let b = render_with(&load_module(), &mut t);
    assert!(a.bit_equal(&b) && a.peak() > 0.01);
    // The objects the next test builds directly are the same class again.
    let Linked { plugin: direct, .. } = linked();
    assert_eq!(set_component_state(&direct, &quick()), kResultOk);
    assert_eq!(activate(&direct, FS, 512), kResultOk);
    assert!(run(&direct.processor, &mut t, 12_000, &[512]).0.bit_equal(&a));
    deactivate(&direct);
}

#[test]
fn process_does_not_allocate_or_free_at_the_largest_field_tick() {
    // The costliest field work the instrument admits: Evolution 480, so every
    // 60 Hz tick runs the full 16 substeps over the 64×64 field and measures
    // all three readouts; eight voices on each engine in turn; dense chemistry
    // and geometry automation; the editor's telemetry on and read (so a whole
    // picture of the field is written on every second tick); a state restore
    // and a new seed (the field is written anew inside a call); Freeze.
    let Linked { plugin: p, port, .. } = linked();
    let worst = ParamValues::default()
        .with(P::Evolution, 480.0)
        .with(P::Width, 1.0)
        .with(P::Anchor, 0.0)
        .with(P::Attack, 2.0)
        .with(P::Release, 50.0);
    assert_eq!(set_component_state(&p, &worst), kResultOk);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    let telemetry = port.telemetry().unwrap();
    telemetry.set_enabled(true);
    let mut frame = FieldFrame::new();
    let mut out = Stereo::silence(1024);
    let swept = [
        P::Feed,
        P::Kill,
        P::DiffusionU,
        P::DiffusionRatio,
        P::FieldBlend,
        P::ScanX,
        P::ScanY,
        P::ScanRadius,
        P::SpectralTilt,
        P::ColonyDecay,
        P::ColonyInharm,
        P::ColonyExcite,
    ];
    let (mut ticks, mut full_ticks, mut pictures, mut reseeds) = (0u32, 0, 0, 0);
    let mut by_engine = [0u32; 3];
    for round in 0..120usize {
        let mode = round / 40;
        let step = round % 40;
        // Host objects are built outside the guarded call.
        let mut queues: Vec<ComPtr<IParamValueQueue>> = Vec::new();
        let queue =
            |id: u32, points: Vec<(i32, f64)>| ComWrapper::new(Queue { id, points, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap();
        let mut events = Vec::new();
        if step == 0 {
            // The engine's eight voices: the previous engine's are cut by CC120 (controllers come
            // before notes at one offset), then eight keys go down.
            queues.push(queue(P::Mode.id(), vec![(0, mode as f64 / 2.0)]));
            queues.push(queue(midi_param_id(0, MidiKind::AllSoundOff), vec![(0, 1.0)]));
            for k in 0..8 {
                events.push(note_on_event(0, 0, 36 + 7 * k, (round * 10 + k as usize) as i32, 1.0));
            }
        }
        for (i, id) in swept.iter().enumerate() {
            let points =
                (0..16).map(|k| (k * 64, 0.5 + 0.4 * (((round * 16 + k as usize) as f64) * (0.01 + i as f64 * 0.003)).sin())).collect();
            queues.push(queue(id.id(), points));
        }
        match step {
            10 => queues.push(queue(P::Seed.id(), vec![(100, (round as f64 + 1.0) / 500.0)])),
            20 => queues.push(queue(P::Freeze.id(), vec![(0, 1.0)])),
            22 => queues.push(queue(P::Freeze.id(), vec![(0, 0.0)])),
            // The main thread loads a state between two calls (it may allocate; the call that takes it may not).
            30 => assert_eq!(set_component_state(&p, &worst.with(P::Mode, mode as f64).with(P::Seed, 9_000.0 + round as f64)), kResultOk),
            _ => {}
        }
        let changes = ComWrapper::new(Changes { queues }).to_com_ptr::<IParameterChanges>().unwrap();
        let list = ComWrapper::new(Events { events }).to_com_ptr::<IEventList>().unwrap();
        let mut out_ptrs = [out.l.as_mut_ptr(), out.r.as_mut_ptr()];
        let mut output = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs.as_mut_ptr() },
        };
        let mut data = bare(1024, changes.as_ptr(), list.as_ptr());
        data.processMode = ProcessModes_::kRealtime as i32;
        data.numOutputs = 1;
        data.outputs = &mut output;
        // SAFETY: every pointer in `data` refers to a live local for the duration of the call.
        let (r, heap) = alloc_guard::guarded(|| unsafe { p.processor.process(&mut data) });
        assert_eq!(r, kResultOk);
        assert_eq!(heap, alloc_guard::HeapUse::NONE, "round {round}: heap activity inside IAudioProcessor::process");
        assert!(out.l.iter().chain(out.r.iter()).all(|v| v.is_finite() && v.abs() <= 0.99));
        // What the call did, read like the editor reads it (outside the guard).
        let (meter, _) = port.meter().unwrap().expect("a complete reading");
        assert!(meter.ticks > ticks, "round {round}: every 1024-frame call at 48 kHz holds at least one field tick");
        let frozen = meter.field_flags & field_flags::FROZEN != 0;
        assert_eq!(frozen, (20..22).contains(&step), "round {round}");
        if !frozen {
            assert_eq!(meter.steps_last_tick, 16, "round {round}: the tick ran the full 16 substeps");
            full_ticks += meter.ticks - ticks;
        }
        ticks = meter.ticks;
        assert_eq!(meter.voices, 8, "round {round}: eight voices");
        assert_eq!([meter.scan_voices, meter.spectrum_voices, meter.colony_voices][mode], 8, "round {round}: all on engine {mode}");
        by_engine[mode] += 1;
        assert_eq!((meter.solver_faults, meter.readout_faults, meter.voice_faults, meter.output_faults), (0, 0, 0, 0), "round {round}");
        assert_eq!((meter.rejected_calls, meter.malformed_events), (0, 0), "round {round}");
        while telemetry.take_frame(&mut frame) {
            pictures += 1;
            assert_eq!(frame.flags() & field_flags::AFTER_GAP, 0);
            reseeds += u32::from(frame.model_time() < 16.0 * 0.5 * 3.0 && frame.tick() > 4);
        }
        telemetry.drain_scope(|_, _| {});
    }
    assert_eq!(by_engine, [40, 40, 40]);
    assert_eq!(ticks, 120 * 1024 * 60 / 48_000, "153 ticks in 122 880 frames");
    assert!(full_ticks >= 140, "{full_ticks} of {ticks} ticks ran 16 substeps inside a guarded call");
    assert!(pictures >= 70, "{pictures} pictures of the field were written inside guarded calls");
    println!(
        "MOR-10 VST3 largest tick: {ticks} ticks, {full_ticks} of 16 substeps, {pictures} pictures, {reseeds} of them just after a reseed"
    );
    assert_eq!(reseeds, 6, "a new seed and a state load per engine: the field was written anew inside guarded calls");
    assert_eq!(telemetry.dropped().0, 0);
    deactivate(&p);
}

#[test]
fn process_does_not_allocate_or_free_under_a_storm_of_events() {
    // Evolution at its maximum, the editor's telemetry on and never drained
    // (so its rings fill and drop), dense notes (steals on almost every
    // call), automation of every parameter (the engine, the seed and Freeze
    // among them, so notes of all three engines sound and the field is
    // reseeded and frozen at random), controller queues, flushes, rejected
    // calls, restores, processing restarts and panics.
    let Linked { plugin: p, port, .. } = linked();
    let worst = ParamValues::default().with(P::Evolution, 480.0).with(P::Width, 1.0).with(P::Release, 50.0).with(P::Attack, 2.0);
    assert_eq!(set_component_state(&p, &worst), kResultOk);
    assert_eq!(activate(&p, FS, 1024), kResultOk);
    port.telemetry().unwrap().set_enabled(true);
    let mut rng = Rng(5);
    let mut out = Stereo::silence(4096);
    let (mut sounding, mut rejected_rounds, mut flushes) = (0, 0, 0);
    let mut engines_heard = [false; 3];
    let (mut frozen_rounds, mut last_ticks) = (0, 0u32);
    for round in 0..96 {
        // Oversized-but-valid buffers too: 4096 frames with a declared maximum of 1024.
        let frames = [1usize, 7, 64, 127, 256, 1024, 0, 4096][round % 8];
        // Build the host objects outside the guarded call.
        let count = match round % 12 {
            11 => 4_500,
            5 => 1_300,
            _ => 40 + round,
        };
        let mut points: Vec<Vec<(i32, f64)>> = vec![Vec::new(); PARAM_COUNT + 5];
        let mut events = Vec::new();
        let mut offsets: Vec<i32> = (0..count).map(|_| rng.below(frames.max(1) as u64) as i32).collect();
        offsets.sort();
        for (i, at) in offsets.into_iter().enumerate() {
            match rng.below(8) {
                0..=3 => events.push(note_on_event(
                    at,
                    rng.below(16) as i16,
                    60 + rng.below(40) as i16,
                    if rng.below(3) == 0 { -1 } else { (round * 10_000 + i) as i32 },
                    rng.unit() as f32,
                )),
                4 => events.push(note_off_event(at, rng.below(16) as i16, 60 + rng.below(40) as i16, -1)),
                5 => points[PARAM_COUNT + rng.below(5) as usize].push((at, rng.unit())),
                _ => points[rng.below(PARAM_COUNT as u64) as usize].push((at, rng.unit())),
            }
        }
        let queues: Vec<ComPtr<IParamValueQueue>> = points
            .into_iter()
            .enumerate()
            .filter(|(_, pts)| !pts.is_empty())
            .map(|(i, pts)| {
                let id = if i < PARAM_COUNT {
                    DESCRIPTORS[i].id.id()
                } else {
                    let kinds =
                        [MidiKind::PitchBend, MidiKind::Sustain, MidiKind::AllSoundOff, MidiKind::ResetControllers, MidiKind::AllNotesOff];
                    midi_param_id((round % 16) as u8, kinds[i - PARAM_COUNT])
                };
                ComWrapper::new(Queue { id, points: pts, claim: 0 }).to_com_ptr::<IParamValueQueue>().unwrap()
            })
            .collect();
        let changes = ComWrapper::new(Changes { queues }).to_com_ptr::<IParameterChanges>().unwrap();
        let list = ComWrapper::new(Events { events }).to_com_ptr::<IEventList>().unwrap();
        // Things the other threads do between calls (they may allocate; the call that answers them may not).
        if round % 16 == 3 {
            assert_eq!(
                set_component_state(&p, &worst.with(P::Feed, 0.01 + 0.07 * rng.unit()).with(P::Mode, (round / 16 % 3) as f64)),
                kResultOk
            );
        }
        if round % 16 == 9 {
            port.panic();
        }
        let mut out_ptrs = [out.l.as_mut_ptr(), out.r.as_mut_ptr()];
        let mut output = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 { channelBuffers32: out_ptrs.as_mut_ptr() },
        };
        let mut data = bare(frames as i32, changes.as_ptr(), list.as_ptr());
        data.processMode = ProcessModes_::kRealtime as i32;
        data.numOutputs = 1;
        data.outputs = &mut output;
        let restart = round % 32 == 20;
        // SAFETY: every pointer in `data` refers to a live local for the duration of the call.
        let (r, heap) = alloc_guard::guarded(|| unsafe {
            if restart {
                // Processing restarts, on the audio thread as some hosts call it.
                p.processor.setProcessing(1);
            }
            let r = p.processor.process(&mut data);
            (r, p.processor.getTailSamples(), p.processor.getLatencySamples())
        });
        assert_eq!(r.0, kResultOk);
        assert_eq!(r.2, 0);
        assert_eq!(
            heap,
            alloc_guard::HeapUse::NONE,
            "round {round} ({frames} frames, {count} events): heap activity inside IAudioProcessor::process"
        );
        assert!(out.l[..frames].iter().chain(out.r[..frames].iter()).all(|v| v.is_finite() && v.abs() <= 0.99));
        sounding += usize::from(frames > 0 && output.silenceFlags == 0);
        rejected_rounds += usize::from(count > 4096);
        flushes += usize::from(frames == 0);
        let (meter, _) = port.meter().unwrap().expect("a complete reading");
        for (heard, voices) in engines_heard.iter_mut().zip([meter.scan_voices, meter.spectrum_voices, meter.colony_voices]) {
            *heard |= voices > 0;
        }
        frozen_rounds += usize::from(meter.field_flags & field_flags::FROZEN != 0);
        assert!(meter.ticks >= last_ticks);
        last_ticks = meter.ticks;
    }
    assert!(sounding > 40 && rejected_rounds == 8 && flushes == 12, "{sounding} {rejected_rounds} {flushes}: the load was real");
    assert!(engines_heard.iter().all(|h| *h), "voices of all three engines sounded: {engines_heard:?}");
    assert!(frozen_rounds > 0 && frozen_rounds < 90, "the field was frozen in some calls and not in others: {frozen_rounds}");
    // 66 900 frames were asked for, the rejected calls' among them: the field clock counted them all.
    assert_eq!(last_ticks, 66_900 * 60 / 48_000, "the field ticked through every call, rejected ones included");
    let (meter, _) = port.meter().unwrap().expect("a complete reading");
    assert!(meter.steals > 100, "voices were stolen: {}", meter.steals);
    assert_eq!(meter.rejected_calls, 8, "the over-budget calls were rejected, and only those");
    assert_eq!(
        (meter.solver_faults, meter.readout_faults, meter.voice_faults, meter.output_faults, meter.ledger_overflows),
        (0, 0, 0, 0, 0)
    );
    assert_eq!(meter.note_ends_dropped, 0, "VST3 has no note-end event: the adapter empties the engine's queue in every call");
    let (lost_frames, lost_scope) = port.telemetry().unwrap().dropped();
    assert!(lost_frames > 0 && lost_scope > 0, "the rings filled and dropped ({lost_frames}, {lost_scope}): telemetry pressure was real");
    deactivate(&p);
}

#[test]
fn instances_are_independent_and_release_cleanly() {
    let module = load_module();
    let a = instantiate(&module);
    let b = instantiate(&module);
    assert_eq!(activate(&a, FS, 256), kResultOk);
    assert_eq!(activate(&b, FS, 256), kResultOk);
    let mut t = Timeline::new();
    t.at(0, native_on(0, 60, 1, 1.0));
    t.at(0, EventKind::Sustain { channel: 0, down: true });
    t.at(0, EventKind::PitchBend { channel: 0, value: 1.0 });
    t.at(0, EventKind::Param { id: P::Evolution, plain: 300.0 });
    t.at(0, EventKind::Param { id: P::Seed, plain: 5.0 });
    let (out_a, _) = run(&a.processor, &mut t, 24_000, &[256]);
    let mut none = Timeline::new();
    let (out_b, flags) = run(&b.processor, &mut none, 24_000, &[256]);
    assert!(out_a.peak() > 0.01);
    assert_eq!(out_b.peak(), 0.0, "the second instance heard nothing of the first");
    assert!(flags.iter().all(|f| *f == 0b11), "silent, and flagged so, while its field evolves");
    assert_eq!(component_state(&b), PluginState::default().to_bytes());
    assert_ne!(component_state(&a), PluginState::default().to_bytes());
    // The same note in both now: `b` plays the default patch on its own field, which has
    // evolved for half a second of silence, untouched by `a`'s note, seed and rate.
    let mut note = Timeline::new();
    note.at(0, native_on(0, 64, 2, 1.0));
    let (got, _) = run(&b.processor, &mut note, 4_096, &[256]);
    let mut e = engine(FS, &ParamValues::default());
    render_into(&mut e, &mut Timeline::new(), 24_000, &[256]);
    assert!(got.bit_equal(&render_into(&mut e, &mut note, 4_096, &[256]).0), "the second instance's field is its own");
    assert!(
        !got.bit_equal(&render(&ParamValues::default(), FS, &mut note, 4_096, &[256]).0),
        "and it evolved while the instance was silent"
    );
    deactivate(&a);
    deactivate(&b);
    // Many create/destroy cycles, connected and released in every order:
    // nothing leaks into later instances and nothing crashes on release.
    for round in 0..60 {
        let p = instantiate(&module);
        let (pc, cc) = (p.component.cast::<IConnectionPoint>().unwrap(), p.controller.cast::<IConnectionPoint>().unwrap());
        // SAFETY: plain lifecycle calls on valid objects.
        unsafe {
            assert_eq!(pc.connect(cc.as_ptr()), kResultOk);
            assert_eq!(cc.connect(pc.as_ptr()), kResultOk);
        }
        assert_eq!(activate(&p, FS, 64), kResultOk);
        if round % 2 == 0 {
            let mut t = Timeline::new();
            t.at(0, native_on(0, 60, 1, 1.0));
            assert!(run(&p.processor, &mut t, 128, &[64]).0.peak() > 0.0);
        }
        if round % 3 != 0 {
            deactivate(&p);
        }
        // SAFETY: plain lifecycle calls.
        unsafe {
            if round % 4 < 2 {
                pc.disconnect(cc.as_ptr());
                cc.disconnect(pc.as_ptr());
            }
            if round % 2 == 0 {
                p.controller.terminate();
                p.component.terminate();
            } else {
                p.component.terminate();
                p.controller.terminate();
            }
        }
        let Plugin { component, processor, controller } = p;
        if round % 3 == 0 {
            drop((controller, cc, pc, processor, component));
        } else {
            drop((pc, processor, component, cc, controller));
        }
    }
}

/// References held on a COM object right now: one is added and given back,
/// and the release reports what is left.
fn refs<I: Interface>(object: &ComPtr<I>) -> u32 {
    let raw = object.as_ptr() as *mut FUnknown;
    // SAFETY: every COM interface begins with `FUnknown`'s three methods; the object is alive (`object` holds a reference).
    unsafe {
        ((*(*raw).vtbl).addRef)(raw);
        ((*(*raw).vtbl).release)(raw)
    }
}

/// Gives up `object`'s reference and returns what the release reports is left.
fn release<I: Interface>(object: ComPtr<I>) -> u32 {
    let raw = object.into_raw() as *mut FUnknown;
    // SAFETY: as in `refs`; the reference released here is the one `object` owned.
    unsafe { ((*(*raw).vtbl).release)(raw) }
}

/// A host frame without a run loop.
struct PlainFrame;

impl Class for PlainFrame {
    type Interfaces = (IPlugFrame,);
}

impl IPlugFrameTrait for PlainFrame {
    unsafe fn resizeView(&self, _view: *mut IPlugView, _newSize: *mut ViewRect) -> tresult {
        kResultOk
    }
}

#[test]
fn com_reference_counts_are_balanced_at_teardown() {
    // Through the loaded module: every reference the plugin takes on a host
    // object is given back, every reference the host holds on a plugin
    // object is the only thing that keeps it alive, and the last release of
    // each object reports zero.
    let Module { factory, _lib: lib } = load_module();
    assert_eq!(refs(&factory), 1);
    let component = create::<IComponent>(&factory, &PROCESSOR_CID).expect("processor");
    let controller = create::<IEditController>(&factory, &CONTROLLER_CID).expect("controller");
    assert_eq!(
        (refs(&component), refs(&controller), refs(&factory)),
        (1, 1, 1),
        "createInstance hands out one reference; instances do not hold the factory"
    );
    let processor = component.cast::<IAudioProcessor>().expect("IAudioProcessor");
    let (pc, cc) = (component.cast::<IConnectionPoint>().unwrap(), controller.cast::<IConnectionPoint>().unwrap());
    assert_eq!((refs(&component), refs(&controller)), (3, 2), "queryInterface adds one reference per interface handed out");
    // A refused query adds none.
    assert!(component.cast::<IEditController>().is_none() && controller.cast::<IAudioProcessor>().is_none());
    assert_eq!((refs(&component), refs(&controller)), (3, 2));
    let p = Plugin { component, processor, controller };
    // SAFETY: the lifecycle a host runs, with valid objects throughout.
    unsafe {
        assert_eq!(p.component.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(p.controller.initialize(std::ptr::null_mut()), kResultOk);
        assert_eq!(pc.connect(cc.as_ptr()), kResultOk);
        assert_eq!(cc.connect(pc.as_ptr()), kResultOk);
        assert_eq!(
            (refs(&p.component), refs(&p.controller)),
            (3, 2),
            "connecting keeps no reference on the peer (and the link message was released)"
        );

        // The component handler: held while set, given back when replaced, cleared or at terminate.
        let new_handler = || {
            let object = ComWrapper::new(Handler { log: Arc::new(Mutex::new(Vec::new())), reenter: RefCell::new(None) });
            object.to_com_ptr::<IComponentHandler>().unwrap()
        };
        let (handler, other) = (new_handler(), new_handler());
        assert_eq!((refs(&handler), refs(&other)), (1, 1));
        assert_eq!(p.controller.setComponentHandler(handler.as_ptr()), kResultOk);
        assert_eq!(refs(&handler), 2);
        assert_eq!(p.controller.setComponentHandler(handler.as_ptr()), kResultOk);
        assert_eq!(refs(&handler), 2, "setting the same handler again does not leak a reference");
        assert_eq!(p.controller.setComponentHandler(other.as_ptr()), kResultOk);
        assert_eq!((refs(&handler), refs(&other)), (1, 2));
        assert_eq!(p.controller.setComponentHandler(std::ptr::null_mut()), kResultOk);
        assert_eq!((refs(&handler), refs(&other)), (1, 1));
        assert_eq!(p.controller.setComponentHandler(handler.as_ptr()), kResultOk);

        // Streams are used during the call and not kept.
        let (_keep, bytes) = stream(&PluginState::new(other_patch()).to_bytes());
        let before = refs(&bytes);
        assert_eq!(p.component.setState(bytes.as_ptr()), kResultOk);
        let (_keep2, again) = stream(&PluginState::new(other_patch()).to_bytes());
        assert_eq!(p.controller.setComponentState(again.as_ptr()), kResultOk);
        let (_keep3, sink) = stream(&[]);
        assert_eq!(p.component.getState(sink.as_ptr()), kResultOk);
        assert_eq!(p.controller.getState(sink.as_ptr()), kResultOk);
        assert_eq!((refs(&bytes), refs(&again), refs(&sink)), (before, before, before));

        // The objects of a processing call are used during the call and not kept.
        assert_eq!(activate(&p, FS, 256), kResultOk);
        let queue = ComWrapper::new(Queue { id: P::Width.id(), points: vec![(0, 0.9), (100, 0.1)], claim: 0 })
            .to_com_ptr::<IParamValueQueue>()
            .unwrap();
        let changes = ComWrapper::new(Changes { queues: vec![queue.clone()] }).to_com_ptr::<IParameterChanges>().unwrap();
        let events = ComWrapper::new(Events { events: vec![note_on_event(0, 0, 60, 1, 1.0)] }).to_com_ptr::<IEventList>().unwrap();
        let counts = (refs(&queue), refs(&changes), refs(&events));
        assert_eq!(counts, (2, 1, 1));
        let (mut l, mut r) = ([0.0f32; 256], [0.0f32; 256]);
        for frames in [256, 0, 256] {
            let mut ptrs = [l.as_mut_ptr(), r.as_mut_ptr()];
            let mut bus = AudioBusBuffers {
                numChannels: 2,
                silenceFlags: 0,
                __field0: AudioBusBuffers__type0 { channelBuffers32: ptrs.as_mut_ptr() },
            };
            let mut data = bare(frames, changes.as_ptr(), events.as_ptr());
            data.numOutputs = 1;
            data.outputs = &mut bus;
            assert_eq!(p.processor.process(&mut data), kResultOk);
            assert_eq!((refs(&queue), refs(&changes), refs(&events)), counts, "a {frames}-frame call kept a host object");
        }
        assert!(l.iter().any(|v| *v != 0.0));

        // A view: one reference out of `createView`; the frame is held while set and given back.
        let view = ComPtr::from_raw(p.controller.createView(c"editor".as_ptr())).expect("the editor view");
        assert_eq!((refs(&view), refs(&p.controller)), (1, 2), "the view is its own object and holds no COM reference on the controller");
        let scale = view.cast::<IPlugViewContentScaleSupport>().expect("IPlugViewContentScaleSupport");
        assert_eq!(refs(&view), 2);
        assert_eq!(scale.setContentScaleFactor(1.5), kResultOk);
        assert_ne!(scale.setContentScaleFactor(f32::NAN), kResultOk);
        assert_ne!(scale.setContentScaleFactor(0.0), kResultOk);
        let mut rect = ViewRect { left: 0, top: 0, right: 0, bottom: 0 };
        assert_eq!(view.getSize(&mut rect), kResultOk);
        assert_eq!(
            (rect.right, rect.bottom),
            ((mor_editor::INITIAL_SIZE.0 as f64 * 1.5) as i32, (mor_editor::INITIAL_SIZE.1 as f64 * 1.5) as i32)
        );
        drop(scale);
        let frame = ComWrapper::new(PlainFrame).to_com_ptr::<IPlugFrame>().unwrap();
        assert_eq!(refs(&frame), 1);
        assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
        assert_eq!(refs(&frame), 2);
        assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
        assert_eq!(refs(&frame), 2);
        assert_eq!(view.setFrame(std::ptr::null_mut()), kResultOk);
        assert_eq!(refs(&frame), 1);
        assert_eq!(view.setFrame(frame.as_ptr()), kResultOk);
        assert_eq!(view.removed(), kResultOk, "removing a view that was never attached is harmless");
        assert_eq!(release(view), 0, "the view is gone with its last reference");
        assert_eq!(refs(&frame), 1, "and it gave the frame back");
        assert!(p.controller.createView(c"something else".as_ptr()).is_null());

        // Teardown, in the order a host uses.
        deactivate(&p);
        assert_eq!(pc.disconnect(cc.as_ptr()), kResultOk);
        assert_eq!(cc.disconnect(pc.as_ptr()), kResultOk);
        assert_eq!(p.controller.terminate(), kResultOk);
        assert_eq!(p.component.terminate(), kResultOk);
        assert_eq!((refs(&handler), refs(&other)), (1, 1), "terminate gave the handler back");
        assert_eq!((refs(&p.component), refs(&p.controller)), (3, 2), "nothing inside the plugin holds its own objects");
    }
    let Plugin { component, processor, controller } = p;
    assert_eq!(release(pc), 2);
    assert_eq!(release(processor), 1);
    assert_eq!(release(component), 0, "the processor is destroyed by its last release");
    assert_eq!(release(cc), 1);
    assert_eq!(release(controller), 0, "the controller is destroyed by its last release");
    // A second factory object is a second object; each is destroyed by its own last release.
    // SAFETY: the module's documented entry point, called with its documented signature.
    let second = unsafe {
        let get: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> =
            lib.as_ref().expect("a loaded library").get(b"GetPluginFactory\0").unwrap();
        ComPtr::from_raw(get()).expect("factory")
    };
    assert_eq!((refs(&second), refs(&factory)), (1, 1));
    assert_eq!(release(second), 0);
    assert_eq!(release(factory), 0);
    let exit_name: &[u8] = if cfg!(windows) { b"ExitDll\0" } else { b"ModuleExit\0" };
    // SAFETY: the module's documented exit point; no object of the module is alive.
    unsafe {
        let exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.as_ref().unwrap().get(exit_name).unwrap();
        assert!(exit());
    }
    drop(lib);
}

// ---- The controller's editor path, in process -----------------------------
//
// The editor port is not part of the VST3 ABI, so these tests use the same
// controller class through the crate's library target: a real COM object
// with a real `IComponentHandler` attached.

struct Handler {
    log: Arc<Mutex<Vec<String>>>,
    /// Calls straight back into the controller from inside the handler, as some hosts do.
    reenter: RefCell<Option<ComPtr<IEditController>>>,
}

impl Class for Handler {
    type Interfaces = (IComponentHandler,);
}

impl Handler {
    fn note(&self, line: String) {
        self.log.lock().unwrap().push(line);
        if let Some(c) = self.reenter.borrow().as_ref() {
            let (_w, s) = stream(&[]);
            // SAFETY: valid stream; a re-entrant call a host is allowed to make.
            assert_eq!(unsafe { c.getState(s.as_ptr()) }, kResultOk, "getState from inside the handler must not deadlock");
        }
    }
}

impl IComponentHandlerTrait for Handler {
    unsafe fn beginEdit(&self, id: ParamID) -> tresult {
        self.note(format!("begin {id}"));
        kResultOk
    }
    unsafe fn performEdit(&self, id: ParamID, valueNormalized: ParamValue) -> tresult {
        self.note(format!("perform {id} {valueNormalized:.6}"));
        kResultOk
    }
    unsafe fn endEdit(&self, id: ParamID) -> tresult {
        self.note(format!("end {id}"));
        kResultOk
    }
    unsafe fn restartComponent(&self, _flags: int32) -> tresult {
        kResultOk
    }
}

#[test]
fn editor_edits_reach_the_host_as_gestures_and_a_restore_supersedes_queued_ones() {
    let wrapper = ComWrapper::new(morphogenesis_vst3::Controller::new());
    let shared = wrapper.shared().clone();
    let controller = wrapper.to_com_ptr::<IEditController>().unwrap();
    let log = Arc::new(Mutex::new(Vec::new()));
    let handler = ComWrapper::new(Handler { log: log.clone(), reenter: RefCell::new(Some(controller.clone())) });
    let handler_ptr = handler.to_com_ptr::<IComponentHandler>().unwrap();
    // SAFETY: valid handler pointer.
    assert_eq!(unsafe { controller.setComponentHandler(handler_ptr.as_ptr()) }, kResultOk);
    let port = morphogenesis_vst3::editor_port(&shared);
    let take = || std::mem::take(&mut *log.lock().unwrap());

    // A gesture: nothing reaches the host from inside begin/set/end, everything at frame_done, each exactly once.
    assert!(port.begin(P::Evolution));
    port.set(P::Evolution, 300.0);
    port.end(P::Evolution);
    assert!(take().is_empty(), "the port only queues: the host is never called while the editor is mid-frame");
    assert_eq!(port.param(P::Evolution), 300.0, "the editor sees its own value at once");
    port.frame_done();
    let n = P::Evolution.desc().to_normalized(300.0);
    assert_eq!(n, 0.625);
    assert_eq!(take(), vec!["begin 105".to_owned(), format!("perform 105 {n:.6}"), "end 105".to_owned()]);
    port.frame_done();
    assert!(take().is_empty(), "delivered once");
    // A discrete parameter travels as the normalized value of its whole number.
    assert!(port.begin(P::Mode));
    port.set(P::Mode, 1.7);
    port.end(P::Mode);
    port.frame_done();
    assert_eq!(take(), vec!["begin 100".to_owned(), "perform 100 1.000000".to_owned(), "end 100".to_owned()]);
    assert_eq!(port.param(P::Mode), 2.0);
    // The editor's Reseed button: the seed plus one, as an ordinary gesture of the Seed parameter.
    let seed = port.param(P::Seed);
    assert!(port.begin(P::Seed));
    port.set(P::Seed, seed + 1.0);
    port.end(P::Seed);
    port.frame_done();
    let n = P::Seed.desc().to_normalized(2_027.0);
    assert_eq!(take(), vec!["begin 107".to_owned(), format!("perform 107 {n:.6}"), "end 107".to_owned()]);
    assert_eq!(P::Seed.desc().sanitize_normalized(n), Some(2_027.0), "and the host's normalized value is that seed again");
    // A non-finite value from the editor is not an edit.
    assert!(port.begin(P::Width));
    port.set(P::Width, f64::NAN);
    port.end(P::Width);
    port.frame_done();
    assert_eq!(take(), vec!["begin 115".to_owned(), "end 115".to_owned()]);
    assert_eq!(port.param(P::Width), 0.3);

    // An edit queued before a component state arrives must not override it.
    assert!(port.begin(P::Width));
    port.set(P::Width, 0.85);
    let (_w, s) = stream(&PluginState::new(ParamValues::default().with(P::Width, 0.1)).to_bytes());
    // SAFETY: valid stream for the call.
    assert_eq!(unsafe { controller.setComponentState(s.as_ptr()) }, kResultOk);
    assert_eq!(port.restore_generation(), 1);
    port.end(P::Width);
    port.frame_done();
    assert_eq!(take(), vec!["begin 115".to_owned(), "end 115".to_owned()], "the stale value is dropped, the gesture still closes");
    assert_eq!(port.param(P::Width), 0.1, "the restored value stands");
    // SAFETY: plain query.
    assert!((unsafe { controller.getParamNormalized(P::Width.id()) } - P::Width.desc().to_normalized(0.1)).abs() < 1e-12);

    // Host automation (setParamNormalized) is shown by the editor and never echoed.
    // SAFETY: plain call.
    assert_eq!(unsafe { controller.setParamNormalized(P::ScanX.id(), 1.0) }, kResultOk);
    assert_eq!(port.param(P::ScanX), 1.0);
    port.frame_done();
    assert!(take().is_empty());

    // A flood with no delivery: bounded, counted, gestures whole.
    let mut accepted = 0;
    for i in 0..20_000 {
        if port.begin(P::Feed) {
            accepted += 1;
            port.set(P::Feed, 0.01 + 0.07 * (i % 50) as f64 / 50.0);
            port.end(P::Feed);
        }
    }
    assert!(accepted > 500 && accepted < 20_000 && port.rejected_edits() > 0);
    port.frame_done();
    let lines = take();
    assert_eq!(lines.iter().filter(|l| l.starts_with("begin")).count(), accepted);
    assert_eq!(lines.iter().filter(|l| l.starts_with("end")).count(), accepted);
    let mut open = false;
    for line in lines.iter() {
        match line.split(' ').next().unwrap() {
            "begin" => {
                assert!(!open);
                open = true;
            }
            "perform" => assert!(open, "a value outside a gesture"),
            _ => {
                assert!(open);
                open = false;
            }
        }
    }
    assert!(!open);
    // Break the reference cycle of the test fixture before it is dropped.
    *handler.reenter.borrow_mut() = None;
    // SAFETY: plain lifecycle calls.
    unsafe {
        controller.setComponentHandler(std::ptr::null_mut());
        controller.terminate();
    }
}
