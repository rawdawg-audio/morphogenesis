# Morphogenesis — progress

Facts only: state, exact commands with exit statuses, open gates, blockers, next action. **Read this first.**
The plugin is **build-ready and not release-ready**: mandatory gates are open (see "Open gates").

All work is on the local branch `impl/morphogenesis-v0.1`, branched from `main` at `81a75e4`. **Nothing has been
pushed; there is no pull request, tag or release; no workflow has run.** Development machine: 12th Gen Intel Core
i7-12650H, WSL2 (Linux 5.15.167.4-microsoft-standard-WSL2) on Windows 11, Rust 1.99.0, WSLg display (`DISPLAY=:0`,
software OpenGL), no sound card, shared with other workloads. Everything below was run on 2026-12-30.

## Reference revisions (read-only, unmodified)

| Repository | Revision |
|---|---|
| `rawdawg-audio/attractor` | `837240df95eedf9ef5ba53c5c4aba1e7eb9fc9af` (`main`) when the infrastructure was copied; later the same day the owner's checkout was on `fix/preset-arrows` (`9a332ca`, then `e3cc681`) with work in progress, read and left alone. Fixes `9a332ca`, `eba8936`, `0d52b8d`, `c320d8b` and `e3cc681` are ported (ADR 0001) |
| `rawdawg-audio/mandelbrot` | `039e02af8579c18e4e616513c8c4cdb680c20ad9` (branch `impl/mandelbrot-v0.1`) |
| `rawdawg-audio/event-horizon` | `f45c0a21eaa9ae2613f03777c1ddf92bba8ab62f` (`main`) |
| `rawdawg-audio/mutation` | `086e0d1c89ce40e57ca95338266f08ae66f39427` (branch `progress-after-merge`) |
| `rawdawg-audio/rawDAWg` | `9c4b8a0ac9bbe246a189d7b4a10bde9e436162a0` (branch `fix/lost-recordings`); the revision actually run is in `docs/verification/rawdawg.md` |

## State by slice (TDD §14)

| # | Slice | State |
|---|---|---|
| 1 | Baseline, ADRs 0001–0005, plan, CI and release files, scripts | done; the workflows have never run |
| 2 | MOR-01 field and oracle, survey | done |
| 3 | MOR-02 clock and injection, MOR-03/04 Scan and the table oscillator | done; first dry renders and measurements |
| 4 | Spectrum and Colony | done; two measured shortcomings recorded as proposed amendments (ADR 0004) |
| 5 | MOR-05/06/07 voices, events, real time, state; presets; benchmark | done |
| 6 | MOR-09/10 adapters, packages | done on Linux and Windows (gnu build); MSVC and validators not run |
| 7 | MOR-08 editor, MOR-11 presets | done; seven real screenshots; 238-file listening set |
| 8 | MOR-12/13/14 | resilience tests, 30-minute soak (core and both packaged ABIs), mutation check, packages, ABI smoke, licence audit, Windows (gnu) run, a local release replay and the rawDAWg journey (both formats, Linux) done |
| 9 | MOR-15 owner listening | first listening 2026-12-30: **fail** (static, similar presets); motion added in answer (ADR 0006), not yet heard |

The gate table is `docs/verification/README.md`; measured numbers are in `docs/verification/acceptance.md` and the
ADRs.

