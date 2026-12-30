//! Measures how much a patch moves while one note is held, and what its tone
//! is, with the production engine. An exploration tool for choosing presets:
//! measurements, not listening.
//!
//! `cargo run --release -p mor_core --example motion [-- file]`: without a
//! file the factory presets; with one, a patch per line as
//! `name | key=value key=value …` (parameter keys, plain units).

use mor_core::analysis::{self, Stereo, Timeline};
use mor_core::params::{ParamId, ParamValues, DESCRIPTORS, PARAM_COUNT};
use mor_core::presets::FACTORY;

const RATE: f64 = 48_000.0;
const WINDOW: usize = 8192;
/// Third-octave bands from 50 Hz.
const BANDS: usize = 26;

pub struct Motion {
    pub level_dba: f64,
    /// Mean shape distance between half-second frames two seconds apart.
    pub short: f64,
    /// Shape distance between the first and the last five seconds.
    pub arc: f64,
    /// Standard deviation of the frame level, dB.
    pub level_sd: f64,
    /// Mean centroid in hertz and its spread in semitones.
    pub centroid: f64,
    pub centroid_sd: f64,
    /// Average band shape (unit energy).
    pub shape: Vec<f64>,
    pub faults: u32,
    /// Shape distance at lags of half a second and eight seconds.
    pub fast: f64,
    pub slow: f64,
    /// Level (dB) and centroid (Hz) of every half-second frame.
    pub trace: Vec<(f64, f64)>,
}

fn band_of(hz: f64) -> Option<usize> {
    if hz < 50.0 * 2f64.powf(-1.0 / 6.0) {
        return None;
    }
    let b = (3.0 * (hz / 50.0).log2() + 0.5).floor() as usize;
    (b < BANDS).then_some(b)
}

/// A-weighted band powers of each half-second frame.
fn frames(mid: &[f64]) -> Vec<(Vec<f64>, f64, f64)> {
    let w = analysis::blackman_harris(WINDOW);
    let hop = WINDOW / 2;
    let per_frame = (RATE as usize / 2) / hop;
    let mut out = Vec::new();
    let mut spectra: Vec<Vec<f64>> = Vec::new();
    let mut start = 0;
    while start + WINDOW <= mid.len() {
        spectra.push(analysis::spectrum(&mid[start..start + WINDOW], &w));
        start += hop;
    }
    for chunk in spectra.chunks_exact(per_frame) {
        let mut bands = vec![0.0; BANDS];
        let (mut num, mut den, mut total) = (0.0, 0.0, 0.0);
        for s in chunk {
            for (k, a) in s.iter().enumerate().skip(1) {
                let hz = k as f64 * RATE / WINDOW as f64;
                let p = (a * analysis::a_weight(hz)).powi(2);
                total += p;
                num += hz.log2() * p;
                den += p;
                if let Some(b) = band_of(hz) {
                    bands[b] += p;
                }
            }
        }
        let centroid = if den > 0.0 { 2f64.powf(num / den) } else { 0.0 };
        out.push((bands, total / chunk.len() as f64, centroid));
    }
    out
}

fn unit(bands: &[f64]) -> Vec<f64> {
    let total: f64 = bands.iter().sum();
    bands.iter().map(|p| if total > 0.0 { (p / total).sqrt() } else { 0.0 }).collect()
}

fn dist(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f64>().sqrt()
}

fn mean_shape(fr: &[(Vec<f64>, f64, f64)]) -> Vec<f64> {
    let mut acc = vec![0.0; BANDS];
    for (b, _, _) in fr {
        for (slot, p) in acc.iter_mut().zip(b) {
            *slot += p;
        }
    }
    unit(&acc)
}

