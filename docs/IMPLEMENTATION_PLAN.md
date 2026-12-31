# Morphogenesis — implementation plan

Contract: [Morphogenesis-TDD.md](../Morphogenesis-TDD.md) (MOR-01 … MOR-15, slices of §14). Decisions:
[ADR 0001](adr/0001-scope-identities-license.md), [ADR 0002](adr/0002-invariants-failure-model.md),
[ADR 0003](adr/0003-reaction-diffusion.md), [ADR 0004](adr/0004-sonification-and-budget.md),
[ADR 0005](adr/0005-state-event-and-thread-contract.md). Status and evidence: [PROGRESS.md](../PROGRESS.md),
[docs/verification/](verification/README.md).

The work is built in the nine vertical slices of TDD §14. Each slice states its scope, the invariants it must keep,
how it can fail, what is accepted as a limitation, and how it is verified. A slice is finished when its tests and
evidence exist, not when its code compiles. Windows is checked inside every slice (clippy and tests for
`x86_64-pc-windows-gnu`, run natively through WSL interop), not at the end; native MSVC is CI's job and is recorded
separately.

Scope guard for the whole plan: one 64×64 field per instance, one model, three readouts, eight voices, a fixed 60 Hz
tick of at most 16 substeps. No further models, no field per voice, no variable grid, no GPU or worker solver, no
built-in effects or filters, no MPE or microtonal tuning, no tempo sync (TDD §1).

**Status words.** "Done" below means the listed code exists in the tree; whether a *gate* has passed is recorded only
in `PROGRESS.md` and `docs/verification/README.md`, from runs that actually happened.

## Slice 1 — baseline (MOR-00)

* **Scope.** Orientation in the target and the reference repositories; workspace, pinned toolchain and dependencies,
  lints; identities and IDs; ADRs 0001–0005; agent and contributor instructions; CI and release files with their
  script logic; `PROGRESS.md`; the test inventory check.
* **Invariants.** Sibling checkouts are read-only; nothing is pushed, tagged or published; adapted infrastructure is
  listed with its source revision; identities are unique against the siblings.
* **Failure model.** A reference repository that cannot be read, a tool that is not installed: recorded as a blocker
  with the exact command; independent work continues.
* **Accepted limitations.** Workflows cannot be run from the development machine; they are checked statically
  (`scripts/test_release_scripts.py`) until the owner authorizes a push.
* **Verification.** `python3 scripts/test_release_scripts.py`; `cargo build`; the ID grep recorded in ADR 0001.

## Slice 2 — the field (MOR-01)

* **Scope.** `field/` (`solver`, `seed`, `injection`, `clock`, `Field`), `trig`; the independent oracle in
  `crates/core/tests/common`; the offline survey.
* **Invariants.** The substep is exactly TDD §3.2 (ADR 0003): three stages, candidate buffers, envelope check before
  commit; positivity and the mass bound by the algebra; fixed `dt = ½` on the fixed grid; the initial field is
  written directly from the seed; no warm-up anywhere.
* **Failure model.** A candidate outside the envelope: fault latched, last good field kept, evolution paused. Never a
  clamp, never a fabricated field.
* **Accepted limitations.** First-order accuracy; long-horizon pointwise agreement with a finer reference is not
  expected; patterns may settle or go extinct; an underflow floor of 1e-30 on `v` (ADR 0003).
* **Verification.** `mor01_field`: hand fixtures of each stage; both wrap edges and x/y orientation; constant
  equilibria; mass per stage; the production step against an independent staged step on the actual grid; step
  halving against unsplit RK4; the seeded field against a brute-force reference; the four regimes of TDD §15; 108
  corner cases without a fault; the fault path. `cargo xtask survey`.

## Slice 3 — clock, injection, Scan, first audio (MOR-02, MOR-03, MOR-04)

* **Scope.** The engine's sample timeline and tick; injection through note-ons; `readout/scan`, `wavetable`, the
  two-bank ramp; the voice render path; smoothing, gain, ceiling; `xtask render`; first dry WAVs and measurements.
* **Invariants.** The field's time is processed samples only; every admitted note-on with a positive dose changes
  the one field once, mass-preserving, on the next tick, before the substeps; Seed/load/reset/Freeze order as TDD §6;
  Scan has no carrier and no normalization; phases never reset; nothing at or above 0.48·f_s.
