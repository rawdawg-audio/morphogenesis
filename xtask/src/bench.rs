//! Processing-time measurements (TDD §14, MOR-06).
//!
//! `bench` times the process call per block for the cases of TDD §14, on
//! the core engine and, with `--package`, on the packaged CLAP and VST3
//! binaries loaded from the unpacked package, and writes a table with the
//! blocks that contain a field tick and the blocks that do not reported
//! separately.
//!
//! These are software measurements on whatever machine runs them. They are
//! not a real-time audio device test: no audio callback, no xrun counter.
//! Nothing is reduced to make a number: every case runs the full 64×64
//! field, all three readouts on every tick and the stated voices, and a
//! case whose field did not take the stated number of substeps is an error.

use crate::host::{ClapHost, CoreHost, Ev, Instrument, Vst3Host};
use crate::package::{CLAP_NAME, VST3_NAME};
use crate::{Args, Res};
use mor_core::analysis::Rng;
use mor_core::engine::CEILING;
use mor_core::field::{MAX_STEPS, TICK_HZ};
use mor_core::midi::{EventKind, Origin};
use mor_core::params::{ParamId as P, ParamValues};
use mor_core::readout::telemetry::flags;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Load {
    /// Notes held, nothing else.
    Steady,
    /// One automation point every 64 frames on each of sixteen continuous parameters.
    Automation,
    /// A new note every 128 frames, never released: every note steals a voice and injects into the field.
    NoteStorm,
    /// A new Seed every 1600 frames: the field is written anew on every second tick.
    Reseed,
    /// A state load every 1600 frames: the whole patch is restored and the field written anew.
    Restore,
}

#[derive(Clone)]
pub struct Case {
    pub name: String,
    pub rate: f64,
    pub block: usize,
    /// Held voices on Scan, Spectrum and Colony.
    pub voices: [usize; 3],
    pub patch: ParamValues,
    pub load: Load,
    /// The first held key; the others follow in fifths (60 keys up, then round again).
    pub key: u8,
}

/// The first held key of every case but the World engine's: A1.
const FIRST_KEY: u8 = 33;

/// The worst admitted field: Evolution Rate 480 (16 substeps on every
/// tick), both stereo channels of every readout (Stereo Width 1), voices
/// that never fade (Sustain 1).
pub fn worst_patch() -> ParamValues {
    ParamValues::default().with(P::Evolution, 480.0).with(P::Width, 1.0).with(P::Sustain, 1.0)
}

/// The parameters the automation moves, with the range each stays in. The
/// chemistry stays near the patch's regime so the field keeps its pattern
/// (a flat field would make the readouts cheaper); Evolution Rate, Engine,
/// Seed and Freeze are not touched, so the tick work is the case's.
const MOVING: [(P, f64, f64); 16] = [
    (P::Feed, 0.033, 0.037),
    (P::Kill, 0.059, 0.061),
    (P::DiffusionU, 0.15, 0.17),
    (P::DiffusionRatio, 0.48, 0.52),
    (P::FieldBlend, 0.4, 0.9),
    (P::ScanX, 0.0, 1.0),
    (P::ScanY, 0.0, 1.0),
    (P::ScanRadius, 0.08, 0.45),
    (P::Width, 0.3, 1.0),
    (P::Anchor, 0.0, 0.4),
    (P::SpectralTilt, 0.0, 1.5),
    (P::ColonyDecay, 0.2, 4.0),
    (P::ColonyInharm, 0.0, 1.0),
    (P::ColonyExcite, 0.0, 1.0),
    (P::Sustain, 0.6, 1.0),
    (P::OutputDb, -12.0, -3.0),
];
const AUTOMATION_EVERY: u64 = 64;
const STORM_EVERY: u64 = 128;
const RESET_EVERY: u64 = 1600;

fn native_on(key: u8, id: i32) -> EventKind {
    EventKind::NoteOn { origin: Origin::Native, channel: 0, key, note_id: id, velocity: 1.0 }
}

/// The events of a case, by absolute frame. Events of different classes
/// never share a frame, so every format orders them the same way.
pub struct Feed {
    case: Case,
    rng: Rng,
    setup: Vec<(u64, EventKind)>,
}

impl Feed {
    pub fn new(case: &Case) -> Feed {
        // The held voices: the engine is latched per note, so Engine is set one frame before each group.
        let mut setup = Vec::new();
        let mut id = 0;
        for (m, count) in case.voices.iter().enumerate() {
            if *count > 0 {
                setup.push((2 * m as u64, EventKind::Param { id: P::Mode, plain: m as f64 }));
                for _ in 0..*count {
                    // Keys from the case's first key (A1) up in fifths: a spread of table levels and injection sites.
                    setup.push((2 * m as u64 + 1, native_on(case.key + (7 * id as u8) % 60, id)));
                    id += 1;
                }
            }
        }
        Feed { case: case.clone(), rng: Rng(1), setup }
    }

