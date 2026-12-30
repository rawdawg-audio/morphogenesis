//! Three isolated, offline experiments in which the dynamics of a
//! reaction–diffusion system are the sound (owner's direction after the
//! third listening, 2026-12-30; ADR 0008).
//!
//! **Nothing here is part of the plugin and nothing here is real time.**
//! No table oscillator, no pitch anchor, no LFO, no free-running
//! oscillator: every sample below is either the state of a simulated
//! medium or a passive resonator that the medium struck.
//!
//! 1. `time`: **accelerated temporal sonification.** The medium is stepped
//!    fast enough for its own evolution to be audio; the output is its
//!    state at two fixed places. A key sets how fast time runs (a medium
//!    that oscillates by itself is clocked so that its own period is the
//!    key's); releasing the key stops time, and stopped time is silence.
//! 2. `events`: **event-driven resonator excitation.** The medium runs at
//!    a moderate rate. Whenever a front passes a cell (its activity crosses
//!    a threshold), a passive bank of resonators tuned to the held key is
//!    struck there: how hard is how fast the cell changed, which harmonics
//!    is where the cell is (as plucking a string at that point), left or
//!    right is where it is across the field.
//! 3. `coupled`: **a membrane coupled to the medium.** A wave equation on
//!    the same 64×64 torus, tuned by the key, is pushed by the medium cell
//!    by cell; the membrane's displacement in turn stimulates the medium.
//!    An excitable medium then behaves as a distributed reed: nothing
//!    sounds until the membrane is plucked, and what sustains the sound is
//!    the reaction firing in step with the waves.
//!
//! Each experiment is rendered for 60 s with one or more systems
//! (Gray–Scott through the production solver, FitzHugh–Nagumo and the
//! Brusselator through a plain Euler step) and once more as a **control**
//! with the medium frozen after the first note. Files are scaled to a
//! common level (−20 dBFS RMS of the evolving render; the control gets the
//! same gain as its partner, so their levels compare).

use crate::{parallel, write_wav, Args, Res};
use mor_core::analysis::{self, Stereo};
use mor_core::engine::key_hz;
use mor_core::field::injection::key_position;
use mor_core::field::seed::patches;
use mor_core::field::{wrap_delta, Chemistry, Field, CELLS, MASK, N};
use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;
use std::path::PathBuf;

const FS: f64 = 48_000.0;
const SEED: u16 = 2026;
const SECONDS: f64 = 60.0;
/// The phrase every render plays: (start, end, key). Between notes nothing is held.
const NOTES: [(f64, f64, u8); 4] = [(0.5, 14.0, 45), (15.0, 29.0, 52), (30.0, 44.0, 57), (45.0, 57.0, 45)];

#[derive(Clone, Copy, Debug, PartialEq)]
enum System {
    /// Gray–Scott, the production solver, step ½.
    GrayScott { feed: f64, kill: f64 },
    /// FitzHugh–Nagumo, Euler step 0.2: `u' = D∇²u + u − u³/3 − v + I`, `v' = ε(u + 0.7 − 0.8v)`.
    Fhn { i: f64, eps: f64 },
    /// Brusselator, Euler step 0.02: `u' = D∇²u + a − (b + 1)u + u²v`, `v' = D∇²v + bu − u²v`.
    Brusselator { a: f64, b: f64 },
    /// Complex Ginzburg–Landau, Euler step 0.02: `A' = A + (1 + ib)∇²A − (1 + ic)|A|²A`. Every cell oscillates;
    /// with `1 + bc < 0` the uniform oscillation is unstable and the field never synchronises.
    GinzburgLandau { b: f64, c: f64 },
}

impl System {
    fn name(&self) -> &'static str {
        match self {
            System::GrayScott { feed, .. } if *feed < 0.02 => "gray-scott-restless",
            System::GrayScott { .. } => "gray-scott-growing",
            System::Fhn { i, .. } if *i > 0.25 => "fitzhugh-nagumo-oscillating",
            System::Fhn { .. } => "fitzhugh-nagumo-excitable",
            System::Brusselator { .. } => "brusselator",
            System::GinzburgLandau { c, .. } if c.abs() > 1.0 => "ginzburg-landau-turbulent",
            System::GinzburgLandau { .. } => "ginzburg-landau-gentle",
        }
    }
}

