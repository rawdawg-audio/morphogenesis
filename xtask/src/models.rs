//! An offline investigation of two other reaction–diffusion models (ADR
//! 0007): FitzHugh–Nagumo and the Brusselator on the instrument's 64×64
//! torus, looked at for oscillation and travelling waves.
//!
//! **Nothing here is part of the plugin.** The instrument's field is
//! Gray–Scott (TDD §1, §3); this tool exists to answer, with numbers,
//! whether another model would give the sustained motion the owner missed,
//! what it would cost, and what would stand in the way. The two models are
//! integrated with a classical fourth-order Runge–Kutta step (the reference
//! here) and with forward Euler at several steps (the cheap candidate);
//! their states are mapped to the bounded quantity `q` and read by the
//! **production** readouts, so the "what would it sound like" columns come
//! from the same code the instrument uses. Gray–Scott rows run the
//! production solver for comparison.
//!
//! * FitzHugh–Nagumo: `u_t = Du∇²u + u − u³/3 − v + I`,
//!   `v_t = Dv∇²v + ε(u + a − b·v)`, `a = 0.7`, `b = 0.8`.
//! * Brusselator: `u_t = Du∇²u + a − (b + 1)u + u²v`,
//!   `v_t = Dv∇²v + b·u − u²v`.
//!
//! The Laplacian is the five-point one on the unit grid, periodic.

use crate::png::Canvas;
use crate::{parallel, Args, Res};
use mor_core::analysis::fft;
use mor_core::field::seed::patches;
use mor_core::field::{wrap_delta, Chemistry, Field, CELLS, MASK, N};
use mor_core::readout::spectrum::SHELLS;
use mor_core::readout::wavetable::TABLE;
use mor_core::readout::{ReadoutInput, Readouts};
use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Instant;

const SEED: u16 = 2026;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Model {
    Fhn { i: f64, eps: f64, du: f64, dv: f64 },
    Brusselator { a: f64, b: f64, du: f64, dv: f64 },
    GrayScott { f: f64, k: f64 },
}

impl Model {
    fn name(&self) -> String {
        match self {
            Model::Fhn { i, eps, du, dv } => format!("FitzHugh–Nagumo I {i} ε {eps} Du {du} Dv {dv}"),
            Model::Brusselator { a, b, du, dv } => format!("Brusselator a {a} b {b} Du {du} Dv {dv}"),
            Model::GrayScott { f, k } => format!("Gray–Scott F {f} k {k} (production solver)"),
        }
    }

    /// What linear theory says about the uniform state, for the reader.
    fn theory(&self) -> String {
        match *self {
            Model::Fhn { i, eps, .. } => {
                // The fixed point: u − u³/3 − v + I = 0, u + a − b·v = 0.
                let (a, b) = (0.7, 0.8);
                let mut u = -1.0;
                for _ in 0..60 {
                    let g = u - u * u * u / 3.0 - (u + a) / b + i;
                    u -= g / (1.0 - u * u - 1.0 / b);
                }
                let trace = 1.0 - u * u - eps * b;
                format!("rest state u {u:.2}: {}", if trace > 0.0 { "unstable (oscillatory)" } else { "stable (excitable or bistable)" })
            }
            Model::Brusselator { a, b, du, dv } => {
                let hopf = 1.0 + a * a;
                let turing = (1.0 + a * (du / dv).sqrt()).powi(2);
                let mut what = Vec::new();
                if b > hopf {
                    what.push("Hopf");
                }
                if b > turing && dv > du {
                    what.push("Turing");
                }
                format!(
                    "b {b}: Hopf above {hopf:.2}, Turing above {turing:.2} → {}",
                    if what.is_empty() { "stable".to_owned() } else { what.join(" + ") }
                )
            }
            Model::GrayScott { .. } => "see the regime survey".to_owned(),
        }
    }

    /// Model time between two measurements, and the transient left out.
    fn times(&self) -> (f64, f64, f64) {
        // (sample interval, transient, total)
        match self {
            Model::Fhn { .. } => (2.0, 600.0, 1400.0),
            Model::Brusselator { .. } => (0.5, 150.0, 350.0),
            Model::GrayScott { .. } => (60.0, 3600.0, 9000.0),
        }
    }

