//! Three ways to play the instrument from the tools, behind one trait: the
//! core engine directly, the packaged CLAP binary through `clap_entry`, and
//! the packaged VST3 binary through `GetPluginFactory`. `bench`, `soak` and
//! `abi-smoke` drive all three with the same canonical events.
//!
//! Each format delivers an event in its own representation (a CLAP
//! parameter event carries a plain value, a VST3 point a normalized one,
//! MIDI controllers arrive as MIDI bytes or as hidden parameters).
//! [`Instrument::canonical`] says what the engine receives when a list of
//! events is sent through a format, computed with the core's own conversion
//! functions, so a reference engine can be fed exactly that.
//!
//! The CLAP and VST3 host code is adapted from Attractor's
//! `xtask/src/abi.rs` (ADR 0001, provenance).
#![allow(clippy::unnecessary_cast)] // binding integer types differ per platform
#![allow(clippy::unnecessary_mut_passed)] // host extension wrappers differ in which calls take `&mut`

use crate::Res;
use clack_extensions::latency::PluginLatency;
use clack_extensions::state::PluginState as ClapState;
use clack_extensions::tail::{PluginTail, TailLength};
use clack_host::events::event_types::{MidiEvent, NoteChokeEvent, NoteOffEvent, NoteOnEvent, ParamValueEvent};
use clack_host::events::io::EventBuffer as ClapEvents;
use clack_host::events::Pckn;
use clack_host::prelude::*;
use clack_host::process::StartedPluginAudioProcessor;
use clack_host::utils::ClapId;
use mor_core::engine::{Engine, Meter, PrepareSpec, Tail};
use mor_core::midi::{decode_midi1, EventBuffer, EventKind, RANK_NOTE};
use mor_core::params::ParamValues;
use mor_core::readout::telemetry::FieldFrame;
use mor_core::rt::Telemetry;
use mor_core::state::PluginState;
use morphogenesis_vst3::{midi_event, midi_param_id, MidiKind};
use std::ffi::{c_void, CString};
use std::path::{Path, PathBuf};
use vst3::Steinberg::Vst::Event as VstEvent;
use vst3::Steinberg::Vst::*;
use vst3::Steinberg::*;
use vst3::{Class, ComPtr, ComWrapper, Interface};

/// An event with its offset inside a block.
pub type Ev = (u32, EventKind);

/// What an instrument said about one block.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Block {
    /// The instrument's own statement that every sample of the block is
    /// zero (the engine's status, the VST3 silence flags); `None` where the
    /// host code cannot read one (CLAP).
    pub silent: Option<bool>,
    /// The instrument says it may be left alone until the next event (the
    /// engine's idle status, CLAP's `SLEEP`); `None` for VST3, which has no
    /// such return value.
    pub idle: Option<bool>,
}

/// An activated instrument.
pub trait Instrument {
    /// `core`, `CLAP` or `VST3`.
    fn label(&self) -> &'static str;
    /// What the engine receives when `events` are sent through this format, in the order it receives it.
    fn canonical(&self, events: &[Ev]) -> Vec<Ev>;
    /// Translates the block's events into the format's own structures (the host's work, not the plugin's).
    fn stage(&mut self, events: &[Ev]) -> Res<()>;
    /// The process call with the staged events: `left.len()` frames.
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) -> Res<Block>;
    /// What the other side of the plugin does between calls (the editor's reads, the host's event list).
    fn after(&mut self) {}
    /// Loads a state document between two calls; `Ok(false)` if the plugin refused it.
    fn load_bytes(&mut self, bytes: &[u8]) -> Res<bool>;
    fn save(&mut self) -> Res<Vec<u8>>;
    /// The format's reset: `Engine::reset` for the core, `clap_plugin.reset` for
    /// CLAP, deactivation and activation for VST3 (which has no reset call).
    fn reset(&mut self) -> Res<()>;
    /// What [`reset`](Self::reset) is for a reference engine.
    fn reset_reference(&self, engine: &mut Engine) -> Res<()>;
    /// The tail the plugin reports: `None` for an infinite one.
    fn tail(&mut self) -> Res<Option<u64>>;
    /// The instrument's own meter (taken) and whether something is sounding
    /// now, where the tools can read them: the core. `None` through an ABI.
    fn inspect(&mut self) -> Option<(Meter, bool)> {
        None
    }

    fn process(&mut self, events: &[Ev], left: &mut [f32], right: &mut [f32]) -> Res<Block> {
        self.stage(events)?;
        let block = self.run(left, right)?;
        self.after();
        Ok(block)
    }

    fn load(&mut self, values: &ParamValues) -> Res<()> {
        if self.load_bytes(&PluginState::new(*values).to_bytes())? {
            Ok(())
        } else {
            Err(format!("{}: a valid state document was refused", self.label()).into())
        }
    }
}