const GS_RESTLESS: System = System::GrayScott { feed: 0.018, kill: 0.047 };
const GS_GROWING: System = System::GrayScott { feed: 0.030, kill: 0.057 };
const FHN_OSCILLATING: System = System::Fhn { i: 0.5, eps: 0.3 };
const FHN_EXCITABLE: System = System::Fhn { i: 0.0, eps: 0.08 };
const BRUSSELATOR: System = System::Brusselator { a: 2.0, b: 6.5 };
const GL_TURBULENT: System = System::GinzburgLandau { b: 2.0, c: -1.2 };
const GL_GENTLE: System = System::GinzburgLandau { b: 2.0, c: -0.7 };

/// A simulated medium on the 64×64 torus.
struct Medium {
    system: System,
    field: Field,
    u: Vec<f64>,
    v: Vec<f64>,
    du: Vec<f64>,
    dv: Vec<f64>,
    /// An outside stimulus per cell, added to FitzHugh–Nagumo's `I` (the membrane's push).
    stimulus: Vec<f64>,
    rest: f64,
}

#[inline]
fn lap(a: &[f64], x: usize, y: usize) -> f64 {
    let (xm, xp, ym, yp) = ((x + N - 1) & MASK, (x + 1) & MASK, (y + N - 1) & MASK, (y + 1) & MASK);
    a[y * N + xm] + a[y * N + xp] + a[ym * N + x] + a[yp * N + x] - 4.0 * a[y * N + x]
}

fn bump(x: usize, y: usize, cx: f64, cy: f64, radius: f64) -> f64 {
    let d = wrap_delta(x as f64 - cx).hypot(wrap_delta(y as f64 - cy));
    if d < radius {
        0.5 * (1.0 + (PI * d / radius).cos())
    } else {
        0.0
    }
}

impl Medium {
    fn new(system: System) -> Medium {
        let mut m = Medium {
            system,
            field: Field::new(SEED),
            u: vec![0.0; CELLS],
            v: vec![0.0; CELLS],
            du: vec![0.0; CELLS],
            dv: vec![0.0; CELLS],
            stimulus: vec![0.0; CELLS],
            rest: 0.0,
        };
        let (u0, v0, pu, pv) = match system {
            System::GrayScott { .. } => return m,
            System::Fhn { i, .. } => {
                let mut u = -1.0;
                for _ in 0..60 {
                    let g = u - u * u * u / 3.0 - (u + 0.7) / 0.8 + i;
                    u -= g / (1.0 - u * u - 1.0 / 0.8);
                }
                (u, (u + 0.7) / 0.8, 2.5, 1.2)
            }
            System::Brusselator { a, b } => (a, b / a, 0.5 * a, 0.5 * b / a),
            System::GinzburgLandau { .. } => (0.0, 0.0, 0.5, 0.5),
        };
        m.rest = u0;
        m.u.fill(u0);
        m.v.fill(v0);
        // The instrument's six seed patches, with the second species displaced: broken fronts, so waves can curl.
        for p in patches(SEED) {
            for y in 0..N {
                for x in 0..N {
                    m.u[y * N + x] += pu * bump(x, y, p.x, p.y, p.radius);
                    m.v[y * N + x] += pv * bump(x, y, p.x + p.radius, p.y, p.radius);
                }
            }
        }
        m
    }

