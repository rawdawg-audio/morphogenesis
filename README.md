# Morphogenesis

A reaction-diffusion synthesizer. Inside every instance a two-dimensional chemical field is
simulated in real time (the Gray–Scott model on a 64×64 torus): spots, stripes and labyrinths
grow, move, settle or die in it. **That field is the sound source**, all voices share it, and
every note you play disturbs it, so later notes are heard through what earlier notes left.

Morphogenesis is an ordinary third-party **instrument** plugin, to be distributed as **CLAP**
and **VST3** for **Windows x64** and **Ubuntu x86_64**. It follows the structure of its sibling
[Attractor](https://github.com/rawdawg-audio/attractor) and is developed against
[rawDAWg](https://github.com/rawdawg-audio/rawDAWg) as a reference host, but it does not depend
on either, is not part of them, and is meant to work in any CLAP or VST3 host. It has no
built-in effects; [Event Horizon](https://github.com/rawdawg-audio/event-horizon) and
[Mutation](https://github.com/rawdawg-audio/mutation) are effects you can put after it like
after any instrument. None needs another.

> **Status: in development. Not released, and not release-ready.** Nobody has listened to
> Morphogenesis yet: every statement about its sound in this repository is a measurement or a
> hypothesis, not a judgement. Several gates cannot be run on the development machine (Windows
> MSVC, CI, validators, a sound card). What exists, what was run and what is still open is in
> [PROGRESS.md](PROGRESS.md) and [docs/verification/](docs/verification/README.md).

## Three ways of playing one field

- **Scan.** A closed path through the field (a circle, a figure eight or a three-lobed trace)
  is read as one cycle of a waveform and played at the key's pitch through band-limited tables.
  The path's shape, size and place are timbre controls. A waveform read from a field need not
  contain its first harmonic; no detected pitch is claimed.
- **Spectrum.** The field's two-dimensional Fourier power, summed over rings of equal structure
  size, is the note's harmonic spectrum (45 harmonics). It measures how much structure there is
  at each size, not where it is.
- **Colony.** Sixteen regions of the field each ring a damped resonator: struck at the note-on
  as hard as the region is full, and fed for as long as the region keeps changing. A coarse regional
  measure and a reduced modal model, not colony detection and not an acoustic simulation.

The **Pitch Anchor** blends in a plain sine at the note's pitch. It is the only source that does
not come from the field and it is fully off at 0: a field that has gone flat or extinct is then
silent, and the editor says so. Nothing normalizes a quiet field or invents a pattern.

Engine is read when a note starts; sounding notes keep theirs and all read the same field.

## What it is made of

- **One real solver.** Gray–Scott with a positivity-preserving split step (convex diffusion,
  bounded donor reaction, exact linear feed and removal) at a fixed step on a fixed grid, in
  double precision; every candidate field is checked before it replaces the last one. No
  in-place stencil, no clipping, no regeneration, no random forcing. Extinction and settling
  are outcomes, not faults.
- **Its own clock.** The field advances with processed audio samples only: 60 ticks per second,
  at most 16 substeps per tick, set by Evolution Rate. Not the wall clock, not the tempo, not
  the block size. The same seed and the same notes at the same times render the same audio.
- **Notes that play the field.** A note-on converts reactant to product around its key's place
  (pitch class left to right, octave from the bottom up), mass-preserving, on the next tick. The
  disturbance outlives the note.
- **Eight voices**, ADSR and velocity, pitch bend, sustain pedal, zero latency, a protective
  output ceiling at 0.99, exact silence when nothing sounds (whatever the field does).
- **The World engine** (ADR 0009, off by default): a second kind of instrument in the same plugin, heard
  instead of the three engines while its one control is on. An excitable medium pushes, weighs down
  or damps one simulated body (a membrane, a stiff plate, sixty-four strings); ten worlds, ten
  presets. Monophonic, heavy on the processor, and not auditioned in the plugin yet.
- **A strict, versioned patch format** (`morphogenesis-state` version 3, preset files
  `.morphogenesispreset`) shared by both plugin formats. A state is the **recipe** (41 controls
  including the Seed), not a snapshot of the grown field.
- **An editor that shows the engine's own field**, about 30 times a second, with the seed
  places, the places of recent notes and the scan paths; it never simulates anything itself.

Not in 0.1, on purpose: other models or species, user equations, a field per voice, variable
grids, GPU solvers, effects and filters, MPE, microtonal tuning, tempo sync, a sequencer, MIDI
output, macOS, other plugin formats. The [design contract](Morphogenesis-TDD.md) lists the scope
and every acceptance gate.

## Build and try it

Requirements: Rust (the toolchain pinned in `rust-toolchain.toml` is installed automatically by
`rustup`). The editor and the plugin adapters additionally need, on Ubuntu 22.04 or later:

```bash
sudo apt install build-essential pkg-config libx11-dev libx11-xcb-dev libxcb1-dev libxcursor-dev libgl1-mesa-dev libegl1-mesa-dev
```

and on Windows the MSVC Build Tools with a Windows SDK.

Render a factory patch with the production engine (writes a 32-bit float WAV; no audio device is
opened, nothing is normalized):

```bash
cargo xtask render --preset "Bioluminescence" --input chord --seconds 15 --out artifacts/bloom.wav
```

Survey the solver (which Feed/Kill regions evolve, settle or die) and render the listening set
with field snapshots and a measured manifest:

```bash
cargo xtask survey --out artifacts/survey
```

```bash
cargo xtask listen --out artifacts/listening --manifest docs/verification/listening-manifest.md
```

Build the package and install it for your user (a scratch folder with `--clap-dir` and
`--vst3-dir`, or `~/.clap` and `~/.vst3` by default):

```bash
cargo xtask package
```

```bash
cargo xtask install --from dist/morphogenesis-0.1.0-linux-x86_64
```

## Test

```bash
cargo fmt --all -- --check
```

```bash
cargo clippy --workspace --all-targets --locked -- -D warnings
```

```bash
cargo test --workspace --locked --no-fail-fast
```

The editor embedding tests need a display; on a headless Ubuntu machine use
`MOR_REQUIRE_DISPLAY=1 xvfb-run -a cargo test --workspace --locked --no-fail-fast`. More:
[CONTRIBUTING.md](CONTRIBUTING.md).

## Layout

| Path | What it holds |
|---|---|
| `Morphogenesis-TDD.md` | The design and acceptance contract (MOR-01 … MOR-15) |
| `crates/core` | The field (solver, seed, injection, clock), the three readouts and the table oscillator, voices and events, parameters, state, real-time transport. No `unsafe`, no host or UI dependency |
| `crates/editor`, `crates/clap`, `crates/vst3` | The shared native editor (real field, spectrum, regions, scope and meters) and the two thin format adapters |
| `xtask` | Developer tools: render, survey, listen, bench, soak, package, install, abi-smoke |
| `test-support/`, `scripts/` | Test helpers; CI and release logic with its own tests; the mutation check |
| `docs/adr/`, `docs/verification/` | Decisions; evidence for every gate |

## Documentation

- [User guide](docs/USER_GUIDE.md): the engines, the controls, the presets, limits.
- [Design contract](Morphogenesis-TDD.md) and decisions:
  [scope and identities](docs/adr/0001-scope-identities-license.md),
  [invariants and failure model](docs/adr/0002-invariants-failure-model.md),
  [the reaction-diffusion field](docs/adr/0003-reaction-diffusion.md),
  [sonification and budget](docs/adr/0004-sonification-and-budget.md),
  [state, events and threads](docs/adr/0005-state-event-and-thread-contract.md).
- [Implementation plan](docs/IMPLEMENTATION_PLAN.md), [progress and open gates](PROGRESS.md),
  [verification evidence](docs/verification/README.md).
- [Changelog](CHANGELOG.md), [contributing](CONTRIBUTING.md), [security policy](SECURITY.md),
  [code of conduct](CODE_OF_CONDUCT.md).

## References

The Gray–Scott model and its pattern regimes: J. E. Pearson,
[Complex Patterns in a Simple System](https://arxiv.org/abs/patt-sol/9304003) (1993), and the
[MIT CSAIL Gray–Scott pages](https://groups.csail.mit.edu/mac/projects/amorphous/GrayScott/).
Scanned synthesis as a principle: the
[Csound manual](https://csound.com/docs/manual/SiggenScanTop.html). The split integrator, the
injection law, the three readouts, the control ranges and every constant are this project's own
design choices, not results of those references, and the model is used musically: nothing here
claims real chemistry in seconds.

## Licence

GNU Affero General Public License v3 or later; see [LICENSE](LICENSE). Third-party software in
the plugin binaries is listed in [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md) (generated
with `cargo about`).