/// One key held from second `wait` for `hold` seconds on a new field.
pub fn measure(values: &ParamValues, lfos: &[Lfo], key: u8, wait: f64, hold: f64) -> Motion {
    let mut t = Timeline::new();
    let frames_total = ((wait + hold) * RATE) as u64;
    for l in lfos {
        let d = l.id.desc();
        let mut at = 0u64;
        while at < frames_total {
            let x = values.get(l.id) + l.depth * (std::f64::consts::TAU * (at as f64 / RATE / l.period + l.phase)).sin();
            t.param(at, l.id, x.clamp(d.min, d.max));
            at += 800;
        }
    }
    let on = (wait * RATE) as u64;
    let len = (hold * RATE) as u64;
    t.note(on, len, 0, key, 0.8);
    let total = (on + len) as usize;
    let (audio, log) = analysis::render(values, RATE, &mut t, total, &[512]);
    // Skip the first second of the note (attack).
    let from = on as usize + RATE as usize;
    let part = Stereo { l: audio.l[from..].to_vec(), r: audio.r[from..].to_vec() };
    let mid = part.mono();
    let fr = frames(&mid);
    let shapes: Vec<Vec<f64>> = fr.iter().map(|f| unit(&f.0)).collect();
    let at_lag = |lag: usize| {
        if shapes.len() > lag {
            (0..shapes.len() - lag).map(|i| dist(&shapes[i], &shapes[i + lag])).sum::<f64>() / (shapes.len() - lag) as f64
        } else {
            0.0
        }
    };
    let (fast, short, slow) = (at_lag(1), at_lag(4), at_lag(16));
    let ten = 10.min(fr.len() / 2);
    let arc = dist(&mean_shape(&fr[..ten]), &mean_shape(&fr[fr.len() - ten..]));
    let levels: Vec<f64> = fr.iter().map(|f| 10.0 * f.1.max(1e-30).log10()).collect();
    let mean = levels.iter().sum::<f64>() / levels.len() as f64;
    let level_sd = (levels.iter().map(|l| (l - mean) * (l - mean)).sum::<f64>() / levels.len() as f64).sqrt();
    let cents: Vec<f64> = fr.iter().filter(|f| f.2 > 0.0).map(|f| 12.0 * f.2.log2()).collect();
    let (centroid, centroid_sd) = if cents.is_empty() {
        (0.0, 0.0)
    } else {
        let m = cents.iter().sum::<f64>() / cents.len() as f64;
        (2f64.powf(m / 12.0), (cents.iter().map(|c| (c - m) * (c - m)).sum::<f64>() / cents.len() as f64).sqrt())
    };
    let total_power: f64 = fr.iter().map(|f| f.1).sum::<f64>() / fr.len().max(1) as f64;
    let m = log.last;
    Motion {
        level_dba: 10.0 * (total_power / 2.0).max(1e-30).log10(),
        short,
        arc,
        level_sd,
        centroid,
        centroid_sd,
        shape: mean_shape(&fr),
        faults: m.solver_faults + m.readout_faults + m.voice_faults + m.output_faults,
        fast,
        slow,
        trace: fr.iter().map(|f| (10.0 * (f.1 / 2.0).max(1e-30).log10(), f.2)).collect(),
    }
}

#[derive(Clone, Copy)]
pub struct Lfo {
    id: ParamId,
    depth: f64,
    period: f64,
    phase: f64,
}

