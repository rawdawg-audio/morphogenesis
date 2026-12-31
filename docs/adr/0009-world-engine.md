# ADR 0009 — The World engine: an excitable medium that moves a body

Status: **implemented in the plugin; not heard there by anyone yet** · 2026-12-31 (the medium's rate limit decided
by the owner the same day: five steps per sample)
Code: `crates/core/src/world.rs` (the engine), `crates/core/src/engine.rs` (the hook), `crates/core/src/params.rs`
(parameter 140), `crates/core/src/state.rs` (document version 3), `crates/core/src/presets.rs` (`WORLD`),
`crates/editor/src/ui.rs` and `field_view.rs` (the control, the picture). Tests: `crates/core/tests/mor14_world.rs`
(a test target's number; the TDD's gate MOR-14 is the host gate and is something else), the unit tests of
`world.rs`, `mor07_state`, `mor08_editor`. Evidence: `docs/verification/world.md` (the renders against the scenes
they come from), `docs/verification/bench-world.md` (cost).

## Why

The owner rejected the three engines by ear three times (ADR 0006, ADR 0008) and then chose, from the fifth round
of the offline experiments of ADR 0008 (`cargo xtask excitable --round 5`, `artifacts/excitable5/`), a different
kind of instrument: **an excitable medium that pushes, weighs down and damps a simulated body**. The owner asked for
it to be built into the plugin end to end with those ten scenes as presets, without retuning the classic presets,
without other new parameters and without further experiments.

## Decision

A fourth way of playing, the **World engine**, selected by one new parameter and heard *instead of* Scan, Spectrum
and Colony while it is on. Nothing of the three engines, the Gray–Scott field or their constants changes.

* **The medium** is FitzHugh–Nagumo on the 64×64 torus (`u' = D∇²u + u − u³/3 − v + I + s`,
  `v' = ε(u + 0.7 − βv)`, `D = 0.2`, Euler step 0.2), with walls, pacemakers, uneven recovery or two stable
  states, depending on the world.
* **The body** is a membrane, a stiff plate or sixty-four ring strings in eight pitches of a just scale. A note
  plucks it at the key's place (in the worlds that pluck) and kicks the medium there; the medium acts on the body
  cell by cell (it pushes by what each cell changed, weighs by how far a cell is raised, damps where it is raised);
  in some worlds the body's displacement, through `tanh`, is a stimulus to the medium.
* **The sample** is the body's displacement at two pickups. There is no oscillator, table, anchor or LFO in it.
* **Ten worlds**, with the settings of the ten scenes: Struck Rooms, Ring Harp, Spiral Harp, Struck Sheet, Beaten
  Sheet, Sinking Drum, Damped Drum, Remembering Drum, Burst, Footsteps.

Single precision, a fixed order of arithmetic, no library function on the audio path, every array allocated in
`World::new`.

### Identity

* Parameter **`world`**, ID **140**, stepped 0…10, default 0 (`Off`), names from `mor_core::world::NAMES`,
  automatable, a named list in both formats. `PARAM_COUNT` is 41.
* State document **version 3** and preset document version 3: 41 keys. Versions 2 (40 keys) and 1 (27 keys) are
  still read, strictly (exactly their keys), with the parameters they did not have at their defaults: an older
  document loads with World off, which is the sound it had. Version 3 is what is written.
* Ten presets, one per world, in `presets::WORLD`, apart from the eighteen of `presets::FACTORY` (which are
  unchanged, as is everything `mor11_factory` holds about them). The editor's menu lists them in a group of their
  own after the three engines; the arrows go through all twenty-eight. Each sets World, Sustain 1, Release 4 s and
  Output −3 dB, and nothing else (so the World control alone steps from one to the next).

### The hook in `Engine`

* **Notes go through the voice bank as always**: ledger, pedal, envelopes, note ends, steals. While a world plays,
  the voices run **unheard**; they are what tells the world about the note:
  * **a key is down** (some voice is before its release): the body rings its full time; after it, a third of
    that, as in the scenes;
  * **a note sounds** (down or in its release): the medium may push the body. In the scenes the medium pushed all
    the time; in the instrument nothing sounds without a note, so **the Release parameter is how long after a key
    the medium still pushes**. The presets' four seconds carry it across the gaps of a phrase.
* **An admitted note-on strikes the world**: the body takes that key's pitch and that channel's pitch bend; a
  frozen medium is not kicked (the body is still plucked).
* **While `world` is not 0, the sample is the world's**, through the same Output gain, finite check, meters and
  0.99 ceiling. Attack, Decay, Velocity sensitivity, Anchor and Width do not act on it.
