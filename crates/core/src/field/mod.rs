//! The shared chemical field (TDD §3): one 64×64 periodic Gray–Scott
//! system per instrument, owned by the audio thread.
//!
//! * [`solver`]: the positivity-preserving split substep and the envelope
//!   every candidate is checked against.
//! * [`seed`]: the deterministic initial field.
//! * [`injection`]: what a note-on does to it.
//! * [`clock`]: the sample-counted 60 Hz tick and the step budget.
//!
//! Cell `(x, y)` sits at integer coordinates, index `y·N + x`; the grid
//! wraps on both axes with period `N`.

pub mod clock;
pub mod injection;
pub mod seed;
pub mod solver;

pub use solver::{Chemistry, Violation};

/// Cells per axis. Fixed: there are no quality modes.
pub const N: usize = 64;
/// `N − 1`, for wrapping a non-negative index.
pub const MASK: usize = N - 1;
/// Cells per species.
pub const CELLS: usize = N * N;
/// The fixed time step, in model-time units.
pub const DT: f64 = 0.5;
/// Field ticks per second of processed audio.
pub const TICK_HZ: u32 = 60;
/// Most substeps one tick runs.
pub const MAX_STEPS: u32 = 16;

/// The shortest periodic displacement for a difference `d` of two cell
/// coordinates (`|d| < N`): the result is in `[−N/2, N/2]`.
#[inline(always)]
pub fn wrap_delta(d: f64) -> f64 {
    let half = (N / 2) as f64;
    if d > half {
        d - N as f64
    } else if d < -half {
        d + N as f64
    } else {
        d
    }
}

/// Statistics of the committed field, measured on demand.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct FieldStats {
    pub mean_u: f64,
    pub mean_v: f64,
    /// Population variance of `u` and of `v` over the grid.
    pub var_u: f64,
    pub var_v: f64,
    /// `Σ(u + v)`.
    pub mass: f64,
}

/// The field: the committed `u`, `v`, the candidate buffers a substep
/// writes, the pending injection, and the fault latch.
#[derive(Debug)]
pub struct Field {
    u: Box<[f64]>,
    v: Box<[f64]>,
    u_next: Box<[f64]>,
    v_next: Box<[f64]>,
    pending: injection::Pending,
    /// The seed the committed field grew from.
    seed: u16,
    /// A candidate was refused: evolution is paused until a deliberate
    /// reseed, state load or reset.
    fault: Option<Violation>,
    faults: u32,
    /// Substeps committed since the field was last initialized.
    steps: u64,
    /// Test hook: the next candidate is corrupted before it is checked.
    poison: bool,
}

impl Field {
    /// Allocates the field and writes the initial state of `seed`. Not for
    /// the audio thread.
    pub fn new(seed: u16) -> Field {
        let zeros = || vec![0.0f64; CELLS].into_boxed_slice();
        let mut f = Field {
            u: zeros(),
            v: zeros(),
            u_next: zeros(),
            v_next: zeros(),
            pending: injection::Pending::new(),
            seed,
            fault: None,
            faults: 0,
            steps: 0,
            poison: false,
        };
        f.reseed(seed);
        f
    }

    /// The reactant, row-major.
    #[inline]
    pub fn u(&self) -> &[f64] {
        &self.u
    }

    /// The product, row-major.
    #[inline]
    pub fn v(&self) -> &[f64] {
        &self.v
    }

    /// The seed the committed field grew from.
    pub fn seed(&self) -> u16 {
        self.seed
    }

    /// Model time since the field was last initialized.
    pub fn model_time(&self) -> f64 {
        self.steps as f64 * DT
    }

    /// Substeps committed since the field was last initialized.
    pub fn steps(&self) -> u64 {
        self.steps
    }

    /// The violation that paused the field, if one is latched.
    pub fn fault(&self) -> Option<Violation> {
        self.fault
    }

    /// Candidates refused so far (cumulative; not cleared by a reseed).
    pub fn faults(&self) -> u32 {
        self.faults
    }

    pub fn pending(&self) -> &injection::Pending {
        &self.pending
    }