fn parse(line: &str, overrides: &[(ParamId, f64)]) -> Option<(String, ParamValues, Vec<Lfo>)> {
    let mut lfos = Vec::new();
    let (name, rest) = line.split_once('|')?;
    let mut v = ParamValues(std::array::from_fn::<f64, PARAM_COUNT, _>(|i| DESCRIPTORS[i].default));
    for pair in rest.split_whitespace() {
        if let Some((k, spec)) = pair.split_once('~') {
            let id = ParamId::from_key(k).unwrap_or_else(|| panic!("unknown key {k}"));
            let n: Vec<f64> = spec.split(',').map(|x| x.parse().unwrap()).collect();
            lfos.push(Lfo { id, depth: n[0], period: n[1], phase: n.get(2).copied().unwrap_or(0.0) });
            continue;
        }
        let (k, x) = pair.split_once('=')?;
        let id = ParamId::from_key(k).unwrap_or_else(|| panic!("unknown key {k}"));
        v.set(id, x.parse().unwrap_or_else(|_| panic!("bad value {pair}")));
    }
    for (id, x) in overrides {
        v.set(*id, *x);
    }
    assert!(v.is_valid(), "{name}: out of range");
    Some((name.trim().to_owned(), v, lfos))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut key = 45u8;
    let mut hold = 30.0;
    let mut wait = 1.0;
    let mut file = None;
    let mut matrix = false;
    let mut trace = false;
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
            "--set" => {
                let (k, x) = args[i + 1].split_once('=').unwrap();
                overrides.push((ParamId::from_key(k).unwrap(), x.parse().unwrap()));
                i += 1;
            }
            "--trace" => trace = true,
            other => file = Some(other.to_owned()),
        }
        i += 1;
    }
    let patches: Vec<(String, ParamValues, Vec<Lfo>)> = match file {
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
                (p.name.to_owned(), v, Vec::new())
            })
            .collect(),
    };
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(12);
    let next = std::sync::atomic::AtomicUsize::new(0);
    let results: Vec<std::sync::Mutex<Option<Motion>>> = patches.iter().map(|_| std::sync::Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= patches.len() {
                    break;
                }
                *results[i].lock().unwrap() = Some(measure(&patches[i].1, &patches[i].2, key, wait, hold));
            });
        }
    });
    let results: Vec<Motion> = results.into_iter().map(|m| m.into_inner().unwrap().unwrap()).collect();
    println!("key {key}, held {hold} s from second {wait} of a new field");
    println!(
        "{:<34} {:>7} {:>6} {:>6} {:>6} {:>6} {:>6} {:>8} {:>6} {:>3}  nearest",
        "patch", "dB(A)", "0.5s", "2s", "8s", "arc", "lvl sd", "centroid", "c sd", "flt"
    );
    for (i, (name, _, _)) in patches.iter().enumerate() {
        let m = &results[i];
        let (mut best, mut best_d) = (usize::MAX, f64::MAX);
        for (j, other) in results.iter().enumerate() {
            if j != i {
                let d = dist(&m.shape, &other.shape);
                if d < best_d {
                    best_d = d;
                    best = j;
                }
            }
        }
        let near = format!(
            "{:.2} from first; {:.2} {}",
            dist(&m.shape, &results[0].shape),
            best_d,
            if best == usize::MAX { "" } else { &patches[best].0 }
        );
        println!(
            "{:<34} {:>7.1} {:>6.3} {:>6.3} {:>6.3} {:>6.3} {:>6.2} {:>8.0} {:>6.2} {:>3}  {}",
            name, m.level_dba, m.fast, m.short, m.slow, m.arc, m.level_sd, m.centroid, m.centroid_sd, m.faults, near
        );
        if trace {
            let lv: Vec<String> = m.trace.iter().map(|t| format!("{:.0}", t.0)).collect();
            let ce: Vec<String> = m.trace.iter().map(|t| format!("{:.0}", t.1 / 100.0)).collect();
            println!("    level dB: {}", lv.join(" "));
            println!("    centroid/100 Hz: {}", ce.join(" "));
        }
    }
    if matrix {
        println!("\nband shapes (dB re strongest band, third octaves from 50 Hz)");
        for (i, (name, _, _)) in patches.iter().enumerate() {
            let top = results[i].shape.iter().cloned().fold(0.0, f64::max).max(1e-30);
            let row: Vec<String> = results[i].shape.iter().map(|a| format!("{:>3.0}", (20.0 * (a / top).max(1e-3).log10()))).collect();
            println!("{:<26} {}", &name[..name.len().min(26)], row.join(""));
        }
    }
}
