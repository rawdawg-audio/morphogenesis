//! The World engine (ADR 0009): an excitable medium that moves a body.
//!
//! This is the direction the owner chose by ear from the offline
//! experiments of ADR 0008 (`xtask/src/excitable.rs`, fifth round), built
//! to run in the instrument. There is **no oscillator, no table, no anchor
//! and no LFO** in it. Every sample is the displacement of a simulated body
//! at two pickups; what moves the body is a pluck at the note-on and a
//! simulated medium.
//!
//! * **The medium** is FitzHugh–Nagumo on the instrument's 64×64 torus:
//!   `u' = D∇²u + u − u³/3 − v + I + s`, `v' = ε(u + 0.7 − βv)`, `D = 0.2`,
//!   Euler step 0.2. With `β = 0.8`, `I = 0` a cell rests until something
//!   excites it, fires once and needs time to recover, so excitation
//!   travels as fronts that annihilate where they meet. Cells can be closed
//!   (walls: no flux), given a stimulus above the firing threshold
//!   (pacemakers, which send out rings by themselves) or a recovery rate
//!   that varies over the field. With `β = 2`, `I = 0.35` a cell has two
//!   stable states and stays in the one a note put it in.
//! * **The body** is a membrane (a wave equation; the key is its tension),
//!   a stiff plate, or sixty-four ring strings in eight pitches of a just
//!   scale. A note plucks it at the key's place (or does not), and the
//!   medium acts on it cell by cell: it **pushes** (by how much each cell
//!   changed in the medium's last step), **weighs** (a raised cell makes
//!   the body heavier there) and **damps** (a raised cell absorbs). In
//!   some worlds the body pushes back: its displacement is a stimulus `s`.
//! * **A note** disturbs the medium at its key's place, as in the rest of
//!   the instrument, and sets the body's pitch. The body is one object, so
//!   the engine is monophonic: the last key played tunes it.
//!
//! Everything is `f32` arithmetic in a fixed order with no library
//! functions on the audio path, on arrays allocated at preparation: the
//! same input gives the same bits, whatever the block size.
//!
//! Limits that follow from the physics: the body's lowest mode is one
//! wavelength across 64 cells, so the tension that the time step can carry
//! bounds the pitch (about 500 Hz at 48 kHz; higher keys play that pitch);
//! a medium clocked by the key is stepped at most five times per sample,
//! which is that same pitch.

use crate::field::injection::key_position;
use crate::field::seed::patches;
use crate::field::{wrap_delta, N};
use crate::trig::cos_turns;

/// Worlds a patch can select; 0 is "off" (the classic engines play).
pub const WORLDS: usize = 10;
/// Their names, by index.
pub const NAMES: [&str; WORLDS + 1] = [
    "Off",
    "Struck Rooms",
    "Ring Harp",
    "Spiral Harp",
    "Struck Sheet",
    "Beaten Sheet",
    "Sinking Drum",
    "Damped Drum",
    "Remembering Drum",
    "Burst",
    "Footsteps",
];

/// A row with one cell of halo at each end (the torus's wrap).
const P: usize = N + 2;
type Row = [f32; P];
type Grid = Vec<Row>;

fn grid(value: f32) -> Grid {
    vec![[value; P]; N]
}

/// Copies the wrap into the halo cells.
fn wrap(g: &mut Grid) {
    for row in g.iter_mut() {
        row[0] = row[N];
        row[N + 1] = row[1];
    }
}

