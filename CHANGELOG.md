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
  pedal, pitch bend (±2 semitones), CC120/121/123, sample-accurate automation of all 41 parameters, all-or-nothing
  admission of each processing call, zero latency, and an output ceiling at 0.99.
- The parameter schema (IDs 100–140), the strict `morphogenesis-state` and `morphogenesis-preset` version 3
  documents (a state is the recipe: the field is grown again from the seed; version 2 documents with the first 40
  parameters and version 1 documents with the first 27 still load), and eighteen factory presets, six per engine.
- **The World engine** (ADR 0009), the direction the owner chose by ear from offline renders after rejecting the
  three engines: an excitable FitzHugh–Nagumo medium that pushes, weighs down and damps one simulated body (a
  membrane, a stiff plate or sixty-four strings), heard instead of Scan, Spectrum and Colony while the new
  **World** parameter (ID 140) is not Off. Ten worlds, ten presets (one each, in their own group of the preset
  menu), the medium in the editor's field picture, automation in CLAP and VST3. Off by default: a patch without
  it sounds exactly as before, and documents saved before it load with World off. Monophonic, with a highest
  pitch near 500 Hz at 48 kHz, and heavy on the processor (`docs/verification/bench-world.md`). **Not auditioned
  in the plugin.** `cargo xtask render` takes the World presets and the phrases `hits`, `sparse` and `long` of the
  offline round they come from; `cargo xtask bench --world-only` measures them.
- **Motion** (ADR 0006), added after the owner heard the first presets as static and alike: a deterministic
  motion clock counted on the audio clock; Feed, Kill and Diffusion that drift; a scan path that wanders, breathes,
  bends towards the next shape and turns; a second probe that bends what the first one reads; a directional
  reading of the spatial spectrum whose angle can turn; and held notes that keep disturbing the field on a spiral
  around their key. Thirteen parameters, all off by default (a patch without them sounds exactly as before). The
  factory presets were retuned with them and are held to a measured test: one note held for a minute must keep
  changing its harmonic distribution, its spectral centroid and show spectral flux, and no two presets may be
  near-duplicates after loudness matching. Not yet auditioned.
- `cargo xtask models`: an offline investigation of FitzHugh–Nagumo and the Brusselator on the instrument's grid
  (ADR 0007). Nothing of it is in the plugin.
- **Colony as the owner amended it** on 2026-12-30 (ADR 0004, amendment 1), after hearing held notes of its six
  presets as inaudible: the output scale is ½ instead of the design's ⅛ (+12 dB), and after every field tick the
  level of each resonator is pulled towards its region's activity along the resonator's own phase instead of
  towards the real axis, so a held note is fed in every register for as long as the field changes (bounded: the
  modulus stays a convex combination below 1). The six Colony presets were rebuilt on it, all without the Pitch
  Anchor, three of them on a chemistry where product dies out so that each key rings the partials around its own
  place. All eighteen presets are now held to the same one-minute test.
- Lock-free transport for parameters, editor edits, state restores, meters, and pictures of the field for the
  editor.
- The shared editor, the CLAP and VST3 adapters, and the tools (`cargo xtask render`, `survey`, `listen`, `bench`,
  `soak`, `package`, `install`, `abi-smoke`): see PROGRESS.md for what has been exercised.
- Repository baseline: agent and contributor instructions, ADRs 0001–0005, the implementation plan, the user guide,
  CI and release workflows with their script logic (not yet run on GitHub).

### Known shortcomings

- A held Colony note dies away on a field that has settled: it is fed only while its regions change. The three
  Colony presets on a sparse field are the quietest of the eighteen, at the top of the Output range.
- With deep or fast Scan motion the partials of a note are momentarily a little sharp or flat (a changing waveform
  moves their phases): under 0.2 Hz in five Scan presets, several hertz in Rupture, which is meant to be unstable.
- A new instance plays the default patch, in which every Motion control is off.
- Bright Scan waveforms alias at up to about −35 dB (256-point tables with linear interpolation).
