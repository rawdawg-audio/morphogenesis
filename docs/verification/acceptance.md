# Acceptance evidence, gate by gate (MOR-01 … MOR-12)

What each automated gate measures, the numbers it printed on the development machine, and what it does not show.
The status of every gate is in [README.md](README.md); builds, packages, validators and hosts are in
[hosts-and-validators.md](hosts-and-validators.md); the benchmark in [bench.md](bench.md); mutation results in
[mutation.md](mutation.md); the listening set in [listening-manifest.md](listening-manifest.md).

Machine: 12th Gen Intel Core i7-12650H, WSL2 (Linux 5.15.167.4-microsoft-standard-WSL2) on Windows 11, Rust 1.99.0,
target `x86_64-unknown-linux-gnu`, test profile (`opt-level = 2`). Numbers were read from
`cargo test -p morphogenesis-core --test <target> -- --nocapture` on 2026-12-30. They are measurements of this build
on this machine, not guarantees for other platforms. The thresholds of the TDD are prototype targets; where a test
asserts a number that the TDD does not give, it is the measured value with a margin and is named as such here.

The **oracle** in `crates/core/tests/common/mod.rs` is an independent model written from the TDD's equations: a
staged split step on a grid of any size with modulo indices and library `exp`; the unsplit semi-discrete system
integrated by classical RK4; SplitMix64 as a sequential generator and the initial field by brute force over every
cell and patch; the injection kernel by brute force; bilinear sampling with explicit floors; the three paths from
library `sin`/`cos`; direct 1-D and 2-D DFTs; direct additive synthesis; Bessel functions by quadrature. It calls
nothing in the engine's `field`, `readout` or `trig` modules.

## MOR-01 Field — `mor01_field` (15 tests)

| What | Result |
|---|---|
| Diffusion by hand: a unit hole in `u` and a unit spike in `v` on a 4×4 torus | centre and four neighbours equal to `1 − 4α` / `α` within 1e-15, with `αu = 0.08`, `αv = 0.04` |
| Reaction by hand: six `(U, V)` pairs; worked case `U = 1, V = ½` | `d = U·q/(1 + q)` within 1e-15; `u = 8/9`, `v = ½ + 1/9`; `u + v` conserved; `0 ≤ d ≤ U` |
| Feed and removal by hand, including a pair that would show reversed F and k | `1 − a·(1 − u)`, `b·v` within 1e-15 |
| Wrap and orientation: a hole at the interior, the four corners and two edges of the 64×64 grid | exactly the five expected cells change, x as the column, y as the row |
| Translation by five wrapped offsets | commutes with the full step **bit for bit** |
| Constant equilibria | `u = 1, v = 0` is an exact fixed point over 200 steps; a uniform reacting state stays uniform to 1e-14 and follows the one-cell recursion to 1e-12 over 400 steps |
| Production step against the independent staged step, 40 steps, four regimes, actual grid | largest difference below 1e-13 |
| Mass per stage | diffusion conserves `Σu` and `Σv` to 1e-9; the transfer conserves `u + v` per cell to 1e-15; `S' ≤ N²(1 − a) + a·S` holds for 500 steps |
| The admitted domain: 3 × 3 × 2 × 2 values of (F, k, Du, R) × 3 seeds, 1500 steps each | **108 cases, no fault**, every value inside the envelope, mass never above `N²`; both living (std v > 0.05) and dead (std v < 1e-6) outcomes occur |
| Step halving against unsplit RK4 at dt = 1/32, T = 5, eight parameter sets | table in ADR 0003: joint error 0.014–0.022 (target ≤ 0.10), V error 0.088–0.125 (target ≤ 0.20) at dt = ½; ratios between successive halvings 1.6–2.4 (first order) |
| Seed hash | indexed SplitMix64 equals the sequential generator for 40 outputs; the first outputs equal the published sequence (unit test) |
| Initial field, six seeds | equal to the brute-force reference within 1e-14; total mass `N²` within 1e-9; std v > 0.05; six patches present; smooth; the same bits every time; another seed differs by more than 0.1 somewhere; reseeding an evolved field gives exactly the fresh field |
| The four regimes of TDD §15, three seeds | evolving (std v 0.07–0.13, still changing between t = 900 and 1800), contrasty, settled (change below 1e-4), **extinct** (std v < 1e-12 by t = 900, `u` back to 1, no fault) |
| Extinction for 30 000 steps | no subnormal value at any step; `v` reaches exact zero; nothing positive below 1e-30 was ever kept |
| Envelope check | each violation named for a bad value at six positions; rounding room above 1 accepted; `v > 1` accepted; thin excess mass refused |
| Fault injection | the committed field is unchanged **bit for bit**; latched; counted once; pending injection dropped; a paused field takes no injection; reseed clears the latch, reset the count |

