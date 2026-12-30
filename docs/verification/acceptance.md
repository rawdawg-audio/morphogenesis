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
| Excitation | the total pull over the 2 ms equals `clamp(4·excite·d, 0, 0.2)` within 1e-12; exactly 0 for no change; 96 / 89 / 384 samples at 48 / 44.1 / 192 kHz (the direction of the pull was amended later: last section) |
| Unit disc | 12 trials of random fields, notes, decays and excitations: modulus and output never above 1 (worst above 0.5) (superseded: last section) |
| Colony output | pans and the `/8` (now `/2`: last section); one tile heard on its column's side; Width 0 identical channels; a mode at 0.6·f_s adds exactly nothing and stays bounded; an empty tile never sounds |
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

**The Colony rows are the measured form of ADR 0004's first proposed amendment** (since approved and applied; the
six Colony presets were rebuilt and these rows are history: last section)**:** the field-only strike on a freshly
seeded field is 18 to 23 dB below the same strike eight seconds later
(`colony_presets_are_faint_on_a_new_field_and_this_is_measured`). Blooming Glass remembers: after four strikes on
keys of its scan circle, a later note differs by 72 % rms from the same note without injection, and the injected
product is still in the field eight seconds on. The extinction diagnostic fades to exact zeros with the note held,
without a fault, and is flagged low contrast.

## MOR-03 and MOR-04 additions after the first mutation run

Six mutants survived the first run of `scripts/mutation_check.py` (see [mutation.md](mutation.md)); each was a test
gap and is now pinned: the fundamental's taper level for the anchor and for field audio (key 127 bent up at 32 kHz
is 0.44·f_s: the anchor measures 0.125 = ¼·½ within 5e-4, the field its single-harmonic table amplitude times ⅛
within 0.5 %); the spectral phases against the sequential reference generator and three values from the Python
reference; the scope equal to the first output frames; a field with contrast 1e-11 gives exactly silent tables and
one with 1e-7 does not (and is not boosted); a Colony voice is struck on the latest readout's tiles. `mor03` is now 25
tests and `mor04` 15. All eight affected mutants are killed (re-run 2026-12-30).

## MOR-05 Timeline and voices — `mor05_timeline` (15 tests), `mor05_voices` (20 tests)

| What | Result |
|---|---|
| Tick schedule at 32, 44.1, 48, 88.2, 96, 176.4 and 192 kHz | ticks fall on exactly the samples the integer clock names; the first on `⌈f_s/60⌉ − 1` |
| Offsets | a note-on at offset `k` starts on sample `k` with the closed-form sine; events take effect on their own sample, not at the block boundary; with the field frozen a shifted timeline is a pure delay in every engine |
| **Partition invariance** | audio **and the final field** are bit-identical for block sizes 1, 7, 64, 127, 256, 511, 1024, a random and a mixed partition, at all seven rates, for a timeline with all three engines, bend, pedal, injection, a Seed change, Freeze on and off, a state load, parameter ramps and steals (0.75 s per rate) |
| Same-sample order | buffer order decides; Seed-then-note keeps the injection, note-then-Seed drops it; Freeze discards pending and ignores notes whatever the order on a frame |
| Zero-frame flush | parameters applied, notes ignored and counted, `samples()` unchanged |
| Offset equal to the block length | identical to offset 0 of the next call |
| Reseed and Freeze on block boundaries and on tick samples | as mid-block |
| Malformed single events | dropped and counted, the call is not rejected |
| **Rejected call** (overflow, decreasing offsets, offset beyond the block) | output exactly zero, voices, ledger, pedals, bends cleared, pending injection dropped, **the field equal to an engine that processed the same frames without events**, counted, the next call plays; a rejected zero-frame call passes no time |
| A call far longer than the prepared block | an ordinary call |
| Polyphony, steals | eight voices; the ninth steals the quietest releasing voice (lowest slot on ties), else the oldest; a 32-sample linear residual with its own identity and note end; a burst evicts the oldest residual and still ends every note once |
| Ownership | FIFO repeats; a late off never releases a newer note; velocity 0 per dialect; a key-up only ends a note of its own dialect; native note IDs, wildcards and chokes; sustain per channel; CC120/121/123; bend per channel |
| Choke | cuts the voice and its residual; the field is identical to a run without the choke |
| Reset | nothing left behind; the engine then renders bit-identically to a new one |
| Full ledger (4096) | fails closed, drops the pending injection, keeps the committed field |
| Note ends | every note that starts ends exactly once; a refusing sink loses nothing and nothing is reported twice |
| Latching | the engine of a note at its start; envelope stage lengths at stage entry; exact silence within the declared tail |