    /// Frames of setup before the measured part.
    pub fn setup_frames(&self) -> u64 {
        8
    }

    /// The events of the block `[pos, pos + len)`, in time order.
    pub fn block(&mut self, pos: u64, len: usize, out: &mut Vec<Ev>) {
        out.clear();
        let end = pos + len as u64;
        let mut timed: Vec<(u64, EventKind)> = self.setup.iter().filter(|(at, _)| *at >= pos && *at < end).copied().collect();
        let each = |every: u64, phase: u64| {
            let first = if pos <= phase { phase } else { phase + (pos - phase).div_ceil(every) * every };
            (first..end).step_by(every as usize)
        };
        match self.case.load {
            Load::Steady | Load::Restore => {}
            Load::Automation => {
                for at in each(AUTOMATION_EVERY, AUTOMATION_EVERY) {
                    for (id, lo, hi) in MOVING {
                        timed.push((at, EventKind::Param { id, plain: self.rng.range(lo, hi) }));
                    }
                }
            }
            Load::NoteStorm => {
                // The engine of note n is set on the frame before it.
                for at in each(STORM_EVERY, 31) {
                    timed.push((at, EventKind::Param { id: P::Mode, plain: ((at / STORM_EVERY) % 3) as f64 }));
                }
                for at in each(STORM_EVERY, 32) {
                    let n = at / STORM_EVERY;
                    timed.push((at, native_on(36 + ((n * 7) % 48) as u8, 1000 + (n & 0xFFFF) as i32)));
                }
            }
            Load::Reseed => {
                for at in each(RESET_EVERY, 16) {
                    timed.push((at, EventKind::Param { id: P::Seed, plain: ((at / RESET_EVERY) % 65_536) as f64 }));
                }
            }
        }
        timed.sort_by_key(|e| e.0);
        out.extend(timed.into_iter().map(|(at, kind)| ((at - pos) as u32, kind)));
    }

    /// `true` if a state load falls on the block boundary `pos`.
    pub fn loads_at(&self, pos: u64, len: usize) -> bool {
        self.case.load == Load::Restore && pos > 0 && (pos / RESET_EVERY != (pos + len as u64) / RESET_EVERY)
    }
}

/// `true` if the field ticks on a frame of `[pos, pos + len)` at `rate`:
/// the tick falls on the frame at which the count of frames times 60
/// reaches a multiple of the rate (TDD §3.4).
pub fn has_tick(pos: u64, len: usize, rate: f64) -> bool {
    let rate = rate as u64;
    (pos + len as u64) * TICK_HZ as u64 / rate > pos * TICK_HZ as u64 / rate
}

#[derive(Clone, Copy, Default)]
pub struct Stats {
    pub blocks: usize,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub p999: f64,
    pub max: f64,
    pub over: usize,
}

fn stats(times: &mut [f64], budget: f64) -> Stats {
    if times.is_empty() {
        return Stats::default();
    }
    let over = times.iter().filter(|t| **t > budget).count();
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    times.sort_by(f64::total_cmp);
    let q = |f: f64| times[((times.len() - 1) as f64 * f) as usize];
    Stats { blocks: times.len(), mean, p50: q(0.50), p95: q(0.95), p99: q(0.99), p999: q(0.999), max: times[times.len() - 1], over }
}

pub struct Timing {
    pub all: Stats,
    pub tick: Stats,
    pub no_tick: Stats,
    /// Largest output magnitude of the run.
    pub peak: f32,
}