    fn reference_dt(&self) -> f64 {
        match self {
            Model::Fhn { .. } => 0.05,
            Model::Brusselator { .. } => 0.01,
            Model::GrayScott { .. } => 0.5,
        }
    }
}

#[derive(Clone)]
struct State {
    u: Vec<f64>,
    v: Vec<f64>,
}

#[inline]
fn lap(a: &[f64], x: usize, y: usize) -> f64 {
    let (xm, xp, ym, yp) = ((x + N - 1) & MASK, (x + 1) & MASK, (y + N - 1) & MASK, (y + 1) & MASK);
    a[y * N + xm] + a[y * N + xp] + a[ym * N + x] + a[yp * N + x] - 4.0 * a[y * N + x]
}

/// The right-hand side of `model` at `s`.
fn rhs(model: &Model, s: &State, du_out: &mut [f64], dv_out: &mut [f64]) {
    for y in 0..N {
        for x in 0..N {
            let i = y * N + x;
            let (u, v) = (s.u[i], s.v[i]);
            let (lu, lv) = (lap(&s.u, x, y), lap(&s.v, x, y));
            match *model {
                Model::Fhn { i: drive, eps, du, dv } => {
                    du_out[i] = du * lu + u - u * u * u / 3.0 - v + drive;
                    dv_out[i] = dv * lv + eps * (u + 0.7 - 0.8 * v);
                }
                Model::Brusselator { a, b, du, dv } => {
                    du_out[i] = du * lu + a - (b + 1.0) * u + u * u * v;
                    dv_out[i] = dv * lv + b * u - u * u * v;
                }
                Model::GrayScott { .. } => unreachable!("Gray–Scott runs the production solver"),
            }
        }
    }
}

struct Scratch {
    k: [(Vec<f64>, Vec<f64>); 4],
    tmp: State,
}

impl Scratch {
    fn new() -> Scratch {
        let z = || (vec![0.0; CELLS], vec![0.0; CELLS]);
        Scratch { k: [z(), z(), z(), z()], tmp: State { u: vec![0.0; CELLS], v: vec![0.0; CELLS] } }
    }
}

fn euler(model: &Model, s: &mut State, dt: f64, w: &mut Scratch) {
    let (ku, kv) = (&mut w.k[0].0, &mut w.k[0].1);
    rhs(model, s, ku, kv);
    for i in 0..CELLS {
        s.u[i] += dt * ku[i];
        s.v[i] += dt * kv[i];
    }
}

fn rk4(model: &Model, s: &mut State, dt: f64, w: &mut Scratch) {
    let stage = |w: &mut Scratch, from: usize, h: f64, s: &State| {
        for i in 0..CELLS {
            w.tmp.u[i] = s.u[i] + h * w.k[from].0[i];
            w.tmp.v[i] = s.v[i] + h * w.k[from].1[i];
        }
    };
    {
        let (a, b) = w.k.split_at_mut(1);
        let _ = b;
        rhs(model, s, &mut a[0].0, &mut a[0].1);
    }
    for n in 1..4 {
        let h = if n == 3 { dt } else { 0.5 * dt };
        stage(w, n - 1, h, s);
        let tmp = w.tmp.clone();
        rhs(model, &tmp, &mut w.k[n].0, &mut w.k[n].1);
    }
    for i in 0..CELLS {
        s.u[i] += dt / 6.0 * (w.k[0].0[i] + 2.0 * w.k[1].0[i] + 2.0 * w.k[2].0[i] + w.k[3].0[i]);
        s.v[i] += dt / 6.0 * (w.k[0].1[i] + 2.0 * w.k[1].1[i] + 2.0 * w.k[2].1[i] + w.k[3].1[i]);
    }
}