## Last gate runs (2026-12-30, this machine)

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` (and `--target x86_64-pc-windows-gnu`) | 0 | clean |
| `cargo test --workspace --locked --no-fail-fast` with `MOR_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1` | 0 | **340 passed, 0 failed** in 20 targets (`docs/verification/logs/cargo-test-linux.txt`); `python3 scripts/check_test_inventory.py` on that log: exit 0 |
| `MOR_REQUIRE_DISPLAY=1 xvfb-run -a cargo test …` | not run | `xvfb-run` is not installed; the WSLg display was used |
| `scripts/windows_gnu_tests.sh` | 0 | 339 passed in 21 Windows (gnu build) executables, the two embedding tests in real Win32 windows (`logs/cargo-test-windows-gnu.txt`). Not MSVC |
| `cargo build --workspace --release --locked` | 0 | |
| `cargo xtask survey --out artifacts/survey` | 0 | 3048 cases, 0 solver faults, 43 pictures |
| `cargo xtask render --preset "Bioluminescence" --input chord --seconds 15 --out artifacts/bloom.wav` | 0 | peak 0.5269, no protection, no fault; the same SHA-256 (`bb65a863…6711a`) in two separate runs |
| `cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md` | 0 | 238 WAVs and 238 field pictures for 18 presets, the default patch and 3 diagnostics; no violation |
| `cargo xtask bench --seconds 10 --target-minutes 10 --package dist/morphogenesis-0.1.0-linux-x86_64 --out docs/verification/bench.md` | 0 | TDD §14 case, 10 minutes of audio: p99 / p99.9 / max = core 0.435 / 0.597 / 1.454 ms, CLAP 0.432 / 0.617 / 1.714 ms, VST3 0.481 / 0.748 / 1.474 ms; 0 of 112 500 blocks over 5.333 ms. Shared machine, load 5 falling to 2: an indication, not the dedicated-hardware evidence the TDD asks for |
| `cargo xtask soak --minutes 30 --package dist/morphogenesis-0.1.0-linux-x86_64 --log docs/verification/logs/soak.txt` | 0 | core 1 774 544 648 frames; CLAP 435 593 175 and VST3 442 498 318 frames bit-identical to the reference engine; 0 faults, 0 rejected calls; resident set −796 KiB after warm-up |
| `cargo xtask package` (and `--target x86_64-pc-windows-gnu`) | 0 | packages below |
| `cargo xtask abi-smoke --package dist/morphogenesis-0.1.0-linux-x86_64 --expect-version 0.1.0` | 0 | passed; with `--expect-version 9.9.9`: exit 3 |
| `xtask.exe abi-smoke --package dist/morphogenesis-0.1.0-windows-x86_64 --expect-version 0.1.0` (on Windows, gnu build) | 0 | passed |
| `cargo xtask install` into scratch folders | 0 / 1 as expected | install, refusal without `--force`, replacement, rollback of a failed forced install, refusal of a tampered package |
| `python3 scripts/test_release_scripts.py --package` | 0 | 54 tests (51 without the package); also under `LC_ALL=C PYTHONUTF8=0 PYTHONCOERCECLOCALE=0` |
| `cargo deny --offline check licenses sources` | 0 | "licenses ok, sources ok" (`logs/license-audit.txt`); notices regenerated with `cargo about` |
| Release steps replayed in a clean clone | 0 | 0.1.1 resolved, the CI check refuses (no run for the commit), stamped, packaged, archived, smoke-tested; no tag, no push (`logs/release-dry-run-local.txt`). **Not the workflow** |
| `python3 scripts/mutation_check.py --jobs 6 --offline --out docs/verification/mutation.md` (in six private copies) | 1 | 303 mutants on the final tree: 301 killed, 1 invalid under load and KILLED when re-run alone, **1 survives and is unreachable** (`state-non-finite`). The first run had found six test gaps, all closed (`docs/verification/mutation.md`) |

## Local packages (unsigned, not released; `dist/` is not committed)

Built from commit `0016694` (which differs from the code that was soaked, benchmarked, run on Windows and
mutation-checked only by where the editor draws its message line; the whole suite and both ABI smoke tests were
re-run on it):

```
dist/morphogenesis-0.1.0-linux-x86_64
4c41c20a7b7a8774080ac960b3c0282699e6cb4a46154497ccb753480b5780be  Morphogenesis.clap
9b991c22cfb3d569355dcc278667be3386f35b6a61308df37a8ec79aea087be7  Morphogenesis.vst3/Contents/x86_64-linux/Morphogenesis.so
54e42219c56dda6e34e722457a69d1a0412feba302261746a05be45d7c8847b2  INSTALL.txt
8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef  LICENSE
80dc55eba9ba7ee4fb58c96f6f25c6c0ce1979045823cd03ca6066e9e3255bc3  THIRD-PARTY-NOTICES.md

