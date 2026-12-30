# Verification: the gate table

One row per gate of `Morphogenesis-TDD.md` §12. **PASS** means the gate was exercised here and passed; **PARTIAL**
means the parts named passed and the parts named are open; **NOT RUN** and **BLOCKED** say why and how to run it.
Nothing is marked from code inspection. While any mandatory gate is open **the plugin is not release-ready**.

Where and when: the development machine (12th Gen Intel Core i7-12650H, WSL2 with Ubuntu 22.04 on Windows 11, Linux
5.15.167.4-microsoft-standard-WSL2, Rust 1.99.0, WSLg display with software OpenGL, no sound card, shared with other
workloads), 2026-12-30, branch `impl/morphogenesis-v0.1` (local; nothing has been pushed). "Windows (gnu build)"
means executables cross-built for `x86_64-pc-windows-gnu` and run on that machine's Windows through WSL interop; it
is **not** the MSVC build a release ships. No MSVC build exists yet: the CI workflow has never run.

| Gate | Status | Evidence | Open |
|---|---|---|---|
| MOR-01 PDE | **PASS** | `mor01_field` (15 tests) against the independent oracle; [acceptance.md](acceptance.md); ADR 0003 (measured accuracy); `scripts/mor01_reference.py` (a Python reference of the split step and seed mixer agrees with the production regime figures to the five decimals quoted); `cargo xtask survey`: 3048 cases, 0 solver faults | |
| MOR-02 Interaction | **PASS** | `mor02_interaction` (16) | |
| MOR-03 Sonification | **PASS** | `mor03_sonification` (28), with Colony as amended by ADR 0004's amendment 1 (output scale ½, re-excitation along the resonator's phase): the law against a modulus-and-angle reference, the unit bound on every sample, a held note fed in three registers | |
| MOR-04 Musical/audio | **PARTIAL** | `mor04_audio` (15): tuning, bend, harmonic structure, aliasing against direct additive synthesis, Colony ratios and decay, exact dual mono, three distinct engines, the output bound, exact silence, no step at ticks | Whether the result is musical is MOR-15. One measured shortcoming is a proposed amendment (ADR 0004): table-interpolation aliases up to −35 dB. Colony's level was the other; the owner amended it on 2026-12-30 |
| MOR-05 Timeline/voices | **PASS** | `mor05_timeline` (15): bit-identical audio and field across partitions at all seven rates; `mor05_voices` (20) | |
| MOR-06 RT | **PARTIAL** | `mor06_realtime` (8) and the adapters' allocation tests: zero allocations and frees on the core and on the real CLAP and VST3 callbacks; [bench.md](bench.md): the TDD §14 case over 10 minutes of audio, p99 0.43–0.48 ms, p99.9 0.60–0.75 ms, 0 of 112 500 blocks over the deadline, for the core and both packaged adapters | The timing target is for a dedicated machine: NOT RUN (this one is shared and virtualized) |
| MOR-07 State | **PASS** | `mor07_state` (16: version 2 documents, and version 1 documents still read strictly with the motion parameters at their defaults), `rt::tests`, state tests in `mor09_clap_abi`, `mor09_clap_editor_path`, `mor10_vst3_abi` | cross-OS portability of a preset file is exercised only by the Windows (gnu build) test run |
| MOR-08 Editor | **PASS** on Linux | `mor08_editor` (31, the 40 controls, real pointer, wheel, text and keyboard input through `egui_kittest`; the frame on screen equals the engine's, word for word; audio identical with the editor open, closed or starved), 16 unit tests, embedding tests `mor09_clap_gui`, `mor10_vst3_gui` (X11 with real pointer input; Win32 in the gnu build); seven screenshots in [screenshots/](screenshots/) | 200 % at the default size does not fit the 1920×1080 screen (the layout at 200 % is checked by rectangle tests and a 780×520 capture); a GPU OpenGL driver; MSVC |
| MOR-09 CLAP | **PARTIAL** | `mor09_clap_abi` (22), `mor09_clap_editor_path` (18), `mor09_clap_gui` (1), `cargo xtask abi-smoke` on the packaged binary for Linux and Windows (gnu build) | `clap-validator`: NOT RUN (not installed; needs the owner's approval to download and run). The `NOTE_END` rule for notes without IDs differs from Attractor's (ADR 0005): owner to confirm |
| MOR-10 VST3 | **PARTIAL** | `mor10_vst3_abi` (29), `mor10_vst3_gui` (1), 4 unit tests, `cargo xtask abi-smoke` | Steinberg `validator`, `pluginval`: NOT RUN (same reason) |
| MOR-11 Factory | **PARTIAL** | 18 presets, six per engine, 14 with Anchor ≤ 0.1 (the six Colony presets at exactly 0), the Scan and Spectrum presets retuned with the motion controls after the first listening (ADR 0006), the Colony presets rebuilt after the second (ADR 0004, amendment 1); `mor11_factory` (9), including the owner's acceptance measure: one note held 60 s keeps changing its harmonic distribution, centroid and spectrum and stays audible in **all 18 presets** (floors that 8 of the first 12 Scan and Spectrum presets were below; the earlier Colony presets were silent or their anchor), Colony's held level inside the other engines' range, and no two presets near-duplicates after loudness matching (closest pair 0.239 of 1.41); [listening-manifest.md](listening-manifest.md): 238 dry WAVs with field pictures, measured levels, hashes; 18 one-minute held notes in `artifacts/held/` | "Human review" of the new set: NOT RUN beyond the owner's report that the earlier Colony presets were inaudible. The three Colony presets on a sparse field are the quietest of the set at the top of the Output range. The average tone of two Scan or Spectrum presets is about as close as before: they differ in how they move |
| MOR-12 Resilience | **PASS** | `mor12_resilience` (10); the 30-minute soak ([logs/soak.txt](logs/soak.txt)), rerun with the motion parameters in its random patches: two core runners 2 046 852 002 frames, CLAP 513 871 242 and VST3 512 577 465 frames **bit-identical to the reference engine**, 0 faults, 0 rejected calls, resident set −1372 KiB after warm-up; [mutation.md](mutation.md): the full run of 303 mutants before motion, 302 killed (one of them on a re-run alone), 1 equivalent; the 21 mutants added for motion and 7 repaired ones were run on their own and all killed; the full report has not been regenerated for the 324 | |
| MOR-13 Build/release | **PARTIAL** | [logs/cargo-test-linux.txt](logs/cargo-test-linux.txt) (358 tests, 21 targets, inventory check passes), [logs/cargo-test-windows-gnu.txt](logs/cargo-test-windows-gnu.txt) (357 tests; a first run failed on a soak self-test whose drill was then fixed, and on one unexplained exit of `mor10_vst3_gui` under machine load that did not repeat), packages for both systems with [logs/abi-smoke-linux.txt](logs/abi-smoke-linux.txt) and [logs/package-abi-smoke-windows-gnu.txt](logs/package-abi-smoke-windows-gnu.txt), [logs/license-audit.txt](logs/license-audit.txt), `scripts/test_release_scripts.py` (54 tests with the real package), [logs/release-dry-run-local.txt](logs/release-dry-run-local.txt) (a local replay, not the workflow) | **Windows MSVC, Ubuntu under Xvfb, the CI and Release workflows: NOT RUN** (nothing is pushed; `xvfb-run` is not installed here, the WSLg display was used). Signing and publisher identity: owner |
| MOR-14 Host | **PARTIAL** | [rawdawg.md](rawdawg.md): unmodified rawDAWg `9c4b8a0`, built in a scratch clone, isolated (the owner's profile and every sibling checkout byte-identical before and after), CLAP and VST3: scan and instrument metadata, load with a saved state, embedded editor with the real field, Freeze and Reseed, edits both ways with the host's undo, a chord with measured audio and injection marks, exact silence after Stop, save, quit, reopen, automation, a Morphogenesis → Mutation → Event Horizon chain: **48 of 48 script checks per format** in the recorded run; [rawdawg-host-findings.md](rawdawg-host-findings.md): eleven host behaviours, with reproductions | Blocked by the host: VST3 pedal and bend (no `IMidiMapping`), the VST3 editor following automation, offline export with third-party plugins. NOT RUN: engines other than Spectrum inside the host, rawDAWg on Windows, any other host, validators. Nothing was heard |
| MOR-15 Listening | **FAIL on the first set; the second set NOT RUN** | The owner listened to the presets of `9b6f841` on 2026-12-30 and found most of them static and similar in tone. ADR 0006 is the answer: motion, an acceptance measure, retuned presets. [listening-manifest.md](listening-manifest.md) ends with the checklist; regenerate the files with `cargo xtask listen --out artifacts/listening` | The owner has to listen to the new set. No measurement closes this gate |
| ADR 0006 Motion | **PASS** (measured), not heard | `mor13_motion` (12): the clock, the drifts, the bent, turned and cross-read path, the directional lobes, the pulse spiral, each against formulas written out in the test; defaults bit-identical; partition invariance with everything moving; exact silence on a flat field; 21 mutants in `scripts/mutation_check.py`, all killed; `mor08_editor`: the overlay follows the moved path and the second probe point for point; [bench.md](bench.md): every motion control at full depth adds about 0.12 ms to a tick (p99 0.98 ms of a 5.33 ms block) | A moving Scan waveform bends its partials (measured: under 0.2 Hz in five presets, up to 8 Hz in Rupture). A new instance plays the default patch, where motion is off |

## Commands (this machine)

```bash
cargo fmt --all -- --check
```
```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```
```bash
MOR_REQUIRE_DISPLAY=1 DISPLAY=:0 LIBGL_ALWAYS_SOFTWARE=1 cargo test --workspace --locked --no-fail-fast
```

The last one is the TDD's `MOR_REQUIRE_DISPLAY=1 xvfb-run -a cargo test …` with the WSLg display in place of Xvfb,
which is not installed here. Result of the logged run: 20 test targets, 340 tests, 0 failed. The same suite as
Windows (gnu build) executables (`scripts/windows_gnu_tests.sh`): 21 executables, 339 tests, 0 failed.

```bash
cargo build --workspace --release --locked
cargo xtask survey --out artifacts/survey
cargo xtask render --preset "Bioluminescence" --input chord --seconds 15 --out artifacts/bloom.wav
cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md
cargo xtask bench --seconds 10 --package dist/morphogenesis-0.1.0-linux-x86_64 --target-minutes 10 --out docs/verification/bench.md
cargo xtask soak --minutes 30 --package dist/morphogenesis-0.1.0-linux-x86_64 --log docs/verification/logs/soak.txt
cargo xtask package
cargo xtask abi-smoke --package dist/morphogenesis-0.1.0-linux-x86_64 --expect-version 0.1.0
cargo deny --offline check licenses sources
python3 scripts/test_release_scripts.py --package
python3 scripts/mutation_check.py --jobs 6 --offline --out docs/verification/mutation.md
```

## What no gate here shows

* How Morphogenesis sounds. The development machine has no sound card; nothing was heard, in a host or out of one.
* Real-time behaviour with an audio device (xruns), or on dedicated hardware.
* Anything about an MSVC build: there is none yet. Behaviour with a GPU OpenGL driver.
* Behaviour in any host other than rawDAWg, or under any external validator.
