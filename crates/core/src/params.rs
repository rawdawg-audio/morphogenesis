//! The one parameter schema (TDD §7).
//!
//! Every consumer derives from [`DESCRIPTORS`]: the engine, the state
//! format, CLAP (plain values), VST3 (normalized values through
//! [`ParamDesc::to_normalized`] / [`ParamDesc::to_plain`]), the editor and
//! the command-line tools.
//!
//! Values are stored in **plain** (physical) units everywhere. IDs and keys
//! are append-only and never repurposed (ADR 0001); `stable_schema_snapshot`
//! pins them.
//!
//! Adapted from Attractor's `params.rs` (ADR 0001, provenance): the
//! descriptor machinery is the sibling's, the table is this instrument's.

use std::fmt::Write as _;

/// Number of parameters.
pub const PARAM_COUNT: usize = 41;

/// Which readout of the shared field a note plays (TDD §5). Latched at
/// note-on; sounding notes keep theirs.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Mode {
    /// A closed path through the field is the waveform.
    Scan = 0,
    /// The field's radial spatial power spectrum is the harmonic spectrum.
    Spectrum = 1,
    /// Sixteen regions of the field drive sixteen damped resonators.
    Colony = 2,
}

impl Mode {
    pub const ALL: [Mode; 3] = [Mode::Scan, Mode::Spectrum, Mode::Colony];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            Mode::Scan => "Scan",
            Mode::Spectrum => "Spectrum",
            Mode::Colony => "Colony",
        }
    }

    /// The mode a plain parameter value selects (rounded, clamped).
    #[inline]
    pub fn from_plain(v: f64) -> Mode {
        if v < 0.5 {
            Mode::Scan
        } else if v < 1.5 {
            Mode::Spectrum
        } else {
            Mode::Colony
        }
    }
}

/// The closed path Scan reads (TDD §5.1).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ScanPath {
    Circle = 0,
    FigureEight = 1,
    /// A closed 2:3 Lissajous trace. Descriptive name; not a knot.
    Trefoil = 2,
}

impl ScanPath {
    pub const ALL: [ScanPath; 3] = [ScanPath::Circle, ScanPath::FigureEight, ScanPath::Trefoil];

    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn name(self) -> &'static str {
        match self {
            ScanPath::Circle => "Circle",
            ScanPath::FigureEight => "Figure Eight",
            ScanPath::Trefoil => "Trefoil Trace",
        }
    }

    #[inline]
    pub fn from_plain(v: f64) -> ScanPath {
        if v < 0.5 {
            ScanPath::Circle
        } else if v < 1.5 {
            ScanPath::FigureEight
        } else {
            ScanPath::Trefoil
        }
    }
}

/// Stable parameter identity. The discriminant is the index into
/// [`DESCRIPTORS`]; the host-visible numeric ID is [`ParamId::id`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[repr(u8)]
pub enum ParamId {
    Mode = 0,
    Feed = 1,
    Kill = 2,
    DiffusionU = 3,
    DiffusionRatio = 4,
    Evolution = 5,
    Freeze = 6,
    Seed = 7,
    Injection = 8,
    InjectRadius = 9,
    FieldBlend = 10,
    ScanPath = 11,
    ScanX = 12,
    ScanY = 13,
    ScanRadius = 14,
    Width = 15,
    Anchor = 16,
    SpectralTilt = 17,
    ColonyDecay = 18,
    ColonyInharm = 19,
    ColonyExcite = 20,
    Attack = 21,
    Decay = 22,
    Sustain = 23,
    Release = 24,
    Velocity = 25,
    OutputDb = 26,
    // Appended by ADR 0006 (motion).
    MotionRate = 27,
    DriftFeed = 28,
    DriftKill = 29,
    DriftDiffusion = 30,
    ScanOrbit = 31,
    ScanSpin = 32,
    ScanBreathe = 33,
    ScanMorph = 34,
    ProbeCross = 35,
    SpectrumFocus = 36,
    SpectrumAngle = 37,
    SpectrumSpin = 38,
    DisturbRate = 39,
    /// ADR 0009.
    World = 40,
}

/// First host-visible parameter ID.
pub const FIRST_ID: u32 = 100;

impl ParamId {
    /// Every parameter in schema order.
    pub const ALL: [ParamId; PARAM_COUNT] = [
        ParamId::Mode,
        ParamId::Feed,
        ParamId::Kill,
        ParamId::DiffusionU,
        ParamId::DiffusionRatio,
        ParamId::Evolution,
        ParamId::Freeze,
        ParamId::Seed,
        ParamId::Injection,
        ParamId::InjectRadius,
        ParamId::FieldBlend,
        ParamId::ScanPath,
        ParamId::ScanX,
        ParamId::ScanY,
        ParamId::ScanRadius,
        ParamId::Width,
        ParamId::Anchor,
        ParamId::SpectralTilt,
        ParamId::ColonyDecay,
        ParamId::ColonyInharm,
        ParamId::ColonyExcite,
        ParamId::Attack,
        ParamId::Decay,
        ParamId::Sustain,
        ParamId::Release,
        ParamId::Velocity,
        ParamId::OutputDb,
        ParamId::MotionRate,
        ParamId::DriftFeed,
        ParamId::DriftKill,
        ParamId::DriftDiffusion,
        ParamId::ScanOrbit,
        ParamId::ScanSpin,
        ParamId::ScanBreathe,
        ParamId::ScanMorph,
        ParamId::ProbeCross,
        ParamId::SpectrumFocus,
        ParamId::SpectrumAngle,
        ParamId::SpectrumSpin,
        ParamId::DisturbRate,
        ParamId::World,
    ];

    /// Index into [`DESCRIPTORS`] and [`ParamValues`].
    #[inline]
    pub const fn index(self) -> usize {
        self as usize
    }