    fn step(&mut self) {
        match self.system {
            System::GrayScott { feed, kill } => {
                self.field.step(&Chemistry::new(feed, kill, 0.16, 0.5)).expect("the solver stays inside its envelope");
            }
            System::Fhn { i, eps } => {
                for y in 0..N {
                    for x in 0..N {
                        let c = y * N + x;
                        let (u, v) = (self.u[c], self.v[c]);
                        self.du[c] = 0.2 * lap(&self.u, x, y) + u - u * u * u / 3.0 - v + i + self.stimulus[c];
                        self.dv[c] = eps * (u + 0.7 - 0.8 * v);
                    }
                }
                for c in 0..CELLS {
                    self.u[c] += 0.2 * self.du[c];
                    self.v[c] += 0.2 * self.dv[c];
                }
            }
            System::Brusselator { a, b } => {
                for y in 0..N {
                    for x in 0..N {
                        let c = y * N + x;
                        let (u, v) = (self.u[c], self.v[c]);
                        self.du[c] = 0.1 * lap(&self.u, x, y) + a - (b + 1.0) * u + u * u * v;
                        self.dv[c] = 0.1 * lap(&self.v, x, y) + b * u - u * u * v;
                    }
                }
                for c in 0..CELLS {
                    self.u[c] += 0.02 * self.du[c];
                    self.v[c] += 0.02 * self.dv[c];
                }
            }
            System::GinzburgLandau { b, c } => {
                for y in 0..N {
                    for x in 0..N {
                        let i = y * N + x;
                        let (re, im) = (self.u[i], self.v[i]);
                        let (lr, li) = (lap(&self.u, x, y), lap(&self.v, x, y));
                        let m2 = re * re + im * im;
                        self.du[i] = re + (lr - b * li) - m2 * (re - c * im) + self.stimulus[i];
                        self.dv[i] = im + (li + b * lr) - m2 * (im + c * re);
                    }
                }
                for i in 0..CELLS {
                    self.u[i] += 0.02 * self.du[i];
                    self.v[i] += 0.02 * self.dv[i];
                }
            }
        }
    }

    /// What is listened to at cell `c`: Gray–Scott's product, the activator of the other two.
    #[inline]
    fn value(&self, c: usize) -> f64 {
        match self.system {
            System::GrayScott { .. } => self.field.v()[c],
            _ => self.u[c],
        }
    }

    /// The same as a number in `0 … 1`.
    #[inline]
    fn activity(&self, c: usize) -> f64 {
        match self.system {
            System::GrayScott { .. } => {
                let v = self.field.v()[c];
                v / (v + 0.25)
            }
            System::Fhn { .. } => ((self.u[c] + 2.0) / 4.0).clamp(0.0, 1.0),
            System::Brusselator { a, .. } => {
                let u = self.u[c].max(0.0);
                u / (u + a)
            }
            System::GinzburgLandau { .. } => ((self.u[c] + 1.2) / 2.4).clamp(0.0, 1.0),
        }
    }

    /// A note-on: the medium is disturbed at the key's place.
    fn disturb(&mut self, key: u8) {
        let (cx, cy) = key_position(key);
        match self.system {
            System::GrayScott { .. } => {
                self.field.inject_at(cx, cy, 1.0, 0.8, 5, 0);
                self.field.apply_pending();
            }
            System::Fhn { .. } => {
                for y in 0..N {
                    for x in 0..N {
                        self.u[y * N + x] += 2.5 * bump(x, y, cx, cy, 5.0);
                    }
                }
            }
            System::Brusselator { a, .. } => {
                for y in 0..N {
                    for x in 0..N {
                        self.u[y * N + x] += a * bump(x, y, cx, cy, 5.0);
                    }
                }
            }
            System::GinzburgLandau { .. } => {
                // The oscillation is knocked out around the key's place: a hole the surroundings grow back into.
                for y in 0..N {
                    for x in 0..N {
                        let keep = 1.0 - bump(x, y, cx, cy, 5.0);
                        self.u[y * N + x] *= keep;
                        self.v[y * N + x] *= keep;
                    }
                }
            }
        }
    }
}

/// A 2×2 patch of the medium at `(x, y)`.
fn patch(m: &Medium, x: usize, y: usize) -> f64 {
    0.25 * (m.value(y * N + x) + m.value(y * N + (x + 1) % N) + m.value(((y + 1) % N) * N + x) + m.value(((y + 1) % N) * N + (x + 1) % N))
}

/// Removes the mean: a one-pole high-pass at 25 Hz.
#[derive(Default)]
struct Block {
    x: f64,
    y: f64,
}

impl Block {
    fn next(&mut self, x: f64) -> f64 {
        self.y = (1.0 - TAU * 25.0 / FS) * (self.y + x - self.x);
        self.x = x;
        self.y
    }
}

/// The key held at second `t`, and whether it starts on this very sample.
fn held(n: usize) -> Option<(u8, bool)> {
    let t = n as f64 / FS;
    NOTES.iter().find(|(a, b, _)| t >= *a && t < *b).map(|(a, _, key)| (*key, n == (*a * FS) as usize))
}

