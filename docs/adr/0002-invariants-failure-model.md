# ADR 0002 — Invariants, failure model, accepted limitations, verification

Status: accepted · 2026-12-30
Contract: TDD §3, §4, §6, §8, §12.

A counter-example to an invariant or to the failure model below is a defect. A scenario listed under accepted
limitations is not. The "Evidence" column names the test that proves each line; whether it has passed is recorded in
`PROGRESS.md` and `docs/verification/README.md`, not here.

## Invariants and how each is kept

| Invariant | Mechanism | Evidence |
|---|---|---|
| The field is a real Gray–Scott solve, never a texture | one `Field` per engine; the split substep of ADR 0003 reads the committed arrays and writes candidate arrays; no in-place update, no regeneration, no forcing, no clamp of a valid concentration | `mor01_field` against the independent staged step and an unsplit RK4 reference |
| `u, v ≥ 0`, `Σ(u+v) ≤ N²`, by the algebra | convex diffusion, donor transfer `0 ≤ d ≤ U`, exact linear feed/removal; every candidate is checked against the envelope before it is committed | `mor01_field` (hand fixtures, 108 corner cases, mass per stage) |
| A refused candidate changes nothing | double buffering: the swap happens only after the check; fault latched, evolution paused, pending injection dropped | `mor01_field`, `mor12_resilience` |
| The field's time is processed samples and nothing else | integer accumulator `+60` per sample against the integer sample rate; fractional step credit, at most 16 substeps per tick; no wall clock, tempo or block size anywhere | `field::clock` unit tests, `mor02_interaction`, `mor05_timeline` |
| One field, shared, with memory | the engine owns one `Field`; every admitted note-on with a positive dose adds to one pending transfer applied at the next tick; nothing else writes the field | `mor02_interaction` (kernel, mass, order, memory vs the same performance without injection) |
| Field-derived sound only | Scan and Spectrum tables come from the measured field with the mean removed; a flat path or field gives exactly silent tables; Colony states start on measured tile activities; Anchor is the only carrier and is off at 0 | `mor03_sonification` (uniform field: exact zero at Anchor 0) |
| No gain normalization | the readout scales are `1/max(1, ·)`: they bound a peak and never raise a quiet field | `mor03_sonification` |
| No phase reset, no table swap under a note | two banks; audio ramps linearly from the previous target to the new one over exactly the samples to the next tick; phases, envelopes and resonators persist across ticks, reseeds and loads | `mor03_sonification`, `mor04_audio` |
| Nothing is played at or above 0.48·f_s | table cutoffs with the blend law, the fundamental's taper, Colony's per-mode mask | `mor03_sonification`, `mor04_audio` |
| Finite output, never above 0.99 | every voice contribution is checked before it is summed; fixed voice gain 1/4; soft ceiling (linear to 0.85, exponential knee, hard bound); non-finite guard on the output frame | `engine` unit tests, `mor04_audio`, `mor12_resilience` |
| Exact silence when nothing sounds | no voice and no residual → the sample is `(0, 0)`, whatever the field does | `mor04_audio`, `mor05_timeline` |
| Zero latency | a note-on at sample `n` is heard at `n + 1` (the attack starts on an exact zero at `n`); nothing is delayed | `mor04_audio`, the ABI tests |
| No heap allocation **or deallocation**, lock, spin-wait, block, log, I/O or panic on the audio thread | everything allocated in `Engine::new`, `EventBuffer::new` and adapter activation; fixed arrays; FFTs with prepared scratch; atomics only in `rt` | `mor06_realtime` and the ABI tests, under a counting allocator |
| Bounded work per tick, sample and event | ≤ 16 substeps of 4096 cells; one 2-D FFT of 64×64; 2 forward and 28 inverse 256-point FFTs; 16 tile means; 8 voices (16 resonators each for Colony), 16 residuals; a note's injection visits ≤ 14×14 cells; 4096 events per call | code review; `mor06_realtime`; `cargo xtask bench` |
| Output independent of block partition | per-sample engine; events applied before the sample at their offset; clock, smoothers, phases and ramps persist across calls | `mor05_timeline` (bit-identical output and field across partitions at every named rate) |
| Determinism | SplitMix64 of the seed for the initial patches and the spectral phases; the scalar FFT planner; the pure-arithmetic sine; no clock, OS randomness or keyed hash | `mor01_field`, `mor05_timeline` |
| One parameter, state and DSP implementation | `mor_core`; adapters translate events and values only | ABI tests compare both formats with the engine |
| Complete, ordered note lifecycle; a late note-off never releases another note | ledger of logical note-ons with FIFO release per dialect and tombstones; every voice and residual reports its end exactly once | `mor05_voices` |
| State is transactional and holds the recipe only | whole document validated into a new value before anything is applied; 40 parameters, no field, no voices, no motion phase | `mor07_state`, ABI tests |
| Honest telemetry | the editor's field is a copy of the audio thread's own arrays with the tick it was taken at; meters come from the audio thread; a preview is labelled as one | `rt` unit tests, `mor08_editor` |
| The editor never changes the audio | telemetry is lossy, wait-free and one-way; nothing is published while no editor is open | `rt` unit tests, `mor08_editor` |
| No silent degradation | steals, evictions, solver, readout, voice and output faults, ledger overflows, rejected calls, malformed events, dropped note ends and protection activity are counted and shown | `mor05`, `mor06`, `mor08` |
| No denormal stall | parameter values below 1e-30 are 0 at admission; a product concentration below 1e-30 is 0 after a substep; a resonator below 1e-30 is 0 on a tick; smoothers and envelopes end on exact values | `mor01_field` (extinct field for 30 000 steps), `mor06_realtime` |