## MOR-06 Real time — `mor06_realtime` (8 tests), the ABI tests, [bench.md](bench.md)

Under the counting allocator (`test-support/alloc_guard.rs`, which is itself checked to count): **zero allocations
and zero frees** in `Engine::process` with ticks at 16 substeps, eight voices on all three engines, note storms with
steals, automation, flushes, resets, restores, rejected calls, ledger overflow, reseeds, and the solver, readout and
voice fault paths; in the audio side of the transport (edit queue, mailbox, meter, telemetry with a full ring,
`write_frame`). A tick never runs more than 16 substeps whatever is asked. An extinct field and decayed resonators
never hold a subnormal number, and the extinct field's blocks stay within a factor of four of the usual time. A
source scan finds no lock, I/O, formatting, thread or panic call in the audio-path files. The same guard runs on
the real CLAP and VST3 process callbacks (MOR-09, MOR-10).

Timing (`cargo xtask bench --seconds 10 --target-minutes 10 --package …`, 2026-12-30, load average 5 falling to 2,
shared WSL2 machine): the TDD §14 case over 10 minutes of audio, 112 500 blocks each:

| Instrument | p99 | p99.9 | max | blocks over 5.333 ms |
|---|---|---|---|---|
| core (telemetry on) | 0.435 ms | 0.597 ms | 1.454 ms | 0 |
| CLAP (packaged) | 0.432 ms | 0.617 ms | 1.714 ms | 0 |
| VST3 (packaged) | 0.481 ms | 0.748 ms | 1.474 ms | 0 |

Target: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms, no miss. **Met in this run; the TDD asks for a dedicated machine, which this
is not**, so the gate stays PARTIAL. An earlier run of the same tool while six build jobs loaded the machine (load
average 11) showed p99.9 of 3.4–3.9 ms and two missed blocks for the packaged adapters: the measurement is of the
machine as much as of the plugin. Blocks of 16 frames and of 1 frame miss their deadline on tick blocks by design
(the tick costs about 0.3 ms whatever the block size), as TDD §14 expects.

## MOR-07 State — `mor07_state` (15 tests)

The default document is pinned byte for byte (27 keys in schema order, integers for the five discrete
parameters); every parameter round-trips bit-exactly at extreme and awkward values; wrong kind or version
(including `1.0`), malformed, truncated, duplicate keys at every level, trailing content, missing and unknown keys,
out-of-range and fractional discrete values, and documents over 64 KiB are rejected without changing the patch;
presets carry a name and an optional description and are not states. A state holds nothing of the transient world
(the document is the same after the field has evolved and while notes are held). A load rebuilds the seed field on
the next tick even with an unchanged seed; from then on the field is bit-identical to a freshly prepared engine at
the same clock phase from the first tick, and the audio from the second (one tick of crossfade); sounding notes
keep engine, phase, envelope and resonators; injections before the load are dropped and those after it kept. The
mailbox delivers whole patches, the latest first, and settles one that was not taken; a load supersedes older edits
and later edits win; instances share nothing.

Accepted as is: a discrete value written as `2026.0` is accepted (it is whole), while `"version": 1.0` is not.

## MOR-08 Editor — `mor08_editor` (31 tests), 16 unit tests, the embedding tests

