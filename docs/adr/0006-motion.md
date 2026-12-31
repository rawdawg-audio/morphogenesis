# ADR 0006 — Motion: owner-directed amendments after the first listening

Status: accepted as direction by the owner on 2026-12-30; implemented except the investigation of other models (the table at the end) · 2026-12-30

## Why

The owner listened to the factory presets of `9b6f841` and found most of them static and similar in tone. That
is the first MOR-15 result, and it is a fail. Measured with the production engine (one key held 30 s on a new
field, the change of the third-octave band shape between half-second frames two seconds apart; 0 is a frozen
tone, about 0.5 a tone that turns over completely):

| Finding | Evidence |
|---|---|
| Four presets do not move at all | Ionic Cathedral 0.002, Cellular Mist 0.000, Chemical Organ 0.016, Blooming Glass 0.014 |
| Twelve of 18 use chemistry that settles | only Feed 0.014…0.024 with Kill 0.045…0.0555 keeps changing (35 of 884 surveyed Feed/Kill cells) |
| Where the chemistry keeps moving, the sound flutters but does not develop | restless cells: 0.3…0.6 at every lag from half a second on, first-to-last-five-seconds difference small |
| All six Spectrum presets peak in the same band | the 400 Hz band of a 110 Hz note (harmonic 4); nearest-neighbour shape distance 0.19…0.29 of a possible 1.41 |
| The Anchor is not the cause for Scan and Spectrum, but it is the sound of three Colony presets | Anchor forced to 0: Scan/Spectrum numbers unchanged; Symbiotic Pulse −45 → −63 dB(A), Spore Bells and Glass Germination likewise |
| The seed hardly matters to the tone | seeds 1, 2026, 40000: the same centroid and motion per preset within a few percent |
| Four Colony presets are inaudible on a held note | −67 … −146 dB(A) after the first second (ADR 0004, amendment 1; applied later, on 2026-12-30) |

The causes are in the design, not in the preset values: a pattern has one characteristic wavelength, so a radial
spectrum of any pattern is one bump at harmonic 4…7; a settled pattern read at a fixed place is a fixed
waveform; a restless pattern is statistically stationary. Prototypes with host automation (the same engine, the
parameters moved from outside) showed what helps: moving the scan path over a *settled* field raises the motion
from 0.01 to 0.15…0.32, a radius sweep moves the centroid over more than an octave, a Diffusion sweep moves
Spectrum's bump from harmonic 4 to 7, Feed/Kill sweeps help moderately and can drive the field extinct.

The owner's direction (verbatim headings): nonstationary chemistry; moving scanning trajectories; chemical
disturbances throughout sustained notes; directional spectral extraction; multiple interacting probes;
investigate FitzHugh–Nagumo and Brusselator; and a measurable timbral-evolution acceptance test with a
loudness-matched near-duplicate comparison.

## Scope

These amend `Morphogenesis-TDD.md` §1 (scope), §4–§5 (readouts), §7 (parameters), §9 (state, presets) and §12
(acceptance). The TDD file itself is not rewritten; this ADR is the amendment and `AGENTS.md` points here.
Everything below is **off at its default**: a patch with the thirteen new parameters at their defaults renders
bit-identically to the instrument before this ADR (`mor13_motion::defaults_are_the_instrument_before_motion`).

Not in scope: random modulation (everything here is deterministic), tempo sync, per-voice fields, audio-rate
cross-modulation between oscillators, new models in the plugin (the two named models are an offline
investigation, ADR 0007, and enter the plugin only by a further owner decision).

### The motion clock

Eleven phases `φ_j` (turns), one per destination, advance on every field tick by `Motion Rate · ρ_j / 60`. They
are counted on field ticks, so on processed samples only: no wall clock, no tempo, nothing caught up after a
host pause, and the output does not depend on the block partition. They advance while the field is frozen,
stopped or faulted (the readout motion still acts on the standing field). Whenever the field is initialized
(prepare, reset, state load, a Seed change) they restart at `φ_j(0) = unit(splitmix64(seed XOR MOTION, j))`:
the same seed and the same notes still give the same performance, and different seeds move differently.
The ratios `ρ_j` are fixed and pairwise incommensurate, so the combination does not repeat:

| j | Destination | ρ_j | Law (value used on the tick) |
|---|---|---|---|
| 0 | Feed | 1 | `clamp(F + 0.012·Feed Drift·sin φ, 0.01, 0.08)` |
| 1 | Kill | 0.6180339887498949 | `clamp(k + 0.005·Kill Drift·sin φ, 0.045, 0.075)` |
| 2 | Diffusion U | 0.3819660112501051 | `clamp(Du + 0.08·Diffusion Drift·sin φ, 0.08, 0.24)` (Dv follows through V:U) |
| 3, 4 | Path centre x, y | 0.7548776662466927, 0.5698402909980532 | `x + 0.25·Path Orbit·sin φ₃`, `y + 0.25·Path Orbit·sin φ₄` (the torus wraps) |
| 5 | Path radius | 0.4301597090019468 | `clamp(r·(1 + 0.5·Path Breathe·sin φ), 0.04, 0.45)` |
| 6 | Path shape | 0.2360679774997897 | `m = Path Morph·(½ − ½cos φ)`: the path is `(1 − m)·P + m·P′`, `P′` the next of Circle → Figure Eight → Trefoil → Circle |
| 7 | Path angle | ½ | advances by `Path Spin·Motion Rate·ρ/60` per tick; the Figure Eight and the Trefoil are rotated about the centre by it. A circle is unchanged by turning and is not rotated (rotating it would only shift the phase of the waveform, i.e. detune the note) |
| 8 | Spectral angle | 1.324717957244746 | advances by `Spectral Spin·Motion Rate·ρ/60` per tick, added to Spectral Angle |
| 9, 10 | Second probe centre | 0.8774388331233464, 0.6823278038280193 | `x + ½ + 0.25·Path Orbit·sin φ₉`, `y + ½ + 0.25·Path Orbit·sin φ₁₀` |

Modulated chemistry stays inside the parameter ranges, which is the domain the solver was verified on (ADR
0003): no new fault path. A drift that crosses into an extinction region kills the pattern; that is the
chemistry and stays a supported outcome. Factory presets must not do it (the acceptance test below).

### Disturbances during sustained notes

Each voice whose key or pedal is down adds `Disturbance Rate/60` to its own counter on every field tick; when
the counter reaches 1 it is reduced by 1 and the note injects again, by the existing law (pending fraction, one
mass-conserving transfer on the next tick), with the note's velocity and the Injection and Radius of that
moment. The j-th pulse of a note (j = 1, 2, …, restarting after 256) lands at the key's place displaced by
`3·√j` cells in the direction `j·0.3819660112501051` turns: a deterministic spiral that visits fresh places
around the key. Pulses obey what note-ons obey: nothing while frozen or faulted, discarded by a Seed change or
a load. At most eight pulses per tick. A released note stops disturbing; what it injected stays.

### Directional spectrum