    /// Host-visible stable numeric ID (100…140).
    #[inline]
    pub const fn id(self) -> u32 {
        FIRST_ID + self as u32
    }

    /// The parameter with this host-visible ID.
    #[inline]
    pub fn from_id(id: u32) -> Option<ParamId> {
        let index = id.checked_sub(FIRST_ID)? as usize;
        ParamId::ALL.get(index).copied()
    }

    /// The parameter with this state key.
    pub fn from_key(key: &str) -> Option<ParamId> {
        DESCRIPTORS.iter().find(|d| d.key == key).map(|d| d.id)
    }

    #[inline]
    pub fn desc(self) -> &'static ParamDesc {
        &DESCRIPTORS[self as usize]
    }
}

/// How a plain value maps to the normalized `0..=1` range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mapping {
    /// `plain = min + n * (max - min)`.
    Linear,
    /// `plain = min * (max / min)^n` (the times).
    Log,
    /// Whole numbers: `plain = round(min + n * (max - min))`.
    Stepped,
}

/// When a change of the base value takes effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    /// Follows the target through a one-pole smoother (see
    /// [`ParamDesc::smooth_ms`]) from the sample the change arrives at, and
    /// is heard continuously (Anchor, Width in Colony, Sustain, Velocity,
    /// Output, the Colony controls).
    Smoothed,
    /// Smoothed the same way, but the solver or the readout only looks at it
    /// on the 60 Hz field tick (the chemistry, the rate, the Scan geometry,
    /// Field Blend, Spectral Tilt).
    SmoothedTick,
    /// A switch that acts at the sample it arrives at and is observed by the
    /// next field tick (Freeze, Seed, Scan Path).
    Tick,
    /// Read when an envelope stage is entered; a running stage keeps its duration.
    StageEntry,
    /// Read at note-on; sounding notes keep their value (Engine) or the
    /// note's injection uses the value of that instant (Injection, Radius).
    NoteOn,
}

/// Editor grouping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    /// Which readout the next note plays.
    Engine,
    /// The shared chemical field: chemistry, rate, freeze, seed.
    Field,
    /// How a note-on disturbs the field.
    Injection,
    /// Scan path geometry and the field-to-signal blend.
    Scan,
    /// Spectrum-only controls.
    Spectrum,
    /// Colony-only controls.
    Colony,
    /// Stereo width, pitch anchor, output level.
    Output,
    /// ADSR and velocity.
    Envelope,
    /// The motion clock and what it moves in the chemistry (ADR 0006).
    Motion,
    /// The World engine (ADR 0009).
    World,
}

/// Unit, used for text formatting and parsing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unit {
    /// Dimensionless; `decimals` digits.
    None,
    /// An engine name.
    ModeName,
    /// A scan path name.
    PathName,
    /// A world's name (`Off` for none).
    WorldName,
    /// `Off` / `On`.
    OnOff,
    /// A whole number.
    Integer,
    /// Whole grid cells.
    Cells,
    /// Model-time units per second of audio.
    Rate,
    Seconds,
    Decibels,
    Milliseconds,
    /// Cycles per second.
    Hertz,
    /// Degrees of angle.
    Degrees,
    /// Events per second.
    PerSecond,
}

/// Everything known about one parameter.
#[derive(Clone, Copy, Debug)]
pub struct ParamDesc {
    pub id: ParamId,
    /// Stable key in state and preset documents.
    pub key: &'static str,
    /// Name shown by hosts and the editor.
    pub label: &'static str,
    pub unit: Unit,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub mapping: Mapping,
    pub scope: Scope,
    /// Smoothing time constant in milliseconds (the smoothed scopes only).
    pub smooth_ms: f64,
    pub group: Group,
    /// Digits after the decimal point in value text.
    pub decimals: u8,
    /// Every parameter here is automatable; the flag exists so adapters
    /// derive their host flags from the schema rather than assume it.
    pub automatable: bool,
    /// What the control does.
    pub tooltip: &'static str,
}

const fn p(
    id: ParamId,
    key: &'static str,
    label: &'static str,
    unit: Unit,
    range: (f64, f64, f64),
    mapping: Mapping,
    scope: Scope,
    smooth_ms: f64,
    group: Group,
    decimals: u8,
    tooltip: &'static str,
) -> ParamDesc {
    ParamDesc {
        id,
        key,
        label,
        unit,
        min: range.0,
        max: range.1,
        default: range.2,
        mapping,
        scope,
        smooth_ms,
        group,
        decimals,
        automatable: true,
        tooltip,
    }
}

use Group as G;
use Mapping::{Linear, Log, Stepped};
use ParamId as P;
use Scope as S;
use Unit as U;