Real pointer, wheel, keyboard and text input through `egui_kittest` against the real `EditorUi`, fed by a real
`Engine` through `Telemetry::publish`: every one of the 24 sliders by drag, wheel, arrow keys, typed text and
double-click reset, each exactly one begin/set/end; the three switches; Reseed as one `Seed + 1` gesture wrapping at
65535; the next-note label and the engine's own voice counts; preset load in one frame through the host path, the
diagnostics absent from the menu; host automation and restores shown without an echoed edit. **The frame on screen
equals `Engine::capture_frame` word for word**, the picture matches cell for cell, it is rebuilt once per new frame
and does not change over 105 editor frames without new audio. Injection marks against the keys' places, the seed
places, the three scan paths point by point; frozen, stopped, fault, low contrast, preview and after-gap labels
exactly when the flags say so; the gap counter. **Audio is bit-identical** with no telemetry, an open draining
editor, a starved one, and one that opens and closes mid-performance. The scope equals the output. Three fixes
ported from Attractor are pinned (preset recognised after the normalized round trip; the Overwrite question
withdrawn; arrows step to the neighbour and a moving or long press still acts).

Screenshots (real captures of the production window on WSLg with software OpenGL, a real engine thread playing):
`screenshots/editor-1100x840-{scan,spectrum,colony,preview-before-audio,at-150-percent}.png`,
`editor-780x520-{scan,at-200-percent}.png`. Inspected: no clipping, overlap or unreadable text; at the minimum size
the field and the shared controls are above the fold and the rest scrolls. Not captured: the U and Blend layers
(covered by tests), 200 % at the default size (does not fit the 1920×1080 screen).

## MOR-09 CLAP — `mor09_clap_abi` (22), `mor09_clap_editor_path` (18), `mor09_clap_gui` (1)

Through the real exported `clap_entry` of the built library: descriptor and features, ports, all 27 parameters
(info, value, text round trip, flags), CLAP notes with IDs and wildcards, MIDI, sustain, bend, CC120/121/123,
`NOTE_END` (ADR 0005), sample-accurate offsets, **bit-exact parity with the engine** for all three engines, a Seed
change, Freeze and a state load mid-stream, state save/load/flush order, invalid state, latency 0, tail,
`CONTINUE` with exactly zero output while the field evolves and `SLEEP` only when it is at rest, reset, two
instances, unsupported rates refused. Counting allocator on the real callbacks: 96 rounds at Evolution 480, at
least 20 ticks of 16 substeps, eight voices over three engines, storms, rejections, loads, flushes, a reset,
telemetry drained and stalled: zero allocations, zero frees. The editor path under real threads; field frames word
for word; audio identical with the editor closed, open or stalled. The embedding test opens the real editor in a
real X11 child window (clipped stage, bounded pump, watchdog), drags Scan Center X with real pointer input, and
closes mid-drag: one whole gesture reaches the host on the right thread. Also passes on one core (`taskset -c 0`).

## MOR-10 VST3 — `mor10_vst3_abi` (29), `mor10_vst3_gui` (1), 4 unit tests

Through the real exported `GetPluginFactory`: factory and class info, both byte layouts of the two class IDs and
their difference from the eight sibling IDs, buses and arrangements, 64-bit samples refused, 27 parameters and 80
controller parameters with conversions and strings, `IMidiMapping`, note IDs and the legacy key fallback, the tie
order at one offset, an offset equal to the block length, the zero-frame flush, **bit-exact parity with the engine
at 32, 44.1, 48, 88.2, 96 and 192 kHz** over many partitions down to single samples, each engine over 90 ticks, a
Seed change, Freeze, a state load mid-stream, state round trip over the 18 presets, 26 invalid documents on three
entry points, telemetry frames word for word, a rejected call that keeps the field on its timeline, instance
independence, COM reference counts at teardown. Counting allocator on the real `process`: zero allocations and
frees (145 of 153 ticks at 16 substeps, 77 field pictures, 6 reseeds inside guarded calls; a 96-round storm with 8
rejected calls). The embedding test attaches, resizes, clips and closes the real `IPlugView` while a gesture is
held, with a processor of the same module rendering bit-identically before, during and after five openings.

## MOR-12 Resilience — `mor12_resilience` (10 tests), the soak, [mutation.md](mutation.md)