Not shown: long-horizon agreement with any reference (not expected); regimes at every seed (not claimed).

## MOR-02 Interaction — `mor02_interaction` (16 tests)

| What | Result |
|---|---|
| Key places, all 128 keys | equal to the reference within 1e-12; pitch class along x, octave along y |
| Kernel: 9 keys (corners and edges included) × 5 radii × 3 dose pairs | equal to the brute-force kernel within 1e-14; at most 225 cells; key 0 at radius 6 crosses both seams; radius clamped to 2…6 |
| The transfer | `u + v` of every cell unchanged to 1e-15; `d = p·u`; total mass still `N²` to 1e-9; applied once |
| Composition: five notes in four orders; closed form `1 − Π(1 − α)`; a thousand notes on one key | orders agree to 1e-15; closed form to 1e-14; the fraction approaches and never passes 1 |
| Zero doses, discard, reset | no pending transfer and no mark from velocity 0, Injection 0 or NaN |
| A note-on at sample 100 at 48 kHz | the committed field is untouched through sample 798; the tick on sample 799 applies the transfer and six substeps; the field equals the independent reference (seed field → transfer → six staged steps) within 1e-12 |
| Velocity, Injection, Radius | read at the note-on (later changes do not matter); two notes at one sample combine; Injection 0 plays without changing the field |
| Freeze | twelve ticks frozen with notes: field bit-identical to the seed field; no catch-up after release; note → Freeze → release before the tick: no injection; a note after the release injects |
| Rate 0 | no substeps; the injection is applied |
| Seed and notes in five orders (including one sample offset) | the field after the tick is the reseeded field with exactly the notes that came after the last Seed change; the same seed again is not a reseed |
| State load | reseeds with an unchanged seed; forgets the earlier pending note; the later note injects; held notes survive |
| Reset | the seed field at once; ticks, samples, steps, marks, clock and credit at zero |
| What must not inject: 12 kinds of event; a choked note; a refused call | field equal to the untouched reference; a choked note's injection stays; a refused call drops what was pending and its frames still count on the clock |
| **Field memory**: three strikes of A4 then a probe A4, against the same performance with Injection 0 (Scan, Anchor 0) | the probe note differs by **103 % rms** of the unperturbed note; the field differs near the key by more than four times what it differs elsewhere; the performance repeats bit for bit; before the first tick the two renders are identical |
| Different keys | the largest change of the field is within 4 cells of each key's place (keys 36, 57, 69, 84, 100) |
| Wall clock | stalling 15 ms between blocks changes nothing; 40 blocks of 480 frames at rate 480 are 24 ticks and 384 substeps |

## MOR-03 Sonification — `mor03_sonification` (22 tests)

