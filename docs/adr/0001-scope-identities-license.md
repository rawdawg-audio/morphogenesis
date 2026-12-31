# ADR 0001 — Scope, boundaries, identities, dependencies and licence

Status: accepted for implementation; identities and licence await owner confirmation · 2026-12-30
Contract: [Morphogenesis-TDD.md](../../Morphogenesis-TDD.md) §1, §2, §13

## Scope

Morphogenesis is an independent polyphonic instrument for Windows x64 and Ubuntu x86_64, to be shipped as CLAP and
VST3. Its one distinctive feature is that the sound is read from a chemical field that is actually simulated: one
64×64 periodic Gray–Scott reaction-diffusion system per plugin instance (ADR 0003), shared by eight voices and
disturbed by every note-on. It is played through three readouts of that one field (ADR 0004): **Scan** (a closed
path through the field is the waveform), **Spectrum** (the field's radial spatial power spectrum is the harmonic
spectrum) and **Colony** (sixteen regions ring sixteen damped resonators).

Not in 0.1, and not to be added behind flags (TDD §1): further chemical species or models, arbitrary PDE scripting,
infinite or variable grids, a field per voice, connected-component tracking, GPU or worker-thread solvers,
self-generation without notes, tempo sync, a sequencer, MIDI output, external assets, effects, filters or reverb,
microtonal tuning, MPE and per-note expression, AU/AAX/VST2/LV2, macOS, a standalone application.

## Boundaries with the reference repositories

| Repository | Role here | State when read (`git rev-parse HEAD` in the local checkout, 2026-12-30) |
|---|---|---|
| Attractor, `rawdawg-audio/attractor` | **Primary template**: repository structure, core boundaries, note ledger, event buffer, transport, adapters, editor embedding, tools, scripts, CI and release | `837240df95eedf9ef5ba53c5c4aba1e7eb9fc9af`, branch `main`, clean working tree when the files were copied (02:50). Later the same day the checkout was on `fix/preset-arrows` with uncommitted owner edits; read and left alone |
| Mandelbrot, `rawdawg-audio/mandelbrot` | The instrument Attractor was adapted from; read for comparison | `039e02af8579c18e4e616513c8c4cdb680c20ad9`, branch `impl/mandelbrot-v0.1`, clean |
| Event Horizon, `rawdawg-audio/event-horizon` | Sibling effect: FFT crate choice, convention and routing reference | `f45c0a21eaa9ae2613f03777c1ddf92bba8ab62f`, branch `main`, clean |
| Mutation, `rawdawg-audio/mutation` | Sibling effect: FFT crate choice, class-ID uniqueness check | `086e0d1c89ce40e57ca95338266f08ae66f39427`, branch `progress-after-merge`, clean |
| rawDAWg, `rawdawg-audio/rawDAWg` | Reference **host** only | `9c4b8a0ac9bbe246a189d7b4a10bde9e436162a0`, branch `fix/lost-recordings`, clean |

None was modified, committed to or built into Morphogenesis. Nothing in this repository links to, vendors or depends
on any of them; no rawDAWg ID, project format or private protocol is used; the plugin has no host-specific code
path. The rawDAWg revision that is actually run for the host journey is recorded with that evidence
(`docs/verification/rawdawg.md`), because the checkout moves.

**No rawDAWg code was copied.** **Adapted from Attractor** at the commit above (same owner, same licence, authorized
by the task). The list is kept current as files are adapted:

