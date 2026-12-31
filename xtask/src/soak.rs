//! The soak run (MOR-12): the instrument under worst-rate automation, full
//! polyphony on all three engines, the largest substep count, periodic
//! reseeds, state loads and resets, for a wall-clock duration, with every
//! block checked.
//!
//! Two core engines always run, each on its own thread. With `--package`
//! the packaged CLAP and VST3 binaries run too, each in lock step with a
//! reference engine that is fed the same canonical events: their audio must
//! match the reference bit for bit in every block, and the counters
//! reported for them are the reference's (a plugin's own meter is not
//! readable through its ABI).
//!
//! A violation of any invariant ends the run with a non-zero exit code.

use crate::bench::{cpu_model, load_average, os_description};
use crate::host::{ClapHost, CoreHost, Ev, Instrument, Vst3Host};
use crate::package::{CLAP_NAME, VST3_NAME};
use crate::{Args, Res};
use mor_core::analysis::Rng;
use mor_core::engine::{Engine, PrepareSpec, CEILING};
use mor_core::field::MAX_STEPS;
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
use mor_core::params::{ParamId as P, ParamValues, Scope, DESCRIPTORS};
use mor_core::readout::telemetry::flags;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

const RATES: [f64; 7] = [32_000.0, 44_100.0, 48_000.0, 88_200.0, 96_000.0, 176_400.0, 192_000.0];
const SIZES: [usize; 8] = [1, 7, 64, 127, 256, 511, 1024, 4096];
const MAX_BLOCK: usize = 4096;
/// Blocks between two actions (reseed, state load, reset, silence gap).
const ACTION_EVERY: u64 = 97;
/// Resident-set growth after warm-up that fails the run, in KiB.
const GROWTH_LIMIT_KIB: i64 = 16 * 1024;
/// Rounds every runner completes before the resident set is taken as warm.
const WARM_ROUNDS: u32 = 3;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Round {
    /// Evolution Rate 480 throughout, eight voices over the three engines,
    /// dense automation of every continuous control over its whole range.
    Worst,
    /// A random patch from the whole admitted range and random events of every kind.
    Random,
}

#[derive(Clone, Debug, Default)]
struct Summary {
    label: String,
    rounds: u32,
    blocks: u64,
    frames: u64,
    /// Frames compared bit for bit with the reference engine (packaged runners).
    compared: u64,
    /// Blocks checked for exact silence because nothing was sounding and no note arrived.
    silent_checked: u64,
    peak: f32,
    pre_peak: f32,
    protection: u64,
    steals: u64,
    evictions: u64,
    ticks: u64,
    max_steps: u32,
    max_voices: u32,
    max_by_engine: [u32; 3],
    /// Blocks after which all three engines had sounding voices.
    three_engines: u64,
    reseeds: u64,
    loads: u64,
    resets: u64,
    gaps: u64,
    /// Solver faults injected on purpose and recovered from (core runners).
    drills: u64,
}

/// Adds the growth of a cumulative counter that starts over when its engine is reset or replaced.
fn bump(total: &mut u64, previous: &mut u32, now: u32) {
    *total += if now >= *previous { now - *previous } else { now } as u64;
    *previous = now;
}

#[derive(Default)]
struct Previous {
    protection: u32,
    steals: u32,
    evictions: u32,
    ticks: u32,
}

fn random_patch(rng: &mut Rng, round: Round) -> ParamValues {
    let mut patch = ParamValues::default();
    for d in DESCRIPTORS.iter() {
        patch.set(d.id, d.to_plain(rng.unit()));
    }
    if round == Round::Worst {
        // The worst admitted load of the three engines. A world would be heard instead of them (ADR 0009), so the
        // worst round keeps World off; the random rounds play the worlds, with everything else.
        patch = patch.with(P::Evolution, 480.0).with(P::Freeze, 0.0).with(P::World, 0.0);
    }
    patch
}

