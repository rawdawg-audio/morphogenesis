# Morphogenesis — instructions for coding agents

This file is the single source of instructions for AI coding agents working in this repository
(Claude Code reads it through `CLAUDE.md`). Human contributors: see `CONTRIBUTING.md`.

## Product identity

- Product name and display brand: **Morphogenesis**, a reaction-diffusion synthesizer: a playable
  instrument whose sound is read from a 64×64 Gray–Scott chemical field that is simulated in real
  time, shared by all voices and disturbed by every note. Distributed as **CLAP** and **VST3**
  for **Windows x64** and **Ubuntu x86_64**.
- Repository `rawdawg-audio/morphogenesis`; packages
  `morphogenesis-<version>-<linux|windows>-x86_64`; plugin files `Morphogenesis.clap` and
  `Morphogenesis.vst3`; preset files end in `.morphogenesispreset`.
- Stable identities (ADR 0001; changing any of them breaks saved sessions): CLAP ID
  `com.leo-aa88.morphogenesis`, the two VST3 class IDs recorded in ADR 0001 (in `crates/vst3`),
  vendor `leo-aa88`, the 41 parameter IDs (100…140; 127…139 are ADR 0006's, 140 is ADR 0009's) and keys in `crates/core/src/params.rs`, the
  MIDI-controller parameter IDs (1000…1079) in `crates/vst3`, state document
  `morphogenesis-state` version 3, preset document `morphogenesis-preset` version 3 (version 2, the first 40 parameters, and version 1, the first 27
  parameters, is still read: ADR 0006).
- The vendor string, the CLAP ID, the class IDs and the licence expression (`AGPL-3.0-or-later`
  against the AGPL v3 text in `LICENSE`) are implemented as the TDD proposes and are the owner's
  to confirm. Do not change them, `LICENSE`, or the legal publisher identity on your own.

## Boundaries