## Failure model

Each failure is bounded, counted and visible; none is hidden by normalization or by inventing a new field.

* **Solver fault** (a candidate that is not finite, is negative, has `u > 1 + 1e-9`, or has a `v` or a total mass
  above `N²·(1 + 1e-7)`). The candidate is discarded; the last committed field stays bit for bit; the pending
  injection is dropped; the fault is latched and counted (`solver_faults`); evolution and injection are paused. The
  readouts keep measuring the retained field, so sounding voices continue on it as on a frozen field. Only a
  deliberate reseed (a Seed change), a state load or a host reset clears the latch. Admitted settings must not fault
  in the tested grids and soaks; the path is exercised by injection (`Field::poison`). **Extinction, a uniform state
  and a settled pattern are not faults.**
* **Readout fault** (a table or tile activity that is not finite). That tick's readout is replaced by the previous
  good one and counted (`readout_faults`); the next tick measures normally. Exercised with `Readouts::poison`.
* **Voice fault** (a voice contribution that is not finite). The voice ends through a 32-sample residual of its last
  good contribution and is counted (`voice_faults`); its ledger entry stays as a tombstone.
* **Rejected call** (event buffer overflowed past 4096 events, offsets that decrease, an offset outside the block).
  Decided before anything is applied: none of the call's events takes effect; every voice and residual ends and is
  reported; ledger, pedals and bends are cleared; the pending injection is dropped; the output is exact silence;
  `rejected_calls` is incremented. **The field clock still runs for the call's frames**, so the committed field keeps
  its place on the timeline (TDD §8). The next valid call plays normally. Rejected calls are the one case excluded
  from partition invariance.
* **Malformed event** inside an otherwise valid call: dropped and counted. Non-finite automation is ignored; finite
  out-of-range automation is clamped (and rounded for discrete parameters).
* **Ledger overflow** (a note-on while 4096 logical notes are outstanding): every voice and residual ends and is
  reported, the ledger, pedals, bends and the pending injection are cleared, `ledger_overflows` is incremented, and
  that note-on is not played and does not inject. The committed field stays. The next note-on plays.
* **Residual eviction** (a steal while all 16 residual slots are fading): the oldest residual is cut short and its
  note end reported. This can click; it cannot leak a note.
* **No usable OpenGL** (the editor cannot create its context): the editor refuses to open cleanly; audio,
  parameters and state keep working, and the host's generic parameter view is fully functional.
* **A clipped editor on Windows / closing on X11** (inherited from Attractor's review): the editor validates its
  whole window every frame so a clipped child cannot flood the host's message loop; `EditorWindow::close` waits
  (bounded) for the editor's thread, and who calls the host is fixed per editor.

## Accepted limitations (not defects)

* **A state is a recipe.** Saving and reloading a project restarts the field from its seed; a mature field is not
  resumed mid-performance (TDD §9). The editor and the guide say so.
* **The field advances only while the host processes audio.** A host that stops calling (VST3 suspension, a CLAP
  host that ignores `CONTINUE`) stops the chemistry; nothing is caught up.
* **Field interaction is global.** Notes are polyphonic; the field they disturb and read is one. A note's injection
  outlives its release, a steal and a choke.
* **Some settings are quiet or silent.** A field that has gone flat or extinct has no Scan or Spectrum sound at
  Anchor 0, by design; Colony on a steady field is one strike that decays, and a held Colony note sounds only
  while the field changes under it (ADR 0004, amendment 1).
* **Pitch salience.** A Scan waveform may have little or no first harmonic; the note is then octave-ambiguous. The
  Anchor is the explicit reference; no detected f0 is claimed for field-only patches.
* **Aliasing is mitigated, not removed.** Measured in `docs/verification/acceptance.md` (MOR-04); a proposed
  amendment is in ADR 0004.
* **Spectrum forgets arrangement.** The radial sum is invariant to translation and to rearrangements of equal
  power; two different fields can sound the same there.
* **Colony is a coarse regional proxy and a reduced modal model.** No colony count, no connected components, no
  acoustic body. With the TDD's constants it is much quieter than the other two engines (ADR 0004).
* **Cross-platform bit identity is not promised** beyond the same build, target and sample rate: `exp`, `ln` and
  `powf` come from the platform's maths library. Statistics and short horizons are compared instead.
* **A pathological steal storm can click** (residual eviction), as the TDD accepts.

## Verification layers

1. Unit tests next to the code (schema snapshot, clock, hash, trig, transport, ceiling).
2. Acceptance suites `crates/core/tests/mor01…mor07`, `mor12` on the production engine, against the independent
   reference in `tests/common` (written from the equations: staged split, unsplit RK4, brute-force seed and
   injection, direct DFTs, direct additive synthesis).
3. `mor08_editor`: the real `EditorUi` driven by pointer and keyboard events.
4. `mor09_*`, `mor10_*`: the built libraries loaded through their exported entry points, compared per sample with
   the engine, under the counting allocator; the editor embedded in a real X11/Win32 window.
5. `scripts/mutation_check.py`: the named defects of TDD §12 applied one at a time; a test that survives its
   mutation is not evidence.
6. `cargo xtask` runs: survey, listening set, benchmark, soak, package, ABI smoke on the unpacked package.
7. Hosts and validators, and the owner's listening: recorded as run, or as NOT RUN / BLOCKED with the command.