`Spectral Focus f` blends the radial average with a directional reading along `Spectral Angle α` (0…180°):
the power of bin `k` is weighted by `(1 − f)·w_W(k) + f·K·cos⁶⁴(ψ_k − α_c)`, `w_W` the existing Width
weight, `ψ_k` the bin's direction, `α_L = α − 45°·W`, `α_R = α + 45°·W`. `K = 2⁶⁴/C(64, 32) ≈ 10.066 =
1/mean(cos⁶⁴)`: an isotropic
field has the same shell powers at every focus and angle; an anisotropic one (stripes, a lattice) changes with
the angle, and `Spectral Spin` turns the angle on the motion clock. The lobe is about 17° wide at half power.
A first version with `cos⁸` (46°) was measured and rejected: on a labyrinth it averaged the anisotropy away
(two-second flux 0.06 against 0.05 without focus; with `cos⁶⁴` 0.13 at the same settings, and 0°, 45° and 90°
read 0.26…0.36 apart from the radial spectrum of the same field). The 1/max(1, ΣA) scale is unchanged, so
nothing is boosted beyond the existing bound.

### Two probes

With `Probe Cross c > 0` Scan reads a second path of the same shape, radius and angle, centred half the field
away (and moving on its own two phases). Its centred samples `b_m` (not normalized) displace where the first
probe reads along its own path: sample `m` is taken at path parameter `m/256 + 0.25·c·b_m`. The result is still
one 256-point cycle from the field and goes through the existing analysis, the 64-harmonic limit and the
`1/max(1, 2Σ|C|)` scale: the pitch is untouched and nothing new can alias in the oscillator. Scan only;
Spectrum and Colony have no second probe (accepted limitation).

## Parameters (appended; IDs and keys are stable from the first release)

| ID | Key | Name | Range | Default |
|---|---|---|---|---|
| 127 | `motion_rate` | Motion Rate | 0.005 … 2 Hz (logarithmic) | 0.05 |
| 128 | `drift_feed` | Feed Drift | 0 … 1 | 0 |
| 129 | `drift_kill` | Kill Drift | 0 … 1 | 0 |
| 130 | `drift_diffusion` | Diffusion Drift | 0 … 1 | 0 |
| 131 | `scan_orbit` | Path Orbit | 0 … 1 | 0 |
| 132 | `scan_spin` | Path Spin | −1 … 1 | 0 |
| 133 | `scan_breathe` | Path Breathe | 0 … 1 | 0 |
| 134 | `scan_morph` | Path Morph | 0 … 1 | 0 |
| 135 | `probe_cross` | Probe Cross | 0 … 1 | 0 |
| 136 | `spectrum_focus` | Spectral Focus | 0 … 1 | 0 |
| 137 | `spectrum_angle` | Spectral Angle | 0 … 180° | 0 |
| 138 | `spectrum_spin` | Spectral Spin | −1 … 1 | 0 |
| 139 | `disturb_rate` | Disturbance Rate | 0 … 8 per second | 0 |

State and preset documents become **version 2** (the 40 keys). Version 1 documents (the 27 keys, exactly) are
still read, with the thirteen new parameters at their defaults, which is exactly what they sounded like.
Nothing was released with version 1; the reader exists so that what the owner saved while listening still loads.

## Invariants

1. Defaults are the old instrument, bit for bit.
2. Everything is a function of the seed, the parameters and the processed-sample count: partition-invariant,
   reproducible, no latency (`mor13_motion`, and the existing `mor05_timeline` with motion on).
3. No allocation, lock or unbounded work on the audio thread; the tick stays bounded (one more path read, one
   weighted pass over the 4096 bins, at most eight pulses).
4. The solver is untouched: the split substep, the envelope check, the fault latch.
5. No normalization and no fallback: a flat field is still exactly silent with every motion control up.
6. Pitch: the oscillator still reads one cycle of the table per period of the key, so the sound is a harmonic
   series on the key's frequency at every instant. **A waveform that changes moves the phases of its partials,
   and a partial whose phase moves is momentarily sharp or flat** by the speed of that movement: this is what
   any morphing waveform does, and it grows with the Motion Rate and the depths. Measured on A3
   (`mor13_motion`): the strongest low partial stays within 0.05…0.18 Hz of its place in five of the six Scan
   presets and wanders up to 8 Hz in Rupture, which is meant to be unstable; with every Scan control deep it is
   up to 1.2 Hz at Motion Rate 0.06 Hz and up to 10 Hz at 0.5 Hz. Spectrum's phases are fixed by the seed and
   only its amplitudes change: its partials do not move at all (0.0000 Hz). A circle is never rotated, because
   that would be a steady detune of every partial.
7. The state stays a recipe: no phase, counter or field cell is saved.

## Failure model

A non-finite readout is refused by the existing path (last good bank kept, fault counted). A drifted chemistry
that the envelope check refuses latches the existing fault. Out-of-range or non-finite parameter events are
refused at admission as before.

## Accepted limitations

- Motion is a sum of fixed sines: quasi-periodic and deterministic, not random and not synchronised to anything.
- The readouts change on the 60 Hz tick and are ramped; a fast, deep motion is heard as a 60 Hz staircase
  smoothed by the ramp, measured in `mor13_motion`.
- Colony gains nothing of its own here. It profits from drift and disturbances as far as its
  re-excitation law lets it; that law was amended afterwards (ADR 0004, amendment 1, applied 2026-12-30), and
  since then drift and disturbances are what keeps a held Colony note sounding on a field that would settle.
- The directional reading has the angular resolution of a 64×64 transform: about 14° at shell 4.

## Verification

`crates/core/tests/mor13_motion.rs` against the independent reference (brute-force path points, a direct
weighted 2-D DFT, the spiral and the phases recomputed from the constants), mutations for each law in
`scripts/mutation_check.py`, and the acceptance test the owner asked for in `mor11_factory`: every factory
preset, one note held 60 s, must change its harmonic distribution, its spectral centroid and show spectral flux
above measured floors, must not go silent, and no two presets may be near-duplicates after loudness matching.
The floors and the measured values are in `docs/verification/listening-manifest.md`. Measurements are not
listening: MOR-15 stays the owner's.

## Measured (commit after `01c33e4`; one key, A2, held 60 s on a field one second old)

`mor_core::analysis::evolution`: every shape is scaled to unit energy first (loudness-matched); a distance is
0 for the same shape and 1.41 for nothing in common. *Flux 2 s*: band shapes two seconds apart. *Harmonics*:
the distribution over harmonics 1…64 two seconds apart. *Range*: 5th to 95th percentile of the centroid.

| Preset | Flux 2 s before → after | Harmonics before → after | Centroid range before → after (semitones) |
|---|---|---|---|
| Bioluminescence | 0.086 → 0.516 | 0.092 → 0.540 | 7.2 → 8.5 |
| Living Reed | 0.064 → 0.430 | 0.070 → 0.499 | 5.6 → 8.4 |
| Labyrinth Choir | 0.112 → 0.341 | 0.177 → 0.531 | 4.9 → 10.1 |
| Blooming Glass | 0.009 → 0.352 | 0.014 → 0.497 | 0.4 → 6.3 |
| Pulsing Coral | 0.434 → 0.515 | 0.435 → 0.517 | 12.2 → 19.0 |
| Rupture | 0.409 → 0.227 | 0.667 → 0.316 | 4.6 → 9.1 |
| Harmonic Garden | 0.065 → 0.197 | 0.066 → 0.202 | 6.1 → 6.3 |
| Ionic Cathedral | 0.001 → 0.196 | 0.001 → 0.229 | 0.0 → 2.5 |
| Cellular Mist | 0.000 → 0.147 | 0.000 → 0.150 | 0.0 → 4.6 |
| Prismatic Colony | 0.201 → 0.258 | 0.206 → 0.266 | 1.8 → 2.5 |
| Chemical Organ | 0.023 → 0.127 | 0.024 → 0.132 | 2.5 → 5.5 |
| Crystal Lattice | 0.042 → 0.211 | 0.047 → 0.230 | 1.5 → 5.4 |

Rupture's number fell because its second probe at full depth spreads the energy over more bands, which change
less in proportion; its centroid range doubled. The acceptance floors (`mor11_factory`): flux 2 s above 0.10,
flux 8 s above 0.20, harmonics above 0.10, centroid range above 2 semitones, no frame more than 12 dB under
the average. Eight of the twelve were below the first floor before.

**What did not improve.** (1) Colony: disturbances and drift move its tone (flux 2 s 0.37…1.09 for the
field-only presets) but its field part stays at −67…−85 dB(A) on a held note; the three presets with a pitch
anchor are the anchor's sine. This was ADR 0004's amendment 1; the owner approved it after hearing those
presets, and the six were rebuilt (the numbers are in that ADR). (2) The *average*
tone of two presets is about as close as before: nearest-neighbour distances 0.22…0.46 (were 0.21…0.47).
What separates the presets now is how they move, not their time-averaged spectrum; the Spectrum presets still
sit between harmonics 3 and 7 of the note because a pattern has one wavelength. (3) A new instance still
plays the default patch, in which every motion control is off.

These are measurements. Nobody has heard the new set.

## Status of the slices

| Slice | State |
|---|---|
| Motion clock, modulated chemistry, moving scan path | done (`mor13_motion`, 12 tests; mutations in `scripts/mutation_check.py`) |
| Disturbances | done |
| Directional spectrum | done |
| Two probes | done (Scan only) |
| Editor, adapters, state version 2 | done: the 13 controls, the overlay of the moved path and of the second probe from the published frame; both adapters are generic over the schema |
| 60-second acceptance test, retuned presets | done (`mor11_factory`); since ADR 0004's amendment 1 all eighteen presets pass the same floors |
| FitzHugh–Nagumo and Brusselator investigation (ADR 0007) | done: `cargo xtask models`, `docs/verification/models.md`; nothing adopted |