/// Steps of the medium in one cycle of its own oscillation at the first
/// pickup, measured over a warm-up (autocorrelation); `None` if it has none.
fn own_period(system: System) -> Option<f64> {
    let mut m = Medium::new(system);
    let series: Vec<f64> = (0..6000)
        .map(|_| {
            m.step();
            patch(&m, 16, 16)
        })
        .collect();
    let tail = &series[2000..];
    let mean = tail.iter().sum::<f64>() / tail.len() as f64;
    let x: Vec<f64> = tail.iter().map(|v| v - mean).collect();
    let energy: f64 = x.iter().map(|v| v * v).sum();
    if energy < 1e-9 {
        return None;
    }
    let corr = |lag: usize| x[..x.len() - lag].iter().zip(&x[lag..]).map(|(a, b)| a * b).sum::<f64>() / energy;
    // The first maximum after the first zero crossing.
    let mut lag = 1;
    while lag < 1500 && corr(lag) > 0.0 {
        lag += 1;
    }
    let best = (lag..1500).max_by(|a, b| corr(*a).total_cmp(&corr(*b)))?;
    (corr(best) > 0.3).then_some(best as f64)
}

/// Experiment 1: the medium's own evolution, fast enough to be heard.
fn time(system: System, frozen: bool) -> (Vec<f64>, Vec<f64>, String) {
    let frames = (SECONDS * FS) as usize;
    let mut m = Medium::new(system);
    let period = own_period(system);
    // A medium with a period of its own is clocked so that the period is the key's; one without (Gray–Scott) runs
    // 48 000 steps a second on A2 and in proportion on other keys.
    let steps_per_cycle = period.unwrap_or(48_000.0 / 110.0);
    let note = match period {
        Some(p) => format!("its own period is {p:.0} steps: clocked at {p:.0} steps per cycle of the key"),
        None => "no period of its own: 48 000 steps a second on A2".to_owned(),
    };
    let (mut l, mut r) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    let (mut hl, mut hr) = (Block::default(), Block::default());
    let (mut credit, mut before, mut now) = (0.0, (patch(&m, 16, 16), patch(&m, 44, 38)), (patch(&m, 16, 16), patch(&m, 44, 38)));
    let mut played = false;
    for n in 0..frames {
        if let Some((key, starts)) = held(n) {
            if starts && !(frozen && played) {
                m.disturb(key);
            }
            // The control keeps its clock stopped after the first note has begun.
            if !(frozen && played) {
                credit += key_hz(key as f64) * steps_per_cycle / FS;
                while credit >= 1.0 {
                    m.step();
                    credit -= 1.0;
                    before = now;
                    now = (patch(&m, 16, 16), patch(&m, 44, 38));
                }
            }
            if n as f64 / FS > NOTES[0].0 + 0.05 {
                played = true;
            }
        }
        // Between two steps the pickups are read on the line between them.
        l.push(hl.next(before.0 + credit * (now.0 - before.0)));
        r.push(hr.next(before.1 + credit * (now.1 - before.1)));
    }
    (l, r, note)
}

/// A passive bank of resonators at the harmonics of one key: it sounds only when it is struck.
struct Bank {
    key: u8,
    rot: Vec<(f64, f64)>,
    decay: Vec<f64>,
    left: Vec<(f64, f64)>,
    right: Vec<(f64, f64)>,
}

impl Bank {
    fn new(key: u8) -> Bank {
        let f0 = key_hz(key as f64);
        let modes = ((0.4 * FS / f0) as usize).min(40);
        Bank {
            key,
            rot: (1..=modes).map(|h| ((TAU * h as f64 * f0 / FS).cos(), (TAU * h as f64 * f0 / FS).sin())).collect(),
            // 1.5 s for the fundamental, shorter for the higher modes, as on a string.
            decay: (1..=modes).map(|h| (-1.0 / (1.5 / (1.0 + 0.08 * h as f64) * FS)).exp()).collect(),
            left: vec![(0.0, 0.0); modes],
            right: vec![(0.0, 0.0); modes],
        }
    }