// ---- Core -------------------------------------------------------------------

/// The engine itself, with the telemetry an open editor turns on.
pub struct CoreHost {
    pub engine: Engine,
    pub telemetry: Telemetry,
    events: EventBuffer,
    frame: FieldFrame,
    /// Field frames the reader took.
    pub frames_read: u64,
}

impl CoreHost {
    pub fn new(rate: f64, max_block: usize, values: &ParamValues, telemetry: bool) -> Res<CoreHost> {
        let host = CoreHost {
            engine: Engine::new(PrepareSpec { sample_rate: rate, max_block }, values)?,
            telemetry: Telemetry::default(),
            events: EventBuffer::new(),
            frame: FieldFrame::new(),
            frames_read: 0,
        };
        host.telemetry.set_enabled(telemetry);
        Ok(host)
    }
}

impl Instrument for CoreHost {
    fn label(&self) -> &'static str {
        "core"
    }
    fn canonical(&self, events: &[Ev]) -> Vec<Ev> {
        events.to_vec()
    }
    fn stage(&mut self, events: &[Ev]) -> Res<()> {
        self.events.clear();
        for (at, kind) in events {
            self.events.push(*at, *kind);
        }
        Ok(())
    }
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) -> Res<Block> {
        let status = self.engine.process(&self.events, left, right);
        self.telemetry.publish(&mut self.engine);
        if status.rejected {
            return Err("the engine rejected a call".into());
        }
        Ok(Block { silent: Some(status.silent), idle: Some(status.idle) })
    }
    fn after(&mut self) {
        // The editor's side: every published frame and scope sample is taken, so the rings never fill.
        self.engine.drain_note_ends(|_| true);
        while self.telemetry.take_frame(&mut self.frame) {
            self.frames_read += 1;
        }
        self.telemetry.drain_scope(|_, _| {});
    }
    fn load_bytes(&mut self, bytes: &[u8]) -> Res<bool> {
        match PluginState::from_bytes(bytes) {
            Ok(state) => {
                self.engine.restore(&state.params);
                Ok(true)
            }
            Err(_) => Ok(false),
        }
    }
    fn save(&mut self) -> Res<Vec<u8>> {
        Ok(PluginState::new(*self.engine.values()).to_bytes())
    }
    fn reset(&mut self) -> Res<()> {
        self.engine.reset();
        Ok(())
    }
    fn reset_reference(&self, engine: &mut Engine) -> Res<()> {
        engine.reset();
        Ok(())
    }
    fn tail(&mut self) -> Res<Option<u64>> {
        Ok(match self.engine.tail() {
            Tail::Infinite => None,
            Tail::Frames(n) => Some(n),
        })
    }
    fn inspect(&mut self) -> Option<(Meter, bool)> {
        let sounding = self.engine.bank().is_sounding();
        Some((self.engine.take_meter(), sounding))
    }
}

// ---- CLAP -------------------------------------------------------------------

pub struct Shared;
impl<'a> SharedHandler<'a> for Shared {
    fn request_restart(&self) {}
    fn request_process(&self) {}
    fn request_callback(&self) {}
}
pub struct ToolHost;
impl HostHandlers for ToolHost {
    type Shared<'a> = Shared;
    type MainThread<'a> = ();
    type AudioProcessor<'a> = ();
}

/// The MIDI 1.0 bytes a controller event is sent as.
fn midi_bytes(kind: &EventKind) -> Option<[u8; 3]> {
    Some(match *kind {
        EventKind::Sustain { channel, down } => [0xB0 | channel, 64, if down { 127 } else { 0 }],
        EventKind::PitchBend { channel, value } => {
            let raw = if value >= 0.0 { 8192 + (value * 8191.0).round() as i32 } else { 8192 + (value * 8192.0).round() as i32 };
            let raw = raw.clamp(0, 16_383);
            [0xE0 | channel, (raw & 0x7F) as u8, (raw >> 7) as u8]
        }
        EventKind::AllSoundOff { channel } => [0xB0 | channel, 120, 0],
        EventKind::ResetControllers { channel } => [0xB0 | channel, 121, 0],
        EventKind::AllNotesOff { channel } => [0xB0 | channel, 123, 0],
        _ => return None,
    })
}