- **Attractor** (<https://github.com/rawdawg-audio/attractor>) is the sibling instrument whose
  repository structure, note ledger, event buffer, transport, adapters, editor embedding, tools
  and release machinery this project adapts (same owner, same licence). **Mandelbrot**, **Event
  Horizon** and **Mutation** are further siblings and convention references. **rawDAWg**
  (<https://github.com/rawdawg-audio/rawDAWg>) is a reference **host**. None of them is a
  dependency, runtime, package or distribution vehicle of Morphogenesis.
- Never change any of those repositories. Treat local checkouts as read-only: the owner works in
  them while you work here (Attractor had uncommitted owner edits on 2026-12-30). Run rawDAWg
  only with its configuration, data and plugin folders redirected to a scratch directory, on
  copies of projects.
- Never copy rawDAWg code or reuse its IDs. Infrastructure adapted from Attractor is listed in
  ADR 0001 with the commit it was read at; keep that list current whenever another file is
  adapted, and port fixes Attractor makes to that infrastructure instead of inheriting the bug.
- Never special-case a host in the plugin. A host defect gets a minimal standard-plugin
  reproduction in `docs/verification/rawdawg-host-findings.md`; development continues.
- Verify host behaviour by running the host; do not assume documented features work, and do not
  assume that what a sibling's verification found about a host is still true.

## Mission

Build Morphogenesis as `Morphogenesis-TDD.md` describes it: a real, finished instrument, not a
plan, scaffold, demo, mockup, or a generic synth with a decorative chemical animation. The
differentiator is that the audible behaviour comes from actually solving the field (ADR 0003)
and reading it in three honest ways (ADR 0004):

- **Scan:** a closed path through the field is the waveform, played at the key's pitch through
  band-limited tables. A waveform may lack a first harmonic; no detected pitch is claimed.
- **Spectrum:** the field's radial spatial power spectrum is the harmonic spectrum. It forgets
  where structures are.
- **Colony:** sixteen fixed regions ring sixteen damped complex resonators. A coarse regional
  proxy, not colony detection, not an acoustic model.

The **Anchor** is the only carrier: an explicit sine at the note's pitch, fully off at 0. A flat
or extinct field is silent at Anchor 0, and that is a supported outcome, shown to the user,
never hidden by normalization, regeneration or a fallback tone.

Out of scope for 0.1 and not to be added behind flags (TDD §1): other models or species,
arbitrary PDE scripting, a field per voice, variable grids, GPU or worker-thread solvers,
connected-component tracking, built-in effects or filters, MPE, microtonal tuning, tempo sync,
sequencers, MIDI output, audio inputs, macOS, other plugin formats.

- Stack: native Rust; `clack` (CLAP), `vst3` bindings, `baseview` + `egui-baseview` + `egui`
  (editor), `serde`/`serde_json`, `rustfft` (scalar algorithms). Libraries are infrastructure
  only; the solver and the three readouts are implemented here. No plugin framework, no external
  synth or DSP engine.
- Windows and Ubuntu are built and tested together, never one after the other.

## Where things are

| Path | What it holds |
|---|---|
| `Morphogenesis-TDD.md` | The design and acceptance contract (MOR-01 … MOR-15). **Authoritative.** |
| `docs/IMPLEMENTATION_PLAN.md` | The nine slices the work is built in, each with scope, invariants, failure model, accepted limitations, verification |
| `docs/adr/0001-*.md` | Scope, boundaries, identities, dependencies, licence, reference SHAs, provenance of adapted files |
| `docs/adr/0002-*.md` | Invariants, failure model, accepted limitations, verification layers |
| `docs/adr/0003-*.md` | The field: the split substep, the floor on `v`, the seed mixer, injection, the clock, tick order, measured accuracy |
| `docs/adr/0004-*.md` | Sonification and budget: the two-bank ramp, tables and blend law, Colony, measured aliasing and cost; **amendment 1** (Colony's output scale and re-excitation, approved and applied) and a proposed second |
| `docs/adr/0005-*.md` | State, event and thread contract: the sample timeline, admission, tie order, note ownership, load and reset, transport |
| `docs/adr/0006-*.md` | Motion: the owner's direction after the first listening, the motion clock and its ratios, drift, the moved scan path, the second probe, the directional spectrum, disturbances, the 13 parameters, state version 2, what was measured |
| `docs/adr/0007-*.md` | FitzHugh–Nagumo and the Brusselator: an offline investigation and a recommendation; nothing adopted |
| `docs/adr/0008-*.md` | After the third listening ("an ordinary synthesizer"): the owner's freeze on parameters, presets and the present readouts, and three offline experiments in which the dynamics are the sound (`cargo xtask dynamics`); nothing adopted |
| `docs/adr/0009-*.md` | The World engine, the direction the owner chose from ADR 0008's fifth round: an excitable medium that pushes, weighs down and damps one body; parameter 140, state version 3, the hook in `Engine`, the ten presets, invariants (a retune never adds energy, the medium's kick and the body are bounded), failure model, accepted limitations (monophonic, a pitch ceiling near 500 Hz at 48 kHz, a key-clocked medium at most five steps per sample, heavy, and heavier on high keys in three worlds), where it differs from the offline renders |
| `docs/USER_GUIDE.md` | User-facing help; update it with every user-visible change |
| `PROGRESS.md` | Current state, last gate run, open gates, owner decisions, next action. Read it first. |
| `docs/verification/` | Evidence: `README.md` (gate table), `acceptance.md`, `hosts-and-validators.md`, `rawdawg.md`, `rawdawg-host-findings.md`, `bench.md`, `bench-world.md`, `world.md`, `mutation.md`, `listening-manifest.md`, `models.md`, `logs/`, `screenshots/` |

Code (Cargo workspace, toolchain pinned in `rust-toolchain.toml`, every dependency pinned with `=`):

| Crate | Role |
|---|---|
| `crates/core` (`mor_core`) | Everything format-independent: parameter schema (`params.rs`); the field (`field/`: `solver.rs` the split substep and envelope check, `seed.rs` SplitMix64 and the initial patches, `injection.rs` the pending transfer, `clock.rs` the sample-counted tick and step credit, `mod.rs` the `Field` with its fault latch); the motion clock (`motion.rs`, ADR 0006); the readouts (`readout/`: `mod.rs` the per-tick measurement and the two-bank ramp, `scan.rs`, `spectrum.rs`, `wavetable.rs` tables and the blend law, `colony.rs` tiles and resonators, `telemetry.rs` the field frame); the shared sine (`trig.rs`); ADSR and smoothing (`envelope.rs`); voices, residuals and note ownership (`voice.rs`); events and MIDI decoding (`midi.rs`); the instrument (`engine.rs`); the World engine (`world.rs`, ADR 0009: the excitable medium and the three bodies, single precision); state and presets (`state.rs`, `presets.rs`: `FACTORY`, the eighteen classic presets, and `WORLD`, one per world); thread transport (`rt.rs`); measurement and offline rendering (`analysis.rs`). `#![forbid(unsafe_code)]`. Acceptance tests `tests/mor01_*` … `mor07_*`, `mor11_*`, `mor12_*`, `mor13_motion.rs` (ADR 0006), `mor14_world.rs` (ADR 0009; a test target's number, not the TDD's host gate MOR-14); `examples/motion.rs` measures how a held note evolves; `tests/common/mod.rs` holds the independent reference (the "oracle"). |
| `crates/editor` (`mor_editor`) | The shared egui editor, the `HostPort` trait the adapters implement, preset files, the field, spectrum and colony views, the embedded window. `tests/mor08_editor.rs` drives it with real pointer and keyboard input through `egui_kittest`. |
| `crates/clap` | The CLAP adapter. `tests/mor09_clap_abi.rs` loads the built library through `clap_entry`; `tests/mor09_clap_gui.rs` embeds the editor in a real X11/Win32 window. |
| `crates/vst3` | The VST3 adapter (processor, controller, view, MIDI mapping). `tests/mor10_vst3_abi.rs`, `tests/mor10_vst3_gui.rs`. |
| `test-support/` | A counting allocator (`alloc_guard.rs`) and a native test host window (`host_window.rs`), included by tests with `#[path]`. |
| `xtask` | `render`, `survey`, `models` (the offline study of two other models, ADR 0007: not part of the plugin), `dynamics` and `excitable` (the offline experiments of ADR 0008: not part of the plugin), `listen`, `bench`, `soak`, `package`, `install`, `abi-smoke` |
| `scripts/` | `release/` (the release workflow's logic as scripts), `check_pins.py` and `check_test_inventory.py` (CI gates), `test_release_scripts.py` (the negative cases of all of these), `mutation_check.py`, `windows_gnu_tests.sh` (the whole suite as Windows executables, from WSL), `rawdawg_journey.py`, `rawdawg_drive.py` |

`PROGRESS.md` says which of these exist and have been exercised. A path listed here that is not
in the tree yet is planned work, not finished work.

## How to work

1. **Orient.** Read `PROGRESS.md`, the relevant part of the TDD and the ADRs, the branch and the
   working tree. Read the actual dependency APIs (in `~/.cargo/registry`) and the actual
   Attractor file you adapt before coding against them.
2. **Plan nontrivial features before implementing them.** A plan entry or an ADR defines the
   **scope**, the **invariants**, the **failure model**, the **accepted limitations** and the
   **verification criteria**. Reviews judge findings against these: a counter-example to an
   invariant or the failure model is a defect; a scenario listed as an accepted limitation is
   not.
3. **Work in small vertical slices** (TDD §14): implement the behaviour in `crates/core`, test
   it on the production engine against the oracle, expose it through the one parameter and state
   implementation, reach it from the editor and both adapters, update the user guide and the
   evidence, then move on. Prove the sound before polishing graphics: render dry WAVs with the
   production engine early and measure them.
4. **Keep the records.** `PROGRESS.md` holds facts only: state, exact commands with exit
   statuses, open gates, blockers and the next action. Update it and `docs/verification/` as you
   go. Record decisions as ADRs.
5. **Do not stop at a plan.** Implement, and continue while time and context allow. Before your
   context runs out, write the exact status and the next concrete action to `PROGRESS.md`.
6. **Ask the owner** only for irreversible or product-level decisions; continue independent work
   meanwhile.

Requirements are not negotiable by implementation convenience:

- Do not silently remove or weaken a requirement, a threshold or a test, hide degraded quality,
  or redefine "done".
- Preserve `Morphogenesis-TDD.md`. To change it, propose an explicit amendment with measured
  evidence (and an ADR when it is a decision); do not rewrite requirements to fit the code.
- **Do not "improve" the solver, a readout or any TDD constant on your own**: the three stages of
  the substep and their order, `dt = ½`, the 64×64 grid, 60 Hz and 16 substeps, the seed mixer
  and patch law, the injection law and key map, `q` and its ¼ saturation, the three paths, the
  256-point tables with cutoffs 1…64 and the blend law, the 0.40/0.48 masks, the shell map and
  the directional weights, Colony's ratios, its 2 ms excitation along the resonator's own phase,
  the 0.2 cap and the `/2` (the last two as the owner amended them, ADR 0004 amendment 1; the
  strike is still `z = a`), the voice gain, the ceiling. A measured shortcoming goes into
  ADR 0003 or 0004 as a proposed amendment for the owner (one is open in ADR 0004: table
  interpolation); the code changes only after the owner approves.

Dependencies:

- crates.io only, pinned exactly in `Cargo.toml` with `Cargo.lock` committed; no Git
  dependencies. After adding or replacing a crate run `cargo deny check licenses sources` and
  regenerate the notices (`cargo about generate about.hbs -o THIRD-PARTY-NOTICES.md`).
- No copyleft or commercially restricted dependency without owner review.

## Engineering rules

Audio path (`Engine::process` and everything it calls, and the adapters' process callbacks):

- No heap allocation **or deallocation**, mutex acquisition (not even `try_lock`), spin-wait,
  blocking, file or network I/O, formatting or logging, thread creation, or panic.
  `mor06_realtime` and the adapters' ABI tests run it under a counting allocator.
- **The engine is a per-sample machine.** For host sample `n`: the events at offset `n` are
  applied, every smoothed control moves one step, the field clock adds 60 (and ticks when it
  reaches the sample rate), then sample `n` is rendered. Output and field never depend on how
  the host partitions blocks (`mor05_timeline`). There is **no latency** in any mode.
- **The field ticks on processed samples only.** 60 ticks per `f_s` samples; a tick carries out
  a scheduled reseed, applies the pending injection, runs `⌊credit⌋ ≤ 16` substeps and measures
  the readouts. No wall clock, tempo, block size, GUI or background thread may move it. Nothing
  is caught up after Freeze, rate 0 or a host pause.
- **The solver is never bent to fit.** Candidate buffers, envelope check, then swap. A refused
  candidate keeps the last good field, latches the fault, pauses evolution and injection until a
  Seed change, a load or a reset. Nothing is clamped back, regenerated or randomized. Extinction
  and settling are not faults.
- **Motion is counted on field ticks** (ADR 0006): eleven phases advance by `Motion Rate · ρ_j / 60` per tick and
  restart from the seed whenever the field is initialized. No wall clock, nothing random, nothing saved. With
  every depth at 0 the solver and the readouts get the parameters themselves, bit for bit: keep that when
  touching `engine.rs::chemistry` or `readout_input`. A circle is never rotated (it would detune the note). The
  ratios, the swings, the cos⁶⁴ lobe and its gain, the warp depth and the pulse spiral are constants of ADR 0006:
  change them only with a new measurement and the owner's word, like the TDD's.
- **Order around the tick is contract** (ADR 0003): a Seed change or a load discards what was
  pending *before* it; notes after it inject into the new field; turning Freeze on discards what
  is pending; a load reseeds even with the same seed. With VST3 a Seed point and a note at one
  offset are "Seed, then note".
- **A rejected call still advances the field clock** for its frames: adapters pass every call
  through `Engine::process`.
- **Admission is all-or-nothing** (4096 events, non-decreasing offsets, none beyond the block;
  an offset equal to the block length is admitted). A zero-frame call is a parameter flush only.
- **No normalization, no fallback.** Readout scales are `1/max(1, ·)`. A flat path or field gives
  exactly silent tables. Do not add a noise source, a hidden carrier or level compensation.
- **Two banks, one ramp.** Never copy or swap a table under a voice, and never reset a phase: a
  tick writes the bank the ramp started from and the roles change when the ramp is complete.
- **One sine, `mor_core::trig::sin_cos_turns`,** serves the Anchor, the Colony rotations, the
  masks, the paths and the injection kernel: pure arithmetic, the same bits everywhere. Do not
  swap it for the library's or add a table without a new measurement.
- **The FFT planner is `FftPlannerScalar`** with scratch allocated at preparation. Do not switch
  to the SIMD planner (the output would depend on the processor) or call a transform that
  allocates.
- Output stays finite and at or below 0.99 for any admitted input; when nothing sounds the
  output is exactly 0.0, whatever the field does.
- Everything is prepared off the audio thread and handed over through `crates/core/src/rt.rs`.
  Never hand a mutex to the audio thread, and never let it drop the last reference to anything.

Notes and ownership (`crates/core/src/voice.rs`, ADR 0005): Attractor's rules, unchanged. 8
voices, 16 residual slots (32-sample fades), a ledger of 4096 logical notes with tombstones;
note-offs are scoped to their dialect, chokes and controllers are not; a full ledger fails
closed. Engine (mode) is latched at note-on; the field is global: an injection outlives its
note's release, steal or choke.

One implementation:

- Parameters, their ranges and text, state and presets, note ownership and the DSP exist once,
  in `crates/core`. The adapters translate protocol events into `mor_core::midi::EventKind`; the
  editor talks to them only through `HostPort`. Audio through the CLAP and VST3 entry points
  must match the engine for the same canonical events (`mor09_*`, `mor10_*`,
  `cargo xtask abi-smoke`).
- State and preset documents are validated as a whole and rejected as a whole (`mor07_state`).
  **A state is a recipe, not a snapshot:** it holds the 41 parameters and nothing of the field, and nothing of a world's medium or body (no motion phase
  either: the motion clock restarts from the seed with the field).
  Do not add field cells, voices or counters to it; a snapshot format would be a separate,
  owner-approved design.
- Every `unsafe` block has a `SAFETY:` comment stating its invariants
  (`undocumented_unsafe_blocks` is denied). The core has none.

Editor:

- Dark only. The field view is drawn from frames the audio thread published (a copy of its own
  `u` and `v` with the tick they were taken at), the scope from real output frames, the meters
  from real engine telemetry. **The editor never runs a simulation**, never animates by GUI
  time, never interpolates a field of its own. Before activation it may show
  `engine::preview_frame`, labelled as a preview.
- Engine is visibly "next note"; engine-specific controls stay visible and say which engine they
  affect; frozen, stopped, fault and low contrast are shown in neutral words; fault, protection
  and gap counters are shown.
- Edits reach the host as begin/set/end gestures, exactly once per gesture; host automation and
  state restores update the editor without feedback loops. Reseed is a gesture on Seed. Opening,
  closing or starving the editor never changes the audio.
- Embedded only (X11 including XWayland, Win32). It needs a working OpenGL driver; without one
  it must refuse to open cleanly and leave audio, parameters and state working (ADR 0002).

## Checks

Run these continuously, and all of them before every commit you push (CI runs the same on Ubuntu
22.04 and Windows 2022):

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --workspace --all-targets --locked --target x86_64-pc-windows-gnu -- -D warnings   # Windows code, checked from Linux (needs a MinGW-w64 linker)
cargo test --workspace --locked --no-fail-fast    # embedding tests need a display; headless Ubuntu: MOR_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked --no-fail-fast
cargo build --workspace --release --locked
cargo deny check licenses sources
cargo xtask package
cargo xtask abi-smoke --package "dist/<package>" --expect-version <workspace version>
python3 scripts/test_release_scripts.py
```

When the change touches them: `python3 scripts/mutation_check.py`, `cargo xtask survey --out
artifacts/survey`, `cargo xtask bench --seconds 10 --out docs/verification/bench.md`, `cargo
xtask soak --minutes 30`, `cargo xtask listen --out artifacts/listening --manifest
docs/verification/listening-manifest.md`, and the validators (`clap-validator`, `pluginval`, the
VST3 SDK validator; commands in `docs/verification/hosts-and-validators.md`).

## Tests and evidence

- Tests exercise real behaviour: the production engine, the real exported entry points loaded
  from the built library, the real editor driven by input events. No hard-coded success, fake
  sample buffers, skipped assertions, or mocks presented as working features.
- The numerical tests use an **independent** reference (`crates/core/tests/common`): its own
  staged split step with modulo indices, an unsplit RK4, a brute-force seed field and injection
  kernel, direct 1-D and 2-D DFTs, direct additive synthesis. Never compare a function with
  itself. Field values are compared bitwise only within one build and process; across long
  horizons and platforms compare statistics and invariants.
- Tests that need a display print `NOT RUN` and return when there is none; with
  `MOR_REQUIRE_DISPLAY` set (CI) a missing display is a failure. Never turn that into a pass.
- **Mutation-check new tests:** break the behaviour on purpose and confirm the test fails, then
  restore it. Add engine mutations to `scripts/mutation_check.py` (TDD §12 names the defects: an
  in-place stencil, a wrong wrap, reversed feed and kill, no transfer, no envelope check, a
  static field, an ignored Seed, injection or Freeze, a per-block clock, no band-limit, a phase
  reset, a wrong 2-D normalization, no damping, a lenient state reader, a lost note-off, a
  skipped ABI or RT gate). A test that survives its mutation is not evidence.
- **Never fabricate evidence.** If the environment cannot run a display, real audio devices,
  Windows, real hosts, validators or listening, run what is available, mark the rest `BLOCKED`
  or `NOT RUN` in `PROGRESS.md` with the command that would run it, and continue with
  independent work. Never present a validator as a host pass, a cross-build as an MSVC pass, a
  software-GL run as a GPU run, a rendered file, a spectrum or a field picture as a listening
  result, or a dry run as a release. Statements about how Morphogenesis sounds are measurements
  or hypotheses until the owner has listened and said so (MOR-15).

## Definition of done

- A **feature** is complete only when it is reachable from the editor and from host automation
  in both formats, behaves as the TDD specifies, handles failures, survives save and reload, and
  its tests and evidence pass.
- A **release gate** is passed only when it was exercised. Blocked gates may allow independent
  later work, but they stay open in `PROGRESS.md`.
- Report what passed, what failed, what was not run and what remains. No vague completion
  percentages, and no TODOs presented as finished functionality. While any mandatory gate is
  open, say plainly that the plugin is not release-ready.

## Git, GitHub and safety

- Preserve user work. Never reset, force-push, rewrite pushed history, or delete user files.
- **Commits:** write the summary as what changed and the body as the why; add the attribution
  trailer your tool requires. Work on a branch, not on `main`.
- **Pushes, tags, releases, repository settings:** not authorized by default in this repository.
  Do not push, open pull requests, push a `v*` tag, run the Release workflow (not even its dry
  run) or change settings unless the owner asked for exactly that. An authorization given for a
  sibling repository does not apply here.
- Never access secrets, publish packages, run elevated commands, or install anything system-wide
  without permission. Do not run downloaded third-party binaries on the owner's machine without
  asking. `cargo xtask install` is run only when the owner asks, or into a scratch directory.

## Known pitfalls

- **`HostPort` implementations only queue.** A host may call straight back into the plugin from
  its own callback (`getState` from `endEdit`); host calls made from the editor's thread belong
  in `HostPort::frame_done`.
- **The instrument is rarely idle.** With the default patch the field evolves whenever the host
  processes, so `Engine::is_idle()` is false in silence and the CLAP adapter returns `CONTINUE`
  with exactly zero output. That is not a tail. It may sleep only when the field is at rest
  (frozen, rate 0 or faulted, nothing pending, readouts settled), nothing sounds and no control
  glides; it must wake for notes and parameter events. VST3 silence flags are set only for
  blocks whose samples were all exactly zero.
- **Idle needs two quiet ticks.** After a geometry change settles, the readouts need the next
  tick to measure it and one more for the ramp; `is_idle()` waits for that (`quiet_ticks`), so a
  host's sleep cannot leave a half-finished crossfade for the next note.
- **Sample rates are whole numbers.** `Engine::new` refuses 44100.5 Hz: the tick clock is integer
  arithmetic against the rate. Do not round the rate for it.
- **Subnormal numbers.** An extinct field decays towards zero for ever; `solver::V_FLOOR` (1e-30)
  ends that, resonators below 1e-30 are zeroed on a tick, parameter values below 1e-30 are zero
  at admission, and smoothers end on the exact target. Keep all four when touching those paths.
- **Float-to-integer casts and `ceil`/`floor` are slow in the inner loop** on baseline x86-64.
  The table read, the bilinear sample and the sine reduce by adding an offset and truncating.
  Measure before "optimizing" the voice loop or the solver (`cargo xtask bench`).
- **Editor edits and state restores race.** Edits carry the restore generation they were made in
  (`EditEvent::epoch`); keep that in mind when touching the edit queue, `load`/`setState` or the
  mailbox. The order rules are in ADR 0005.
- **A factory preset after the VST3 round trip** differs in the last bits of its logarithmic
  parameters; the editor compares settings with a tolerance, not exactly (ported from Attractor
  `9a332ca`).
- **A click that moves is still a click.** egui does not report a click when the pointer moved
  a few points or the press was long; the editor's buttons act on press-and-release over them
  (ported from Attractor's `fix/preset-arrows`).
- **Synthetic input in tests** (XTEST, `mor10_vst3_gui`, `scripts/rawdawg_drive.py`): wait for
  the server's answer after every fake event (`check()` / `XSync`). A release that is still in
  the socket when the connection closes is lost, and the button stays down for every X client
  on the machine until something releases it.
- **Stale plugin binaries in tests.** The ABI and embedding tests load the library that sits
  next to the test executable (`target/<profile>/deps/`). `target/<profile>/` itself is only
  refreshed by `cargo build` and may be stale.
- **WSL (the development machine).** WSL2 with WSLg, no sound card, no `xvfb-run` installed. Its
  D3D12 OpenGL driver crashes intermittently when GL contexts are created and destroyed (in the
  driver, not in the plugin): run GUI tests and `pluginval` there with
  `LIBGL_ALWAYS_SOFTWARE=1`. Windows test executables cross-built for `x86_64-pc-windows-gnu`
  run natively through WSL interop; that is not an MSVC build.
- **A clipped editor on Windows.** When the host's window is smaller than the editor,
  `baseview`'s `WM_PAINT` handler leaves the clipped part invalid and Windows floods the message
  loop with paint requests that starve the frame timer. The editor validates its whole window in
  every frame (`crates/editor/src/window.rs`, `paint`); keep that call.
- **Closing the editor is not synchronous on X11 by itself.** `EditorWindow::close` waits for the
  editor's thread (bounded); an adapter must not change who calls the host for an editor that is
  closing. The race shows on one CPU core: `taskset -c 0` on the embedding tests, which CI runs.
- **The test host's message pump is bounded** (`test-support/host_window.rs`, `PUMP_LIMIT`) and
  the embedding tests run under a watchdog. A wait that cannot time out is a job that hangs for
  its whole timeout.
- **GPU-less Windows machines** (GitHub's runners) offer no usable OpenGL: the editor refuses to
  open there. CI places Mesa's software OpenGL next to the test executables for the embedding
  tests only.
- **GL libraries are pinned on Linux.** After the first editor window, the libraries its GL
  context loaded stay loaded (`RTLD_NODELETE`); unloading them crashes the host on the next
  thread exit.
- **Windows-only lints.** Integer types of the bindings differ per platform, so clippy can pass
  on Linux and fail on Windows: run it for the Windows target too.
- **Exact floats.** `serde_json` needs the `float_roundtrip` feature for state to round-trip
  exactly. Parameters are stored in plain units everywhere; discrete parameters are written as
  integers.
- **Scripts name UTF-8.** Every Python read, write and subprocess names its encoding; a Windows
  runner's default is the ANSI code page.
- **`egui-baseview`** needs its `tracing` feature to compile. `rustfmt.toml` sets a width of 140.
- **A held Colony note is fed only by a field that changes** (ADR 0004, amendment 1): after a
  tick each resonator's level moves towards its region's activity, along its own phase, never
  towards the real axis (that cancels above 500 Hz) and never additively (unbounded). On a
  settled field a note is one strike that decays, by design: do not add a sustain or normalize.
  Colony presets keep a held note alive with a chemistry that never settles, with drift, or with
  disturbances; their average tone is set by Inharmonicity and by where the product is, and
  none of them uses the Anchor (above the low register it would be the sound).
- **rawDAWg** (rechecked at `9c4b8a0` on 2026-12-30, `docs/verification/rawdawg-host-findings.md`): its offline
  export and `--headless-render` leave third-party plugins out; it has no VST3 `IMidiMapping` (no bend or pedal for
  a VST3 instrument, confirmed in the audio); controllers reach CLAP plugins only as MIDI; it reads no plugin output
  events; its `null` audio device is not paced (about forty times real time), which is why the journey gives it a
  recording pseudo-device; it does not pass automation playback to a VST3 edit controller (the sound follows, the
  editor does not); and a click in a CLAP plugin's own window is sometimes missed by its change detection, so a
  save right after it can lack the edit. None of this is worked around in the plugin. It undoes by reloading
  state, and a state load restarts the field from the seed: every host Undo restarts the field, by design. These
  are findings about one revision: recheck the current host before repeating any of them.