/// The uniform state perturbed in the six patches of the instrument's seed
/// law. For the two models each patch raises `u`, and a second patch of the
/// same size, displaced by its radius, raises `v`: a wave that starts there
/// is broken on one side, which is what lets spirals form.
fn initial(model: &Model) -> State {
    let (u0, v0, du, dv) = match *model {
        Model::Fhn { i, .. } => {
            let (a, b) = (0.7, 0.8);
            let mut u = -1.0;
            for _ in 0..60 {
                let g = u - u * u * u / 3.0 - (u + a) / b + i;
                u -= g / (1.0 - u * u - 1.0 / b);
            }
            (u, (u + a) / b, 2.5, 1.2)
        }
        Model::Brusselator { a, b, .. } => (a, b / a, 0.5 * a, 0.5 * b / a),
        Model::GrayScott { .. } => unreachable!(),
    };
    let mut s = State { u: vec![u0; CELLS], v: vec![v0; CELLS] };
    for p in patches(SEED) {
        for y in 0..N {
            for x in 0..N {
                let bump = |cx: f64, cy: f64| {
                    let d = wrap_delta(x as f64 - cx).hypot(wrap_delta(y as f64 - cy));
                    if d < p.radius {
                        0.5 * (1.0 + (std::f64::consts::PI * d / p.radius).cos())
                    } else {
                        0.0
                    }
                };
                s.u[y * N + x] += du * bump(p.x, p.y);
                s.v[y * N + x] += dv * bump(p.x + p.radius, p.y);
            }
        }
    }
    s
}

/// The bounded quantity the readouts would be given: FitzHugh–Nagumo's `u`
/// lies in about ±2.1, the Brusselator's `u` is positive.
fn q_of(model: &Model, u: f64) -> f64 {
    match *model {
        Model::Fhn { .. } => (u / 2.2).clamp(-1.0, 1.0),
        Model::Brusselator { a, .. } => 2.0 * u.max(0.0) / (u.max(0.0) + 2.0 * a) - 1.0,
        Model::GrayScott { .. } => unreachable!(),
    }
}

/// One measurement of a field through the production readouts.
struct Reading {
    q: Vec<f64>,
    scan_rms: f64,
    /// Unit-energy magnitudes of harmonics 1…64 of the Scan waveform, and of the 45 shells.
    scan_shape: Vec<f64>,
    shell_shape: Vec<f64>,
    mean: f64,
    std: f64,
}

fn unit(v: &[f64]) -> Vec<f64> {
    let e: f64 = v.iter().map(|x| x * x).sum::<f64>().sqrt();
    v.iter().map(|x| if e > 0.0 { x / e } else { 0.0 }).collect()
}

fn dist(a: &[f64], b: &[f64]) -> f64 {
    a.iter().zip(b).map(|(x, y)| (x - y) * (x - y)).sum::<f64>().sqrt()
}

fn read(readouts: &mut Readouts, field: &Field) -> Reading {
    // Field Blend 0 reads q = 1 − 2u: see `to_field`.
    let input = ReadoutInput { blend: 0.0, width: 0.0, tilt: 0.0, ..ReadoutInput::default() };
    readouts.prepare(field, &input);
    let m = readouts.measured();
    let samples = &m.scan_samples[0];
    let (mut re, mut im) = (samples.to_vec(), vec![0.0; TABLE]);
    fft(&mut re, &mut im);
    let magnitudes: Vec<f64> = (1..=64).map(|n| re[n].hypot(im[n]) / TABLE as f64).collect();
    let q = readouts.q().to_vec();
    let mean = q.iter().sum::<f64>() / CELLS as f64;
    Reading {
        scan_rms: (samples.iter().map(|s| s * s).sum::<f64>() / TABLE as f64).sqrt(),
        scan_shape: unit(&magnitudes),
        shell_shape: unit(&(1..=SHELLS).map(|n| m.shells.total[n].sqrt()).collect::<Vec<f64>>()),
        std: (q.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / CELLS as f64).sqrt(),
        mean,
        q,
    }
}

/// A production field whose Blend-0 reading is `q`: `u = (1 − q)/2`, `v = 0`.
fn to_field(field: &mut Field, model: &Model, s: &State) {
    let u: Vec<f64> = s.u.iter().map(|x| 0.5 * (1.0 - q_of(model, *x))).collect();
    field.set_cells(&u, &vec![0.0; CELLS]);
}

