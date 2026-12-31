//! The regime survey (TDD §13, slice MOR-01): the production solver, off
//! the audio path, over a finite grid of Feed × Kill, a few diffusion
//! settings and several seeds, measured at fixed model times, with what the
//! three production readouts make of each field.
//!
//! It exists to choose presets from. Its numbers describe finite runs of
//! one discrete solver; the regime labels are thresholds on those numbers,
//! not a classification of the Gray–Scott system.

use crate::png::{Canvas, Q_RANGE, V_RANGE};
use crate::{parallel, Args, Res};
use mor_core::analysis::fft;
use mor_core::engine::{Engine, PrepareSpec};
use mor_core::field::{Chemistry, Field, CELLS, DT, N};
use mor_core::midi::{EventBuffer, EventKind, NoteAddr, Origin};
use mor_core::params::{ParamId as P, ParamValues};
use mor_core::readout::colony::{tile_activities, TILES};
use mor_core::readout::spectrum::SHELLS;
use mor_core::readout::wavetable::{MAX_HARMONIC, MIPS, TABLE};
use mor_core::readout::{q_of, ReadoutInput, Readouts};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Model-time window the drift is measured over.
const DRIFT_WINDOW: f64 = 60.0;
/// Model-time window the tile activity rate is measured over: one tick at Evolution Rate 480.
const TILE_WINDOW: f64 = 8.0;
/// Below this standard deviation of `v` a field counts as flat.
const FLAT_STD: f64 = 1.0e-3;
/// Below this mean of `v` a flat field counts as extinct.
const EXTINCT_MEAN: f64 = 1.0e-3;
/// A pattern whose drift is below this fraction of its standard deviation counts as settled.
const SETTLED_RATIO: f64 = 0.02;

/// The four regimes the TDD names (§9), at Diffusion U 0.16 and V:U 0.5.
const NAMED: [(f64, f64, &str); 4] = [
    (0.035, 0.060, "default candidate"),
    (0.030, 0.057, "exploration"),
    (0.022, 0.051, "exploration"),
    (0.014, 0.054, "extinction diagnostic"),
];
const DEFAULT_DU: f64 = 0.16;
const DEFAULT_RATIO: f64 = 0.5;

/// Evolution Rate of the runs through the engine: 8 substeps (4 model-time
/// units) per tick, so every model time measured falls on a tick.
const NOTES_RATE: f64 = 240.0;
const NOTES_FS: f64 = 48_000.0;
/// Keys of the fixed note timeline, one every half second, each held 0.4 s at velocity 0.8.
const NOTES_KEYS: [u8; 8] = [36, 57, 69, 84, 45, 60, 64, 72];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Regime {
    Extinct,
    Uniform,
    Settled,
    Evolving,
    Fault,
}

impl Regime {
    fn name(self) -> &'static str {
        match self {
            Regime::Extinct => "extinct",
            Regime::Uniform => "uniform",
            Regime::Settled => "settled pattern",
            Regime::Evolving => "still evolving",
            Regime::Fault => "SOLVER FAULT",
        }
    }
    fn letter(self) -> char {
        match self {
            Regime::Extinct => 'x',
            Regime::Uniform => 'u',
            Regime::Settled => 'S',
            Regime::Evolving => 'E',
            Regime::Fault => '!',
        }
    }
}