| What | Result |
|---|---|
| `q` | equal to the reference within 1e-15 on 2000 random triples and on an evolved field at three blends; bounded in [−1, 1]; the field is untouched by any number of readouts |
| Bilinear sampling, 5000 random points over −0.6 … 1.6 | equal to the reference within 1e-13; exact at cell centres; 0 and 1 are the same place; midway across each seam is the mean of the two cells |
| Paths | equal to the formulas within 1e-14; closed; the end point is not repeated |
| Scan samples, 3 paths × 3 geometries × 2 channels | equal to the centred reference readings within 1e-12; Width 0 gives one table bit for bit; Width moves the paths apart |
| A known field (one cosine across x) on a circle, three radii | harmonics equal to `A·|J_n(2πr)|` (Jacobi–Anger; even harmonics only) within 2.5e-3 (bilinear interpolation of a 64-cell cosine); waveform within 4e-3 |
| No boost | a field a thousand times fainter gives a table a thousand times fainter (scale exactly 1); an offset changes nothing; a ±1 random field is scaled to exactly `2·Σ|C_n| = 1`; harmonics above 64 absent |
| Tables | a unit sine within 1e-15 in all seven; table `m` holds exactly harmonics `1 … cutoff` (1e-14) and equals the direct sum (1e-13); analysis is `DFT/256` |
| Blend law | the table pair and weight at seven values of `s`; continuity over a sweep of `s` from 0.8 to 400; no harmonic `n` ever plays with `n > s`; each is fully present from twice its table's cutoff |
| 2-D transform | all 4096 coefficients equal to the direct double sum within 1e-13; shell of every bin; **Parseval** (`ΣP_n` = mean square of the centred field within 1e-13); mean and translation do not move power between shells |
| Plane waves, eight wave vectors and the Nyquist corner | all the power in shell `round(|k|)`, `A²/2` (`A²` at the corner), split `kx² : ky²` |
| Spectrum amplitudes | `√P_n`; tilt `n^(−tilt)`; Width 1 left = x only, right = y only; Width ½ as the formula; a quarter turn swaps the channels; the table is `Σ A_n·cos(2π(nφ + θ_n))` with the seed's phases (1e-12); another seed changes phases only; a dense spectrum is scaled to `ΣA_n = 1` |
| Tiles | equal to brute force within 1e-14; Field Blend does not affect them; one hot cell lights exactly its tile |
| Ratios | the formula for three Inharmonicity values; harmonic at 0; `16·√2·1.2` at most |
| Free resonator | after one decay time the modulus is `1/e` within 1e-9; phase equals `n` steps of `2π·x·ratio` within 1e-8 |
| Excitation | the total pull over the 2 ms equals `clamp(4·excite·d, 0, 0.2)` within 1e-12; exactly 0 for no change; 96 / 89 / 384 samples at 48 / 44.1 / 192 kHz |
| Unit disc | 12 trials of random fields, notes, decays and excitations: modulus and output never above 1 (worst above 0.5) |
| Colony output | pans and the `/8`; one tile heard on its column's side; Width 0 identical channels; a mode at 0.6·f_s adds exactly nothing and stays bounded; an empty tile never sounds |
| Ramp | previous bank is the old target; ramp `j/L`; excitation only for the first 2 ms and only if a tile moved; an unchanged field excites nothing |
| Readout fault | the last good tables are kept and the fault is counted |
| Uniform field, Anchor 0 | **every output sample exactly 0** for Scan and Spectrum on three uniform fields, and for Colony on the empty field |
| Colony on a steady field | one strike; level falls by `1/e` per decay time (within 3 %); still on the same exponential 4.5 decay times later |
| Anchor 1 | the output is `¼·sin(2π·440·n/f_s)` within 2e-6 in all three engines |

## MOR-04 Musical / audio — `mor04_audio` (13 tests)

The table is in ADR 0004 ("Measured"). In addition: exact dual mono in every engine with bend, path change, reseed
and geometry automation running; Width 1 differs by more than 5 % of the level; eight full-scale voices at +6 dB
peak between 0.95 and 0.99 with the protection counted, while the default four-note chord never touches it; exact
zeros before the first note, after the release and for the two seconds in which only the field evolves (180 ticks,
2880 substeps); a note-on at sample `n` is exactly 0 at `n` and non-zero at `n + 1`; the default patch is at −34.5
dBFS (−38.2 dB A-weighted) in its first 200 ms; Colony's sixteen partials on a real frozen field are within 0.001
cent of `f·ratio_i` and its level falls by `e^(−¼)` per second at a decay of 4 s (within 5 %).