#[derive(Clone, Debug, Default)]
struct Row {
    name: String,
    theory: String,
    /// The run stayed finite.
    finite: bool,
    range_u: (f64, f64),
    range_v: (f64, f64),
    /// Mean contrast of `q` over the measured stretch, and how much it swings.
    contrast: f64,
    contrast_swing: f64,
    /// Swing of the spatial mean of `q`: a field that oscillates as a whole.
    bulk_swing: f64,
    /// RMS change of `q` between two measurements, over its contrast.
    drift: f64,
    /// Period of the strongest oscillation at one cell, in model time (0: none found).
    period: f64,
    scan_rms: f64,
    /// Mean distance between the Scan harmonic shapes, and the shell shapes, of two successive measurements.
    scan_flux: f64,
    shell_flux: f64,
    /// The interval between measurements, model time.
    interval: f64,
    label: &'static str,
    /// Wall time per substep of the whole grid, nanoseconds per cell.
    ns_per_cell: f64,
}

fn period_of(series: &[f64], interval: f64) -> f64 {
    let n = series.len();
    let mean = series.iter().sum::<f64>() / n as f64;
    let var: f64 = series.iter().map(|x| (x - mean) * (x - mean)).sum();
    if var < 1e-12 {
        return 0.0;
    }
    // The first maximum of the autocorrelation after its first negative value.
    let corr = |lag: usize| (0..n - lag).map(|i| (series[i] - mean) * (series[i + lag] - mean)).sum::<f64>() / var;
    let mut lag = 1;
    while lag < n / 2 && corr(lag) > 0.0 {
        lag += 1;
    }
    let mut best = (0.0, 0);
    for l in lag..n / 2 {
        let c = corr(l);
        if c > best.0 {
            best = (c, l);
        }
    }
    if best.0 > 0.3 {
        best.1 as f64 * interval
    } else {
        0.0
    }
}

fn classify(r: &Row) -> &'static str {
    if !r.finite {
        "blew up"
    } else if r.contrast < 1e-3 {
        if r.bulk_swing > 1e-3 {
            "uniform oscillation (no pattern: silent in Scan and Spectrum)"
        } else {
            "uniform and still"
        }
    } else if r.drift < 0.02 {
        "still pattern"
    } else if r.contrast_swing > 0.25 * r.contrast {
        "pattern that swells and fades"
    } else {
        "moving pattern"
    }
}