* **Freeze stops the medium** (and its clock: nothing is caught up).
* **A change of World, a change of Seed, a state load and a reset** put medium and body in their starting state,
  at the sample they arrive at (the field's own restart waits for its next tick, as before).
* **Cuts stop the body**: the panic button, a refused call, a full ledger, and an all-sound-off or a choke that
  leaves no voice.
* **The picture**: a frame published while a world plays has the flag `WORLD`, where the medium conducts in its
  `u` cells and how far each cell is raised in its `v` cells. The editor draws that (walls in grey) and says so.
  The frame's layout and length are unchanged.
* The Gray–Scott field keeps ticking underneath (about one per cent of a core); switching World off under a held
  note gives the voice that carried it back at that sample.

## Invariants

1. With World off the engine's output, field and state are bit for bit what they were (`mor14`: a version 2
   document and a default engine play identically; all earlier suites unchanged).
2. Output and note ends are the same for every block partition, with every event the hook touches
   (`mor14::output_and_note_ends_do_not_depend_on_the_block_partition`, `mor05_timeline`'s random timelines, which
   now include World).
3. No allocation or free on the audio path, a change of world, a reseed, a load, a reset, a panic and a refused
   call included (`mor14`, `mor06_realtime`).
4. Output finite and at or below 0.99; exactly 0.0 when no note sounds and the body is still, whatever the medium
   does; exactly 0.0 before the first note.
5. `is_idle()` is false while a world's medium runs or its body moves, and true once the medium is frozen, the
   body still and nothing else pending. `tail()` covers the release plus `RING_OUT_SECONDS` (32 s).
6. **A new note never adds energy to the body by retuning it.** A body that becomes stiffer is scaled by the root
   of how much stiffer.
7. **The medium stays in the range where its step is stable**: a kick never lifts a cell above 4.
8. **The body is bounded**: its displacement times the world's output scale never passes 32 (looked at every
   sixteenth sample); a body that is not a number restarts the world.
9. **No subnormal numbers**: a body whose largest displacement is below 1e-20 is set to rest, also under a held
   note (seventy seconds of one key on Remembering Drum would otherwise reach them).
10. A state is still a recipe: nothing of the medium or the body is saved.

## Failure model

| What happens | What the engine does |
|---|---|
| Many kicks on one place (a chord on one key, a note storm, overlapping start patches of some seed) | The kick is capped (invariant 7); the medium goes on |
| Something pumps the body (a storm of full-range bend jumps; mass that comes and goes under a moving membrane) | The body is held at the bound (invariant 8) and is heard as the output ceiling, counted by the meter's protection counter; it recovers by itself |
| A value in the body that is not a number (not expected: the two bounds exist so that it cannot happen) | The world starts anew, silently, within sixteen samples |
| A sample that is not finite reaches the output stage (not expected) | Silence, every note ended, the world started anew, `output_faults` counted |
| A refused call | Notes and body dropped, the medium stays on its timeline |

## Where the plugin differs from the offline scenes

Measured in `docs/verification/world.md`: each preset rendered on the phrase of its scene, against the scene's
file. Six presets reproduce their scenes (Struck Rooms, Ring Harp, Sinking Drum, Damped Drum, Remembering Drum
and Burst: 0.0 to 0.5 dB in the average third-octave band), Struck Sheet is within 2.6 dB, and the three whose
medium plays by itself have their scenes' spectra and other level envelopes. The differences, and why:

1. **The medium's rate limit: decided by the owner on 2026-12-31.** In Struck Rooms, Struck Sheet and Burst the
   medium is clocked by the key (one step per sample on A2 at 48 kHz, in proportion to the pitch). The scenes had
   no limit: on the keys of their phrases the medium ran up to 4.8 steps per sample. `world.rs` first limited it
   to one step per sample, for cost, and that was handed to this work as an accepted limitation; its audible
   price was not known then. It is the medium's rate that carries the pitch and the level of what it pushes, so
   above A2 these worlds did not rise as in the scenes and Burst lost its level: against its scene, 7 dB down on
   A3, 8 dB on C4, **30 dB on A4 and 24 dB on C5**; Struck Sheet 10 to 13 dB down on E4, C4 and A4. Shown these
   numbers, the owner said to raise the limit. **It is five steps per sample** (`STEPS_PER_SAMPLE_MAX`): just above
   B4 at 48 kHz, which is as high as the body itself goes, and enough for every key of the scenes. With it Burst
   is within 0.7 dB of its scene on every note, Struck Rooms within 0.4 dB in the average band, Struck Sheet
   within 2.6 dB. **The price is processor time in proportion to the pitch** on those three worlds (the medium's
   work twice on A3, four times on A4, five times from B4 up): see Cost. Above B4 the medium, like the body,
   stays at B4's pace.