/// The label of a field from its numbers (see the constants above).
fn regime(mean_v: f64, std_v: f64, drift: f64) -> Regime {
    if std_v < FLAT_STD {
        if mean_v < EXTINCT_MEAN {
            Regime::Extinct
        } else {
            Regime::Uniform
        }
    } else if drift < SETTLED_RATIO * std_v {
        Regime::Settled
    } else {
        Regime::Evolving
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Case {
    set: &'static str,
    feed: f64,
    kill: f64,
    du: f64,
    ratio: f64,
    seed: u16,
    /// Run through the production engine with the note timeline.
    notes: bool,
}

/// One case at one model time.
#[derive(Clone, Debug)]
struct Row {
    t: f64,
    mean_u: f64,
    mean_v: f64,
    std_v: f64,
    mass: f64,
    tile_mean: f64,
    tile_spread: f64,
    tile_max: f64,
    /// RMS over the cells of `v(t) − v(t − 60)`.
    drift: f64,
    /// Mean and largest `|a_i(t) − a_i(t − 8)|/8` over the tiles: activity change per model-time unit.
    tile_rate: f64,
    tile_rate_max: f64,
    regime: Regime,
    q_std: f64,
    scan_rms: f64,
    scan_scale: f64,
    scan_centroid: f64,
    scan_h1: f64,
    spectrum_sum: f64,
    spectrum_raw: f64,
    spectrum_centroid: f64,
    spectrum_rms: f64,
    colony_mean: f64,
    injections: u32,
    faults: u32,
    v: Option<Vec<f64>>,
    q: Option<Vec<f64>>,
}

struct Outcome {
    case: Case,
    rows: Vec<Row>,
}

fn mean_std(x: &[f64]) -> (f64, f64) {
    let n = x.len().max(1) as f64;
    let mean = x.iter().sum::<f64>() / n;
    (mean, (x.iter().map(|v| (v - mean) * (v - mean)).sum::<f64>() / n).sqrt())
}

fn rms(x: &[f64]) -> f64 {
    (x.iter().map(|v| v * v).sum::<f64>() / x.len().max(1) as f64).sqrt()
}

/// What the production readouts hold for a field: Scan table level and
/// harmonic content, Spectrum amplitudes, Colony activity.
struct ReadoutNumbers {
    q_std: f64,
    scan_rms: f64,
    scan_scale: f64,
    scan_centroid: f64,
    scan_h1: f64,
    spectrum_sum: f64,
    spectrum_raw: f64,
    spectrum_centroid: f64,
    spectrum_rms: f64,
    colony_mean: f64,
}

/// An amplitude sum below this is the rounding of a flat field: its centroid means nothing and is reported as 0.
const NOTHING: f64 = 1.0e-6;

fn readout_numbers(readouts: &Readouts) -> ReadoutNumbers {
    let (m, bank) = (readouts.measured(), readouts.target());
    // The full-bandwidth Scan table of the left channel: what a low note plays at Anchor 0.
    let table = &bank.scan[0].mip(MIPS - 1)[..TABLE];
    let (mut re, mut im) = (table.to_vec(), vec![0.0; TABLE]);
    fft(&mut re, &mut im);
    let magnitude: Vec<f64> = (0..=MAX_HARMONIC).map(|n| re[n].hypot(im[n]) / TABLE as f64).collect();
    let total: f64 = magnitude[1..].iter().sum();
    let weighted: f64 = magnitude.iter().enumerate().skip(1).map(|(n, a)| n as f64 * a).sum();
    let amplitudes = &m.amplitudes[0];
    let sum: f64 = amplitudes[1..=SHELLS].iter().sum();
    let weighted_shells: f64 = amplitudes.iter().enumerate().skip(1).map(|(n, a)| n as f64 * a).sum();
    ReadoutNumbers {
        q_std: m.q_var.sqrt(),
        scan_rms: rms(table),
        scan_scale: m.scan_scale[0],
        scan_centroid: if total > NOTHING { weighted / total } else { 0.0 },
        scan_h1: if total > NOTHING { magnitude[1] / total } else { 0.0 },
        spectrum_sum: sum,
        spectrum_raw: if m.spectrum_scale[0] > 0.0 { sum / m.spectrum_scale[0] } else { 0.0 },
        spectrum_centroid: if sum > NOTHING { weighted_shells / sum } else { 0.0 },
        spectrum_rms: rms(&bank.spectrum[0].mip(MIPS - 1)[..TABLE]),
        colony_mean: bank.tiles.iter().sum::<f64>() / TILES as f64,
    }
}

/// The field's own numbers at a measuring time.
fn measure(
    t: f64,
    u: &[f64],
    v: &[f64],
    v_before: &[f64],
    tiles_before: &[f64; TILES],
    numbers: ReadoutNumbers,
    injections: u32,
    faults: u32,
    pictures: Option<f64>,
) -> Row {
    let (mean_u, _) = mean_std(u);
    let (mean_v, std_v) = mean_std(v);
    let tiles = tile_activities(v);
    let (tile_mean, tile_spread) = mean_std(&tiles);
    let drift = (v.iter().zip(v_before).map(|(a, b)| (a - b) * (a - b)).sum::<f64>() / CELLS as f64).sqrt();
    let rates: Vec<f64> = tiles.iter().zip(tiles_before).map(|(a, b)| (a - b).abs() / TILE_WINDOW).collect();
    Row {
        t,
        mean_u,
        mean_v,
        std_v,
        mass: (mean_u + mean_v),
        tile_mean,
        tile_spread,
        tile_max: tiles.iter().cloned().fold(0.0, f64::max),
        drift,
        tile_rate: rates.iter().sum::<f64>() / TILES as f64,
        tile_rate_max: rates.iter().cloned().fold(0.0, f64::max),
        regime: if faults > 0 { Regime::Fault } else { regime(mean_v, std_v, drift) },
        q_std: numbers.q_std,
        scan_rms: numbers.scan_rms,
        scan_scale: numbers.scan_scale,
        scan_centroid: numbers.scan_centroid,
        scan_h1: numbers.scan_h1,
        spectrum_sum: numbers.spectrum_sum,
        spectrum_raw: numbers.spectrum_raw,
        spectrum_centroid: numbers.spectrum_centroid,
        spectrum_rms: numbers.spectrum_rms,
        colony_mean: numbers.colony_mean,
        injections,
        faults,
        v: pictures.map(|_| v.to_vec()),
        q: pictures.map(|blend| (0..CELLS).map(|i| q_of(u[i], v[i], blend)).collect()),
    }
}

fn steps_of(t: f64) -> u64 {
    (t / DT).round() as u64
}

/// The solver alone: `Field::step` with fixed chemistry, measured at `times`.
fn run_solver(case: &Case, times: &[f64], pictures: bool) -> Outcome {
    let mut field = Field::new(case.seed);
    let chemistry = Chemistry::new(case.feed, case.kill, case.du, case.ratio);
    let mut readouts = Readouts::new(NOTES_FS);
    let input = ReadoutInput { seed: case.seed, ..ReadoutInput::default() };
    let mut rows = Vec::new();
    let mut v_before = field.v().to_vec();
    let mut tiles_before = tile_activities(field.v());
    let last = steps_of(*times.last().expect("at least one time"));
    for step in 0..=last {
        for t in times {
            let at = steps_of(*t);
            if step + steps_of(DRIFT_WINDOW) == at {
                v_before.copy_from_slice(field.v());
            }
            if step + steps_of(TILE_WINDOW) == at {
                tiles_before = tile_activities(field.v());
            }
            if step == at {
                readouts.prepare(&field, &input);
                let numbers = readout_numbers(&readouts);
                rows.push(measure(
                    *t,
                    field.u(),
                    field.v(),
                    &v_before,
                    &tiles_before,
                    numbers,
                    0,
                    field.faults(),
                    pictures.then_some(input.blend),
                ));
            }
        }
        if step < last {
            // A refused candidate latches the fault; the rows then carry it.
            let _ = field.step(&chemistry);
        }
    }
    Outcome { case: *case, rows }
}

/// The same chemistry through the production engine, with the note
/// timeline (or without, for the cross-check): one call per field tick.
fn run_engine(case: &Case, times: &[f64], pictures: bool, with_notes: bool) -> Res<Outcome> {
    let values = ParamValues::default()
        .with(P::Feed, case.feed)
        .with(P::Kill, case.kill)
        .with(P::DiffusionU, case.du)
        .with(P::DiffusionRatio, case.ratio)
        .with(P::Seed, case.seed as f64)
        .with(P::Evolution, NOTES_RATE);
    // At 48 kHz a tick falls on the last sample of every 800-frame call.
    let block = (NOTES_FS / 60.0) as usize;
    let mut engine = Engine::new(PrepareSpec { sample_rate: NOTES_FS, max_block: block }, &values)?;
    let per_tick = NOTES_RATE / 60.0;
    let ticks_of = |t: f64| (t / per_tick).round() as u64;
    let (note_every, note_length) = (30u64, 24u64);
    let mut events = EventBuffer::new();
    let (mut l, mut r) = (vec![0.0f32; block], vec![0.0f32; block]);
    let mut rows = Vec::new();
    let mut v_before = engine.field().v().to_vec();
    let mut tiles_before = tile_activities(engine.field().v());
    let last = ticks_of(*times.last().expect("at least one time"));
    for tick in 0..=last {
        for t in times {
            let at = ticks_of(*t);
            if tick + ticks_of(DRIFT_WINDOW) == at {
                v_before.copy_from_slice(engine.field().v());
            }
            if tick + ticks_of(TILE_WINDOW) == at {
                tiles_before = tile_activities(engine.field().v());
            }
            if tick == at {
                let meter = engine.take_meter();
                let field = engine.field();
                if (field.model_time() - t).abs() > 1e-9 {
                    return Err(format!("the engine's field is at model time {}, expected {t}", field.model_time()).into());
                }
                rows.push(measure(
                    *t,
                    field.u(),
                    field.v(),
                    &v_before,
                    &tiles_before,
                    readout_numbers(engine.readouts()),
                    meter.injections,
                    meter.solver_faults + meter.readout_faults + meter.voice_faults + meter.output_faults,
                    pictures.then_some(values.get(P::FieldBlend)),
                ));
            }
        }
        if tick < last {
            events.clear();
            if with_notes {
                let key = NOTES_KEYS[(tick / note_every) as usize % NOTES_KEYS.len()];
                if tick % note_every == 0 {
                    events.push(0, EventKind::NoteOn { origin: Origin::Midi, channel: 0, key, note_id: -1, velocity: 0.8 });
                } else if tick % note_every == note_length {
                    events.push(0, EventKind::NoteOff { origin: Origin::Midi, addr: NoteAddr::key(0, key) });
                }
            }
            if engine.process(&events, &mut l, &mut r).rejected {
                return Err("the engine rejected a survey call".into());
            }
            engine.drain_note_ends(|_| true);
        }
    }
    Ok(Outcome { case: *case, rows })
}

fn unique_sorted(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(f64::total_cmp);
    v.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    v
}

struct Plan {
    quick: bool,
    feeds: Vec<f64>,
    kills: Vec<f64>,
    seeds: Vec<u16>,
    times: Vec<f64>,
    diffusion_du: Vec<f64>,
    diffusion_ratio: Vec<f64>,
    diffusion_feeds: Vec<f64>,
    diffusion_kills: Vec<f64>,
    diffusion_seeds: Vec<u16>,
}

fn plan(quick: bool) -> Plan {
    let milli = |list: &[u32]| list.iter().map(|m| *m as f64 / 1000.0).collect::<Vec<f64>>();
    if quick {
        Plan {
            quick,
            feeds: milli(&[14, 22, 30, 35, 46, 60]),
            kills: milli(&[51, 54, 57, 60, 62, 66]),
            seeds: vec![2026],
            times: vec![60.0, 300.0, 900.0],
            diffusion_du: vec![0.08, 0.24],
            diffusion_ratio: vec![0.25, 0.75],
            diffusion_feeds: milli(&[22, 35]),
            diffusion_kills: milli(&[54, 60]),
            diffusion_seeds: vec![2026],
        }
    } else {
        // The whole admitted domain in steps of 0.005 (Feed) and 0.0025
        // (Kill), a finer mesh of 0.002 / 0.0015 over F 0.014 … 0.060 and
        // k 0.045 … 0.066, and the values the TDD names. In units of 1e-4.
        let units = |list: Vec<u32>| list.into_iter().map(|u| u as f64 / 10_000.0).collect::<Vec<f64>>();
        let mut feeds = units((100..=800).step_by(50).collect());
        feeds.extend(units((140..=600).step_by(20).collect()));
        feeds.push(0.035);
        let mut kills = units((450..=750).step_by(25).collect());
        kills.extend(units((450..=660).step_by(15).collect()));
        kills.push(0.062);
        Plan {
            quick,
            feeds: unique_sorted(feeds),
            kills: unique_sorted(kills),
            seeds: vec![2026, 1, 40_000],
            times: vec![60.0, 300.0, 900.0, 1800.0, 5400.0],
            diffusion_du: vec![0.08, 0.16, 0.24],
            diffusion_ratio: vec![0.25, 0.5, 0.75],
            diffusion_feeds: milli(&[14, 22, 30, 38, 46, 54]),
            diffusion_kills: milli(&[48, 54, 60, 66]),
            diffusion_seeds: vec![2026, 1],
        }
    }
}

/// A Feed or Kill value as text: three decimals, four where it needs them.
fn short(x: f64) -> String {
    let four = format!("{x:.4}");
    four.strip_suffix('0').map(str::to_owned).unwrap_or(four)
}

fn same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

fn find<'a>(outcomes: &'a [Outcome], set: &str, feed: f64, kill: f64, du: f64, ratio: f64, seed: u16, notes: bool) -> Option<&'a Outcome> {
    outcomes.iter().find(|o| {
        let c = &o.case;
        (set.is_empty() || c.set == set)
            && same(c.feed, feed)
            && same(c.kill, kill)
            && same(c.du, du)
            && same(c.ratio, ratio)
            && c.seed == seed
            && c.notes == notes
    })
}