    /// Writes the initial field of `seed` directly (six bounded patches, no
    /// warm-up) and clears the fault latch. The candidate buffer is used as
    /// scratch. The pending injection is **kept**: notes that arrived after
    /// the reseed was asked for disturb the new field (TDD §6). No allocation.
    pub fn reseed(&mut self, seed: u16) {
        seed::write_initial(seed, &mut self.u, &mut self.v, &mut self.u_next);
        self.seed = seed;
        self.fault = None;
        self.steps = 0;
        self.poison = false;
    }

    /// Host reset: [`reseed`](Self::reseed), and the pending injection, the
    /// injection marks and the fault counter are forgotten too.
    pub fn reset(&mut self, seed: u16) {
        self.reseed(seed);
        self.pending.reset();
        self.faults = 0;
    }

    /// A note-on (TDD §4.1): adds its dose to the pending transfer. The
    /// caller decides whether the field is open to it (not frozen, not
    /// paused by a fault).
    #[inline]
    pub fn inject(&mut self, key: u8, velocity: f64, amount: f64, radius: u32, tick: u32) {
        self.pending.add(key, velocity, amount, radius, tick);
    }

    /// A pulse of a held note (ADR 0006): the same dose at cell coordinates `(cx, cy)`.
    #[inline]
    pub fn inject_at(&mut self, cx: f64, cy: f64, velocity: f64, amount: f64, radius: u32, tick: u32) {
        self.pending.add_at(cx, cy, velocity, amount, radius, tick);
    }

    /// Forgets the pending injection.
    #[inline]
    pub fn discard_pending(&mut self) {
        self.pending.discard();
    }

    /// Applies the pending injection to the committed field. Returns `true`
    /// if the field changed. A field paused by a fault is not touched.
    #[inline]
    pub fn apply_pending(&mut self) -> bool {
        if self.fault.is_some() {
            self.pending.discard();
            return false;
        }
        self.pending.apply(&mut self.u, &mut self.v)
    }

    /// One substep: the candidate is computed from the committed field,
    /// checked, and committed by swapping buffers. A refused candidate
    /// changes nothing: the last good field stays, the pending injection is
    /// cleared, the fault is latched and counted, and every later call
    /// returns the same error until [`reseed`](Self::reseed) or
    /// [`reset`](Self::reset).
    #[inline]
    pub fn step(&mut self, chemistry: &Chemistry) -> Result<(), Violation> {
        if let Some(v) = self.fault {
            return Err(v);
        }
        let k = solver::Coefficients::new(chemistry);
        solver::substep(&k, &self.u, &self.v, &mut self.u_next, &mut self.v_next);
        if self.poison {
            self.poison = false;
            self.v_next[CELLS / 2] = f64::NAN;
        }
        match solver::check(&self.u_next, &self.v_next) {
            Ok(_) => {
                std::mem::swap(&mut self.u, &mut self.u_next);
                std::mem::swap(&mut self.v, &mut self.v_next);
                self.steps += 1;
                Ok(())
            }
            Err(violation) => {
                self.fault = Some(violation);
                self.faults = self.faults.saturating_add(1);
                self.pending.discard();
                Err(violation)
            }
        }
    }

    /// Mean, variance and mass of the committed field. One pass.
    pub fn stats(&self) -> FieldStats {
        let (mut su, mut sv, mut suu, mut svv) = (0.0, 0.0, 0.0, 0.0);
        for i in 0..CELLS {
            let (a, b) = (self.u[i], self.v[i]);
            su += a;
            sv += b;
            suu += a * a;
            svv += b * b;
        }
        let n = CELLS as f64;
        let (mu, mv) = (su / n, sv / n);
        FieldStats { mean_u: mu, mean_v: mv, var_u: (suu / n - mu * mu).max(0.0), var_v: (svv / n - mv * mv).max(0.0), mass: su + sv }
    }

    /// Test hook: the next candidate holds a NaN, so the fault path (which
    /// admitted settings never reach) runs through the production code.
    #[doc(hidden)]
    pub fn poison(&mut self) {
        self.poison = true;
    }

    /// Test hook: overwrites the committed field.
    #[doc(hidden)]
    pub fn set_cells(&mut self, u: &[f64], v: &[f64]) {
        self.u.copy_from_slice(u);
        self.v.copy_from_slice(v);
    }
}