2. **Nothing sounds without a note.** In the scenes the medium pushed the body all the time, so the worlds whose
   medium plays by itself (Spiral Harp, Beaten Sheet, Footsteps) and the back-coupled ones also sounded before the
   first note, between notes and after the last. In the instrument the medium pushes from a note-on until the end
   of that note's release (four seconds in the presets) and the output is exactly silent otherwise.
3. **Retuning (invariant 6).** In the experiment a new key simply changed the tension. Found by the soak suite:
   that multiplies what a ringing body holds (an octave up is four times its stored energy), so alternating two
   far keys pumped the body exponentially (2·10³⁷ within seconds of random input; an octave tremolo does the
   same in ordinary playing). The plugin scales the body when it becomes stiffer. Audible consequence: when a
   higher key is struck while the body still rings, the *old* ring is quieter than in the experiment (by up to
   the pitch ratio); the new pluck is unchanged. Downward steps and repeated keys are as before.
4. **Single precision**, and **the free body's slide taken out every sample** (both already in `world.rs` before
   this work). The chaotic worlds (the spirals of Spiral Harp, Burst) therefore do not repeat their scene sample
   for sample; their spectra do (0.8 dB for Spiral Harp).
5. `tanh` is Lambert's continued fraction to its third term, within 1 % of the library's (a unit test holds it).
   (Before this work it was `w/(1+|w|)`, which is 34 % off at 1; with it the first note of Burst correlated 0.81
   with the scene's, now 0.975.)
6. Residual motion below the stillness threshold is dropped when a note ends; a frozen medium's clock does not
   run and a note does not kick a frozen medium; the bounds of invariants 7 to 9. None of these is reached by
   the scenes' phrases.

## Accepted limitations

* **One body, one pitch.** The World engine is monophonic: the last key played tunes the body. Chords pluck and
  kick at several places and all sound at the last key's pitch.
* **Pitch ceiling.** The body's lowest mode is one wavelength across 64 cells; the largest tension its time step
  carries (0.45) puts that at `0.67 · f_s / 64`: **about 503 Hz at 48 kHz** (B4), 462 Hz at 44.1 kHz, 2 kHz at
  192 kHz. Higher keys play the ceiling. The harp's upper strings reach their own limit earlier. So the same key
  can sound different at different sample rates near the top; below the ceiling the body's pitch is the key's.
* **A medium clocked by the key is stepped at most five times per sample** (item 1 above): Struck Rooms, Struck
  Sheet and Burst follow the key up to just above B4 at 48 kHz (about 505 Hz also at 44.1 kHz; an octave more at
  96 kHz), and **cost more the higher the key**.
* **The heard pitch is a mode of the body, not always its lowest.** Which modes are loud depends on where the key
  plucks and where the pickups are (`mor14` measures the √2 mode as the loudest low partial of a plucked membrane
  on A2).
* **Cost.** Heavy: see below. The medium runs whenever the host processes and a world is selected, also in
  silence; the body is computed while a note sounds or the body still rings.
* **Not sample-rate independent.** The body's grid is fixed, so its partials' damping and the plate's stiffness
  cap move with the rate; nothing was measured at rates other than 48 kHz beyond boundedness (the fuzz and soak
  suites run World at 44.1, 48 and 192 kHz).
* **A change of World or Seed costs up to about a millisecond on the audio thread** (the layout and the start
  state are written anew: bounded work, no allocation). Automating World or Seed quickly while a world plays is
  expensive and restarts the world each time.
* **A state load restarts the world**, like the field: a ringing body is still after it, and a host's Undo is a
  state load.
* **The classic controls do nothing audible while a world plays**, and the readout views still show the
  Gray–Scott field's readouts.
* Velocity scales the pluck only; the medium gets most of a full kick at any velocity. The worlds that are never
  plucked (the two harps, Beaten Sheet, Footsteps) therefore hardly respond to velocity.
* In Struck Rooms a note's kick does not start a front that crosses the rooms: the raised cells are gone about
  twenty units of the medium's time after the note (measured; the scene's medium is the same).

## Verification

* `world.rs` unit tests (6): every world sounds, is bounded, repeats bit for bit and ends in exact silence; a
  frozen medium changes what is heard; retuning alone never raises the level beyond what a slacker body explains,
  and a body set far outside or to NaN is brought back; a held note does not decay into subnormal numbers;
  nothing below the stillness threshold is kept; the feedback is `tanh` within 1 % and never a subnormal number.