fn row_at(outcome: &Outcome, t: f64) -> &Row {
    outcome.rows.iter().find(|r| same(r.t, t)).expect("every case is measured at every time")
}

/// A sheet of field pictures: one column per Feed, one row per Kill.
fn atlas(
    path: &Path,
    feeds: &[f64],
    kills: &[f64],
    title: &str,
    range: (f64, f64),
    cells: impl Fn(f64, f64) -> Option<Vec<f64>>,
) -> Res<()> {
    let (left, top, pitch) = (30usize, 26usize, N + 2);
    let mut canvas = Canvas::new(left + feeds.len() * pitch + 2, top + kills.len() * pitch + 2);
    canvas.text(2, 2, title, 1);
    for (i, f) in feeds.iter().enumerate() {
        canvas.text(left + i * pitch + 2, 14, &format!("F{}", short(*f).trim_start_matches('0')), 1);
    }
    for (j, k) in kills.iter().enumerate() {
        canvas.text(2, top + j * pitch + N / 2, &format!("k{}", short(*k).trim_start_matches('0')), 1);
        for (i, f) in feeds.iter().enumerate() {
            if let Some(field) = cells(*f, *k) {
                canvas.field(left + i * pitch, top + j * pitch, &field, range, 1);
            }
        }
    }
    canvas.write(path)
}

fn csv_line(out: &mut String, c: &Case, r: &Row) {
    let _ = writeln!(
        out,
        "{},{},{},{},{},{},{},{},{},{:.6},{:.6e},{:.6e},{:.9},{:.6e},{:.6e},{:.6e},{:.6e},{:.6e},{:.6e},{},{:.6e},{:.6e},{:.6},{:.4},{:.4},{:.6e},{:.6e},{:.4},{:.6e},{:.6e},{},{}",
        c.set,
        c.feed,
        c.kill,
        c.du,
        c.ratio,
        c.du * c.ratio,
        c.seed,
        u8::from(c.notes),
        r.t,
        r.mean_u,
        r.mean_v,
        r.std_v,
        r.mass,
        r.tile_mean,
        r.tile_spread,
        r.tile_max,
        r.drift,
        r.tile_rate,
        r.tile_rate_max,
        r.regime.name(),
        r.q_std,
        r.scan_rms,
        r.scan_scale,
        r.scan_centroid,
        r.scan_h1,
        r.spectrum_sum,
        r.spectrum_raw,
        r.spectrum_centroid,
        r.spectrum_rms,
        r.colony_mean,
        r.injections,
        r.faults,
    );
}

const CSV_HEADER: &str = "set,feed,kill,diffusion_u,diffusion_ratio,diffusion_v,seed,notes,model_time,mean_u,mean_v,std_v,mass_per_cell,tile_mean,tile_spread,tile_max,drift60_rms,tile_rate_mean,tile_rate_max,regime,q_std,scan_rms,scan_scale,scan_centroid,scan_h1_share,spectrum_sum,spectrum_raw_sum,spectrum_centroid,spectrum_rms,colony_mean,injections,faults\n";

