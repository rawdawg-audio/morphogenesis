# ADR 0004 — Sonification, band-limiting and the work budget

Status: accepted; amendment 1 (Colony: output scale and re-excitation) approved by the owner and applied on
2026-12-30; amendment 2 (table interpolation) proposed, not applied · 2026-12-30
Contract: TDD §4.2, §5, §6, §14. Code: `crates/core/src/readout/`, `voice.rs`, `trig.rs`. Evidence:
`mor03_sonification`, `mor04_audio`, `cargo xtask bench`.

## One measurement per tick, two banks, a ramp

On every field tick `Readouts::tick` measures the committed field once, in this order:

1. One pass over the cells computes `s = v/(v + ¼)`, `q = 2·((1 − B)·(1 − u) + B·s) − 1`, the mean and variance of
   `q`, and the sixteen tile sums of `s`.
2. **Scan**, per channel: 256 path samples of `q` (bilinear on the torus), mean removed; a 256-point forward FFT gives
   `C_n = X_n/256`; `C_0 = 0`, harmonics above 64 dropped, all scaled by `1/max(1, 2·Σ|C_n|)`; seven inverse FFTs
   build the tables.
3. **Spectrum**: the mean of `q` removed, a 64×64 complex DFT (64 row FFTs, 64 column FFTs), `|C|²/N⁴` summed into
   shells `n = round(√(kx² + ky²))`, `1…45`, together with the share along x (`kx²/k²`) and along y; per channel `P =
   (1 − W)·P_total + W·P_direction`, `A_n = √P·n^(−tilt)`, scaled by `1/max(1, ΣA_n)`, `C_n = (A_n/2)·e^{iθ_n}`; seven
   inverse FFTs.
4. **Colony**: tile activity `a_i` = tile sum / 256; `d_i = |a_i − a_i(previous)|`; per-sample excitation factors.

The result goes into the bank that was "previous"; the banks then change roles. Audio reads both and ramps linearly,
`g = j/L` on the `j`-th sample after the tick, where `L = ⌈(f_s − acc)/60⌉` is the exact distance to the next tick.
At that tick `g` has reached 1 and the old target becomes the start of the next ramp: nothing is copied or swapped
under a voice. What a tick measured is fully heard one tick later (a freshness ramp of 1/60 s, not a latency). At
prepare and reset both banks hold the readout of the seed field, so the first note has a real waveform at once.

Width 0 copies the left table to the right (one path, one set of powers): exact dual mono. A path whose centred
samples all stay below `1e−9`, and a field whose `std(q)` is below `1e−9`, give exactly silent tables: what is left
there is the rounding of the mean, not a waveform (`scan::FLAT`). A tile activity below `1e−30` is an empty tile.

**The skipped measurement (strictly equivalent, TDD §5).** When neither the field nor any readout input changed for
two consecutive ticks, both banks already hold exactly what the measurement would produce, and it is skipped
(`Engine::field_tick`, `quiet_ticks`). This only happens when the field is at rest (frozen, rate 0, faulted, or
extinct to exact zero) and no geometry is gliding; the worst case is unaffected.

## The table oscillator (TDD §5.3, implemented as written)

`M = 256`, cutoffs 1, 2, 4, …, 64, periodic linear interpolation, 257 stored samples. For a note at `x = f/f_s` with
`s = 0.48/x`: `s ≥ 128` full table; `2 ≤ s < 128` the largest cutoff `H ≤ s` blended over `H/2` by `log2(s/H)`;
`s < 2` the single-harmonic table; the fundamental's own mask is 1 to `0.40·f_s` and a raised cosine to 0 at
`0.48·f_s`. Harmonic `n` therefore fades in over the octave below `0.24·f_s·(n/H)` and is never played at or above
`0.48·f_s` (`mor03`: checked for every harmonic over a sweep). The blend is recomputed only when the voice's
frequency changes (a bend), which is a pure function of that frequency.