/// Plays `case` on an activated instrument for `seconds` of audio and times
/// every process call after the setup. The host's side of a call (building
/// the event list, reading telemetry, a state load) is outside the timed
/// part. `watch` is called after every block with the position of its end.
fn drive(instrument: &mut dyn Instrument, case: &Case, seconds: f64, mut watch: impl FnMut(u64, bool) -> Res<()>) -> Res<Timing> {
    let mut feed = Feed::new(case);
    let (mut l, mut r) = (vec![0.0f32; case.block], vec![0.0f32; case.block]);
    let mut events = Vec::new();
    // Setup and a tenth of a second of warm-up, not timed.
    let warm = ((case.rate * 0.1) as u64).max(feed.setup_frames()).div_ceil(case.block as u64);
    let blocks = (((case.rate * seconds) as u64) / case.block as u64).max(10);
    let (mut ticked, mut plain) = (Vec::with_capacity(blocks as usize), Vec::with_capacity(blocks as usize));
    let mut peak = 0.0f32;
    for b in 0..warm + blocks {
        let pos = b * case.block as u64;
        if feed.loads_at(pos, case.block) {
            instrument.load(&case.patch)?;
        }
        feed.block(pos, case.block, &mut events);
        instrument.stage(&events)?;
        let start = Instant::now();
        instrument.run(&mut l, &mut r)?;
        let elapsed = start.elapsed().as_secs_f64();
        instrument.after();
        let tick = has_tick(pos, case.block, case.rate);
        if b >= warm {
            if tick {
                ticked.push(elapsed);
            } else {
                plain.push(elapsed);
            }
        }
        for x in l.iter().chain(r.iter()) {
            if !x.is_finite() || x.abs() > CEILING {
                return Err(format!("{}: sample {x} violates the output bound", case.name).into());
            }
            peak = peak.max(x.abs());
        }
        watch(pos + case.block as u64, tick)?;
    }
    let budget = case.block as f64 / case.rate;
    let mut all: Vec<f64> = ticked.iter().chain(plain.iter()).copied().collect();
    Ok(Timing { all: stats(&mut all, budget), tick: stats(&mut ticked, budget), no_tick: stats(&mut plain, budget), peak })
}

/// What a core case actually ran, read from the engine at the end.
pub struct Ran {
    ticks: u64,
    steps: u32,
    model_time: f64,
    contrast: f32,
    voices: [u32; 3],
    steals: u32,
    injections: u32,
    frames_read: u64,
}

pub fn run_core(case: &Case, seconds: f64) -> Res<(Timing, Ran)> {
    // Telemetry is on, as with an open editor; the reader takes every frame.
    let mut host = CoreHost::new(case.rate, case.block, &case.patch, true)?;
    let mut ticks_seen = 0u64;
    let timing = {
        // The engine is not reachable while `drive` borrows the host, so the tick count is checked afterwards.
        let predicted = &mut ticks_seen;
        drive(&mut host, case, seconds, |_, tick| {
            *predicted += u64::from(tick);
            Ok(())
        })?
    };
    let meter = host.engine.take_meter();
    if host.engine.ticks() != ticks_seen {
        return Err(
            format!("{}: the engine ticked {} times, the sample clock predicts {ticks_seen}", case.name, host.engine.ticks()).into()
        );
    }
    if crate::scenario::fault_count(&meter) != 0 {
        return Err(format!("{}: the engine reported a fault during the benchmark: {meter:?}", case.name).into());
    }
    let frozen = case.patch.frozen();
    let expected = if frozen { 0 } else { (case.patch.get(P::Evolution) / (TICK_HZ as f64 * mor_core::field::DT)).floor() as u32 };
    if meter.steps_last_tick != expected.min(MAX_STEPS) {
        return Err(format!("{}: the last tick ran {} substeps, the case states {expected}", case.name, meter.steps_last_tick).into());
    }
    let voices = [meter.scan_voices, meter.spectrum_voices, meter.colony_voices];
    if case.load != Load::NoteStorm && voices.iter().zip(case.voices.iter()).any(|(a, b)| *a as usize != *b) {
        return Err(format!("{}: voices at the end are {voices:?}, the case states {:?}", case.name, case.voices).into());
    }
    if !frozen && meter.field_flags & flags::LOW_CONTRAST != 0 && case.load != Load::Reseed {
        return Err(format!(
            "{}: the field went flat (std q {}): the readouts would be cheaper than the case states",
            case.name, meter.contrast
        )
        .into());
    }
    Ok((
        timing,
        Ran {
            ticks: host.engine.ticks(),
            steps: meter.steps_last_tick,
            model_time: host.engine.field().model_time(),
            contrast: meter.contrast,
            voices,
            steals: meter.steals,
            injections: meter.injections,
            frames_read: host.frames_read,
        },
    ))
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Format {
    Clap,
    Vst3,
}

/// The case on a packaged binary: the patch arrives through the state call
/// before activation, the notes and automation through the format's events.
pub fn run_packaged(format: Format, package: &Path, case: &Case, seconds: f64) -> Res<Timing> {
    let silent_ok = case.voices.iter().sum::<usize>() == 0 && case.load != Load::NoteStorm;
    let timing = match format {
        Format::Clap => {
            let mut host = ClapHost::load(&package.join(CLAP_NAME))?;
            host.load(&case.patch)?;
            host.activate(case.rate, case.block)?;
            drive(&mut host, case, seconds, |_, _| Ok(()))?
        }
        Format::Vst3 => {
            let mut host = Vst3Host::load(&package.join(VST3_NAME))?;
            host.load(&case.patch)?;
            host.activate(case.rate, case.block)?;
            drive(&mut host, case, seconds, |_, _| Ok(()))?
        }
    };
    if timing.peak == 0.0 && !silent_ok {
        return Err(format!("{}: the packaged plugin's output during the benchmark was silent", case.name).into());
    }
    Ok(timing)
}

pub fn cpu_model() -> String {
    std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| s.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split(':').nth(1)).map(|m| m.trim().to_owned()))
        .or_else(|| std::env::var("PROCESSOR_IDENTIFIER").ok())
        .unwrap_or_else(|| "unknown CPU".into())
}