/// Runs `model` and measures it. `euler_dt`: integrate with forward Euler
/// at that step instead of the reference.
fn run_model(model: &Model, euler_dt: Option<f64>, pictures: Option<&mut Vec<(f64, Vec<f64>)>>) -> Row {
    let (interval, transient, total) = model.times();
    let mut row = Row { name: model.name(), theory: model.theory(), interval, finite: true, ..Row::default() };
    let mut readouts = Readouts::new(48_000.0);
    let mut field = Field::new(SEED);
    let mut readings: Vec<Reading> = Vec::new();
    let mut probe: Vec<f64> = Vec::new();
    let mut pictures = pictures;
    let wanted = [0.25, 0.5, 0.75, 1.0].map(|f| transient + f * (total - transient));
    let mut next_picture = 0;
    let started = Instant::now();
    let mut substeps = 0u64;
    match *model {
        Model::GrayScott { f, k } => {
            let chemistry = Chemistry::new(f, k, 0.16, 0.5);
            let per = (interval / 0.5) as usize;
            let mut t = 0.0;
            while t < total {
                for _ in 0..per {
                    if field.step(&chemistry).is_err() {
                        row.finite = false;
                    }
                    substeps += 1;
                }
                t += interval;
                if t >= transient {
                    let mut blend0 = Field::new(SEED);
                    // Read the product through the same Blend-0 path as the others: q = 2·activity − 1.
                    let u: Vec<f64> = field.v().iter().map(|v| 1.0 - v / (v + 0.25)).collect();
                    blend0.set_cells(&u, &vec![0.0; CELLS]);
                    let r = read(&mut readouts, &blend0);
                    probe.push(r.q[20 * N + 20]);
                    if let Some(p) = pictures.as_deref_mut() {
                        if next_picture < 4 && t >= wanted[next_picture] {
                            p.push((t, r.q.clone()));
                            next_picture += 1;
                        }
                    }
                    readings.push(r);
                }
            }
            row.range_u = (field.u().iter().cloned().fold(f64::MAX, f64::min), field.u().iter().cloned().fold(f64::MIN, f64::max));
            row.range_v = (field.v().iter().cloned().fold(f64::MAX, f64::min), field.v().iter().cloned().fold(f64::MIN, f64::max));
        }
        _ => {
            let dt = euler_dt.unwrap_or(model.reference_dt());
            let per = (interval / dt).round() as usize;
            let mut s = initial(model);
            let mut w = Scratch::new();
            let (mut lo_u, mut hi_u, mut lo_v, mut hi_v) = (f64::MAX, f64::MIN, f64::MAX, f64::MIN);
            let mut t = 0.0;
            'run: while t < total {
                for _ in 0..per {
                    if euler_dt.is_some() {
                        euler(model, &mut s, dt, &mut w);
                    } else {
                        rk4(model, &mut s, dt, &mut w);
                    }
                    substeps += 1;
                }
                t += interval;
                for i in 0..CELLS {
                    if !(s.u[i].is_finite() && s.v[i].is_finite() && s.u[i].abs() < 1e6) {
                        row.finite = false;
                        break 'run;
                    }
                    lo_u = lo_u.min(s.u[i]);
                    hi_u = hi_u.max(s.u[i]);
                    lo_v = lo_v.min(s.v[i]);
                    hi_v = hi_v.max(s.v[i]);
                }
                if t >= transient {
                    to_field(&mut field, model, &s);
                    let r = read(&mut readouts, &field);
                    probe.push(r.q[20 * N + 20]);
                    if let Some(p) = pictures.as_deref_mut() {
                        if next_picture < 4 && t >= wanted[next_picture] {
                            p.push((t, r.q.clone()));
                            next_picture += 1;
                        }
                    }
                    readings.push(r);
                }
            }
            row.range_u = (lo_u, hi_u);
            row.range_v = (lo_v, hi_v);
        }
    }
    row.ns_per_cell = started.elapsed().as_nanos() as f64 / (substeps.max(1) as f64 * CELLS as f64);
    if !row.finite || readings.len() < 8 {
        row.label = classify(&row);
        return row;
    }
    let n = readings.len() as f64;
    let spread = |v: Vec<f64>| -> (f64, f64) {
        let mean = v.iter().sum::<f64>() / v.len() as f64;
        (mean, (v.iter().map(|x| (x - mean) * (x - mean)).sum::<f64>() / v.len() as f64).sqrt())
    };
    let (contrast, contrast_sd) = spread(readings.iter().map(|r| r.std).collect());
    row.contrast = contrast;
    row.contrast_swing = contrast_sd;
    row.bulk_swing = spread(readings.iter().map(|r| r.mean).collect()).1;
    row.scan_rms = readings.iter().map(|r| r.scan_rms).sum::<f64>() / n;
    let pairs = readings.windows(2);
    let count = (readings.len() - 1) as f64;
    let (mut drift, mut scan, mut shell) = (0.0, 0.0, 0.0);
    for w in pairs {
        drift += (w[0].q.iter().zip(&w[1].q).map(|(a, b)| (a - b) * (a - b)).sum::<f64>() / CELLS as f64).sqrt();
        scan += dist(&w[0].scan_shape, &w[1].scan_shape);
        shell += dist(&w[0].shell_shape, &w[1].shell_shape);
    }
    row.drift = if contrast > 0.0 { drift / count / contrast } else { 0.0 };
    row.scan_flux = scan / count;
    row.shell_flux = shell / count;
    row.period = period_of(&probe, interval);
    row.label = classify(&row);
    row
}

