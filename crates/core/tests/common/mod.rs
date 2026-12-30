//! The independent reference ("oracle") for the numerical tests.
//!
//! Nothing here calls the production solver, seed, injection or readout
//! code: each function is written again from the equations of the TDD, in
//! the most direct form (modulo indices, staged arrays, library `sin`/`cos`,
//! direct sums instead of FFTs), so that a production defect and a
//! reference defect would have to be the same mistake to cancel.
#![allow(dead_code)]

use std::f64::consts::PI;

/// A periodic `n × n` field pair, row-major.
#[derive(Clone, Debug, PartialEq)]
pub struct Grid {
    pub n: usize,
    pub u: Vec<f64>,
    pub v: Vec<f64>,
}

impl Grid {
    pub fn uniform(n: usize, u: f64, v: f64) -> Grid {
        Grid { n, u: vec![u; n * n], v: vec![v; n * n] }
    }

    #[inline]
    pub fn at(&self, x: i64, y: i64) -> usize {
        let n = self.n as i64;
        (y.rem_euclid(n) * n + x.rem_euclid(n)) as usize
    }

    pub fn mass(&self) -> f64 {
        self.u.iter().sum::<f64>() + self.v.iter().sum::<f64>()
    }
}

/// The four chemical parameters.
#[derive(Clone, Copy, Debug)]
pub struct Chem {
    pub f: f64,
    pub k: f64,
    pub du: f64,
    pub dv: f64,
}

/// The five-point Laplacian of `a` at `(x, y)` with spacing 1 and periodic boundaries.
pub fn laplacian(g: &Grid, a: &[f64], x: i64, y: i64) -> f64 {
    a[g.at(x - 1, y)] + a[g.at(x + 1, y)] + a[g.at(x, y - 1)] + a[g.at(x, y + 1)] - 4.0 * a[g.at(x, y)]
}

/// Stage 1 of the split alone: explicit diffusion of both species.
pub fn diffuse(g: &Grid, c: &Chem, dt: f64) -> Grid {
    let mut out = g.clone();
    for y in 0..g.n as i64 {
        for x in 0..g.n as i64 {
            let i = g.at(x, y);
            out.u[i] = g.u[i] + c.du * dt * laplacian(g, &g.u, x, y);
            out.v[i] = g.v[i] + c.dv * dt * laplacian(g, &g.v, x, y);
        }
    }
    out
}

/// Stage 2 alone: the frozen-V implicit donor transfer, `d = U·q/(1 + q)`, `q = dt·V²`.
pub fn react(g: &Grid, dt: f64) -> Grid {
    let mut out = g.clone();
    for i in 0..g.u.len() {
        let q = dt * g.v[i] * g.v[i];
        let d = g.u[i] * q / (1.0 + q);
        out.u[i] = g.u[i] - d;
        out.v[i] = g.v[i] + d;
    }
    out
}

/// Stage 3 alone: the exact flow of `du/dt = F(1 − u)`, `dv/dt = −(F + k)v`.
pub fn feed(g: &Grid, c: &Chem, dt: f64) -> Grid {
    let mut out = g.clone();
    let (a, b) = ((-c.f * dt).exp(), (-(c.f + c.k) * dt).exp());
    for i in 0..g.u.len() {
        out.u[i] = 1.0 - a * (1.0 - g.u[i]);
        out.v[i] = b * g.v[i];
    }
    out
}

/// One split step of the TDD, stage after stage.
pub fn split_step(g: &Grid, c: &Chem, dt: f64) -> Grid {
    feed(&react(&diffuse(g, c, dt), dt), c, dt)
}

/// The right-hand side of the semi-discrete Gray–Scott system.
fn rhs(g: &Grid, c: &Chem) -> (Vec<f64>, Vec<f64>) {
    let mut du = vec![0.0; g.u.len()];
    let mut dv = vec![0.0; g.v.len()];
    for y in 0..g.n as i64 {
        for x in 0..g.n as i64 {
            let i = g.at(x, y);
            let (u, v) = (g.u[i], g.v[i]);
            let uvv = u * v * v;
            du[i] = c.du * laplacian(g, &g.u, x, y) - uvv + c.f * (1.0 - u);
            dv[i] = c.dv * laplacian(g, &g.v, x, y) + uvv - (c.f + c.k) * v;
        }
    }
    (du, dv)
}