**What these do not show:** that the result is musically good. That is MOR-15.

## MOR-11 Factory — `mor11_factory` (7 tests)

Eighteen presets, six per engine, fourteen with Anchor ≤ 0.1; at least two sound-shaping parameters differ between
any two; 12 or more distinct Feed/Kill pairs. Every preset on A2 and A4, three strikes over 11 s: finite, single-note
peak below 0.85, no protection, no fault of any kind. Scan and Spectrum presets are above −45 dB(A) on the first and
on the third note. Every field-led preset peaks above 0.02 from the field alone at the third note. The two most
alike presets (Bioluminescence and Chemical Organ) are at spectral distance 0.186 of 1.414.

Measured levels (A-weighted, single note at velocity 0.8; first note on the new field → third note at 8 s):

| Preset | A2 | A4 | field alone on A3: peak on the new field → at the third note |
|---|---|---|---|
| Bioluminescence | −35.6 → −34.5 | −27.1 → −28.3 | 0.132 → 0.171 |
| Living Reed | −35.8 → −32.4 | −30.8 → −28.9 | |
| Labyrinth Choir | −27.7 → −26.9 | −26.6 → −25.8 | 0.095 → 0.112 |
| Blooming Glass | −33.7 → −32.5 | −30.9 → −29.2 | 0.144 → 0.192 |
| Pulsing Coral | −36.4 → −37.7 | −26.9 → −27.4 | |
| Rupture | −30.3 → −28.9 | −29.5 → −29.6 | 0.158 → 0.124 |
| Harmonic Garden | −37.9 → −36.3 | −30.6 → −30.3 | |
| Ionic Cathedral | −37.9 → −36.3 | −31.6 → −33.0 | 0.126 → 0.103 |
| Cellular Mist | −41.1 → −39.1 | −34.4 → −32.4 | 0.051 → 0.071 |
| Prismatic Colony | −34.3 → −35.3 | −28.5 → −29.9 | 0.133 → 0.103 |
| Chemical Organ | −37.3 → −36.6 | −29.7 → −28.7 | |
| Crystal Lattice | −33.0 → −31.1 | −28.4 → −28.5 | 0.118 → 0.113 |
| Spore Bells | −53.5 → −34.0 | −40.6 → −32.3 | 0.010 → 0.127 |
| Metallic Habitat | −61.5 → −40.8 | −60.2 → −40.1 | 0.010 → 0.087 |
| Insectoid Cavern | −63.4 → −44.0 | −63.4 → −43.3 | 0.011 → 0.081 |
| Glass Germination | −47.7 → −33.2 | −34.6 → −29.5 | 0.011 → 0.132 |
| Crumbling Shell | −68.9 → −45.3 | −67.6 → −44.5 | 0.008 → 0.090 |
| Symbiotic Pulse | −48.8 → −44.7 | −35.2 → −32.9 | 0.003 → 0.032 |

(Figures from the first full run of the suite, 16 s renders; the committed suite renders 11 s. Colony averages
include the decay of a struck sound, so its peaks are the better guide.)

**The Colony rows are the measured form of ADR 0004's first proposed amendment:** the field-only strike on a freshly
seeded field is 18 to 23 dB below the same strike eight seconds later
(`colony_presets_are_faint_on_a_new_field_and_this_is_measured`). Blooming Glass remembers: after four strikes on
keys of its scan circle, a later note differs by 72 % rms from the same note without injection, and the injected
product is still in the field eight seconds on. The extinction diagnostic fades to exact zeros with the note held,
without a fault, and is flagged low contrast.

The remaining gates (MOR-05, 06, 07, 08, 09, 10, 12) are recorded below as their suites are run.
