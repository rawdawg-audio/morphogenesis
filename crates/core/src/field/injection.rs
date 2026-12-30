//! What a note-on does to the field (TDD §4.1).
//!
//! A key has a fixed place: `cx = N·((key mod 12) + ½)/12`,
//! `cy = N·(⌊key/12⌋ + ½)/11`. A note-on adds a raised-cosine dose
//! `α(x, y) = amount · velocity · ½(1 + cos(π·d/R))` for cells closer than
//! `R` to it (periodic distance) to a per-cell pending fraction `p`, by
//! `p ← 1 − (1 − p)(1 − α)`: several notes combine in any order to the same
//! `p ≤ 1`, in fixed memory. On the next field tick one transfer
//! `d = p·u`, `u ← u − d`, `v ← v + d` is applied and `p` is cleared. The
//! transfer moves reactant to product: total mass is unchanged.

use super::{wrap_delta, CELLS, MASK, N};
use crate::trig::cos_turns;

/// Smallest and largest injection radius in cells.
pub const RADIUS_MIN: u32 = 2;
pub const RADIUS_MAX: u32 = 6;
/// Injections remembered for the editor's overlay.
pub const MARKS: usize = 8;

/// The place of `key` (0…127) in the field, in cell coordinates.
#[inline]
pub fn key_position(key: u8) -> (f64, f64) {
    let key = key.min(127) as u32;
    (N as f64 * ((key % 12) as f64 + 0.5) / 12.0, N as f64 * ((key / 12) as f64 + 0.5) / 11.0)
}

/// One note's disturbance, for the meter and the overlay.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Mark {
    /// Centre in cell coordinates.
    pub x: f32,
    pub y: f32,
    /// Radius in cells.
    pub radius: f32,
    /// Peak fraction `amount · velocity`.
    pub amount: f32,
    /// Field tick count when the note arrived (it is applied on the next tick).
    pub tick: u32,
}

/// The pending per-cell transfer fractions.
#[derive(Debug)]
pub struct Pending {
    p: Box<[f64]>,
    any: bool,
    marks: [Mark; MARKS],
    /// Notes that injected, ever (wraps): `marks[(count − 1) % MARKS]` is the newest.
    count: u32,
}

impl Default for Pending {
    fn default() -> Self {
        Self::new()
    }
}

impl Pending {
    /// Allocates. Not for the audio thread.
    pub fn new() -> Pending {
        Pending { p: vec![0.0; CELLS].into_boxed_slice(), any: false, marks: [Mark::default(); MARKS], count: 0 }
    }

    /// `true` while a transfer waits for the next tick.
    #[inline]
    pub fn any(&self) -> bool {
        self.any
    }

    /// The pending fractions, row-major.
    pub fn fractions(&self) -> &[f64] {
        &self.p
    }

    /// The remembered injections (unordered) and how many there were in all.
    pub fn marks(&self) -> (&[Mark; MARKS], u32) {
        (&self.marks, self.count)
    }

    /// Adds one note. `velocity` and `amount` are in `0..=1`, `radius` is
    /// clamped to 2…6 cells. At most 14×14 cells are visited, none twice.
    /// A dose of zero changes nothing and leaves no mark.
    pub fn add(&mut self, key: u8, velocity: f64, amount: f64, radius: u32, tick: u32) {
        let (cx, cy) = key_position(key);
        self.add_at(cx, cy, velocity, amount, radius, tick);
    }

    /// The same dose centred at cell coordinates `(cx, cy)`, anywhere on
    /// the torus (ADR 0006: the pulses of a held note).
    pub fn add_at(&mut self, cx: f64, cy: f64, velocity: f64, amount: f64, radius: u32, tick: u32) {
        let peak = amount * velocity;
        if !(peak > 0.0) {
            return;
        }
        let peak = if peak > 1.0 { 1.0 } else { peak };
        let r = radius.clamp(RADIUS_MIN, RADIUS_MAX);
        let rf = r as f64;
        // Into [0, N): a key's place is there already and is not changed by this.
        let (cx, cy) = (cx - N as f64 * (cx / N as f64).floor(), cy - N as f64 * (cy / N as f64).floor());
        // Both centres are positive: the cast is the floor.
        let (bx, by) = (cx as i64, cy as i64);
        let reach = r as i64;
        for dy in -reach..=reach + 1 {
            let y = (by + dy + N as i64) as usize & MASK;
            let ddy = wrap_delta(y as f64 - cy);
            for dx in -reach..=reach + 1 {
                let x = (bx + dx + N as i64) as usize & MASK;
                let ddx = wrap_delta(x as f64 - cx);
                let d = (ddx * ddx + ddy * ddy).sqrt();
                if d < rf {
                    let alpha = peak * 0.5 * (1.0 + cos_turns(0.5 * d / rf));
                    let p = &mut self.p[y * N + x];
                    *p = 1.0 - (1.0 - *p) * (1.0 - alpha);
                }
            }
        }
        self.any = true;
        self.marks[self.count as usize % MARKS] = Mark { x: cx as f32, y: cy as f32, radius: rf as f32, amount: peak as f32, tick };
        self.count = self.count.wrapping_add(1);
    }

    /// Applies the pending transfer to `u`, `v` and clears it. Returns
    /// `false` if nothing was pending.
    pub fn apply(&mut self, u: &mut [f64], v: &mut [f64]) -> bool {
        if !self.any {
            return false;
        }
        for i in 0..CELLS {
            let d = self.p[i] * u[i];
            u[i] -= d;
            v[i] += d;
            self.p[i] = 0.0;
        }
        self.any = false;
        true
    }

    /// Forgets what is pending (Freeze, a new seed, a state load, a fault,
    /// a refused call). The marks are kept: they describe what was played.
    pub fn discard(&mut self) {
        if self.any {
            self.p.fill(0.0);
            self.any = false;
        }
    }

    /// Forgets everything (host reset).
    pub fn reset(&mut self) {
        self.p.fill(0.0);
        self.any = false;
        self.marks = [Mark::default(); MARKS];
        self.count = 0;
    }
}