fn axpy(g: &Grid, k: &(Vec<f64>, Vec<f64>), h: f64) -> Grid {
    let mut out = g.clone();
    for i in 0..g.u.len() {
        out.u[i] = g.u[i] + h * k.0[i];
        out.v[i] = g.v[i] + h * k.1[i];
    }
    out
}

/// One classical Runge–Kutta step of the unsplit system: the finer
/// reference of the convergence tests.
pub fn rk4_step(g: &Grid, c: &Chem, dt: f64) -> Grid {
    let k1 = rhs(g, c);
    let k2 = rhs(&axpy(g, &k1, dt / 2.0), c);
    let k3 = rhs(&axpy(g, &k2, dt / 2.0), c);
    let k4 = rhs(&axpy(g, &k3, dt), c);
    let mut out = g.clone();
    for i in 0..g.u.len() {
        out.u[i] = g.u[i] + dt / 6.0 * (k1.0[i] + 2.0 * k2.0[i] + 2.0 * k3.0[i] + k4.0[i]);
        out.v[i] = g.v[i] + dt / 6.0 * (k1.1[i] + 2.0 * k2.1[i] + 2.0 * k3.1[i] + k4.1[i]);
    }
    out
}

/// `‖a − b‖₂ / max(1, ‖b‖₂)`.
pub fn relative_l2(a: &[f64], b: &[f64]) -> f64 {
    let diff: f64 = a.iter().zip(b.iter()).map(|(x, y)| (x - y) * (x - y)).sum::<f64>().sqrt();
    let norm: f64 = b.iter().map(|y| y * y).sum::<f64>().sqrt();
    diff / norm.max(1.0)
}

/// The joint error of both species against a reference: `‖(Δu, Δv)‖₂ / max(1, ‖(u, v)‖₂)`.
pub fn joint_l2(a: &Grid, b: &Grid) -> f64 {
    let diff: f64 = a.u.iter().zip(b.u.iter()).chain(a.v.iter().zip(b.v.iter())).map(|(x, y)| (x - y) * (x - y)).sum::<f64>().sqrt();
    let norm: f64 = b.u.iter().chain(b.v.iter()).map(|y| y * y).sum::<f64>().sqrt();
    diff / norm.max(1.0)
}

/// SplitMix64 as published: the state advances by the golden-ratio
/// increment, the output is the finalized state.
pub struct SplitMix(pub u64);