/// The eight voices: three on Scan, two on Spectrum, three on Colony. The
/// engine is latched per note, so Engine is set one frame before each group.
fn strike(rng: &mut Rng, serial: &mut i32, out: &mut Vec<Ev>) {
    for (m, count) in [3u32, 2, 3].iter().enumerate() {
        out.push((2 * m as u32, EventKind::Param { id: P::Mode, plain: m as f64 }));
        for _ in 0..*count {
            *serial = (*serial + 1) & 0xFFFF;
            let key = 24 + rng.below(72) as u8;
            out.push((
                2 * m as u32 + 1,
                EventKind::NoteOn { origin: Origin::Native, channel: 0, key, note_id: *serial, velocity: 0.25 + 0.75 * rng.unit() as f32 },
            ));
        }
    }
}

/// A random performance event.
fn random_performance(rng: &mut Rng) -> EventKind {
    let channel = rng.below(16) as u8;
    let key = 20 + rng.below(90) as u8;
    let origin = if rng.below(2) == 0 { Origin::Midi } else { Origin::Native };
    match rng.below(16) {
        0..=7 => EventKind::NoteOn {
            origin,
            channel,
            key,
            note_id: if rng.below(2) == 0 { -1 } else { rng.below(256) as i32 },
            velocity: rng.unit() as f32,
        },
        8..=11 => EventKind::NoteOff { origin, addr: NoteAddr { channel: channel as i16, key: key as i16, note_id: -1 } },
        12 => EventKind::Sustain { channel, down: rng.below(2) == 0 },
        13 => EventKind::PitchBend { channel, value: rng.range(-1.0, 1.0) as f32 },
        14 => match rng.below(3) {
            0 => EventKind::AllNotesOff { channel },
            1 => EventKind::AllSoundOff { channel },
            _ => EventKind::ResetControllers { channel },
        },
        _ => EventKind::NoteChoke { addr: NoteAddr { channel: -1, key: key as i16, note_id: -1 } },
    }
}

/// A random automation point. In a worst round only the continuous
/// controls move (Evolution Rate, Freeze, Engine and Seed keep the round's
/// load); in a random round everything does.
fn random_param(rng: &mut Rng, round: Round) -> EventKind {
    loop {
        let d = &DESCRIPTORS[rng.below(DESCRIPTORS.len() as u64) as usize];
        let continuous = matches!(d.scope, Scope::Smoothed | Scope::SmoothedTick) && d.id != P::Evolution;
        if round == Round::Random || continuous {
            return EventKind::Param { id: d.id, plain: d.to_plain(rng.unit()) };
        }
    }
}

struct Shared {
    abort: AtomicBool,
    log: Mutex<String>,
    /// Rounds completed per runner.
    rounds: Vec<AtomicU32>,
}

impl Shared {
    fn say(&self, line: String) {
        println!("{line}");
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        log.push_str(&line);
        log.push('\n');
    }
}