| Here | From Attractor | What was kept, what changed |
|---|---|---|
| `rust-toolchain.toml`, `rustfmt.toml`, `deny.toml`, `about.toml`, `about.hbs`, `.cargo/config.toml`, `.gitignore`, workspace lints and profiles in `Cargo.toml`, `CODE_OF_CONDUCT.md` | same files | verbatim policy; product name; `rustfft` added to the workspace dependencies |
| `test-support/alloc_guard.rs`, `test-support/host_window.rs` | same files | the counting allocator and the native test window with its bounded message pump; environment variable renamed to `MOR_REQUIRE_DISPLAY` |
| `crates/core/src/midi.rs` | `midi.rs` | verbatim: event model, MIDI 1.0 decoding, the bounded buffer and its allocation-free ranked sort (parameter names in its tests) |
| `crates/core/src/envelope.rs` | `envelope.rs` | the ADSR verbatim (it runs at the host rate here); the smoother's last step is the TDD's `1e-8·max(1, range)` |
| `crates/core/src/voice.rs` | `voice.rs` | the ledger with tombstones, FIFO release per dialect, residual pool, note-end queue, pedals, choke and panic verbatim; the voice itself (phase, latched engine, table blend, resonators) is new; there is no per-voice solver and no fault fade length |
| `crates/core/src/engine.rs` | `engine.rs` | call admission, the event loop, zero-frame flush, the soft ceiling, meter and scope staging; everything about the field, its clock, the readouts, the smoother array, reseed and restore rules is new |
| `crates/core/src/params.rs` | `params.rs` | the descriptor machinery (mapping, sanitizing, text, `ParamValues`); the 27-row table, units, scopes and groups are new |
| `crates/core/src/state.rs` | `state.rs` | verbatim apart from document kinds and the extension |
| `crates/core/src/rt.rs` | `rt.rs` | `SharedParams`, `EditQueue`, `EditBacklog`, `RestoreMailbox`, `SharedMeter`, `SpscRing` and the generation rules verbatim; the meter words and the field-frame ring (`FrameRing`, `Telemetry`) are new |
| `crates/core/src/analysis.rs` | `analysis.rs` | verbatim (timeline renderer, FFT measurement, A-weighting) |
| `crates/editor/src/{lib,port,window,library,theme}.rs` | same files | the `HostPort` contract, the embedded window with its paint-flood and close-race fixes, preset files; the UI and views are new (the field view replaces the trajectory view) |
| `crates/clap`, `crates/vst3` (sources and ABI/embedding tests) | same crates | structure, ownership and thread rules, event translation, note-end handling, state path; latency, tail, sleep rule, parameters and telemetry are this instrument's |
| `xtask/` | same crate | command structure, WAV writer, packaging, install, ABI smoke; scenarios, survey, reports rewritten |
| `scripts/` (`check_pins.py`, `check_test_inventory.py`, `test_release_scripts.py`, `mutation_check.py`, `windows_gnu_tests.sh`, `release/*`, `rawdawg_*.py`) | same files | logic verbatim; names, test-target lists, mutants and expectations for this workspace |
| `.github/` (workflows, Dependabot, issue and pull-request templates), `CONTRIBUTING.md`, `SECURITY.md`, `CODEOWNERS`, `AGENTS.md`, `CLAUDE.md`, the layout of `docs/` | same files | structure and policy text, rewritten for this product |

Attractor's own ADR 0001 records what it had adapted from Mandelbrot, and Mandelbrot's what it had adapted from Event
Horizon; that provenance carries over. **Fixes made in Attractor after that commit** are ported, not inherited as
bugs: `9a332ca` (a factory preset is recognised after the VST3 round trip), `eba8936` (a pending Overwrite question
is withdrawn when the sound is replaced), `0d52b8d` (a failed forced install keeps the installed plugins), `c320d8b`
(release-action pin), and `e3cc681` (preset arrows always step to the neighbour; buttons act on press and release),
which the owner committed on `fix/preset-arrows` while this work was in progress. The core acceptance suites
`mor05`…`mor07` and `mor12` are adapted from Attractor's `at04`…`at07` and `at12` as they stood at `e3cc681`.

The field, its solver, seed, injection and clock, the three readouts, the table oscillator, the trig kernel, the
parameter schema, the presets and every acceptance test are new.

## Workspace

| Crate | Role | May depend on |
|---|---|---|
| `crates/core` (`mor_core`) | field, readouts, voices, note ownership, parameter schema, state/preset format, lock-free transport, analysis | `serde`, `serde_json`, `rustfft` — no host SDK, UI or platform code; `#![forbid(unsafe_code)]` |
| `crates/editor` (`mor_editor`) | the one editor: egui UI, `HostPort`, preset files, field/spectrum/colony views, child-window embedding | core, `egui`, `egui-baseview`, `baseview`, `raw-window-handle` |
| `crates/clap` | CLAP entry/factory and extensions | core, editor, `clack-plugin`, `clack-extensions` |
| `crates/vst3` | VST3 factory, processor, controller, view | core, editor, `vst3` |
| `xtask` | render, survey, listening set, bench, soak, package, install, ABI smoke | core, the vst3 crate (for class IDs), `clack-host`, `vst3`, `libloading`, `hound`, `sha2` |

One core, one editor, two thin adapters. No plugin framework is written or adopted.

## Stable identities (immutable once released)