    /// A strike of `amount` at height `y` (which harmonics) and position `x` (left or right).
    fn strike(&mut self, x: usize, y: usize, amount: f64) {
        // The place along the string: from an eighth to a half of its length.
        let place = 0.125 + 0.375 * (y as f64 + 0.5) / N as f64;
        let pan = (x as f64 + 0.5) / N as f64;
        for h in 0..self.rot.len() {
            let a = amount * (PI * (h + 1) as f64 * place).sin() / (h + 1) as f64;
            self.left[h].1 += a * (1.0 - pan);
            self.right[h].1 += a * pan;
        }
    }

    fn next(&mut self) -> (f64, f64) {
        let (mut l, mut r) = (0.0, 0.0);
        for h in 0..self.rot.len() {
            let ((c, s), d) = (self.rot[h], self.decay[h]);
            let turn = |z: &mut (f64, f64)| {
                *z = (d * (c * z.0 - s * z.1), d * (s * z.0 + c * z.1));
                z.1
            };
            l += turn(&mut self.left[h]);
            r += turn(&mut self.right[h]);
        }
        (l, r)
    }
}

/// Experiment 2: fronts passing cells strike resonators tuned to the held key.
fn events(system: System, frozen: bool) -> (Vec<f64>, Vec<f64>, String) {
    const THRESHOLD: f64 = 0.3;
    let frames = (SECONDS * FS) as usize;
    // 2400 steps a second: an event every few milliseconds at most per cell, fronts that cross the field in seconds.
    let per_step = (FS / 2400.0) as usize;
    let mut m = Medium::new(system);
    let mut banks: Vec<Bank> = Vec::new();
    let mut activity: Vec<f64> = (0..CELLS).map(|c| m.activity(c)).collect();
    // The strikes of the step in progress: (sample offset inside the step, cell, amount).
    let mut queue: Vec<(usize, usize, f64)> = Vec::new();
    let (mut l, mut r) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    let (mut count, mut played) = (0usize, false);
    for n in 0..frames {
        if let Some((key, starts)) = held(n) {
            if starts {
                if !(frozen && played) {
                    m.disturb(key);
                }
                banks.push(Bank::new(key));
            }
            if n as f64 / FS > NOTES[0].0 + 0.05 {
                played = true;
            }
        }
        if n % per_step == 0 {
            queue.clear();
            if !(frozen && played) {
                m.step();
            }
            for (c, old) in activity.iter_mut().enumerate() {
                let new = m.activity(c);
                if (*old < THRESHOLD) != (new < THRESHOLD) {
                    // When, inside the step, the cell crossed the threshold; how fast it was moving.
                    let when = ((THRESHOLD - *old) / (new - *old)).clamp(0.0, 0.999);
                    queue.push(((when * per_step as f64) as usize, c, new - *old));
                }
                *old = new;
            }
        }
        // Strikes reach the banks of the keys that are down now.
        let down = held(n).map(|(key, _)| key);
        for (at, c, amount) in &queue {
            if *at == n % per_step {
                count += 1;
                for bank in banks.iter_mut().filter(|b| Some(b.key) == down) {
                    bank.strike(c % N, c / N, *amount);
                }
            }
        }
        let (mut sl, mut sr) = (0.0, 0.0);
        for bank in banks.iter_mut() {
            let (a, b) = bank.next();
            sl += a;
            sr += b;
        }
        l.push(sl);
        r.push(sr);
    }
    (l, r, format!("{count} strikes in 60 s"))
}

