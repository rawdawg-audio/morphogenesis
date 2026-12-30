//! Helpers shared by the MOR-05, MOR-06, MOR-07 and MOR-12 suites.
//!
//! Everything here drives the production [`Engine`] through its public API.
//! The rig, the event generators and the random patches are adapted from
//! Attractor's `at04_voices.rs`, `at05_events.rs` and `at12_resilience.rs`
//! (same owner, same licence; ADR 0001 records the provenance).
#![allow(dead_code)]

use mor_core::analysis::{RenderLog, Rng, Stereo, Timeline};
use mor_core::engine::{Engine, PrepareSpec};
use mor_core::envelope::Stage;
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
use mor_core::params::{Mode, ParamId as P, ParamValues, DESCRIPTORS};
use mor_core::voice::NoteEnd;

/// The rates the acceptance tests run at (TDD §3.4).
pub const RATES: [f64; 7] = [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];
/// The block sizes of the partition gate (TDD §12, MOR-05).
pub const PARTITIONS: [usize; 7] = [1, 7, 64, 127, 256, 511, 1024];

pub fn engine(fs: f64, values: &ParamValues) -> Engine {
    Engine::new(PrepareSpec { sample_rate: fs, max_block: 1024 }, values).expect("a supported rate")
}

/// The default patch playing `mode`.
pub fn patch(mode: Mode) -> ParamValues {
    ParamValues::default().with(P::Mode, mode.index() as f64)
}

/// Short envelope times, full sustain: lifecycles fit in a few thousand frames.
pub fn quick() -> ParamValues {
    ParamValues::default().with(P::Attack, 2.0).with(P::Decay, 2.0).with(P::Sustain, 1.0).with(P::Release, 10.0)
}

pub fn midi_on(channel: u8, key: u8) -> EventKind {
    EventKind::NoteOn { origin: Origin::Midi, channel, key, note_id: -1, velocity: 1.0 }
}

pub fn midi_on_v(channel: u8, key: u8, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Midi, channel, key, note_id: -1, velocity }
}

pub fn midi_off(channel: u8, key: u8) -> EventKind {
    EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(channel, key) }
}

pub fn native_on(channel: u8, key: u8, id: i32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id: id, velocity: 1.0 }
}

pub fn native_on_v(channel: u8, key: u8, id: i32, velocity: f32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel, key, note_id: id, velocity }
}

pub fn native_off(channel: i16, key: i16, id: i32) -> EventKind {
    EventKind::NoteOff { origin: Origin::Native, addr: NoteAddr { channel, key, note_id: id } }
}

pub fn param(id: P, plain: f64) -> EventKind {
    EventKind::Param { id, plain }
}

/// The committed field as bit patterns: `u` then `v`.
pub fn field_bits(e: &Engine) -> Vec<u64> {
    e.field().u().iter().chain(e.field().v().iter()).map(|x| x.to_bits()).collect()
}

/// `true` if both engines hold bit-identical committed fields.
pub fn same_field(a: &Engine, b: &Engine) -> bool {
    field_bits(a) == field_bits(b)
}

/// Processes `frames` frames with no events and returns the output.
pub fn run(e: &mut Engine, frames: usize) -> Stereo {
    play(e, &[], frames)
}

/// One call: `events` (offset, kind) in the order given, `frames` frames.
pub fn play(e: &mut Engine, events: &[(u32, EventKind)], frames: usize) -> Stereo {
    let mut buffer = EventBuffer::new();
    for (at, kind) in events {
        buffer.push(*at, *kind);
    }
    let mut out = Stereo::silence(frames);
    let status = e.process(&buffer, &mut out.l, &mut out.r);
    assert!(!status.rejected, "a valid call was rejected");
    out
}

/// Renders `frames` samples of `timeline` in blocks whose sizes cycle
/// through `partition`, like `analysis::render_into`, with one addition:
/// every `(sample, patch)` of `restores` is applied with [`Engine::restore`]
/// at that absolute sample, which is always made a block boundary (a state
/// load happens between two calls, TDD §8). Events at the sample of a
/// restore are delivered after it, as offset 0 of the next call.
pub fn render_with_restores(
    e: &mut Engine,
    timeline: &mut Timeline,
    frames: usize,
    partition: &[usize],
    restores: &[(usize, ParamValues)],
) -> (Stereo, RenderLog) {
    assert!(!partition.is_empty() && partition.iter().all(|n| *n > 0));
    let mut out = Stereo::silence(frames);
    let mut log = RenderLog::default();
    let mut buffer = EventBuffer::new();
    let events = timeline.events();
    let (mut next, mut pos, mut block, mut next_restore) = (0usize, 0usize, 0usize, 0usize);
    while pos < frames {
        while next_restore < restores.len() && restores[next_restore].0 <= pos {
            e.restore(&restores[next_restore].1);
            next_restore += 1;
        }
        let mut len = partition[block % partition.len()].min(frames - pos);
        if let Some((at, _)) = restores.get(next_restore) {
            len = len.min(*at - pos);
        }
        block += 1;
        buffer.clear();
        while next < events.len() && (events[next].0 as usize) < pos + len {
            buffer.push((events[next].0 as usize).saturating_sub(pos) as u32, events[next].1);
            next += 1;
        }
        e.process(&buffer, &mut out.l[pos..pos + len], &mut out.r[pos..pos + len]);
        e.drain_note_ends(|end| {
            log.note_ends.push((pos as u64 + end.offset as u64, *end));
            true
        });
        if e.last_block_silent() {
            log.silent_blocks += 1;
        }
        let meter = e.take_meter();
        log.meters.push(meter);
        log.last = meter;
        pos += len;
    }
    (out, log)
}