dist/morphogenesis-0.1.0-windows-x86_64   (Windows gnu build, not MSVC)
0905763319f1a65262ae921314979361a069c8d12ff8470c6dd9a6662072d066  Morphogenesis.clap
473abc4b8b2a50188bb4a982826fba8f1dd041f3496738e03004168a30c38168  Morphogenesis.vst3/Contents/x86_64-win/Morphogenesis.vst3
(INSTALL.txt, LICENSE, THIRD-PARTY-NOTICES.md alongside)
```

Build, install into a scratch folder, play, route:

```bash
cargo xtask package
```
```bash
cargo xtask install --from dist/morphogenesis-0.1.0-linux-x86_64 --clap-dir /tmp/mor/clap --vst3-dir /tmp/mor/vst3
```

Without `--clap-dir`/`--vst3-dir` it installs to `~/.clap` and `~/.vst3` (only when the owner wants that). In a
host: an instrument track with Morphogenesis; any effect after it (Mutation, Event Horizon) is an ordinary insert.

## Open gates (the plugin is not release-ready while any of these is open)

| Gate | Status |
|---|---|
| MOR-15 listening; the listening parts of MOR-04 and MOR-11 | **NOT RUN.** Nobody has heard Morphogenesis. `cargo xtask listen --out artifacts/listening` writes the files; the checklist is at the end of `docs/verification/listening-manifest.md` |
| MOR-06 timing on dedicated hardware | NOT RUN: only shared-machine indications exist (they are inside the target) |
| MOR-09 / MOR-10 validators | NOT RUN: `clap-validator`, `pluginval`, Steinberg `validator` are not on the machine; running downloaded binaries needs the owner's approval. Commands in `docs/verification/hosts-and-validators.md` |
| MOR-13 Windows MSVC, Ubuntu under Xvfb, CI and Release workflows, signing | **NOT RUN**: nothing is pushed, so CI has never built this repository. The workflows are checked statically and their script logic by 54 tests |
| MOR-14 | PARTIAL: rawDAWg `9c4b8a0` (unmodified, isolated, built in a scratch clone) ran the journey in both formats, 48 of 48 script checks each (`docs/verification/rawdawg.md`). BLOCKED by the host: VST3 pedal and bend, the VST3 editor following automation, offline export. NOT RUN: Scan and Colony inside the host, rawDAWg on Windows, any other host. Nothing was heard |

## Known defects, shortcomings and risks

* **Colony is weak, and close to inaudible on a newly seeded field** (ADR 0004, amendment 1, with measurements).
  The code follows the TDD's constants. On a field that has grown for a few seconds a strike is 18–23 dB stronger,
  and still about 25 dB below Scan and Spectrum at the same Output. Three options are proposed; the owner decides.
* **Table-interpolation aliases** up to −35 dB on the brightest Scan readout found, −50 dB and better typically (ADR
  0004, amendment 2). The TDD prefers linear interpolation of 256-point tables; larger tables or cubic
  interpolation are proposed.
* **The presets have not been heard.** Their chemistry comes from the survey and their levels from measurement.
  Spore Bells and Crumbling Shell deliberately use a regime that floods the field evenly (a uniform field is an
  even bell in Colony and "low contrast" in the editor).
* **A floor on the product concentration** (`v < 1e-30` becomes 0) was added to the solver: without it an extinct
  field spends seconds in subnormal arithmetic on the audio thread (ADR 0003). It is the one line of the substep
  that is not in the TDD's formulas.
* **CLAP `NOTE_END` for notes without an ID** follows the header's "one voice per port, channel and key" and so
  differs from Attractor (ADR 0005). The header text was read from the upstream repository at tag 1.2.2 as text
  (nothing executed); it is not vendored here.
* **Stepped parameters round** a fractional host value (TDD §7); CLAP's header describes truncation (ADR 0005).
* The benchmark depends on what else runs on this machine: with six build jobs running, the packaged adapters
  showed p99.9 of 3.4–3.9 ms and two missed blocks; on the quiet machine none.
* A CLAP host sees `SLEEP` only about 0.75 s after the last smoothed-parameter change (the glide's exact arrival),
  and never while the field evolves.
* The Release workflow has never executed anywhere.
* **Fixed after the host journey (`0016694`):** the editor's message line ("The host restored a state", Panic,
  preset errors) was cut off by the window's lower edge at the default size. It is now in the header. The journey
  was not re-run with the fixed build; the embedding tests, the editor tests and the ABI smoke tests were.
* **In rawDAWg** (host findings, not worked around): every host Undo or Redo restarts the field, because the host
  undoes by reloading state and a state is a recipe; a click in the CLAP editor is sometimes not noticed by the
  host before a save; the VST3 editor does not follow automation playback; no bend or pedal for the VST3 build; no
  offline export of third-party instruments.
* **What the journey touched outside its scratch directory:** nothing on disk (before/after snapshots of the
  owner's rawDAWg profile, `~/.clap`, `~/.vst3` and all five sibling checkouts are byte-identical). While working
  out a paced audio device it opened WSLg's `pulse` device (which leads to the Windows loudspeakers) for 27
  one-second streams and 3 sessions, each multiplied by zero first (measured peak 0.0): silent, but the device was
  opened. The recorded journey does not use it.

## Owner decisions needed

1. **Colony** (ADR 0004, amendment 1): accept as is, or approve any of (a) output scale ½ instead of ⅛, (b) strike
   on √activity, (c) re-excitation along the resonator's phase. Asked twice; the owner has not answered. With
   motion in, Colony is the one engine that still does not evolve audibly: its six presets are the open part of
   the owner's complaint.
2. **Table interpolation** (ADR 0004, amendment 2): accept −35 dB worst case, or approve larger tables or cubic
   interpolation.
3. Vendor `leo-aa88`, CLAP ID `com.leo-aa88.morphogenesis`, the two VST3 class IDs (ADR 0001), licence expression
   `AGPL-3.0-or-later`, signing and publisher identity.
4. Whether to push the branch (which starts CI: the only way to get MSVC and Xvfb evidence), and whether validators
   may be downloaded and run.
5. The CLAP `NOTE_END` rule for notes without IDs (ADR 0005): keep the header's rule, or Attractor's.
6. Listening (MOR-15).
7. The development environment printed "AI Notice file not found in project root … projects using AI-generated
   code should include an AI_NOTICE.md file". No such file was created: whether this repository should carry one
   is the owner's call.

## After the first listening (2026-12-30): motion, ADR 0006 and ADR 0007

The owner listened to the presets of `9b6f841` and found most of them **static and similar in tone**: the first
MOR-15 result, a fail. Measurements agreed (ADR 0006, "Why"). The owner directed six changes and an acceptance
test. All of it is local on `impl/morphogenesis-v0.1`; nothing is pushed.

| Item | State |
|---|---|
| ADR 0006: the motion clock, 13 parameters (127…139), state and preset version 2 with a strict version 1 reader | done |
| Drifting Feed/Kill/Diffusion; scan path that wanders, turns, breathes and bends; second probe; directional spectrum (cos⁶⁴ lobe); disturbances from held notes | done in `crates/core`; reachable from the editor and from host automation in both formats |
| Defaults are the old instrument | `cargo xtask render --preset "Bioluminescence" --input chord --seconds 15` had sha256 `bb65a863…6711a` before the presets were retuned, with the new code: identical. `mor13_motion::defaults_are_the_instrument_before_motion` |
| `mor13_motion` (12 tests against formulas written out in the test) | pass |
| 60-second acceptance test, loudness-matched near-duplicates (`analysis::evolution`, `mor11_factory`, 10 tests) | pass for the 12 Scan and Spectrum presets; **Colony is pinned as still faint** (below −60 dB(A) field-only on a held note) |
| Mutations | 21 new, 7 repaired: all killed with `--only` runs. The full report `docs/verification/mutation.md` is still the 303-mutant run of `e72305e`: **rerun `python3 scripts/mutation_check.py --jobs 6 --out docs/verification/mutation.md`** |
| Editor | 40 controls; readout picture under the field; 1100×840; overlay of the moved path and of the second probe from the published frame (`mor08_editor`); 7 new screenshots |
| ADR 0007: FitzHugh–Nagumo and Brusselator, offline (`cargo xtask models`, `docs/verification/models.md`) | done; nothing adopted |
| Listening set (`docs/verification/listening-manifest.md`, 238 files) and 18 one-minute held notes in `artifacts/held/` | regenerated with the new presets |
| rawDAWg journey | **NOT RERUN** since motion (its script loads a version 1 state, which the plugin still reads) |

Commands on `6c42201` (2026-12-30, this machine; from the benchmark on, another project's jobs kept the load
average at 12–21, so timings are inconclusive):

| Command | Exit | Result |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | 0 | |
| the same with `--target x86_64-pc-windows-gnu` | 0 | |
| `MOR_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --offline --no-fail-fast` | 0 | 358 passed, 0 failed, 21 test targets (`docs/verification/logs/cargo-test-linux.txt`); `scripts/check_test_inventory.py` exit 0 |
| `cargo build --workspace --release --locked --offline` | 0 | |
| `cargo deny --offline check licenses sources` | 0 | licenses ok, sources ok |
| `cargo xtask package` and `cargo xtask abi-smoke --package dist/morphogenesis-0.1.0-linux-x86_64 --expect-version 0.1.0` | 0 | ABI smoke test passed |
| `cargo xtask package --target x86_64-pc-windows-gnu` | 0 | the Windows package's ABI smoke test was **not rerun** (it needs the Windows build of `xtask`) |
| `python3 scripts/test_release_scripts.py` | 0 | 51 tests |
| `python3 scripts/mutation_check.py --check` | 0 | 324 mutations, all patterns found exactly once |
| `cargo xtask bench --seconds 10 --package dist/morphogenesis-0.1.0-linux-x86_64 --target-minutes 10 --out docs/verification/bench.md` | 0 | TDD case: core p99 0.573 ms, p99.9 0.791 ms, CLAP p99 0.563 ms, 0 of 112 500 blocks over 5.333 ms (higher than the 0.435 / 0.597 ms recorded before motion; measured under that load, so whether motion's bookkeeping costs anything at the defaults is **not established**: rerun on a quiet machine); every motion control at full depth: tick p50 0.565 ms, p99 0.98 ms |
| `cargo xtask models --out artifacts/models` | 0 | 87 runs in 29 s |
| `bash scripts/windows_gnu_tests.sh` | 0 | 357 passed, 0 failed, 21 test targets as Windows (gnu build) executables (`docs/verification/logs/cargo-test-windows-gnu.txt`); not MSVC. A first run exited 1: the soak's own test failed (its fault drill did not expect a held note to inject during it; the drill was fixed in `6c42201`, the engine is unchanged) and `mor10_vst3_gui` exited 29 without output once, then passed three times alone and in this rerun; cause not established, the machine was under load 15–20 from another project's jobs |
| `cargo xtask soak --minutes 30 --package dist/morphogenesis-0.1.0-linux-x86_64` | 0 | with motion in random patches: two core runners 2 046 852 002 frames, CLAP 513 871 242 and VST3 512 577 465 frames bit-identical to the reference engine, 0 faults, 0 rejected calls, resident set −1372 KiB after warm-up (`docs/verification/logs/soak.txt`) |

What the motion work did **not** fix: Colony's level (ADR 0004, amendment 1, the owner's decision); the average
tone of two presets is about as close as before; a new instance plays the default patch with motion off; deep
Scan motion bends partials (ADR 0006, invariant 6).

The exploration tool: `cargo run --release -p morphogenesis-core --example motion [-- --set key=value] [file]`.

## Next concrete action

Owner: listen to the second preset set (`artifacts/held/` holds one-minute held notes of every preset;
`cargo xtask listen --out artifacts/listening` regenerates the full set), and decide 1–5, Colony first.
Agent: rerun the full mutation report and the rawDAWg journey on the final commit.
Agent, once authorized: push the branch and read CI's Ubuntu (Xvfb) and Windows (MSVC) jobs.