/// One round on an activated instrument holding the round's patch at
/// `rate`. A packaged instrument comes with the reference engine it must
/// match; the core is asked for its own meter.
fn play_round(
    instrument: &mut dyn Instrument,
    mut reference: Option<Engine>,
    round: Round,
    rate: f64,
    rng: &mut Rng,
    until: Instant,
    shared: &Shared,
    s: &mut Summary,
) -> Res<()> {
    let label = s.label.clone();
    let (mut l, mut r) = (vec![0.0f32; MAX_BLOCK], vec![0.0f32; MAX_BLOCK]);
    let (mut rl, mut rr) = (vec![0.0f32; MAX_BLOCK], vec![0.0f32; MAX_BLOCK]);
    let mut buffer = EventBuffer::new();
    let mut events: Vec<Ev> = Vec::new();
    let mut previous = Previous::default();
    let (mut serial, mut quiet, mut strike_now, mut action, mut block_in_round) = (0i32, 0u32, true, 0u64, 0u64);
    let mut what = "start";
    // Whether something was sounding after the last block (nothing is before the first).
    let mut sounding = false;
    while Instant::now() < until && !shared.abort.load(Ordering::Relaxed) {
        events.clear();
        block_in_round += 1;
        let mut n = SIZES[rng.below(SIZES.len() as u64) as usize];
        let mut gap_starts = false;
        if quiet > 0 {
            // Inside a silence gap: no events at all; the voices are struck again after it.
            quiet -= 1;
            n = 256;
            strike_now = quiet == 0;
        } else {
            if block_in_round % ACTION_EVERY == 0 {
                n = 256;
                action += 1;
                match action % 4 {
                    0 => {
                        what = "reseed";
                        events.push((0, EventKind::Param { id: P::Seed, plain: rng.below(65_536) as f64 }));
                        s.reseeds += 1;
                    }
                    1 => {
                        what = "state load";
                        let patch = random_patch(rng, round);
                        instrument.load(&patch)?;
                        if let Some(engine) = reference.as_mut() {
                            engine.restore(&patch);
                        }
                        s.loads += 1;
                    }
                    2 => {
                        what = "reset";
                        instrument.reset()?;
                        if let Some(engine) = reference.as_mut() {
                            instrument.reset_reference(engine)?;
                        }
                        previous = Previous::default();
                        sounding = false;
                        strike_now = true;
                        s.resets += 1;
                    }
                    _ => {
                        what = "silence gap";
                        for channel in 0..16u8 {
                            events.push((0, EventKind::AllSoundOff { channel }));
                        }
                        gap_starts = true;
                        quiet = 3;
                        s.gaps += 1;
                    }
                }
            }
            if !gap_starts {
                if strike_now {
                    strike_now = false;
                    n = n.max(256);
                    strike(rng, &mut serial, &mut events);
                }
                let count = rng.below(if round == Round::Worst { 33 } else { 48 }) as usize;
                let mut offsets: Vec<u32> = (0..count).map(|_| rng.below(n as u64) as u32).collect();
                offsets.sort();
                for at in offsets {
                    let performance = if round == Round::Worst { rng.below(16) == 0 } else { rng.below(4) != 0 };
                    events.push((at, if performance { random_performance(rng) } else { random_param(rng, round) }));
                }
                events.sort_by_key(|e| e.0);
            }
        }
        let canonical = instrument.canonical(&events);
        let note_arrives = canonical.iter().any(|(_, k)| matches!(k, EventKind::NoteOn { .. }));
        instrument.process(&events, &mut l[..n], &mut r[..n])?;
        let (meter, now_sounding) = match reference.as_mut() {
            Some(engine) => {
                buffer.clear();
                for (at, kind) in &canonical {
                    buffer.push(*at, *kind);
                }
                let status = engine.process(&buffer, &mut rl[..n], &mut rr[..n]);
                engine.drain_note_ends(|_| true);
                if status.rejected {
                    return Err(format!("{label}: the reference engine rejected block {}", s.blocks).into());
                }
                for i in 0..n {
                    if l[i].to_bits() != rl[i].to_bits() || r[i].to_bits() != rr[i].to_bits() {
                        return Err(format!(
                            "{label}: block {} ({round:?} round at {rate} Hz, {n} frames, last action: {what}): frame {i} is {} / {}, the reference engine gives {} / {}",
                            s.blocks, l[i], r[i], rl[i], rr[i]
                        )
                        .into());
                    }
                }
                s.compared += n as u64;
                let now_sounding = engine.bank().is_sounding();
                (engine.take_meter(), now_sounding)
            }
            None => instrument.inspect().ok_or("an instrument without a reference engine must be readable")?,
        };
        let mut zero = true;
        for i in 0..n {
            if !(l[i].is_finite() && r[i].is_finite()) || l[i].abs() > CEILING || r[i].abs() > CEILING {
                return Err(format!("{label}: block {}: sample {} / {} violates the output bound", s.blocks, l[i], r[i]).into());
            }
            zero &= l[i] == 0.0 && r[i] == 0.0;
            s.peak = s.peak.max(l[i].abs()).max(r[i].abs());
        }
        if !sounding && !note_arrives {
            if !zero {
                return Err(format!(
                    "{label}: block {} (last action: {what}): nothing was sounding and no note arrived, yet the output is not exact silence",
                    s.blocks
                )
                .into());
            }
            s.silent_checked += 1;
        }
        sounding = now_sounding;
        if crate::scenario::fault_count(&meter) != 0 || meter.note_ends_dropped != 0 || meter.voices > 8 || meter.residuals > 16 {
            return Err(format!("{label}: block {} (last action: {what}): invariant violated: {meter:?}", s.blocks).into());
        }
        bump(&mut s.protection, &mut previous.protection, meter.protection);
        bump(&mut s.steals, &mut previous.steals, meter.steals);
        bump(&mut s.evictions, &mut previous.evictions, meter.residual_evictions);
        bump(&mut s.ticks, &mut previous.ticks, meter.ticks);
        s.pre_peak = s.pre_peak.max(meter.pre_peak);
        s.max_steps = s.max_steps.max(meter.steps_last_tick);
        s.max_voices = s.max_voices.max(meter.voices);
        for (m, v) in [meter.scan_voices, meter.spectrum_voices, meter.colony_voices].iter().enumerate() {
            s.max_by_engine[m] = s.max_by_engine[m].max(*v);
        }
        s.three_engines += u64::from(meter.scan_voices > 0 && meter.spectrum_voices > 0 && meter.colony_voices > 0);
        s.blocks += 1;
        s.frames += n as u64;
    }
    Ok(())
}

