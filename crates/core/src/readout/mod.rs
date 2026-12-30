//! The three readouts of the one field (TDD §4.2, §5).
//!
//! On every field tick the engine calls [`Readouts::tick`], which measures
//! the committed field once:
//!
//! * `q = 2·((1 − B)·(1 − u) + B·v/(v + ¼)) − 1`, the bounded scalar Scan
//!   and Spectrum read (it never changes the solver);
//! * [`scan`]: the path samples of both channels → coefficients → tables;
//! * [`spectrum`]: the 2-D DFT → shell powers → coefficients → tables;
//! * [`colony`]: the sixteen tile activities and how far each moved.
//!
//! Two banks hold "the previous target" and "the new target". Audio ramps
//! linearly from one to the other over exactly the samples until the next
//! tick, where the ramp is complete and the banks change roles: nothing is
//! swapped under a voice, and no phase is ever reset. What a tick measured
//! is therefore fully heard one tick later.

pub mod colony;
pub mod scan;
pub mod spectrum;
pub mod telemetry;
pub mod wavetable;

use crate::field::{Field, CELLS, N};
use crate::params::ScanPath;
use colony::{TILES, TILE_AXIS, TILE_CELLS};
use scan::{PathMotion, PathShapes, ScanGeometry, STEREO_OFFSET};
use spectrum::{ShellPower, SpectrumAnalyzer, SHELLS};
use wavetable::{TableBuilder, TableSet, C64, MAX_HARMONIC, TABLE};

/// Standard deviation of `q` below which the field is shown as "low
/// contrast". A label, not a fault: a flat field is a legitimate state.
pub const LOW_CONTRAST: f64 = 1.0e-3;

/// The field-to-signal quantity of one cell (TDD §4.2).
#[inline(always)]
pub fn q_of(u: f64, v: f64, blend: f64) -> f64 {
    2.0 * ((1.0 - blend) * (1.0 - u) + blend * colony::activity(v)) - 1.0
}

/// Everything a tick's readout depends on besides the field itself.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReadoutInput {
    /// Field Blend `B`.
    pub blend: f64,
    pub geometry: ScanGeometry,
    /// Stereo Width.
    pub width: f64,
    /// Spectral Tilt.
    pub tilt: f64,
    /// Activity Excitation.
    pub excite: f64,
    /// The seed the spectral phases come from.
    pub seed: u16,
    /// How the scan path is bent, turned and cross-read (ADR 0006).
    pub motion: PathMotion,
    /// Spectral Focus `f`.
    pub focus: f64,
    /// The spectral angle in half turns (1 is 180°), spin included.
    pub axis: f64,
}

impl Default for ReadoutInput {
    fn default() -> Self {
        ReadoutInput {
            blend: 0.65,
            geometry: ScanGeometry { path: ScanPath::Circle, x: 0.5, y: 0.5, radius: 0.32 },
            width: 0.3,
            tilt: 0.25,
            excite: 0.65,
            seed: 2026,
            motion: PathMotion::default(),
            focus: 0.0,
            axis: 0.0,
        }
    }
}

/// One complete readout: what the voices play.
#[derive(Clone, Debug)]
pub struct Bank {
    /// Scan tables, left and right.
    pub scan: [TableSet; 2],
    /// Spectrum tables, left and right.
    pub spectrum: [TableSet; 2],
    /// Tile activities.
    pub tiles: [f64; TILES],
}

impl Bank {
    fn new() -> Bank {
        Bank { scan: [TableSet::new(), TableSet::new()], spectrum: [TableSet::new(), TableSet::new()], tiles: [0.0; TILES] }
    }

    fn copy_from(&mut self, other: &Bank) {
        for c in 0..2 {
            self.scan[c].copy_from(&other.scan[c]);
            self.spectrum[c].copy_from(&other.spectrum[c]);
        }
        self.tiles = other.tiles;
    }

    fn is_finite(&self) -> bool {
        self.scan.iter().chain(self.spectrum.iter()).all(|t| t.is_finite()) && self.tiles.iter().all(|a| a.is_finite())
    }
}

