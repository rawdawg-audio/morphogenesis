# Changelog

All notable changes to Morphogenesis are recorded here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/spec/v2.0.0.html). Release versions come from Git tags; the version in
`Cargo.toml` is the floor between releases.

Parameter IDs and keys, the CLAP ID, the VST3 class IDs and the state and preset formats are stable across releases
(ADR 0001). A change that alters how an existing session sounds is called out here.

## [Unreleased]

Nothing has been released. This section describes what the repository contains while it is being built; the
authoritative status is [PROGRESS.md](PROGRESS.md). Items are added here when their code and tests exist, not before.

### Added

- The shared field: a 64×64 periodic Gray–Scott system solved with a positivity-preserving split step (convex
  diffusion, bounded donor reaction, exact linear feed and removal) at a fixed step of ½, every candidate checked
  against its envelope before it is committed; a deterministic initial field of six patches from a SplitMix64 hash
  of the Seed; a clock that counts processed samples (60 ticks per second, at most 16 substeps per tick).
- Notes that play the field: every note-on converts reactant to product around its key's place, mass-preserving,
  on the next tick; the field keeps what was played.
- Three engines reading the one field: Scan (a closed path is the waveform), Spectrum (the radial spatial power
  spectrum is the harmonic spectrum) and Colony (sixteen regions ring sixteen damped resonators), with a
  band-limited table oscillator, a linear ramp between successive readouts, and an explicit sine Pitch Anchor that
  is fully off at 0.
- Eight voices with residual fades for stolen voices, a 4096-entry note ledger, dialect-scoped note-offs, sustain
  pedal, pitch bend (±2 semitones), CC120/121/123, sample-accurate automation of all 27 parameters, all-or-nothing
  admission of each processing call, zero latency, and an output ceiling at 0.99.
- The parameter schema (IDs 100–126), the strict `morphogenesis-state` and `morphogenesis-preset` version 1
  documents (a state is the recipe: the field is grown again from the seed), and eighteen factory presets, six per
  engine, chosen from a survey of the solver and balanced by measurement (not yet auditioned).
- Lock-free transport for parameters, editor edits, state restores, meters, and pictures of the field for the
  editor.
- The shared editor, the CLAP and VST3 adapters, and the tools (`cargo xtask render`, `survey`, `listen`, `bench`,
  `soak`, `package`, `install`, `abi-smoke`): see PROGRESS.md for what has been exercised.
- Repository baseline: agent and contributor instructions, ADRs 0001–0005, the implementation plan, the user guide,
  CI and release workflows with their script logic (not yet run on GitHub).

### Known shortcomings (recorded as proposed amendments, ADR 0004)

- Colony is about 25 dB quieter than the other engines at the same Output, and faint on a freshly seeded field.
- Bright Scan waveforms alias at up to about −35 dB (256-point tables with linear interpolation).