/// What the CLAP adapter hands the engine for one event: notes as native
/// CLAP notes, automation as plain values, controllers as MIDI 1.0.
fn clap_canonical(kind: &EventKind) -> Option<EventKind> {
    match *kind {
        EventKind::NoteOn { channel, key, note_id, velocity, .. } => {
            EventKind::note_on(channel as i32, key as i32, note_id, velocity as f64)
        }
        EventKind::NoteOff { addr, .. } => EventKind::note_off(addr.channel as i32, addr.key as i32, addr.note_id),
        EventKind::NoteChoke { addr } => EventKind::note_choke(addr.channel as i32, addr.key as i32, addr.note_id),
        EventKind::Param { id, plain } => id.desc().sanitize_plain(plain).map(|plain| EventKind::Param { id, plain }),
        _ => midi_bytes(kind).and_then(decode_midi1),
    }
}

fn clap_push(buf: &mut ClapEvents, time: u32, kind: &EventKind) {
    match *kind {
        EventKind::NoteOn { channel, key, note_id, velocity, .. } => {
            buf.push(&NoteOnEvent::new(time, Pckn::from_raw(0, channel as i16, key as i16, note_id), velocity as f64))
        }
        EventKind::NoteOff { addr, .. } => buf.push(&NoteOffEvent::new(time, Pckn::from_raw(0, addr.channel, addr.key, addr.note_id), 0.0)),
        EventKind::NoteChoke { addr } => buf.push(&NoteChokeEvent::new(time, Pckn::from_raw(0, addr.channel, addr.key, addr.note_id))),
        EventKind::Param { id, plain } => buf.push(&ParamValueEvent::new(time, ClapId::new(id.id()), Pckn::match_all(), plain)),
        _ => {
            if let Some(bytes) = midi_bytes(kind) {
                buf.push(&MidiEvent::new(time, 0, bytes))
            }
        }
    }
}

/// The packaged CLAP binary, loaded the way a host loads it.
pub struct ClapHost {
    processor: Option<StartedPluginAudioProcessor<ToolHost>>,
    pub plugin: PluginInstance<ToolHost>,
    pub entry: PluginEntry,
    ports: AudioPorts,
    staged: ClapEvents,
    out_events: ClapEvents,
}

impl ClapHost {
    /// Loads the binary, checks that it holds exactly this plugin, and creates an instance (not yet activated).
    pub fn load(path: &Path) -> Res<ClapHost> {
        // SAFETY: loads the plugin binary the user asked to verify or
        // measure; a broken file fails to load or fails the checks.
        let entry = unsafe { PluginEntry::load(path) }.map_err(|e| format!("{}: {e}", path.display()))?;
        let info = HostInfo::new("morphogenesis-xtask", "morphogenesis", "https://example.invalid", "0")?;
        let plugin = PluginInstance::<ToolHost>::new(|_| Shared, |_| (), &entry, &CString::new(mor_core::CLAP_ID)?, &info)?;
        Ok(ClapHost {
            processor: None,
            plugin,
            entry,
            ports: AudioPorts::with_capacity(2, 1),
            staged: ClapEvents::new(),
            out_events: ClapEvents::new(),
        })
    }

    pub fn activate(&mut self, rate: f64, max_block: usize) -> Res<()> {
        self.deactivate();
        let config = PluginAudioConfiguration { sample_rate: rate, min_frames_count: 1, max_frames_count: max_block as u32 };
        self.processor = Some(self.plugin.activate(|_, _| (), config)?.start_processing()?);
        Ok(())
    }

    pub fn deactivate(&mut self) {
        if let Some(processor) = self.processor.take() {
            self.plugin.deactivate(processor.stop_processing());
        }
    }

    pub fn latency(&mut self) -> Res<u32> {
        let mut handle = self.plugin.plugin_handle();
        Ok(handle.get_extension::<PluginLatency>().ok_or("no latency extension")?.get(&mut handle))
    }
}

impl Drop for ClapHost {
    fn drop(&mut self) {
        self.deactivate();
    }
}