/// What the last analysis measured, for meters, the editor and the tests.
#[derive(Clone, Debug)]
pub struct Measured {
    /// The centred path samples of each channel, before scaling.
    pub scan_samples: [[f64; TABLE]; 2],
    /// The second probe's samples of the last channel read, before their mean is removed (Probe Cross).
    pub probe_samples: [f64; TABLE],
    /// The directional shell powers of each channel (Spectral Focus; zero at focus 0).
    pub lobes: [[f64; SHELLS + 1]; 2],
    /// The scale applied to each channel's Scan coefficients (`≤ 1`).
    pub scan_scale: [f64; 2],
    pub shells: ShellPower,
    /// The scaled harmonic amplitudes `A_n` of each channel (index `n`).
    pub amplitudes: [[f64; SHELLS + 1]; 2],
    /// The scale applied to each channel's Spectrum amplitudes (`≤ 1`).
    pub spectrum_scale: [f64; 2],
    /// `|a_new − a_prev|` of each tile on the last tick.
    pub tile_delta: [f64; TILES],
    /// Mean and population variance of `q`.
    pub q_mean: f64,
    pub q_var: f64,
}

impl Measured {
    fn new() -> Measured {
        Measured {
            scan_samples: [[0.0; TABLE]; 2],
            probe_samples: [0.0; TABLE],
            lobes: [[0.0; SHELLS + 1]; 2],
            scan_scale: [1.0; 2],
            shells: ShellPower::default(),
            amplitudes: [[0.0; SHELLS + 1]; 2],
            spectrum_scale: [1.0; 2],
            tile_delta: [0.0; TILES],
            q_mean: 0.0,
            q_var: 0.0,
        }
    }
}

/// The readouts and everything they are computed with. Allocated once.
#[derive(Debug)]
pub struct Readouts {
    q: Box<[f64]>,
    shapes: PathShapes,
    builder: TableBuilder,
    analyzer: SpectrumAnalyzer,
    banks: [Bank; 2],
    /// Index of the bank the ramp is heading for.
    target: usize,
    ramp_pos: u32,
    ramp_len: u32,
    ramp_inv: f64,
    /// Per-sample excitation factor of each tile for the running interval.
    excite: [f64; TILES],
    excite_any: bool,
    excite_len: u32,
    phases: [(f64, f64); SHELLS + 1],
    phase_seed: u16,
    coefficients: Box<[C64; MAX_HARMONIC + 1]>,
    measured: Box<Measured>,
    faults: u32,
    /// Test hook: the next analysis produces a non-finite table.
    poison: bool,
}

impl Readouts {
    /// Allocates everything and plans the transforms. Not for the audio
    /// thread. The banks are silent until [`prepare`](Self::prepare).
    pub fn new(sample_rate: f64) -> Readouts {
        Readouts {
            q: vec![0.0; CELLS].into_boxed_slice(),
            shapes: PathShapes::new(),
            builder: TableBuilder::new(),
            analyzer: SpectrumAnalyzer::new(),
            banks: [Bank::new(), Bank::new()],
            target: 0,
            ramp_pos: 1,
            ramp_len: 1,
            ramp_inv: 1.0,
            excite: [0.0; TILES],
            excite_any: false,
            excite_len: colony::excite_samples(sample_rate),
            phases: spectrum::shell_phases(2026),
            phase_seed: 2026,
            coefficients: Box::new([C64::new(0.0, 0.0); MAX_HARMONIC + 1]),
            measured: Box::new(Measured::new()),
            faults: 0,
            poison: false,
        }
    }