| Item | Value |
|---|---|
| Product name | `Morphogenesis` |
| Vendor | `leo-aa88` |
| CLAP ID | `com.leo-aa88.morphogenesis` |
| CLAP features | `instrument`, `synthesizer`, `stereo` (not `audio-effect`) |
| VST3 processor class ID | `29DADC96D6A74DADAFBB299077E6F839` |
| VST3 controller class ID | `9A3AD32F71CC4D95A2309DB152DEE1E7` |
| VST3 sub-categories | `Instrument\|Synth` |
| Parameter IDs / keys | 100–126, the table below, and 127–139, appended by ADR 0006 and listed there (append-only; pinned by `params::tests::stable_schema_snapshot`) |
| VST3 MIDI-controller parameter IDs | `1000 + 5·channel + k`, channel 0–15, k: 0 pitch bend, 1 sustain (CC64), 2 all sound off (CC120), 3 reset controllers (CC121), 4 all notes off (CC123); 1000…1079. Hidden, not automatable, never serialized (Attractor's scheme, kept) |
| State document | kind `morphogenesis-state`, version 2 (version 1, the first 27 parameters, is still read: ADR 0006), the same bytes for CLAP and both VST3 streams |
| Preset document | kind `morphogenesis-preset`, version 2 (version 1 still read), extension `.morphogenesispreset` |
| Bundles and packages | `Morphogenesis.clap`, `Morphogenesis.vst3`, `morphogenesis-<version>-<linux\|windows>-x86_64` |
| Latency | 0 frames in both formats |

| ID | Key | ID | Key | ID | Key |
|---:|---|---:|---|---:|---|
| 100 | `mode` | 109 | `inject_radius` | 118 | `colony_decay` |
| 101 | `feed` | 110 | `field_blend` | 119 | `colony_inharm` |
| 102 | `kill` | 111 | `scan_path` | 120 | `colony_excite` |
| 103 | `diffusion_u` | 112 | `scan_x` | 121 | `attack_ms` |
| 104 | `diffusion_ratio` | 113 | `scan_y` | 122 | `decay_ms` |
| 105 | `evolution` | 114 | `scan_radius` | 123 | `sustain` |
| 106 | `freeze` | 115 | `width` | 124 | `release_ms` |
| 107 | `seed` | 116 | `anchor` | 125 | `velocity` |
| 108 | `injection` | 117 | `spectral_tilt` | 126 | `output_db` |

Ranges, defaults, mappings and behaviour are TDD §7 and are implemented once, in `crates/core/src/params.rs`.

**VST3 class IDs.** Both were generated with a random (version 4) UUID generator on 2026-12-30. The canonical form
is the 32 hexadecimal digits above, read as four big-endian 32-bit words, exactly as Steinberg's `INLINE_UID` takes
them:

* processor `uid(0x29DADC96, 0xD6A74DAD, 0xAFBB2990, 0x77E6F839)`
* controller `uid(0x9A3AD32F, 0x71CC4D95, 0xA2309DB1, 0x52DEE1E7)`

**Uniqueness.** On 2026-12-30 a case-insensitive `grep -r` over the local checkouts of Attractor, Mandelbrot, Event
Horizon, Mutation and rawDAWg (build and `.git` directories excluded) found **no** occurrence of any of the eight
32-bit words, of `com.leo-aa88.morphogenesis`, or of `morphogenesis-state`. The siblings' class IDs are different
values (Attractor `1CD9111E…` / `2697D44A…`, Mandelbrot `7F68D91F…` / `27C5C640…`, Event Horizon `00414361…` /
`637F70B6…`; Mutation's are in its core crate); the VST3 ABI test pins that. Parameter IDs are scoped to a plugin, so
sharing the ranges 100… and 1000… with the siblings is not a collision.

**Owner confirmation needed before the first public release** (all implemented exactly as the TDD proposes):

1. Vendor `leo-aa88` and CLAP ID `com.leo-aa88.morphogenesis`.
2. The two VST3 class IDs above.
3. The licence expression (below).
4. Signing and the legal publisher identity. Packages are unsigned and say so.

## Dependencies (pinned in `Cargo.toml`, locked in `Cargo.lock`; all from crates.io, no Git dependencies)

The pins are Attractor's, so the instruments are tested with the same bindings; one crate is added.

| Crate | Version | Why | Licence |
|---|---|---|---|
| `serde`, `serde_json` (`float_roundtrip`) | 1.0.230 / 1.0.157 | state and preset documents | MIT OR Apache-2.0 |
| **`rustfft`** (default features off: the scalar algorithms only) with `num-complex`, `num-traits`, `num-integer`, `primal-check`, `strength_reduce`, `transpose` | 6.4.1 | the complex FFTs of the readouts: 64 points for the rows and columns of the 2-D transform, 256 points forward and inverse for the tables; `process_with_scratch` with buffers allocated at preparation | MIT OR Apache-2.0 |
| `hound` | 3.5.1 | WAV files (tools only) | Apache-2.0 |
| `clack-plugin`, `clack-extensions` (+ `clack-common`, `clap-sys`) | 0.2.0 | safe CLAP bindings | MIT OR Apache-2.0 |
| `vst3` (+ `com-scrape-types`) | 0.3.0 | VST3 bindings generated from the MIT-licensed VST 3.8 SDK | MIT OR Apache-2.0 |
| `baseview` | 0.4.2 | child window in a host parent (Win32, X11), GL context | MIT OR Apache-2.0 |
| `egui`, `egui-baseview`, `egui_glow`, `raw-window-handle` | 0.37.0 / 0.9.0 / — / 0.6.2 | immediate-mode UI and its baseview backend | MIT OR Apache-2.0 |
| `egui_kittest`, `x11rb`, `windows-sys`, `libloading`, `clack-host`, `sha2` | 0.37.0 / 0.14.0 / 0.101.0 / 0.9.1 / 0.2.0 / 0.11.3 | tests and tools only | permissive; confirmed by `cargo deny` |

**Why `rustfft` and not `realfft`** (which Event Horizon and Mutation use and the TDD names first): the 2-D transform
needs complex-to-complex transforms of the rows' output, which `realfft` does not offer; it is itself a wrapper
around `rustfft` 6.4.1, so this is the same vetted code with one crate fewer. **Why the scalar planner:**
`FftPlannerScalar` runs the same arithmetic on every processor, where the default planner picks AVX or SSE at run
time; the transforms are tiny (a tick costs about 0.25 ms in all, mostly the solver), so nothing is lost and the
output does not depend on the machine's vector extensions.

Toolchain: Rust 1.99.0 (`rust-toolchain.toml`), verified installed (`rustc 1.99.0 (b940084d7 2026-09-28)`), with the
`x86_64-pc-windows-gnu` and `x86_64-pc-windows-msvc` targets. Licences are verified for this workspace by `cargo deny
check licenses sources` against `deny.toml`, and `THIRD-PARTY-NOTICES.md` is generated with `cargo about`
(`docs/verification/logs/license-audit.txt`). API facts are taken from the pinned crate sources, not from memory.

## Licence

`LICENSE` is the GNU AGPL v3 text, byte-identical to Attractor's, Mandelbrot's, Event Horizon's and Mutation's (`cmp`
verified on 2026-12-30). The crates declare `AGPL-3.0-or-later`, as the TDD proposes. All dependencies above are
permissive and compatible with distributing the plugin under the AGPL. **Owner decision still open:** "or later"
versus "only" (rawDAWg uses `AGPL-3.0-only`).

## Mathematical references

The Gray–Scott model and the parameter region with spots, stripes and moving structures: J. E. Pearson, [Complex
Patterns in a Simple System](https://arxiv.org/abs/patt-sol/9304003) (1993); the [MIT CSAIL Gray–Scott
pages](https://groups.csail.mit.edu/mac/projects/amorphous/GrayScott/); the example `Du = 0.16`, `Dv = 0.08` as in
[Information geometric analysis of phase transitions in complex patterns: the case of the Gray–Scott
reaction–diffusion model](https://iopscience.iop.org/article/10.1088/1742-5468/2016/04/043301). Scanned synthesis as a
principle (a slowly evolving state read around a closed path): the [Csound
manual](https://csound.com/docs/manual/SiggenScanTop.html). SplitMix64 is the mixer of Steele, Lea and Flood (2014).
The split integrator, the injection law, the three readouts, the user ranges and every constant are this project's
design choices (ADR 0003, 0004), not results claimed by those references, and the model is used musically: nothing
here claims real chemistry in seconds.

## Threads

* Audio thread: owns the `Engine`, and with it the field. No allocation, deallocation, locks, I/O, logging or
  panics on its path.
* Host main/UI thread: parameter queries, state, editor window ownership.
* Editor UI thread: the host UI thread on Windows; on X11 `baseview` services the child window's own X connection
  on a plugin-owned thread. Host callbacks the editor needs are marshalled back to the host main thread.

Transport between them is `crates/core/src/rt.rs`; the contract is ADR 0005.