impl Instrument for ClapHost {
    fn label(&self) -> &'static str {
        "CLAP"
    }
    fn canonical(&self, events: &[Ev]) -> Vec<Ev> {
        events.iter().filter_map(|(at, kind)| clap_canonical(kind).map(|k| (*at, k))).collect()
    }
    fn stage(&mut self, events: &[Ev]) -> Res<()> {
        self.staged.clear();
        for (at, kind) in events {
            clap_push(&mut self.staged, *at, kind);
        }
        Ok(())
    }
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) -> Res<Block> {
        let processor = self.processor.as_mut().ok_or("the CLAP plugin is not active")?;
        let mut audio =
            self.ports.with_output_buffers([AudioPortBuffer { latency: 0, channels: AudioPortBufferType::f32_output_only([left, right]) }]);
        let status = processor.process(
            &InputAudioBuffers::empty(),
            &mut audio,
            &InputEvents::from_buffer(&self.staged),
            &mut OutputEvents::from_buffer(&mut self.out_events),
            None,
            None,
        )?;
        Ok(Block { silent: None, idle: Some(status == ProcessStatus::Sleep) })
    }
    fn after(&mut self) {
        self.out_events.clear();
    }
    fn load_bytes(&mut self, bytes: &[u8]) -> Res<bool> {
        let mut handle = self.plugin.plugin_handle();
        let state = handle.get_extension::<ClapState>().ok_or("no state extension")?;
        Ok(state.load(&mut handle, &mut std::io::Cursor::new(bytes)).is_ok())
    }
    fn save(&mut self) -> Res<Vec<u8>> {
        let mut handle = self.plugin.plugin_handle();
        let state = handle.get_extension::<ClapState>().ok_or("no state extension")?;
        let mut bytes = Vec::new();
        state.save(&mut handle, &mut bytes)?;
        Ok(bytes)
    }
    fn reset(&mut self) -> Res<()> {
        self.processor.as_mut().ok_or("the CLAP plugin is not active")?.reset();
        Ok(())
    }
    fn reset_reference(&self, engine: &mut Engine) -> Res<()> {
        engine.reset();
        Ok(())
    }
    fn tail(&mut self) -> Res<Option<u64>> {
        let processor = self.processor.as_mut().ok_or("the CLAP plugin is not active")?;
        let handle = processor.plugin_handle();
        let tail = handle.get_extension::<PluginTail>().ok_or("no tail extension")?.get(&handle);
        Ok(match tail {
            TailLength::Infinite => None,
            TailLength::Finite(n) => Some(n as u64),
        })
    }
}

// ---- VST3 -------------------------------------------------------------------

/// Resolves a `.vst3` bundle directory to the binary inside it.
pub fn vst3_binary(path: &Path) -> Res<PathBuf> {
    if path.is_file() {
        return Ok(path.to_path_buf());
    }
    let stem = path.file_stem().and_then(|s| s.to_str()).ok_or("bad bundle name")?;
    let (arch, ext) = if cfg!(windows) { ("x86_64-win", "vst3") } else { ("x86_64-linux", "so") };
    let inner = path.join("Contents").join(arch).join(format!("{stem}.{ext}"));
    if inner.is_file() {
        Ok(inner)
    } else {
        Err(format!("bundle layout is wrong: {} not found", inner.display()).into())
    }
}

struct MemStream {
    data: std::cell::RefCell<Vec<u8>>,
    pos: std::cell::Cell<usize>,
}

impl Class for MemStream {
    type Interfaces = (IBStream,);
}

#[allow(non_snake_case)]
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
        self.data.borrow_mut().extend_from_slice(unsafe { std::slice::from_raw_parts(buffer as *const u8, n) });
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

struct Queue {
    id: u32,
    points: Vec<(i32, f64)>,
}

impl Class for Queue {
    type Interfaces = (IParamValueQueue,);
}