fn table(out: &mut String, rows: &[Row]) {
    out.push_str(
        "| Model and parameters | Uniform state (linear theory) | Measured | Contrast of q (swing) | Whole-field swing | Change per interval / contrast | Period at one cell | Scan RMS | Scan flux | Shell flux | u range | v range |\n|---|---|---|---:|---:|---:|---:|---:|---:|---:|---|---|\n",
    );
    for r in rows {
        if !r.finite {
            let _ = writeln!(out, "| {} | {} | **blew up** | | | | | | | | | |", r.name, r.theory);
            continue;
        }
        let period = if r.period > 0.0 { format!("{:.1}", r.period) } else { "none".to_owned() };
        let _ = writeln!(
            out,
            "| {} | {} | {} | {:.3} ({:.3}) | {:.3} | {:.3} per {} | {period} | {:.3} | {:.3} | {:.3} | {:.2} … {:.2} | {:.2} … {:.2} |",
            r.name,
            r.theory,
            r.label,
            r.contrast,
            r.contrast_swing,
            r.bulk_swing,
            r.drift,
            r.interval,
            r.scan_rms,
            r.scan_flux,
            r.shell_flux,
            r.range_u.0,
            r.range_u.1,
            r.range_v.0,
            r.range_v.1
        );
    }
}

