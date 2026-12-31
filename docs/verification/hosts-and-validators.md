# ABI tests, embedding, packages, validators and hosts (MOR-08, MOR-09, MOR-10, MOR-13, MOR-14)

Where and when: the development machine (12th Gen Intel Core i7-12650H, WSL2 with Ubuntu 22.04 on Windows 11, Rust
1.99.0, WSLg display with software OpenGL, no sound card), 2026-12-30, branch `impl/morphogenesis-v0.1`. "Windows
(gnu build)" means executables cross-built for `x86_64-pc-windows-gnu` and run on that machine's Windows through WSL
interop; it is **not** the MSVC build a release ships. Nothing here was pushed: the CI and Release workflows have
**never run**, so there is no MSVC evidence at all yet.

## ABI and embedding tests

| Target | Linux | Windows (gnu build) |
|---|---|---|
| `mor09_clap_abi` (22), `mor09_clap_editor_path` (18) | pass | pass |
| `mor09_clap_gui` (1): the editor in a real child window | pass on the WSLg X11 display (software OpenGL), with real XTEST pointer input and a close mid-drag; also on one core (`taskset -c 0`) | pass in a real Win32 parent window (no synthetic pointer input there, as in Attractor) |
| `mor10_vst3_abi` (29), 4 unit tests | pass | pass |
| `mor10_vst3_gui` (1): `IPlugView` in a real child window | pass, with a processor rendering bit-identically through five openings; also on one core | pass |
| No display: the embedding tests | print `NOT RUN` and return; with `MOR_REQUIRE_DISPLAY=1` they fail (exit 101) | |

Logs: [logs/cargo-test-linux.txt](logs/cargo-test-linux.txt) (340 tests in 20 targets, 0 failed; the inventory check
"all 20 test targets ran and passed"), [logs/cargo-test-windows-gnu.txt](logs/cargo-test-windows-gnu.txt) (339 tests
in 20 targets, 0 failed; one `xtask` test is Unix-only).

## Packages

| Step | Linux | Windows (gnu build) |
|---|---|---|
| `cargo xtask package` | `dist/morphogenesis-0.1.0-linux-x86_64`: `Morphogenesis.clap`, `Morphogenesis.vst3/Contents/x86_64-linux/Morphogenesis.so`, `LICENSE`, `THIRD-PARTY-NOTICES.md`, `INSTALL.txt`, `SHA256SUMS` | `dist/morphogenesis-0.1.0-windows-x86_64`: the same with `Morphogenesis.vst3/Contents/x86_64-win/Morphogenesis.vst3` (`--target x86_64-pc-windows-gnu`) |
| `sha256sum -c SHA256SUMS` | all OK | checked by `abi-smoke` |
| `cargo xtask abi-smoke --package … --expect-version 0.1.0` | **passed** ([log](logs/abi-smoke-linux.txt)): exact payload, checksums, both binaries through their entry points, identity and version, instrument shape, 27 parameters (and 80 hidden MIDI parameters with `IMidiMapping` for VST3), latency 0; a 48 000-frame performance with native notes on Scan, Spectrum and Colony, sample-offset automation, a reseed, pedal, bend, Freeze and releases **bit-identical to the engine**, silence flags, sleep and tail agreeing on all 100 blocks; state round trips; a state load while a note sounds | **passed** with `xtask.exe` run on Windows ([log](logs/package-abi-smoke-windows-gnu.txt)) |
| Wrong expectations fail | `--expect-version 9.9.9` exits 3 (folder name); a copy renamed to 9.9.9 exits 4 (the plugin reports 0.1.0); `scripts/test_release_scripts.py --package`: six tampered copies (corrupted, missing, extra file, renamed folder, altered `SHA256SUMS`, missing notices) all fail | not run |
| `cargo xtask install` into scratch folders | installed; refused a second time; replaced with `--force`; a forced install into a read-only folder failed and left the old plugins intact; a tampered package refused | NOT RUN (it would write to the owner's live profile) |
| Release steps replayed locally in a clean clone | see [logs/release-dry-run-local.txt](logs/release-dry-run-local.txt). **Not the workflow.** | NOT RUN |
| Licence audit | `cargo deny --offline check licenses sources` exit 0 ("licenses ok, sources ok"); notices generated with `cargo about` (3754 lines, `rustfft` and its six dependencies included); 32 pinned requirements, 262 packages ([log](logs/license-audit.txt)) | same lockfile |

Packages are rebuilt by every `cargo xtask package`, so their checksums belong to the commit they were built from;
the ones of the last local build are in `PROGRESS.md`. They are unsigned.

## Workflows

`.github/workflows/ci.yml` and `release.yml` have **never run**: pushing is not authorized. Their logic lives in
`scripts/` and is tested with negative cases by `scripts/test_release_scripts.py` (51 tests; 54 with `--package`;
also under an ASCII-only locale). Both files parse; every `uses:` is pinned to the same commit SHA as on Attractor's
`origin/main`. The release workflow's CI check needs GitHub's API and was exercised only by its unit tests.

## Validators

| Validator | Result | How to run |
|---|---|---|
| clap-validator | **NOT RUN**: not on the machine; downloading and running a third-party binary needs the owner's approval | `clap-validator validate dist/morphogenesis-0.1.0-linux-x86_64/Morphogenesis.clap` |
| pluginval | **NOT RUN**: same reason | `LIBGL_ALWAYS_SOFTWARE=1 pluginval --strictness-level 10 --validate-in-process --validate dist/morphogenesis-0.1.0-linux-x86_64/Morphogenesis.vst3` |
| Steinberg `validator` (VST3 SDK) | **NOT RUN**: needs the SDK built from source | `git clone --recursive https://github.com/steinbergmedia/vst3sdk && cmake -B build vst3sdk && cmake --build build --target validator`, then `validator dist/…/Morphogenesis.vst3` |

A validator is not a host. Neither replaces the other.

## Hosts

| Host | System | Result |
|---|---|---|
| rawDAWg 0.1.0 (`9c4b8a0`), unmodified, built in a scratch clone, isolated | Linux | **Journey run for CLAP and VST3**: 48 of 48 script checks per format in the recorded run, the host paced to real time by a recording pseudo-device so that the live field, a pedal and a release could be observed and the audio measured: [rawdawg.md](rawdawg.md), [rawdawg-host-findings.md](rawdawg-host-findings.md). Blocked by the host: VST3 pedal and bend, the VST3 editor following automation, offline export |
| rawDAWg | Windows | NOT RUN |
| Any other host (REAPER, Bitwig, Ardour, …) | both | NOT RUN: none is installed; installing one needs the owner's approval |