/// Seed-averaged numbers of one Feed/Kill point at the default diffusion.
struct Point {
    feed: f64,
    kill: f64,
    /// Per measuring time: mean over the seeds, and the regime letters of the seeds.
    scan_rms: Vec<f64>,
    scan_rms_worst: Vec<f64>,
    scan_centroid: Vec<f64>,
    scan_h1: Vec<f64>,
    spectrum_raw: Vec<f64>,
    spectrum_raw_worst: Vec<f64>,
    spectrum_centroid: Vec<f64>,
    std_v: Vec<f64>,
    drift: Vec<f64>,
    tile_mean: Vec<f64>,
    tile_spread: Vec<f64>,
    tile_rate: Vec<f64>,
    tile_rate_worst: Vec<f64>,
    tile_rate_max: Vec<f64>,
    letters: Vec<String>,
}

fn points(outcomes: &[Outcome], plan: &Plan) -> Vec<Point> {
    let mut list = Vec::new();
    for feed in &plan.feeds {
        for kill in &plan.kills {
            let seeds: Vec<&Outcome> =
                plan.seeds.iter().filter_map(|s| find(outcomes, "grid", *feed, *kill, DEFAULT_DU, DEFAULT_RATIO, *s, false)).collect();
            if seeds.is_empty() {
                continue;
            }
            let over = |get: &dyn Fn(&Row) -> f64, fold: &dyn Fn(&[f64]) -> f64| -> Vec<f64> {
                plan.times.iter().map(|t| fold(&seeds.iter().map(|o| get(row_at(o, *t))).collect::<Vec<f64>>())).collect()
            };
            let mean = |x: &[f64]| x.iter().sum::<f64>() / x.len() as f64;
            let least = |x: &[f64]| x.iter().cloned().fold(f64::MAX, f64::min);
            let most = |x: &[f64]| x.iter().cloned().fold(0.0, f64::max);
            list.push(Point {
                feed: *feed,
                kill: *kill,
                scan_rms: over(&|r| r.scan_rms, &mean),
                scan_rms_worst: over(&|r| r.scan_rms, &least),
                scan_centroid: over(&|r| r.scan_centroid, &mean),
                scan_h1: over(&|r| r.scan_h1, &mean),
                spectrum_raw: over(&|r| r.spectrum_raw, &mean),
                spectrum_raw_worst: over(&|r| r.spectrum_raw, &least),
                spectrum_centroid: over(&|r| r.spectrum_centroid, &mean),
                std_v: over(&|r| r.std_v, &mean),
                drift: over(&|r| r.drift, &mean),
                tile_mean: over(&|r| r.tile_mean, &mean),
                tile_spread: over(&|r| r.tile_spread, &mean),
                tile_rate: over(&|r| r.tile_rate, &mean),
                tile_rate_worst: over(&|r| r.tile_rate, &least),
                tile_rate_max: over(&|r| r.tile_rate_max, &most),
                letters: plan.times.iter().map(|t| seeds.iter().map(|o| row_at(o, *t).regime.letter()).collect()).collect(),
            });
        }
    }
    list
}

fn series(values: &[f64], decimals: usize) -> String {
    values.iter().map(|v| format!("{v:.decimals$}")).collect::<Vec<_>>().join(" / ")
}

fn series_e(values: &[f64]) -> String {
    values.iter().map(|v| format!("{v:.1e}")).collect::<Vec<_>>().join(" / ")
}