/// The machine's load average as the kernel reports it (Linux), or a note that it is not available.
pub fn load_average() -> String {
    std::fs::read_to_string("/proc/loadavg")
        .map(|s| s.split_whitespace().take(3).collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "not available".into())
}

/// The CPUs the scheduler may run this process on (Linux), as the kernel prints the list.
fn cpu_affinity() -> Option<String> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    status.lines().find_map(|l| l.strip_prefix("Cpus_allowed_list:")).map(|l| l.trim().to_owned())
}

pub fn os_description() -> String {
    let kernel = std::fs::read_to_string("/proc/sys/kernel/osrelease").map(|s| s.trim().to_owned()).unwrap_or_default();
    if kernel.is_empty() {
        std::env::consts::OS.to_owned()
    } else {
        format!("{} {kernel}", std::env::consts::OS)
    }
}

fn primary(rate: f64, block: usize) -> Case {
    Case {
        name: "8 voices on three engines, automation".into(),
        rate,
        block,
        voices: [3, 2, 3],
        patch: worst_patch(),
        load: Load::Automation,
        key: FIRST_KEY,
    }
}

fn cases() -> Vec<Case> {
    let at = |name: &str, voices: [usize; 3], patch: ParamValues, load: Load| Case {
        name: name.into(),
        rate: 48_000.0,
        block: 256,
        voices,
        patch,
        load,
        key: FIRST_KEY,
    };
    let mut v = vec![primary(48_000.0, 256)];
    // The primary load at the other rates and block sizes, and cut into the smallest partitions.
    for (rate, block) in [(48_000.0, 64usize), (96_000.0, 128), (192_000.0, 256), (48_000.0, 16), (48_000.0, 1)] {
        v.push(primary(rate, block));
    }
    v.push(at("8 voices on three engines, steady", [3, 2, 3], worst_patch(), Load::Steady));
    v.push(at("note storm (a steal and an injection every 128 frames)", [3, 2, 3], worst_patch(), Load::NoteStorm));
    v.push(at("repeated reseed (every second tick)", [3, 2, 3], worst_patch(), Load::Reseed));
    v.push(at("repeated state load (every second tick)", [3, 2, 3], worst_patch(), Load::Restore));
    v.push(at("Scan alone, 8 voices", [8, 0, 0], worst_patch(), Load::Steady));
    v.push(at("Spectrum alone, 8 voices", [0, 8, 0], worst_patch(), Load::Steady));
    v.push(at("Colony alone, 8 voices", [0, 0, 8], worst_patch(), Load::Steady));
    v.push(at("field only, no voices", [0, 0, 0], worst_patch(), Load::Steady));
    v.push(at("frozen field, 8 voices on three engines", [3, 2, 3], worst_patch().with(P::Freeze, 1.0), Load::Steady));
    // ADR 0006: the moved path with the second probe, the directional spectrum of both channels, the
    // drifting chemistry and eight pulses a second from every held note, all at once.
    let mut motion = worst_patch();
    for (id, value) in [
        (P::MotionRate, 2.0),
        (P::DriftFeed, 1.0),
        (P::DriftKill, 1.0),
        (P::DriftDiffusion, 1.0),
        (P::ScanOrbit, 1.0),
        (P::ScanSpin, 1.0),
        (P::ScanBreathe, 1.0),
        (P::ScanMorph, 1.0),
        (P::ProbeCross, 1.0),
        (P::SpectrumFocus, 1.0),
        (P::SpectrumSpin, 1.0),
        (P::DisturbRate, 8.0),
    ] {
        motion = motion.with(id, value);
    }
    v.push(at("every motion control at full depth, 8 voices on three engines", [3, 2, 3], motion, Load::Steady));
    v
}

/// The World engine's cases (ADR 0009): the worst admitted field underneath as in every other case (it keeps
/// running, unheard), one held note (the voice that carries it runs unheard too), and the world: its medium at its
/// own rate and its body on every sample, for as long as the note is down.
///
/// Every world on A2. Then the three whose medium is clocked by the key (Struck Rooms, Struck Sheet, Burst) on A3,
/// A4 and C5, where the medium takes 2, 4 and 4.8 steps per sample at 48 kHz: their cost grows with the key.
fn world_cases() -> Vec<Case> {
    let case = |w: usize, key: u8, name: &str| Case {
        name: format!("World: {} on {name}", mor_core::world::NAMES[w]),
        rate: 48_000.0,
        block: 256,
        voices: [1, 0, 0],
        patch: worst_patch().with(P::World, w as f64),
        load: Load::Steady,
        key,
    };
    let mut v: Vec<Case> = (1..=mor_core::world::WORLDS).map(|w| case(w, 45, "A2")).collect();
    for w in KEY_CLOCKED {
        for (key, name) in [(57u8, "A3"), (69, "A4"), (72, "C5")] {
            v.push(case(w, key, name));
        }
    }
    v
}

