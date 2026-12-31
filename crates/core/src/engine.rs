//! The instrument: parameters, smoothing, the shared field and its clock,
//! the readouts, the voice bank, output staging, telemetry and the call
//! timeline.
//!
//! Everything is allocated in [`Engine::new`]. [`Engine::process`],
//! [`Engine::handle`], [`Engine::restore`] and [`Engine::reset`] never
//! allocate, free, lock, block, log or panic.
//!
//! The engine is a per-sample machine (TDD §6). For host sample `n`:
//!
//! 1. the events at offset `n` are applied, in buffer order;
//! 2. every smoothed control moves one step;
//! 3. the field clock adds 60; if it reaches the sample rate the field
//!    **ticks**: a scheduled reseed is carried out, the pending injection is
//!    applied, up to 16 substeps run, and the three readouts are measured;
//! 4. sample `n` is rendered from the readouts.
//!
//! The output therefore depends on the event timeline and never on how a
//! host cuts that timeline into blocks. There is no latency.
//!
//! While the World parameter is not 0 (ADR 0009) step 4 is the World
//! engine's: the voices still run, unheard, because they are the note
//! ownership (ledger, pedal, envelopes, note ends), and whether any of them
//! sounds is what tells the world that a note is down or in its release.
//!
//! The call admission, the event loop and the output stage are adapted from
//! Attractor's `engine.rs` (ADR 0001, provenance).

use crate::envelope::{smooth_coefficient, smooth_step, snap_distance, stage_samples};
use crate::field::clock::{Clock, MAX_SAMPLE_RATE, MIN_SAMPLE_RATE};
use crate::field::{Chemistry, Field, DT, TICK_HZ};
use crate::midi::{EventBuffer, EventKind, BEND_RANGE, CHANNELS};
use crate::motion::{self, Motion};
use crate::params::{flush_tiny, Mode, ParamId as P, ParamValues, Scope, PARAM_COUNT};
use crate::readout::colony;
use crate::readout::scan::{PathMotion, ScanGeometry};
use crate::readout::telemetry::{at, flags, FieldFrame, FRAME_WORDS};
use crate::readout::wavetable::{MIPS, TABLE};
use crate::readout::{ReadoutInput, Readouts, LOW_CONTRAST};
use crate::voice::{BankStats, Controls, NoteEnd, NoteStart, VoiceBank, PULSE_REACH, PULSE_TURN, STEAL_FADE};
use crate::world::{World, RING_OUT_SECONDS};
use std::fmt;

/// Time constant of pitch-bend smoothing in milliseconds (in semitones).
pub const BEND_SMOOTH_MS: f64 = 5.0;
/// Below this magnitude the output stage is exactly linear.
pub const CEILING_KNEE: f32 = 0.85;
/// The output never exceeds this magnitude.
pub const CEILING: f32 = 0.99;
/// Longest release in milliseconds (the range of the Release parameter).
pub const MAX_RELEASE_MS: f64 = 20_000.0;
/// Output frames one call stages for the scope (the first ones of the call).
pub const SCOPE_STAGE: usize = 2048;
/// Field ticks between two frames offered to the editor: 30 per second.
pub const FRAME_TICKS: u32 = 2;

/// Frequency of `key` (fractional keys allowed) in hertz: A4 = 440 Hz.
#[inline]
pub fn key_hz(key: f64) -> f64 {
    440.0 * ((key - 69.0) / 12.0).exp2()
}

/// `2^(semitones/12)`.
#[inline]
pub fn semitone_ratio(semitones: f64) -> f64 {
    (semitones / 12.0).exp2()
}

/// What the host promised at activation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PrepareSpec {
    /// A whole number of hertz in 32 000 … 192 000.
    pub sample_rate: f64,
    /// Largest block the host said it will ask for, in frames. The engine
    /// keeps no per-block scratch, so this is not a limit: a longer call is
    /// processed like any other.
    pub max_block: usize,
}

/// Why an engine could not be prepared.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PrepareError {
    /// Not a whole number of hertz inside 32 kHz … 192 kHz.
    SampleRate(f64),
    /// A maximum block size of zero.
    BlockSize(usize),
}

impl fmt::Display for PrepareError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PrepareError::SampleRate(r) => {
                write!(f, "unsupported sample rate {r} Hz (supported: whole numbers of hertz from {MIN_SAMPLE_RATE} to {MAX_SAMPLE_RATE})")
            }
            PrepareError::BlockSize(n) => write!(f, "unsupported maximum block size {n} (it must be at least 1)"),
        }
    }
}

impl std::error::Error for PrepareError {}

impl PrepareSpec {
    /// Checks the spec without preparing anything. The field clock counts
    /// in whole samples against a whole rate, so a fractional rate is
    /// refused rather than rounded.
    pub fn validate(&self) -> Result<(), PrepareError> {
        let r = self.sample_rate;
        if !(r.is_finite() && r >= MIN_SAMPLE_RATE as f64 && r <= MAX_SAMPLE_RATE as f64 && r.fract() == 0.0) {
            return Err(PrepareError::SampleRate(r));
        }
        if self.max_block == 0 {
            return Err(PrepareError::BlockSize(self.max_block));
        }
        Ok(())
    }
}

/// How long sound can continue with no further input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tail {
    /// A key or pedal holds a note: it does not end by itself.
    Infinite,
    /// Nothing is held. A conservative bound in host frames.
    Frames(u64),
}

/// The finite tail at `sample_rate`: the longest release (20 s, which ends
/// one sample after its last step) plus the 32 samples of a residual fade:
/// `ceil(20 · f_s) + 1 + 32`.
pub fn release_tail_frames(sample_rate: f64) -> u64 {
    (MAX_RELEASE_MS / 1000.0 * sample_rate).ceil() as u64 + 1 + STEAL_FADE as u64
}

/// What one [`Engine::process`] call did.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct ProcessStatus {
    /// Every output sample of the call is exactly zero.
    pub silent: bool,
    /// The call's events were refused as a whole (over budget, out of
    /// order, or an offset outside the block): nothing of them was applied,
    /// every note was dropped and the output is silence. The field clock
    /// still ran for the call's frames.
    pub rejected: bool,
    /// Nothing sounds, no control is gliding, and the field and its
    /// readouts are at rest (frozen, stopped or faulted, with nothing
    /// pending): with no new input nothing changes, so a host may stop
    /// calling. While the field evolves this is `false` even in silence.
    pub idle: bool,
}