pub fn run(args: &Args) -> Res<()> {
    let out = PathBuf::from(args.get("--out").unwrap_or("artifacts/survey"));
    let plan = plan(args.flag("--quick"));
    std::fs::create_dir_all(&out)?;
    let started = std::time::Instant::now();

    // The cases. The named regimes are grid points; they are listed first
    // so their pictures are kept for every seed.
    let named = |feed: f64, kill: f64| NAMED.iter().any(|n| same(n.0, feed) && same(n.1, kill));
    let mut cases = Vec::new();
    for seed in &plan.seeds {
        for feed in &plan.feeds {
            for kill in &plan.kills {
                cases.push(Case { set: "grid", feed: *feed, kill: *kill, du: DEFAULT_DU, ratio: DEFAULT_RATIO, seed: *seed, notes: false });
            }
        }
    }
    for (feed, kill, _) in NAMED {
        if !cases.iter().any(|c| same(c.feed, feed) && same(c.kill, kill)) {
            return Err(format!("the grid misses the named regime F {feed} k {kill}").into());
        }
    }
    for seed in &plan.diffusion_seeds {
        for du in &plan.diffusion_du {
            for ratio in &plan.diffusion_ratio {
                if same(*du, DEFAULT_DU) && same(*ratio, DEFAULT_RATIO) {
                    continue;
                }
                for feed in &plan.diffusion_feeds {
                    for kill in &plan.diffusion_kills {
                        cases.push(Case { set: "diffusion", feed: *feed, kill: *kill, du: *du, ratio: *ratio, seed: *seed, notes: false });
                    }
                }
            }
        }
    }
    let solver_cases = cases.len();
    for seed in &plan.seeds {
        for (feed, kill, _) in NAMED {
            cases.push(Case { set: "notes", feed, kill, du: DEFAULT_DU, ratio: DEFAULT_RATIO, seed: *seed, notes: true });
        }
    }
    let first_seed = plan.seeds[0];
    let results = parallel(&cases, |case| {
        // Pictures: the whole grid for the first seed, the named regimes for every seed.
        let pictures = case.seed == first_seed || named(case.feed, case.kill);
        if case.notes {
            run_engine(case, &plan.times, pictures, true).map_err(|e| e.to_string())
        } else {
            Ok(run_solver(case, &plan.times, pictures))
        }
    });
    let mut outcomes = Vec::with_capacity(results.len());
    for r in results {
        outcomes.push(r?);
    }
    // Cross-check: the engine without notes is the solver alone.
    let check_case =
        Case { set: "check", feed: NAMED[0].0, kill: NAMED[0].1, du: DEFAULT_DU, ratio: DEFAULT_RATIO, seed: first_seed, notes: false };
    let through_engine = run_engine(&check_case, &plan.times, false, false)?;
    let alone =
        find(&outcomes, "grid", check_case.feed, check_case.kill, DEFAULT_DU, DEFAULT_RATIO, first_seed, false).ok_or("no default case")?;
    let cross: f64 = through_engine.rows.iter().zip(alone.rows.iter()).map(|(a, b)| (a.std_v - b.std_v).abs()).fold(0.0, f64::max);
    if cross > 1e-12 {
        return Err(format!("the engine without notes and the solver alone disagree: std(v) differs by {cross:e}").into());
    }
    let faults: u32 = outcomes.iter().flat_map(|o| o.rows.iter()).map(|r| r.faults).sum();
    let elapsed = started.elapsed().as_secs_f64();

    // survey.csv: everything.
    let mut csv = String::from(CSV_HEADER);
    for o in &outcomes {
        for r in &o.rows {
            csv_line(&mut csv, &o.case, r);
        }
    }
    std::fs::write(out.join("survey.csv"), &csv)?;

    // Pictures.
    let mut pictures: Vec<String> = Vec::new();
    for t in &plan.times {
        for (what, range) in [("v", V_RANGE), ("q", Q_RANGE)] {
            let name = format!("atlas-{what}-T{t:.0}-seed{first_seed}.png");
            atlas(&out.join(&name), &plan.feeds, &plan.kills, &format!("{what} T={t:.0} s={first_seed}"), range, |f, k| {
                let o = find(&outcomes, "grid", f, k, DEFAULT_DU, DEFAULT_RATIO, first_seed, false)?;
                let r = row_at(o, *t);
                if what == "v" {
                    r.v.clone()
                } else {
                    r.q.clone()
                }
            })?;
            pictures.push(name);
        }
    }
    let t_late = *plan.times.last().expect("times");
    for du in &plan.diffusion_du {
        for ratio in &plan.diffusion_ratio {
            if same(*du, DEFAULT_DU) && same(*ratio, DEFAULT_RATIO) {
                continue;
            }
            let name = format!("diffusion/du{du:.2}-ratio{ratio:.2}-v-T{t_late:.0}-seed{first_seed}.png");
            atlas(&out.join(&name), &plan.diffusion_feeds, &plan.diffusion_kills, &format!("v T={t_late:.0}"), V_RANGE, |f, k| {
                row_at(find(&outcomes, "diffusion", f, k, *du, *ratio, first_seed, false)?, t_late).v.clone()
            })?;
            pictures.push(name);
        }
    }
    for (feed, kill, _) in NAMED {
        for notes in [false, true] {
            for seed in &plan.seeds {
                let set = if notes { "notes" } else { "grid" };
                let Some(o) = find(&outcomes, set, feed, kill, DEFAULT_DU, DEFAULT_RATIO, *seed, notes) else { continue };
                // One strip per case: v on top, q below, one column per model time.
                let (scale, gap) = (3usize, 4usize);
                let side = N * scale;
                let mut canvas = Canvas::new(gap + plan.times.len() * (side + gap), 12 + 2 * (side + gap));
                for (i, t) in plan.times.iter().enumerate() {
                    let r = row_at(o, *t);
                    let x = gap + i * (side + gap);
                    canvas.text(x, 3, &format!("T={t:.0}"), 1);
                    if let (Some(v), Some(q)) = (&r.v, &r.q) {
                        canvas.field(x, 12, v, V_RANGE, scale);
                        canvas.field(x, 12 + side + gap, q, Q_RANGE, scale);
                    }
                }
                let name = format!("named/F{feed:.3}-k{kill:.3}-seed{seed}{}.png", if notes { "-notes" } else { "" });
                canvas.write(&out.join(&name))?;
                pictures.push(name);
            }
        }
    }
    let mut legend = Canvas::new(RAMP_LEGEND_WIDTH, 30);
    legend.ramp_bar(4, 4, RAMP_LEGEND_WIDTH - 8, 12);
    legend.text(4, 20, "0", 1);
    legend.text(RAMP_LEGEND_WIDTH - 24, 20, "0.5", 1);
    legend.write(&out.join("ramp.png"))?;

    // survey.md.
    let pts = points(&outcomes, &plan);
    let times_text = plan.times.iter().map(|t| format!("{t:.0}")).collect::<Vec<_>>().join(" / ");
    let last = plan.times.len() - 1;
    // "Late" columns of the tables: from model time 300 on, where the initial transient is over.
    let late: Vec<usize> = (0..plan.times.len()).filter(|i| plan.times[*i] >= 300.0).collect();
    let least_late = |x: &[f64]| late.iter().map(|i| x[*i]).fold(f64::MAX, f64::min);
    let mut m = String::new();
    let _ = writeln!(m, "# Regime survey{}\n", if plan.quick { " (QUICK RUN: a reduced grid, one seed, short model times)" } else { "" });
    let _ = writeln!(
        m,
        "Generated by `cargo xtask survey --out {}{}` with Morphogenesis {} (revision `{}`, target `{}`, Rust {}), in {:.0} s on {} threads.\n",
        out.display(),
        if plan.quick { " --quick" } else { "" },
        mor_core::VERSION,
        crate::git_revision(),
        env!("XTASK_TARGET"),
        env!("XTASK_RUSTC"),
        elapsed,
        std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1),
    );
    let _ = writeln!(
        m,
        "**What ran.** The production solver (`mor_core::field::Field::step` with a fixed `Chemistry`, {N}×{N} cells, dt = {DT}), off the\naudio path: {} cases, each measured at model times {times_text}.\n\n* Grid: Feed × Kill = {} × {} points at Diffusion U {DEFAULT_DU}, V:U {DEFAULT_RATIO}, seeds {:?}.\n  Feed: {}.\n  Kill: {}.\n* Diffusion: Diffusion U {:?} × V:U {:?} (without the default pair) on Feed {:?} × Kill {:?}, seeds {:?}.\n* With notes: the four regimes the TDD names, through the production `Engine` at {NOTES_FS} Hz and Evolution Rate {NOTES_RATE}\n  with a fixed note timeline ({} cases; see that section).\n* Solver faults in all runs: **{faults}**. Cross-check: the engine without notes reproduces the solver-alone run of\n  F {} k {} seed {first_seed} (largest difference of std(v) over the measured times: {cross:.1e}).\n",
        solver_cases,
        plan.feeds.len(),
        plan.kills.len(),
        plan.seeds,
        plan.feeds.iter().map(|f| short(*f)).collect::<Vec<_>>().join(" / "),
        plan.kills.iter().map(|k| short(*k)).collect::<Vec<_>>().join(" / "),
        plan.diffusion_du,
        plan.diffusion_ratio,
        plan.diffusion_feeds,
        plan.diffusion_kills,
        plan.diffusion_seeds,
        cases.len() - solver_cases,
        NAMED[0].0,
        NAMED[0].1,
    );
    let _ = writeln!(
        m,
        "**These are measurements of finite runs, not listening results and not a classification theorem.** Nobody has\nlistened to anything here. A regime label is computed from the numbers of one run at one model time:\n\n* *extinct* (`x`): std(v) < {FLAT_STD} and mean(v) < {EXTINCT_MEAN}: the product is gone and u is back at 1;\n* *uniform* (`u`): std(v) < {FLAT_STD} with mean(v) ≥ {EXTINCT_MEAN}: product everywhere, no pattern;\n* *settled pattern* (`S`): std(v) ≥ {FLAT_STD} and drift < {SETTLED_RATIO} · std(v);\n* *still evolving* (`E`): std(v) ≥ {FLAT_STD} and drift ≥ {SETTLED_RATIO} · std(v).\n\n*Drift* is the RMS over the cells of v(T) − v(T − {DRIFT_WINDOW}). A pattern that moves as a whole without changing shape\ncounts as evolving; a run labelled settled at one time may still change later.\n"
    );
    let _ = writeln!(
        m,
        "**Readout columns** come from the production `Readouts` (`prepare` on the field as it is), with the schema's default\nreadout settings (Field Blend 0.65, Circle path at 0.5/0.5 radius 0.32, Stereo Width 0.3, Spectral Tilt 0.25), left channel:\n\n* *Scan RMS*: RMS of the full-bandwidth Scan table, i.e. of the waveform a low note plays at Pitch Anchor 0 before voice\n  gain, velocity and Output. *Scan centroid*: amplitude-weighted mean harmonic number of that table (1 … 64).\n  *h1*: share of the first harmonic in the sum of harmonic amplitudes (low: the pitch may be heard an octave or more up).\n* *Spectrum ΣA*: sum of the 45 shell amplitudes √P_n · n^−tilt **before** the instrument's 1/max(1, ΣA) scaling (it never\n  boosts, so a sum below 1 is played as it is). *Spectrum centroid*: amplitude-weighted mean shell (harmonic) number.\n  Centroids and h1 are reported as 0 where the amplitude sum is below 1e-6 (a flat field).\n* *Tile mean / spread*: mean and standard deviation over the sixteen tiles of the activity mean(v/(v+¼)); Colony strikes a\n  note's sixteen resonators with these values. *Tile rate*: |Δ activity| per model-time unit over the last {TILE_WINDOW} units\n  (mean over the tiles; *max* is the busiest tile). Colony re-excites a tile by E = clamp(Activity Excitation · 4 · d, 0, 0.2)\n  where d is the change in one tick: d ≈ tile rate × Evolution Rate / 60.\n"
    );

    // The named regimes.
    let _ = writeln!(m, "## The four regimes the TDD names (Diffusion U {DEFAULT_DU}, V:U {DEFAULT_RATIO})\n");
    let header = "| Seed | Model time | Regime | mean v | std v | mass/cell | drift | tile mean | tile spread | tile rate (mean / max) | std q | Scan RMS | Scan centroid | h1 | Spectrum ΣA | Spectrum centroid | Colony mean |\n|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|";
    let detail = |m: &mut String, o: &Outcome| {
        for r in &o.rows {
            let _ = writeln!(
                m,
                "| {} | {:.0} | {} | {:.5} | {:.5} | {:.6} | {:.1e} | {:.4} | {:.4} | {:.1e} / {:.1e} | {:.4} | {:.4} | {:.2} | {:.2} | {:.4} | {:.2} | {:.4} |",
                o.case.seed,
                r.t,
                r.regime.name(),
                r.mean_v,
                r.std_v,
                r.mass,
                r.drift,
                r.tile_mean,
                r.tile_spread,
                r.tile_rate,
                r.tile_rate_max,
                r.q_std,
                r.scan_rms,
                r.scan_centroid,
                r.scan_h1,
                r.spectrum_raw,
                r.spectrum_centroid,
                r.colony_mean,
            );
        }
    };
    for (feed, kill, role) in NAMED {
        let _ = writeln!(m, "### F {feed} / k {kill} ({role})\n\n{header}");
        for seed in &plan.seeds {
            if let Some(o) = find(&outcomes, "grid", feed, kill, DEFAULT_DU, DEFAULT_RATIO, *seed, false) {
                detail(&mut m, o);
            }
        }
        let _ = writeln!(m);
    }

    // With notes.
    let _ = writeln!(m, "## With notes: the same four regimes played\n");
    let _ = writeln!(
        m,
        "Through the production `Engine` ({NOTES_FS} Hz, Evolution Rate {NOTES_RATE}: 8 substeps per tick, Injection 0.35, Injection\nRadius 4, the other parameters at their defaults). Timeline: one note every 0.5 s of audio ({} model-time units), held\n0.4 s, velocity 0.8, keys {:?} in turn, from time 0 on; the last note before a measuring time is struck at most 0.5 s earlier.\n*Injections* counts the notes that reached the field. The rows marked *alone* repeat the solver-only run of the same seed.\n",
        NOTES_RATE * 0.5,
        NOTES_KEYS
    );
    let _ = writeln!(
        m,
        "| F / k | Seed | Run | Model time | Injections | Regime | mean v | std v | drift | tile mean | tile rate (mean / max) | Scan RMS | Scan centroid | Spectrum ΣA | Spectrum centroid |\n|---|---:|---|---:|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|"
    );
    for (feed, kill, _) in NAMED {
        for seed in &plan.seeds {
            let pair = [
                ("alone", find(&outcomes, "grid", feed, kill, DEFAULT_DU, DEFAULT_RATIO, *seed, false)),
                ("notes", find(&outcomes, "notes", feed, kill, DEFAULT_DU, DEFAULT_RATIO, *seed, true)),
            ];
            for t in &plan.times {
                for (label, o) in pair.iter() {
                    let Some(o) = o else { continue };
                    let r = row_at(o, *t);
                    let _ = writeln!(
                        m,
                        "| {feed} / {kill} | {seed} | {label} | {:.0} | {} | {} | {:.5} | {:.5} | {:.1e} | {:.4} | {:.1e} / {:.1e} | {:.4} | {:.2} | {:.4} | {:.2} |",
                        r.t,
                        r.injections,
                        r.regime.name(),
                        r.mean_v,
                        r.std_v,
                        r.drift,
                        r.tile_mean,
                        r.tile_rate,
                        r.tile_rate_max,
                        r.scan_rms,
                        r.scan_centroid,
                        r.spectrum_raw,
                        r.spectrum_centroid,
                    );
                }
            }
        }
    }

    // The regime map.
    let _ = writeln!(m, "\n## Regime map (Diffusion U {DEFAULT_DU}, V:U {DEFAULT_RATIO})\n");
    let _ = writeln!(
        m,
        "One letter per seed ({:?}): `x` extinct, `u` uniform, `S` settled pattern, `E` still evolving. Rows are Feed, columns Kill.\n",
        plan.seeds
    );
    for (i, t) in plan.times.iter().enumerate() {
        let _ = writeln!(m, "### Model time {t:.0}\n");
        let _ = writeln!(m, "| F \\ k | {} |", plan.kills.iter().map(|k| short(*k)).collect::<Vec<_>>().join(" | "));
        let _ = writeln!(m, "|---|{}", "---|".repeat(plan.kills.len()));
        for feed in &plan.feeds {
            let cells: Vec<String> = plan
                .kills
                .iter()
                .map(|kill| {
                    pts.iter().find(|p| same(p.feed, *feed) && same(p.kill, *kill)).map_or("".to_owned(), |p| format!("`{}`", p.letters[i]))
                })
                .collect();
            let _ = writeln!(m, "| **{}** | {} |", short(*feed), cells.join(" | "));
        }
        let _ = writeln!(m);
    }

    // Candidates per engine.
    let top = if plan.quick { 12 } else { 40 };
    let alive = |p: &&Point| !p.letters[last].contains('x') && !p.letters[last].contains('u');
    let _ = writeln!(m, "## Candidates for Scan\n");
    let _ = writeln!(
        m,
        "Feed/Kill points whose field still has a pattern for every seed at model time {:.0}, sorted by the weakest Scan table RMS\nover the seeds and the model times ≥ 300 (a preset should not go quiet). Values are means over the seeds, per model time\n({times_text}).\n",
        plan.times[last]
    );
    let _ = writeln!(
        m,
        "| F | k | Regimes at {times_text} | Scan RMS | weakest RMS (t ≥ 300) | Scan centroid | h1 share | std v | drift |\n|---:|---:|---|---|---:|---|---|---|---|"
    );
    let mut scan: Vec<&Point> = pts.iter().filter(alive).collect();
    scan.sort_by(|a, b| least_late(&b.scan_rms_worst).total_cmp(&least_late(&a.scan_rms_worst)));
    for p in scan.iter().take(top) {
        let _ = writeln!(
            m,
            "| {} | {} | `{}` | {} | {:.4} | {} | {} | {} | {} |",
            short(p.feed),
            short(p.kill),
            p.letters.join(" "),
            series(&p.scan_rms, 3),
            least_late(&p.scan_rms_worst),
            series(&p.scan_centroid, 1),
            series(&p.scan_h1, 2),
            series(&p.std_v, 3),
            series_e(&p.drift),
        );
    }
    let _ = writeln!(m, "\n## Candidates for Spectrum\n");
    let _ = writeln!(
        m,
        "The same points, sorted by the weakest Spectrum amplitude sum ΣA over the seeds and the model times ≥ 300. The centroid\nsays where the harmonics sit (the pattern's dominant spatial frequency); its change over time is the timbre's motion.\n"
    );
    let _ = writeln!(
        m,
        "| F | k | Regimes at {times_text} | Spectrum ΣA | weakest ΣA (t ≥ 300) | Spectrum centroid | centroid range (t ≥ 300) | drift |\n|---:|---:|---|---|---:|---|---:|---|"
    );
    let mut spectrum: Vec<&Point> = pts.iter().filter(alive).collect();
    spectrum.sort_by(|a, b| least_late(&b.spectrum_raw_worst).total_cmp(&least_late(&a.spectrum_raw_worst)));
    for p in spectrum.iter().take(top) {
        let centroids: Vec<f64> = late.iter().map(|i| p.spectrum_centroid[*i]).collect();
        let range = centroids.iter().cloned().fold(0.0, f64::max) - centroids.iter().cloned().fold(f64::MAX, f64::min);
        let _ = writeln!(
            m,
            "| {} | {} | `{}` | {} | {:.4} | {} | {:.2} | {} |",
            short(p.feed),
            short(p.kill),
            p.letters.join(" "),
            series(&p.spectrum_raw, 3),
            least_late(&p.spectrum_raw_worst),
            series(&p.spectrum_centroid, 1),
            range,
            series_e(&p.drift),
        );
    }
    let _ = writeln!(m, "\n## Candidates for Colony\n");
    let _ = writeln!(
        m,
        "Colony needs occupied tiles (the strike) and tiles whose activity keeps changing (the re-excitation). Sorted by the\nweakest tile rate over the seeds and the model times ≥ 300: fields that keep moving. *d per tick* is the mean tile\nchange in one tick at Evolution Rate 180 and at 480, at the last model time; at the default Activity Excitation 0.65 a\ntile is re-excited by min(0.2, 2.6 · d).\n"
    );
    let _ = writeln!(
        m,
        "| F | k | Regimes at {times_text} | tile mean | tile spread | tile rate (mean) | busiest tile rate | weakest rate (t ≥ 300) | d per tick at 180 / 480 |\n|---:|---:|---|---|---|---|---|---:|---|"
    );
    let mut colony: Vec<&Point> = pts.iter().filter(|p| !p.letters[last].contains('x')).collect();
    colony.sort_by(|a, b| least_late(&b.tile_rate_worst).total_cmp(&least_late(&a.tile_rate_worst)));
    for p in colony.iter().take(top) {
        let _ = writeln!(
            m,
            "| {} | {} | `{}` | {} | {} | {} | {} | {:.1e} | {:.1e} / {:.1e} |",
            short(p.feed),
            short(p.kill),
            p.letters.join(" "),
            series(&p.tile_mean, 3),
            series(&p.tile_spread, 3),
            series_e(&p.tile_rate),
            series_e(&p.tile_rate_max),
            least_late(&p.tile_rate_worst),
            p.tile_rate[last] * 3.0,
            p.tile_rate[last] * 8.0,
        );
    }
    let _ = writeln!(
        m,
        "\n### Occupied but still: settled patterns for struck sounds\n\nPoints that are settled for every seed at model time {:.0}, sorted by tile spread (how different the sixteen strike\namplitudes are).\n\n| F | k | tile mean | tile spread | Scan RMS | Spectrum centroid |\n|---:|---:|---:|---:|---:|---:|",
        plan.times[last]
    );
    let mut still: Vec<&Point> = pts.iter().filter(|p| p.letters[last].chars().all(|c| c == 'S')).collect();
    still.sort_by(|a, b| b.tile_spread[last].total_cmp(&a.tile_spread[last]));
    for p in still.iter().take(top) {
        let _ = writeln!(
            m,
            "| {} | {} | {:.3} | {:.3} | {:.3} | {:.1} |",
            short(p.feed),
            short(p.kill),
            p.tile_mean[last],
            p.tile_spread[last],
            p.scan_rms[last],
            p.spectrum_centroid[last]
        );
    }

    // Diffusion.
    let _ = writeln!(m, "\n## Diffusion U and V:U (model time {t_late:.0})\n");
    let _ = writeln!(
        m,
        "Per cell: the regime letters of seeds {:?}, std(v), Scan RMS and Spectrum centroid of the first seed. The pair\nDiffusion U {DEFAULT_DU} / V:U {DEFAULT_RATIO} is the grid above. A larger Diffusion U or a smaller V:U makes coarser patterns (a lower\nSpectrum centroid) where a pattern survives at all.\n",
        plan.diffusion_seeds
    );
    for du in &plan.diffusion_du {
        for ratio in &plan.diffusion_ratio {
            let default_pair = same(*du, DEFAULT_DU) && same(*ratio, DEFAULT_RATIO);
            let _ = writeln!(
                m,
                "### Diffusion U {du}, V:U {ratio} (Diffusion V {:.3}){}\n",
                du * ratio,
                if default_pair { ": the default" } else { "" }
            );
            let _ = writeln!(m, "| F \\ k | {} |", plan.diffusion_kills.iter().map(|k| format!("{k:.3}")).collect::<Vec<_>>().join(" | "));
            let _ = writeln!(m, "|---|{}", "---|".repeat(plan.diffusion_kills.len()));
            for feed in &plan.diffusion_feeds {
                let cells: Vec<String> = plan
                    .diffusion_kills
                    .iter()
                    .map(|kill| {
                        let set = if default_pair { "grid" } else { "diffusion" };
                        let rows: Vec<&Row> = plan
                            .diffusion_seeds
                            .iter()
                            .filter_map(|s| find(&outcomes, set, *feed, *kill, *du, *ratio, *s, false))
                            .map(|o| row_at(o, t_late))
                            .collect();
                        match rows.first() {
                            Some(first) => format!(
                                "`{}` {:.3} / {:.3} / {:.1}",
                                rows.iter().map(|r| r.regime.letter()).collect::<String>(),
                                first.std_v,
                                first.scan_rms,
                                first.spectrum_centroid
                            ),
                            None => "not run".to_owned(),
                        }
                    })
                    .collect();
                let _ = writeln!(m, "| **{feed:.3}** | {} |", cells.join(" | "));
            }
            let _ = writeln!(m);
        }
    }

    // Counts per regime, pictures, columns.
    let _ = writeln!(m, "## Regimes at the last model time, all solver-alone cases\n");
    for regime in [Regime::Extinct, Regime::Uniform, Regime::Settled, Regime::Evolving, Regime::Fault] {
        let n = outcomes.iter().filter(|o| !o.case.notes && o.rows[last].regime == regime).count();
        let _ = writeln!(m, "* {}: {n} of {solver_cases}", regime.name());
    }
    let _ = writeln!(m, "\n## Pictures\n");
    let _ = writeln!(
        m,
        "8-bit palette PNG, one pixel per cell in the sheets, 3 × 3 pixels per cell in the strips. Fixed scales, nothing is\nstretched to the content: v from {} (dark) to {} (light), q from {} to {}; `ramp.png` is the colour ramp. Row 0 of the\nfield is at the top. Sheets: one column per Feed, one row per Kill, in the order of the lists above. Strips\n(`named/`): v on top, q below, one column per model time.\n",
        V_RANGE.0, V_RANGE.1, Q_RANGE.0, Q_RANGE.1
    );
    for p in &pictures {
        let _ = writeln!(m, "* `{p}`");
    }
    let _ = writeln!(
        m,
        "\n## `survey.csv`\n\nOne line per case and model time ({} lines). Columns: `{}`. `set` is `grid`, `diffusion` or `notes`; `notes` is 1 for\nthe runs through the engine with the note timeline; `spectrum_sum` is ΣA after the instrument's scaling and\n`spectrum_raw_sum` before it; `scan_scale` is the scale the instrument applied to the Scan coefficients (1 = none).",
        csv.lines().count() - 1,
        CSV_HEADER.trim_end()
    );
    std::fs::write(out.join("survey.md"), &m)?;
    println!(
        "survey{}: {} cases in {elapsed:.0} s, {faults} solver faults; wrote {}, {} and {} pictures",
        if plan.quick { " (quick)" } else { "" },
        cases.len(),
        out.join("survey.csv").display(),
        out.join("survey.md").display(),
        pictures.len() + 1
    );
    if faults != 0 {
        return Err(format!("the solver refused {faults} candidates with admitted settings").into());
    }
    Ok(())
}