/// Fault injection through the production path (core runners): the next
/// solver candidate is corrupted; the engine must refuse it, keep the last
/// good field, latch and count the fault, keep its output finite, and
/// evolve again after a new Seed.
fn fault_drill(host: &mut CoreHost, rate: f64) -> Res<()> {
    let tick = (rate / 60.0).ceil() as usize + 1;
    let (mut l, mut r) = (vec![0.0f32; tick], vec![0.0f32; tick]);
    // Make sure the solver runs on the next tick, whatever the round left behind, and that no held
    // note disturbs the field during the drill (ADR 0006): an injection applied on the tick whose
    // candidate is refused is part of the last good field, and the comparison below would not know it.
    host.process(
        &[
            (0, EventKind::Param { id: P::Freeze, plain: 0.0 }),
            (0, EventKind::Param { id: P::Evolution, plain: 480.0 }),
            (0, EventKind::Param { id: P::DisturbRate, plain: 0.0 }),
        ],
        &mut l,
        &mut r,
    )?;
    // A second: the Disturbance Rate glides to exactly 0 (40 ms time constant) and the last pulse is applied.
    for _ in 0..64 {
        host.process(&[], &mut l, &mut r)?;
    }
    let before = host.engine.take_meter();
    if before.steps_last_tick == 0 {
        return Err(format!("fault drill: the solver is not running before the drill ({before:?})").into());
    }
    let good: Vec<f64> = host.engine.field().v().to_vec();
    host.engine.field_mut().poison();
    host.process(&[], &mut l, &mut r)?;
    let m = host.engine.take_meter();
    if m.solver_faults != before.solver_faults + 1 || m.field_flags & flags::FAULT == 0 {
        return Err(format!("fault drill: the corrupted candidate was not refused and latched ({m:?})").into());
    }
    if host.engine.field().v() != good.as_slice() {
        return Err("fault drill: the last good field was not kept".into());
    }
    host.process(&[], &mut l, &mut r)?;
    if l.iter().chain(r.iter()).any(|x| !x.is_finite() || x.abs() > CEILING) {
        return Err("fault drill: the output is not finite and bounded while the field is paused".into());
    }
    let seed = (host.engine.values().seed() as f64 + 1.0) % 65_536.0;
    host.process(&[(0, EventKind::Param { id: P::Seed, plain: seed })], &mut l, &mut r)?;
    host.process(&[], &mut l, &mut r)?;
    let m = host.engine.take_meter();
    if m.field_flags & flags::FAULT != 0 || m.steps_last_tick == 0 {
        return Err(format!("fault drill: the field did not evolve again after a new seed ({m:?})").into());
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Core,
    Clap,
    Vst3,
}

/// One runner: rounds until `deadline`, a new instance for every round.
fn runner(kind: Kind, index: usize, package: Option<&Path>, deadline: Instant, round_length: Duration, shared: &Shared) -> Res<Summary> {
    let label = match kind {
        Kind::Core => format!("core {}", index + 1),
        Kind::Clap => "CLAP".to_owned(),
        Kind::Vst3 => "VST3".to_owned(),
    };
    let mut s = Summary { label, ..Summary::default() };
    let mut rng = Rng(2026 + 7919 * index as u64);
    let reference = |rate: f64, patch: &ParamValues| Engine::new(PrepareSpec { sample_rate: rate, max_block: MAX_BLOCK }, patch);
    while Instant::now() < deadline && !shared.abort.load(Ordering::Relaxed) {
        let rate = RATES[(s.rounds as usize + index) % RATES.len()];
        let round = if s.rounds % 2 == 0 { Round::Worst } else { Round::Random };
        let patch = random_patch(&mut rng, round);
        let until = (Instant::now() + round_length).min(deadline);
        match kind {
            Kind::Core => {
                // Telemetry on, as with an open editor.
                let mut host = CoreHost::new(rate, MAX_BLOCK, &patch, true)?;
                play_round(&mut host, None, round, rate, &mut rng, until, shared, &mut s)?;
                if round == Round::Worst {
                    fault_drill(&mut host, rate)?;
                    s.drills += 1;
                }
            }
            Kind::Clap => {
                let mut host = ClapHost::load(&package.expect("a packaged runner has a package").join(CLAP_NAME))?;
                host.load(&patch)?;
                host.activate(rate, MAX_BLOCK)?;
                play_round(&mut host, Some(reference(rate, &patch)?), round, rate, &mut rng, until, shared, &mut s)?;
            }
            Kind::Vst3 => {
                let mut host = Vst3Host::load(&package.expect("a packaged runner has a package").join(VST3_NAME))?;
                host.load(&patch)?;
                host.activate(rate, MAX_BLOCK)?;
                play_round(&mut host, Some(reference(rate, &patch)?), round, rate, &mut rng, until, shared, &mut s)?;
            }
        }
        s.rounds += 1;
        shared.rounds[index].store(s.rounds, Ordering::Relaxed);
    }
    Ok(s)
}

fn rss_kib() -> Option<u64> {
    let statm = std::fs::read_to_string("/proc/self/statm").ok()?;
    let pages: u64 = statm.split_whitespace().nth(1)?.parse().ok()?;
    Some(pages * 4)
}

/// Runs the instrument for `--minutes` of wall-clock time and checks every
/// block: finite, at or below the ceiling, exact silence when nothing
/// sounds, no faults, no rejected calls, bounded voices, bit-identical to
/// the reference engine (packaged runners), and (Linux) no growth of the
/// resident set after warm-up.
pub fn soak(args: &Args) -> Res<()> {
    let minutes: f64 = args.num("--minutes", 30.0)?;
    let package = args.get("--package").map(PathBuf::from);
    let shared =
        Shared { abort: AtomicBool::new(false), log: Mutex::new(String::new()), rounds: (0..4).map(|_| AtomicU32::new(0)).collect() };
    let result = run_soak(minutes, package.as_deref(), &shared);
    if let Err(e) = &result {
        // A failed run replaces an earlier log too: a stale pass must not stay behind.
        shared.say(format!("SOAK FAILED: {e}"));
    }
    if let Some(path) = args.get("--log") {
        if let Some(dir) = Path::new(path).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir)?;
            }
        }
        std::fs::write(path, shared.log.lock().unwrap_or_else(|p| p.into_inner()).as_bytes())?;
    }
    result
}