/// Real measurements of the audio thread since the last [`Engine::take_meter`].
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Meter {
    /// Peak magnitude of the actual output, per channel.
    pub peak_l: f32,
    pub peak_r: f32,
    /// Peak magnitude before the soft ceiling, both channels.
    pub pre_peak: f32,
    /// Output frames whose level was above the ceiling's knee (0.85), so the
    /// protection was shaping them. Cumulative.
    pub protection: u32,
    /// Voices sounding now.
    pub voices: u32,
    /// Residual fades in progress now.
    pub residuals: u32,
    /// Sounding voices latched to Scan, Spectrum and Colony.
    pub scan_voices: u32,
    pub spectrum_voices: u32,
    pub colony_voices: u32,
    /// Sample rate the engine is running at, in hertz.
    pub sample_rate: f32,
    /// Field ticks since prepare or reset (wraps).
    pub ticks: u32,
    /// Substeps the last tick ran (0 … 16).
    pub steps_last_tick: u32,
    /// Model time since the field was initialized.
    pub model_time: f32,
    /// Standard deviation of the readout quantity `q` at the last tick.
    pub contrast: f32,
    /// [`crate::readout::telemetry::flags`]: frozen, fault, low contrast, stopped.
    pub field_flags: u32,
    /// Notes that injected into the field (wraps).
    pub injections: u32,
    /// Solver candidates refused. Stays 0 with admitted settings.
    pub solver_faults: u32,
    /// Readouts refused because they were not finite. Stays 0.
    pub readout_faults: u32,
    /// Voices ended because their output was not finite. Stays 0.
    pub voice_faults: u32,
    /// Non-finite output frames replaced by silence. Stays 0.
    pub output_faults: u32,
    /// Voices cut to make room.
    pub steals: u32,
    /// Residual fades cut short.
    pub residual_evictions: u32,
    /// Note-ons that found the note ledger full.
    pub ledger_overflows: u32,
    /// Calls whose events were refused as a whole.
    pub rejected_calls: u32,
    /// Malformed events dropped.
    pub malformed_events: u32,
    /// Ended notes nobody collected.
    pub note_ends_dropped: u32,
    /// Performance events (notes, pedals, bends) that arrived in a call of
    /// zero frames and were ignored: a flush applies automation only.
    pub flush_ignored: u32,
}

/// The output stage: exactly linear up to 0.85, then
/// `sign(a)·(0.85 + 0.14·(1 − exp(−(|a| − 0.85)/0.14)))`, which approaches
/// 0.99 and never passes it. Odd, monotonic, continuous in value and slope.
#[inline]
pub fn soft_ceiling(x: f32) -> f32 {
    let a = x.abs();
    if a <= CEILING_KNEE {
        x
    } else {
        let room = CEILING - CEILING_KNEE;
        let y = CEILING_KNEE + room * (1.0 - (-(a - CEILING_KNEE) / room).exp());
        y.min(CEILING).copysign(x)
    }
}