/// The worlds whose medium is clocked by the key: Struck Rooms, Struck Sheet, Burst.
const KEY_CLOCKED: [usize; 3] = [1, 4, 9];

const HEADER: &str = "| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |\n|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n";

fn rows(out: &mut String, label: &str, case: &Case, t: &Timing) {
    let budget = case.block as f64 / case.rate;
    let pct = |x: f64| 100.0 * x / budget;
    for (which, s) in [("all", &t.all), ("with a tick", &t.tick), ("no tick", &t.no_tick)] {
        if s.blocks == 0 {
            let _ =
                writeln!(out, "| {label}{} | {} | {} | | 0 | {which} | | | | | | | | | |", case.name, case.rate as u32 / 1000, case.block);
            continue;
        }
        let _ = writeln!(
            out,
            "| {label}{} | {} | {} | {}/{}/{} | {} | {which} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} | {:.1} % | {:.1} % | {} |",
            case.name,
            case.rate as u32 / 1000,
            case.block,
            case.voices[0],
            case.voices[1],
            case.voices[2],
            s.blocks,
            s.mean * 1e6,
            s.p50 * 1e6,
            s.p95 * 1e6,
            s.p99 * 1e6,
            s.p999 * 1e6,
            s.max * 1e6,
            pct(s.p99),
            pct(s.max),
            s.over,
        );
    }
}

fn progress(label: &str, case: &Case, t: &Timing) {
    eprintln!(
        "{label:5} {:56} {:3} kHz block {:4}: p99 {:7.1} µs (tick {:7.1}, no tick {:7.1}), max {:7.1} µs, over {}",
        case.name,
        case.rate as u32 / 1000,
        case.block,
        t.all.p99 * 1e6,
        t.tick.p99 * 1e6,
        t.no_tick.p99 * 1e6,
        t.all.max * 1e6,
        t.all.over
    );
}

/// TDD §14 targets for the 48 kHz / 256-frame case, in seconds.
const TARGET_P99: f64 = 1.6e-3;
const TARGET_P999: f64 = 2.7e-3;
/// Minutes of audio the TDD §14 target is defined over.
const TARGET_MINUTES: f64 = 10.0;