#[allow(non_snake_case)]
impl IParamValueQueueTrait for Queue {
    unsafe fn getParameterId(&self) -> ParamID {
        self.id
    }
    unsafe fn getPointCount(&self) -> int32 {
        self.points.len() as int32
    }
    unsafe fn getPoint(&self, index: int32, sampleOffset: *mut int32, value: *mut ParamValue) -> tresult {
        match self.points.get(index as usize) {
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

#[allow(non_snake_case)]
impl IParameterChangesTrait for Changes {
    unsafe fn getParameterCount(&self) -> int32 {
        self.queues.len() as int32
    }
    unsafe fn getParameterData(&self, index: int32) -> *mut IParamValueQueue {
        self.queues.get(index as usize).map(|q| q.as_ptr()).unwrap_or(std::ptr::null_mut())
    }
    unsafe fn addParameterData(&self, _id: *const ParamID, _index: *mut int32) -> *mut IParamValueQueue {
        std::ptr::null_mut()
    }
}

struct Events {
    events: Vec<VstEvent>,
}

impl Class for Events {
    type Interfaces = (IEventList,);
}

#[allow(non_snake_case)]
impl IEventListTrait for Events {
    unsafe fn getEventCount(&self) -> int32 {
        self.events.len() as int32
    }
    unsafe fn getEvent(&self, index: int32, e: *mut VstEvent) -> tresult {
        match self.events.get(index as usize) {
            Some(event) => {
                // SAFETY: the plugin passes a valid out-pointer.
                unsafe { *e = *event };
                kResultOk
            }
            None => kResultFalse,
        }
    }
    unsafe fn addEvent(&self, _e: *mut VstEvent) -> tresult {
        kNotImplemented
    }
}

/// How one event travels to a VST3 plugin.
enum Vst3Form {
    /// A point of a parameter queue: `(parameter ID, normalized value)`.
    Point(u32, f64),
    Note(VstEvent),
}

fn vst3_form(at: u32, kind: &EventKind) -> Option<Vst3Form> {
    let controller = |channel: u8, kind: MidiKind, value: f64| Some(Vst3Form::Point(midi_param_id(channel, kind), value));
    match *kind {
        EventKind::Param { id, plain } => Some(Vst3Form::Point(id.id(), id.desc().to_normalized(plain))),
        EventKind::Sustain { channel, down } => controller(channel, MidiKind::Sustain, if down { 1.0 } else { 0.0 }),
        EventKind::PitchBend { channel, value } => controller(channel, MidiKind::PitchBend, (value as f64 + 1.0) / 2.0),
        EventKind::AllSoundOff { channel } => controller(channel, MidiKind::AllSoundOff, 1.0),
        EventKind::ResetControllers { channel } => controller(channel, MidiKind::ResetControllers, 1.0),
        EventKind::AllNotesOff { channel } => controller(channel, MidiKind::AllNotesOff, 1.0),
        EventKind::NoteOn { channel, key, note_id, velocity, .. } => Some(Vst3Form::Note(VstEvent {
            busIndex: 0,
            sampleOffset: at as i32,
            ppqPosition: 0.0,
            flags: 0,
            r#type: Event_::EventTypes_::kNoteOnEvent as u16,
            __field0: Event__type0 {
                noteOn: vst3::Steinberg::Vst::NoteOnEvent {
                    channel: channel as i16,
                    pitch: key as i16,
                    tuning: 0.0,
                    velocity,
                    length: 0,
                    noteId: note_id,
                },
            },
        })),
        // VST3 has no wildcard note-off and no choke: those are not sent.
        EventKind::NoteOff { addr, .. } if addr.channel >= 0 && addr.key >= 0 => Some(Vst3Form::Note(VstEvent {
            busIndex: 0,
            sampleOffset: at as i32,
            ppqPosition: 0.0,
            flags: 0,
            r#type: Event_::EventTypes_::kNoteOffEvent as u16,
            __field0: Event__type0 {
                noteOff: vst3::Steinberg::Vst::NoteOffEvent {
                    channel: addr.channel,
                    pitch: addr.key,
                    velocity: 0.0,
                    noteId: addr.note_id,
                    tuning: 0.0,
                },
            },
        })),
        EventKind::NoteOff { .. } | EventKind::NoteChoke { .. } => None,
    }
}

/// What the VST3 adapter hands the engine for a block's events: automation
/// from normalized values, controllers through the hidden parameters, notes
/// as native notes; ordered by offset, then patch parameters by ascending
/// ID, controller parameters by ascending ID, notes in list order (TDD §8).
fn vst3_canonical(events: &[Ev]) -> Vec<Ev> {
    let mut buffer = EventBuffer::new();
    for (at, kind) in events {
        match (vst3_form(*at, kind), kind) {
            (Some(Vst3Form::Point(id, value)), EventKind::Param { id: param, .. }) => {
                if let Some(plain) = param.desc().sanitize_normalized(value) {
                    buffer.push_ranked(*at, id, EventKind::Param { id: *param, plain });
                }
            }
            (Some(Vst3Form::Point(id, value)), _) => {
                if let Some(event) = morphogenesis_vst3::midi_param(id).and_then(|(channel, kind)| midi_event(channel, kind, value)) {
                    buffer.push_ranked(*at, id, event);
                }
            }
            (Some(Vst3Form::Note(_)), EventKind::NoteOn { channel, key, note_id, velocity, .. }) => {
                if let Some(event) = EventKind::note_on(*channel as i32, *key as i32, (*note_id).max(-1), *velocity as f64) {
                    buffer.push_ranked(*at, RANK_NOTE, event);
                }
            }
            (Some(Vst3Form::Note(_)), EventKind::NoteOff { addr, .. }) => {
                if let Some(event) = EventKind::note_off(addr.channel as i32, addr.key as i32, addr.note_id.max(-1)) {
                    buffer.push_ranked(*at, RANK_NOTE, event);
                }
            }
            _ => {}
        }
    }
    buffer.sort();
    buffer.events().iter().map(|e| (e.offset, e.kind)).collect()
}

/// The packaged VST3 binary, loaded the way a host loads it.
pub struct Vst3Host {
    pub component: ComPtr<IComponent>,
    pub processor: ComPtr<IAudioProcessor>,
    pub controller: ComPtr<IEditController>,
    pub factory: ComPtr<IPluginFactory>,
    active: bool,
    rate: f64,
    max_block: usize,
    changes: Option<ComPtr<IParameterChanges>>,
    list: Option<ComPtr<IEventList>>,
    // Declared last: the library is unloaded after every interface is released.
    _lib: libloading::Library,
}

impl Vst3Host {
    /// Loads the binary, calls its module entry, and creates and initializes
    /// the processor and the controller (not yet activated).
    pub fn load(path: &Path) -> Res<Vst3Host> {
        let binary = vst3_binary(path)?;
        // SAFETY: loads the plugin binary the user asked to verify or
        // measure and calls its documented entry points with their
        // documented signatures; every COM call passes valid pointers to
        // live locals.
        unsafe {
            let lib = libloading::Library::new(&binary).map_err(|e| format!("{}: {e}", binary.display()))?;
            #[cfg(not(windows))]
            {
                let entry: libloading::Symbol<unsafe extern "system" fn(*mut c_void) -> bool> = lib.get(b"ModuleEntry\0")?;
                let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ModuleExit\0")?;
                if !entry(std::ptr::null_mut()) {
                    return Err("ModuleEntry returned false".into());
                }
            }
            #[cfg(windows)]
            {
                let entry: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"InitDll\0")?;
                let _exit: libloading::Symbol<unsafe extern "system" fn() -> bool> = lib.get(b"ExitDll\0")?;
                if !entry() {
                    return Err("InitDll returned false".into());
                }
            }
            let get: libloading::Symbol<unsafe extern "system" fn() -> *mut IPluginFactory> = lib.get(b"GetPluginFactory\0")?;
            let factory = ComPtr::from_raw(get()).ok_or("GetPluginFactory returned null")?;
            let mut obj: *mut c_void = std::ptr::null_mut();
            let iid = std::ptr::from_ref(&IComponent::IID).cast();
            if factory.createInstance(morphogenesis_vst3::PROCESSOR_CID.as_ptr(), iid, &mut obj) != kResultOk {
                return Err("createInstance(processor) failed".into());
            }
            let component = ComPtr::from_raw(obj as *mut IComponent).ok_or("null component")?;
            let processor = component.cast::<IAudioProcessor>().ok_or("no IAudioProcessor")?;
            let mut obj: *mut c_void = std::ptr::null_mut();
            let iid = std::ptr::from_ref(&IEditController::IID).cast();
            if factory.createInstance(morphogenesis_vst3::CONTROLLER_CID.as_ptr(), iid, &mut obj) != kResultOk {
                return Err("createInstance(controller) failed".into());
            }
            let controller = ComPtr::from_raw(obj as *mut IEditController).ok_or("null controller")?;
            if component.initialize(std::ptr::null_mut()) != kResultOk || controller.initialize(std::ptr::null_mut()) != kResultOk {
                return Err("initialize failed".into());
            }
            Ok(Vst3Host {
                component,
                processor,
                controller,
                factory,
                active: false,
                rate: 0.0,
                max_block: 0,
                changes: None,
                list: None,
                _lib: lib,
            })
        }
    }

    pub fn activate(&mut self, rate: f64, max_block: usize) -> Res<()> {
        self.deactivate();
        // SAFETY: documented call order with valid pointers to live locals.
        unsafe {
            let mut out = SpeakerArr::kStereo;
            let r = self.processor.setBusArrangements(std::ptr::null_mut(), 0, &mut out, 1);
            if r != kResultTrue && r != kResultOk {
                return Err("the arrangement \"no input, stereo output\" was refused".into());
            }
            let mut setup = ProcessSetup {
                processMode: ProcessModes_::kRealtime as i32,
                symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
                maxSamplesPerBlock: max_block as i32,
                sampleRate: rate,
            };
            if self.processor.setupProcessing(&mut setup) != kResultOk
                || self.component.setActive(1) != kResultOk
                || self.processor.setProcessing(1) != kResultOk
            {
                return Err("activation failed".into());
            }
        }
        (self.active, self.rate, self.max_block) = (true, rate, max_block);
        Ok(())
    }

    pub fn deactivate(&mut self) {
        if std::mem::take(&mut self.active) {
            // SAFETY: plain calls on valid interfaces, in the documented order.
            unsafe {
                self.processor.setProcessing(0);
                self.component.setActive(0);
            }
        }
    }

    pub fn latency(&mut self) -> u32 {
        // SAFETY: plain query on a valid interface.
        unsafe { self.processor.getLatencySamples() }
    }
}

impl Drop for Vst3Host {
    fn drop(&mut self) {
        self.deactivate();
        self.changes = None;
        self.list = None;
        // SAFETY: both objects were initialized in `load`; the interfaces are released when the fields drop.
        unsafe {
            self.controller.terminate();
            self.component.terminate();
        }
    }
}

impl Instrument for Vst3Host {
    fn label(&self) -> &'static str {
        "VST3"
    }
    fn canonical(&self, events: &[Ev]) -> Vec<Ev> {
        vst3_canonical(events)
    }
    fn stage(&mut self, events: &[Ev]) -> Res<()> {
        let mut notes = Vec::new();
        let mut points: Vec<(u32, i32, f64)> = Vec::new();
        for (at, kind) in events {
            match vst3_form(*at, kind) {
                Some(Vst3Form::Point(id, value)) => points.push((id, *at as i32, value)),
                Some(Vst3Form::Note(event)) => notes.push(event),
                None => {}
            }
        }
        let mut ids: Vec<u32> = Vec::new();
        for p in points.iter() {
            if !ids.contains(&p.0) {
                ids.push(p.0);
            }
        }
        let queues = ids
            .iter()
            .filter_map(|id| {
                let pts = points.iter().filter(|p| p.0 == *id).map(|p| (p.1, p.2)).collect();
                ComWrapper::new(Queue { id: *id, points: pts }).to_com_ptr::<IParamValueQueue>()
            })
            .collect();
        self.changes = Some(ComWrapper::new(Changes { queues }).to_com_ptr::<IParameterChanges>().ok_or("host object")?);
        self.list = Some(ComWrapper::new(Events { events: notes }).to_com_ptr::<IEventList>().ok_or("host object")?);
        Ok(())
    }
    fn run(&mut self, left: &mut [f32], right: &mut [f32]) -> Res<Block> {
        if !self.active {
            return Err("the VST3 plugin is not active".into());
        }
        let frames = left.len().min(right.len());
        let mut channels = [left.as_mut_ptr(), right.as_mut_ptr()];
        let mut bus = AudioBusBuffers {
            numChannels: 2,
            silenceFlags: 0,
            __field0: AudioBusBuffers__type0 { channelBuffers32: channels.as_mut_ptr() },
        };
        let mut data = ProcessData {
            processMode: ProcessModes_::kRealtime as i32,
            symbolicSampleSize: SymbolicSampleSizes_::kSample32 as i32,
            numSamples: frames as i32,
            numInputs: 0,
            numOutputs: 1,
            inputs: std::ptr::null_mut(),
            outputs: &mut bus,
            inputParameterChanges: self.changes.as_ref().map_or(std::ptr::null_mut(), |c| c.as_ptr()),
            outputParameterChanges: std::ptr::null_mut(),
            inputEvents: self.list.as_ref().map_or(std::ptr::null_mut(), |l| l.as_ptr()),
            outputEvents: std::ptr::null_mut(),
            processContext: std::ptr::null_mut(),
        };
        // SAFETY: `data` and everything it points to live until the call returns; both channels hold `frames` samples.
        if unsafe { self.processor.process(&mut data) } != kResultOk {
            return Err("VST3 process failed".into());
        }
        Ok(Block { silent: Some(bus.silenceFlags & 0b11 == 0b11), idle: None })
    }
    fn after(&mut self) {
        self.changes = None;
        self.list = None;
    }
    fn load_bytes(&mut self, bytes: &[u8]) -> Res<bool> {
        let stream = ComWrapper::new(MemStream { data: std::cell::RefCell::new(bytes.to_vec()), pos: std::cell::Cell::new(0) });
        let ptr = stream.to_com_ptr::<IBStream>().ok_or("host stream")?;
        // SAFETY: a valid stream for the duration of the call.
        Ok(unsafe { self.component.setState(ptr.as_ptr()) } == kResultOk)
    }
    fn save(&mut self) -> Res<Vec<u8>> {
        let stream = ComWrapper::new(MemStream { data: std::cell::RefCell::new(Vec::new()), pos: std::cell::Cell::new(0) });
        let ptr = stream.to_com_ptr::<IBStream>().ok_or("host stream")?;
        // SAFETY: a valid stream for the duration of the call.
        if unsafe { self.component.getState(ptr.as_ptr()) } != kResultOk {
            return Err("getState failed".into());
        }
        let bytes = stream.data.borrow().clone();
        Ok(bytes)
    }
    fn reset(&mut self) -> Res<()> {
        let (rate, max_block) = (self.rate, self.max_block);
        self.activate(rate, max_block)
    }
    fn reset_reference(&self, engine: &mut Engine) -> Res<()> {
        // Activation prepares a new engine from the patch as it stands.
        let values = *engine.values();
        *engine = Engine::new(engine.spec(), &values)?;
        Ok(())
    }
    fn tail(&mut self) -> Res<Option<u64>> {
        // SAFETY: plain query on a valid interface.
        let tail = unsafe { self.processor.getTailSamples() };
        Ok(if tail == kInfiniteTail { None } else { Some(tail as u64) })
    }
}

/// A NUL-terminated `char` array of a VST3 class record as text.
pub fn text(buf: &[std::ffi::c_char]) -> String {
    buf.iter().take_while(|c| **c != 0).map(|c| *c as u8 as char).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use mor_core::midi::{NoteAddr, Origin};
    use mor_core::params::ParamId as P;

    #[test]
    fn canonical_forms_are_what_each_adapter_computes() {
        let events: Vec<Ev> = vec![
            (0, EventKind::NoteOn { origin: Origin::Midi, channel: 2, key: 60, note_id: 5, velocity: 0.5 }),
            (0, EventKind::Param { id: P::Seed, plain: 77.0 }),
            (0, EventKind::Sustain { channel: 2, down: true }),
            (0, EventKind::Param { id: P::Feed, plain: 0.0333 }),
            (3, EventKind::PitchBend { channel: 0, value: 0.5 }),
            (3, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr { channel: 2, key: 60, note_id: 5 } }),
            (4, EventKind::NoteChoke { addr: NoteAddr::ALL }),
        ];
        // CLAP: order kept, notes become native, the bend is quantized to 14 bits.
        let clap: Vec<Ev> = events.iter().filter_map(|(at, kind)| clap_canonical(kind).map(|k| (*at, k))).collect();
        assert_eq!(clap.len(), events.len());
        assert!(matches!(clap[0].1, EventKind::NoteOn { origin: Origin::Native, note_id: 5, .. }));
        assert_eq!(clap[1].1, events[1].1);
        assert!(matches!(clap[4].1, EventKind::PitchBend { value, .. } if (value - 0.5).abs() < 1.0e-3));
        assert!(matches!(clap[6].1, EventKind::NoteChoke { .. }));
        // VST3: per offset the patch parameters by ID, then controllers, then notes; no choke.
        let vst3 = vst3_canonical(&events);
        assert_eq!(vst3.len(), events.len() - 1);
        assert!(matches!(vst3[0].1, EventKind::Param { id: P::Feed, .. }), "{vst3:?}");
        assert_eq!(vst3[1].1, EventKind::Param { id: P::Seed, plain: 77.0 });
        assert_eq!(vst3[2].1, EventKind::Sustain { channel: 2, down: true });
        assert!(matches!(vst3[3].1, EventKind::NoteOn { origin: Origin::Native, .. }));
        assert_eq!(vst3[4].1, EventKind::PitchBend { channel: 0, value: 0.5 });
        assert!(matches!(vst3[5].1, EventKind::NoteOff { origin: Origin::Native, .. }));
        // Full-scale bends are exact in both forms.
        for value in [-1.0f32, 0.0, 1.0] {
            let e = EventKind::PitchBend { channel: 1, value };
            assert_eq!(clap_canonical(&e), Some(e));
            assert_eq!(vst3_canonical(&[(0, e)]), vec![(0, e)]);
        }
    }
}