fn db_to_gain(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// The quantity a parameter's smoother runs on: linear gain for Output,
/// the logarithm for Resonance Decay, the plain value otherwise.
#[inline]
fn smoothed_quantity(id: P, plain: f64) -> f64 {
    match id {
        P::OutputDb => db_to_gain(plain),
        P::ColonyDecay => plain.ln(),
        _ => plain,
    }
}

/// The instrument.
pub struct Engine {
    spec: PrepareSpec,
    /// The base patch: what the host and the editor set (plain units).
    values: ParamValues,
    /// Targets of the smoothers ([`smoothed_quantity`] of the patch).
    targets: [f64; PARAM_COUNT],
    /// The smoothed controls.
    smooth: [f64; PARAM_COUNT],
    k: [f64; PARAM_COUNT],
    snap: [f64; PARAM_COUNT],
    /// Some smoothed control has not reached its target.
    gliding: bool,
    field: Field,
    /// The motion clock (ADR 0006); restarts with the field.
    motion: Motion,
    clock: Clock,
    readouts: Readouts,
    bank: VoiceBank,
    /// The World engine (ADR 0009): heard instead of the voices while the World parameter is not 0.
    world: World,
    /// The channel of the note that last struck the world: its bend bends the body.
    world_channel: usize,
    /// A new seed or a state load asked for the field to be initialized on the next tick.
    reinit: bool,
    /// The field changed since the readouts last measured it.
    field_dirty: bool,
    /// What the last tick's readout was measured with.
    last_input: ReadoutInput,
    /// Consecutive ticks on which neither the field nor the readout inputs changed.
    quiet_ticks: u32,
    ticks: u64,
    active_ticks: u32,
    steps_last_tick: u32,
    rate_last_tick: f64,
    chemistry_last_tick: Chemistry,
    samples: u64,
    /// Ticks since a frame was last offered to the editor.
    frame_clock: u32,
    frame_due: bool,
    // Colony caches, each a pure function of the smoothed value it is keyed on.
    stretch_for: f64,
    stretch: [f64; colony::TILES],
    rho_for: f64,
    rho: f64,
    bend_target: [f64; CHANNELS],
    bend: [f64; CHANNELS],
    bend_ratio: [f64; CHANNELS],
    bend_k: f64,
    /// Bit per channel whose bend is still gliding.
    bend_moving: u16,
    // Telemetry.
    peak_l: f32,
    peak_r: f32,
    pre_peak: f32,
    protection: u32,
    output_faults: u32,
    rejected_calls: u32,
    malformed: u32,
    flush_ignored: u32,
    scope: Box<[[f32; 2]; SCOPE_STAGE]>,
    scope_len: usize,
    block_silent: bool,
}

impl Engine {
    /// Prepares an engine for `spec` with the patch `values`: allocates
    /// everything, plans the transforms, writes the initial field of the
    /// patch's seed and measures its readouts, so the first note has a real
    /// waveform. Not for the audio thread.
    pub fn new(spec: PrepareSpec, values: &ParamValues) -> Result<Engine, PrepareError> {
        spec.validate()?;
        let fs = spec.sample_rate;
        let mut clean = ParamValues::default();
        for id in P::ALL {
            clean.set(id, values.get(id));
        }
        let mut e = Engine {
            spec,
            values: clean,
            targets: std::array::from_fn(|i| smoothed_quantity(P::ALL[i], clean.0[i])),
            smooth: [0.0; PARAM_COUNT],
            k: std::array::from_fn(|i| {
                let d = P::ALL[i].desc();
                match d.scope {
                    Scope::Smoothed | Scope::SmoothedTick => smooth_coefficient(d.smooth_ms, fs),
                    _ => 1.0,
                }
            }),
            snap: std::array::from_fn(|i| {
                let d = P::ALL[i].desc();
                snap_distance((smoothed_quantity(d.id, d.max) - smoothed_quantity(d.id, d.min)).abs())
            }),
            gliding: false,
            field: Field::new(clean.seed()),
            motion: Motion::new(clean.seed()),
            clock: Clock::new(fs as u32),
            readouts: Readouts::new(fs),
            bank: VoiceBank::new(),
            world: World::new(fs),
            world_channel: 0,
            reinit: false,
            field_dirty: false,
            last_input: ReadoutInput::default(),
            // Both banks hold the prepared readout: a field that never moves needs no measuring.
            quiet_ticks: 2,
            ticks: 0,
            active_ticks: 0,
            steps_last_tick: 0,
            rate_last_tick: clean.get(P::Evolution),
            chemistry_last_tick: Chemistry::new(0.0, 0.0, 0.0, 0.0),
            samples: 0,
            frame_clock: 0,
            frame_due: true,
            stretch_for: f64::NAN,
            stretch: [1.0; colony::TILES],
            rho_for: f64::NAN,
            rho: 0.0,
            bend_target: [0.0; CHANNELS],
            bend: [0.0; CHANNELS],
            bend_ratio: [1.0; CHANNELS],
            bend_k: smooth_coefficient(BEND_SMOOTH_MS, fs),
            bend_moving: 0,
            peak_l: 0.0,
            peak_r: 0.0,
            pre_peak: 0.0,
            protection: 0,
            output_faults: 0,
            rejected_calls: 0,
            malformed: 0,
            flush_ignored: 0,
            scope: Box::new([[0.0; 2]; SCOPE_STAGE]),
            scope_len: 0,
            block_silent: true,
        };
        e.snap_controls();
        e.chemistry_last_tick = e.chemistry();
        e.last_input = e.readout_input();
        e.readouts.prepare(&e.field, &e.last_input);
        e.world.select(clean.world(), clean.seed());
        Ok(e)
    }

    pub fn spec(&self) -> PrepareSpec {
        self.spec
    }

    pub fn sample_rate(&self) -> f64 {
        self.spec.sample_rate
    }

    /// The base patch as the engine holds it.
    pub fn values(&self) -> &ParamValues {
        &self.values
    }

    /// The voices and note ownership, for inspection.
    pub fn bank(&self) -> &VoiceBank {
        &self.bank
    }

    /// Test hook into note ownership (e.g. to inject a voice fault).
    #[doc(hidden)]
    pub fn bank_mut(&mut self) -> &mut VoiceBank {
        &mut self.bank
    }

    /// The World engine.
    pub fn world(&self) -> &World {
        &self.world
    }

    /// The shared field.
    pub fn field(&self) -> &Field {
        &self.field
    }

    /// Test hook into the field (e.g. to inject a solver fault).
    #[doc(hidden)]
    pub fn field_mut(&mut self) -> &mut Field {
        self.field_dirty = true;
        &mut self.field
    }

    /// The readouts the voices play.
    pub fn readouts(&self) -> &Readouts {
        &self.readouts
    }

    /// Test hook into the readouts (e.g. to inject a readout fault).
    #[doc(hidden)]
    pub fn readouts_mut(&mut self) -> &mut Readouts {
        self.field_dirty = true;
        &mut self.readouts
    }

    /// The field clock.
    pub fn clock(&self) -> &Clock {
        &self.clock
    }

    /// Field ticks since prepare or reset.
    pub fn ticks(&self) -> u64 {
        self.ticks
    }

    /// Samples processed since prepare or reset.
    pub fn samples(&self) -> u64 {
        self.samples
    }

    /// The smoothed value of a control now (linear gain for Output, the
    /// logarithm for Resonance Decay).
    pub fn smoothed(&self, id: P) -> f64 {
        self.smooth[id.index()]
    }

    /// `true` when a reseed (a new Seed or a state load) waits for the next tick.
    pub fn reseed_pending(&self) -> bool {
        self.reinit
    }

    /// Every smoothed control jumps to its target.
    fn snap_controls(&mut self) {
        self.smooth = self.targets;
        self.gliding = false;
        if self.bend_moving != 0 {
            for c in 0..CHANNELS {
                self.bend[c] = self.bend_target[c];
                self.bend_ratio[c] = semitone_ratio(self.bend[c]);
            }
            self.bend_moving = 0;
        }
    }

    /// The chemistry the next substep would use: the smoothed values now,
    /// swung by the motion clock as far as the three drifts say (ADR 0006).
    /// With the drifts at 0 these are the smoothed values themselves.
    #[inline]
    fn chemistry(&self) -> Chemistry {
        let m = &self.motion;
        let (feed, kill, du) = (P::Feed.desc(), P::Kill.desc(), P::DiffusionU.desc());
        Chemistry::new(
            m.swung(motion::FEED, self.smooth[P::Feed.index()], motion::FEED_SWING, self.smooth[P::DriftFeed.index()], feed.min, feed.max),
            m.swung(motion::KILL, self.smooth[P::Kill.index()], motion::KILL_SWING, self.smooth[P::DriftKill.index()], kill.min, kill.max),
            m.swung(
                motion::DIFFUSION,
                self.smooth[P::DiffusionU.index()],
                motion::DIFFUSION_SWING,
                self.smooth[P::DriftDiffusion.index()],
                du.min,
                du.max,
            ),
            self.smooth[P::DiffusionRatio.index()],
        )
    }

    /// The motion clock.
    pub fn motion(&self) -> &Motion {
        &self.motion
    }

    /// What a readout measured now would be measured with.
    #[inline]
    fn readout_input(&self) -> ReadoutInput {
        let m = &self.motion;
        let orbit = motion::ORBIT * self.smooth[P::ScanOrbit.index()];
        let (x, y) = (self.smooth[P::ScanX.index()], self.smooth[P::ScanY.index()]);
        let morph = self.smooth[P::ScanMorph.index()];
        let cross = self.smooth[P::ProbeCross.index()];
        ReadoutInput {
            blend: self.smooth[P::FieldBlend.index()],
            geometry: ScanGeometry {
                path: self.values.scan_path(),
                x: x + orbit * m.sine(motion::ORBIT_X),
                y: y + orbit * m.sine(motion::ORBIT_Y),
                radius: m.swung(
                    motion::BREATHE,
                    self.smooth[P::ScanRadius.index()],
                    motion::BREATHE_DEPTH * self.smooth[P::ScanRadius.index()],
                    self.smooth[P::ScanBreathe.index()],
                    motion::RADIUS_FLOOR,
                    motion::RADIUS_CEILING,
                ),
            },
            width: self.smooth[P::Width.index()],
            tilt: self.smooth[P::SpectralTilt.index()],
            excite: self.smooth[P::ColonyExcite.index()],
            seed: self.field.seed(),
            motion: PathMotion {
                // 0 at the phase where the clock starts a cycle, `morph` half a cycle later.
                morph: if morph == 0.0 { 0.0 } else { morph * (0.5 - 0.5 * crate::trig::cos_turns(m.phase(motion::MORPH))) },
                // A circle that is not being bent has no angle.
                angle: if morph == 0.0 && self.values.scan_path() == crate::params::ScanPath::Circle {
                    0.0
                } else {
                    m.phase(motion::PATH_ANGLE)
                },
                cross,
                // The second probe matters only when it is read: still at Probe Cross 0.
                probe_x: if cross == 0.0 { 0.0 } else { x + motion::PROBE_OFFSET + orbit * m.sine(motion::PROBE_X) },
                probe_y: if cross == 0.0 { 0.0 } else { y + motion::PROBE_OFFSET + orbit * m.sine(motion::PROBE_Y) },
            },
            focus: self.smooth[P::SpectrumFocus.index()],
            // The angle only matters to a focused reading: still at Spectral Focus 0.
            axis: if self.smooth[P::SpectrumFocus.index()] == 0.0 {
                0.0
            } else {
                self.smooth[P::SpectrumAngle.index()] / 180.0 + m.phase(motion::SPECTRAL_ANGLE)
            },
        }
    }

    /// Sets the base value of a parameter (plain units). Non-finite values
    /// are ignored; finite values are clamped into the range (and rounded
    /// if the parameter is stepped). Takes effect according to the
    /// parameter's [`Scope`]. A Seed that differs from the current one
    /// forgets the pending injection and schedules the field to restart
    /// from it on the next tick; turning Freeze on forgets the pending
    /// injection. A Seed or a World that differs starts the World engine's
    /// medium and body anew at this very sample (ADR 0009).
    #[inline]
    pub fn set_param(&mut self, id: P, plain: f64) {
        if self.store(id, plain) {
            match id {
                P::World => self.world.select(self.values.world(), self.values.seed()),
                P::Seed => self.world.reseed(self.values.seed()),
                _ => {}
            }
        }
    }

    /// [`set_param`](Self::set_param) without the World engine's part. `true` if the value changed.
    #[inline]
    fn store(&mut self, id: P, plain: f64) -> bool {
        let Some(v) = id.desc().sanitize_plain(plain) else { return false };
        let old = std::mem::replace(&mut self.values.0[id.index()], v);
        if v == old {
            return false;
        }
        match id {
            P::Seed => {
                self.field.discard_pending();
                self.reinit = true;
            }
            P::Freeze if v >= 0.5 => self.field.discard_pending(),
            _ => {}
        }
        self.targets[id.index()] = smoothed_quantity(id, v);
        self.gliding = true;
        true
    }

    fn release_samples(&self) -> u32 {
        stage_samples(self.values.get(P::Release), self.spec.sample_rate)
    }

    /// `true` while a note-on may disturb the field: not frozen, and either
    /// no solver fault is latched or a reseed is about to clear it.
    #[inline]
    fn injection_open(&self) -> bool {
        !self.values.frozen() && (self.field.fault().is_none() || self.reinit)
    }

    /// Applies one event at the current sample.
    #[inline]
    pub fn handle(&mut self, kind: &EventKind) {
        if !kind.is_well_formed() {
            // Dropped and counted, whatever built it (ADR 0005).
            self.malformed = self.malformed.saturating_add(1);
            return;
        }
        match *kind {
            EventKind::Param { id, plain } => self.set_param(id, plain),
            EventKind::NoteOn { origin, channel, key, note_id, velocity } => {
                let velocity = flush_tiny(velocity.clamp(0.0, 1.0) as f64);
                let start = NoteStart {
                    mode: self.values.mode(),
                    base_hz: key_hz(key as f64),
                    velocity,
                    attack_samples: stage_samples(self.values.get(P::Attack), self.spec.sample_rate),
                    tiles: self.readouts.target().tiles,
                };
                match self.bank.note_on(origin, channel, key, note_id, &start) {
                    Some(_) => {
                        // An admitted note-on disturbs the shared field once (TDD §4.1).
                        if self.injection_open() {
                            self.field.inject(key, velocity, self.values.get(P::Injection), self.values.inject_radius(), self.ticks as u32);
                        }
                        // And it strikes the world, if one plays: the body takes this key's pitch and this
                        // channel's bend. A frozen medium is not kicked (the body is still plucked).
                        if self.world.kind() != 0 {
                            self.world_channel = channel as usize & (CHANNELS - 1);
                            self.world.strike(key, velocity, key_hz(key as f64), !self.values.frozen());
                        }
                    }
                    None => {
                        // The ledger was full: everything was dropped (fail closed).
                        self.clear_bends();
                        self.field.discard_pending();
                        self.world.hush();
                    }
                }
            }
            EventKind::NoteOff { origin, addr } => {
                let n = self.release_samples();
                self.bank.note_off(origin, &addr, n, self.smooth[P::Sustain.index()]);
            }
            EventKind::NoteChoke { addr } => {
                self.bank.choke(&addr);
                self.hush_world_if_cut();
            }
            EventKind::PitchBend { channel, value } => {
                let c = channel as usize & (CHANNELS - 1);
                self.bend_target[c] = flush_tiny(value.clamp(-1.0, 1.0) as f64) * BEND_RANGE;
                self.bend_moving |= 1 << c;
            }
            EventKind::Sustain { channel, down } => {
                let n = self.release_samples();
                self.bank.set_sustain(channel, down, n, self.smooth[P::Sustain.index()]);
            }
            EventKind::AllNotesOff { channel } => {
                let n = self.release_samples();
                self.bank.all_notes_off(channel, n, self.smooth[P::Sustain.index()]);
            }
            EventKind::AllSoundOff { channel } => {
                self.bank.all_sound_off(channel);
                self.hush_world_if_cut();
            }
            EventKind::ResetControllers { channel } => {
                let c = channel as usize & (CHANNELS - 1);
                self.bend_target[c] = 0.0;
                self.bend_moving |= 1 << c;
                let n = self.release_samples();
                self.bank.set_sustain(channel, false, n, self.smooth[P::Sustain.index()]);
            }
        }
    }

    /// A choke that leaves no voice stops the world's body too: a cut is a cut.
    #[inline]
    fn hush_world_if_cut(&mut self) {
        if self.bank.active_voices() == 0 {
            self.world.hush();
        }
    }

    /// One step of every smoothed control and bend. Controls move whether
    /// or not anything sounds: a change starts its glide at the sample it
    /// arrives at.
    #[inline(always)]
    fn glide(&mut self) {
        if self.gliding {
            let mut moving = false;
            for i in 0..PARAM_COUNT {
                self.smooth[i] = smooth_step(self.smooth[i], self.targets[i], self.k[i], self.snap[i]);
                moving |= self.smooth[i] != self.targets[i];
            }
            self.gliding = moving;
        }
        if self.bend_moving != 0 {
            for c in 0..CHANNELS {
                if self.bend_moving & (1 << c) != 0 {
                    self.bend[c] = smooth_step(self.bend[c], self.bend_target[c], self.bend_k, crate::envelope::SNAP);
                    self.bend_ratio[c] = semitone_ratio(self.bend[c]);
                    if self.bend[c] == self.bend_target[c] {
                        self.bend_moving &= !(1 << c);
                    }
                }
            }
        }
    }

    /// The field tick (TDD §3.4, §6): reseed if one is scheduled, apply the
    /// pending injection, run this tick's substeps, measure the readouts.
    /// Bounded: at most 16 substeps and one readout.
    #[inline(never)]
    fn field_tick(&mut self) {
        self.ticks += 1;
        let interval = self.clock.interval();
        if self.reinit {
            // The newest seed; notes that arrived after the change are still pending.
            self.field.reseed(self.values.seed());
            self.motion.restart(self.values.seed());
            self.clock.clear_credit();
            self.reinit = false;
            self.field_dirty = true;
        }
        // The motion clock counts every tick, whatever the field does.
        self.motion.advance(self.smooth[P::MotionRate.index()], self.smooth[P::ScanSpin.index()], self.smooth[P::SpectrumSpin.index()]);
        // Held notes disturb the field again (ADR 0006); their counters run
        // whether or not the field is open to them.
        let pulse = self.smooth[P::DisturbRate.index()];
        if pulse > 0.0 {
            let open = self.injection_open();
            let (amount, radius, tick) = (self.values.get(P::Injection), self.values.inject_radius(), self.ticks as u32);
            let field = &mut self.field;
            self.bank.disturb(pulse / TICK_HZ as f64, |key, velocity, j| {
                if open {
                    let (cx, cy) = crate::field::injection::key_position(key);
                    let (s, c) = crate::trig::sin_cos_turns(j as f64 * PULSE_TURN);
                    let reach = PULSE_REACH * (j as f64).sqrt();
                    field.inject_at(cx + reach * c, cy + reach * s, velocity, amount, radius, tick);
                }
            });
        }
        let rate = self.smooth[P::Evolution.index()];
        let chemistry = self.chemistry();
        let mut steps = 0;
        if self.values.frozen() {
            // No chemistry, no injection, no catch-up later; the fractional credit is kept.
            self.field.discard_pending();
        } else if self.field.fault().is_some() {
            // Paused on the last good field until a reseed, a load or a reset.
            self.field.discard_pending();
        } else {
            if self.field.apply_pending() {
                self.field_dirty = true;
            }
            for _ in 0..self.clock.take_steps(rate) {
                if self.field.step(&chemistry).is_err() {
                    break;
                }
                steps += 1;
            }
            if steps > 0 {
                self.field_dirty = true;
                self.active_ticks = self.active_ticks.wrapping_add(1);
            }
        }
        self.steps_last_tick = steps;
        self.rate_last_tick = rate;
        self.chemistry_last_tick = chemistry;

        let input = self.readout_input();
        if self.field_dirty || input != self.last_input {
            self.quiet_ticks = 0;
        } else {
            self.quiet_ticks = self.quiet_ticks.saturating_add(1);
        }
        // After two ticks on which nothing changed both banks already hold
        // exactly what this measurement would produce: it is skipped.
        if self.quiet_ticks < 2 {
            self.readouts.tick(&self.field, &input, interval);
        }
        self.last_input = input;
        self.field_dirty = false;
        self.bank.on_field_tick();

        self.frame_clock += 1;
        if self.frame_clock >= FRAME_TICKS {
            self.frame_clock = 0;
            self.frame_due = true;
        }
    }

    /// The controls of one sample for the voices.
    #[inline(always)]
    fn controls(&mut self) -> Controls {
        let inharmonicity = self.smooth[P::ColonyInharm.index()];
        if inharmonicity != self.stretch_for {
            self.stretch = colony::stretch(inharmonicity);
            self.stretch_for = inharmonicity;
        }
        let decay = self.smooth[P::ColonyDecay.index()];
        if decay != self.rho_for {
            self.rho = colony::decay_factor(decay.exp(), self.spec.sample_rate);
            self.rho_for = decay;
        }
        Controls {
            anchor: self.smooth[P::Anchor.index()],
            width: self.smooth[P::Width.index()],
            sustain: self.smooth[P::Sustain.index()],
            velocity: self.smooth[P::Velocity.index()],
            decay_samples: stage_samples(self.values.get(P::Decay), self.spec.sample_rate),
            inv_rate: 1.0 / self.spec.sample_rate,
            inharmonicity,
            stretch: self.stretch,
            rho: self.rho,
        }
    }

    /// Steps 2 and 3 of a sample: controls, clock, field.
    #[inline(always)]
    fn advance_timeline(&mut self) {
        self.glide();
        if self.clock.advance() {
            self.field_tick();
        }
        self.samples += 1;
    }

    /// One host sample.
    #[inline(always)]
    fn frame(&mut self) -> (f32, f32) {
        self.advance_timeline();
        if self.world.kind() != 0 {
            return self.world_frame();
        }
        if !self.bank.is_sounding() {
            // Exact silence when nothing plays, whatever the field does.
            self.readouts.advance();
            return (0.0, 0.0);
        }
        let controls = self.controls();
        let (l, r) = self.bank.tick(&controls, &self.bend_ratio, &self.readouts);
        self.readouts.advance();
        self.output(l, r)
    }

    /// Step 4 of a sample while a world plays (ADR 0009). The voices run unheard: they are the note ownership,
    /// and "a note is down or in its release" is exactly "the bank is sounding". The world's two pickups are the
    /// sample. Nothing sounding and the body still: exactly zero, whatever the medium does.
    #[inline(never)]
    fn world_frame(&mut self) -> (f32, f32) {
        let sounding = self.bank.is_sounding();
        if sounding {
            let controls = self.controls();
            let _ = self.bank.tick(&controls, &self.bend_ratio, &self.readouts);
        }
        self.readouts.advance();
        // The body rings its full time while a key is down; the medium may push until the release has ended.
        let held = sounding && self.bank.any_down();
        let (l, r) = self.world.tick(held, sounding, self.values.frozen(), self.bend_ratio[self.world_channel]);
        if l == 0.0 && r == 0.0 {
            return (0.0, 0.0);
        }
        self.output(l, r)
    }

    /// The output stage: the Output gain, the finite check, the meters, the soft ceiling.
    #[inline(always)]
    fn output(&mut self, l: f64, r: f64) -> (f32, f32) {
        let gain = self.smooth[P::OutputDb.index()];
        let (pl, pr) = ((l * gain) as f32, (r * gain) as f32);
        if !(pl.is_finite() && pr.is_finite()) {
            // Never expected: every voice contribution is checked before it
            // is summed, and the world's medium and body are bounded
            // (ADR 0009). Silence, everything ended, the world started
            // anew, and a count.
            self.output_faults = self.output_faults.saturating_add(1);
            self.bank.panic();
            if self.world.kind() != 0 {
                self.world.reset();
            }
            return (0.0, 0.0);
        }
        let pre = pl.abs().max(pr.abs());
        self.pre_peak = self.pre_peak.max(pre);
        if pre > CEILING_KNEE {
            self.protection = self.protection.saturating_add(1);
        }
        let (ol, or) = (soft_ceiling(pl), soft_ceiling(pr));
        self.peak_l = self.peak_l.max(ol.abs());
        self.peak_r = self.peak_r.max(or.abs());
        if ol != 0.0 || or != 0.0 {
            self.block_silent = false;
        }
        (ol, or)
    }

    #[inline]
    fn render(&mut self, left: &mut [f32], right: &mut [f32], base: usize) {
        for (i, (l, r)) in left.iter_mut().zip(right.iter_mut()).enumerate() {
            self.bank.now = (base + i) as u32;
            let (a, b) = self.frame();
            *l = a;
            *r = b;
            let at = base + i;
            if at < SCOPE_STAGE {
                self.scope[at] = [a, b];
                self.scope_len = at + 1;
            }
        }
    }

    /// Processes one call: `left.len()` frames (the shorter of the two
    /// slices). Every event is applied before the sample at its offset, in
    /// buffer order for equal offsets. The output replaces what the buffers
    /// held.
    ///
    /// **Admission.** The events are checked as a whole before anything is
    /// applied: the buffer must not have overflowed, offsets must not
    /// decrease, and no offset may be beyond the block length. (An offset
    /// equal to the block length is the first sample of the next call and
    /// is applied after this call's last sample.) A call that fails is
    /// *rejected* (TDD §8): none of its events is applied, every note,
    /// pedal and bend is dropped, the pending injection is forgotten, the
    /// output is exact silence and [`Meter::rejected_calls`] counts it. The
    /// field clock still runs for the call's frames, so the committed field
    /// keeps its place on the timeline. The next valid call plays normally.
    ///
    /// **Zero frames.** A call with no frames is a parameter flush: its
    /// automation is applied in order, performance events in it are ignored
    /// and counted in [`Meter::flush_ignored`], and no time passes.
    pub fn process(&mut self, events: &EventBuffer, left: &mut [f32], right: &mut [f32]) -> ProcessStatus {
        let frames = left.len().min(right.len());
        let (left, right) = (&mut left[..frames], &mut right[..frames]);
        self.block_silent = true;
        self.bank.now = 0;
        self.bank.rebase_note_ends();
        self.scope_len = 0;
        self.malformed = self.malformed.saturating_add(events.malformed());
        let list = events.events();
        if frames == 0 {
            if events.overflowed() {
                self.reject();
                return ProcessStatus { silent: true, rejected: true, idle: self.is_idle() };
            }
            for e in list {
                match e.kind {
                    EventKind::Param { id, plain } => self.set_param(id, plain),
                    // Not applied (no note changes in a flush), but not hidden either.
                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),
                }
            }
            return ProcessStatus { silent: true, rejected: false, idle: self.is_idle() };
        }
        let ordered = list.windows(2).all(|w| w[0].offset <= w[1].offset);
        // An offset equal to the block length is admitted: the event applies after the last
        // sample, which is exactly where it would be as offset 0 of the next call.
        let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames);
        if events.overflowed() || !ordered || !in_block {
            self.reject();
            // The field stays on its timeline, and so does a world's medium; nothing is rendered.
            let frozen = self.values.frozen();
            for _ in 0..frames {
                self.advance_timeline();
                self.readouts.advance();
                if self.world.kind() != 0 {
                    let _ = self.world.tick(false, false, frozen, 1.0);
                }
            }
            left.fill(0.0);
            right.fill(0.0);
            return ProcessStatus { silent: true, rejected: true, idle: self.is_idle() };
        }
        let mut cursor = 0usize;
        for e in list {
            let at = e.offset as usize;
            if at > cursor {
                self.render(&mut left[cursor..at], &mut right[cursor..at], cursor);
                cursor = at;
            }
            // Ended notes are stamped inside the block even for an event at its very end.
            self.bank.now = at.min(frames - 1) as u32;
            self.handle(&e.kind);
        }
        if cursor < frames {
            self.render(&mut left[cursor..], &mut right[cursor..], cursor);
        }
        ProcessStatus { silent: self.block_silent, rejected: false, idle: self.is_idle() }
    }

    /// The editor's panic button: every voice and residual ends at once
    /// (and is reported as ended), pedals are lifted, bends return to
    /// centre and note ownership is forgotten. The patch, the smoothers and
    /// the field are untouched.
    pub fn panic(&mut self) {
        self.bank.panic();
        self.world.hush();
        for c in 0..CHANNELS {
            if self.bend_target[c] != 0.0 || self.bend[c] != 0.0 {
                self.bend_target[c] = 0.0;
                self.bend_moving |= 1 << c;
            }
        }
    }

    /// Lets go of every note: all keys up and all pedals lifted, on every
    /// channel and for both dialects. Voices fade with the Release time;
    /// nothing is cut, and the note-on serial is kept.
    pub fn release_all(&mut self) {
        let n = self.release_samples();
        self.bank.release_all(n, self.smooth[P::Sustain.index()]);
    }

    /// Fails closed on a refused call: notes, pedals, bends and the pending
    /// injection go; the committed field stays.
    fn reject(&mut self) {
        self.rejected_calls = self.rejected_calls.saturating_add(1);
        self.bank.panic();
        self.world.hush();
        self.clear_bends();
        self.field.discard_pending();
    }

    fn clear_bends(&mut self) {
        self.bend_target = [0.0; CHANNELS];
        self.bend = [0.0; CHANNELS];
        self.bend_ratio = [1.0; CHANNELS];
        self.bend_moving = 0;
    }

    /// `true` if every sample of the last [`process`](Self::process) call was exactly zero.
    pub fn last_block_silent(&self) -> bool {
        self.block_silent
    }

    /// `true` while the chemistry would advance if the host kept
    /// processing: not frozen, no fault latched, a rate above zero.
    pub fn field_evolving(&self) -> bool {
        !self.values.frozen()
            && self.field.fault().is_none()
            && (self.targets[P::Evolution.index()] > 0.0 || self.smooth[P::Evolution.index()] > 0.0)
    }

    /// `true` when nothing sounds, every smoothed control has reached its
    /// target, the field is at rest (frozen, stopped or paused by a fault)
    /// with no reseed or injection pending, and the readouts have settled
    /// on it: until an event arrives the output is exactly zero and no
    /// state changes, so a host may stop calling `process` without changing
    /// what the next note sounds like. An evolving field is never idle,
    /// and neither is a world whose medium runs or whose body still moves.
    pub fn is_idle(&self) -> bool {
        !self.bank.is_sounding()
            && !(self.world.kind() != 0 && (!self.values.frozen() || self.world.ringing()))
            && self.controls_settled()
            && !self.field_evolving()
            && !self.reinit
            && !self.field.pending().any()
            && !self.field_dirty
            && self.quiet_ticks >= 2
    }

    /// `true` when no smoothed control is still gliding.
    pub fn controls_settled(&self) -> bool {
        self.bend_moving == 0 && !self.gliding
    }

    /// Host reset (TDD §6): voices, residuals, controllers, the note
    /// ledger, the note-on serial and pending note ends are cleared at
    /// once; the field is written anew from the patch's seed; the clock,
    /// the step credit, the pending injection, the fault latch and the
    /// counters start over; the readouts are measured on the new field;
    /// every smoothed control jumps to its target. The patch is kept.
    /// Bounded work, no allocation, no fade: a reset is a discontinuity by
    /// definition.
    pub fn reset(&mut self) {
        self.bank.reset();
        self.bank.stats = BankStats::default();
        self.clear_bends();
        self.snap_controls();
        self.field.reset(self.values.seed());
        self.motion.restart(self.values.seed());
        self.world.select(self.values.world(), self.values.seed());
        self.world_channel = 0;
        self.clock.reset();
        self.reinit = false;
        self.field_dirty = false;
        self.quiet_ticks = 2;
        self.ticks = 0;
        self.active_ticks = 0;
        self.steps_last_tick = 0;
        self.rate_last_tick = self.smooth[P::Evolution.index()];
        self.chemistry_last_tick = self.chemistry();
        self.samples = 0;
        self.frame_clock = 0;
        self.frame_due = true;
        self.readouts.clear_faults();
        self.last_input = self.readout_input();
        self.readouts.prepare(&self.field, &self.last_input);
        self.peak_l = 0.0;
        self.peak_r = 0.0;
        self.pre_peak = 0.0;
        self.protection = 0;
        self.output_faults = 0;
        self.rejected_calls = 0;
        self.malformed = 0;
        self.flush_ignored = 0;
        self.scope_len = 0;
        self.block_silent = true;
    }

    /// Replaces the whole patch (state restore) at a call boundary and asks
    /// for the field to be initialized from the patch's seed on the next
    /// tick, whether or not the seed changed (TDD §6, §9: a state is a
    /// recipe, not a snapshot of the field). The pending injection is
    /// forgotten. Sounding notes keep playing with the engine they started
    /// with, their phase and their envelope; the continuous controls glide
    /// to the restored values; the readouts crossfade to the new field over
    /// one tick. The World engine's medium and body start anew at once,
    /// like the field a recipe: a body that was ringing is still, and it
    /// sounds again with the next note.
    pub fn restore(&mut self, values: &ParamValues) {
        for id in P::ALL {
            self.store(id, values.get(id));
        }
        self.field.discard_pending();
        self.reinit = true;
        self.world.select(self.values.world(), self.values.seed());
    }

    /// See [`Tail`].
    pub fn tail(&self) -> Tail {
        if self.bank.any_held() {
            Tail::Infinite
        } else if self.world.kind() != 0 {
            // After the release the body rings down by itself.
            Tail::Frames(release_tail_frames(self.spec.sample_rate) + (RING_OUT_SECONDS * self.spec.sample_rate).ceil() as u64)
        } else {
            Tail::Frames(release_tail_frames(self.spec.sample_rate))
        }
    }

    /// Hands ended notes to `sink`; see [`VoiceBank::drain_note_ends`].
    #[inline]
    pub fn drain_note_ends(&mut self, sink: impl FnMut(&NoteEnd) -> bool) {
        self.bank.drain_note_ends(sink);
    }

    /// Voices sounding now.
    pub fn active_voices(&self) -> usize {
        self.bank.active_voices()
    }

    /// The first [`SCOPE_STAGE`] output frames of the last call, exactly as
    /// they were written to the host's buffers.
    pub fn scope(&self) -> &[[f32; 2]] {
        &self.scope[..self.scope_len]
    }

    /// The flags of the field as it is now.
    pub fn field_flags(&self) -> u32 {
        let mut f = 0;
        if self.values.frozen() {
            f |= flags::FROZEN;
        }
        if self.field.fault().is_some() {
            f |= flags::FAULT;
        }
        if self.readouts.measured().q_var.sqrt() < LOW_CONTRAST {
            f |= flags::LOW_CONTRAST;
        }
        if self.smooth[P::Evolution.index()] <= 0.0 {
            f |= flags::STOPPED;
        }
        if self.world.kind() != 0 {
            f |= flags::WORLD;
        }
        f
    }

    /// `true` once per two field ticks (and after prepare or reset): a new
    /// picture of the field is worth publishing. Reading it clears it.
    #[inline]
    pub fn take_frame_due(&mut self) -> bool {
        std::mem::replace(&mut self.frame_due, false)
    }

    /// Writes the picture of the field as it is now, word by word, through
    /// `put(index, word)`: [`FRAME_WORDS`] calls, no allocation. The audio
    /// thread hands this to the transport; tools and tests use
    /// [`capture_frame`](Self::capture_frame).
    #[inline]
    pub fn write_frame(&self, mut put: impl FnMut(usize, u32)) {
        fn put64(put: &mut impl FnMut(usize, u32), i: usize, v: u64) {
            put(i, v as u32);
            put(i + 1, (v >> 32) as u32);
        }
        let f = |v: f64| (v as f32).to_bits();
        let stats = self.field.stats();
        let m = self.readouts.measured();
        let input = &self.last_input;
        let c = &self.chemistry_last_tick;
        put64(&mut put, at::TICK, self.ticks);
        put64(&mut put, at::SAMPLE, self.samples);
        put64(&mut put, at::MODEL_TIME, self.field.model_time().to_bits());
        put(at::FLAGS, self.field_flags());
        put(at::SEED, self.field.seed() as u32);
        put(at::STEPS, self.steps_last_tick);
        put(at::FEED, f(c.feed));
        put(at::KILL, f(c.kill));
        put(at::DU, f(c.du));
        put(at::DV, f(c.dv));
        put(at::RATE, f(self.rate_last_tick));
        put(at::BLEND, f(input.blend));
        put(at::PATH, input.geometry.path.index() as u32);
        put(at::SCAN_X, f(input.geometry.x));
        put(at::SCAN_Y, f(input.geometry.y));
        put(at::SCAN_RADIUS, f(input.geometry.radius));
        put(at::WIDTH, f(input.width));
        put(at::MEAN_U, f(stats.mean_u));
        put(at::MEAN_V, f(stats.mean_v));
        put(at::VAR_U, f(stats.var_u));
        put(at::VAR_V, f(stats.var_v));
        put(at::Q_STD, f(m.q_var.sqrt()));
        put(at::MASS, f(stats.mass / crate::field::CELLS as f64));
        let (marks, count) = self.field.pending().marks();
        put(at::INJECTIONS, count);
        put(at::FAULTS, self.field.faults());
        put(at::TILT, f(input.tilt));
        put(at::ACTIVE_TICKS, self.active_ticks);
        put(at::SCAN_SCALE, f(m.scan_scale[0]));
        put(at::SPECTRUM_SCALE, f(m.spectrum_scale[0]));
        let target = self.readouts.target();
        for i in 0..colony::TILES {
            put(at::TILES_AT + i, f(target.tiles[i]));
            put(at::TILE_DELTA + i, f(m.tile_delta[i]));
        }
        for n in 0..=crate::readout::spectrum::SHELLS {
            put(at::SHELLS_L + n, f(m.amplitudes[0][n]));
            put(at::SHELLS_R + n, f(m.amplitudes[1][n]));
        }
        let (scan_l, scan_r, spectrum_l) = (target.scan[0].mip(MIPS - 1), target.scan[1].mip(MIPS - 1), target.spectrum[0].mip(MIPS - 1));
        for j in 0..TABLE {
            put(at::SCAN_L + j, f(scan_l[j]));
            put(at::SCAN_R + j, f(scan_r[j]));
            put(at::SPECTRUM_L + j, f(spectrum_l[j]));
        }
        for (i, mark) in marks.iter().enumerate() {
            let b = at::MARKS_AT + i * at::MARK_WORDS;
            put(b, mark.x.to_bits());
            put(b + 1, mark.y.to_bits());
            put(b + 2, mark.radius.to_bits());
            put(b + 3, mark.amount.to_bits());
            put(b + 4, mark.tick);
        }
        if self.world.kind() != 0 {
            // A world plays: the picture is its medium (ADR 0009). Where it conducts, and how far each cell
            // is above rest.
            for i in 0..crate::field::CELLS {
                let (x, y) = (i % crate::field::N, i / crate::field::N);
                put(at::U + i, if self.world.is_open(x, y) { 1.0f32 } else { 0.0 }.to_bits());
                put(at::V + i, self.world.raised(x, y).to_bits());
            }
        } else {
            let (u, v) = (self.field.u(), self.field.v());
            for i in 0..crate::field::CELLS {
                put(at::U + i, f(u[i]));
                put(at::V + i, f(v[i]));
            }
        }
        put(at::PATH_MORPH, f(input.motion.morph));
        put(at::PATH_ANGLE, f(input.motion.angle));
        put(at::PROBE_CROSS, f(input.motion.cross));
        put(at::PROBE_X, f(input.motion.probe_x));
        put(at::PROBE_Y, f(input.motion.probe_y));
        put(at::SPECTRAL_FOCUS, f(input.focus));
        put(at::SPECTRAL_AXIS, f(input.axis));
        const { assert!(at::SPECTRAL_AXIS + 1 == FRAME_WORDS) };
    }

    /// The picture of the field as it is now, into a frame the caller owns.
    pub fn capture_frame(&self, frame: &mut FieldFrame) {
        let words = frame.words_mut();
        self.write_frame(|i, w| words[i] = w);
    }

    /// Reads the meter and starts a new peak window. O(1) apart from one
    /// pass over the eight voices.
    pub fn take_meter(&mut self) -> Meter {
        let BankStats { steals, voice_faults, ledger_overflows, residual_evictions, note_ends_dropped } = self.bank.stats;
        let by_mode = self.bank.voices_by_mode();
        let m = Meter {
            peak_l: self.peak_l,
            peak_r: self.peak_r,
            pre_peak: self.pre_peak,
            protection: self.protection,
            voices: self.bank.active_voices() as u32,
            residuals: self.bank.active_residuals() as u32,
            scan_voices: by_mode[Mode::Scan.index()],
            spectrum_voices: by_mode[Mode::Spectrum.index()],
            colony_voices: by_mode[Mode::Colony.index()],
            sample_rate: self.spec.sample_rate as f32,
            ticks: self.ticks as u32,
            steps_last_tick: self.steps_last_tick,
            model_time: self.field.model_time() as f32,
            contrast: self.readouts.measured().q_var.sqrt() as f32,
            field_flags: self.field_flags(),
            injections: self.field.pending().marks().1,
            solver_faults: self.field.faults(),
            readout_faults: self.readouts.faults(),
            voice_faults,
            output_faults: self.output_faults,
            steals,
            residual_evictions,
            ledger_overflows,
            rejected_calls: self.rejected_calls,
            malformed_events: self.malformed,
            note_ends_dropped,
            flush_ignored: self.flush_ignored,
        };
        self.peak_l = 0.0;
        self.peak_r = 0.0;
        self.pre_peak = 0.0;
        m
    }

    /// Effective model time per second of audio over the last tick:
    /// `steps · dt · 60`.
    pub fn effective_rate(&self) -> f64 {
        self.steps_last_tick as f64 * DT * TICK_HZ as f64
    }
}