/// The schema, in ID order (TDD §7).
pub static DESCRIPTORS: [ParamDesc; PARAM_COUNT] = [
    p(
        P::Mode,
        "mode",
        "Engine",
        U::ModeName,
        (0.0, 2.0, 0.0),
        Stepped,
        S::NoteOn,
        0.0,
        G::Engine,
        0,
        "How the next note reads the field. Scan: a closed path through it is the waveform. Spectrum: its spatial power spectrum is the harmonic spectrum. Colony: sixteen regions ring sixteen resonators. Notes that are sounding keep theirs.",
    ),
    p(
        P::Feed,
        "feed",
        "Feed F",
        U::None,
        (0.01, 0.08, 0.035),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Field,
        4,
        "Gray-Scott feed rate: how fast the reactant U is replenished. With Kill it decides whether the field forms spots, stripes, moving structures, a uniform state or dies out. Not a chaos amount.",
    ),
    p(
        P::Kill,
        "kill",
        "Kill k",
        U::None,
        (0.045, 0.075, 0.060),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Field,
        4,
        "Gray-Scott kill rate: how fast the product V is removed. High values with a low Feed let the pattern go extinct; the field then stays flat until it is reseeded or a note disturbs it.",
    ),
    p(
        P::DiffusionU,
        "diffusion_u",
        "Diffusion U",
        U::None,
        (0.08, 0.24, 0.16),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Field,
        3,
        "How fast the reactant U spreads between cells. Sets the size of the structures together with V:U.",
    ),
    p(
        P::DiffusionRatio,
        "diffusion_ratio",
        "V:U",
        U::None,
        (0.25, 0.75, 0.5),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Field,
        3,
        "Diffusion of the product V as a fraction of Diffusion U. The editor shows the resulting Dv.",
    ),
    p(
        P::Evolution,
        "evolution",
        "Evolution Rate",
        U::Rate,
        (0.0, 480.0, 180.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Field,
        1,
        "Model time the field advances per second of audio. 0 stops the chemistry; notes still disturb the field. The field only advances while the host is processing audio.",
    ),
    p(
        P::Freeze,
        "freeze",
        "Freeze Field",
        U::OnOff,
        (0.0, 1.0, 0.0),
        Stepped,
        S::Tick,
        0.0,
        G::Field,
        0,
        "Stops the chemistry and ignores what notes would inject. The readouts still follow the Scan geometry, Field Blend and Width. Nothing is caught up when it is released.",
    ),
    p(
        P::Seed,
        "seed",
        "Seed",
        U::Integer,
        (0.0, 65_535.0, 2026.0),
        Stepped,
        S::Tick,
        0.0,
        G::Field,
        0,
        "Chooses the six starting patches of the field. Changing it restarts the field from that seed on the next field tick (a 60th of a second). The same seed and the same notes give the same performance.",
    ),
    p(
        P::Injection,
        "injection",
        "Injection",
        U::None,
        (0.0, 1.0, 0.35),
        Linear,
        S::NoteOn,
        0.0,
        G::Injection,
        3,
        "How much of the reactant a note-on converts to product around the key's place in the field, scaled by velocity. 0 lets notes play the field without changing it.",
    ),
    p(
        P::InjectRadius,
        "inject_radius",
        "Injection Radius",
        U::Cells,
        (2.0, 6.0, 4.0),
        Stepped,
        S::NoteOn,
        0.0,
        G::Injection,
        0,
        "Radius of the disturbance of a note-on, in grid cells.",
    ),
    p(
        P::FieldBlend,
        "field_blend",
        "Field Blend",
        U::None,
        (0.0, 1.0, 0.65),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "What Scan and Spectrum read: the depletion of U at 0, the product V (saturated) at 1. Colony always measures V.",
    ),
    p(
        P::ScanPath,
        "scan_path",
        "Scan Path",
        U::PathName,
        (0.0, 2.0, 0.0),
        Stepped,
        S::Tick,
        0.0,
        G::Scan,
        0,
        "The closed path Scan reads once per cycle of the note: a circle, a figure eight or a three-lobed trace. Changes crossfade over one field tick. Scan only.",
    ),
    p(
        P::ScanX,
        "scan_x",
        "Scan Center X",
        U::None,
        (0.0, 1.0, 0.5),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Horizontal centre of the scan path, as a fraction of the field. The field wraps: 0 and 1 are the same place. Scan only.",
    ),
    p(
        P::ScanY,
        "scan_y",
        "Scan Center Y",
        U::None,
        (0.0, 1.0, 0.5),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Vertical centre of the scan path, as a fraction of the field. The field wraps. Scan only.",
    ),
    p(
        P::ScanRadius,
        "scan_radius",
        "Scan Radius",
        U::None,
        (0.08, 0.45, 0.32),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Size of the scan path as a fraction of the field. A larger path crosses more structures and gives more harmonics; it never changes the pitch. Scan only.",
    ),
    p(
        P::Width,
        "width",
        "Stereo Width",
        U::None,
        (0.0, 1.0, 0.3),
        Linear,
        S::Smoothed,
        40.0,
        G::Output,
        3,
        "Scan: left and right read paths a little apart. Spectrum: left weights horizontal structure, right vertical. Colony: the four tile columns are panned. 0 is exact mono.",
    ),
    p(
        P::Anchor,
        "anchor",
        "Pitch Anchor",
        U::None,
        (0.0, 1.0, 0.2),
        Linear,
        S::Smoothed,
        20.0,
        G::Output,
        3,
        "Blends a plain sine at the note's pitch with the field's sound. 0 is the field alone, which is silent when the field is flat. 1 is the sine alone.",
    ),
    p(
        P::SpectralTilt,
        "spectral_tilt",
        "Spectral Tilt",
        U::None,
        (0.0, 1.5, 0.25),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Spectrum,
        3,
        "Spectrum only: harmonic n is scaled by n to the power of minus this value. 0 leaves the field's spectrum as measured; higher values darken it.",
    ),
    p(
        P::ColonyDecay,
        "colony_decay",
        "Resonance Decay",
        U::Seconds,
        (0.04, 4.0, 0.7),
        Log,
        S::Smoothed,
        40.0,
        G::Colony,
        2,
        "Colony only: time for a resonator to fall to 37% of its level.",
    ),
    p(
        P::ColonyInharm,
        "colony_inharm",
        "Inharmonicity",
        U::None,
        (0.0, 1.0, 0.35),
        Linear,
        S::Smoothed,
        40.0,
        G::Colony,
        3,
        "Colony only: stretches the resonators away from whole multiples of the note and lets each region's activity detune its resonator. 0 is a harmonic series.",
    ),
    p(
        P::ColonyExcite,
        "colony_excite",
        "Activity Excitation",
        U::None,
        (0.0, 1.0, 0.65),
        Linear,
        S::Smoothed,
        40.0,
        G::Colony,
        3,
        "Colony only: how strongly a change of a region's activity pulls its resonator's level towards how full the region is. At 0 a note rings once at its start and decays.",
    ),
    p(
        P::Attack,
        "attack_ms",
        "Attack",
        U::Milliseconds,
        (2.0, 10_000.0, 25.0),
        Log,
        S::StageEntry,
        0.0,
        G::Envelope,
        1,
        "Time to rise from silence to full level. Read when a note starts.",
    ),
    p(
        P::Decay,
        "decay_ms",
        "Decay",
        U::Milliseconds,
        (2.0, 10_000.0, 350.0),
        Log,
        S::StageEntry,
        0.0,
        G::Envelope,
        1,
        "Time to fall from full level to the sustain level. Read when the decay starts.",
    ),
    p(
        P::Sustain,
        "sustain",
        "Sustain",
        U::None,
        (0.0, 1.0, 0.75),
        Linear,
        S::Smoothed,
        10.0,
        G::Envelope,
        3,
        "Level held while the key (or the pedal) is down. Moves sounding notes.",
    ),
    p(
        P::Release,
        "release_ms",
        "Release",
        U::Milliseconds,
        (2.0, 20_000.0, 1000.0),
        Log,
        S::StageEntry,
        0.0,
        G::Envelope,
        1,
        "Time to fade to silence after the key and the pedal are up. Read when the release starts.",
    ),
    p(
        P::Velocity,
        "velocity",
        "Velocity",
        U::None,
        (0.0, 1.0, 0.8),
        Linear,
        S::Smoothed,
        10.0,
        G::Envelope,
        3,
        "How much key velocity changes loudness. 0 plays every note at full level. Velocity always scales the injection.",
    ),
    p(
        P::OutputDb,
        "output_db",
        "Output",
        U::Decibels,
        (-60.0, 6.0, -6.0),
        Linear,
        S::Smoothed,
        20.0,
        G::Output,
        1,
        "Output level. Each voice also has a fixed 12 dB of headroom, so one note is quieter than a chord. Nothing normalizes a quiet field.",
    ),    p(
        P::MotionRate,
        "motion_rate",
        "Motion Rate",
        U::Hertz,
        (0.005, 2.0, 0.05),
        Log,
        S::SmoothedTick,
        40.0,
        G::Motion,
        3,
        "The base speed of everything that moves by itself: the drifts of the chemistry, the scan path and the spectral angle. Each of them runs at its own fixed fraction of this rate, so together they do not repeat. Counted on processed samples, like the field.",
    ),
    p(
        P::DriftFeed,
        "drift_feed",
        "Feed Drift",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Motion,
        3,
        "Lets Feed swing slowly around its setting, by up to 0.012 either way at 1. 0 leaves it still. A swing that reaches a region where the pattern dies will kill it.",
    ),
    p(
        P::DriftKill,
        "drift_kill",
        "Kill Drift",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Motion,
        3,
        "Lets Kill swing slowly around its setting, by up to 0.005 either way at 1, at its own pace. 0 leaves it still.",
    ),
    p(
        P::DriftDiffusion,
        "drift_diffusion",
        "Diffusion Drift",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Motion,
        3,
        "Lets Diffusion U swing slowly around its setting, by up to 0.08 either way at 1: the structures grow and shrink, which moves the harmonics Spectrum emphasizes. 0 leaves it still.",
    ),
    p(
        P::ScanOrbit,
        "scan_orbit",
        "Path Orbit",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Scan only: the centre of the scan path wanders around its setting, up to a quarter of the field at 1, so the waveform keeps changing even on a pattern that stands still.",
    ),
    p(
        P::ScanSpin,
        "scan_spin",
        "Path Spin",
        U::None,
        (-1.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Scan only: turns the Figure Eight and the Trefoil about their centre, one way or the other. A circle is the same whichever way it is turned, so this does nothing to it.",
    ),
    p(
        P::ScanBreathe,
        "scan_breathe",
        "Path Breathe",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Scan only: the scan path grows and shrinks around its radius, by up to half at 1. A larger path crosses more structures: the tone brightens and darkens. Never changes the pitch.",
    ),
    p(
        P::ScanMorph,
        "scan_morph",
        "Path Morph",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Scan only: bends the scan path towards the next shape (Circle to Figure Eight, Figure Eight to Trefoil, Trefoil to Circle) and back, up to all the way at 1.",
    ),
    p(
        P::ProbeCross,
        "probe_cross",
        "Probe Cross",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Scan,
        3,
        "Scan only: a second probe half the field away bends where the first one reads along its path. The two regions interact in one waveform; the pitch is unchanged. 0 reads one path only.",
    ),
    p(
        P::SpectrumFocus,
        "spectrum_focus",
        "Spectral Focus",
        U::None,
        (0.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Spectrum,
        3,
        "Spectrum only: at 0 structures of every direction are averaged; towards 1 only those lying across the Spectral Angle are counted, so stripes and lattices sound different from different angles.",
    ),
    p(
        P::SpectrumAngle,
        "spectrum_angle",
        "Spectral Angle",
        U::Degrees,
        (0.0, 180.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Spectrum,
        1,
        "Spectrum only: the direction Spectral Focus listens along. With Width, left and right listen up to 45 degrees to either side of it.",
    ),
    p(
        P::SpectrumSpin,
        "spectrum_spin",
        "Spectral Spin",
        U::None,
        (-1.0, 1.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Spectrum,
        3,
        "Spectrum only: turns the Spectral Angle by itself, one way or the other, at a fraction of the Motion Rate. Needs Spectral Focus above 0 to be heard.",
    ),
    p(
        P::DisturbRate,
        "disturb_rate",
        "Disturbance Rate",
        U::PerSecond,
        (0.0, 8.0, 0.0),
        Linear,
        S::SmoothedTick,
        40.0,
        G::Injection,
        2,
        "How often a held note disturbs the field again, each time a little further from its key's place, with the note's velocity and the current Injection and Radius. 0: only the note-on disturbs. Stops when the note is released.",
    ),
    p(
        P::World,
        "world",
        "World",
        U::WorldName,
        (0.0, crate::world::WORLDS as f64, 0.0),
        Stepped,
        S::Tick,
        0.0,
        G::World,
        0,
        "Off: the three engines play. Any other: an excitable medium that pushes, weighs down or damps one simulated body (a membrane, a stiff plate or sixty-four strings) is heard instead of them. One body, so one pitch: the last key played tunes it, up to about 500 Hz at 48 kHz. Changing it starts medium and body anew. Heavy on the processor.",
    ),
];

impl ParamDesc {
    /// `true` for whole-number parameters.
    #[inline]
    pub fn is_stepped(&self) -> bool {
        self.mapping == Mapping::Stepped
    }

    /// Number of steps between `min` and `max` for a stepped parameter, 0 otherwise.
    pub fn step_count(&self) -> u32 {
        if self.is_stepped() {
            (self.max - self.min) as u32
        } else {
            0
        }
    }

    /// Plain value for a normalized one. `n` is clamped to `0..=1`; the
    /// ends map to exactly `min` and `max`. Stepped parameters round to the
    /// nearest whole number (halves away from zero).
    pub fn to_plain(&self, n: f64) -> f64 {
        let n = if n.is_nan() { 0.0 } else { n.clamp(0.0, 1.0) };
        if n <= 0.0 {
            return self.min;
        }
        if n >= 1.0 {
            return self.max;
        }
        let v = match self.mapping {
            Mapping::Linear => self.min + n * (self.max - self.min),
            Mapping::Log => self.min * (self.max / self.min).powf(n),
            Mapping::Stepped => (self.min + n * (self.max - self.min)).round(),
        };
        v.clamp(self.min, self.max)
    }

    /// Normalized value for a plain one (clamped to the range).
    pub fn to_normalized(&self, plain: f64) -> f64 {
        let v = if plain.is_nan() { self.default } else { plain.clamp(self.min, self.max) };
        if v <= self.min {
            return 0.0;
        }
        if v >= self.max {
            return 1.0;
        }
        let n = match self.mapping {
            Mapping::Linear | Mapping::Stepped => (v - self.min) / (self.max - self.min),
            Mapping::Log => (v / self.min).ln() / (self.max / self.min).ln(),
        };
        n.clamp(0.0, 1.0)
    }

    /// Normalized default.
    pub fn default_normalized(&self) -> f64 {
        self.to_normalized(self.default)
    }

    /// Automation input: `None` for NaN or infinity (the event is ignored),
    /// otherwise the value clamped into the range, rounded if the parameter
    /// is stepped, with [`flush_tiny`] applied.
    #[inline]
    pub fn sanitize_plain(&self, plain: f64) -> Option<f64> {
        if !plain.is_finite() {
            return None;
        }
        let v = flush_tiny(plain).clamp(self.min, self.max);
        Some(if self.is_stepped() { v.round() } else { v })
    }

    /// Automation input in normalized form (VST3): `None` for non-finite,
    /// otherwise the plain value exactly as [`sanitize_plain`](Self::sanitize_plain)
    /// would store it: what the adapter stores must be what the engine plays.
    #[inline]
    pub fn sanitize_normalized(&self, n: f64) -> Option<f64> {
        if !n.is_finite() {
            return None;
        }
        self.sanitize_plain(self.to_plain(n))
    }

    /// State input: only finite values inside the range are valid, and a
    /// stepped parameter's value must be a whole number. Nothing is clamped
    /// or rounded.
    #[inline]
    pub fn is_valid_plain(&self, plain: f64) -> bool {
        plain.is_finite() && plain >= self.min && plain <= self.max && (!self.is_stepped() || plain.fract() == 0.0)
    }

    /// Unit text for hosts that show it separately from the number.
    pub fn unit_label(&self) -> &'static str {
        match self.unit {
            Unit::None | Unit::ModeName | Unit::PathName | Unit::WorldName | Unit::OnOff | Unit::Integer => "",
            Unit::Cells => "cells",
            Unit::Rate => "t/s",
            Unit::Seconds => "s",
            Unit::Decibels => "dB",
            Unit::Milliseconds => "ms",
            Unit::Hertz => "Hz",
            Unit::Degrees => "°",
            Unit::PerSecond => "/s",
        }
    }

    /// Value text with its unit, e.g. `Scan`, `Figure Eight`, `On`, `0.0350`,
    /// `180.0 t/s`, `4 cells`, `0.70 s`, `25.0 ms`, `1.50 s`, `-6.0 dB`, `2026`.
    pub fn format_plain(&self, plain: f64) -> String {
        let v = if plain.is_finite() { plain.clamp(self.min, self.max) } else { self.default };
        let mut s = String::new();
        let d = self.decimals as usize;
        match self.unit {
            Unit::None => {
                let _ = write!(s, "{v:.d$}");
            }
            Unit::ModeName => s.push_str(Mode::from_plain(v).name()),
            Unit::PathName => s.push_str(ScanPath::from_plain(v).name()),
            Unit::WorldName => s.push_str(crate::world::NAMES[(v.round() as usize).min(crate::world::WORLDS)]),
            Unit::OnOff => s.push_str(if v >= 0.5 { "On" } else { "Off" }),
            Unit::Integer => {
                let _ = write!(s, "{}", v.round() as i64);
            }
            Unit::Cells => {
                let _ = write!(s, "{} cells", v.round() as i64);
            }
            Unit::Rate => {
                let _ = write!(s, "{v:.d$} t/s");
            }
            Unit::Seconds => {
                let _ = write!(s, "{v:.d$} s");
            }
            Unit::Decibels => {
                let _ = write!(s, "{v:.d$} dB");
            }
            Unit::Milliseconds => {
                if v < 1000.0 {
                    let _ = write!(s, "{v:.d$} ms");
                } else {
                    let _ = write!(s, "{:.2} s", v / 1000.0);
                }
            }
            Unit::Hertz => {
                let _ = write!(s, "{v:.d$} Hz");
            }
            Unit::Degrees => {
                let _ = write!(s, "{v:.d$}°");
            }
            Unit::PerSecond => {
                let _ = write!(s, "{v:.d$} /s");
            }
        }
        s
    }

    /// Value text for a normalized value.
    pub fn format_normalized(&self, n: f64) -> String {
        self.format_plain(self.to_plain(n))
    }

    /// Parses value text: a name (Engine, Scan Path, Freeze) or a number
    /// with an optional unit. Times accept `ms` and `s`. Returns the plain
    /// value clamped into the range (and rounded if stepped), or `None`.
    pub fn parse_plain(&self, text: &str) -> Option<f64> {
        let t = text.trim();
        let lower = t.to_lowercase();
        match self.unit {
            Unit::ModeName => {
                for m in Mode::ALL {
                    if lower == m.name().to_lowercase() {
                        return Some(m.index() as f64);
                    }
                }
            }
            Unit::PathName => {
                for m in ScanPath::ALL {
                    if lower == m.name().to_lowercase()
                        || (m == ScanPath::Trefoil && lower == "trefoil")
                        || (m == ScanPath::FigureEight && lower == "eight")
                    {
                        return Some(m.index() as f64);
                    }
                }
            }
            Unit::WorldName => {
                if let Some(i) = crate::world::NAMES.iter().position(|n| lower == n.to_lowercase()) {
                    return Some(i as f64);
                }
            }
            Unit::OnOff => match lower.as_str() {
                "on" | "frozen" | "true" => return Some(1.0),
                "off" | "false" => return Some(0.0),
                _ => {}
            },
            _ => {}
        }
        let split = t.find(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == 'e' || c == 'E')).unwrap_or(t.len());
        // "1e" or "e" alone are not numbers; `parse` rejects them.
        let (number, suffix) = t.split_at(split);
        let value: f64 = number.trim().parse().ok()?;
        if !value.is_finite() {
            return None;
        }
        let suffix = suffix.trim().to_ascii_lowercase();
        let plain = match (self.unit, suffix.as_str()) {
            (_, "") => value,
            (Unit::Milliseconds, "ms") => value,
            (Unit::Milliseconds, "s") => value * 1000.0,
            (Unit::Seconds, "s") => value,
            (Unit::Seconds, "ms") => value / 1000.0,
            (Unit::Decibels, "db") => value,
            (Unit::Cells, "cells") | (Unit::Cells, "cell") => value,
            (Unit::Rate, "t/s") => value,
            (Unit::Hertz, "hz") => value,
            (Unit::Degrees, "°") | (Unit::Degrees, "deg") => value,
            (Unit::PerSecond, "/s") => value,
            _ => return None,
        };
        self.sanitize_plain(plain)
    }
}

/// A complete set of plain parameter values, in schema order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParamValues(pub [f64; PARAM_COUNT]);

impl Default for ParamValues {
    fn default() -> Self {
        ParamValues(std::array::from_fn(|i| DESCRIPTORS[i].default))
    }
}

/// Magnitudes below this are taken as exactly zero wherever a value enters
/// the instrument (parameters, state documents, velocities).
pub const TINY: f64 = 1.0e-30;

/// `0.0` for a magnitude below [`TINY`], otherwise `v` unchanged.
///
/// No control of this instrument means anything at 1e-30 of its range, and
/// a value like 1e-310 would otherwise turn into subnormal arithmetic in
/// the voice loop, which some processors execute a hundred times slower.
/// Applied at admission, so the engine, the host's read-back and a saved
/// state all hold the same number.
#[inline]
pub fn flush_tiny(v: f64) -> f64 {
    if v.abs() < TINY {
        0.0
    } else {
        v
    }
}

impl ParamValues {
    #[inline]
    pub fn get(&self, id: ParamId) -> f64 {
        self.0[id.index()]
    }

    /// Stores a plain value, clamped into the range (rounded if stepped);
    /// non-finite values are ignored.
    #[inline]
    pub fn set(&mut self, id: ParamId, plain: f64) {
        if let Some(v) = id.desc().sanitize_plain(plain) {
            self.0[id.index()] = v;
        }
    }

    /// Builder form of [`set`](Self::set).
    pub fn with(mut self, id: ParamId, plain: f64) -> Self {
        self.set(id, plain);
        self
    }

    #[inline]
    pub fn normalized(&self, id: ParamId) -> f64 {
        id.desc().to_normalized(self.get(id))
    }

    /// `true` if every value is valid state input (finite, in range, whole where stepped).
    pub fn is_valid(&self) -> bool {
        DESCRIPTORS.iter().all(|d| d.is_valid_plain(self.0[d.id.index()]))
    }

    /// The engine the next note will use.
    #[inline]
    pub fn mode(&self) -> Mode {
        Mode::from_plain(self.get(ParamId::Mode))
    }

    /// The scan path the next field tick will read.
    #[inline]
    pub fn scan_path(&self) -> ScanPath {
        ScanPath::from_plain(self.get(ParamId::ScanPath))
    }

    /// The seed of the field.
    #[inline]
    pub fn seed(&self) -> u16 {
        self.get(ParamId::Seed).clamp(0.0, 65_535.0) as u16
    }

    /// `true` while Freeze Field is on.
    #[inline]
    pub fn frozen(&self) -> bool {
        self.get(ParamId::Freeze) >= 0.5
    }

    /// The world that plays, `1…10`, or 0 when the three engines do (ADR 0009).
    #[inline]
    pub fn world(&self) -> usize {
        self.get(ParamId::World).clamp(0.0, crate::world::WORLDS as f64) as usize
    }

    /// Injection radius in whole cells, 2…6.
    #[inline]
    pub fn inject_radius(&self) -> u32 {
        self.get(ParamId::InjectRadius).clamp(2.0, 6.0) as u32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stable identity of every parameter: `(id, key, min, max, default)`.
    /// Changing a row breaks saved sessions; new parameters are appended.
    #[test]
    fn stable_schema_snapshot() {
        let want: [(u32, &str, f64, f64, f64); PARAM_COUNT] = [
            (100, "mode", 0.0, 2.0, 0.0),
            (101, "feed", 0.01, 0.08, 0.035),
            (102, "kill", 0.045, 0.075, 0.060),
            (103, "diffusion_u", 0.08, 0.24, 0.16),
            (104, "diffusion_ratio", 0.25, 0.75, 0.5),
            (105, "evolution", 0.0, 480.0, 180.0),
            (106, "freeze", 0.0, 1.0, 0.0),
            (107, "seed", 0.0, 65535.0, 2026.0),
            (108, "injection", 0.0, 1.0, 0.35),
            (109, "inject_radius", 2.0, 6.0, 4.0),
            (110, "field_blend", 0.0, 1.0, 0.65),
            (111, "scan_path", 0.0, 2.0, 0.0),
            (112, "scan_x", 0.0, 1.0, 0.5),
            (113, "scan_y", 0.0, 1.0, 0.5),
            (114, "scan_radius", 0.08, 0.45, 0.32),
            (115, "width", 0.0, 1.0, 0.3),
            (116, "anchor", 0.0, 1.0, 0.2),
            (117, "spectral_tilt", 0.0, 1.5, 0.25),
            (118, "colony_decay", 0.04, 4.0, 0.7),
            (119, "colony_inharm", 0.0, 1.0, 0.35),
            (120, "colony_excite", 0.0, 1.0, 0.65),
            (121, "attack_ms", 2.0, 10000.0, 25.0),
            (122, "decay_ms", 2.0, 10000.0, 350.0),
            (123, "sustain", 0.0, 1.0, 0.75),
            (124, "release_ms", 2.0, 20000.0, 1000.0),
            (125, "velocity", 0.0, 1.0, 0.8),
            (126, "output_db", -60.0, 6.0, -6.0),
            // ADR 0006.
            (127, "motion_rate", 0.005, 2.0, 0.05),
            (128, "drift_feed", 0.0, 1.0, 0.0),
            (129, "drift_kill", 0.0, 1.0, 0.0),
            (130, "drift_diffusion", 0.0, 1.0, 0.0),
            (131, "scan_orbit", 0.0, 1.0, 0.0),
            (132, "scan_spin", -1.0, 1.0, 0.0),
            (133, "scan_breathe", 0.0, 1.0, 0.0),
            (134, "scan_morph", 0.0, 1.0, 0.0),
            (135, "probe_cross", 0.0, 1.0, 0.0),
            (136, "spectrum_focus", 0.0, 1.0, 0.0),
            (137, "spectrum_angle", 0.0, 180.0, 0.0),
            (138, "spectrum_spin", -1.0, 1.0, 0.0),
            (139, "disturb_rate", 0.0, 8.0, 0.0),
            // ADR 0009.
            (140, "world", 0.0, 10.0, 0.0),
        ];
        for (i, (id, key, min, max, default)) in want.iter().enumerate() {
            let d = &DESCRIPTORS[i];
            assert_eq!(d.id.index(), i, "descriptor order");
            assert_eq!(ParamId::ALL[i], d.id);
            assert_eq!((d.id.id(), d.key, d.min, d.max, d.default), (*id, *key, *min, *max, *default), "row {i}");
            assert_eq!(ParamId::from_id(*id), Some(d.id));
            assert_eq!(ParamId::from_key(key), Some(d.id));
            assert!(d.automatable && !d.label.is_empty() && !d.tooltip.is_empty());
            assert!(d.is_valid_plain(d.default));
        }
        assert_eq!(ParamId::from_id(99), None);
        assert_eq!(ParamId::from_id(141), None);
        assert_eq!(ParamId::from_key("rate"), None);
        let mut keys: Vec<&str> = DESCRIPTORS.iter().map(|d| d.key).collect();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), PARAM_COUNT, "keys are unique");
    }

    #[test]
    fn mappings_hit_their_ends_exactly_and_round_trip() {
        for d in DESCRIPTORS.iter() {
            assert_eq!(d.to_plain(0.0), d.min, "{}", d.key);
            assert_eq!(d.to_plain(1.0), d.max, "{}", d.key);
            assert_eq!(d.to_normalized(d.min), 0.0);
            assert_eq!(d.to_normalized(d.max), 1.0);
            assert_eq!(d.to_plain(f64::NAN), d.min);
            assert_eq!(d.to_plain(-3.0), d.min);
            assert_eq!(d.to_plain(7.0), d.max);
            for k in 0..=200 {
                let n = k as f64 / 200.0;
                let v = d.to_plain(n);
                assert!(v >= d.min && v <= d.max);
                if d.is_stepped() {
                    assert_eq!(v.fract(), 0.0);
                    assert_eq!(d.to_plain(d.to_normalized(v)), v);
                } else {
                    assert!((d.to_normalized(v) - n).abs() < 1e-12, "{} at {n}", d.key);
                }
            }
        }
        // The log law of the labelled positive ranges (TDD §7).
        let a = P::Attack.desc();
        assert!((a.to_plain(0.5) - (2.0f64 * 10_000.0).sqrt()).abs() < 1e-9);
        let c = P::ColonyDecay.desc();
        assert!((c.to_plain(0.5) - 0.4).abs() < 1e-12);
        assert_eq!(P::Seed.desc().step_count(), 65_535);
        assert_eq!(P::Mode.desc().step_count(), 2);
        assert_eq!(P::Feed.desc().step_count(), 0);
    }

    #[test]
    fn automation_is_clamped_rounded_or_refused() {
        let f = P::Feed.desc();
        assert_eq!(f.sanitize_plain(1.0), Some(0.08));
        assert_eq!(f.sanitize_plain(-1.0), Some(0.01));
        assert_eq!(f.sanitize_plain(f64::NAN), None);
        assert_eq!(f.sanitize_plain(f64::INFINITY), None);
        assert_eq!(P::Seed.desc().sanitize_plain(2026.4), Some(2026.0));
        assert_eq!(P::Seed.desc().sanitize_plain(1e9), Some(65_535.0));
        assert_eq!(P::InjectRadius.desc().sanitize_plain(3.5), Some(4.0));
        assert_eq!(P::Evolution.desc().sanitize_plain(1e-300), Some(0.0));
        assert_eq!(P::Mode.desc().sanitize_normalized(0.74), Some(1.0));
        assert_eq!(P::Mode.desc().sanitize_normalized(0.76), Some(2.0));
        assert_eq!(P::Mode.desc().sanitize_normalized(f64::NAN), None);
        assert!(!P::Seed.desc().is_valid_plain(1.5));
        assert!(!P::Feed.desc().is_valid_plain(0.5));
        assert!(P::Feed.desc().is_valid_plain(0.08));
        let mut v = ParamValues::default();
        v.set(P::Kill, f64::NAN);
        assert_eq!(v.get(P::Kill), 0.060);
        assert!(v.is_valid());
        v.0[P::Mode.index()] = 0.5;
        assert!(!v.is_valid());
    }

    #[test]
    fn text_formats_and_parses() {
        let cases: [(ParamId, f64, &str); 14] = [
            (P::World, 0.0, "Off"),
            (P::World, 4.0, "Struck Sheet"),
            (P::Mode, 1.0, "Spectrum"),
            (P::ScanPath, 2.0, "Trefoil Trace"),
            (P::Freeze, 1.0, "On"),
            (P::Feed, 0.035, "0.0350"),
            (P::Evolution, 180.0, "180.0 t/s"),
            (P::InjectRadius, 4.0, "4 cells"),
            (P::ColonyDecay, 0.7, "0.70 s"),
            (P::Attack, 25.0, "25.0 ms"),
            (P::Release, 1500.0, "1.50 s"),
            (P::OutputDb, -6.0, "-6.0 dB"),
            (P::Seed, 2026.0, "2026"),
            (P::Anchor, 0.2, "0.200"),
        ];
        for (id, plain, text) in cases {
            let d = id.desc();
            assert_eq!(d.format_plain(plain), text);
            let back = d.parse_plain(text).unwrap_or_else(|| panic!("parse {text}"));
            assert!((back - plain).abs() <= 1e-9 * plain.abs().max(1.0), "{text} -> {back}");
        }
        assert_eq!(P::Mode.desc().parse_plain(" colony "), Some(2.0));
        assert_eq!(P::ScanPath.desc().parse_plain("figure eight"), Some(1.0));
        assert_eq!(P::Freeze.desc().parse_plain("off"), Some(0.0));
        assert_eq!(P::Release.desc().parse_plain("2 s"), Some(2000.0));
        assert_eq!(P::ColonyDecay.desc().parse_plain("500 ms"), Some(0.5));
        assert_eq!(P::OutputDb.desc().parse_plain("99"), Some(6.0));
        assert_eq!(P::OutputDb.desc().parse_plain("3 ms"), None);
        assert_eq!(P::Feed.desc().parse_plain("abc"), None);
        assert_eq!(P::Feed.desc().parse_plain("e"), None);
        assert_eq!(P::Feed.desc().parse_plain("nan"), None);
        assert_eq!(P::Feed.desc().format_plain(f64::NAN), "0.0350");
        assert_eq!(P::Mode.desc().format_normalized(1.0), "Colony");
        assert_eq!(P::Attack.desc().unit_label(), "ms");
    }

    #[test]
    fn patch_accessors() {
        let v = ParamValues::default();
        assert_eq!(v.mode(), Mode::Scan);
        assert_eq!(v.scan_path(), ScanPath::Circle);
        assert_eq!(v.seed(), 2026);
        assert!(!v.frozen());
        assert_eq!(v.inject_radius(), 4);
        assert_eq!((v.world(), v.with(P::World, 10.0).world(), v.with(P::World, 99.0).world()), (0, 10, 10));
        assert_eq!(P::World.desc().parse_plain(" footsteps "), Some(10.0));
        let v = v.with(P::Mode, 2.0).with(P::Freeze, 1.0).with(P::ScanPath, 1.0).with(P::Seed, 70_000.0);
        assert_eq!((v.mode(), v.scan_path(), v.seed(), v.frozen()), (Mode::Colony, ScanPath::FigureEight, 65_535, true));
        assert!((v.normalized(P::Seed) - 1.0).abs() < 1e-15);
        assert_eq!(flush_tiny(1e-31), 0.0);
        assert_eq!(flush_tiny(-1e-29), -1e-29);
    }
}