The Anchor is `sin(2πφ)` at the same phase with the same fundamental mask, from `trig::sin_cos_turns`: argument in
turns, exact reduction to an eighth of a turn, Taylor polynomials of degree 15 and 16, no table and no library call.
Output is `(1 − a)·field + a·anchor`: exactly the field at 0, exactly the sine at 1.

### Measured (`mor04_audio`, 48 kHz unless stated, this machine, 2026-12-30)

| Quantity | Result |
|---|---|
| Pitch of the Anchor, keys 24…108, at 44.1 / 48 / 96 / 192 kHz | within 0.0001 cent of equal temperament (target: 2 cents) |
| Bend ±2, ±1, ±½ semitones after settling | within 0.0001 cent (target: 3 cents) |
| Frozen field, Scan, off-harmonic power (aliases of table images) | −62 dB (A1), −51 dB (A3), −56 dB (A5) below the signal |
| Frozen field, Spectrum, off-harmonic power | −73, −62, −64 dB |
| Evolving field (rate 180 and 480), off-harmonic power including the 60 Hz ramp sidebands | Scan −57 to −69 dB; Spectrum −67 to −80 dB |
| Brightest Scan readout found (three-lobed path at radius 0.45 over the six seed patches), A3 | −34.8 dB off the harmonics |
| Oscillator against direct additive synthesis of the same band-limited partials, worst key | Scan 37.5 dB, Spectrum 54.5 dB below the signal (the difference is interpolation droop and images) |
| 32 kHz, top of the keyboard: strongest component that is not a partial below 0.48·f_s | Scan/Spectrum −73 to −97 dB below the strongest partial; Colony at the analysis floor (−98 to −112 dB) |
| Largest sample-to-sample step at a tick vs anywhere else, rate 480, with reseeds and path changes | Scan 0.027 vs 0.048; Spectrum 0.010 vs 0.027: a tick is not a step |

Conservative masks and the ramp mitigate aliasing; they do not remove it, as the TDD says. The −35 dB worst case is
table images: linear interpolation of a 256-point table holding a 64th harmonic has only four points per cycle of
it, and its first image is about 19 dB below that harmonic; some images fold back.

## Colony (TDD §5.4 with amendment 1 below)

Per Colony voice sixteen complex states. Note-on: `z_i = a_i` of the most recent completed readout. Every sample,
after the output is taken: `z_i ← ρ·e^{i2π·x·ratio_i}·z_i`, with `ρ = exp(−1/(T·f_s))`, `ratio_0 = 1`, `ratio_i =
(i+1)·√(1 + I·(i+1)²/256)·(1 + 0.2·I·(2a_i − 1))` and `a_i` on the ramp. For the first `L = ⌈2 ms·f_s⌉` samples after
a tick in which tile `i` moved: `z_i ← (1 − e_i)·z_i + e_i·a_i·z_i/|z_i|`, `e_i = 1 − (1 − E_i)^(1/L)`, `E_i =
clamp(4·excite·d_i, 0, 0.2)`. Output `Σ Re(z_i)·mask(x·ratio_i)·pan_i / 2`, column pans `p = ((column + ½)/4·2 − 1)·W`.
The TDD had `z_i ← (1 − e_i)·z_i + e_i·a_i` and `/ 8`; amendment 1 says why both changed.

**Bounded.** The excitation leaves the phase alone and moves the modulus: `|z_i| ← (1 − e_i)·|z_i| + e_i·a_i`, a
convex combination of `|z_i|` and an activity in `[0, 1)`, so it never leaves `[0, max(|z_i|, a_i)]`. The rotation
keeps the modulus (the shared `sin_cos_turns` is within `5e−16` of the unit circle) and `ρ ≤ 1 − 1.3e−6` shrinks it
by far more than that every sample, so `|z_i| ≤ 1` for ever. A resonator below `1e−30` has no phase to follow: it is
excited on the real axis, as a strike is, and `|z| ≤ (1 − e)·|z| + e·a` there by the triangle inequality. The division
is by a modulus of at least `1e−30` and the quotient is multiplied by that modulus again: finite, no subnormal
number, and the same bits on every machine (a square root and a division are exactly rounded). `mor03`: three trials
with every tile full and every excitation at its cap and nine random ones, 60 ticks each, the modulus checked on
every sample and never above 1 (it reaches 0.9 and more); the law against a reference that keeps a modulus and an
angle and never forms the complex number, to `1e−9` after 596 samples at four pitches and decays; the same gain at
20 Hz and at 15 kHz to `1e−12`. One voice's output is at most `16·½·½ = 4` per channel before the voice gain of ¼;
the engine's ceiling bounds the sum of voices, as it always did.