/// Experiment 3: a membrane and the medium, each pushing the other.
fn coupled(system: System, frozen: bool) -> (Vec<f64>, Vec<f64>, String) {
    let frames = (SECONDS * FS) as usize;
    let mut m = Medium::new(system);
    let (mut w, mut w_before, mut w_next) = (vec![0.0f64; CELLS], vec![0.0f64; CELLS], vec![0.0f64; CELLS]);
    let mut before: Vec<f64> = (0..CELLS).map(|c| m.value(c)).collect();
    let (mut l, mut r) = (Vec::with_capacity(frames), Vec::with_capacity(frames));
    // How hard the medium pushes the membrane and the membrane the medium.
    let (push, back) = match system {
        System::Fhn { .. } => (0.000_05, 0.3),
        System::GinzburgLandau { .. } => (0.000_2, 0.2),
        _ => (0.05, 0.0),
    };
    let (mut credit, mut played, mut fired) = (0.0, false, 0usize);
    let mut c2 = 0.0;
    for n in 0..frames {
        let note = held(n);
        if let Some((key, starts)) = note {
            let f0 = key_hz(key as f64);
            // The key is the membrane's tension: its lowest mode is one wavelength across the torus.
            c2 = (f0 * N as f64 / FS).powi(2);
            if starts {
                // A pluck at the key's place, and the note's disturbance of the medium.
                let (cx, cy) = key_position(key);
                for y in 0..N {
                    for x in 0..N {
                        w[y * N + x] += 0.5 * bump(x, y, cx, cy, 6.0);
                        w_before[y * N + x] += 0.5 * bump(x, y, cx, cy, 6.0);
                    }
                }
                if !(frozen && played) {
                    m.disturb(key);
                }
            }
            if n as f64 / FS > NOTES[0].0 + 0.05 {
                played = true;
            }
            // The medium's clock follows the key too: one step per sample on A2.
            if !(frozen && played) {
                credit += f0 / 110.0;
                while credit >= 1.0 {
                    credit -= 1.0;
                    for c in 0..CELLS {
                        before[c] = m.value(c);
                        m.stimulus[c] = back * w[c].tanh();
                    }
                    m.step();
                    fired += 1;
                }
            }
        }
        // The membrane: leapfrog, a ring time of half a second while a key is down and less after it; pushed by how
        // fast the medium changed. The torus's uniform mode (no restoring force) is taken out of the push and of
        // the membrane.
        let loss = if note.is_some() { 1.0 / (0.5 * FS) } else { 1.0 / (0.15 * FS) };
        let mean_push = if frozen && played { 0.0 } else { (0..CELLS).map(|c| m.value(c) - before[c]).sum::<f64>() / CELLS as f64 };
        for y in 0..N {
            for x in 0..N {
                let c = y * N + x;
                let force = if frozen && played { 0.0 } else { push * (m.value(c) - before[c] - mean_push) };
                w_next[c] = (2.0 * w[c] - (1.0 - loss) * w_before[c] + c2 * lap(&w, x, y) + force) / (1.0 + loss);
            }
        }
        let drift = w_next.iter().sum::<f64>() / CELLS as f64;
        for (a, b) in w_next.iter_mut().zip(w.iter_mut()) {
            *a -= drift;
            *b -= drift;
        }
        if !(frozen && played) {
            // The push is the change of one step: used once.
            for c in 0..CELLS {
                before[c] = m.value(c);
            }
        }
        std::mem::swap(&mut w_before, &mut w);
        std::mem::swap(&mut w, &mut w_next);
        // Two pickups on the membrane.
        l.push(w[20 * N + 12]);
        r.push(w[41 * N + 47]);
    }
    (l, r, format!("{fired} steps of the medium; it pushes the membrane with {push} and is pushed back with {back}"))
}

struct Job {
    experiment: &'static str,
    system: System,
    frozen: bool,
}

struct Done {
    file: String,
    l: Vec<f64>,
    r: Vec<f64>,
    note: String,
}

fn stretch(l: &[f64], r: &[f64], gain: f64, from: f64, to: f64) -> Stereo {
    let (a, b) = ((from * FS) as usize, (to * FS) as usize);
    Stereo { l: l[a..b].iter().map(|x| (x * gain) as f32).collect(), r: r[a..b].iter().map(|x| (x * gain) as f32).collect() }
}