impl SplitMix {
    pub fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// The high 53 bits as a number in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// The shortest periodic distance between two coordinates on a ring of `n`.
pub fn ring_distance(a: f64, b: f64, n: f64) -> f64 {
    let d = (a - b).rem_euclid(n);
    d.min(n - d)
}

/// The initial field of the TDD (§3.3) for `seed`, by brute force over
/// every cell and every patch.
pub fn initial_field(seed: u16, n: usize) -> Grid {
    let mut rng = SplitMix(seed as u64);
    let mut patches = Vec::new();
    for i in 0..6 {
        let (col, row) = ((i % 3) as f64, (i / 3) as f64);
        let jx = (2.0 * rng.unit() - 1.0) * 3.0;
        let jy = (2.0 * rng.unit() - 1.0) * 3.0;
        let radius = 4.0 + 2.0 * rng.unit();
        patches.push(((col + 0.5) * n as f64 / 3.0 + jx, (row + 0.5) * n as f64 / 2.0 + jy, radius));
    }
    let mut g = Grid::uniform(n, 1.0, 0.0);
    for y in 0..n {
        for x in 0..n {
            let mut w = 0.0f64;
            for (px, py, r) in &patches {
                let (dx, dy) = (ring_distance(x as f64, *px, n as f64), ring_distance(y as f64, *py, n as f64));
                let d = (dx * dx + dy * dy).sqrt();
                if d < *r {
                    w = w.max(0.5 * (1.0 + (PI * d / r).cos()));
                }
            }
            g.u[y * n + x] = 1.0 - 0.5 * w;
            g.v[y * n + x] = 0.5 * w;
        }
    }
    g
}

/// The place of a key in the field (TDD §4.1).
pub fn key_position(key: u8, n: usize) -> (f64, f64) {
    (n as f64 * ((key % 12) as f64 + 0.5) / 12.0, n as f64 * ((key / 12) as f64 + 0.5) / 11.0)
}

/// The dose `α(x, y)` of one note at every cell, by brute force.
pub fn injection_alpha(key: u8, velocity: f64, amount: f64, radius: f64, n: usize) -> Vec<f64> {
    let (cx, cy) = key_position(key, n);
    let mut alpha = vec![0.0; n * n];
    for y in 0..n {
        for x in 0..n {
            let (dx, dy) = (ring_distance(x as f64, cx, n as f64), ring_distance(y as f64, cy, n as f64));
            let d = (dx * dx + dy * dy).sqrt();
            if d < radius {
                alpha[y * n + x] = amount * velocity * 0.5 * (1.0 + (PI * d / radius).cos());
            }
        }
    }
    alpha
}

/// The field-to-signal quantity `q` (TDD §4.2).
pub fn q_of(u: f64, v: f64, blend: f64) -> f64 {
    2.0 * ((1.0 - blend) * (1.0 - u) + blend * v / (v + 0.25)) - 1.0
}

/// `q` at field fraction `(fx, fy)`: bilinear on the torus, with explicit
/// floors and modulo indices.
pub fn bilinear(q: &[f64], n: usize, fx: f64, fy: f64) -> f64 {
    let (gx, gy) = (fx * n as f64, fy * n as f64);
    let (x0, y0) = (gx.floor(), gy.floor());
    let (tx, ty) = (gx - x0, gy - y0);
    let at = |x: f64, y: f64| q[(y as i64).rem_euclid(n as i64) as usize * n + (x as i64).rem_euclid(n as i64) as usize];
    (1.0 - ty) * ((1.0 - tx) * at(x0, y0) + tx * at(x0 + 1.0, y0)) + ty * ((1.0 - tx) * at(x0, y0 + 1.0) + tx * at(x0 + 1.0, y0 + 1.0))
}

/// The point of scan path `path` (0 circle, 1 figure eight, 2 trefoil
/// trace) at `t` radians, in field fractions.
pub fn path_point(path: usize, cx: f64, cy: f64, r: f64, t: f64) -> (f64, f64) {
    match path {
        0 => (cx + r * t.cos(), cy + r * t.sin()),
        1 => (cx + r * t.sin(), cy + r * (2.0 * t).sin()),
        _ => (cx + r * (2.0 * t).cos(), cy + r * (3.0 * t).sin()),
    }
}

/// The direct DFT of a real sequence: `X[k] = Σ x[m]·e^{−i2πkm/M}`, as `(re, im)`.
pub fn dft(x: &[f64]) -> Vec<(f64, f64)> {
    let m = x.len();
    (0..m)
        .map(|k| {
            let (mut re, mut im) = (0.0, 0.0);
            for (j, s) in x.iter().enumerate() {
                let a = -2.0 * PI * ((k * j) % m) as f64 / m as f64;
                re += s * a.cos();
                im += s * a.sin();
            }
            (re, im)
        })
        .collect()
}

/// The direct 2-D DFT of a real `n × n` field, normalized by `n²`:
/// `C(kx, ky) = (1/n²)·Σ q(x, y)·e^{−i2π(kx·x + ky·y)/n}`, index `ky·n + kx`.
pub fn dft2(q: &[f64], n: usize) -> Vec<(f64, f64)> {
    let table: Vec<(f64, f64)> =
        (0..n).map(|j| ((2.0 * PI * j as f64 / n as f64).cos(), -(2.0 * PI * j as f64 / n as f64).sin())).collect();
    let mut out = vec![(0.0, 0.0); n * n];
    for ky in 0..n {
        for kx in 0..n {
            let (mut re, mut im) = (0.0, 0.0);
            for y in 0..n {
                for x in 0..n {
                    let (c, s) = table[(kx * x + ky * y) % n];
                    re += q[y * n + x] * c;
                    im += q[y * n + x] * s;
                }
            }
            out[ky * n + kx] = (re / (n * n) as f64, im / (n * n) as f64);
        }
    }
    out
}

/// The signed wavenumber of DFT index `j` on a ring of `n`: `−n/2 … n/2 − 1`.
pub fn signed_k(j: usize, n: usize) -> f64 {
    if j < n / 2 {
        j as f64
    } else {
        j as f64 - n as f64
    }
}

/// One period of the waveform with coefficients `c[n] = (re, im)` for
/// harmonics `1 … c.len() − 1`, at `phase` in cycles, keeping harmonics up
/// to `cutoff`: `Σ 2·Re(C_n·e^{i2πn·phase})`, by direct summation.
pub fn additive(c: &[(f64, f64)], cutoff: usize, phase: f64) -> f64 {
    let mut x = 0.0;
    for (n, (re, im)) in c.iter().enumerate().skip(1) {
        if n > cutoff {
            break;
        }
        let a = 2.0 * PI * n as f64 * phase;
        x += 2.0 * (re * a.cos() - im * a.sin());
    }
    x
}

/// The Bessel function `J_n(z)` by its integral, `(1/π)·∫₀^π cos(nτ − z·sin τ) dτ`
/// (trapezoid rule, which converges geometrically for a periodic integrand).
pub fn bessel_j(n: i32, z: f64) -> f64 {
    let steps = 4096;
    let mut sum = 0.0;
    for i in 0..=steps {
        let tau = PI * i as f64 / steps as f64;
        let w = if i == 0 || i == steps { 0.5 } else { 1.0 };
        sum += w * (n as f64 * tau - z * tau.sin()).cos();
    }
    sum / steps as f64
}

/// Frequency of a MIDI key, A4 = 440 Hz.
pub fn key_hz(key: f64) -> f64 {
    440.0 * 2f64.powf((key - 69.0) / 12.0)
}

/// The difference of two frequencies in cents.
pub fn cents(measured: f64, expected: f64) -> f64 {
    1200.0 * (measured / expected).log2()
}

/// One estimate of the frequency of the sinusoid near `guess` hertz in
/// `signal`: the phase advance of the Fourier coefficient at `guess` between
/// the first and the second half. Unambiguous only within
/// `±f_s / (2·half)` of `guess`.
fn phase_advance_hz(signal: &[f64], sample_rate: f64, guess: f64) -> f64 {
    let half = signal.len() / 2;
    // The reference oscillator at `guess` runs on through both halves.
    let coefficient = |part: &[f64], start: usize| {
        let (mut re, mut im) = (0.0, 0.0);
        let n = part.len() as f64;
        for (i, s) in part.iter().enumerate() {
            // Hann window against leakage from other partials.
            let w = 0.5 - 0.5 * (2.0 * PI * i as f64 / n).cos();
            let a = 2.0 * PI * guess * (start + i) as f64 / sample_rate;
            re += w * s * a.cos();
            im -= w * s * a.sin();
        }
        (re, im)
    };
    let (a, b) = (coefficient(&signal[..half], 0), coefficient(&signal[half..2 * half], half));
    let (pa, pb) = (a.1.atan2(a.0), b.1.atan2(b.0));
    let mut d = pb - pa;
    while d > PI {
        d -= 2.0 * PI;
    }
    while d < -PI {
        d += 2.0 * PI;
    }
    guess + d / (2.0 * PI) * sample_rate / half as f64
}

/// The frequency of the sinusoid near `guess` hertz in `signal`, measured
/// from phase advances over windows of growing length: each stage narrows
/// the estimate enough for the next, longer one to be unambiguous. The
/// first window holds sixteen cycles of the guess (at least 1024 samples),
/// so a guess within 3 % is enough; the last uses the whole signal.
pub fn measure_hz(signal: &[f64], sample_rate: f64, guess: f64) -> f64 {
    let mut estimate = guess;
    let mut len = ((16.0 * sample_rate / guess).ceil() as usize).max(1024);
    loop {
        let len_now = len.min(signal.len());
        estimate = phase_advance_hz(&signal[..len_now], sample_rate, estimate);
        if len_now == signal.len() {
            return estimate;
        }
        len *= 4;
    }
}