    /// Measures `field` into bank `into`. Returns `false` (and leaves a
    /// possibly partial bank) if anything came out non-finite.
    fn analyze(&mut self, field: &Field, input: &ReadoutInput, into: usize) -> bool {
        let (u, v) = (field.u(), field.v());
        // One pass: q, its moments, and the tile activities.
        let mut tiles = [0.0f64; TILES];
        let (mut sum, mut sum_sq) = (0.0, 0.0);
        for ty in 0..TILE_AXIS {
            for y in ty * TILE_CELLS..(ty + 1) * TILE_CELLS {
                for tx in 0..TILE_AXIS {
                    let mut tile = 0.0;
                    for x in tx * TILE_CELLS..(tx + 1) * TILE_CELLS {
                        let i = y * N + x;
                        let a = colony::activity(v[i]);
                        let q = 2.0 * ((1.0 - input.blend) * (1.0 - u[i]) + input.blend * a) - 1.0;
                        self.q[i] = q;
                        tile += a;
                        sum += q;
                        sum_sq += q * q;
                    }
                    tiles[ty * TILE_AXIS + tx] += tile;
                }
            }
        }
        let cells = (TILE_CELLS * TILE_CELLS) as f64;
        let mean = sum / CELLS as f64;
        self.measured.q_mean = mean;
        self.measured.q_var = (sum_sq / CELLS as f64 - mean * mean).max(0.0);
        let bank = &mut self.banks[into];
        // An activity below 1e-30 is an empty tile (and would start a resonator in the subnormal range).
        bank.tiles = tiles.map(|t| if t < 1.0e-30 { 0.0 } else { t / cells });

        // Scan: left reads a path centred at x − 0.1·W, right at x + 0.1·W.
        let mono = input.width == 0.0;
        for c in 0..2 {
            if c == 1 && mono {
                self.measured.scan_samples[1] = self.measured.scan_samples[0];
                self.measured.scan_scale[1] = self.measured.scan_scale[0];
                let (left, right) = bank.scan.split_at_mut(1);
                right[0].copy_from(&left[0]);
                break;
            }
            let shift = if c == 0 { -STEREO_OFFSET * input.width } else { STEREO_OFFSET * input.width };
            let sounding = if input.motion.is_still(input.geometry.path) {
                scan::sample_path(&self.q, &self.shapes, &input.geometry, shift, &mut self.measured.scan_samples[c])
            } else {
                let m = &mut *self.measured;
                scan::sample_moved_path(
                    &self.q,
                    &self.shapes,
                    &input.geometry,
                    &input.motion,
                    shift,
                    &mut m.probe_samples,
                    &mut m.scan_samples[c],
                )
            };
            if sounding {
                self.measured.scan_scale[c] = scan::coefficients(&mut self.builder, &self.measured.scan_samples[c], &mut self.coefficients);
                self.builder.build(&self.coefficients, &mut bank.scan[c]);
            } else {
                // A flat path: exact silence, no transform.
                self.measured.scan_scale[c] = 1.0;
                bank.scan[c].clear();
            }
        }

        // Spectrum: left weights kx, right ky.
        if input.seed != self.phase_seed {
            self.phases = spectrum::shell_phases(input.seed);
            self.phase_seed = input.seed;
        }
        // A flat field (what is left is the rounding of the mean) has no spectrum: exact silence.
        let flat = self.measured.q_var < scan::FLAT * scan::FLAT;
        if flat {
            self.measured.shells = ShellPower::default();
            self.measured.amplitudes = [[0.0; SHELLS + 1]; 2];
            self.measured.spectrum_scale = [1.0; 2];
            bank.spectrum[0].clear();
            bank.spectrum[1].clear();
        } else {
            self.analyzer.analyze(&self.q, mean, &mut self.measured.shells);
        }
        for c in 0..2 {
            if flat {
                break;
            }
            if c == 1 && mono {
                self.measured.amplitudes[1] = self.measured.amplitudes[0];
                self.measured.lobes[1] = self.measured.lobes[0];
                self.measured.spectrum_scale[1] = self.measured.spectrum_scale[0];
                let (left, right) = bank.spectrum.split_at_mut(1);
                right[0].copy_from(&left[0]);
                break;
            }
            if input.focus > 0.0 {
                // Left listens 45°·W to one side of the angle, right to the other.
                let side = if c == 0 { -0.25 } else { 0.25 } * input.width;
                let (s, co) = crate::trig::sin_cos_turns(0.5 * (input.axis + side));
                self.analyzer.lobe((co, s), &mut self.measured.lobes[c]);
            } else {
                self.measured.lobes[c] = [0.0; SHELLS + 1];
            }
            let directional = if c == 0 { &self.measured.shells.x } else { &self.measured.shells.y };
            self.measured.spectrum_scale[c] = self.analyzer.coefficients(
                &self.measured.shells,
                directional,
                &self.measured.lobes[c],
                input.focus,
                input.width,
                input.tilt,
                &self.phases,
                &mut self.measured.amplitudes[c],
                &mut self.coefficients,
            );
            self.builder.build(&self.coefficients, &mut bank.spectrum[c]);
        }
        if self.poison {
            self.poison = false;
            self.banks[into].tiles[0] = f64::NAN;
        }
        self.banks[into].is_finite()
    }