pub fn bench(args: &Args) -> Res<()> {
    let seconds: f64 = args.num("--seconds", 10.0)?;
    if !(seconds.is_finite() && seconds > 0.0) {
        return Err("--seconds must be a positive number".into());
    }
    let target_minutes: f64 = args.num("--target-minutes", 0.0)?;
    // The target is defined over 10 minutes of audio (TDD §14): checked before anything runs.
    if args.flag("--enforce-target") && (target_minutes.is_nan() || target_minutes < TARGET_MINUTES) {
        return Err("--enforce-target needs --target-minutes 10 or more: the TDD §14 target is defined over 10 minutes".into());
    }
    let package = args.get("--package").map(std::path::PathBuf::from);
    if let Some(dir) = &package {
        // Only a complete, intact package is measured.
        crate::package::verify(dir, &crate::package::platform(None)?)?;
    }
    let mut out = String::new();
    let _ = writeln!(out, "# Benchmark (TDD §14, MOR-06 / MOR-12)\n");
    let _ = writeln!(
        out,
        "`cargo xtask bench --seconds {seconds}{}{}`, Morphogenesis {}, revision `{}`.\n",
        package.as_ref().map(|p| format!(" --package {}", p.display())).unwrap_or_default(),
        if target_minutes > 0.0 { format!(" --target-minutes {target_minutes}") } else { String::new() },
        mor_core::VERSION,
        crate::git_revision(),
    );
    let _ = writeln!(out, "* CPU: {} ({} logical cores)", cpu_model(), std::thread::available_parallelism().map(|n| n.get()).unwrap_or(0));
    let _ = writeln!(out, "* OS: {}", os_description());
    if let Some(cpus) = cpu_affinity() {
        let _ = writeln!(out, "* CPUs this run was allowed on: {cpus}");
    }
    let _ = writeln!(out, "* Load average of the machine when the run started (1, 5, 15 minutes): {}", load_average());
    let _ = writeln!(
        out,
        "* Compiler: Rust {} (release profile: opt-level 3, thin LTO, 4 codegen units), target `{}`",
        env!("XTASK_RUSTC"),
        env!("XTASK_TARGET")
    );
    let _ = writeln!(
        out,
        "* Length of each case: {seconds} s of audio after 0.1 s of warm-up{}",
        if seconds < 10.0 { " (**a short run**)" } else { "" }
    );
    let _ = writeln!(
        out,
        "* Measured: wall-clock time of each process call on one thread at normal priority. For the core that is\n  `Engine::process` plus the telemetry publish, with telemetry on (as with an open editor; a reader takes every frame\n  between calls). Building the event list, reading telemetry and issuing a state load are the host's side of a call and\n  are not in the timed part.\n* Every case runs the whole instrument: the {n}×{n} field, Evolution Rate 480 (16 substeps on every tick, the cap),\n  all three readouts for both stereo channels on every tick (Stereo Width above 0), and the voices listed. The tool\n  refuses a case whose last tick did not run the stated substeps, whose voices are not the stated ones, or whose\n  field went flat (a flat field has cheaper readouts). The field ticks 60 times per second of audio: rows *with a\n  tick* are the blocks that contain one, rows *no tick* the others.\n* Automation: one point every {AUTOMATION_EVERY} frames on each of {} continuous parameters ({}); the chemistry moves within a few\n  per cent of the patch so the field keeps its pattern.\n* Blocks are processed back to back, faster than real time: the lengths are lengths of audio, not of the run, and\n  the caches stay warmer than they would between the callbacks of an audio device.\n",
        MOVING.len(),
        MOVING.iter().map(|m| m.0.desc().key).collect::<Vec<_>>().join(", "),
        n = mor_core::field::N,
    );
    let _ = writeln!(
        out,
        "**This is a software measurement on a shared, virtualized development machine. It is not a real-time device test and\nnot the dedicated-hardware evidence TDD §14 asks for.** A block that took longer than its deadline here was usually\npre-empted by the operating system; with an audio device it would be an xrun. At small block sizes a block that\ncontains a tick cannot meet the block's deadline by design (TDD §14): the tick's work is the same whatever the block size.\n"
    );
    // `--world-only`: the World engine's section and one classic row measured in the same run, nothing else.
    let world_only = args.flag("--world-only");
    if world_only && (package.is_some() || target_minutes > 0.0) {
        return Err("--world-only measures the core only: leave out --package and --target-minutes".into());
    }
    let _ = writeln!(out, "## Core engine\n");
    out.push_str(HEADER);
    let mut ran = String::new();
    let _ = writeln!(
        ran,
        "| Case | kHz | Block | Ticks | Substeps in the last tick | Model time | std(q) at the end | Voices S/Sp/C at the end | Steals | Injections | Telemetry frames read |\n|---|---:|---:|---:|---:|---:|---:|---|---:|---:|---:|"
    );
    for case in cases().into_iter().take(if world_only { 1 } else { usize::MAX }) {
        let (timing, r) = run_core(&case, seconds)?;
        rows(&mut out, "", &case, &timing);
        progress("core", &case, &timing);
        let _ = writeln!(
            ran,
            "| {} | {} | {} | {} | {} | {:.0} | {:.4} | {}/{}/{} | {} | {} | {} |",
            case.name,
            case.rate as u32 / 1000,
            case.block,
            r.ticks,
            r.steps,
            r.model_time,
            r.contrast,
            r.voices[0],
            r.voices[1],
            r.voices[2],
            r.steals,
            r.injections,
            r.frames_read
        );
    }
    let _ = writeln!(out, "\n### What each core case ran (read from the engine at the end)\n\n{ran}");
    let _ = writeln!(
        out,
        "The reseed and state-load cases start the field again from its seed every second tick, so their model time and\ncontrast are those of a field two ticks old. No case reported a solver, readout, voice or output fault."
    );
    if world_only {
        let _ = writeln!(out, "\n**`--world-only`: of the classic cases only the first was run, as a reference taken in the same run.**");
    }
    // The World engine (ADR 0009). Its cost is the world's own; nothing here is a target, and nothing is left out.
    let _ = writeln!(out, "\n## World engine (ADR 0009)\n");
    let _ = writeln!(
        out,
        "48 kHz, 256-frame blocks (deadline 5.333 ms), one held note, the world's medium at its own rate and its body on\nevery sample; underneath, the same worst-case chemical field and the voice that carries the note, both unheard.\nEvery world on A2; then the three whose medium is clocked by the key on A3, A4 and C5, where the medium takes 2, 4\nand 4.8 steps per sample (ADR 0009): their cost grows with the key. *Mean of deadline* is the share of one core the instrument takes with that world. The World\nengine has no cost target; these are measurements. A world whose blocks pass the deadline **cannot play in real\ntime at this block size on this machine in this state**.\n"
    );
    out.push_str(HEADER);
    let mut summary = String::from("| World | Mean of deadline (share of one core) | p99 of deadline | p99.9 of deadline | Max of deadline | Blocks over the deadline |\n|---|---:|---:|---:|---:|---:|\n");
    let (mut over, mut tight) = (Vec::new(), Vec::new());
    for case in world_cases() {
        let (timing, _) = run_core(&case, seconds)?;
        rows(&mut out, "", &case, &timing);
        progress("world", &case, &timing);
        let budget = case.block as f64 / case.rate;
        let s = &timing.all;
        let pct = |t: f64| 100.0 * t / budget;
        let name = case.name.trim_start_matches("World: ").to_owned();
        let _ = writeln!(
            summary,
            "| {name} | {:.0} % | {:.0} % | {:.0} % | {:.0} % | {} of {} |",
            pct(s.mean),
            pct(s.p99),
            pct(s.p999),
            pct(s.max),
            s.over,
            s.blocks
        );
        if s.over > 0 {
            over.push(format!("{name} ({} of {})", s.over, s.blocks));
        } else if pct(s.p99) > 50.0 {
            tight.push(format!("{name} ({:.0} %)", pct(s.p99)));
        }
    }
    let _ = writeln!(out, "\n### The worlds side by side\n\n{summary}");
    let _ = writeln!(
        out,
        "Blocks over the deadline in this run: {}. No block over the deadline but a p99 above half of it: {}.",
        if over.is_empty() { "none".to_owned() } else { format!("**{}**", over.join(", ")) },
        if tight.is_empty() { "none".to_owned() } else { tight.join(", ") },
    );
    if let Some(dir) = &package {
        let _ = writeln!(out, "\n## Packaged adapters, through their real entry points\n");
        let _ = writeln!(
            out,
            "`{}` loaded with `dlopen` and driven through `clap_entry` → factory → `process` (clack-host), and\n`{}` through `GetPluginFactory` → `IComponent`/`IAudioProcessor::process`, from the verified package `{}`.\nThe patch arrives through the state call, notes and automation as the format's own events: the adapter's event\ntranslation, parameter publishing, meter and note-end handling are inside the timed call. The editor is closed, so\ntelemetry is **off** in these rows (in the core rows it is on). The engine's counters are not readable through the\nABI; the tool checks that every sample is finite and at or below the ceiling and that the output is not silent.\n",
            CLAP_NAME,
            VST3_NAME,
            dir.display()
        );
        out.push_str(HEADER);
        let wanted = [Load::Automation, Load::Steady, Load::NoteStorm, Load::Reseed, Load::Restore];
        for case in cases().into_iter().filter(|c| c.rate == 48_000.0 && c.block == 256 && c.voices == [3, 2, 3] && !c.patch.frozen()) {
            if !wanted.contains(&case.load) {
                continue;
            }
            for (format, label) in [(Format::Clap, "CLAP: "), (Format::Vst3, "VST3: ")] {
                let timing = run_packaged(format, dir, &case, seconds)?;
                rows(&mut out, label, &case, &timing);
                progress(label.trim_end_matches(": "), &case, &timing);
            }
        }
    }
    let mut target_met = None;
    if target_minutes > 0.0 {
        let case = primary(48_000.0, 256);
        let _ = writeln!(out, "\n## TDD §14 target case, {target_minutes} minutes of audio\n");
        let _ = writeln!(
            out,
            "Target (a design hypothesis of the TDD, for a dedicated machine): 48 kHz, 256-frame blocks (deadline 5.333 ms), the\nworst admitted field (Evolution Rate 480, 16 substeps on every tick), both stereo channels of every readout, eight\nvoices including Colony, telemetry (core rows) and automation: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms, no block over the\ndeadline in 10 minutes.{}\n",
            if target_minutes < TARGET_MINUTES { format!(" **This run is {target_minutes} minutes, not 10.**") } else { String::new() }
        );
        out.push_str(HEADER);
        let mut verdicts = String::new();
        let mut all_ok = true;
        let mut judge = |label: &str, timing: &Timing, out: &mut String| {
            rows(out, label, &case, timing);
            progress(if label.is_empty() { "core" } else { label.trim_end_matches(": ") }, &case, timing);
            let s = &timing.all;
            let ok = s.p99 <= TARGET_P99 && s.p999 <= TARGET_P999 && s.over == 0;
            all_ok &= ok;
            let verdict = |good: bool| if good { "within the target" } else { "ABOVE the target on this machine" };
            let _ = writeln!(
                verdicts,
                "* {}: p99 is {:.3} ms ({}); p99.9 is {:.3} ms ({}); {} of {} blocks exceeded the 5.333 ms deadline ({}).",
                if label.is_empty() { "core" } else { label.trim_end_matches(": ") },
                s.p99 * 1e3,
                verdict(s.p99 <= TARGET_P99),
                s.p999 * 1e3,
                verdict(s.p999 <= TARGET_P999),
                s.over,
                s.blocks,
                verdict(s.over == 0)
            );
        };
        let (timing, _) = run_core(&case, target_minutes * 60.0)?;
        judge("", &timing, &mut out);
        if let Some(dir) = &package {
            for (format, label) in [(Format::Clap, "CLAP: "), (Format::Vst3, "VST3: ")] {
                let timing = run_packaged(format, dir, &case, target_minutes * 60.0)?;
                judge(label, &timing, &mut out);
            }
        }
        let _ = writeln!(out, "\n{verdicts}");
        if target_minutes >= TARGET_MINUTES {
            target_met = Some(all_ok);
        }
    }
    let _ = writeln!(
        out,
        "\nLoad average when the run ended: {}. Other work on the machine during a run shows up in the upper percentiles and in\nthe count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.",
        load_average()
    );
    match args.get("--out") {
        Some(path) => {
            if let Some(dir) = Path::new(path).parent() {
                if !dir.as_os_str().is_empty() {
                    std::fs::create_dir_all(dir)?;
                }
            }
            std::fs::write(path, &out)?;
            println!("wrote {path}");
        }
        None => print!("{out}"),
    }
    if args.flag("--enforce-target") {
        match target_met {
            Some(true) => {}
            Some(false) => return Err("the TDD §14 target was not met in this run (see the report)".into()),
            None => return Err("--enforce-target needs --target-minutes 10 or more".into()),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ticks_are_predicted_from_the_sample_count() {
        // 48 kHz: the 800th, 1600th … frame ticks.
        assert!(!has_tick(0, 799, 48_000.0) && has_tick(0, 800, 48_000.0) && has_tick(799, 1, 48_000.0) && !has_tick(800, 799, 48_000.0));
        // 44.1 kHz: 735 frames per tick.
        assert_eq!((0..44_100u64).filter(|n| has_tick(*n, 1, 44_100.0)).count(), 60);
        assert!(has_tick(734, 1, 44_100.0));
    }

    #[test]
    fn every_case_is_the_whole_instrument_and_feeds_are_partition_independent() {
        for case in cases() {
            assert_eq!(case.patch.get(P::Evolution), 480.0, "{}", case.name);
            assert!(case.patch.get(P::Width) > 0.0);
            // The same events whatever the block size.
            let collect = |block: usize| {
                let mut feed = Feed::new(&case);
                let (mut all, mut events) = (Vec::new(), Vec::new());
                for pos in (0..4_800u64).step_by(block) {
                    feed.block(pos, block, &mut events);
                    all.extend(events.iter().map(|(at, kind)| (pos + *at as u64, *kind)));
                }
                all
            };
            let (a, b) = (collect(1), collect(480));
            assert_eq!(a.len(), b.len(), "{}", case.name);
            // Values come from one generator in time order, so they agree too.
            assert!(a == b, "{}", case.name);
            // No two classes of events on one frame: every format orders them alike.
            for w in a.windows(2) {
                if w[0].0 == w[1].0 {
                    assert_eq!(w[0].1.is_param(), w[1].1.is_param(), "{}: {:?} {:?}", case.name, w[0], w[1]);
                }
            }
        }
        let primary = &cases()[0];
        assert_eq!((primary.rate, primary.block, primary.voices, primary.load), (48_000.0, 256, [3, 2, 3], Load::Automation));
    }

    #[test]
    fn a_short_core_run_plays_the_stated_voices_at_the_stated_substeps() {
        // A world case runs like any other: the note is held, the field underneath takes its sixteen substeps.
        let (timing, ran) = run_core(&world_cases()[9], 0.2).unwrap();
        assert_eq!((ran.steps, ran.voices, world_cases().len()), (16, [1, 0, 0], 19));
        assert!(world_cases().iter().skip(10).all(|c| c.key > 45) && cases().iter().all(|c| c.key == FIRST_KEY));
        assert!(timing.peak > 0.0, "the world is heard");
        let (timing, ran) = run_core(&cases()[0], 0.5).unwrap();
        assert_eq!((ran.steps, ran.voices), (16, [3, 2, 3]));
        assert!(timing.tick.blocks > 0 && timing.no_tick.blocks > 0 && timing.peak > 0.0);
        assert_eq!(timing.all.blocks, timing.tick.blocks + timing.no_tick.blocks);
        assert!(ran.frames_read > 0, "telemetry was published and read");
    }
}
