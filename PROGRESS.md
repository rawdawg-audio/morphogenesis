# Morphogenesis — progress

Facts only: state, exact commands with exit statuses, open gates, blockers, next action. **Read this first.**
The plugin is **build-ready and not release-ready**: mandatory gates are open (see "Open gates").

All work is on the branch `impl/morphogenesis-v0.1`, branched from `main` at `81a75e4`. **On 2026-12-31 the owner
asked for the branch to be pushed and a pull request opened against `main`; CI runs there for the first time. There
is no tag and no release.** Pull request 1 was merged the same day (`545bf1a`); the World engine (ADR 0009) was
finished after that and is committed locally only. Statements below that nothing is pushed describe the day they were written. Development machine: 12th Gen Intel Core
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
| 4 | Spectrum and Colony | done; Colony amended by the owner on 2026-12-30 (ADR 0004, amendment 1: output scale ½, re-excitation along the resonator's phase); one proposed amendment open (table interpolation) |
| 5 | MOR-05/06/07 voices, events, real time, state; presets; benchmark | done |
| 6 | MOR-09/10 adapters, packages | done on Linux and Windows (gnu build); MSVC and validators not run |
| 7 | MOR-08 editor, MOR-11 presets | done; seven real screenshots; 238-file listening set |
| 8 | MOR-12/13/14 | resilience tests, 30-minute soak (core and both packaged ABIs), mutation check, packages, ABI smoke, licence audit, Windows (gnu) run, a local release replay and the rawDAWg journey (both formats, Linux) done |
| 9 | MOR-15 owner listening | first listening 2026-12-30: **fail** (static, similar presets); motion added in answer (ADR 0006). Second listening the same day, held notes: several presets inaudible (the six Colony presets); Colony amended and its presets rebuilt in answer (ADR 0004, amendment 1). The third set has not been heard |
| 10 | The World engine (ADR 0009): the direction the owner chose from the fifth offline round | built end to end on 2026-12-31 (parameter 140, state version 3, the hook, ten presets, editor, both formats, tests, benchmark case, renders); **not heard in the plugin**; one owner decision open (the medium's rate limit) |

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

Built from commit `500f5ee` (Colony as amended, the rebuilt presets); both were smoke-tested through their real
entry points after the build (`logs/abi-smoke-linux.txt`, `logs/package-abi-smoke-windows-gnu.txt`):

```
dist/morphogenesis-0.1.0-linux-x86_64
d8975215ac689a80ec624ca46565ee6ebd52290fca7d5e3ba7438bf0b1df49b7  Morphogenesis.clap
21b3021b299b7498f286b8836aa9d3ef56b3bc6503406dc4669e5952223da9cc  Morphogenesis.vst3/Contents/x86_64-linux/Morphogenesis.so
54e42219c56dda6e34e722457a69d1a0412feba302261746a05be45d7c8847b2  INSTALL.txt
8486a10c4393cee1c25392769ddd3b2d6c242d6ec7928e1414efff7dfb2f07ef  LICENSE
80dc55eba9ba7ee4fb58c96f6f25c6c0ce1979045823cd03ca6066e9e3255bc3  THIRD-PARTY-NOTICES.md

dist/morphogenesis-0.1.0-windows-x86_64   (Windows gnu build, not MSVC)
0d7ff74e18c36c9a68302dea8355717ab0b5b3eeab18adeb9e7742e99f0f0683  Morphogenesis.clap
a0bc9bed4f5f8afdc5272437d58524f436c225155af1334716a674c04ee71848  Morphogenesis.vst3/Contents/x86_64-win/Morphogenesis.vst3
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
| MOR-15 listening; the listening parts of MOR-04 and MOR-11 | **Open.** First set: heard, fail (static, alike). Second set: held notes heard, the six Colony presets inaudible. Third set (Colony amended and rebuilt): **NOT RUN**. `artifacts/held/` holds one-minute held notes of every preset, `artifacts/listening/` the 238-file set; the checklist is at the end of `docs/verification/listening-manifest.md` |
| MOR-06 timing on dedicated hardware | NOT RUN: only shared-machine indications exist (they are inside the target) |
| MOR-09 / MOR-10 validators | NOT RUN: `clap-validator`, `pluginval`, Steinberg `validator` are not on the machine; running downloaded binaries needs the owner's approval. Commands in `docs/verification/hosts-and-validators.md` |
| MOR-13 Windows MSVC, Ubuntu under Xvfb, CI and Release workflows, signing | **NOT RUN**: nothing is pushed, so CI has never built this repository. The workflows are checked statically and their script logic by 54 tests |
| MOR-14 | PARTIAL: rawDAWg `9c4b8a0` (unmodified, isolated, built in a scratch clone) ran the journey in both formats, 48 of 48 script checks each (`docs/verification/rawdawg.md`). BLOCKED by the host: VST3 pedal and bend, the VST3 editor following automation, offline export. NOT RUN: Scan and Colony inside the host, rawDAWg on Windows, any other host. Nothing was heard |

## Known defects, shortcomings and risks

* **A held Colony note needs a field that changes** (ADR 0004, amendment 1, applied). On a settled or frozen field
  it is one strike that decays, by design. The three Colony presets on a sparse field (Spore Bells, Metallic
  Habitat, Glass Germination) are the quietest of the eighteen (−34 to −35 dB(A) on a held A2) and already at the
  top of the Output range. In the top two octaves the full-field Colony presets converge in average tone.
* **Table-interpolation aliases** up to −35 dB on the brightest Scan readout found, −50 dB and better typically (ADR
  0004, amendment 2). The TDD prefers linear interpolation of 256-point tables; larger tables or cubic
  interpolation are proposed.
* **The third preset set has not been heard.** The owner heard the first (static, alike) and held notes of the
  second (Colony inaudible). Chemistry and levels of every preset come from measurement, not from listening.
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

1. ~~Colony (ADR 0004, amendment 1)~~ **decided 2026-12-30:** the owner approved (a) the output scale ½ and (c)
   the re-excitation along the resonator's phase, and asked for the six presets to be tested and retuned. Done;
   (b), the strike on √activity, was not chosen and is not applied.
2. **Table interpolation** (ADR 0004, amendment 2): accept −35 dB worst case, or approve larger tables or cubic
   interpolation.
3. Vendor `leo-aa88`, CLAP ID `com.leo-aa88.morphogenesis`, the two VST3 class IDs (ADR 0001), licence expression
   `AGPL-3.0-or-later`, signing and publisher identity.
4. Whether to push the branch (which starts CI: the only way to get MSVC and Xvfb evidence), and whether validators
   may be downloaded and run.
5. The CLAP `NOTE_END` rule for notes without IDs (ADR 0005): keep the header's rule, or Attractor's.
6. Listening (MOR-15), now also of the World engine.
7. **The World engine's medium rate limit** (ADR 0009, `docs/verification/world.md`): one step per sample keeps
   the cost down and takes Struck Rooms, Struck Sheet and Burst away from their scenes above A2 (Burst: 30 dB on
   A4). Keep, raise, or another remedy.
8. The development environment printed "AI Notice file not found in project root … projects using AI-generated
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
| 60-second acceptance test, loudness-matched near-duplicates (`analysis::evolution`, `mor11_factory`) | passed for the 12 Scan and Spectrum presets at the time, with Colony pinned as faint; since the Colony amendment (next section) all 18 pass one test |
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

What the motion work did **not** fix: Colony's level (fixed afterwards: next section); the average
tone of two presets is about as close as before; a new instance plays the default patch with motion off; deep
Scan motion bends partials (ADR 0006, invariant 6).

The exploration tool: `cargo run --release -p morphogenesis-core --example motion [-- --set key=value] [file]`.

## After the second listening (2026-12-30): Colony amended, ADR 0004 amendment 1

The owner listened to `artifacts/held/` (one-minute held notes of the second preset set) and reported several
presets inaudible. Measured on those files: the six Colony presets (three at −70 to −93 dBFS after the strike,
three a steady anchor sine). The two changes of ADR 0004's first amendment were prototyped, measured and shown; the
owner chose "Apply both: raise Colony 12 dB and re-strike along each resonator's phase; test and retune its six
presets". Commit `500f5ee`, local, nothing pushed.

| Item | State |
|---|---|
| `readout/colony.rs`: output scale ½; after a tick the level of each resonator moves towards its region's activity along the resonator's own phase (convex, bounded; proof in ADR 0004) | done; the strike, the ratios, the 2 ms and the 0.2 cap are unchanged; `Morphogenesis-TDD.md` is not edited |
| `mor03_sonification` (28): the law against a modulus-and-angle reference, every register, the empty resonator, the unit bound on every sample, a held note on the production engine | pass |
| The six Colony presets rebuilt, all with Anchor 0 (three on fields that keep moving, three on a chemistry where product dies out) | done; ADR 0004 has the measurements that led there, including a first retune by Anchor that was discarded because it made the anchor the sound above the low register |
| `mor11_factory` (9): one held-note test with the same floors for all 18 presets; Colony's level inside the other engines' range; no near-duplicates (closest pair 0.239) | pass |
| Scan and Spectrum | untouched: the 162 listening files that are not a Colony preset have the same SHA-256 before and after |
| `artifacts/held/` (6 Colony files regenerated) and `artifacts/listening/` (238 files, manifest of `500f5ee`) | regenerated; Colony held files −31.5 to −36.5 dBFS RMS (others −25.7 to −35.4); no protection frame, fault or silent file in the set |
| User guide, README, changelog, AGENTS.md, ADRs 0002/0004/0006, the plan, the gate table, the acceptance record | updated |
| rawDAWg journey | **NOT RERUN** since motion (its script plays Spectrum; Colony inside the host has never been run) |

Commands on `500f5ee` (2026-12-30, this machine):

| Command | Exit | Result |
|---|---|---|
| `cargo fmt --all -- --check` | 0 | |
| `cargo clippy --workspace --all-targets --locked --offline -- -D warnings` | 0 | |
| the same with `--target x86_64-pc-windows-gnu` | 0 | |
| `MOR_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --offline --no-fail-fast` | 0 | 360 passed, 0 failed, 21 test targets (`docs/verification/logs/cargo-test-linux.txt`); `python3 scripts/check_test_inventory.py` on that log: exit 0 |
| `cargo build --workspace --release --locked --offline` | 0 | |
| `cargo deny --offline check licenses sources` | 0 | licenses ok, sources ok |
| `cargo xtask package` and `cargo xtask abi-smoke --package dist/morphogenesis-0.1.0-linux-x86_64 --expect-version 0.1.0` | 0 | ABI smoke test passed |
| `cargo xtask package --target x86_64-pc-windows-gnu` and `xtask.exe abi-smoke --package dist/morphogenesis-0.1.0-windows-x86_64 --expect-version 0.1.0` (the Windows gnu build of the tool, through WSL interop) | 0 | ABI smoke test passed, 40 parameters (this had not been rerun since motion) |
| `python3 scripts/test_release_scripts.py` | 0 | 51 tests |
| `python3 scripts/mutation_check.py --offline --jobs 6 --out docs/verification/mutation.md` | 1 | **328 of 329 killed**, none invalid; the survivor is `state-non-finite`, unreachable (the exit status is 1 because of it, as in every full run). Run on the tree just before the commit; the 19 Colony mutants again on `500f5ee`: 19 of 19 |
| `bash scripts/windows_gnu_tests.sh` | 0 | 359 passed, 0 failed, 21 test targets as Windows (gnu build) executables, one run (`docs/verification/logs/cargo-test-windows-gnu.txt`); not MSVC |
| `cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md` | 0 | 238 files, no violation |
| `cargo xtask bench --seconds 10 --package dist/morphogenesis-0.1.0-linux-x86_64 --target-minutes 10 --out docs/verification/bench.md` | 0 | twice. Run of record (load average 2.0): TDD case p99 / p99.9 = core 0.556 / 0.871 ms, CLAP 0.557 / 0.850 ms, VST3 0.535 / 0.816 ms, 0 of 112 500 blocks over 5.333 ms in each; Colony alone with 8 voices p99 0.77 ms; every motion control at full depth: median tick 0.43 ms against 0.40 ms. The run before it (load 5.6): the same percentiles within 0.04 ms, and **2 of the VST3 adapter's 112 500 blocks over the deadline** (longest 9.6 ms); not repeated, cause not established. Still a shared, virtualized machine |
| `cargo xtask soak --minutes 30 --package dist/morphogenesis-0.1.0-linux-x86_64 --log docs/verification/logs/soak.txt` | 0 | with Colony as amended: two core runners 1 808 338 619 frames, CLAP 454 512 237 and VST3 455 009 563 frames **bit-identical to the reference engine**, all three engines with up to 8 voices, 0 faults, 0 rejected calls, exact silence whenever nothing sounded, output never above 0.99 (largest sum before the ceiling 2.85), resident set −1524 KiB after warm-up (`docs/verification/logs/soak.txt`); another job loaded the machine during it (load average 13 to 18 at the end) |

The benchmark and the soak name their revision as `500f5ee…+dirty`: documents and logs were uncommitted while they
ran; `git diff 500f5ee --stat -- crates xtask scripts test-support Cargo.toml Cargo.lock` was empty. The Colony
screenshot (`docs/verification/screenshots/editor-1100x840-colony.png`) was taken again with the rebuilt Spore
Bells.

The exploration tool gained a peak column, repeated strikes and a distance matrix:
`cargo run --release -p morphogenesis-core --example motion -- [--strike SECONDS] [--matrix] [--key N] [file]`.

## After the third listening (2026-12-30): the architecture is in question, ADR 0008

The owner listened to the set with Colony rebuilt (`b880118`): most presets evolve **in pitch**, which is not the
objective; the instrument "sounds exactly like an ordinary synthesizer"; the readouts throw away the dynamics of
the physical phenomenon. **MOR-15: fail, for the third time, and this time on the design, not on preset values.**

The owner's direction (verbatim in ADR 0008): no more parameters, preset retuning or extensions of the present
readouts; three isolated offline prototypes with frozen-field controls and 60-second renders; no LFOs, anchors or
free-running oscillators; other dynamical systems if Gray–Scott is not enough; nothing integrated before the owner
has auditioned it. **The plugin, its presets and its tests are unchanged since `b880118` and stay so.**

| Item | State |
|---|---|
| `cargo xtask dynamics --out artifacts/dynamics` (`xtask/src/dynamics.rs`): `time`, `events`, `coupled`, each with Gray–Scott (production solver) and with FitzHugh–Nagumo, the Brusselator or Ginzburg–Landau, each with a frozen control | done: 28 files of 60 s, 3.5 minutes to render; no file clipped or empty |
| `mor_core::analysis::pitch`: a pitch model (subharmonic summation), the share of energy off the harmonics, the degrees of freedom and the speed of the harmonic movement, with a unit test on known signals | done. It is **not yet an acceptance test**: no preset is held to it |
| `docs/verification/dynamics.md`, ADR 0008 | the measurements and what they do and do not show |
| Listening | **NOT RUN.** Everything in ADR 0008 is a measurement |

Checks on this change: `cargo fmt --all -- --check` 0; clippy for Linux and for `x86_64-pc-windows-gnu` 0;
`cargo test -p morphogenesis-core --lib` 49 passed; `cargo test -p xtask` 26 passed. The full gate set was not
rerun: no code of the plugin changed.

### Second round (2026-12-30): the excitable medium

The owner auditioned the first round: **most interesting were `events--fitzhugh-nagumo-excitable.wav` and
`coupled--fitzhugh-nagumo-excitable.wav`**, both of which my measures had ranked low. Direction: develop those
two; pitch accuracy and steady level are not goals; silence, intermittency, inharmonicity and unpredictable
transients are wanted; explore uneven excitability, refractory periods, spirals, collisions, obstacles,
boundaries and two-way acoustic coupling; still nothing in the plugin.

| Item | State |
|---|---|
| `cargo xtask excitable --out artifacts/excitable` (`xtask/src/excitable.rs`): an excitable medium with uneven recovery, obstacles, walls with gaps, pacemakers; 10 `events` and 7 `coupled` scenes, each with a frozen control in `controls/` | done: 34 files of 60 s, about 9 minutes to render; none clipped, all finite |
| What each scene does, measured on the files | `docs/verification/excitable.md` and the table in ADR 0008; one scene did not do what it aimed at and says so |
| Listening | **NOT RUN** for the second round |

Checks: `cargo fmt --all -- --check` 0; clippy for Linux (workspace) and for `x86_64-pc-windows-gnu` (`xtask`) 0;
`cargo test -p xtask` 26 passed. No code of the plugin changed.

### Rounds three and four (2026-12-30): the owner's ranking, then the struck rooms

The owner ranked the second round (the table is in ADR 0008). Top: the coupled renders made of separate events
(`struck-in-rooms`, `struck-membrane-wakes-the-medium`, `pacemakers-beat-the-membrane`, `as-chosen`) and
`events--one-pacemaker`; **the standout, "otherworldly", is `coupled--struck-in-rooms`**; continuous textures
were "mild"; two bass-heavy renders were "almost inaudible".

| Item | State |
|---|---|
| `cargo xtask excitable --round 3` → `artifacts/excitable3/` (18 renders and controls): struck drums of several shapes, pacemakers beating a drum, pacemaker pulses | rendered; scaled by A-weighted level now |
| `cargo xtask excitable --round 4` → `artifacts/excitable4/` (10 renders and controls): variations on the struck rooms (gap width, room shapes, slow recovery, long ring, a pacemaker behind the wall) | rendered |
| What each does, measured: `docs/verification/excitable-round3.md`, `-round4.md`, ADR 0008 | recorded, including the scenes that did not do what they aimed at |
| Listening | **NOT RUN** for rounds three and four |

Checks: `cargo fmt --all -- --check` 0; clippy for Linux (workspace) and `x86_64-pc-windows-gnu` (`xtask`) 0;
`cargo test -p xtask` 26 passed. No code of the plugin changed.

### Round five (2026-12-31): renders that differ in kind

The owner found rounds three and four "slight variations of the same stuff"; measured, they were (ADR 0008).
`cargo xtask excitable --round 5` → `artifacts/excitable5/`: ten renders, each changing one thing in kind (a plate,
a harp of strings, the medium as weight or damper, a medium that remembers, a burst, fronts that take seconds),
plus the standout as the single reference. One further scene (a stop to knock against) is in the code but was left
out of the folder: it came out as clicks. **Not heard.** Checks: fmt and `cargo clippy -p xtask` 0.

### The owner on round five, and the pull request (2026-12-31)

"This direction is better"; one render (`harp--a-ring-strums-the-strings`) was almost inaudible and was fixed at
its cause (ADR 0008). The owner then asked to finish and open a pull request. What the pull request holds: the
plugin as built (unchanged since `b880118`, **failed at listening three times, its sound architecture in
question**), and the offline experiments of ADR 0008, of which the fifth round is the direction the owner prefers.
**None of the experiments is in the plugin.**

Checks before pushing: `cargo fmt --all -- --check` 0; clippy for Linux and `x86_64-pc-windows-gnu` 0; the whole
suite 361 passed, 0 failed, 21 targets (`docs/verification/logs/cargo-test-linux.txt`, inventory check 0);
`cargo deny` ok; release-script tests 51; mutation patterns 329, each found once; release build, package and
ABI smoke test of the Linux package passed. Not rerun for this push: the Windows (gnu) suite, the soak, the
benchmark, the full mutation run (no code of the plugin's audio path changed since they ran).

### The World engine in the plugin: built end to end (2026-12-31, ADR 0009)

**State: reachable from the editor and from host automation in both formats, saved and reloaded, tested; not heard
by anyone in the plugin; one decision open for the owner.** The plugin stays not release-ready (the open gates
above, plus the ones in this section).

| Item | State |
|---|---|
| Parameter `world` (ID 140, stepped 0…10, a named list); `PARAM_COUNT` 41 | done |
| State and preset documents version 3 (41 keys); versions 2 (40 keys) and 1 (27 keys) still read strictly, World off | done (`mor07_state`, 18 tests) |
| The hook in `Engine`: notes through the voice bank (unheard while a world plays), a note-on strikes the world, the world's sample replaces the voices', Freeze stops the medium, pitch bend of the note's channel, a change of World or Seed, a load and a reset start it anew, cuts stop the body | done (`mor14_world`, 11 tests on the production engine) |
| Ten presets (`presets::WORLD`, one per world: World, Sustain 1, Release 4 s, Output −3 dB); `FACTORY` and `mor11_factory` untouched | done; in the editor's menu (their own group, the arrows go through all 28) and in `cargo xtask render --preset` |
| Editor: the World control, the header says which world plays, the field picture is the medium (walls in grey) from the audio thread's frame, labelled | done (`mor08_editor`, 32 tests) |
| CLAP and VST3: 41 parameters, World a named list, state through the real entry points | done (`mor09_clap_abi` 22, `mor10_vst3_abi` 29; `cargo xtask abi-smoke` on the package: passed) |
| Benchmark case per world (`cargo xtask bench --world-only`) | done; measured under heavy load only, see below |
| Renders of the ten presets on their scenes' phrases, `artifacts/world/` (not committed), compared with `artifacts/excitable5/` | done: `docs/verification/world.md` |
| ADR 0009, user guide, changelog, README, AGENTS.md (41 parameters, version 3) | done |

**Found and fixed on the way (all in `crates/core/src/world.rs`, each with a test and a mutant):**

* *Retuning pumped the body.* Found by `mor12_resilience` (the soak) and `mor06_realtime`, whose random patches and
  events now include World: a new key multiplied what a ringing body held (an octave up: four times), alternating
  keys drove it to 2·10³⁷ and the output-fault counter tripped. Now a body that becomes stiffer is scaled down; a
  new note never adds energy by retuning. An octave tremolo would have done the same in ordinary playing.
* *No bound on the body*, and *kicks piling up on one place* could take the medium out of the range where its step
  is stable (three notes on one key). Both are bounded now (`BODY_CEILING`, `KICK_CEILING`).
* *A held note could decay into subnormal numbers* (seventy seconds on Remembering Drum). The body is set to rest
  below 1e-20.
* *Motion below the stillness threshold stayed in the body* for the next note. Dropped when a note ends.
* *The body's feedback on the medium was `w/(1+|w|)`, not the scenes' `tanh`.* Now `tanh` within 1 % (a continued
  fraction, no library call); Burst's first note correlates 0.975 with its scene's (0.81 before).
* *The ring and the push were both tied to "a note sounds".* In the scenes the ring followed the key and the push
  never stopped. Now the ring follows the key and the push lasts until the release has ended.

**Open, for the owner (ADR 0009, `docs/verification/world.md`):**

1. **The medium's rate limit decides whether three presets are their scenes.** `world.rs` steps the medium at most
   once per sample (set for cost before this work, and given to it as an accepted limitation). In the scenes there
   was no limit. With it, Struck Rooms, Struck Sheet and Burst do not follow the key above A2: Burst is 30 dB
   below its scene on A4 and 24 dB on C5, Struck Sheet 10 to 13 dB on E4, C4 and A4. With the limit lifted (an
   experiment, not committed) Burst and Struck Rooms are within 0.5 dB of their scenes. Lifting it costs the
   medium's work times the pitch ratio (4.8 at C5). Keep 1, raise it (2, 3, 5), or something else: not decided.
2. **Listening** (MOR-15): nobody has heard the World engine in the plugin.
3. Whether the retuning rule (the old ring gets quieter when a higher key is struck) is acceptable to the ear; it
   is what keeps the body bounded.

**Cost** (`docs/verification/bench-world.md`, `cargo xtask bench --world-only --seconds 10`): in the run recorded there (the final code; load average 10 to 18 from other sessions; the classic reference case of the
same run took 2.8 times its quiet-machine mean, 678 µs against the 240 µs of `bench.md`) **no world met the
5.333 ms deadline on every block**: mean time per block 76 % (Spiral Harp), 80 % (Footsteps), 84 % (Ring Harp),
89 % (Struck Rooms), 102 to 104 % (the three drums), 112 % (Beaten Sheet), 126 % (Burst) and **151 % (Struck
Sheet)** of the deadline; blocks over it from 66 of 1875 (Spiral Harp) to 1875 of 1875 (Struck Sheet). Three
earlier runs of the day, under other loads, gave between 39 % and 203 % for the same worlds: on this machine today
the load decides these numbers, and they are not a measurement of the plugin alone. A measure that does not depend
on the load as much, `cargo run --release -p morphogenesis-core --example world`, times each world against one
Gray–Scott substep taken in the same run (run once, on the build before a last lint-only change): 0.37 (Spiral Harp), 0.39 (Ring Harp), 0.43 (Footsteps), 0.51 (Damped
Drum), 0.53 (Sinking Drum), 0.61 (Remembering Drum), 0.66 (Struck Rooms), 0.75 (Beaten Sheet), 0.98 (Burst) and
1.24 (Struck Sheet) substeps per sample. With the 10 to 14 µs a substep took here when the machine was quieter,
that is roughly 18 to 25 % of a core for the lightest and 60 to 85 % for Struck Sheet at 48 kHz: **an estimate,
not a measurement. Heavy; Struck Sheet and Burst are the heaviest; nothing here shows that any world plays in
real time at a small buffer.** A benchmark on a quiet machine is open.

**Gate runs for this work (2026-12-31, this machine, load average between 14 and 70 from other sessions and from
these runs themselves):**

| Command | Exit | Result |
|---|---:|---|
| `cargo fmt --all -- --check` | 0 | clean |
| `cargo clippy --workspace --all-targets --locked -- -D warnings` (and `--target x86_64-pc-windows-gnu`) | 0 | clean |
| `MOR_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --no-fail-fast` | 0 | **380 passed, 0 failed** in 22 targets (`docs/verification/logs/cargo-test-linux.txt`); `python3 scripts/check_test_inventory.py` on that log: exit 0. An earlier run of the day failed one time-based unit test of the soak tool (it counts interruptions in four seconds of wall clock; a round that plays a world gets through fewer blocks): the test now runs two four-second rounds, thresholds unchanged |
| `cargo build --workspace --release --locked` | 0 | |
| `cargo deny --offline check licenses sources` | 0 | "licenses ok, sources ok" (no dependency changed) |
| `cargo xtask package` | 0 | `dist/morphogenesis-0.1.0-linux-x86_64` (not committed) |
| `cargo xtask abi-smoke --package dist/morphogenesis-0.1.0-linux-x86_64 --expect-version 0.1.0` | 0 | passed |
| `python3 scripts/test_release_scripts.py` | 0 | 51 tests |
| `python3 scripts/mutation_check.py --check` | 0 | 351 mutations, every pattern found exactly once |
| `python3 scripts/mutation_check.py --offline --no-widen --jobs 3 --only <the 23 mutants of ADR 0009 and the 4 repointed at refactored code>` | 0 | **27 of 27 killed**, each by the test meant to guard it, on the final tree (not the full run: 325 mutants of the list were not part of it) |
| `cargo xtask render --preset <each World preset> --input <its scene's phrase> --seconds 60 --release-seconds 25` | 0 | ten files, each ends in exact silence, 0 protection frames, 0 faults |

**NOT RUN at this revision:** the full mutation run (`docs/verification/mutation.md` is the earlier tree's); the
full benchmark with the packaged adapters and the ten-minute target case (`docs/verification/bench.md` is the
earlier tree's: the classic engines' path gained one branch per sample and was not re-measured beyond one
reference row in `bench-world.md`); the 30-minute soak (its random rounds now play worlds; its unit test and
`mor12_resilience` ran); `scripts/windows_gnu_tests.sh`; the listening set; rawDAWg; validators. The fuzz and soak
suites take several times longer than before because they play worlds.

**Blocked for me, reported:** the session's permission classifier refused a command that would have added standing
rules about the World engine to `AGENTS.md` (the rule that World is step 4 of a sample and nothing else, its three
bounds, and two pitfalls: the fuzz suites play worlds; retuning a ringing body adds energy). `AGENTS.md` therefore
has the counts, the version and the file table, and not those rules; they are in ADR 0009. Adding them is the
owner's to ask for.

### CI, first run ever (pull request 1, commit `d618ada`, 2026-12-31)

Ubuntu x86_64: **pass**. Licence audit and notices: **pass**. Windows x64 (MSVC): **fail**, one test:
`mor03_sonification::tables_hold_exactly_the_harmonics_up_to_their_cutoff`, table 0 sample 250. The test compares a
table with the platform's own `sin` to 1e-15, and MSVC's `sin` differs from glibc's and MinGW's in the last bits.
The tolerance of that one comparison is now 3e-15, with the reason next to it; nothing in the engine changed. The
rerun on the next push has not been read yet.

Second run (commit `39c4bb5`, read 2026-12-31 with `gh pr view 1 --json statusCheckRollup`): Ubuntu x86_64, Windows
x64 and the licence audit all **pass**. **Pull request 1 was then merged** into `main` (merge commit `545bf1a`,
2026-12-31T07:23:15Z) and its branch was removed from the remote while the World engine was being finished.

**The World engine's commits are therefore on the local branch `impl/morphogenesis-v0.1` only, on top of `39c4bb5`:
not pushed, on no pull request, and CI has not built them** (so: no Windows or MSVC result for the World engine;
`cargo clippy --target x86_64-pc-windows-gnu` is clean here). The instruction for this work was to push to the
open pull request; with that one merged, pushing the branch again and opening a new pull request is the owner's
to say.

## Next concrete action

Owner: say where the World engine's commits go (pull request 1 is merged; they are local). Listen to the ten
World presets in a host (or to `artifacts/world/` against `artifacts/excitable5/`), and decide the medium's rate
limit (ADR 0009).
Agent, after that: apply the decision and re-measure cost on a quiet machine; rerun the full mutation check, the
full benchmark, the soak and the Windows (gnu) suite at the final revision.