* **Failure model.** Readout not finite: last good tables kept and counted.
* **Accepted limitations.** Octave-ambiguous pitch for waveforms without a first harmonic; aliasing mitigated, not
  removed (measured); a flat path is silent.
* **Verification.** `mor02_interaction` (kernel, mass, composition, the tick it lands on, every ordering rule, what
  must not inject, the memory test against the same performance without injection); the Scan parts of
  `mor03_sonification` and `mor04_audio`.

## Slice 4 — Spectrum and Colony (MOR-03, MOR-04)

* **Scope.** `readout/spectrum` (2-D DFT, shells, directional weights, phases), `readout/colony` (tiles, ratios,
  resonators, excitation), their voices.
* **Invariants.** Spectrum amplitudes come from measured shell power only (Parseval holds); Colony states are bounded
  contractions towards measured activities; the three engines read the same field; Engine is latched per note.
* **Failure model.** As slice 3.
* **Accepted limitations.** Spectrum forgets arrangement; Colony is a coarse proxy and one strike on a steady field.
  (It was also much quieter than the others with the TDD's constants; the owner amended its output scale and its
  re-excitation on 2026-12-30, ADR 0004 amendment 1.)
* **Verification.** `mor03_sonification` (direct 2-D DFT of every bin, Parseval, plane waves, quarter turn, phases,
  tiles, ratios, decay, excitation, the unit-disc bound, uniform-field silence); `mor04_audio` (ratios and decay on a
  real field, exact dual mono, distances between the engines).

## Slice 5 — voices, events, real time, state (MOR-05, MOR-06, MOR-07)

* **Scope.** The note ledger and event admission on this engine; `state`, `presets`, `rt`; `xtask listen`, `bench`.
* **Invariants.** Partition-invariant output and field; fail-closed admission that keeps the field on its timeline;
  no allocation or deallocation on the audio path; transactional strict state that holds the recipe only.
* **Failure model.** ADR 0002 (rejected call, malformed event, ledger overflow, residual eviction).
* **Accepted limitations.** A state restarts the field from its seed.
* **Verification.** `mor05_timeline`, `mor05_voices`, `mor06_realtime` (counting allocator), `mor07_state`.

## Slice 6 — adapters and packages (MOR-09, MOR-10)

* **Scope.** `crates/clap`, `crates/vst3`; `xtask package`, `install`, `abi-smoke`.
* **Invariants.** Thin: translation only; per-sample parity with the engine; latency 0; `CONTINUE` while the field
  evolves; no panic across FFI; real exported entry points in every test.
* **Failure model.** Unsupported rate or layout refused cleanly; a host that misuses the lifecycle gets silence, not
  a crash.
* **Accepted limitations.** Validators not installed here are NOT RUN with their command; a GNU cross-build is not an
  MSVC build.
* **Verification.** `mor09_clap_abi`, `mor09_clap_editor_path`, `mor10_vst3_abi`; `cargo xtask abi-smoke` on the
  unpacked package.

## Slice 7 — editor and factory presets (MOR-08, MOR-11)

* **Scope.** `crates/editor` (field, spectrum and colony views from real frames; grouped controls; preset workflow);
  the embedding tests; ≥ 18 presets chosen from the survey; the listening set.
* **Invariants.** The editor draws the audio thread's field and never one of its own; edits are host gestures; the
  editor never changes audio.
* **Failure model.** No OpenGL: refuses to open, everything else works. Telemetry loss: counted and shown.
* **Accepted limitations.** Embedded only; X11/XWayland and Win32.
* **Verification.** `mor08_editor`, `mor09_clap_gui`, `mor10_vst3_gui`; real screenshots; `cargo xtask listen` and its
  manifest.

## Slice 8 — resilience, release machinery, host (MOR-12, MOR-13, MOR-14)

* **Scope.** `mor12_resilience`, the 30-minute soak, `scripts/mutation_check.py`, benchmark of the packaged adapters,
  licence audit and notices, CI and release dry run, the rawDAWg journey in an isolated profile.
* **Verification.** The commands of TDD §13 with their logs under `docs/verification/logs/`.

## Slice 9 — owner listening (MOR-15)

* **Scope.** The owner listens to the listening set and to the plugin in a host; weak presets are refined; affected
  gates are rerun.
* **Verification.** The owner's sign-off. Nothing an agent measures closes this gate.