* `mor14_world` (12, production `Engine`, the ten presets): sound from a note inside the ceiling and exact silence
  before it; bit-identical output and note ends across seven partitions with notes, bends, pedal, Freeze, Seed,
  World changes and a state load; zero allocations and frees; ring-out to exact silence inside the stated tail,
  and idle exactly when frozen and still; Freeze heard; the key, the bend of the note's channel and the ceiling
  measured on a plucked membrane; a load, a reset and a Seed restart the world bit for bit; a version 2 document
  loads with World off and plays the classic engine unchanged; the published frame is the medium; cuts; the ring
  follows the key and the push follows the release; Burst keeps its level from A2 to C5 (the medium keeps the
  key's pace); a thousand kicks on one key.
* `mor07_state` (18): version 3 bytes pinned, version 2 and 1 read strictly.
* `mor08_editor` (32): the World control, the preset group, the arrows over 28 presets, the picture cell for cell.
* `mor09_clap_abi`, `mor10_vst3_abi`: 41 parameters, the named list, state through the real entry points.
* The fuzz and soak suites (`mor05_timeline`, `mor06_realtime`, `mor12_resilience`) draw World like every other
  parameter; they found the retuning pump.
* 24 mutants in `scripts/mutation_check.py` (group "ADR 0009"), each killed by the test that is meant to guard it.
* **Not verified:** how any of it sounds in the plugin (MOR-15: only the owner listens); real hosts; Windows
  beyond CI; real-time behaviour on an audio device; a quiet-machine benchmark.

## Cost

`docs/verification/bench-world.md` (`cargo xtask bench --world-only --seconds 10`) is regenerated with the code and
says which worlds missed the deadline in the run it records. The World engine has no cost target in the TDD; the
numbers are measurements, not a pass.

**The machine was never quiet on 2026-12-31** (load average 10 to 70 from other sessions): wall-clock figures of
that day say as much about the machine as about the plugin. Two measures:

1. **Against one Gray–Scott substep timed in the same run** (`cargo run --release -p morphogenesis-core --example
   world`; a substep took 10 to 14 µs on this machine when it was quieter, and one sample at 48 kHz is 20.8 µs, so
   one substep per sample is roughly half to two thirds of a core: **an estimate**):

   | World | Substeps per sample |
   |---|---:|
   | Footsteps | 0.28 |
   | Remembering Drum, Damped Drum | 0.38, 0.42 |
   | Spiral Harp, Ring Harp, Sinking Drum | 0.46, 0.52, 0.54 |
   | Beaten Sheet | 0.83 |
   | Burst, Struck Rooms, Struck Sheet over a phrase on A2, E3 and A3 | 0.79, 1.14, 1.80 |

   | One held note on | A2 | A3 | A4 | C5 | C6 |
   |---|---:|---:|---:|---:|---:|
   | steps of the medium per sample | 1 | 2 | 4 | 4.8 | 5 |
   | Struck Rooms, substeps per sample | 0.92 | 1.53 | 3.58 | 3.68 | 4.25 |
   | Struck Sheet | 1.54 | 2.30 | 3.89 | 4.04 | 4.72 |
   | Burst | 1.55 | 1.96 | 3.42 | 4.68 | 4.51 |

   The figures of one run differ by a quarter between runs. They say: the seven worlds with a fixed medium rate
   take roughly an eighth to half of a core; **the three clocked by the key take about half to one core on A2,
   one to one and a half on A3, and two to three cores' worth on A4 and above, which one audio thread does not
   have.**

2. **Wall clock per 256-frame block** (`bench-world.md`; load average 16 to 27 during the run; the classic reference
   case of the same run took 4.0 times its quiet-machine mean, 967 µs against the 240 µs of `bench.md`): on A2,
   mean time per block 57 to 68 % of the 5.333 ms deadline for Spiral Harp, Sinking Drum, Ring Harp, Footsteps and
   Damped Drum, 108 to 114 % for Struck Rooms, Beaten Sheet and Remembering Drum, 155 % for Burst and 208 % for
   Struck Sheet; **every world had blocks over the deadline** (34 of 1875 for Ring Harp, 1843 of 1875 for Struck
   Sheet). On higher keys the three key-clocked worlds missed it on every block: 160 % (Struck Rooms), 239 %
   (Burst) and 406 % (Struck Sheet) on A3, and 380 to 570 % on A4 and C5.

**What follows.** With the medium keeping the key's pace (the owner's decision), Struck Rooms, Struck Sheet and
Burst are their scenes and are **not playable in real time above about A2 to A3 on this machine**; offline renders
are unaffected. Nothing here shows that any world plays in real time at a small buffer: a benchmark on a quiet
machine is open. Ways to bring the cost down that were not tried: a medium step built for the processor's wider
vectors (the build is for baseline x86-64), a lower limit (2 follows the key to A3), or a coarser medium for high
keys (which would not be the scenes' medium).