pub fn run(args: &Args) -> Res<()> {
    let out_dir = PathBuf::from(args.get("--out").unwrap_or("artifacts/models"));
    std::fs::create_dir_all(&out_dir)?;
    let started = Instant::now();

    let mut fhn = Vec::new();
    for i in [0.0, 0.33, 0.5] {
        for eps in [0.02, 0.08, 0.3] {
            for (du, dv) in [(0.2, 0.0), (0.2, 0.2), (0.05, 0.4)] {
                fhn.push(Model::Fhn { i, eps, du, dv });
            }
        }
    }
    let mut brusselator = Vec::new();
    for (a, bs) in [(1.0, [1.7, 2.3, 3.0]), (2.0, [4.0, 5.3, 6.5])] {
        for b in bs {
            for (du, dv) in [(0.1, 0.1), (0.05, 0.4), (0.02, 0.4)] {
                brusselator.push(Model::Brusselator { a, b, du, dv });
            }
        }
    }
    let gray_scott = [
        Model::GrayScott { f: 0.035, k: 0.060 },
        Model::GrayScott { f: 0.030, k: 0.057 },
        Model::GrayScott { f: 0.038, k: 0.062 },
        Model::GrayScott { f: 0.018, k: 0.051 },
        Model::GrayScott { f: 0.022, k: 0.0475 },
    ];
    let all: Vec<Model> = gray_scott.iter().chain(fhn.iter()).chain(brusselator.iter()).copied().collect();
    let rows = parallel(&all, |m| run_model(m, None, None));
    let (gs_rows, rest) = rows.split_at(gray_scott.len());
    let (fhn_rows, bru_rows) = rest.split_at(fhn.len());

    // The cheap integrator: forward Euler at growing steps, on the moving regimes found above.
    let moving = |rows: &[Row], models: &[Model]| -> Vec<Model> {
        let mut picked: Vec<(f64, Model)> = rows
            .iter()
            .zip(models)
            .filter(|(r, _)| r.finite && r.contrast > 0.02 && r.drift > 0.05)
            .map(|(r, m)| (r.scan_flux, *m))
            .collect();
        picked.sort_by(|a, b| b.0.total_cmp(&a.0));
        picked.into_iter().take(3).map(|p| p.1).collect()
    };
    let candidates: Vec<Model> = moving(fhn_rows, &fhn).into_iter().chain(moving(bru_rows, &brusselator)).collect();
    let steps = [0.02, 0.05, 0.1, 0.2, 0.5, 1.0];
    let jobs: Vec<(Model, f64)> = candidates.iter().flat_map(|m| steps.iter().map(move |dt| (*m, *dt))).collect();
    let euler_rows = parallel(&jobs, |(m, dt)| run_model(m, Some(*dt), None));

    // Pictures of the candidates and of two Gray–Scott rows.
    let shown: Vec<Model> = [gray_scott[0], gray_scott[3]].into_iter().chain(candidates.iter().copied()).collect();
    let pictures = parallel(&shown, |m| {
        let mut p = Vec::new();
        run_model(m, None, Some(&mut p));
        p
    });
    let scale = 3;
    let mut canvas = Canvas::new(4 * (N * scale + 8) + 8, shown.len() * (N * scale + 22) + 8);
    for (row, frames) in pictures.iter().enumerate() {
        let y = 8 + row * (N * scale + 22);
        canvas.text(8, y, &format!("{}", row + 1), 1);
        for (col, (t, q)) in frames.iter().enumerate() {
            let x = 8 + col * (N * scale + 8);
            canvas.field(x, y + 8, q, (-1.0, 1.0), scale);
            canvas.text(x, y + 10 + N * scale, &format!("T {t:.0}"), 1);
        }
    }
    canvas.write(&out_dir.join("models.png"))?;

    let mut md = String::new();
    let _ = writeln!(
        md,
        "# Two other models on the instrument's grid\n\nGenerated by `cargo xtask models --out {}` in {} s. **Offline; nothing here is in the plugin.** Seed {SEED}, 64×64 periodic grid,\nfive-point Laplacian. FitzHugh–Nagumo and the Brusselator are integrated with classical RK4 (step 0.05 and 0.01);\nGray–Scott rows run the production solver. Every field is read by the production readouts with Field Blend 0,\nStereo Width 0 and Spectral Tilt 0 (FitzHugh–Nagumo: q = clamp(u/2.2); Brusselator: q = 2u/(u + 2a) − 1;\nGray–Scott: q = 2·v/(v + ¼) − 1). Measured after a transient, at fixed intervals of model time.\n\n*Contrast*: standard deviation of q over the field (and how much it swings in time). *Whole-field swing*: standard\ndeviation in time of the mean of q. *Change*: RMS over the cells of the difference between two successive\nmeasurements, over the contrast. *Scan flux*, *Shell flux*: distance between the unit-energy harmonic shapes of two\nsuccessive measurements of the Scan waveform (default circle) and of the 45 shell amplitudes (0 identical, 1.41\nnothing in common). The intervals differ per model (their time scales differ): compare the labels and the periods,\nnot the raw flux across models.\n\nThese are measurements of finite runs from one seed. Nobody has listened to anything here.\n",
        out_dir.display(),
        started.elapsed().as_secs()
    );
    md.push_str("## Gray–Scott (the instrument), for comparison\n\n");
    table(&mut md, gs_rows);
    md.push_str("\n## FitzHugh–Nagumo\n\n");
    table(&mut md, fhn_rows);
    md.push_str("\n## Brusselator\n\n");
    table(&mut md, bru_rows);
    md.push_str("\n## Forward Euler on the moving regimes: the largest usable step\n\nThe same runs with forward Euler. A step is usable while the run stays finite and its contrast and period stay\nclose to the reference's. Cost is wall time per cell and substep on this machine (the Gray–Scott rows above ran the\nproduction split step).\n\n| Model and parameters | Step | Result | Contrast | Period | Change / contrast | ns per cell and substep |\n|---|---:|---|---:|---:|---:|---:|\n");
    for ((model, dt), r) in jobs.iter().zip(&euler_rows) {
        let period = if r.period > 0.0 { format!("{:.1}", r.period) } else { "none".to_owned() };
        if r.finite {
            let _ = writeln!(
                md,
                "| {} | {dt} | {} | {:.3} | {period} | {:.3} | {:.1} |",
                model.name(),
                r.label,
                r.contrast,
                r.drift,
                r.ns_per_cell
            );
        } else {
            let _ = writeln!(md, "| {} | {dt} | **blew up** | | | | |", model.name());
        }
    }
    let _ = writeln!(
        md,
        "\nCost of the production Gray–Scott substep in the same runs: {:.1} ns per cell (mean of the rows above). The runs\nshare the machine's cores, so the costs are an order of magnitude, not a benchmark.\n\nPictures (q, four times after the transient, one row per model): `models.png`.\n",
        gs_rows.iter().map(|r| r.ns_per_cell).sum::<f64>() / gs_rows.len() as f64
    );
    for (row, model) in shown.iter().enumerate() {
        let _ = writeln!(md, "{}. {}", row + 1, model.name());
    }
    std::fs::write(out_dir.join("models.md"), &md)?;
    println!(
        "models: {} runs in {} s; wrote {} and {}",
        rows.len() + euler_rows.len() + shown.len(),
        started.elapsed().as_secs(),
        out_dir.join("models.md").display(),
        out_dir.join("models.png").display()
    );
    Ok(())
}