pub fn run(args: &Args) -> Res<()> {
    let out_dir = PathBuf::from(args.get("--out").unwrap_or("artifacts/dynamics"));
    std::fs::create_dir_all(&out_dir)?;
    let only = args.get("--only");
    let mut jobs = Vec::new();
    for (experiment, systems) in [
        ("time", vec![GS_RESTLESS, FHN_OSCILLATING, FHN_EXCITABLE, BRUSSELATOR, GL_TURBULENT, GL_GENTLE]),
        ("events", vec![GS_RESTLESS, GS_GROWING, FHN_EXCITABLE, GL_TURBULENT]),
        ("coupled", vec![FHN_EXCITABLE, FHN_OSCILLATING, GL_TURBULENT, GS_RESTLESS]),
    ] {
        for system in systems {
            for frozen in [false, true] {
                if only.is_none_or(|o| o == experiment) {
                    jobs.push(Job { experiment, system, frozen });
                }
            }
        }
    }
    let done = parallel(&jobs, |job| {
        let (l, r, note) = match job.experiment {
            "time" => time(job.system, job.frozen),
            "events" => events(job.system, job.frozen),
            _ => coupled(job.system, job.frozen),
        };
        assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()), "{} {}: not finite", job.experiment, job.system.name());
        Done {
            file: format!("{}--{}{}.wav", job.experiment, job.system.name(), if job.frozen { "--frozen-control" } else { "" }),
            l,
            r,
            note,
        }
    });
    let rms = |d: &Done| (d.l.iter().chain(d.r.iter()).map(|x| x * x).sum::<f64>() / (2 * d.l.len()) as f64).sqrt();
    let mut report = String::from(
        "# The dynamics as the sound: three offline experiments\n\n`cargo xtask dynamics --out artifacts/dynamics`. Files to listen to, and what a model measures in them; nothing\nhere is in the plugin. Every render plays the same phrase: A2 from 0.5 to 14 s, E3 from 15 to 29 s, A3 from 30 to\n44 s, A2 from 45 to 57 s. A control is the same render with the medium frozen once the first note has begun, at\nthe gain of its partner.\n\n*Level*: RMS of the whole file before scaling, the control's relative to its partner. *On the key*, *range*,\n*jumps*: the pitch model on the first note (A2, seconds 2 to 13). *Off the harmonics*: share of the energy further\nthan 35 cents from every harmonic of the key. *Flux*: mean change of the loudness-matched band shape per half\nsecond. *Freedom*: how many independent ways the harmonic distribution moves (1 is one slider). *Faster than\n2 Hz*: share of that movement above 2 Hz. *Last 4 s of the note*: level of seconds 10 to 14 against 1 to 5.\n\n| File | level | on the key | pitch, st from the key | range, st | jumps / min | off the harmonics | flux | freedom | faster than 2 Hz | last 4 s of the note | |\n|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|\n",
    );
    for pair in done.chunks(2) {
        let (raw, control) = (rms(&pair[0]), rms(&pair[1]));
        let peak = pair[0].l.iter().chain(pair[0].r.iter()).fold(0.0f64, |m, x| m.max(x.abs()));
        let gain = if raw > 0.0 { (0.1 / raw).min(0.95 / peak) } else { 0.0 };
        for (d, level) in [
            (&pair[0], format!("{:.1} dB", analysis::db(raw))),
            (&pair[1], format!("{:+.1} dB to it", analysis::db(control / raw.max(1e-30)))),
        ] {
            // The control may be louder than its partner at this gain: it is still written at the same gain, bounded.
            let all = stretch(&d.l, &d.r, gain, 0.0, SECONDS);
            let bounded =
                Stereo { l: all.l.iter().map(|x| x.clamp(-1.0, 1.0)).collect(), r: all.r.iter().map(|x| x.clamp(-1.0, 1.0)).collect() };
            write_wav(&out_dir.join(&d.file), &bounded, FS as u32)?;
            let part = stretch(&d.l, &d.r, gain, 2.0, 13.0);
            let (p, e) = (analysis::pitch(&part, FS, 110.0), analysis::evolution(&part, FS, 110.0));
            let level_of = |a: f64, b: f64| {
                let s = stretch(&d.l, &d.r, 1.0, a, b);
                (s.l.iter().chain(s.r.iter()).map(|x| (*x as f64).powi(2)).sum::<f64>() / (2 * s.l.len()) as f64).sqrt()
            };
            let hold = analysis::db(level_of(10.0, 14.0) / level_of(1.0, 5.0).max(1e-30));
            writeln!(
                report,
                "| `{}` | {level} | {:.0} % | {:+.1} | {:.1} | {:.0} | {:.0} % | {:.2} | {:.1} | {:.0} % | {hold:+.0} dB | {} |",
                d.file,
                100.0 * p.on_key,
                p.median_st,
                p.range_st,
                p.jumps_per_minute,
                100.0 * p.off_grid,
                e.flux,
                p.freedom,
                100.0 * p.fast_share,
                d.note
            )?;
        }
    }
    std::fs::write(out_dir.join("README.md"), &report)?;
    print!("{report}");
    Ok(())
}