/// The picture of the initial field of a patch, for an editor that is open
/// before the host has activated the plugin: a fresh engine is prepared off
/// the audio thread and its frame is marked as a preview. Allocates; never
/// call it on the audio thread.
pub fn preview_frame(values: &ParamValues, frame: &mut FieldFrame) {
    if let Ok(engine) = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 1 }, values) {
        engine.capture_frame(frame);
        frame.words_mut()[at::FLAGS] |= flags::PREVIEW;
    }
}

/// Number of patch parameters, re-exported for adapters that size arrays.
pub const PARAMS: usize = PARAM_COUNT;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ceiling_is_linear_then_bounded_odd_monotonic_and_smooth() {
        for k in 0..=850 {
            let x = k as f32 / 1000.0;
            assert_eq!(soft_ceiling(x), x);
            assert_eq!(soft_ceiling(-x), -x);
        }
        let mut last = soft_ceiling(0.85);
        let mut last_slope = 1.0f32;
        for k in 1..=40_000 {
            let x = 0.85 + k as f32 * 0.0005;
            let y = soft_ceiling(x);
            assert!(y >= last, "monotonic at {x}");
            assert!(y <= CEILING, "bounded at {x}: {y}");
            assert_eq!(soft_ceiling(-x), -y, "odd");
            let slope = (y - last) / 0.0005;
            assert!(slope <= last_slope + 2e-3, "slope never grows: {slope} after {last_slope} at {x}");
            last = y;
            last_slope = slope.max(0.0);
        }
        // The documented formula.
        let want = 0.85 + 0.14 * (1.0 - (-(1.0f32 - 0.85) / 0.14).exp());
        assert!((soft_ceiling(1.0) - want).abs() < 1e-6);
        // Slope is continuous through the knee: just above it the curve still tracks the line.
        assert!((soft_ceiling(0.851) - 0.851).abs() < 1e-5);
        assert_eq!(soft_ceiling(1.0e9), CEILING);
        assert_eq!(soft_ceiling(f32::INFINITY), CEILING);
        assert_eq!(soft_ceiling(f32::NEG_INFINITY), -CEILING);
    }

    #[test]
    fn prepare_accepts_whole_rates_in_range_only() {
        let v = ParamValues::default();
        for rate in [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0, 50_000.0] {
            for block in [1, 64, 8192, 1 << 20] {
                let e = Engine::new(PrepareSpec { sample_rate: rate, max_block: block }, &v).unwrap();
                assert_eq!(e.sample_rate(), rate);
            }
        }
        for rate in [0.0, 8_000.0, 31_999.0, 192_001.0, 384_000.0, -48_000.0, 44_100.5, 47_999.999, f64::NAN, f64::INFINITY] {
            assert!(
                matches!(Engine::new(PrepareSpec { sample_rate: rate, max_block: 64 }, &v), Err(PrepareError::SampleRate(_))),
                "{rate}"
            );
        }
        assert_eq!(Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 0 }, &v).err(), Some(PrepareError::BlockSize(0)));
        assert!(PrepareError::SampleRate(1.0).to_string().contains("sample rate"));
    }

    #[test]
    fn tail_constants_and_pitch_reference() {
        assert_eq!(release_tail_frames(48_000.0), 960_000 + 33);
        assert_eq!(release_tail_frames(44_100.0), 882_000 + 33);
        let e = Engine::new(PrepareSpec { sample_rate: 48_000.0, max_block: 64 }, &ParamValues::default()).unwrap();
        assert_eq!(e.tail(), Tail::Frames(960_033));
        assert!(!e.is_idle(), "the default field evolves: the instrument asks to keep being processed");
        assert_eq!(key_hz(69.0), 440.0);
        assert!((key_hz(57.0) - 220.0).abs() < 1e-12);
        assert!((semitone_ratio(12.0) - 2.0).abs() < 1e-15);
    }
}
