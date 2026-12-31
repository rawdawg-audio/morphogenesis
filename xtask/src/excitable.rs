//! The second round of offline experiments (ADR 0008): the two directions
//! the owner picked from the first, **fronts that strike resonators** and
//! **a membrane coupled to the medium**, on an excitable FitzHugh–Nagumo
//! medium that can now be uneven, walled, obstructed and paced.
//!
//! **Nothing here is part of the plugin and nothing here is real time.**
//! Every sound is the medium or something passive the medium moved: no
//! oscillator, no LFO, no anchor, no timer. What makes one render differ
//! from another is the medium's layout and how a note enters it:
//!
//! * **uneven excitability**: the recovery rate `ε` (how long a cell stays
//!   refractory) varies over the field, so wave trains break up;
//! * **obstacles and walls**: cells that do not conduct (no-flux edges).
//!   Waves bend round them, pass through gaps, and spirals pin to them;
//! * **pacemakers**: a patch whose stimulus `I` is above the oscillation
//!   threshold fires by itself and sends rings into the resting medium.
//!   It is part of the medium (the same equations with one constant
//!   changed), not a clock;
//! * **two-way coupling**: the membrane's displacement is added to the
//!   stimulus of every cell, so sound can start a wave; a wave's passage
//!   pushes the membrane.
//!
//! The model: `u' = D∇²u + u − u³/3 − v + I + s`, `v' = ε(u + 0.7 − 0.8v)`,
//! `D = 0.2`, Euler step 0.2, on the instrument's 64×64 torus; `s` is the
//! membrane's push in the coupled renders.
//!
//! Pitch accuracy and a steady level are **not** goals here (owner's
//! direction): silence, intermittency, inharmonic spectra and transients
//! that cannot be predicted are what the round looks for.

use crate::{parallel, write_wav, Args, Res};
use mor_core::analysis::{self, Stereo};
use mor_core::engine::key_hz;
use mor_core::field::injection::key_position;
use mor_core::field::seed::patches;
use mor_core::field::{wrap_delta, CELLS, MASK, N};
use std::f64::consts::{PI, TAU};
use std::fmt::Write as _;
use std::path::PathBuf;

const FS: f64 = 48_000.0;
const SEED: u16 = 2026;
const SECONDS: f64 = 60.0;
/// Resting state of a cell with `I = 0`.
const REST: (f64, f64) = (-1.199_408_035_6, -0.624_260_044_5);

/// A phrase: (start, end, key).
pub(crate) type Phrase = &'static [(f64, f64, u8)];
/// Four long notes: A2, E3, A3, A2.
pub(crate) const LONG: Phrase = &[(0.5, 14.0, 45), (15.0, 29.0, 52), (30.0, 44.0, 57), (45.0, 57.0, 45)];
/// Short notes at uneven distances, some in quick succession (a cell that has just fired cannot fire again).
pub(crate) const HITS: Phrase = &[
    (1.0, 2.2, 45),
    (3.0, 4.2, 57),
    (4.5, 4.85, 52),
    (4.9, 6.2, 52),
    (7.0, 8.2, 40),
    (9.0, 9.25, 64),
    (9.3, 9.55, 45),
    (9.6, 11.0, 57),
    (13.0, 14.5, 45),
    (16.0, 17.5, 69),
    (18.0, 18.2, 33),
    (18.25, 18.45, 33),
    (18.5, 20.0, 33),
    (22.0, 23.5, 52),
    (25.0, 25.08, 45),
    (25.1, 25.18, 57),
    (25.2, 26.6, 64),
    (30.0, 31.5, 45),
    (33.0, 34.5, 60),
    (36.0, 36.5, 48),
    (36.6, 37.1, 48),
    (37.2, 37.7, 48),
    (37.8, 39.2, 48),
    (42.0, 43.5, 45),
    (45.0, 46.5, 72),
    (47.0, 48.5, 36),
    (50.0, 50.45, 45),
    (50.5, 50.95, 52),
    (51.0, 51.45, 57),
    (51.5, 53.0, 64),
    (55.0, 56.5, 45),
];

/// Twelve notes of three seconds with two of nothing after each: room to hear what the medium answers.
pub(crate) const SPARSE: Phrase = &[
    (1.0, 4.0, 45),
    (6.0, 9.0, 52),
    (11.0, 14.0, 57),
    (16.0, 19.0, 40),
    (21.0, 24.0, 64),
    (26.0, 29.0, 45),
    (31.0, 34.0, 33),
    (36.0, 39.0, 60),
    (41.0, 44.0, 48),
    (46.0, 49.0, 69),
    (51.0, 54.0, 36),
    (55.5, 58.5, 45),
];

/// The key held on sample `n`, and whether it starts on this very sample.
fn held(phrase: Phrase, n: usize) -> Option<(u8, bool)> {
    let t = n as f64 / FS;
    phrase.iter().find(|(a, b, _)| t >= *a && t < *b).map(|(a, _, key)| (*key, n == (*a * FS) as usize))
}

fn bump(x: usize, y: usize, cx: f64, cy: f64, radius: f64) -> f64 {
    let d = wrap_delta(x as f64 - cx).hypot(wrap_delta(y as f64 - cy));
    if d < radius {
        0.5 * (1.0 + (PI * d / radius).cos())
    } else {
        0.0
    }
}

/// What the medium is made of, cell by cell.
#[derive(Clone)]
struct Layout {
    /// Recovery rate: small is a long refractory time and a broad wave.
    eps: Vec<f64>,
    /// Constant stimulus: above about 0.33 the cell fires by itself.
    drive: Vec<f64>,
    /// `false`: the cell does not conduct (an obstacle or a wall).
    open: Vec<bool>,
    /// The slope of the recovery (0.8: one resting state; 2 with a stimulus of 0.35: two states, either of which
    /// a cell can stay in), and the state a cell starts in.
    beta: f64,
    rest: (f64, f64),
}

impl Layout {
    fn even(eps: f64) -> Layout {
        Layout { eps: vec![eps; CELLS], drive: vec![0.0; CELLS], open: vec![true; CELLS], beta: 0.8, rest: REST }
    }

    /// A medium with two stable states: a region flipped by a note stays flipped.
    fn bistable(eps: f64) -> Layout {
        let u = -(1.5f64.sqrt());
        Layout { eps: vec![eps; CELLS], drive: vec![0.35; CELLS], open: vec![true; CELLS], beta: 2.0, rest: (u, (u + 0.7) / 2.0) }
    }