The inharmonic stretch is cached per Inharmonicity value and `ρ` per decay value; the sixteen ratios are computed
once per sample for all Colony voices. A masked mode keeps rotating as bounded state. Once per tick, resonators below
`1e−30` become exactly zero.

## What the engines sound like next to each other (measured, not heard)

Same field (default patch after two seconds), A3, velocity 1, Output +6 dB, Anchor 0 (`mor04`):

| Engine | RMS | A-weighted | spectral centroid | character in numbers |
|---|---|---|---|---|
| Scan | −19.4 dBFS | −19.7 dB | 1552 Hz | sustained, level motion 0.36 dB |
| Spectrum | −21.1 dBFS | −23.1 dB | 891 Hz | sustained, level motion 0.11 dB |
| Colony (decay 2 s) | −32.4 dBFS | −31.7 dB | 1942 Hz | struck and fed: level motion 1.44 dB |

(Colony before amendment 1: −45.6 dBFS, −45.0 dB, 1960 Hz, 1.87 dB.) Spectral shape distances (0 identical … 1.414
nothing in common): Scan–Spectrum 0.855, Scan–Colony 1.177, Spectrum–Colony 1.305. The three are measurably
different sounds from one field. Whether they are *musically*
distinct is the owner's listening (MOR-15).

## Work budget (TDD §8, §14)

Per tick: ≤ 16 substeps × 4096 cells × 2 species; 1 analysis pass; 2 path readings; 2 + 28 FFTs of 256 points; 128
FFTs of 64 points; 16 tile means. Per sample: 40 smoothers while a control glides; 8 voices (eight table reads each: two
cutoffs × two banks × two channels; or 16 rotations for Colony), 16 residuals. Per note-on: ≤ 196 cells.

First measurement, core only, on the development machine (12th Gen Intel i7-12650H, WSL2, shared with six other
build jobs at the time, load about 5; `cargo run --release`, 20 s per case):

| Case | deadline | non-tick p99 | tick p50 / p99 / max | all p99 / p99.9 / max |
|---|---|---|---|---|
| 48 kHz / 256, field only, rate 480 | 5.333 ms | 0.002 ms | 0.231 / 0.352 / 0.604 ms | 0.298 / 0.400 / 0.604 ms |
| 48 kHz / 256, 8 voices mixed (3 Scan, 2 Spectrum, 3 Colony), rate 480 | 5.333 ms | 0.220 ms | 0.373 / 0.542 / 0.829 ms | 0.464 / 0.626 / 0.829 ms |
| 48 kHz / 256, 8 Colony, rate 480 | 5.333 ms | 0.500 ms | 0.549 / 0.801 / 1.270 ms | 0.685 / 0.944 / 1.270 ms |
| 48 kHz / 64, mixed | 1.333 ms | 0.051 ms | 0.257 / 0.358 / 0.500 ms | 0.270 / 0.357 / 0.602 ms |
| 96 kHz / 128, mixed | 1.333 ms | 0.123 ms | 0.289 / 0.446 / 0.771 ms | 0.312 / 0.432 / 0.771 ms |
| 192 kHz / 256, mixed | 1.333 ms | 0.240 ms | 0.366 / 0.507 / 0.767 ms | 0.396 / 0.500 / 0.767 ms |

