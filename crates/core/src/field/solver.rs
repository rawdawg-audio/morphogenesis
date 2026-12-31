//! The Gray–Scott substep (TDD §3.2): a bounded first-order Lie split.
//!
//! ```text
//! 1. diffusion   U = (1 − 4αu)·u + αu·(uL + uR + uT + uB)        αu = Du·dt
//!                V = (1 − 4αv)·v + αv·(vL + vR + vT + vB)        αv = Dv·dt
//! 2. reaction    q = dt·V²,  U_r = U/(1 + q),  d = U − U_r,  V_r = V + d
//! 3. feed/kill   u' = (1 − a) + a·U_r,  v' = b·V_r
//!                a = exp(−F·dt),  b = exp(−(F + k)·dt)
//! ```
//!
//! Every stage reads the old arrays and writes the candidate arrays: there
//! is no in-place update. Stage 1 is a convex combination (weights are
//! non-negative because `αu ≤ 0.12`, `αv ≤ 0.09`), stage 2 moves a
//! non-negative amount `d ≤ U` from `u` to `v`, stage 3 is the exact flow
//! of the linear part. So `u, v ≥ 0` by the algebra, with no clipping, and
//! `Σ(u + v) ≤ N²` is preserved. Nothing here clamps a concentration.
//!
//! One guard against underflow: a product concentration below
//! [`V_FLOOR`] (1e-30) is taken as exactly zero in stage 3. Without it an
//! extinct field decays through the subnormal range, where arithmetic can
//! be a hundred times slower, for hundreds of model-time units. It removes
//! less than `N²·1e-30` of mass per step, in the direction the removal term
//! acts anyway, and cannot make a value negative (ADR 0003).

use super::{CELLS, DT, N};

/// The four chemical parameters of one substep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chemistry {
    /// Feed `F`.
    pub feed: f64,
    /// Kill `k`.
    pub kill: f64,
    /// Diffusion of `u`.
    pub du: f64,
    /// Diffusion of `v` (`Du · R`).
    pub dv: f64,
}

impl Chemistry {
    /// From the four parameters as the patch holds them.
    #[inline]
    pub fn new(feed: f64, kill: f64, du: f64, ratio: f64) -> Chemistry {
        Chemistry { feed, kill, du, dv: du * ratio }
    }
}

/// The constants of one substep, computed once per substep.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Coefficients {
    /// `αu = Du·dt`.
    pub au: f64,
    /// `αv = Dv·dt`.
    pub av: f64,
    /// `1 − 4αu`.
    pub cu: f64,
    /// `1 − 4αv`.
    pub cv: f64,
    /// `a = exp(−F·dt)`.
    pub a: f64,
    /// `1 − a`.
    pub one_minus_a: f64,
    /// `b = exp(−(F + k)·dt)`.
    pub b: f64,
    /// The time step.
    pub dt: f64,
}

impl Coefficients {
    /// For the instrument's fixed step [`DT`].
    #[inline]
    pub fn new(c: &Chemistry) -> Coefficients {
        Coefficients::with_dt(c, DT)
    }

    /// For another step (the convergence tests halve it).
    #[inline]
    pub fn with_dt(c: &Chemistry, dt: f64) -> Coefficients {
        let (au, av) = (c.du * dt, c.dv * dt);
        let a = (-c.feed * dt).exp();
        Coefficients { au, av, cu: 1.0 - 4.0 * au, cv: 1.0 - 4.0 * av, a, one_minus_a: 1.0 - a, b: (-(c.feed + c.kill) * dt).exp(), dt }
    }
}

/// One cell of the substep from its own value and its four neighbours.
#[inline(always)]
fn cell(k: &Coefficients, uc: f64, un: f64, vc: f64, vn: f64) -> (f64, f64) {
    // 1. diffusion (`un`, `vn` are the sums of the four neighbours).
    let u = k.cu * uc + k.au * un;
    let v = k.cv * vc + k.av * vn;
    // 2. frozen-V implicit donor transfer.
    let q = k.dt * v * v;
    let ur = u / (1.0 + q);
    let d = u - ur;
    let vr = v + d;
    // 3. exact linear feed and removal.
    let vk = k.b * vr;
    (k.one_minus_a + k.a * ur, if vk < V_FLOOR { 0.0 } else { vk })
}