    /// Recovery between `lo` and `hi` on a smooth, fixed, uneven map (six long waves of fixed phase).
    fn uneven(mut self, lo: f64, hi: f64) -> Layout {
        const WAVES: [(f64, f64); 6] = [(1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (2.0, -1.0), (1.0, 2.0), (3.0, 1.0)];
        for y in 0..N {
            for x in 0..N {
                let h: f64 = WAVES
                    .iter()
                    .enumerate()
                    .map(|(j, (a, b))| {
                        (TAU * ((a * x as f64 + b * y as f64) / N as f64 + (0.1 + 0.618_033_988_75 * j as f64).fract())).cos()
                    })
                    .sum::<f64>()
                    / 3.0;
                self.eps[y * N + x] = lo + (hi - lo) * (0.5 + 0.5 * h.clamp(-1.0, 1.0));
            }
        }
        self
    }

    /// Recovery rising from `lo` at the left and right edges to `hi` in the middle column.
    fn graded(mut self, lo: f64, hi: f64) -> Layout {
        for y in 0..N {
            for x in 0..N {
                self.eps[y * N + x] = lo + (hi - lo) * (0.5 - 0.5 * (TAU * x as f64 / N as f64).cos());
            }
        }
        self
    }

    fn obstacle(mut self, cx: f64, cy: f64, radius: f64) -> Layout {
        for y in 0..N {
            for x in 0..N {
                if wrap_delta(x as f64 - cx).hypot(wrap_delta(y as f64 - cy)) <= radius {
                    self.open[y * N + x] = false;
                }
            }
        }
        self
    }

    /// A vertical wall at column `x` with a gap from row `from` to row `to`.
    fn wall(mut self, x: usize, from: usize, to: usize) -> Layout {
        for y in 0..N {
            if y < from || y >= to {
                self.open[y * N + x] = false;
            }
        }
        self
    }

    /// A horizontal wall at row `y` with a gap from column `from` to column `to`.
    fn beam(mut self, y: usize, from: usize, to: usize) -> Layout {
        for x in 0..N {
            if x < from || x >= to {
                self.open[y * N + x] = false;
            }
        }
        self
    }

    /// The torus cut open: a closed column and a closed row make one square room with walls all round.
    fn boxed(self) -> Layout {
        self.wall(0, 0, 0).floor(0)
    }

    /// A horizontal wall at row `y`, no gap: with two vertical walls the torus becomes two closed rooms.
    fn floor(mut self, y: usize) -> Layout {
        for x in 0..N {
            self.open[y * N + x] = false;
        }
        self
    }

    /// A patch that fires by itself: its stimulus is `drive` and its recovery `eps`.
    fn pacemaker(mut self, cx: f64, cy: f64, radius: f64, drive: f64, eps: f64) -> Layout {
        for y in 0..N {
            for x in 0..N {
                if wrap_delta(x as f64 - cx).hypot(wrap_delta(y as f64 - cy)) <= radius {
                    self.drive[y * N + x] = drive;
                    self.eps[y * N + x] = eps;
                }
            }
        }
        self
    }
}

/// The excitable medium.
struct Fhn {
    layout: Layout,
    u: Vec<f64>,
    v: Vec<f64>,
    du: Vec<f64>,
    /// The membrane's push, per cell.
    stimulus: Vec<f64>,
}

impl Fhn {
    fn new(layout: Layout, waves_at_the_start: bool) -> Fhn {
        let rest = layout.rest;
        let mut m = Fhn { layout, u: vec![rest.0; CELLS], v: vec![rest.1; CELLS], du: vec![0.0; CELLS], stimulus: vec![0.0; CELLS] };
        if waves_at_the_start {
            // The instrument's six seed patches, each with the recovery raised beside it: broken fronts, which curl.
            for p in patches(SEED) {
                m.launch(p.x, p.y, p.radius, true);
            }
        }
        m
    }

    /// Excites a disc; `broken` raises the recovery variable beside it, so that the wave cannot leave on that side.
    fn launch(&mut self, cx: f64, cy: f64, radius: f64, broken: bool) {
        for y in 0..N {
            for x in 0..N {
                let c = y * N + x;
                if self.layout.open[c] {
                    self.u[c] += 2.5 * bump(x, y, cx, cy, radius);
                    if broken {
                        self.v[c] += 1.2 * bump(x, y, cx + radius, cy, radius);
                    }
                }
            }
        }
    }

    fn step(&mut self) {
        let open = &self.layout.open;
        for y in 0..N {
            for x in 0..N {
                let c = y * N + x;
                if !open[c] {
                    continue;
                }
                let u = self.u[c];
                // No flux into a closed cell.
                let mut lap = 0.0;
                for n in [y * N + ((x + 1) & MASK), y * N + ((x + N - 1) & MASK), ((y + 1) & MASK) * N + x, ((y + N - 1) & MASK) * N + x] {
                    if open[n] {
                        lap += self.u[n] - u;
                    }
                }
                self.du[c] = 0.2 * lap + u - u * u * u / 3.0 - self.v[c] + self.layout.drive[c] + self.stimulus[c];
            }
        }
        for c in 0..CELLS {
            if open[c] {
                let u = self.u[c];
                self.v[c] += 0.2 * self.layout.eps[c] * (u + 0.7 - self.layout.beta * self.v[c]);
                self.u[c] = u + 0.2 * self.du[c];
            }
        }
    }

    /// How far cell `c` is above its starting state, `0 … 1`: what loads or damps the body.
    #[inline]
    fn raised(&self, c: usize) -> f64 {
        ((self.u[c] - self.layout.rest.0) / 2.4).clamp(0.0, 1.0)
    }

    /// `u` as a number in `0 … 1`.
    #[inline]
    fn activity(&self, c: usize) -> f64 {
        ((self.u[c] + 2.0) / 4.0).clamp(0.0, 1.0)
    }

    /// Share of the open cells that are excited now.
    fn excited(&self) -> f64 {
        let open = self.layout.open.iter().filter(|o| **o).count().max(1);
        (0..CELLS).filter(|c| self.layout.open[*c] && self.u[*c] > 0.0).count() as f64 / open as f64
    }
}

/// How fast the medium runs.
#[derive(Clone, Copy)]
enum Clock {
    /// Steps a second, whatever is played.
    Fixed(f64),
    /// Steps per cycle of the last key played.
    Key(f64),
}

/// What the medium moves.
#[derive(Clone, Copy, PartialEq)]
enum Body {
    /// A membrane under tension: partials at 1, √2, 2, √5 … of the key on the open torus.
    Membrane,
    /// A stiff plate with almost no tension: partials as the squares, far apart at the top and crowded at the
    /// bottom, like a sheet of metal. The number is the stiffness on A2.
    Plate(f64),
    /// Sixty-four strings side by side, one per row, each a ring: eight pitches of a just scale on the key, eight
    /// rows each. What crosses the rows strums them.
    Harp,
}

/// The pitches of the harp's eight groups of strings, over the key.
const SCALE: [f64; 8] = [1.0, 9.0 / 8.0, 5.0 / 4.0, 4.0 / 3.0, 3.0 / 2.0, 5.0 / 3.0, 15.0 / 8.0, 2.0];

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Events,
    Coupled,
}