/// Note ends by absolute frame (the offset inside a call depends on the
/// partition; the absolute frame must not).
pub fn ends_of(log: &RenderLog) -> Vec<(u64, NoteEnd)> {
    log.note_ends.iter().map(|(at, e)| (*at, NoteEnd { offset: 0, ..*e })).collect()
}

/// An engine with a running frame count, an event buffer and a record of
/// ended notes.
pub struct Rig {
    pub e: Engine,
    buffer: EventBuffer,
    /// Ended notes with the absolute frame each ended at.
    pub ends: Vec<(u64, NoteEnd)>,
    pub now: u64,
    pub l: Vec<f32>,
    pub r: Vec<f32>,
}

impl Rig {
    pub fn new(v: &ParamValues) -> Rig {
        Rig::at(48_000.0, v)
    }

    pub fn at(fs: f64, v: &ParamValues) -> Rig {
        Rig { e: engine(fs, v), buffer: EventBuffer::new(), ends: Vec::new(), now: 0, l: Vec::new(), r: Vec::new() }
    }

    /// Applies `events` at the current frame and renders `frames` frames.
    pub fn play(&mut self, events: &[EventKind], frames: usize) -> &mut Self {
        self.buffer.clear();
        for e in events {
            self.buffer.push(0, *e);
        }
        let start = self.l.len();
        self.l.resize(start + frames, 0.0);
        self.r.resize(start + frames, 0.0);
        let status = self.e.process(&self.buffer, &mut self.l[start..], &mut self.r[start..]);
        assert!(!status.rejected);
        let now = self.now;
        let ends = &mut self.ends;
        self.e.drain_note_ends(|end| {
            ends.push((now + end.offset as u64, *end));
            true
        });
        self.now += frames as u64;
        self
    }

    pub fn run(&mut self, frames: usize) -> &mut Self {
        self.play(&[], frames)
    }

    pub fn voices(&self) -> usize {
        self.e.active_voices()
    }

    /// Keys of the sounding voices that are not releasing, sorted.
    pub fn held_keys(&self) -> Vec<u8> {
        let mut k: Vec<u8> =
            self.e.bank().voices.iter().filter(|v| !v.is_idle() && v.env.stage() != Stage::Release).map(|v| v.key).collect();
        k.sort();
        k
    }

    pub fn stage(&self, slot: usize) -> Stage {
        self.e.bank().voices[slot].env.stage()
    }

    pub fn ended_keys(&self) -> Vec<u8> {
        self.ends.iter().map(|(_, e)| e.key).collect()
    }

    pub fn peak_of_last(&self, frames: usize) -> f32 {
        let n = self.l.len();
        self.l[n - frames..].iter().chain(self.r[n - frames..].iter()).fold(0.0f32, |a, b| a.max(b.abs()))
    }
}

/// A patch with every control drawn from its whole range; one time in five
/// a control sits exactly on an end.
pub fn random_patch(rng: &mut Rng) -> ParamValues {
    let mut v = ParamValues::default();
    for d in DESCRIPTORS.iter() {
        let n = match rng.below(10) {
            0 => 0.0,
            1 => 1.0,
            _ => rng.unit(),
        };
        v.set(d.id, d.to_plain(n));
    }
    assert!(v.is_valid());
    v
}

/// One admissible event: notes of both dialects on any channel and key,
/// pedals, bends, channel-mode messages, and automation of any parameter
/// with any finite value (far outside the range, tiny, the exact ends).
pub fn random_event(rng: &mut Rng) -> EventKind {
    let channel = rng.below(16) as u8;
    let key = rng.below(128) as u8;
    let origin = if rng.below(2) == 0 { Origin::Midi } else { Origin::Native };
    match rng.below(24) {
        0..=9 => EventKind::NoteOn {
            origin,
            channel,
            key,
            note_id: if origin == Origin::Midi { -1 } else { rng.below(40) as i32 - 1 },
            velocity: rng.unit() as f32,
        },
        10..=13 => EventKind::NoteOff { origin, addr: NoteAddr { channel: channel as i16, key: key as i16, note_id: -1 } },
        14 => EventKind::Sustain { channel, down: rng.below(2) == 0 },
        15 => EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 },
        16 => match rng.below(5) {
            0 => EventKind::AllNotesOff { channel },
            1 => EventKind::AllSoundOff { channel },
            2 => EventKind::ResetControllers { channel },
            3 => EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: key as i16, note_id: -1 } },
            _ => EventKind::NoteOff { origin, addr: NoteAddr::ALL },
        },
        _ => {
            let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
            let plain = match rng.below(10) {
                0 => 1.0e12,
                1 => -1.0e12,
                2 => 1.0e-300,
                3 => d.min,
                4 => d.max,
                _ => d.to_plain(rng.unit()),
            };
            EventKind::Param { id: d.id, plain }
        }
    }
}