Against the target (p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms at 48 kHz/256) there is a margin of more than three even on a loaded
machine; the tick burst of about a quarter of a millisecond is the constraint at small buffers, as the TDD expects.
Nothing was optimized beyond writing the solver's interior as a plain loop and caching what depends only on a
smoothed value. The numbers of record are `docs/verification/bench.md` (core and packaged adapters); a shared
machine is not dedicated-hardware evidence.

## Amendments

1. **Colony level, and Colony on a new field. Approved and applied 2026-12-30: (a) and (c).** What follows first
   is the proposal as it stood, then what was done.
   With the TDD's constants (strike on the tile activity, `/8`, voice
   gain ¼) Colony is about 25 dB quieter than Scan and Spectrum from the same developed field at the same Output.
   On a *freshly seeded* field it is close to inaudible: the six seed patches give a mean tile activity of about
   0.05, so a field-only strike at the very first sample peaks at 0.008–0.012 (−38 to −41 dBFS) and the listening
   set's single-note files, which start on a new field, measure −52 to −68 dB(A) for the six Colony presets with the
   Anchor at 0 (Scan and Spectrum: −25 to −35). Eight seconds later the same strike is 18 to 23 dB stronger
   (`mor11_factory`), and the listening set's repeated-key file of Spore Bells peaks at −14.5 dBFS. In a host that
   keeps processing, the field has usually grown before the first key; in an offline render from the first sample
   it has not. Two further observations: a held Colony note does not swell as the field fills, because the
   re-excitation pulls every resonator towards a *real* value for 2 ms while it rotates, which averages out for
   every mode that turns more than about once in 2 ms (above 500 Hz) — re-excitation is therefore weak for all but
   the lowest partials; and where a Colony preset has any Anchor, the sine is 10 to 25 dB above the field part on a
   new field. Presets compensate with Output +6 dB, the fastest rate, fields that fill quickly and long decays, and
   their descriptions say that the first strike is faint; they cannot close the gap.
   *Proposal (any subset):* (a) an output scale of `1/2` instead of `1/8` (+12 dB; the existing ceiling covers the
   rare sum above 1); (b) strike on `√a_i` instead of `a_i`, which lifts sparse fields most (+13 dB at activity
   0.05, +3 dB at 0.5); (c) re-excite along the resonator's current phase (`z ← z + e·a·z/|z|`) instead of towards
   the real axis, so that activity changes feed every partial. Evidence: the table above; `mor04_audio::the_three_
   engines_…`; `mor11_factory::colony_presets_are_faint_on_a_new_field_and_this_is_measured`; the "How much of each
   preset is the field" table of `docs/verification/listening-manifest.md`.
   *Heard and prototyped, 2026-12-30.* The owner listened to one-minute held notes of the second preset set and
   reported several inaudible ones. Measured on those files: Metallic Habitat, Insectoid Cavern and Crumbling
   Shell are at −60…−99 dBFS after the first two seconds; Spore Bells, Glass Germination and Symbiotic Pulse are
   a steady −31…−37 dBFS that is their anchor's sine. Proposals (a) and (c) were then patched in temporarily,
   measured with the 60-second acceptance measure, and removed again (the tree is unchanged):

   | Preset, one key held 60 s, dB(A) | as shipped | (c) alone | (a) and (c) |
   |---|---:|---:|---:|
   | Insectoid Cavern (field only, ring 0.8 s, restless field) | −67.1 | −35.2 | −23.1 |
   | Symbiotic Pulse (ring 4 s) | −45.2 (the anchor) | −30.8 (the field) | −18.9 |
   | Spore Bells | −48.0 | −48.0 | −38.4 |
   | Glass Germination | −44.5 | −44.1 | −37.4 |
   | Metallic Habitat (ring 0.5 s) | −75.0 | −67.2 | −55.2 |
   | Crumbling Shell (ring 0.1 s) | −85.1 | −61.6 | −49.6 |

   (c) is what makes a held Colony note sound at all where the field keeps changing: 32 dB for Insectoid Cavern.
   The two short-ring presets are percussion; a held note of them is meant to die away, and they should be
   judged on repeated strikes (as shipped the repeated-key files peak at −19 and −20 dBFS, the single first
   strike on a new field at −40 and −41). Not prototyped: (b), the boundedness proof of (c) written out, the
   tests, and the retuning of the six presets that either change would need.

   *Decision, 2026-12-30.* The owner chose "Apply both: raise Colony 12 dB and re-strike along each resonator's
   phase; test and retune its six presets". Applied: (a) `OUTPUT_SCALE = 1/2`; (c) the excitation along the
   resonator's own phase, in the convex form `z ← (1 − e)·z + e·a·z/|z|` that was prototyped and measured, not the
   additive `z ← z + e·a·z/|z|` written in the proposal above (that one is unbounded: a tile that keeps changing
   would add `e·a` every sample; the convex form keeps the TDD's own bound `|z| ≤ 1`, and its proof is in the Colony
   section). Not adopted: (b), the strike on `√a_i`; a strike is still `z_i = a_i`. Everything else of §5.4 is
   unchanged: the tiles, the ratios, `ρ`, the 2 ms, `E = clamp(4·excite·d, 0, 0.2)`, the masks and the pans.
   `Morphogenesis-TDD.md` itself is not edited; this ADR is the record of the amendment.

   *What the change does.* A strike is 12 dB louder. Between ticks nothing is different. After a tick, each
   resonator whose tile moved has its **level** pulled towards the tile's activity by `E ≤ 0.2`, whatever its
   frequency, and its phase is never touched: no click, no retuning, and a held note is fed for as long as the
   field keeps changing under it. On a field that does not change, a Colony note is still one strike that decays
   (`mor03`, unchanged test). Measured on the default patch, one key held six seconds with a quarter-second ring:
   the last half second is 9 to 12 % of the first for keys 33, 57 and 93 alike (within 4 % of each other), where
   the unfed strike would be `2e−9` of it (`mor03::a_held_colony_note_is_fed_by_a_changing_field`).

   *What a held note needs, measured over Feed 0.010…0.058 × Kill 0.041…0.063 (ring 1.5 s, one key, 40 s).* The field
   feeds a held note by itself only in a narrow band (Feed 0.014…0.022 with the Kill values where the pattern never
   settles): −27 to −35 dB(A) there, and silence once the strike has rung out everywhere else, because a settled
   field moves no tile. Outside that band a held note is fed by what moves the field: chemistry drift (Motion Rate
   0.2 to 0.6 Hz gives −28 to −35 dB(A) on fields that would otherwise settle; some combinations of Feed and Kill
   drift without disturbances take the field into extinction, a supported outcome and a bad preset) and
   disturbances.

   *What tells two Colony sounds apart, measured.* With every region about equally full, the loudness-matched average
   tone of a held note depends on Inharmonicity and on the Anchor and on little else: ring time moves it by 0.00 to
   0.02 and the chemistry of a full field by 0.03 to 0.15, Inharmonicity 0 → 0.15 → 1 by 0.32 and 0.33, Anchor 0 →
   0.25 → 0.5 by 0.21 and 0.39. A first retune used the Anchor (0.25 to 0.45) to separate the presets and was thrown
   away: above the low register those presets were the anchor's sine again (one key at 1047 Hz: level steady to 0.1 to
   0.3 dB, flux at two seconds 0.08 to 0.19 against 0.38 and 0.65 for the field-only presets; A-weighting had hidden a
   110 Hz sine on the low key), which is what the owner had heard in the earlier set. What the field itself offers
   instead: in a chemistry where product dies out (Kill from 0.050 at Feed 0.010, from 0.053 at Feed 0.014), the field
   holds only what notes and their disturbances put there, so only the regions around the key's place ring, and the
   set moves as the pulses spiral outwards. At one to one and a half disturbances a second that tone is 0.30 to 0.64
   away from the full-field tone at the same Inharmonicity; at four a second the pulses cover the field and the
   difference is gone (0.11 to 0.19).

   *The six presets, all with Anchor 0* (one key, A2, held 60 s, `mor11_factory`):

   | Preset | field | Inharmonicity, ring | level, quietest half second, dB(A) | flux at 2 s | nearest other preset |
   |---|---|---|---|---|---|
   | Spore Bells | product dies; 1 pulse/s | 0.4, 2.5 s | −35.4, −39.4 | 0.609 | Glass Germination 0.280 |
   | Metallic Habitat | product dies; 1.5 pulses/s | 1.0, 1.2 s | −35.3, −40.4 | 0.779 | Insectoid Cavern 0.295 |
   | Insectoid Cavern | never settles; Feed drift | 0.15, 0.3 s | −30.6, −39.7 | 0.337 | Metallic Habitat 0.295 |
   | Glass Germination | product dies; 1.5 pulses/s | 0.05, 3 s | −34.3, −38.5 | 0.471 | Spore Bells 0.280 |
   | Crumbling Shell | stripes broken by Kill drift; 8 pulses/s | 1.0, 0.15 s | −34.1, −41.2 | 0.428 | Metallic Habitat 0.313 |
   | Symbiotic Pulse | swells and collapses; Kill drift | 0, 3.5 s | −31.5, −42.3 | 0.112 | Glass Germination 0.295 |

   Before: three of them at −67 to −85 dB(A) and three at about −45 that were the anchor. The twelve Scan and
   Spectrum presets are at −29.1 to −38.2. As files (`artifacts/held/`, key A3, RMS from second 10 to 45): the six
   Colony presets −31.5 to −36.5 dBFS (before: −70 to −93 for three, −31 to −37 of anchor for three), the other
   twelve −25.7 to −35.4. Symbiotic Pulse has the smallest flux of the eighteen at two seconds, just above the
   floor of 0.10: a drone on purpose, and the one to watch. All eighteen now pass one test with the same floors
   (`a_held_note_keeps_evolving_in_every_preset`), and no two are closer than 0.24 after loudness matching.
   First strikes from the field alone: −9 to −28 dBFS on the new field and three notes later
   (`colony_presets_strike_audibly_from_the_field_alone`; the earlier set's first strikes were at −38 to −41).

   *Accepted limitations of the result.* (1) The three presets on a dying field are the quietest of the six and sit at
   Output +6 dB, the top of its range: they are sparse by construction (one to three regions ring at a time). (2) In
   the top octaves the partials above 0.40·f_s are masked, and the average tone of the full-field presets converges
   (Insectoid Cavern and Symbiotic Pulse are 0.09 apart on C6); they still differ in time, a 0.3 s flicker against a
   3.5 s drone, which the average-tone measure does not see. (3) A Colony strike is peaky: all sixteen partials of a
   voice start in phase (the TDD's strike). The `chord` fixture peaks at 0.37 to 0.61 in the six Colony presets (0.46
   in Bioluminescence, 0.33 in Harmonic Garden), below the ceiling's knee of 0.85 in all of them; single notes of
   every preset stay below 0.85 by test (`mor11`). Larger chords will reach the knee sooner in Colony than in the
   other engines. (4) Whether any of this *sounds* right is the owner's listening (MOR-15).

   *Mutants* (`scripts/mutation_check.py`): the excitation towards the real axis (the TDD's law), towards 1,
   additive, divided by the power, an empty resonator never restarted or restarted without the convex factor,
   the scale at ¼ and at ⅛: all killed.
2. **Table interpolation.** The −35 dB worst-case images come from linear interpolation at four points per cycle of
   the top harmonic. *Proposal:* 1024- or 2048-point tables (memory and FFT cost only: 28 inverse FFTs per tick
   would grow from about 30 µs to about 0.2 ms), or four-point cubic interpolation, which the TDD allows "only if
   proven bounded". Evidence: `mor04_audio::alias_and_interpolation_error_…` and `scan_geometry_…`.

Amendment 2 does not block playing the instrument; it is an audible-quality decision and is the owner's.