#[derive(Clone)]
struct Scene {
    kind: Kind,
    name: &'static str,
    /// What the owner asked for that this render is aimed at.
    aim: &'static str,
    what: &'static str,
    layout: Layout,
    waves_at_the_start: bool,
    /// A note plants a broken front (the start of a spiral) instead of a ring.
    broken_notes: bool,
    phrase: Phrase,
    clock: Clock,
    /// Coupled: a note plucks the membrane; the medium pushes the membrane; the membrane pushes the medium;
    /// closed cells clamp the membrane too.
    pluck: bool,
    push: f64,
    back: f64,
    clamp: bool,
    /// Coupled: seconds for the membrane to ring down while a key is held.
    ring: f64,
    body: Body,
    /// The medium as weight: a raised cell makes the body there this many times heavier (its partials sink).
    load: f64,
    /// The medium as a damper: a raised cell damps the body there this many times harder.
    choke: f64,
    /// A stop this far above the body, which it knocks against (0: none).
    rattle: f64,
    /// The medium's push grows with a string's tension, so that slack (low) strings are not moved far more than
    /// tight ones: without it a low note came out 24 dB over a high one and the rest of the file was inaudible.
    even_push: bool,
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
            decay: (1..=modes).map(|h| (-1.0 / (1.5 / (1.0 + 0.08 * h as f64) * FS)).exp()).collect(),
            left: vec![(0.0, 0.0); modes],
            right: vec![(0.0, 0.0); modes],
        }
    }

    /// A strike at height `y` (which harmonics, as plucking a string there) and column `x` (left or right).
    fn strike(&mut self, x: usize, y: usize, amount: f64) {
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

struct Rendered {
    l: Vec<f64>,
    r: Vec<f64>,
    /// Strikes (events) or steps of the medium (coupled).
    count: usize,
    /// Share of the medium excited, sampled ten times a second.
    excited: Vec<f64>,
}

/// The medium's steps due on this sample, and the samples from one step to the next.
fn due(clock: Clock, hz: f64, credit: &mut f64) -> (usize, f64) {
    let rate = match clock {
        Clock::Fixed(rate) => rate,
        Clock::Key(steps) => hz * steps,
    };
    *credit += rate / FS;
    let steps = credit.floor();
    *credit -= steps;
    (steps as usize, FS / rate)
}

/// Fronts passing cells strike resonators tuned to the key that is down.
fn events(scene: &Scene, frozen: bool) -> Rendered {
    const THRESHOLD: f64 = 0.3;
    let frames = (SECONDS * FS) as usize;
    let mut m = Fhn::new(scene.layout.clone(), scene.waves_at_the_start);
    let mut banks: Vec<Bank> = Vec::new();
    let mut activity: Vec<f64> = (0..CELLS).map(|c| m.activity(c)).collect();
    let mut queue: Vec<(usize, usize, f64)> = Vec::new();
    let mut out = Rendered { l: Vec::with_capacity(frames), r: Vec::with_capacity(frames), count: 0, excited: Vec::new() };
    let (mut hz, mut credit, mut stopped) = (110.0, 0.0, false);
    let first = scene.phrase[0].0;
    for n in 0..frames {
        let down = held(scene.phrase, n);
        if let Some((key, starts)) = down {
            if starts {
                if !stopped {
                    let (cx, cy) = key_position(key);
                    m.launch(cx, cy, 5.0, scene.broken_notes);
                }
                banks.push(Bank::new(key));
                // Banks that have rung out are dropped.
                if banks.len() > 6 {
                    banks.remove(0);
                }
            }
            hz = key_hz(key as f64);
        }
        if frozen && n as f64 / FS > first + 0.05 {
            stopped = true;
        }
        let (steps, interval) = due(scene.clock, hz, &mut credit);
        for _ in 0..steps {
            if !stopped {
                m.step();
            }
            for (c, old) in activity.iter_mut().enumerate() {
                let new = m.activity(c);
                if (*old < THRESHOLD) != (new < THRESHOLD) {
                    // When, between two steps, the cell crossed; how fast it was moving.
                    let when = ((THRESHOLD - *old) / (new - *old)).clamp(0.0, 0.999);
                    queue.push((n + (when * interval) as usize, c, new - *old));
                }
                *old = new;
            }
        }
        let key = down.map(|(key, _)| key);
        queue.retain(|(at, c, amount)| {
            if *at > n {
                return true;
            }
            out.count += 1;
            for bank in banks.iter_mut().filter(|b| Some(b.key) == key) {
                bank.strike(c % N, c / N, *amount);
            }
            false
        });
        let (mut sl, mut sr) = (0.0, 0.0);
        for bank in banks.iter_mut() {
            let (a, b) = bank.next();
            sl += a;
            sr += b;
        }
        out.l.push(sl);
        out.r.push(sr);
        if n % 4800 == 0 {
            out.excited.push(m.excited());
        }
    }
    out
}

/// A body (membrane, plate or strings) and the medium: the medium pushes, loads and damps the body; the body pushes
/// the medium.
fn coupled(scene: &Scene, frozen: bool) -> Rendered {
    let frames = (SECONDS * FS) as usize;
    let mut m = Fhn::new(scene.layout.clone(), scene.waves_at_the_start);
    let open = scene.layout.open.clone();
    let clamped = |c: usize| scene.clamp && !open[c];
    let (mut w, mut w_before, mut w_next) = (vec![0.0f64; CELLS], vec![0.0f64; CELLS], vec![0.0f64; CELLS]);
    let mut bend = vec![0.0f64; CELLS];
    // The change of the medium in its last step, spread over the samples until the next.
    let mut change = vec![0.0f64; CELLS];
    let mut out = Rendered { l: Vec::with_capacity(frames), r: Vec::with_capacity(frames), count: 0, excited: Vec::new() };
    let (mut hz, mut credit, mut stopped) = (110.0, 0.0, false);
    let first = scene.phrase[0].0;
    for n in 0..frames {
        let down = held(scene.phrase, n);
        if let Some((key, starts)) = down {
            hz = key_hz(key as f64);
            if starts {
                let (cx, cy) = key_position(key);
                if scene.pluck {
                    for y in 0..N {
                        for x in 0..N {
                            if !clamped(y * N + x) {
                                w[y * N + x] += 0.5 * bump(x, y, cx, cy, 6.0);
                                w_before[y * N + x] += 0.5 * bump(x, y, cx, cy, 6.0);
                            }
                        }
                    }
                }
                if !stopped {
                    m.launch(cx, cy, 5.0, scene.broken_notes);
                }
            }
        }
        if frozen && n as f64 / FS > first + 0.05 {
            stopped = true;
        }
        let (steps, interval) = due(scene.clock, hz, &mut credit);
        if steps > 0 {
            change.fill(0.0);
        }
        for _ in 0..steps {
            if stopped {
                break;
            }
            for c in 0..CELLS {
                change[c] -= m.u[c];
                m.stimulus[c] = scene.back * w[c].tanh();
            }
            m.step();
            out.count += 1;
            for c in 0..CELLS {
                change[c] += m.u[c];
            }
        }
        // The key is the body's tension or stiffness: its lowest mode is one wavelength across the torus.
        let tension = (hz * N as f64 / FS).powi(2);
        let (c2, stiff) = match scene.body {
            Body::Membrane | Body::Harp => (tension, 0.0),
            // Almost no tension; the stiffness follows the key and stays inside what the step can carry.
            Body::Plate(b) => (0.02 * tension, (b * (hz / 110.0).powi(2)).min(0.05)),
        };
        // The push of one step lasts until the next step: a slow medium pushes gently, a front pushes hard.
        let per_sample = scene.push / interval.max(1.0);
        let mean = change.iter().sum::<f64>() / CELLS as f64;
        let loss = if down.is_some() { 1.0 / (scene.ring * FS) } else { 1.0 / (0.3 * scene.ring * FS) };
        let lap = |a: &[f64], x: usize, y: usize| {
            a[y * N + ((x + 1) & MASK)] + a[y * N + ((x + N - 1) & MASK)] + a[((y + 1) & MASK) * N + x] + a[((y + N - 1) & MASK) * N + x]
                - 4.0 * a[y * N + x]
        };
        if stiff > 0.0 {
            for y in 0..N {
                for x in 0..N {
                    bend[y * N + x] = if clamped(y * N + x) { 0.0 } else { lap(&w, x, y) };
                }
            }
        }
        for y in 0..N {
            // A string's own pitch, kept inside what the step can carry.
            let row = if scene.body == Body::Harp { (SCALE[y / 8] * hz * N as f64 / FS).min(0.9).powi(2) } else { c2 };
            for x in 0..N {
                let c = y * N + x;
                if clamped(c) {
                    w_next[c] = 0.0;
                    continue;
                }
                let raised = if scene.load > 0.0 || scene.choke > 0.0 { m.raised(c) } else { 0.0 };
                let restoring = match scene.body {
                    Body::Harp => row * (w[y * N + ((x + 1) & MASK)] + w[y * N + ((x + N - 1) & MASK)] - 2.0 * w[c]),
                    _ => c2 * lap(&w, x, y) - stiff * lap(&bend, x, y),
                } / (1.0 + scene.load * raised);
                let loss = loss * (1.0 + scene.choke * raised);
                let even = if scene.even_push { row / (110.0 * N as f64 / FS).powi(2) } else { 1.0 };
                let force = if stopped { 0.0 } else { even * per_sample * (change[c] - mean) };
                // Above the stop the body meets a stiff spring: it knocks, and nothing is lost in the knock.
                let knock = if scene.rattle > 0.0 && w[c] > scene.rattle { -0.4 * (w[c] - scene.rattle) } else { 0.0 };
                let next = (2.0 * w[c] - (1.0 - loss) * w_before[c] + restoring + force + knock) / (1.0 + loss);
                w_next[c] = next;
            }
            if scene.body == Body::Harp {
                // A ring string can slide round without restoring force: that is taken out, string by string.
                let drift = w_next[y * N..(y + 1) * N].iter().sum::<f64>() / N as f64;
                for x in 0..N {
                    w_next[y * N + x] -= drift;
                    w[y * N + x] -= drift;
                }
            }
        }
        if !scene.clamp && scene.body != Body::Harp {
            // A torus has a mode with no restoring force: it is taken out.
            let drift = w_next.iter().sum::<f64>() / CELLS as f64;
            for (a, b) in w_next.iter_mut().zip(w.iter_mut()) {
                *a -= drift;
                *b -= drift;
            }
        }
        std::mem::swap(&mut w_before, &mut w);
        std::mem::swap(&mut w, &mut w_next);
        // Two pickups; on the harp each hears a column, across all the strings.
        if scene.body == Body::Harp {
            out.l.push((0..N).map(|y| w[y * N + 12]).sum::<f64>() / 8.0);
            out.r.push((0..N).map(|y| w[y * N + 47]).sum::<f64>() / 8.0);
        } else {
            out.l.push(w[20 * N + 12]);
            out.r.push(w[41 * N + 47]);
        }
        if n % 4800 == 0 {
            out.excited.push(m.excited());
        }
    }
    out
}

/// One step per sample on A2, as in the first round's coupled render.
const AUDIO: Clock = Clock::Key(FS / 110.0);

/// The third round: what the owner ranked highest in the second, taken further. Those were the membrane struck or
/// beaten by the medium (four of the five "most interesting" were coupled renders) and pacemaker pulses; continuous
/// textures were "mild". So: struck drums of several shapes whose medium answers, and pacemakers that beat a drum,
/// are played against, listen to the drum, or are broken up by an uneven medium.
fn third_round() -> Vec<Scene> {
    let base = Scene {
        kind: Kind::Coupled,
        name: "",
        aim: "",
        what: "",
        layout: Layout::even(0.08),
        waves_at_the_start: false,
        broken_notes: false,
        phrase: HITS,
        clock: AUDIO,
        pluck: true,
        push: 0.000_05,
        back: 1.0,
        clamp: false,
        ring: 0.5,
        body: Body::Membrane,
        load: 0.0,
        choke: 0.0,
        rattle: 0.0,
        even_push: false,
    };
    let rooms = |l: Layout| l.wall(0, 8, 14).wall(32, 40, 46).floor(0);
    let three =
        |l: Layout| l.pacemaker(12.0, 12.0, 4.0, 0.5, 0.04).pacemaker(44.0, 20.0, 4.0, 0.5, 0.08).pacemaker(28.0, 50.0, 4.0, 0.5, 0.13);
    let beaten = Scene { phrase: LONG, clock: Clock::Fixed(800.0), pluck: false, push: 0.06, back: 0.0, ..base.clone() };
    vec![
        Scene { name: "struck--as-liked", aim: "reference", what: "the second round's `struck-membrane-wakes-the-medium`, unchanged", ..base.clone() },
        Scene {
            name: "struck--rooms-as-liked",
            aim: "reference",
            what: "the second round's `struck-in-rooms`, unchanged",
            layout: rooms(Layout::even(0.08).uneven(0.04, 0.13)),
            clamp: true,
            ..base.clone()
        },
        Scene {
            name: "struck--the-medium-answers",
            aim: "isolated percussion with an answer",
            what: "a slow medium (2400 steps a second) that pushes hard: the pluck wakes cells near it, and the ring they send out thumps the membrane front by front for a second or two after the hit",
            phrase: SPARSE,
            clock: Clock::Fixed(2400.0),
            push: 0.02,
            ..base.clone()
        },
        Scene {
            name: "struck--boxed-drum",
            aim: "isolated percussion, another shape",
            what: "one square room with walls all round: the membrane is clamped at its edge (a square drum, other partials than the torus) and the medium's rings die at the walls",
            layout: Layout::even(0.08).boxed(),
            clamp: true,
            ..base.clone()
        },
        Scene {
            name: "struck--pinned-drum",
            aim: "isolated percussion, another shape",
            what: "three obstacles pin the membrane where they stand and block the medium: a drum with three fingers on it",
            layout: Layout::even(0.08).obstacle(14.0, 16.0, 2.0).obstacle(44.0, 22.0, 4.5).obstacle(26.0, 48.0, 7.5),
            clamp: true,
            ..base.clone()
        },
        Scene {
            name: "struck--long-refractory",
            aim: "isolated percussion, refractory periods",
            what: "recovery between 0.015 and 0.15 over the field: some places need a long time before they can fire again, so quick repeats of a hit wake a different part of the medium each time",
            layout: Layout::even(0.08).uneven(0.015, 0.15),
            push: 0.000_15,
            ..base.clone()
        },
        Scene {
            name: "struck--long-ring",
            aim: "evolving resonances",
            what: "the membrane rings for 2.5 s and the medium pushes four times as hard: what the hit woke keeps colouring the ring",
            phrase: SPARSE,
            push: 0.000_2,
            ring: 2.5,
            ..base.clone()
        },
        Scene { name: "beaten--as-liked", aim: "reference", what: "the second round's `pacemakers-beat-the-membrane`, unchanged", layout: three(Layout::even(0.08)), ..beaten.clone() },
        Scene {
            name: "beaten--one-slow-pacemaker",
            aim: "rhythmic bursts",
            what: "one pacemaker with a long recovery (0.03) in a slow medium: a slower beat, each ring thumping the membrane column by column as it spreads",
            layout: Layout::even(0.08).pacemaker(20.0, 40.0, 4.0, 0.5, 0.03),
            ..beaten.clone()
        },
        Scene {
            name: "beaten--two-drums",
            aim: "emergent polyrhythms",
            what: "two rooms whose walls clamp the membrane: two drums side by side, a pacemaker of different period in each (recovery 0.05 and 0.11), joined through two gaps",
            layout: rooms(Layout::even(0.08)).pacemaker(16.0, 30.0, 4.0, 0.5, 0.05).pacemaker(48.0, 34.0, 4.0, 0.5, 0.11),
            clamp: true,
            ..beaten.clone()
        },
        Scene {
            name: "beaten--the-pacemakers-listen",
            aim: "emergent rhythm, two-way coupling",
            what: "three pacemakers, and the membrane pushes back on the medium: each beat's ringing reaches the others and can make them fire early. Notes pluck the membrane too",
            layout: three(Layout::even(0.08)),
            pluck: true,
            back: 0.8,
            ..beaten.clone()
        },
        Scene {
            name: "beaten--played-against",
            aim: "emergent rhythm, collisions",
            what: "three pacemakers and thirty-one hits: every hit plucks the membrane and sends a ring of its own into the medium, which annihilates the pacemakers' rings where they meet and resets the beat",
            layout: three(Layout::even(0.08)),
            phrase: HITS,
            pluck: true,
            ..beaten.clone()
        },
        Scene {
            name: "beaten--broken-beat",
            aim: "unpredictable transients",
            what: "one pacemaker in a medium of very uneven recovery (0.02 to 0.15): rings break where a slow region cannot follow, so beats go missing or arrive in pieces",
            layout: Layout::even(0.08).uneven(0.02, 0.15).pacemaker(20.0, 40.0, 4.0, 0.5, 0.08),
            ..beaten.clone()
        },
        Scene {
            name: "beaten--fast",
            aim: "rhythmic bursts",
            what: "the reference at 2400 steps a second: the same three pacemakers three times as fast",
            layout: three(Layout::even(0.08)),
            clock: Clock::Fixed(2400.0),
            push: 0.02,
            ..beaten.clone()
        },
        Scene {
            kind: Kind::Events,
            name: "pulse--as-liked",
            aim: "reference",
            what: "the second round's `events--one-pacemaker`, unchanged: rings from one pacemaker strike resonators tuned to the key",
            layout: Layout::even(0.08).pacemaker(20.0, 40.0, 4.0, 0.5, 0.08),
            phrase: LONG,
            clock: Clock::Fixed(2400.0),
            ..base.clone()
        },
        Scene {
            kind: Kind::Events,
            name: "pulse--slow",
            aim: "rhythmic bursts",
            what: "the same at 800 steps a second: a beat every half second, each one a sweep across the resonators",
            layout: Layout::even(0.08).pacemaker(20.0, 40.0, 4.0, 0.5, 0.08),
            phrase: LONG,
            clock: Clock::Fixed(800.0),
            ..base.clone()
        },
        Scene {
            kind: Kind::Events,
            name: "pulse--played-against",
            aim: "emergent rhythm, collisions",
            what: "one pacemaker and thirty-one hits, each sending its own ring into the medium: rings annihilate where they meet",
            layout: Layout::even(0.08).pacemaker(20.0, 40.0, 4.0, 0.5, 0.08),
            clock: Clock::Fixed(1200.0),
            ..base.clone()
        },
        Scene {
            kind: Kind::Events,
            name: "pulse--in-a-box",
            aim: "rhythmic bursts, boundary conditions",
            what: "one pacemaker in a square room with walls all round, off centre: each ring dies at the walls at different times on each side",
            layout: Layout::even(0.08).boxed().pacemaker(14.0, 44.0, 4.0, 0.5, 0.08),
            phrase: LONG,
            clock: Clock::Fixed(1200.0),
            ..base.clone()
        },
    ]
}

/// The fourth round: the owner's standout of the second, `coupled--struck-in-rooms` ("otherworldly"), at the
/// centre. Measured in that render: the walls give the membrane a dense set of partials that are not harmonics and
/// change with where it is struck (1.10, 1.41, 2.24, 2.68, 2.97, 3.62 … of the key against the open torus's 1.41,
/// 2.24, 3.00, 3.60 …); after a hit the sound moves from the struck room to the other through the gaps (the far
/// pickup is 2.4 dB quieter in the first 150 ms and 2.5 dB louder half a second later); and the medium supplies
/// about half of the signal. Repeats of one hit were identical, because the medium had recovered in between.
fn fourth_round() -> Vec<Scene> {
    let uneven = || Layout::even(0.08).uneven(0.04, 0.13);
    let rooms = |l: Layout, gap: usize| l.wall(0, 8, 8 + gap).wall(32, 40, 40 + gap).floor(0);
    let base = Scene {
        kind: Kind::Coupled,
        name: "",
        aim: "",
        what: "",
        layout: rooms(uneven(), 6),
        waves_at_the_start: false,
        broken_notes: false,
        phrase: HITS,
        clock: AUDIO,
        pluck: true,
        push: 0.000_05,
        back: 1.0,
        clamp: true,
        ring: 0.5,
        body: Body::Membrane,
        load: 0.0,
        choke: 0.0,
        rattle: 0.0,
        even_push: false,
    };
    vec![
        Scene { name: "rooms--as-liked", aim: "reference", what: "the second round's `struck-in-rooms`, unchanged: two rooms, gaps of six cells", ..base.clone() },
        Scene {
            name: "rooms--narrow-gaps",
            aim: "how fast the sound changes rooms",
            what: "gaps of two cells: the rooms are almost separate drums and the sound crosses slowly",
            layout: rooms(uneven(), 2),
            ..base.clone()
        },
        Scene {
            name: "rooms--wide-gaps",
            aim: "how fast the sound changes rooms",
            what: "gaps of sixteen cells: nearly one drum with two baffles",
            layout: rooms(uneven(), 16),
            ..base.clone()
        },
        Scene {
            name: "rooms--unequal",
            aim: "two different drums",
            what: "walls at columns 0 and 20: a narrow room and a wide one, each with its own partials (left pickup in the narrow one)",
            layout: uneven().wall(0, 8, 14).wall(20, 40, 46).floor(0),
            ..base.clone()
        },
        Scene {
            name: "rooms--four",
            aim: "more rooms",
            what: "four rooms in a ring, one gap in each wall: the sound has two ways round",
            layout: uneven().wall(0, 12, 18).wall(32, 44, 50).beam(0, 12, 18).beam(32, 44, 50),
            ..base.clone()
        },
        Scene {
            name: "rooms--serpentine",
            aim: "a long folded room",
            what: "five lanes joined end to end by gaps at alternate ends: one long folded tube, struck somewhere along it and heard in the first and the fourth lane",
            layout: uneven().wall(0, 0, 0).wall(13, 54, 62).wall(26, 2, 10).wall(39, 54, 62).wall(52, 2, 10).floor(0),
            ..base.clone()
        },
        Scene {
            name: "rooms--slow-recovery",
            aim: "refractory periods: hits that remember",
            what: "recovery a hundred times slower in places (0.0005 to 0.004): what a hit fired stays refractory for up to seconds, so the same key struck again finds a different medium each time",
            layout: rooms(Layout::even(0.002).uneven(0.000_5, 0.004), 6),
            ..base.clone()
        },
        Scene {
            name: "rooms--long-ring",
            aim: "hearing the sound change rooms",
            what: "twelve notes of three seconds, the membrane ringing 2.5 s: time to hear a hit leave one room for the other",
            phrase: SPARSE,
            ring: 2.5,
            ..base.clone()
        },
        Scene {
            name: "rooms--medium-louder",
            aim: "more of the medium",
            what: "the medium pushes the membrane four times as hard",
            push: 0.000_2,
            ..base.clone()
        },
        Scene {
            name: "rooms--pacemaker-next-door",
            aim: "a beat behind the wall",
            what: "a slow medium (800 steps a second) with a pacemaker in the left room only: its beat thumps that room's membrane and leaks through the gaps, while hits pluck either room",
            layout: rooms(Layout::even(0.08), 6).pacemaker(16.0, 30.0, 4.0, 0.5, 0.05),
            clock: Clock::Fixed(800.0),
            push: 0.06,
            back: 0.0,
            ..base.clone()
        },
    ]
}

/// The fifth round. The owner found rounds three and four "slight variations of the same stuff", and measurement
/// agrees (nearest neighbours 0.10 to 0.28 apart in tone and 0.02 to 0.09 in rhythm, of 1.41). This round changes
/// one thing in kind per render: what is moved (a plate, a harp of strings), how the medium acts on it (as weight,
/// as a damper, against a stop), what the medium is (one that keeps what a hit did), and the time scale (from one
/// step per sample to fronts that take seconds). Only the standout is kept, as the single reference.
fn fifth_round() -> Vec<Scene> {
    let rooms = |l: Layout| l.wall(0, 8, 14).wall(32, 40, 46).floor(0);
    let three =
        |l: Layout| l.pacemaker(12.0, 12.0, 4.0, 0.5, 0.04).pacemaker(44.0, 20.0, 4.0, 0.5, 0.08).pacemaker(28.0, 50.0, 4.0, 0.5, 0.13);
    let base = Scene {
        kind: Kind::Coupled,
        name: "",
        aim: "",
        what: "",
        layout: Layout::even(0.08),
        waves_at_the_start: false,
        broken_notes: false,
        phrase: HITS,
        clock: AUDIO,
        pluck: true,
        push: 0.000_05,
        back: 1.0,
        clamp: false,
        ring: 0.5,
        body: Body::Membrane,
        load: 0.0,
        choke: 0.0,
        rattle: 0.0,
        even_push: false,
    };
    vec![
        Scene {
            name: "reference--struck-in-rooms",
            aim: "the standout, unchanged",
            what: "a membrane clamped by the walls of two rooms, plucked; the medium wakes where the membrane moves and pushes back",
            layout: rooms(Layout::even(0.08).uneven(0.04, 0.13)),
            clamp: true,
            ..base.clone()
        },
        Scene {
            name: "harp--a-ring-strums-the-strings",
            aim: "another body: strings; a slow medium",
            what: "sixty-four strings in eight pitches of a scale on the key. Nothing plucks them: each note sends one ring through a slow medium (600 steps a second), and the ring strums the strings as it crosses them, outwards both ways from the key's row, then again where it meets itself",
            phrase: SPARSE,
            clock: Clock::Fixed(600.0),
            pluck: false,
            push: 0.3,
            back: 0.0,
            ring: 3.0,
            body: Body::Harp,
            even_push: true,
            ..base.clone()
        },
        Scene {
            name: "harp--spirals-turn",
            aim: "another body: strings; a figure that repeats by itself",
            what: "the same strings under spirals that turn in a slow medium (400 steps a second): each turn strums a figure, the same one until a note's ring disturbs the spirals",
            waves_at_the_start: true,
            phrase: LONG,
            clock: Clock::Fixed(400.0),
            pluck: false,
            push: 0.3,
            back: 0.0,
            ring: 2.0,
            body: Body::Harp,
            ..base.clone()
        },
        Scene {
            name: "plate--struck-sheet",
            aim: "another body: a stiff plate",
            what: "a stiff plate with almost no tension, struck and left to ring four seconds: partials crowded at the bottom and far apart at the top; the medium wakes under the hit and pushes back",
            phrase: SPARSE,
            ring: 4.0,
            body: Body::Plate(0.004),
            ..base.clone()
        },
        Scene {
            name: "plate--beaten-by-pacemakers",
            aim: "another body, beaten instead of struck",
            what: "the plate with no pluck: three pacemakers of different period send rings through a slow medium (800 steps a second) and every front knocks on the plate",
            layout: three(Layout::even(0.08)),
            phrase: LONG,
            clock: Clock::Fixed(800.0),
            pluck: false,
            push: 0.06,
            back: 0.0,
            ring: 1.5,
            body: Body::Plate(0.004),
            ..base.clone()
        },
        Scene {
            name: "weight--the-ring-bends-the-drum",
            aim: "the medium as weight, not as a push",
            what: "a plucked membrane ringing three seconds while the note's ring crosses a slow medium (1200 steps a second): where the medium is raised the membrane is seven times heavier, so its partials sink and come back as the ring passes. The medium does not push at all",
            phrase: SPARSE,
            clock: Clock::Fixed(1200.0),
            push: 0.0,
            back: 0.0,
            ring: 3.0,
            load: 6.0,
            ..base.clone()
        },
        Scene {
            name: "damper--pacemakers-chop-a-ringing-drum",
            aim: "the medium as a damper",
            what: "a plucked membrane ringing four seconds over three pacemakers in a slow medium (800 steps a second): each passing front damps the membrane under it, so the ring is cut into pieces by the beat, differently at the two pickups",
            layout: three(Layout::even(0.08)),
            phrase: SPARSE,
            clock: Clock::Fixed(800.0),
            push: 0.0,
            back: 0.0,
            ring: 4.0,
            choke: 12.0,
            ..base.clone()
        },
        Scene {
            name: "memory--hits-rewrite-the-drum",
            aim: "another medium: one that keeps what a hit did",
            what: "a medium with two stable states: each hit flips a patch at its key's place, and the patch stays. Flipped cells weigh the membrane down eleven times, so every hit retunes the drum for all the hits after it; the same key struck again does not sound the same",
            layout: Layout::bistable(0.08),
            clock: Clock::Fixed(2400.0),
            push: 0.0,
            back: 0.0,
            ring: 0.8,
            load: 10.0,
            ..base.clone()
        },
        Scene {
            name: "stop--the-rooms-knock",
            aim: "something to knock against",
            what: "the reference with a stop just above the membrane: a hit hard enough makes it knock, and what the medium adds decides how long it keeps knocking",
            layout: rooms(Layout::even(0.08).uneven(0.04, 0.13)),
            clamp: true,
            rattle: 0.08,
            ..base.clone()
        },
        Scene {
            name: "burst--dead-drum-live-medium",
            aim: "the medium is nearly all of the sound",
            what: "a membrane that rings only a twentieth of a second, and a medium that pushes twenty times as hard: a hit is a thud, and then the burst of whatever the hit woke",
            push: 0.001,
            ring: 0.05,
            ..base.clone()
        },
        Scene {
            name: "footsteps--fronts-that-take-seconds",
            aim: "the slowest time scale",
            what: "three pacemakers in a medium at 150 steps a second, no pluck: a ring takes seconds to cross the field and knocks on the membrane column by column, eight times a second, while the three sources drift against each other",
            layout: three(Layout::even(0.08)),
            phrase: LONG,
            clock: Clock::Fixed(150.0),
            pluck: false,
            push: 0.3,
            back: 0.0,
            ring: 0.3,
            ..base.clone()
        },
    ]
}

fn scenes() -> Vec<Scene> {
    let base = Scene {
        kind: Kind::Events,
        name: "",
        aim: "",
        what: "",
        layout: Layout::even(0.08),
        waves_at_the_start: false,
        broken_notes: false,
        phrase: LONG,
        clock: Clock::Fixed(2400.0),
        pluck: true,
        push: 0.000_4,
        back: 0.3,
        clamp: false,
        ring: 0.5,
        body: Body::Membrane,
        load: 0.0,
        choke: 0.0,
        rattle: 0.0,
        even_push: false,
    };
    // Two closed rooms side by side (walls at columns 0 and 32, a floor at row 0), joined by one gap in each wall.
    let rooms = |l: Layout| l.wall(0, 8, 14).wall(32, 40, 46).floor(0);
    vec![
        Scene { name: "as-chosen", aim: "reference", what: "the first round's render: six broken fronts at the start curl into spirals; 2400 steps a second", waves_at_the_start: true, ..base.clone() },
        Scene {
            name: "single-rings",
            aim: "isolated percussion",
            what: "the medium rests; each note sends one ring out from its key's place, which meets itself round the torus and dies; 1200 steps a second. Notes in quick succession find the medium refractory",
            phrase: HITS,
            clock: Clock::Fixed(1200.0),
            ..base.clone()
        },
        Scene {
            name: "rings-in-rooms",
            aim: "isolated percussion, rhythmic bursts",
            what: "the same in two rooms joined by two gaps: a ring breaks on the walls, passes a gap and comes back; 1200 steps a second",
            layout: rooms(Layout::even(0.08)),
            phrase: HITS,
            clock: Clock::Fixed(1200.0),
            ..base.clone()
        },
        Scene {
            name: "one-pacemaker",
            aim: "rhythmic bursts",
            what: "a patch that fires by itself sends ring after ring into a resting medium; notes add rings of their own, which collide with them",
            layout: Layout::even(0.08).pacemaker(20.0, 40.0, 4.0, 0.5, 0.08),
            ..base.clone()
        },
        Scene {
            name: "two-pacemakers-two-rooms",
            aim: "emergent polyrhythms",
            what: "two rooms joined by two gaps, a pacemaker in each with a different recovery (0.05 and 0.11), so a different period, at 800 steps a second; each room hears the other through the gaps",
            layout: rooms(Layout::even(0.08)).pacemaker(16.0, 30.0, 4.0, 0.5, 0.05).pacemaker(48.0, 34.0, 4.0, 0.5, 0.11),
                        clock: Clock::Fixed(800.0),
            ..base.clone()
        },
        Scene {
            name: "three-pacemakers",
            aim: "emergent polyrhythms",
            what: "three pacemakers of different recovery (0.04, 0.08, 0.13) in one open medium at 800 steps a second: their rings annihilate where they meet, and the fastest slowly takes the field",
            layout: Layout::even(0.08).pacemaker(12.0, 12.0, 4.0, 0.5, 0.04).pacemaker(44.0, 20.0, 4.0, 0.5, 0.08).pacemaker(28.0, 50.0, 4.0, 0.5, 0.13),
                        clock: Clock::Fixed(800.0),
            ..base.clone()
        },
        Scene {
            name: "spirals-on-obstacles",
            aim: "emergent polyrhythms, sustained texture",
            what: "three obstacles of different size; the broken fronts of the start curl and may pin to them, each turning at a rate set by what it turns round",
            layout: Layout::even(0.08).obstacle(14.0, 16.0, 2.0).obstacle(44.0, 22.0, 4.5).obstacle(26.0, 48.0, 7.5),
            waves_at_the_start: true,
            ..base.clone()
        },
        Scene {
            name: "uneven-medium",
            aim: "sustained texture, unpredictable transients",
            what: "recovery varies smoothly between 0.03 and 0.14 over the field: wave trains break where a slow region cannot follow a fast one",
            layout: Layout::even(0.08).uneven(0.03, 0.14),
            waves_at_the_start: true,
            ..base.clone()
        },
        Scene {
            name: "graded-medium-notes-plant-spirals",
            aim: "evolving, intermittent",
            what: "recovery rises from 0.035 at the sides to 0.13 in the middle; the medium rests until a note, and each note plants a broken front at its key's place",
            layout: Layout::even(0.08).graded(0.035, 0.13),
            broken_notes: true,
            ..base.clone()
        },
        Scene {
            name: "waves-at-the-key",
            aim: "a playable pitch from the waves themselves",
            what: "as chosen, but the medium's clock follows the key: a front crosses one column of cells per cycle of the key (18.53 steps), so the tone of the wave's own speed lands on the note",
            waves_at_the_start: true,
            clock: Clock::Key(18.53),
            ..base.clone()
        },
        Scene {
            kind: Kind::Coupled,
            name: "as-chosen",
            aim: "reference",
            what: "the first round's render: one step of the medium per sample on A2, a pluck per note, weak coupling both ways",
            waves_at_the_start: true,
            clock: AUDIO,
            push: 0.000_05,
            ..base.clone()
        },
        Scene {
            kind: Kind::Coupled,
            name: "struck-membrane-wakes-the-medium",
            aim: "isolated percussion",
            what: "the medium rests and is not touched by the note: only the pluck's wave on the membrane can excite it (a strong push back), and what fires pushes the membrane a little in turn. A second hit soon after finds cells refractory",
            phrase: HITS,
            clock: AUDIO,
            back: 1.0,
            push: 0.000_05,
            ..base.clone()
        },
        Scene {
            kind: Kind::Coupled,
            name: "struck-in-rooms",
            aim: "isolated percussion, evolving resonances",
            what: "the same with walls that clamp the membrane too: two drums of odd shape joined by gaps, in a medium of uneven recovery",
            layout: rooms(Layout::even(0.08).uneven(0.04, 0.13)),
            phrase: HITS,
            clock: AUDIO,
            back: 1.0,
            push: 0.000_05,
            clamp: true,
            ..base.clone()
        },
        Scene {
            kind: Kind::Coupled,
            name: "pacemakers-beat-the-membrane",
            aim: "rhythmic bursts, emergent polyrhythms",
            what: "no pluck: three pacemakers of different period send rings through a slow medium (800 steps a second) and every passing front thumps the membrane, which is tuned by the held key",
            layout: Layout::even(0.08).pacemaker(12.0, 12.0, 4.0, 0.5, 0.04).pacemaker(44.0, 20.0, 4.0, 0.5, 0.08).pacemaker(28.0, 50.0, 4.0, 0.5, 0.13),
            pluck: false,
            push: 0.06,
            clock: Clock::Fixed(800.0),
            back: 0.0,
            ..base.clone()
        },
        Scene {
            kind: Kind::Coupled,
            name: "two-way-uneven",
            aim: "sustained texture, evolving resonances",
            what: "audio-rate medium of uneven recovery with spirals from the start, coupled strongly both ways: the membrane's waves can start and stop excitation, and the excitation drives the membrane",
            layout: Layout::even(0.08).uneven(0.03, 0.14),
            waves_at_the_start: true,
            clock: AUDIO,
            back: 0.9,
            ..base.clone()
        },
        Scene {
            kind: Kind::Coupled,
            name: "spirals-on-obstacles",
            aim: "sustained texture, evolving resonances",
            what: "audio-rate medium with three obstacles that also clamp the membrane; spirals from the start; a pluck per note",
            layout: Layout::even(0.08).obstacle(14.0, 16.0, 2.0).obstacle(44.0, 22.0, 4.5).obstacle(26.0, 48.0, 7.5),
            waves_at_the_start: true,
            clock: AUDIO,
            clamp: true,
            ..base.clone()
        },
        Scene {
            kind: Kind::Coupled,
            name: "slow-medium-two-way",
            aim: "evolving resonances (found: it locks into a pulse)",
            what: "a slow medium (4800 steps a second) of uneven recovery, resting; a note plucks the membrane and plants a broken front; strong coupling both ways, so the ringing membrane keeps re-exciting cells as they recover",
            layout: Layout::even(0.08).uneven(0.04, 0.13),
            broken_notes: true,
            clock: Clock::Fixed(4800.0),
            push: 0.004,
            back: 1.0,
            ..base.clone()
        },
    ]
}

pub fn run(args: &Args) -> Res<()> {
    let round = args.get("--round").unwrap_or("2");
    // The third and fourth rounds are named and scaled alike.
    let third = round != "2";
    let out_dir = PathBuf::from(args.get("--out").unwrap_or(match round {
        "3" => "artifacts/excitable3",
        "4" => "artifacts/excitable4",
        "5" => "artifacts/excitable5",
        _ => "artifacts/excitable",
    }));
    std::fs::create_dir_all(out_dir.join("controls"))?;
    let only = args.get("--only");
    let scenes: Vec<Scene> = match round {
        "3" => third_round(),
        "4" => fourth_round(),
        "5" => fifth_round(),
        _ => scenes(),
    }
    .into_iter()
    .filter(|s| only.is_none_or(|o| s.name.contains(o)))
    .collect();
    let jobs: Vec<(usize, bool)> = (0..scenes.len()).flat_map(|i| [(i, false), (i, true)]).collect();
    let done = parallel(&jobs, |(i, frozen)| {
        let scene = &scenes[*i];
        let out = if scene.kind == Kind::Events { events(scene, *frozen) } else { coupled(scene, *frozen) };
        assert!(out.l.iter().chain(out.r.iter()).all(|x| x.is_finite()), "{}: not finite", scene.name);
        out
    });
    let rms = |l: &[f64], r: &[f64], a: usize, b: usize| {
        (l[a..b].iter().chain(r[a..b].iter()).map(|x| x * x).sum::<f64>() / (2 * (b - a)) as f64).sqrt()
    };
    let mut report = String::from(
        "# The excitable medium: offline experiments\n\n`cargo xtask excitable` (the second round) or `cargo xtask excitable --round 3` (the third). Files to listen to;\nnothing here is in the plugin. Each file is scaled to a common level (the second round to −20 dBFS RMS, the third\nto −23 dB A-weighted; peak at most 0.95); its control (the medium frozen once the first note has begun)\nis in `controls/` at the same gain.\n\n*Level by ten seconds*: RMS of each sixth of the file after scaling, dBFS: how the sound comes and goes. *Excited*:\nthe share of the medium that is firing, lowest and highest over the minute. *Loudest moment over the whole*: peak\nagainst RMS. *Control*: RMS of the frozen control against the render.\n\n| File | aimed at | level by ten seconds | excited | loudest moment over the whole | control | strikes or steps | what happens |\n|---|---|---|---|---:|---:|---:|---|\n",
    );
    for (i, scene) in scenes.iter().enumerate() {
        let (live, control) = (&done[2 * i], &done[2 * i + 1]);
        let frames = live.l.len();
        let raw = rms(&live.l, &live.r, 0, frames);
        let peak = live.l.iter().chain(live.r.iter()).fold(0.0f64, |m, x| m.max(x.abs()));
        // The third round is scaled by A-weighted level: two renders of the second were nearly all below 200 Hz and
        // came out "almost inaudible" at the same RMS as the others.
        let weighted = analysis::features(
            &Stereo {
                l: live.l.iter().map(|x| (x / peak.max(1e-30)) as f32).collect(),
                r: live.r.iter().map(|x| (x / peak.max(1e-30)) as f32).collect(),
            },
            FS,
            4096,
        )
        .a_weighted_db;
        let gain = if raw <= 0.0 {
            0.0
        } else if third {
            (10f64.powf((-23.0 - weighted) / 20.0) / peak).min(0.95 / peak)
        } else {
            (0.1 / raw).min(0.95 / peak)
        };
        let kind = if scene.kind == Kind::Events { "events" } else { "coupled" };
        let file = if third { format!("{}.wav", scene.name) } else { format!("{kind}--{}.wav", scene.name) };
        for (d, path) in [(live, out_dir.join(&file)), (control, out_dir.join("controls").join(&file))] {
            let audio = Stereo {
                l: d.l.iter().map(|x| (x * gain).clamp(-1.0, 1.0) as f32).collect(),
                r: d.r.iter().map(|x| (x * gain).clamp(-1.0, 1.0) as f32).collect(),
            };
            write_wav(&path, &audio, FS as u32)?;
        }
        let sixths: Vec<String> =
            (0..6).map(|k| format!("{:.0}", analysis::db(gain * rms(&live.l, &live.r, k * frames / 6, (k + 1) * frames / 6)))).collect();
        let (lo, hi) = (live.excited.iter().cloned().fold(f64::MAX, f64::min), live.excited.iter().cloned().fold(0.0, f64::max));
        writeln!(
            report,
            "| `{file}` | {} | {} | {:.0} … {:.0} % | {:.0} dB | {:.0} dB | {} | {} |",
            scene.aim,
            sixths.join(" "),
            100.0 * lo,
            100.0 * hi,
            analysis::db(peak / raw.max(1e-30)),
            analysis::db(rms(&control.l, &control.r, 0, frames) / raw.max(1e-30)),
            live.count,
            scene.what
        )?;
    }
    std::fs::write(out_dir.join("README.md"), &report)?;
    print!("{report}");
    Ok(())
}
