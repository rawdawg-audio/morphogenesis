# ADR 0009 — The World engine: an excitable medium that moves a body

Status: **implemented in the plugin; not heard there by anyone yet; one decision open for the owner (the medium's
rate limit, below)** · 2026-12-31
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
file. Three presets reproduce their scenes to within 0.2 dB in every third-octave band (Ring Harp, Sinking Drum,
Damped Drum) and Remembering Drum to within 1.6 dB. The others differ, for these reasons:

1. **The medium's rate limit: the largest difference, and the owner's to decide.** In Struck Rooms, Struck Sheet
   and Burst the medium is clocked by the key (one step per sample on A2 at 48 kHz, in proportion to the pitch).
   The scenes had no limit: on the keys of their phrases the medium ran up to 4.8 steps per sample. `world.rs`
   limits it to one step per sample (`STEPS_PER_SAMPLE_MAX`), which was set for cost before this work and given
   to it as an accepted limitation. **Its audible price was not known then.** It is the medium's rate that
   carries the pitch and the level of what it pushes, so above A2 these worlds do not rise as in the scenes, and
   Burst loses its level: against its scene, 7 dB down on A3, 8 dB on C4, **30 dB on A4 and 24 dB on C5**; Struck
   Sheet is 10 to 13 dB down on E4, C4 and A4 and its spectrum there differs from the scene's by 19 to 23 dB in
   the average third-octave band. With
   the limit lifted (an experiment, not committed) Burst is within 0.7 dB of its scene on every note and 0.5 dB
   in the average band, Struck Rooms within 0.5 dB, Struck Sheet within 4.2 dB. Lifting it costs processor time
   in proportion to the pitch (4.8 times the medium's work at C5), on worlds that already take a large part of a
   core. Options: (a) keep 1 and accept that these three worlds are instruments of the low register; (b) raise
   the limit to 2, 3 or 5; (c) a larger Euler step for higher keys, which is cheaper but is not the medium of the
   scenes and is stable only up to about 2.5 times (untested). **Nothing was decided here.**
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
* **The medium is stepped at most once per sample** (item 1 above): Struck Rooms, Struck Sheet and Burst follow
  the key only up to A2 at 48 kHz (lower at lower rates, higher at higher rates).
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
* `mor14_world` (11, production `Engine`, the ten presets): sound from a note inside the ceiling and exact silence
  before it; bit-identical output and note ends across seven partitions with notes, bends, pedal, Freeze, Seed,
  World changes and a state load; zero allocations and frees; ring-out to exact silence inside the stated tail,
  and idle exactly when frozen and still; Freeze heard; the key, the bend of the note's channel and the ceiling
  measured on a plucked membrane; a load, a reset and a Seed restart the world bit for bit; a version 2 document
  loads with World off and plays the classic engine unchanged; the published frame is the medium; cuts; the ring
  follows the key and the push follows the release; a thousand kicks on one key.
* `mor07_state` (18): version 3 bytes pinned, version 2 and 1 read strictly.
* `mor08_editor` (32): the World control, the preset group, the arrows over 28 presets, the picture cell for cell.
* `mor09_clap_abi`, `mor10_vst3_abi`: 41 parameters, the named list, state through the real entry points.
* The fuzz and soak suites (`mor05_timeline`, `mor06_realtime`, `mor12_resilience`) draw World like every other
  parameter; they found the retuning pump.
* 23 mutants in `scripts/mutation_check.py` (group "ADR 0009"), each killed by the test that is meant to guard it.
* **Not verified:** how any of it sounds in the plugin (MOR-15: only the owner listens); real hosts; Windows
  beyond CI; real-time behaviour on an audio device; a quiet-machine benchmark.

## Cost

`docs/verification/bench-world.md` (`cargo xtask bench --world-only`) is regenerated with the code and says which
worlds missed the deadline in the run it records. The World engine has no cost target in the TDD; the numbers are
measurements, not a pass. On 2026-12-31, in the run recorded there (the final code; load average 10 to 18 from other sessions; the classic reference case of the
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