/// Sum of a row's sixty-four cells in eight fixed lanes.
#[inline]
fn row_sum(row: &Row) -> f32 {
    let mut lanes = [0.0f32; 8];
    for chunk in row[1..=N].as_chunks::<8>().0 {
        for (lane, x) in lanes.iter_mut().zip(chunk) {
            *lane += *x;
        }
    }
    lanes.iter().sum()
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Body {
    Membrane,
    /// Stiffness on A2.
    Plate(f32),
    Harp,
}

#[derive(Clone, Copy, Debug)]
enum Clock {
    /// Steps of the medium a second.
    Fixed(f64),
    /// Steps per cycle of the key.
    Key(f64),
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Shape {
    Open,
    /// Two rooms joined by two gaps.
    Rooms,
    /// Three pacemakers of different recovery.
    Pacemakers,
    /// Two stable states.
    Bistable,
}

/// One world: the settings of the fifth round's render of the same name.
#[derive(Clone, Copy, Debug)]
struct Spec {
    shape: Shape,
    /// Recovery between these two values on a smooth uneven map.
    uneven: Option<(f32, f32)>,
    /// Six broken fronts at the start, which curl into spirals.
    waves: bool,
    clock: Clock,
    pluck: bool,
    push: f32,
    back: f32,
    /// Closed cells hold the body still.
    clamp: bool,
    /// Seconds for the body to ring down while a note sounds.
    ring: f64,
    body: Body,
    load: f32,
    choke: f32,
    /// The push grows with a string's tension.
    even_push: bool,
    /// Output scale, set from the measured level of each world (see `examples/world.rs`).
    gain: f32,
}

/// One step of the medium per sample on A2 at 48 kHz.
const AUDIO: Clock = Clock::Key(48_000.0 / 110.0);

const BASE: Spec = Spec {
    shape: Shape::Open,
    uneven: None,
    waves: false,
    clock: AUDIO,
    pluck: true,
    push: 0.000_05,
    back: 1.0,
    clamp: false,
    ring: 0.5,
    body: Body::Membrane,
    load: 0.0,
    choke: 0.0,
    even_push: false,
    gain: 1.0,
};

const SPECS: [Spec; WORLDS] = [
    // Struck Rooms: the owner's standout.
    Spec { shape: Shape::Rooms, uneven: Some((0.04, 0.13)), clamp: true, gain: 1.4, ..BASE },
    // Ring Harp
    Spec {
        clock: Clock::Fixed(600.0),
        pluck: false,
        push: 0.3,
        back: 0.0,
        ring: 3.0,
        body: Body::Harp,
        even_push: true,
        gain: 0.44,
        ..BASE
    },
    // Spiral Harp
    Spec { waves: true, clock: Clock::Fixed(400.0), pluck: false, push: 0.3, back: 0.0, ring: 2.0, body: Body::Harp, gain: 1.0, ..BASE },
    // Struck Sheet
    Spec { ring: 4.0, body: Body::Plate(0.004), gain: 0.02, ..BASE },
    // Beaten Sheet
    Spec {
        shape: Shape::Pacemakers,
        clock: Clock::Fixed(800.0),
        pluck: false,
        push: 0.06,
        back: 0.0,
        ring: 1.5,
        body: Body::Plate(0.004),
        gain: 0.022,
        ..BASE
    },
    // Sinking Drum
    Spec { clock: Clock::Fixed(1200.0), push: 0.0, back: 0.0, ring: 3.0, load: 6.0, gain: 3.5, ..BASE },
    // Damped Drum
    Spec { shape: Shape::Pacemakers, clock: Clock::Fixed(800.0), push: 0.0, back: 0.0, ring: 4.0, choke: 12.0, gain: 9.5, ..BASE },
    // Remembering Drum
    Spec { shape: Shape::Bistable, clock: Clock::Fixed(2400.0), push: 0.0, back: 0.0, ring: 0.8, load: 10.0, gain: 5.0, ..BASE },
    // Burst
    Spec { push: 0.001, ring: 0.05, gain: 0.04, ..BASE },
    // Footsteps
    Spec { shape: Shape::Pacemakers, clock: Clock::Fixed(150.0), pluck: false, push: 0.3, back: 0.0, ring: 0.3, gain: 4.5, ..BASE },
];

/// The harp's eight pitches over the key.
const SCALE: [f32; 8] = [1.0, 9.0 / 8.0, 5.0 / 4.0, 4.0 / 3.0, 3.0 / 2.0, 5.0 / 3.0, 15.0 / 8.0, 2.0];
/// The medium's diffusion and time step.
const D: f32 = 0.2;
const DT: f32 = 0.2;
/// Below this the body is taken to be still and set to exactly zero.
const STILL: f32 = 1.0e-6;
/// Seconds after which a body nothing feeds is still, whatever the world: the longest ring (4 s) is over
/// 0.3 · 4 · 18 = 21.6 s after the release (a unit test holds each world to that), and a body plucked 4096 times
/// at once (the most one call admits) starts 7.7 e-folds further out, 9.2 s more.
pub const RING_OUT_SECONDS: f64 = 32.0;
/// The largest tension the body's step carries.
const TENSION_MAX: f32 = 0.45;
/// The most steps of the medium in one sample, for the worlds whose medium is clocked by the key (Struck Rooms,
/// Struck Sheet, Burst: one step per sample on A2 at 48 kHz, in proportion to the pitch). It is the medium's rate
/// that carries the pitch and the level of what it pushes, so the medium has to keep the key's pace: five steps
/// reach just above B4 at 48 kHz, which is as high as the body itself goes (`TENSION_MAX`), and cover the 4.8 the
/// highest key of the renders needed. **The owner's decision of 2026-12-31** (ADR 0009): it was 1, set for cost,
/// and above A2 these worlds then neither rose with the key nor kept their level (Burst: 30 dB down on A4). The
/// price is the medium's work times the pitch ratio on high keys.
const STEPS_PER_SAMPLE_MAX: f64 = 5.0;
/// A body whose largest displacement is below this is set to exactly zero, also while a note is held. Under a
/// held note nothing else ends a decay (the stillness threshold applies after the note), and a membrane that
/// nothing pushes would ring down into subnormal numbers, which many processors compute a hundred times slower:
/// seventy seconds of one held note on Remembering Drum. Far below anything a push builds up from.
const FLUSH: f32 = 1.0e-20;
/// The body's displacement times the world's output scale never passes this (looked at every sixteenth sample):
/// far above anything playing reaches (a phrase at full velocity peaks below 1), and what bounds the body when
/// something still pumps it (a storm of full-range bend jumps, mass that comes and goes under a moving membrane).
/// The output's own ceiling is 0.99, so a body held here is heard as the ceiling, not as a fault.
const BODY_CEILING: f32 = 32.0;
/// A kick never lifts a cell of the medium above this. The medium's own motion stays inside about ±2.2; its Euler
/// step is stable while `DT·u²/3 < 2` (`|u| < 5.4`), which kicks piled on one place (a chord on one key, patches
/// that overlap) would otherwise pass. One kick from rest reaches 1.3 and two reach 3.8: neither is touched.
const KICK_CEILING: f32 = 4.0;

/// A raised cosine of radius `radius` round `(cx, cy)`, at cell `(x, y)`.
fn bump(x: usize, y: usize, cx: f64, cy: f64, radius: f64) -> f32 {
    let d = wrap_delta(x as f64 - cx).hypot(wrap_delta(y as f64 - cy));
    if d < radius {
        (0.5 * (1.0 + cos_turns(0.5 * d / radius))) as f32
    } else {
        0.0
    }
}

/// The body's push on the medium, bounded: `tanh`, as in the renders the worlds come from, without the library.
/// Lambert's continued fraction to its third term is within 1 % of `tanh` up to 4 and is cut at ±1 beyond.
#[inline(always)]
fn soft_sign(w: f32) -> f32 {
    // A displacement too small to matter is taken as none: its square would be a subnormal number (cells far
    // from where a short-ringing body moves sit at 1e-20 and below), and those cost a hundred times a normal one.
    let x = if w.abs() < 1.0e-15 { 0.0 } else { w.clamp(-6.0, 6.0) };
    let x2 = x * x;
    (x * (945.0 + x2 * (105.0 + x2)) / (945.0 + x2 * (420.0 + 15.0 * x2))).clamp(-1.0, 1.0)
}

/// The medium's rate of change along one row: diffusion over the open links, the reaction, the stimulus.
#[inline(never)]
fn medium_rate(du: &mut Row, [u, up, dn]: [&Row; 3], [east, north, north_above]: [&Row; 3], [v, drive, stim, open]: [&Row; 4]) {
    for x in 1..N + 1 {
        let c = u[x];
        let lap = east[x] * (u[x + 1] - c) + east[x - 1] * (u[x - 1] - c) + north[x] * (dn[x] - c) + north_above[x] * (up[x] - c);
        du[x] = open[x] * (D * lap + c - c * c * c * (1.0 / 3.0) - v[x] + drive[x] + stim[x]);
    }
}

/// One Euler step of a row of the medium; what `u` moved by is added to `change`.
#[inline(never)]
fn medium_move(u: &mut Row, v: &mut Row, change: &mut Row, [du, eps, open]: [&Row; 3], beta: f32) {
    for x in 1..N + 1 {
        let c = u[x];
        v[x] += DT * eps[x] * open[x] * (c + 0.7 - beta * v[x]);
        let step = DT * du[x];
        u[x] = c + step;
        change[x] += step;
    }
    u[0] = u[N];
    u[N + 1] = u[1];
}

/// One sample of one ring string.
#[inline(never)]
fn string_row(next: &mut Row, w: &Row, before: &Row, change: &Row, [string, force, mean, keep, inv]: [f32; 5]) {
    for x in 1..N + 1 {
        let c = w[x];
        next[x] = (2.0 * c - keep * before[x] + string * (w[x + 1] + w[x - 1] - 2.0 * c) + force * (change[x] - mean)) * inv;
    }
}

/// One sample of one row of the membrane.
#[inline(never)]
fn membrane_row(next: &mut Row, [w, up, dn]: [&Row; 3], [before, free, change]: [&Row; 3], [c2, push, mean, keep, inv]: [f32; 5]) {
    for x in 1..N + 1 {
        let c = w[x];
        let restoring = c2 * (w[x + 1] + w[x - 1] + up[x] + dn[x] - 4.0 * c);
        next[x] = free[x] * (2.0 * c - keep * before[x] + restoring + push * (change[x] - mean)) * inv;
    }
}

/// The same where the medium weighs the membrane down and damps it: a raised cell makes it heavier and lossier.
#[inline(never)]
fn weighed_row(
    next: &mut Row,
    [w, up, dn]: [&Row; 3],
    [before, free, change, u]: [&Row; 4],
    [c2, push, mean, loss, rest, load, choke]: [f32; 7],
) {
    for x in 1..N + 1 {
        let c = w[x];
        let raised = ((u[x] - rest) * (1.0 / 2.4)).clamp(0.0, 1.0);
        let restoring = c2 * (w[x + 1] + w[x - 1] + up[x] + dn[x] - 4.0 * c) / (1.0 + load * raised);
        let lost = loss * (1.0 + choke * raised);
        next[x] = free[x] * (2.0 * c - (1.0 - lost) * before[x] + restoring + push * (change[x] - mean)) / (1.0 + lost);
    }
}

/// One sample of one row of the plate: a little tension, and stiffness through the bending `bend = ∇²w`.
#[inline(never)]
fn plate_row(
    next: &mut Row,
    [w, up, dn]: [&Row; 3],
    [bend, bend_up, bend_dn]: [&Row; 3],
    [before, free, change]: [&Row; 3],
    [c2, stiff, push, mean, keep, inv]: [f32; 6],
) {
    for x in 1..N + 1 {
        let c = w[x];
        let restoring = c2 * (w[x + 1] + w[x - 1] + up[x] + dn[x] - 4.0 * c)
            - stiff * (bend[x + 1] + bend[x - 1] + bend_up[x] + bend_dn[x] - 4.0 * bend[x]);
        next[x] = free[x] * (2.0 * c - keep * before[x] + restoring + push * (change[x] - mean)) * inv;
    }
}

/// The engine: one medium, one body.
pub struct World {
    rate: f64,
    kind: usize,
    seed: u16,
    // The layout.
    eps: Grid,
    drive: Grid,
    open: Grid,
    east: Grid,
    north: Grid,
    beta: f32,
    rest: (f32, f32),
    // The medium.
    u: Grid,
    v: Grid,
    du: Grid,
    stim: Grid,
    change: Grid,
    means: [f32; N],
    // The body.
    w: Grid,
    before: Grid,
    next: Grid,
    bend: Grid,
    free: Grid,
    credit: f64,
    hz: f64,
    level: f32,
    count: u32,
    /// The body has been stepped or plucked since it was last set to exactly zero.
    moved: bool,
}

impl World {
    /// Allocates. Not for the audio thread.
    pub fn new(sample_rate: f64) -> World {
        let mut w = World {
            rate: sample_rate,
            kind: 0,
            seed: 0,
            eps: grid(0.08),
            drive: grid(0.0),
            open: grid(1.0),
            east: grid(1.0),
            north: grid(1.0),
            beta: 0.8,
            rest: (0.0, 0.0),
            u: grid(0.0),
            v: grid(0.0),
            du: grid(0.0),
            stim: grid(0.0),
            change: grid(0.0),
            means: [0.0; N],
            w: grid(0.0),
            before: grid(0.0),
            next: grid(0.0),
            bend: grid(0.0),
            free: grid(1.0),
            credit: 0.0,
            hz: 110.0,
            level: 0.0,
            count: 0,
            moved: false,
        };
        w.select(0, 0);
        w
    }

    /// The world playing (0: none).
    pub fn kind(&self) -> usize {
        self.kind
    }

    /// Selects world `kind` and puts medium and body in their starting state. No allocation.
    pub fn select(&mut self, kind: usize, seed: u16) {
        self.kind = kind.min(WORLDS);
        self.seed = seed;
        if self.kind == 0 {
            // Nothing of an unselected world is read; every selection below writes the whole layout anew.
            return;
        }
        let spec = SPECS[self.kind.max(1) - 1];
        self.beta = 0.8;
        for y in 0..N {
            self.eps[y] = [0.08; P];
            self.drive[y] = [0.0; P];
            self.open[y] = [1.0; P];
        }
        if let Some((lo, hi)) = spec.uneven {
            // Six long waves of fixed phase: smooth, uneven, the same every time.
            const WAVES: [(f64, f64); 6] = [(1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (2.0, -1.0), (1.0, 2.0), (3.0, 1.0)];
            for y in 0..N {
                for x in 0..N {
                    let mut h = 0.0;
                    for (j, (a, b)) in WAVES.iter().enumerate() {
                        h += cos_turns((a * x as f64 + b * y as f64) / N as f64 + (0.1 + 0.618_033_988_75 * j as f64).fract());
                    }
                    self.eps[y][x + 1] = lo + (hi - lo) * (0.5 + 0.5 * (h / 3.0).clamp(-1.0, 1.0)) as f32;
                }
            }
        }
        match spec.shape {
            Shape::Open => {}
            Shape::Rooms => {
                for y in 0..N {
                    if !(8..14).contains(&y) {
                        self.open[y][1] = 0.0;
                    }
                    if !(40..46).contains(&y) {
                        self.open[y][33] = 0.0;
                    }
                }
                self.open[0] = [0.0; P];
            }
            Shape::Pacemakers => {
                for (cx, cy, eps) in [(12.0, 12.0, 0.04f32), (44.0, 20.0, 0.08), (28.0, 50.0, 0.13)] {
                    for y in 0..N {
                        for x in 0..N {
                            if wrap_delta(x as f64 - cx).hypot(wrap_delta(y as f64 - cy)) <= 4.0 {
                                self.drive[y][x + 1] = 0.5;
                                self.eps[y][x + 1] = eps;
                            }
                        }
                    }
                }
            }
            Shape::Bistable => {
                self.beta = 2.0;
                for row in self.drive.iter_mut() {
                    *row = [0.35; P];
                }
            }
        }
        // The resting state: the lowest root of u − u³/3 − (u + 0.7)/β + I = 0, by Newton.
        let drive = if spec.shape == Shape::Bistable { 0.35f32 } else { 0.0 };
        let mut u = -1.3f32;
        for _ in 0..40 {
            let g = u - u * u * u / 3.0 - (u + 0.7) / self.beta + drive;
            u -= g / (1.0 - u * u - 1.0 / self.beta);
        }
        self.rest = (u, (u + 0.7) / self.beta);
        wrap(&mut self.open);
        for y in 0..N {
            let below = (y + 1) % N;
            for x in 1..N + 1 {
                self.east[y][x] = self.open[y][x] * self.open[y][x + 1];
                self.north[y][x] = self.open[y][x] * self.open[below][x];
                self.free[y][x] = if spec.clamp { self.open[y][x] } else { 1.0 };
            }
        }
        wrap(&mut self.east);
        wrap(&mut self.free);
        self.reset();
    }

    /// Medium and body back to their starting state (a reseed, a load, a reset).
    pub fn reset(&mut self) {
        let spec = SPECS[self.kind.max(1) - 1];
        for y in 0..N {
            self.u[y] = [self.rest.0; P];
            self.v[y] = [self.rest.1; P];
            self.stim[y] = [0.0; P];
            self.change[y] = [0.0; P];
            self.w[y] = [0.0; P];
            self.before[y] = [0.0; P];
            self.next[y] = [0.0; P];
            self.bend[y] = [0.0; P];
        }
        self.means = [0.0; N];
        if spec.waves && self.kind != 0 {
            for p in patches(self.seed) {
                self.launch(p.x, p.y, p.radius, 1.0, true);
            }
        }
        wrap(&mut self.u);
        self.credit = 0.0;
        self.level = 0.0;
        self.count = 0;
        self.moved = false;
    }

    /// A new seed: medium and body start again from it. No allocation.
    pub fn reseed(&mut self, seed: u16) {
        self.seed = seed;
        if self.kind != 0 {
            self.reset();
        }
    }

    /// The body is stopped at once (a panic, a choke, a refused call); the medium goes on.
    pub fn hush(&mut self) {
        for y in 0..N {
            self.w[y] = [0.0; P];
            self.before[y] = [0.0; P];
        }
        self.level = 0.0;
        self.moved = false;
    }

    /// Excites a disc of the medium; `broken` raises the recovery beside it, so that the wave curls.
    fn launch(&mut self, cx: f64, cy: f64, radius: f64, amount: f32, broken: bool) {
        for y in 0..N {
            for x in 0..N {
                if self.open[y][x + 1] > 0.0 {
                    self.u[y][x + 1] = (self.u[y][x + 1] + 2.5 * amount * bump(x, y, cx, cy, radius)).min(KICK_CEILING);
                    if broken {
                        self.v[y][x + 1] += 1.2 * bump(x, y, cx + radius, cy, radius);
                    }
                }
            }
        }
        wrap(&mut self.u);
    }

    /// A note-on: the body is tuned to `hz`, plucked at the key's place (in the worlds that pluck) and, if
    /// `disturb` (the medium is not frozen), the medium is kicked there. Velocity scales the pluck; the medium
    /// needs a full kick to fire, so it gets most of one at any velocity.
    pub fn strike(&mut self, key: u8, velocity: f64, hz: f64, disturb: bool) {
        if self.kind == 0 {
            return;
        }
        let spec = SPECS[self.kind - 1];
        self.retune(spec, hz);
        let (cx, cy) = key_position(key);
        if spec.pluck {
            let amount = 0.5 * velocity as f32;
            let mut sum = 0.0;
            for y in 0..N {
                for x in 0..N {
                    let b = amount * bump(x, y, cx, cy, 6.0) * self.free[y][x + 1];
                    self.w[y][x + 1] += b;
                    self.before[y][x + 1] += b;
                    sum += b;
                }
            }
            if !spec.clamp {
                // A free torus has a mode with no restoring force: the pluck's mean is not put into it.
                let mean = sum / (N * N) as f32;
                for y in 0..N {
                    for x in 1..N + 1 {
                        self.w[y][x] -= mean;
                        self.before[y][x] -= mean;
                    }
                }
            }
            wrap(&mut self.w);
            wrap(&mut self.before);
            self.level = self.level.max(amount);
            self.moved = true;
        }
        if disturb {
            self.launch(cx, cy, 5.0, (0.7 + 0.3 * velocity) as f32, false);
        }
    }

    /// The body takes the pitch `hz`. Tightening a body that is ringing would multiply what it holds (its
    /// stored energy goes with the tension: an octave up is four times, and a tremolo between two far keys
    /// pumped the body without end), so a body that becomes stiffer is scaled down by the root of how much
    /// stiffer: what it held in its shape stays, what it held in its motion shrinks. **A new note never adds
    /// energy by retuning.** A body that becomes slacker is left as it is (it loses by itself).
    fn retune(&mut self, spec: Spec, hz: f64) {
        let old = std::mem::replace(&mut self.hz, hz);
        if !self.moved || hz <= old {
            return;
        }
        let pitch = |hz: f64| (hz * N as f64 / self.rate) as f32;
        let tension = |hz: f64| pitch(hz).powi(2).min(TENSION_MAX);
        // By how much the restoring force grows, row by row (the harp's strings have their own limits).
        let row = |y: usize| -> f32 {
            match spec.body {
                Body::Membrane => tension(hz) / tension(old),
                Body::Plate(b) => {
                    let stiff = |hz: f64| (b * (hz / 110.0).powi(2) as f32).min(0.05);
                    (tension(hz) / tension(old)).max(stiff(hz) / stiff(old))
                }
                Body::Harp => ((SCALE[y / 8] * pitch(hz)).min(0.9) / (SCALE[y / 8] * pitch(old)).min(0.9)).powi(2),
            }
        };
        for y in 0..N {
            let ratio = row(y);
            if ratio > 1.0 {
                let scale = 1.0 / ratio.sqrt();
                for x in 0..P {
                    self.w[y][x] *= scale;
                    self.before[y][x] *= scale;
                }
            }
        }
        self.level /= row(0).max(1.0).sqrt().min(1.0e3);
        // Never below what is there: the level is looked at again within sixteen samples.
        self.level = self.level.max(STILL * 2.0);
    }

    /// One step of the medium; what it changed is added to `change`.
    fn step_medium(&mut self, back: f32) {
        if back > 0.0 {
            for y in 0..N {
                let (stim, w) = (&mut self.stim[y], &self.w[y]);
                for x in 1..N + 1 {
                    stim[x] = back * soft_sign(w[x]);
                }
            }
        }
        for y in 0..N {
            let (above, below) = ((y + N - 1) % N, (y + 1) % N);
            medium_rate(
                &mut self.du[y],
                [&self.u[y], &self.u[above], &self.u[below]],
                [&self.east[y], &self.north[y], &self.north[above]],
                [&self.v[y], &self.drive[y], &self.stim[y], &self.open[y]],
            );
        }
        for y in 0..N {
            medium_move(&mut self.u[y], &mut self.v[y], &mut self.change[y], [&self.du[y], &self.eps[y], &self.open[y]], self.beta);
        }
    }

    /// One sample: the medium's steps that are due, then the body. `held` is whether a key is down (the body
    /// rings its full time; after it, a third of that), `sounding` whether a note is down or in its release (the
    /// medium pushes the body only then: nothing sounds without a note); `frozen` stops the medium. In the
    /// renders the worlds come from, the medium pushed all the time and the ring followed the key: with a long
    /// release that is what happens here.
    pub fn tick(&mut self, held: bool, sounding: bool, frozen: bool, bend_ratio: f64) -> (f64, f64) {
        if self.kind == 0 {
            return (0.0, 0.0);
        }
        let spec = SPECS[self.kind - 1];
        let hz = self.hz * bend_ratio;
        let per_sample = match spec.clock {
            Clock::Fixed(rate) => rate / self.rate,
            Clock::Key(steps) => (hz * steps / self.rate).min(STEPS_PER_SAMPLE_MAX),
        };
        // A frozen medium is not stepped and its clock does not run: nothing is caught up afterwards, and a
        // frozen world whose body is still changes nothing from one sample to the next.
        if !frozen {
            self.credit += per_sample;
        }
        if self.credit >= 1.0 {
            for row in self.change.iter_mut() {
                *row = [0.0; P];
            }
            while self.credit >= 1.0 {
                self.credit -= 1.0;
                self.step_medium(spec.back);
            }
            // The push has no mean: over the body, or string by string on the harp.
            let mut total = 0.0;
            for y in 0..N {
                self.means[y] = row_sum(&self.change[y]) / N as f32;
                total += self.means[y];
            }
            if spec.body != Body::Harp {
                self.means = [total / N as f32; N];
            }
        }
        if !sounding && self.level <= STILL {
            // Nothing rings and nothing may push: exactly silent, and nothing below the threshold is kept for
            // the next note to start from.
            if self.moved {
                self.hush();
            }
            return (0.0, 0.0);
        }
        self.moved = true;
        // The push of one step lasts until the next: a slow medium pushes gently, a front pushes hard.
        let push = if sounding && !frozen { spec.push / (1.0 / per_sample).max(1.0) as f32 } else { 0.0 };
        let reference = (110.0 * N as f64 / self.rate) as f32;
        let tension = ((hz * N as f64 / self.rate) as f32).powi(2).min(TENSION_MAX);
        let (c2, stiff) = match spec.body {
            Body::Membrane | Body::Harp => (tension, 0.0),
            Body::Plate(b) => (0.02 * tension, (b * (hz / 110.0).powi(2) as f32).min(0.05)),
        };
        let loss = (if held { 1.0 / (spec.ring * self.rate) } else { 1.0 / (0.3 * spec.ring * self.rate) }) as f32;
        let (keep, inv) = (1.0 - loss, 1.0 / (1.0 + loss));
        let weighed = spec.load > 0.0 || spec.choke > 0.0;
        if stiff > 0.0 {
            for y in 0..N {
                let (above, below) = ((y + N - 1) % N, (y + 1) % N);
                let (w, up, dn, free) = (&self.w[y], &self.w[above], &self.w[below], &self.free[y]);
                let bend = &mut self.bend[y];
                for x in 1..N + 1 {
                    bend[x] = free[x] * (w[x + 1] + w[x - 1] + up[x] + dn[x] - 4.0 * w[x]);
                }
                bend[0] = bend[N];
                bend[N + 1] = bend[1];
            }
        }
        // Each kind of body has its own loop, with nothing in it that depends on the cell but arithmetic.
        for y in 0..N {
            let (above, below) = ((y + N - 1) % N, (y + 1) % N);
            let (w, up, dn) = (&self.w[y], &self.w[above], &self.w[below]);
            let (before, free, change, u) = (&self.before[y], &self.free[y], &self.change[y], &self.u[y]);
            let next = &mut self.next[y];
            let mean = self.means[y];
            match spec.body {
                Body::Harp => {
                    // A string's own pitch, inside what the step carries.
                    let string = ((SCALE[y / 8] * hz as f32 * N as f32 / self.rate as f32).min(0.9)).powi(2);
                    let force = if spec.even_push { push * string / (reference * reference) } else { push };
                    string_row(next, w, before, change, [string, force, mean, keep, inv]);
                }
                Body::Plate(_) => {
                    plate_row(
                        next,
                        [w, up, dn],
                        [&self.bend[y], &self.bend[above], &self.bend[below]],
                        [before, free, change],
                        [c2, stiff, push, mean, keep, inv],
                    );
                }
                Body::Membrane if weighed => {
                    weighed_row(next, [w, up, dn], [before, free, change, u], [c2, push, mean, loss, self.rest.0, spec.load, spec.choke]);
                }
                Body::Membrane => membrane_row(next, [w, up, dn], [before, free, change], [c2, push, mean, keep, inv]),
            }
        }
        // A body that nothing holds can slide as a whole with no restoring force, and in single precision the
        // rounding of that slide feeds itself (it grew fourfold every eighth of a second when this was missing).
        // The slide is taken out: of each string on the harp, of the whole of a free membrane or plate.
        if spec.body == Body::Harp {
            for y in 0..N {
                let drift = row_sum(&self.next[y]) / N as f32;
                for x in 1..N + 1 {
                    self.next[y][x] -= drift;
                    self.w[y][x] -= drift;
                }
            }
        } else if !spec.clamp {
            let drift = self.next.iter().map(row_sum).sum::<f32>() / (N * N) as f32;
            for y in 0..N {
                for x in 1..N + 1 {
                    self.next[y][x] -= drift;
                    self.w[y][x] -= drift;
                }
            }
        }
        for row in self.next.iter_mut() {
            row[0] = row[N];
            row[N + 1] = row[1];
        }
        std::mem::swap(&mut self.before, &mut self.w);
        std::mem::swap(&mut self.w, &mut self.next);
        // The level follows the body's largest displacement, looked at every sixteenth sample and falling slowly
        // in between, so that a zero crossing is not taken for silence.
        self.count = self.count.wrapping_add(1);
        if self.count % 16 == 0 {
            // The largest, and a sum that is not finite if any cell is not (a maximum would pass a NaN by).
            let (mut lanes, mut sums) = ([0.0f32; 8], [0.0f32; 8]);
            for row in self.w.iter() {
                for chunk in row[1..=N].as_chunks::<8>().0 {
                    for ((lane, sum), x) in lanes.iter_mut().zip(sums.iter_mut()).zip(chunk) {
                        *lane = lane.max(x.abs());
                        *sum += x.abs();
                    }
                }
            }
            let mut peak = lanes.iter().fold(0.0f32, |m, x| m.max(*x));
            if !sums.iter().sum::<f32>().is_finite() {
                // Not a number any more (the bound below is there so that this cannot happen): the body may have
                // pushed back on the medium, so both start anew.
                self.reset();
                return (0.0, 0.0);
            }
            // The bound on the body (see `BODY_CEILING`).
            let ceiling = BODY_CEILING / spec.gain;
            if peak > ceiling {
                let scale = ceiling / peak;
                for y in 0..N {
                    for x in 0..P {
                        self.w[y][x] *= scale;
                        self.before[y][x] *= scale;
                    }
                }
                peak = ceiling;
            }
            if peak < FLUSH {
                // See `FLUSH`. Whatever pushes the body starts it again from rest on the next sample.
                if self.level > 0.0 || peak > 0.0 {
                    self.hush();
                }
                return (0.0, 0.0);
            }
            self.level = peak.max(self.level * 0.98);
        }
        if !sounding && self.level <= STILL {
            self.hush();
            return (0.0, 0.0);
        }
        let (l, r) = if spec.body == Body::Harp {
            // Each pickup hears a column, across all the strings.
            ((0..N).map(|y| self.w[y][13]).sum::<f32>() / 8.0, (0..N).map(|y| self.w[y][48]).sum::<f32>() / 8.0)
        } else {
            (self.w[20][13], self.w[41][48])
        };
        ((l * spec.gain) as f64, (r * spec.gain) as f64)
    }

    /// `true` while the body moves.
    pub fn ringing(&self) -> bool {
        self.kind != 0 && self.level > STILL
    }

    /// The name of the world playing.
    pub fn name(&self) -> &'static str {
        NAMES[self.kind]
    }

    /// How far the medium's cell `(x, y)` is above its resting state, `0 … 1`: what the editor draws.
    pub fn raised(&self, x: usize, y: usize) -> f32 {
        ((self.u[y][x + 1] - self.rest.0) / 2.4).clamp(0.0, 1.0)
    }

    /// `false` where the medium does not conduct.
    pub fn is_open(&self, x: usize, y: usize) -> bool {
        self.open[y][x + 1] > 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(kind: usize, frames: usize, frozen_after: Option<usize>) -> (Vec<f64>, Vec<f64>) {
        let mut w = World::new(48_000.0);
        w.select(kind, 2026);
        let (mut l, mut r) = (Vec::new(), Vec::new());
        for n in 0..frames {
            if n == 100 {
                w.strike(45, 0.8, 110.0, !frozen_after.is_some_and(|f| n >= f));
            }
            if n == 30_000 {
                w.strike(57, 1.0, 220.0, !frozen_after.is_some_and(|f| n >= f));
            }
            let (a, b) = w.tick(n < 60_000, n < 60_000, frozen_after.is_some_and(|f| n >= f), 1.0);
            l.push(a);
            r.push(b);
        }
        (l, r)
    }

    #[test]
    fn every_world_sounds_is_bounded_repeats_exactly_and_ends_in_exact_silence() {
        for kind in 1..=WORLDS {
            let (l, r) = play(kind, 60_000, None);
            assert!(l.iter().chain(r.iter()).all(|x| x.is_finite()), "{}", NAMES[kind]);
            let peak = l.iter().chain(r.iter()).fold(0.0f64, |m, x| m.max(x.abs()));
            assert!(peak > 1e-4 && peak < 50.0, "{}: peak {peak}", NAMES[kind]);
            assert_eq!((l, r), play(kind, 60_000, None), "{}: the same input, the same bits", NAMES[kind]);
            // After the note the body rings down (in 0.3 of its ring time per e-fold) and is then exactly still.
            let mut w = World::new(48_000.0);
            w.select(kind, 2026);
            w.strike(45, 1.0, 110.0, true);
            for _ in 0..20_000 {
                w.tick(true, true, false, 1.0);
            }
            let limit = (0.3 * SPECS[kind - 1].ring * 18.0 * 48_000.0) as usize;
            assert!(0.3 * SPECS[kind - 1].ring * 18.0 < RING_OUT_SECONDS);
            let mut frames = 0;
            while w.ringing() && frames < limit {
                let (a, b) = w.tick(false, false, false, 1.0);
                assert!(a.is_finite() && b.is_finite());
                frames += 1;
            }
            assert!(!w.ringing(), "{}: still ringing after {frames} frames", NAMES[kind]);
            for _ in 0..2_000 {
                assert_eq!(w.tick(false, false, false, 1.0), (0.0, 0.0), "{}: silence is exact", NAMES[kind]);
            }
        }
        // Off is silence.
        let (l, r) = play(0, 2_000, None);
        assert!(l.iter().chain(r.iter()).all(|x| *x == 0.0));
    }

    #[test]
    fn a_frozen_medium_changes_what_is_heard() {
        // The medium frozen just after the first note: the body is plucked and rings, and nothing feeds it.
        for kind in [1usize, 4, 9] {
            let (live, _) = play(kind, 50_000, None);
            let (still, _) = play(kind, 50_000, Some(400));
            let energy = |x: &[f64]| x.iter().map(|v| v * v).sum::<f64>();
            let difference: Vec<f64> = live.iter().zip(still.iter()).map(|(a, b)| a - b).collect();
            assert!(energy(&difference[5_000..]) > 0.05 * energy(&live[5_000..]), "{}: the medium is not heard", NAMES[kind]);
        }
        // Worlds that are never plucked are silent with the medium frozen from the start.
        for kind in [2usize, 5, 10] {
            let (still, _) = play(kind, 50_000, Some(0));
            assert!(still.iter().all(|x| *x == 0.0), "{}", NAMES[kind]);
        }
    }

    #[test]
    fn the_bodys_push_on_the_medium_is_tanh() {
        let mut worst = 0.0f32;
        for k in -40_000..=40_000 {
            let w = k as f32 * 0.001;
            let (got, want) = (soft_sign(w), (w as f64).tanh() as f32);
            assert!(got.abs() <= 1.0 && got.signum() == want.signum() || w == 0.0);
            worst = worst.max((got - want).abs());
        }
        assert!(worst < 0.01, "furthest from tanh: {worst}");
        assert_eq!((soft_sign(0.0), soft_sign(1.0e30), soft_sign(-1.0e30)), (0.0, 1.0, -1.0));
        assert!((soft_sign(1.0e-3) - 1.0e-3).abs() < 1e-9);
        // Nothing in it is ever subnormal, whatever comes in.
        for w in [1.0e-14f32, 1.0e-16, 1.0e-19, 1.0e-21, 1.0e-30, 1.0e-40, f32::MIN_POSITIVE] {
            let y = soft_sign(w);
            assert!(y == 0.0 || y.is_normal(), "{w}: {y}");
            assert!((y - w).abs() <= 1.0e-15);
        }
    }

    #[test]
    fn nothing_below_the_stillness_threshold_is_kept_for_the_next_note() {
        // A note ends before the level has been looked at (it is, every sixteenth sample): the body holds a
        // little motion and the level still says none. The first silent sample sets the body to rest.
        for kind in 1..=WORLDS {
            let mut w = World::new(48_000.0);
            w.select(kind, 2026);
            for _ in 0..5 {
                w.tick(true, true, false, 1.0);
            }
            w.w[30][30] = 1.0e-9;
            w.before[30][31] = -1.0e-9;
            assert_eq!(w.tick(false, false, false, 1.0), (0.0, 0.0));
            assert!(
                w.w.iter().chain(w.before.iter()).all(|row| row.iter().all(|x| *x == 0.0)),
                "{}: a residue stayed in the body",
                NAMES[kind]
            );
        }
    }

    #[test]
    fn a_held_note_does_not_ring_down_into_subnormal_numbers() {
        // Burst rings a twentieth of a second. Plucked once, the medium frozen so that nothing pushes, the key
        // held: the membrane decays by e every 2400 samples and would be subnormal after 87 of those.
        let mut w = World::new(48_000.0);
        w.select(9, 2026);
        w.strike(45, 1.0, 110.0, false);
        let mut heard = 0.0f64;
        for n in 0..300_000 {
            let (l, r) = w.tick(true, true, true, 1.0);
            heard = heard.max(l.abs()).max(r.abs());
            if n % 997 == 0 || n > 299_000 {
                for row in w.w.iter().chain(w.before.iter()) {
                    assert!(row.iter().all(|x| *x == 0.0 || x.is_normal()), "sample {n}: a subnormal number in the body");
                }
            }
        }
        assert!(heard > 1e-4, "the pluck was heard: {heard}");
        assert!(w.w.iter().chain(w.before.iter()).all(|row| row.iter().all(|x| *x == 0.0)), "the body ends exactly at rest");
        assert!(w.level == 0.0 && !w.ringing());
        // And it still answers: a new pluck rings.
        w.strike(45, 1.0, 110.0, false);
        assert!(w.tick(true, true, true, 1.0).0 != 0.0 || w.tick(true, true, true, 1.0).1 != 0.0 || w.ringing());
    }

    #[test]
    fn a_new_note_never_adds_energy_by_retuning_and_the_body_is_bounded() {
        // Struck Sheet, plucked once at full velocity, then a hundred notes of no velocity (no pluck) and no kick
        // that go up and down an octave: retuning alone. Left as it was, each octave up multiplied what the plate
        // held by four and the level went to the bound within a second.
        let mut w = World::new(48_000.0);
        w.select(4, 2026);
        w.strike(45, 1.0, 110.0, false);
        let mut first = 0.0f64;
        let mut worst = 0.0f64;
        for n in 0..100_000 {
            if n > 0 && n % 1_000 == 0 {
                let up = (n / 1_000) % 2 == 1;
                w.strike(if up { 57 } else { 45 }, 0.0, if up { 220.0 } else { 110.0 }, false);
            }
            let (l, r) = w.tick(true, true, true, 1.0);
            let x = l.abs().max(r.abs());
            if n < 1_000 {
                first = first.max(x);
            } else {
                worst = worst.max(x);
            }
        }
        assert!(first > 1e-4, "the pluck is heard: {first}");
        // A slacker body moves further with the same energy (twice, for an octave), and no further.
        assert!(worst <= 2.5 * first, "retuning raised the level from {first} to {worst}");
        // The bound itself, with the retune taken out of the way: a body set far outside is brought back within
        // sixteen samples and stays finite.
        for kind in 1..=WORLDS {
            let mut w = World::new(48_000.0);
            w.select(kind, 2026);
            w.strike(45, 1.0, 110.0, true);
            for row in w.w.iter_mut().chain(w.before.iter_mut()) {
                for (x, cell) in row.iter_mut().enumerate() {
                    *cell = if x % 2 == 0 { 1.0e12 } else { -1.0e12 };
                }
            }
            w.moved = true;
            let mut last = 0.0f64;
            for _ in 0..64 {
                let (l, r) = w.tick(true, true, false, 1.0);
                assert!(l.is_finite() && r.is_finite(), "{}", NAMES[kind]);
                last = l.abs().max(r.abs());
            }
            assert!(last <= 2.0 * BODY_CEILING as f64, "{}: {last}", NAMES[kind]);
            // And one that is not a number is not kept: medium and body start anew within sixteen samples.
            w.w[50][7] = f32::NAN;
            for _ in 0..16 {
                w.tick(true, true, false, 1.0);
            }
            for _ in 0..2_000 {
                let (l, r) = w.tick(true, true, false, 1.0);
                assert!(l.is_finite() && r.is_finite(), "{}: a NaN stayed in the world", NAMES[kind]);
            }
            assert!((0..N * N).all(|i| w.raised(i % N, i / N).is_finite()), "{}: a NaN stayed in the medium", NAMES[kind]);
        }
    }
}
