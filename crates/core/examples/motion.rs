//! Measures how the tone of one held note evolves, with the production
//! engine and `mor_core::analysis::evolution`. A tool for choosing presets:
//! measurements, not listening.
//!
//! `cargo run --release -p morphogenesis-core --example motion [-- options] [file]`
//!
//! Without a file: the factory presets. With one: a patch per line as
//! `name | key=value key=value …` (parameter keys, plain units).
//! Options: `--key N` (default 45), `--hold SECONDS` (60), `--wait SECONDS`
//! before the note (1), `--strike SECONDS` (the key is struck again at that
//! interval and held for half of it, instead of one held note),
//! `--set key=value` (applied to every patch), `--matrix` (every distance
//! between two patches, not only the nearest). `peak` is the largest sample
//! of the whole note in dBFS, `knee` the number of output frames the
//! ceiling shaped.

use mor_core::analysis::{self, Evolution, Stereo, Timeline};
use mor_core::engine::key_hz;
use mor_core::params::{ParamId, ParamValues};
use mor_core::presets::FACTORY;

const RATE: f64 = 48_000.0;

/// What one patch measured: the evolution, the fault count, the peak in dBFS and the frames above the ceiling's knee.
type Row = (Evolution, u32, f64, u32);

/// One key held from second `wait` for `hold` seconds on a new field (or
/// struck every `strike` seconds for that long); the first second of the
/// note (its attack) is left out of the evolution, not of the peak.
fn measure(values: &ParamValues, key: u8, wait: f64, hold: f64, strike: Option<f64>) -> Row {
    let mut t = Timeline::new();
    let on = (wait * RATE) as u64;
    let len = (hold * RATE) as u64;
    match strike {
        Some(period) => {
            let step = (period * RATE) as u64;
            let mut at = on;
            while at + step <= on + len {
                t.note(at, step / 2, 0, key, 0.8);
                at += step;
            }
        }
        None => {
            t.note(on, len, 0, key, 0.8);
        }
    }
    let (audio, log) = analysis::render(values, RATE, &mut t, (on + len) as usize, &[512]);
    let from = on as usize + RATE as usize;
    let part = Stereo { l: audio.l[from..].to_vec(), r: audio.r[from..].to_vec() };
    let m = log.last;
    (
        analysis::evolution(&part, RATE, key_hz(key as f64)),
        m.solver_faults + m.readout_faults + m.voice_faults + m.output_faults,
        20.0 * (audio.peak() as f64).max(1e-10).log10(),
        m.protection,
    )
}

fn parse(line: &str, overrides: &[(ParamId, f64)]) -> Option<(String, ParamValues)> {
    let (name, rest) = line.split_once('|')?;
    let mut v = ParamValues::default();
    for pair in rest.split_whitespace() {
        let (k, x) = pair.split_once('=')?;
        let id = ParamId::from_key(k).unwrap_or_else(|| panic!("unknown key {k}"));
        v.set(id, x.parse().unwrap_or_else(|_| panic!("bad value {pair}")));
    }
    for (id, x) in overrides {
        v.set(*id, *x);
    }
    assert!(v.is_valid(), "{name}: out of range");
    Some((name.trim().to_owned(), v))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (mut key, mut hold, mut wait, mut file) = (45u8, 60.0, 1.0, None);
    let mut strike: Option<f64> = None;
    let mut matrix = false;
    let mut overrides: Vec<(ParamId, f64)> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--key" => {
                key = args[i + 1].parse().unwrap();
                i += 1;
            }
            "--hold" => {
                hold = args[i + 1].parse().unwrap();
                i += 1;
            }
            "--wait" => {
                wait = args[i + 1].parse().unwrap();
                i += 1;
            }
            "--matrix" => matrix = true,
            "--strike" => {
                strike = Some(args[i + 1].parse().unwrap());
                i += 1;
            }
            "--set" => {
                let (k, x) = args[i + 1].split_once('=').unwrap();
                overrides.push((ParamId::from_key(k).unwrap(), x.parse().unwrap()));
                i += 1;
            }
            other => file = Some(other.to_owned()),
        }
        i += 1;
    }
    let patches: Vec<(String, ParamValues)> = match file {
        Some(path) => std::fs::read_to_string(path)
            .unwrap()
            .lines()
            .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
            .filter_map(|l| parse(l, &overrides))
            .collect(),
        None => FACTORY
            .iter()
            .map(|p| {
                let mut v = p.values();
                for (id, x) in &overrides {
                    v.set(*id, *x);
                }
                (p.name.to_owned(), v)
            })
            .collect(),
    };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(12);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let slots: Vec<std::sync::Mutex<Option<Row>>> = patches.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= patches.len() {
                    break;
                }
                *slots[i].lock().unwrap() = Some(measure(&patches[i].1, key, wait, hold, strike));
            });
        }
    });
    let results: Vec<Row> = slots.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect();
    match strike {
        Some(period) => {
            println!("key {key}, struck every {period} s for {hold} s from second {wait} of a new field; shapes are loudness-matched")
        }
        None => println!("key {key}, held {hold} s from second {wait} of a new field; shapes are loudness-matched"),
    }
    println!(
        "{:<28} {:>6} {:>6} {:>5} {:>6} {:>6} {:>6} {:>6} {:>6} {:>6} {:>5} {:>5} {:>3} {:>6} {:>6}  nearest other",
        "patch", "dB(A)", "quiet", "lv sd", "flux", "2 s", "8 s", "harm", "spread", "centr", "range", "arc", "flt", "peak", "knee"
    );
    for (i, (name, _)) in patches.iter().enumerate() {
        let (m, faults, peak, knee) = &results[i];
        let (mut best, mut best_d) = (usize::MAX, f64::MAX);
        for (j, other) in results.iter().enumerate() {
            let d = analysis::shape_distance(&m.shape, &other.0.shape);
            if j != i && d < best_d {
                best_d = d;
                best = j;
            }
        }
        let near = if best == usize::MAX { String::new() } else { format!("{best_d:.2} {}", patches[best].0) };
        println!(
            "{:<28} {:>6.1} {:>6.1} {:>5.1} {:>6.3} {:>6.3} {:>6.3} {:>6.3} {:>6.3} {:>6.0} {:>5.1} {:>5.2} {:>3} {:>6.1} {:>6}  {}",
            &name[..name.len().min(28)],
            m.level_dba,
            m.quietest_dba,
            m.level_sd_db,
            m.flux,
            m.flux_2s,
            m.flux_8s,
            m.harmonic_change,
            m.harmonic_spread,
            m.centroid_hz,
            m.centroid_range,
            m.arc,
            faults,
            peak,
            knee,
            near
        );
    }
    if matrix {
        println!("shape distances (0 the same average tone, 1.41 nothing in common)");
        for (i, (name, _)) in patches.iter().enumerate() {
            let row: Vec<String> =
                results.iter().map(|other| format!("{:.2}", analysis::shape_distance(&results[i].0.shape, &other.0.shape))).collect();
            println!("{:<20} {}", &name[..name.len().min(20)], row.join(" "));
        }
    }
}