    /// Prepare, reset: both banks become the readout of `field` as it is,
    /// so the first note has a real waveform at once. No ramp, no
    /// excitation, no allocation.
    pub fn prepare(&mut self, field: &Field, input: &ReadoutInput) {
        if !self.analyze(field, input, 0) {
            self.faults = self.faults.saturating_add(1);
            for c in 0..2 {
                self.banks[0].scan[c].clear();
                self.banks[0].spectrum[c].clear();
            }
            self.banks[0].tiles = [0.0; TILES];
        }
        let (a, b) = self.banks.split_at_mut(1);
        b[0].copy_from(&a[0]);
        self.target = 0;
        // Settled: there is nothing to ramp between two equal banks.
        self.ramp_pos = 1;
        self.ramp_len = 1;
        self.ramp_inv = 1.0;
        self.excite = [0.0; TILES];
        self.excite_any = false;
        self.measured.tile_delta = [0.0; TILES];
    }

    /// One field tick: the previous target becomes the start of a new ramp
    /// of `interval` samples towards the readout of `field` as it is now.
    /// A readout that comes out non-finite is not played: the last good one
    /// is kept and the fault is counted.
    pub fn tick(&mut self, field: &Field, input: &ReadoutInput, interval: u32) {
        let previous = self.target;
        let next = 1 - previous;
        let ok = self.analyze(field, input, next);
        if !ok {
            self.faults = self.faults.saturating_add(1);
            let (a, b) = self.banks.split_at_mut(1);
            if next == 0 {
                a[0].copy_from(&b[0]);
            } else {
                b[0].copy_from(&a[0]);
            }
        }
        self.excite_any = false;
        for i in 0..TILES {
            let delta = (self.banks[next].tiles[i] - self.banks[previous].tiles[i]).abs();
            self.measured.tile_delta[i] = delta;
            self.excite[i] = colony::excite_step(input.excite, delta, self.excite_len);
            self.excite_any |= self.excite[i] > 0.0;
        }
        self.target = next;
        self.ramp_pos = 0;
        self.ramp_len = interval.max(1);
        self.ramp_inv = 1.0 / self.ramp_len as f64;
    }

    /// One rendered sample has passed.
    #[inline(always)]
    pub fn advance(&mut self) {
        if self.ramp_pos < self.ramp_len {
            self.ramp_pos += 1;
        }
    }

    /// Position of the ramp from the previous target (0) to the target (1)
    /// for the sample being rendered.
    #[inline(always)]
    pub fn ramp(&self) -> f64 {
        self.ramp_pos as f64 * self.ramp_inv
    }

    /// The bank the ramp started from.
    #[inline(always)]
    pub fn previous(&self) -> &Bank {
        &self.banks[1 - self.target]
    }

    /// The bank the ramp is heading for: the most recent completed readout.
    #[inline(always)]
    pub fn target(&self) -> &Bank {
        &self.banks[self.target]
    }

    /// The tile activities on the sample being rendered.
    #[inline(always)]
    pub fn tiles_now(&self) -> [f64; TILES] {
        let (g, p, t) = (self.ramp(), &self.previous().tiles, &self.target().tiles);
        std::array::from_fn(|i| p[i] + g * (t[i] - p[i]))
    }

    /// The per-sample excitation factors, while the 2 ms interval after a
    /// tick is running and some tile moved.
    #[inline(always)]
    pub fn excitation(&self) -> Option<[f64; TILES]> {
        (self.excite_any && self.ramp_pos < self.excite_len).then_some(self.excite)
    }

    /// Samples of the re-excitation interval at the prepared rate.
    pub fn excite_len(&self) -> u32 {
        self.excite_len
    }

    /// `true` when the ramp has reached its target.
    pub fn settled(&self) -> bool {
        self.ramp_pos >= self.ramp_len
    }

    /// The readout field `q` of the last analysis, row-major.
    pub fn q(&self) -> &[f64] {
        &self.q
    }

    /// What the last analysis measured.
    pub fn measured(&self) -> &Measured {
        &self.measured
    }

    /// The path shapes (for the editor's overlay and the tests).
    pub fn shapes(&self) -> &PathShapes {
        &self.shapes
    }

    /// The 2-D analyzer (its last transform, for the tests).
    pub fn analyzer(&self) -> &SpectrumAnalyzer {
        &self.analyzer
    }

    /// Readouts refused because they were not finite. Stays 0.
    pub fn faults(&self) -> u32 {
        self.faults
    }

    /// Host reset: the fault counter starts over.
    pub fn clear_faults(&mut self) {
        self.faults = 0;
    }

    /// Test hook: the next analysis is corrupted, so the retention path
    /// runs through the production code.
    #[doc(hidden)]
    pub fn poison(&mut self) {
        self.poison = true;
    }
}