const RAMP_LEGEND_WIDTH: usize = 264;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_follow_the_stated_thresholds() {
        assert_eq!(regime(0.0, 0.0, 0.0), Regime::Extinct);
        assert_eq!(regime(0.2, 1e-5, 0.0), Regime::Uniform);
        assert_eq!(regime(0.05, 0.1, 0.001), Regime::Settled);
        assert_eq!(regime(0.05, 0.1, 0.01), Regime::Evolving);
    }

    #[test]
    fn the_plans_cover_the_domain_and_the_named_regimes() {
        for quick in [false, true] {
            let p = plan(quick);
            for (feed, kill, _) in NAMED {
                assert!(p.feeds.iter().any(|f| same(*f, feed)) && p.kills.iter().any(|k| same(*k, kill)), "{feed}/{kill}");
            }
            assert!(p.feeds.iter().all(|f| (0.01..=0.08).contains(f)) && p.kills.iter().all(|k| (0.045..=0.075).contains(k)));
            assert!(p.times.windows(2).all(|w| w[1] - w[0] > DRIFT_WINDOW), "drift windows must not overlap a measuring time");
        }
        let full = plan(false);
        assert!(same(full.feeds[0], 0.01) && same(*full.feeds.last().unwrap(), 0.08));
        assert!(same(full.kills[0], 0.045) && same(*full.kills.last().unwrap(), 0.075));
        assert_eq!(full.times, [60.0, 300.0, 900.0, 1800.0, 5400.0]);
    }

    /// The engine without notes is the solver alone, and notes change the field.
    #[test]
    fn solver_and_engine_runs_agree_and_notes_inject() {
        let times = [60.0, 300.0];
        let case = Case { set: "grid", feed: 0.035, kill: 0.060, du: DEFAULT_DU, ratio: DEFAULT_RATIO, seed: 2026, notes: false };
        let alone = run_solver(&case, &times, true);
        let silent = run_engine(&case, &times, false, false).unwrap();
        let played = run_engine(&case, &times, false, true).unwrap();
        for (a, b) in alone.rows.iter().zip(silent.rows.iter()) {
            assert!((a.std_v - b.std_v).abs() < 1e-12 && (a.scan_rms - b.scan_rms).abs() < 1e-12, "{a:?}\n{b:?}");
            assert!(a.mass <= 1.0 + 1e-9 && a.faults == 0);
        }
        assert_eq!(alone.rows[0].v.as_ref().unwrap().len(), CELLS);
        assert!(alone.rows[1].std_v > 0.01 && alone.rows[1].scan_rms > 0.0 && alone.rows[1].spectrum_raw > 0.0);
        assert!(played.rows[1].injections >= 2 && (played.rows[1].std_v - alone.rows[1].std_v).abs() > 1e-6);
        // The extinction diagnostic dies by itself.
        let dying = Case { feed: 0.014, kill: 0.054, ..case };
        let rows = run_solver(&dying, &[60.0, 900.0], false).rows;
        assert_eq!(rows[1].regime, Regime::Extinct, "{:?}", rows[1]);
        // u is still on its way back to 1 (1 − u decays like e^(−F·t)): the readouts are next to nothing, not yet exactly nothing.
        assert!(rows[1].scan_rms < 1e-5 && rows[1].spectrum_raw < 1e-5, "{:?}", rows[1]);
    }
}