/// One substep on a periodic `n × n` grid (row-major, `n` a power of two):
/// reads `u`, `v`, writes `un`, `vn`.
#[inline]
pub fn substep_n(n: usize, k: &Coefficients, u: &[f64], v: &[f64], un: &mut [f64], vn: &mut [f64]) {
    let mask = n - 1;
    debug_assert!(n.is_power_of_two() && u.len() == n * n && v.len() == n * n && un.len() == n * n && vn.len() == n * n);
    for y in 0..n {
        let (row, up, down) = (y * n, ((y + mask) & mask) * n, ((y + 1) & mask) * n);
        let (uc, ut, ub) = (&u[row..row + n], &u[up..up + n], &u[down..down + n]);
        let (vc, vt, vb) = (&v[row..row + n], &v[up..up + n], &v[down..down + n]);
        let (ou, ov) = (&mut un[row..row + n], &mut vn[row..row + n]);
        // The two wrapping columns, then the interior with plain neighbours.
        for x in [0, mask] {
            let (l, r) = ((x + mask) & mask, (x + 1) & mask);
            let (a, b) = cell(k, uc[x], (uc[l] + uc[r]) + (ut[x] + ub[x]), vc[x], (vc[l] + vc[r]) + (vt[x] + vb[x]));
            ou[x] = a;
            ov[x] = b;
        }
        for x in 1..mask {
            let (a, b) = cell(k, uc[x], (uc[x - 1] + uc[x + 1]) + (ut[x] + ub[x]), vc[x], (vc[x - 1] + vc[x + 1]) + (vt[x] + vb[x]));
            ou[x] = a;
            ov[x] = b;
        }
    }
}

/// One substep on the instrument's 64×64 grid.
#[inline]
pub fn substep(k: &Coefficients, u: &[f64], v: &[f64], un: &mut [f64], vn: &mut [f64]) {
    debug_assert!(u.len() == CELLS);
    substep_n(N, k, u, v, un, vn);
}

/// A product concentration below this is exactly zero after a substep (an
/// underflow guard, not a clamp of a valid value).
pub const V_FLOOR: f64 = 1.0e-30;

/// Largest admitted `u`: 1 in exact arithmetic, with room for rounding.
pub const U_MAX: f64 = 1.0 + 1.0e-9;
/// Largest admitted total mass `Σ(u + v)` and single `v`: `N²` in exact
/// arithmetic, with room for rounding.
pub const MASS_MAX: f64 = CELLS as f64 * (1.0 + 1.0e-7);

/// Why a candidate field was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Violation {
    /// A value that is not a finite number.
    NonFinite,
    /// A negative concentration.
    Negative,
    /// `u` above [`U_MAX`].
    UAboveOne,
    /// Total mass (or a single `v`) above [`MASS_MAX`].
    Mass,
}

/// What [`check`] measured.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sums {
    /// `Σ(u + v)`.
    pub mass: f64,
    pub u_min: f64,
    pub u_max: f64,
    pub v_min: f64,
    pub v_max: f64,
}

/// Measures a field and tests the admitted envelope (TDD §3.2): everything
/// finite, `u, v ≥ 0`, `u ≤ 1 + 1e−9`, `v` and `Σ(u + v)` at most
/// `N²·(1 + 1e−7)`. The sum runs in eight fixed lanes, so its value does
/// not depend on anything but the field.
#[inline]
pub fn check(u: &[f64], v: &[f64]) -> Result<Sums, Violation> {
    const L: usize = 8;
    let mut sum = [0.0f64; L];
    let (mut ulo, mut uhi, mut vlo, mut vhi) = ([f64::INFINITY; L], [f64::NEG_INFINITY; L], [f64::INFINITY; L], [f64::NEG_INFINITY; L]);
    for (cu, cv) in u.as_chunks::<L>().0.iter().zip(v.as_chunks::<L>().0.iter()) {
        for i in 0..L {
            let (a, b) = (cu[i], cv[i]);
            sum[i] += a + b;
            ulo[i] = if a < ulo[i] { a } else { ulo[i] };
            uhi[i] = if a > uhi[i] { a } else { uhi[i] };
            vlo[i] = if b < vlo[i] { b } else { vlo[i] };
            vhi[i] = if b > vhi[i] { b } else { vhi[i] };
        }
    }
    let fold = |a: &[f64; L], less: bool| a.iter().fold(a[0], |m, x| if (less && *x < m) || (!less && *x > m) { *x } else { m });
    let mass = ((sum[0] + sum[1]) + (sum[2] + sum[3])) + ((sum[4] + sum[5]) + (sum[6] + sum[7]));
    let s = Sums { mass, u_min: fold(&ulo, true), u_max: fold(&uhi, false), v_min: fold(&vlo, true), v_max: fold(&vhi, false) };
    // A NaN or an infinity anywhere makes the sum non-finite (the terms are
    // not negative otherwise, so nothing cancels).
    if !mass.is_finite() {
        return Err(Violation::NonFinite);
    }
    if s.u_min < 0.0 || s.v_min < 0.0 {
        return Err(Violation::Negative);
    }
    if s.u_max > U_MAX {
        return Err(Violation::UAboveOne);
    }
    if mass > MASS_MAX || s.v_max > MASS_MAX {
        return Err(Violation::Mass);
    }
    Ok(s)
}