fn run_soak(minutes: f64, package: Option<&Path>, shared: &Shared) -> Res<()> {
    if !(minutes.is_finite() && minutes > 0.0) {
        return Err("--minutes must be a positive number: nothing would be run".into());
    }
    if let Some(dir) = package {
        // Only a complete, intact package is soaked.
        crate::package::verify(dir, &crate::package::platform(None)?)?;
    }
    let kinds: Vec<Kind> =
        if package.is_some() { vec![Kind::Core, Kind::Core, Kind::Clap, Kind::Vst3] } else { vec![Kind::Core, Kind::Core] };
    let round_length = Duration::from_secs_f64((minutes * 60.0 / 12.0).clamp(2.0, 20.0));
    shared.say(format!(
        "soak: {minutes} minutes, Morphogenesis {} (revision {}), {} on {}, load average {}",
        mor_core::VERSION,
        crate::git_revision(),
        cpu_model(),
        os_description(),
        load_average()
    ));
    shared.say(format!(
        "  runners (one thread each, a new instance every {:.0} s round, rates {RATES:?}, block sizes {SIZES:?}): {}",
        round_length.as_secs_f64(),
        match package {
            Some(dir) =>
                format!("two core engines, and the CLAP and VST3 binaries of {} in lock step with a reference engine", dir.display()),
            None => "two core engines (no --package: the packaged binaries are NOT RUN)".to_owned(),
        }
    ));
    let start_rss = rss_kib();
    let deadline = Instant::now() + Duration::from_secs_f64(minutes * 60.0);
    let mut warm_rss = None;
    let results: Vec<Res<Summary>> = std::thread::scope(|scope| {
        let handles: Vec<_> = kinds
            .iter()
            .enumerate()
            .map(|(index, kind)| {
                scope.spawn(move || {
                    let result = runner(*kind, index, package, deadline, round_length, shared).map_err(|e| e.to_string());
                    if result.is_err() {
                        shared.abort.store(true, Ordering::Relaxed);
                    }
                    result
                })
            })
            .collect();
        let mut next_report = Instant::now() + Duration::from_secs(300);
        while handles.iter().any(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(100));
            let rounds: Vec<u32> = shared.rounds.iter().take(kinds.len()).map(|r| r.load(Ordering::Relaxed)).collect();
            if warm_rss.is_none() && rounds.iter().all(|r| *r >= WARM_ROUNDS) {
                warm_rss = rss_kib();
            }
            if Instant::now() >= next_report {
                next_report += Duration::from_secs(300);
                shared.say(format!(
                    "  rounds per runner {rounds:?}, resident set {}",
                    rss_kib().map_or_else(|| "not available".to_owned(), |kib| format!("{kib} KiB"))
                ));
            }
        }
        handles.into_iter().map(|h| h.join().expect("a soak thread panicked").map_err(|e| e.into())).collect()
    });
    let end_rss = rss_kib();
    let mut summaries = Vec::new();
    let mut failure: Option<String> = None;
    for r in results {
        match r {
            Ok(s) => summaries.push(s),
            Err(e) => failure = Some(failure.map_or(e.to_string(), |f| format!("{f}; {e}"))),
        }
    }
    for s in &summaries {
        shared.say(format!(
            "{}: {} instances, {} blocks, {} frames ({:.2} hours of audio at 48 kHz), {} field ticks, up to {} substeps in a tick, up to {} voices (Scan {}, Spectrum {}, Colony {}; all three engines sounding after {} blocks)",
            s.label,
            s.rounds,
            s.blocks,
            s.frames,
            s.frames as f64 / 48_000.0 / 3600.0,
            s.ticks,
            s.max_steps,
            s.max_voices,
            s.max_by_engine[0],
            s.max_by_engine[1],
            s.max_by_engine[2],
            s.three_engines,
        ));
        shared.say(format!(
            "  {} reseeds, {} state loads, {} resets, {} silence gaps; {} blocks checked for exact silence; largest output peak {:.4} (ceiling {CEILING}), largest pre-ceiling peak {:.3}, {} frames above the ceiling's knee, {} steals, {} residual fades cut short{}{}",
            s.reseeds,
            s.loads,
            s.resets,
            s.gaps,
            s.silent_checked,
            s.peak,
            s.pre_peak,
            s.protection,
            s.steals,
            s.evictions,
            if s.compared > 0 { format!("; {} frames bit-identical to the reference engine", s.compared) } else { String::new() },
            if s.drills > 0 { format!("; {} injected solver faults refused, latched and recovered from", s.drills) } else { String::new() },
        ));
    }
    if let Some(f) = failure {
        return Err(f.into());
    }
    for s in &summaries {
        if s.blocks == 0 {
            return Err(format!("{}: no block was processed: nothing was checked", s.label).into());
        }
        if s.max_steps != MAX_STEPS || s.max_voices != 8 || s.three_engines == 0 || s.silent_checked == 0 {
            return Err(format!(
                "{}: the run did not reach what it claims to cover (substeps {}, voices {}, blocks with three engines {}, silence checks {})",
                s.label, s.max_steps, s.max_voices, s.three_engines, s.silent_checked
            )
            .into());
        }
    }
    let kib = |v: Option<u64>| v.map_or_else(|| "not available".to_owned(), |k| format!("{k} KiB"));
    shared.say(format!("resident set: {} at the start, {} after warm-up, {} at the end", kib(start_rss), kib(warm_rss), kib(end_rss)));
    match (warm_rss, end_rss) {
        (Some(a), Some(b)) => {
            let growth = b as i64 - a as i64;
            shared.say(format!(
                "resident set growth after warm-up ({WARM_ROUNDS} rounds of every runner): {growth} KiB (limit {GROWTH_LIMIT_KIB} KiB)"
            ));
            if growth > GROWTH_LIMIT_KIB {
                return Err(format!("the resident set grew by {growth} KiB after warm-up").into());
            }
        }
        (None, Some(_)) => shared.say(format!(
            "resident set growth: NOT CHECKED, the run ended before every runner had completed {WARM_ROUNDS} rounds of warm-up"
        )),
        _ => shared.say("resident set growth: NOT CHECKED, the resident set size is not available on this system".to_owned()),
    }
    shared.say(
        "no invariant violation: every sample finite and at or below the ceiling, exact silence whenever nothing sounded, solver, readout, voice and output faults 0, rejected calls 0, malformed events 0, ledger overflows 0"
            .to_owned(),
    );
    shared.say(format!("load average at the end: {}", load_average()));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_core_soak_covers_what_it_claims_and_the_fault_drill_passes() {
        let shared =
            Shared { abort: AtomicBool::new(false), log: Mutex::new(String::new()), rounds: (0..4).map(|_| AtomicU32::new(0)).collect() };
        // Two rounds of four seconds: the worst round of the three engines, then a random round, which may play a
        // world (ADR 0009) and then gets through far fewer blocks. The counts below are reached in the first.
        let deadline = Instant::now() + Duration::from_secs(8);
        let s = runner(Kind::Core, 0, None, deadline, Duration::from_secs(4), &shared).unwrap();
        assert!(s.rounds >= 2 && s.blocks > 100 && s.silent_checked > 0, "{s:?}");
        assert_eq!((s.max_steps, s.max_voices), (MAX_STEPS, 8), "{s:?}");
        assert!(s.three_engines > 0 && s.drills >= 1 && s.reseeds + s.loads + s.resets + s.gaps >= 4, "{s:?}");
        assert!(run_soak(0.0, None, &shared).is_err() && run_soak(f64::NAN, None, &shared).is_err());
    }

    #[test]
    fn counters_that_start_over_are_still_summed() {
        let (mut total, mut previous) = (0u64, 0u32);
        for now in [3, 5, 5, 2, 4] {
            bump(&mut total, &mut previous, now);
        }
        assert_eq!(total, 5 + 4);
    }
}