A compressed soak (20 s at 192 kHz, 40 s at 48 kHz) and random patches, events and block sizes at every rate: output
always finite and at most 0.99, exact zeros whenever nothing sounds, no fault of any kind; every corner of the
chemistry at the highest rate stays inside the envelope; legal extremes and full-range sweeps of every control with
eight voices; repeated presses, restores and invalid documents. Injected faults: a solver fault keeps the last good
field bit for bit, pauses, counts once, and a Seed change, a load or a reset each recovers; a readout fault keeps
the last good tables; a voice fault in a chord costs one voice through a residual and nothing else. Instances are
independent on any thread. The 30-minute soak of the core and both packaged adapters and the mutation run are
recorded in [README.md](README.md).


## After the first listening: motion (ADR 0006), measured on 2026-12-30

Everything above this section about the *presets* (levels, the nearest-preset table, how much of each is the
field) was measured on the first preset set, which the owner then heard as static and alike. The solver, the
readouts at their defaults, the timeline, the state reader and the adapters are unchanged by motion (a patch with
the thirteen new parameters at their defaults renders to the same bytes: the recorded Bioluminescence render kept
its checksum `bb65a863…6711a` with the new code and the old preset).

| What | Result |
|---|---|
| `mor13_motion` (12 tests) | each law against formulas written out in the test: 18 moved paths, largest difference from the reference 1.6e-13; the directional lobes against a direct weighted 2-D DFT, largest relative difference 9e-15, and their average over all angles equal to the radial power; the clock from the published SplitMix64; the pulse spiral; mass conserved by the pulses |
| Partition invariance with every motion control on, three engines, a reseed and a freeze | bit-identical for blocks of 1, 7, 64, 511, 1024 and a mixed partition |
| A flat field with every motion control up | exactly silent in all three engines |
| Pitch under motion | Scan, deep motion: 99.72 % of the power within 6 Hz of the harmonics at Motion Rate 0.06 Hz (97.28 % at 0.5 Hz); the strongest low partial up to 1.17 Hz from its place (9.6 Hz at 0.5 Hz). Spectrum: 100.00 % and 0.0000 Hz. Factory Scan presets on A3: 0.05, 0.08, 0.12, 0.11, 0.18 Hz, and 8.1 Hz for Rupture |
| The owner's acceptance measure (`mor11_factory`, one note held 60 s) | the table in ADR 0006: two-second flux 0.13…0.52 for the 12 Scan and Spectrum presets (first set: 0.00…0.43, eight below 0.10) |
| Near-duplicates after loudness matching | closest pair 0.22 of 1.41 (Glass Germination and Symbiotic Pulse, both mostly their anchor's sine); first set 0.21 |
| Colony on a held note | field-only presets −67…−85 dB(A); anchored ones about −45 dB(A), which is the anchor (before ADR 0004's amendment 1: last section) |
| Mutation check of the new laws | 21 mutants (19 of the core, 2 of the editor) and 7 repaired older ones: all killed; one first survived and exposed a gap (a note in its release was not tested for pulses), now closed |
| Cost ([bench.md](bench.md)) | every motion control at full depth: tick p50 0.565 ms against 0.449 ms, p99 0.98 ms, 0 blocks over the deadline |

`cargo run --release -p morphogenesis-core --example motion` prints the acceptance measure for the factory set or
for patches of your own.

## After the second listening: Colony amended (ADR 0004, amendment 1), measured on 2026-12-30

The owner listened to one-minute held notes of the second preset set and reported several inaudible ones: the six
Colony presets (three at −70 to −93 dBFS, three a steady anchor sine). The owner then approved the two changes of
ADR 0004's first amendment: the output scale `1/2` and the re-excitation along each resonator's own phase. Nothing
else of the engine changed; Scan and Spectrum render the same bytes as before.

| What | Result |
|---|---|
| The law (`mor03_sonification`, now 28 tests) | against a reference that keeps a modulus and an angle and never forms the complex number: after the 96 samples of an excitation and 500 free ones, at 27.5, 55, 440 and 3520 Hz and four decays, every resonator within 1e-9; without decay the modulus gains exactly the stated total at 20, 250, 500, 1000, 5000 and 15 000 Hz (1e-12); the phase is the free rotation's; a tile that did not move leaves its resonator bit for bit |
| An empty resonator | from exactly zero and from below `1e-30` it is excited on the real axis; from `1e-29` along its own phase; an empty tile stays exactly empty; no subnormal number |
| Unit disc | three trials with every tile full and every excitation at its cap, nine random ones, 60 ticks each: the modulus checked on every sample, never above 1, reaching more than 0.9; one voice's output never above 4 |
| Colony output | pans and the `/2`: sixteen full resonators in phase give 4 per channel; one tile on its column's side; the mask and the empty tile as before |
| A held note on a changing field (`a_held_colony_note_is_fed_by_a_changing_field`) | default patch, quarter-second ring, keys 33, 57 and 93 held six seconds: the last half second is 9 to 12 % of the first (an unfed strike would be `2e-9` of it), the same for the three keys within 4 % |
| A steady field | unchanged test: one strike, `1/e` per decay time, nothing later |
| The three engines from one field (`mor04`) | Colony −32.4 dBFS, −31.7 dB(A) (was −45.6, −45.0); Scan −19.4, Spectrum −21.1 as before |
| The six Colony presets, one key held 60 s (`mor11_factory`, now 9 tests) | −30.6 to −35.4 dB(A), quietest half second −38.5 to −42.3; flux at two seconds 0.11 to 0.78; the twelve others −29.1 to −38.2. **All eighteen pass one test with the same floors** |
| Near-duplicates after loudness matching | closest pair of the eighteen 0.239 (Bioluminescence and Cellular Mist); closest pair with a Colony preset 0.280 (Spore Bells and Glass Germination) |
| Colony strikes from the field alone | 0.14, 0.14, 0.14, 0.16, 0.07, 0.20 on the new field and 0.05, 0.04, 0.14, 0.06, 0.21, 0.37 three notes later, for Spore Bells, Metallic Habitat, Insectoid Cavern, Glass Germination, Crumbling Shell and Symbiotic Pulse; every Colony preset has Anchor 0 by test |
| Every preset, first and third note, two keys | above −45 dB(A) and peak above 0.02 in all three engines now (the exception for Colony is gone); single-note peak below 0.85, no protection frame, no fault |
| The `chord` and `repeat` fixtures (`cargo xtask render`, 15 s) | Colony presets peak at 0.37 to 0.61 and 0.14 to 0.40; no protection frame, no fault. In the listening set the largest peak of any Colony file is 0.705 (Symbiotic Pulse, repeated strikes), below the ceiling's knee |
| Scan and Spectrum unchanged | the 162 files of the listening set that are not a Colony preset have the same SHA-256 before and after the change; the 76 Colony files all differ |
| Variants that show the design | on a frozen field (`…--sustain-frozen.wav`) every Colony preset is one strike that dies away (held level −49 to −172 dB(A)): nothing changes, so nothing is fed |
| Mutation ([mutation.md](mutation.md)) | all 329 mutants: 328 killed, 1 equivalent. The design's old law (excitation towards the real axis) is killed by the law's unit tests, by the held note on the production engine and by the presets' test; the old scale by the output test and the presets' tests |
| Windows (gnu build) | 359 tests in 21 targets, one run; the Windows package smoke-tested by the Windows build of `xtask` |
| Cost ([bench.md](bench.md)) | eight Colony voices: mean 0.41 ms and p99 0.77 ms of a 5.33 ms block (0.57 and 1.12 ms in the previous report, taken under a load average of 21: no increase is visible, and none can be excluded more finely than that); TDD case p99 0.54 to 0.56 ms, 0 blocks over the deadline in the run of record |
| Soak (30 minutes, core and both packaged plugins) | two core runners 1 808 338 619 frames, CLAP 454 512 237 and VST3 455 009 563 frames **bit-identical to the reference engine**, all three engines with up to 8 voices, 0 faults, 0 rejected calls, exact silence whenever nothing sounded, output never above 0.99 (largest sum before the ceiling 2.85), resident set −1524 KiB after warm-up ([logs/soak.txt](logs/soak.txt)); another job loaded the machine during it (load average 13 to 18 at the end) |
| The held files (`artifacts/held/`, A3, RMS from second 10 to 45) | Colony −31.5 to −36.5 dBFS (before: −70.4, −86.5, −92.9 and three anchor sines at −30.6 to −36.6); the others −25.7 to −35.4, unchanged |

What a measurement cannot say: whether the six sound good, or different enough. That is the owner's listening.

