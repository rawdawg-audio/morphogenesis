# Morphogenesis — user guide

> **Written while the plugin is being finished.** Everything described here is implemented and tested, but the
> plugin is not released and **nobody has auditioned it**: statements about sound are design intent or measurements
> until the owner's listening gate (MOR-15) is done. Status: [PROGRESS.md](../PROGRESS.md).

Morphogenesis is an instrument: put it on an instrument track and play it with MIDI. Inside it a small chemical
world is simulated: a square of 64 × 64 cells in which two substances diffuse, react, are fed and removed (the
Gray–Scott model). Spots, stripes and labyrinths grow in it, move, settle or die. **That field is the sound source.**
There is one field per plugin instance; all eight voices read it, and every note you play disturbs it.

## Three things to know first

1. **Notes change the instrument.** A note-on converts some of the reactant into product around a place that
   belongs to its key (the pitch class runs left to right, the octave from the bottom of the picture upwards). The
   disturbance stays after the note ends and grows, spreads or dies by the chemistry. The same key played later is
   heard through a field the earlier notes changed. With the same seed and the same notes at the same times, a
   performance repeats exactly.
2. **The field has its own time.** It advances while the host is processing audio, at the Evolution Rate, whether
   or not a note sounds. Nothing sounds without a note. When the host stops processing (transport stopped in some
   hosts, a bypassed or suspended track), the field stops too and continues where it was.
3. **A saved project stores the recipe, not the field.** Saving stores the 41 controls, including the Seed.
   Loading starts the field again from that seed: you get the same instrument, not the grown field you had when you
   saved. Bouncing a passage from the start of a note timeline is repeatable; "resume this mature colony" is not
   something version 0.1 does.
4. **A pattern that stands still sounds still.** Many chemistries settle into a fixed pattern, and a fixed pattern
   read at a fixed place is a fixed tone. The **Motion** controls are what keeps a held note changing: they let
   the chemistry drift, move the scan path over the field, turn the direction Spectrum listens along, and let a
   held note keep disturbing the field. All of them are off in the default patch and on in the factory presets.

## The three engines

The **Engine** control chooses how the *next* note reads the field. Notes that are sounding keep theirs, so engines
can overlap; all of them read the same field.

**Scan.** A closed path is laid on the field (a circle, a figure eight or a three-lobed trace) and the field is read
along it: once around the path is one cycle of the waveform, played at the key's pitch. As the field changes under
the path, the waveform changes.

- The path's shape, size and position are timbre controls. A larger path crosses more structures and gives more
  harmonics. They never change the pitch.
- Where the path crosses nothing, there is nothing to read: a path lying in an empty part of the field is silent.
- A waveform read from a field need not contain its first harmonic. Such a note sounds an octave or more above the
  key, or ambiguous. The Pitch Anchor (below) fixes the pitch when you want it fixed.

**Spectrum.** The whole field is analysed for how much structure it has at each size, and that becomes the note's
harmonic spectrum: large structures are low harmonics, fine structures high ones (45 harmonics at most). **Spectral
Tilt** darkens it.

- Spectrum does not care *where* in the field things are, only how much structure of each size there is. Two
  different-looking fields can sound alike here; Scan would tell them apart.
- A typical pattern has most of its power around the 5th to 10th harmonic and little at the fundamental: an organ
  mixture without its 8-foot stop. Tilt and the Anchor bring the fundamental up.
- With Stereo Width, the left channel hears structure that varies left-to-right, the right channel structure that
  varies top-to-bottom.

**Colony.** The field is divided into 4 × 4 regions. Each region has a resonator, a decaying sine. At the note-on
every resonator is struck as hard as its region is full of product; after that it rings and fades (**Resonance
Decay**). Whenever a region's content changes, the level of its resonator is pulled towards how full the region is
now (**Activity Excitation**): up when the region fills, down when it empties. Its pitch and phase are left alone.

- On a field that is not changing, a Colony note is one strike that dies away, by design. **A held note keeps
  sounding only while the field keeps changing under it**: with a chemistry that never settles (Feed 0.014 to
  0.022), with the Motion drifts, or with Disturbances from the held key.
- The bottom row of regions in the picture rings resonators 1 to 4, the next row up 5 to 8, and so on to the top.
  Where product is decides which partials sound. In a chemistry where product dies out (Feed 0.010 to 0.014 with Kill about 0.052
  to 0.055), the field holds only what your notes and their disturbances put there, so each key rings the partials
  around its own place, and they change as the disturbances move outwards.
- **Inharmonicity** stretches the sixteen resonators away from the harmonic series and lets each region's fullness
  detune its own resonator. At 0 they are harmonics 1 to 16. It is the main tone control of this engine.
- Colony needs product in the field: an empty field is silent, and a strike is as loud as the regions are full.
- A Colony strike starts all sixteen partials in phase, so it is peakier than the other engines at the same
  loudness; large chords reach the output ceiling sooner.
- The regions are a coarse measure. Colony does not count or track colonies.

## The World engine

A fourth way of playing, separate from the three engines and heard **instead of** them while the **World** control
is not Off. It is not an oscillator: every sample is the displacement of one simulated body (a membrane, a stiff
plate, or sixty-four strings) at two pickups, and what moves the body is your note and a second simulated medium,
an *excitable* one, in which activity travels as fronts that cannot cross each other and need time to recover.

- A note **plucks** the body at its key's place (in the worlds that pluck) and **kicks** the medium there.
- The medium acts on the body cell by cell: it **pushes** it as fronts pass, **weighs it down** where it is raised,
  or **damps** it there, depending on the world. In some worlds the body pushes back on the medium.
- While a world plays, the field picture shows that medium (bright: raised above rest; grey: walls that do not
  conduct), taken from the audio engine like everything else.

| World | Body | What the medium does |
|---|---|---|
| Struck Rooms | membrane held along the walls of two rooms joined by two gaps, plucked | pushes it where it fires; the membrane pushes back on the medium; recovery is uneven |
| Ring Harp | 64 strings in eight pitches of a just scale, never plucked | the ring a note starts strums them (600 steps a second) |
| Spiral Harp | the same strings | six broken fronts curl into spirals that strum by themselves (400 steps a second); they grow from the Seed |
| Struck Sheet | stiff plate, plucked, rings four seconds | wakes under the hit and pushes back |
| Beaten Sheet | the same plate, never plucked | three pacemakers send rings that beat it while a note is down (800 steps a second) |
| Sinking Drum | membrane, plucked, rings three seconds | does not push: where it is raised the membrane is seven times heavier |
| Damped Drum | membrane, plucked, rings four seconds | does not push: each passing front damps the membrane under it |
| Remembering Drum | membrane, plucked | two stable states: every note leaves cells raised for good, and they weigh the membrane down |
| Burst | membrane that rings a twentieth of a second | pushes twenty times harder: you hear the fronts themselves while a key is down |
| Footsteps | membrane, never plucked | three slow pacemakers (150 steps a second) whose rings take seconds to cross |

What to know before playing it:

- **One body, one pitch.** The World engine is monophonic: the last key you play tunes the body. A chord plucks
  and kicks in several places and sounds at the last key's pitch.
- **There is a highest pitch:** about 500 Hz at 48 kHz (B4; about 460 Hz at 44.1 kHz). Higher keys play that pitch.
  The pitch you hear is a mode of the body, not always its lowest.
- **It is heavy.** Depending on the world it takes a large part of one processor core, and at small buffer sizes
  some worlds may not keep up on your machine (`docs/verification/bench-world.md` has the measurements). The
  medium runs whenever the host processes audio and a world is selected, also in silence.
- **Release** says for how long after a key the medium may still push the body (four seconds in the presets).
  The body's own ring shortens the moment the key goes up, whatever the Release, and when the release has ended
  the body rings down by itself into silence. With a short Release the worlds whose medium plays by itself
  (Spiral Harp, Beaten Sheet, Footsteps) stop as soon as you let go.
- **Three worlds follow the keyboard only in the low register.** In Struck Rooms, Struck Sheet and Burst the
  medium runs at the pitch of the key, and it cannot run faster than the sample rate allows it here: above A2
  (110 Hz, at 48 kHz) the medium stays at A2's pace, so these worlds do not rise as the keys do and Burst grows
  faint towards A4. This is a limit set for processor time and is under review (`docs/adr/0009-world-engine.md`).
- **Freeze Field** stops the medium (a note still plucks). **Seed**, changing **World**, loading a preset or a
  project, and the host's reset all start medium and body again.
- **Output** sets the level. Engine, the Scan, Spectrum and Colony controls, the Pitch Anchor, Stereo Width, the
  rest of the envelope and Velocity sensitivity do not change what a world sounds like (the chemical field and
  the voices keep running underneath, unheard, and are back the moment World is Off). Velocity scales the pluck.
- **Pitch bend** bends the body, on the channel of the last note.
- Striking a higher key while the body still rings makes the old ring quieter (the body is never given energy by
  retuning); if something drives the body far beyond normal levels it is held at the output ceiling.

Nobody has listened to the World engine in the plugin yet. Its ten presets use the settings of ten offline renders
the owner chose from. Rendered on the same phrases, four of them reproduce their render closely, three differ
mainly because nothing sounds without a note here, and three (Struck Rooms a little, Struck Sheet and Burst a
lot) differ above A2 for the reason given above: `docs/verification/world.md` has the measurements and
`docs/adr/0009-world-engine.md` the list of differences.

## The Pitch Anchor

**Pitch Anchor** blends a plain sine at the note's pitch with the field's sound. At 0 you hear the field alone,
which can be octave-ambiguous, very quiet, or exactly silent when the field has gone flat. At 1 you hear only the
sine. It is the only sound source that does not come from the field, it is visible, and it is fully off at 0. The
default is 0.2.

## When the field goes quiet

Some Feed and Kill settings let the pattern die out or flood the field evenly. A flat field has nothing for Scan and
Spectrum to read, so with the Anchor at 0 the note is held but silent. The editor says "low contrast". This is what
the chemistry does at those settings, not a fault. To bring it back: play notes (they inject), change Feed and Kill,
press **Reseed**, or turn up the Anchor. The plugin never invents a pattern or boosts a faint one.

## What changes immediately and what waits

- **Engine**, **Injection** and **Injection Radius** are read when a note starts.
- **Freeze**, **Seed** and **Scan Path** act on the next field tick (a 60th of a second); a new path or a new seed
  crossfades over the tick after that. Nothing clicks and no note restarts.
- **Attack**, **Decay** and **Release** are read when their stage begins.
- Everything else glides (10 to 40 ms). What the field or the readout uses is picked up on each tick.

## Controls

All 41 parameters are automatable in both plugin formats. Ranges and defaults are exact.

### Engine

| Control | Range | Default | What it does |
|---|---|---|---|
| **Engine** | Scan, Spectrum, Colony | Scan | How the next note reads the field |
| **World** | Off, or one of ten worlds | Off | Off: the three engines play. Any other value: the World engine is heard instead of them (see "The World engine") |

### Field

| Control | Range | Default | What it does |
|---|---|---|---|
| **Feed F** | 0.01 … 0.08 | 0.035 | How fast the reactant is replenished |
| **Kill k** | 0.045 … 0.075 | 0.060 | How fast the product is removed |
| **Diffusion U** | 0.08 … 0.24 | 0.16 | How fast the reactant spreads. Larger values make larger structures |
| **V:U** | 0.25 … 0.75 | 0.5 | The product's diffusion as a fraction of the reactant's; the editor shows the resulting Dv |
| **Evolution Rate** | 0 … 480 model-time units per second | 180 | How fast the chemistry runs. 0 stops it; notes still inject |
| **Freeze Field** | off, on | off | Stops the chemistry **and** ignores what notes would inject. Scan geometry, Field Blend and Width still work on the frozen field. Nothing is caught up when you release it |
| **Seed** | whole numbers 0 … 65535 | 2026 | Places the six starting patches. Changing it restarts the field from that seed |

Feed and Kill together decide the regime. A rough map for the default diffusion, from a survey of the solver (your
seed and your notes move the borders):

| Feed | Kill | What the field does |
|---|---|---|
| 0.014 … 0.022 | 0.047 … 0.053 | never settles: structures keep forming and breaking |
| 0.026 … 0.058 | 0.055 … 0.059 | stripes and labyrinths with strong contrast that settle within half a minute at the default rate |
| 0.034 … 0.058 | 0.061 … 0.065 | sparse, sharp, still spots |
| 0.035 | 0.060 (the default) | spots and worms that keep rearranging for some ten seconds, then slowly settle |
| 0.03 and above | 0.053 and below | product floods the field evenly within a few seconds: silent in Scan and Spectrum; in Colony one even strike, then nothing until something moves the field |
| low Feed with high Kill (for example 0.014 / 0.054) | | the pattern dies; the field stays empty |

**Reseed** (a button next to Seed) adds 1 to the seed, as an ordinary automatable edit. To restart the field *with
the same seed*: reload the preset, use the host's reset, or press Reseed and set the seed back.

### Motion

Everything here moves by itself on the audio clock, like the field: it runs while the host processes audio and stops
with it. Each moving thing has its own fixed fraction of the **Motion Rate**, so their combination does not repeat.
It is not random: the same seed and the same notes give the same performance, and a Seed change, a reset or loading
a project starts the motion over together with the field.

| Control | Range | Default | What it does |
|---|---|---|---|
| **Motion Rate** | 0.005 … 2 Hz | 0.05 Hz | The base speed of all motion. At 0.05 Hz the fastest of them takes twenty seconds for a cycle |
| **Feed Drift** | 0 … 1 | 0 | Feed swings around its setting, by up to 0.012 either way |
| **Kill Drift** | 0 … 1 | 0 | Kill swings around its setting, by up to 0.005 either way, at its own pace |
| **Diffusion Drift** | 0 … 1 | 0 | Diffusion U swings around its setting, by up to 0.08 either way: structures grow and shrink, which moves the harmonics Spectrum emphasizes |

The drifts never leave the controls' ranges. A drift that carries Feed and Kill into a region where patterns die
will kill the pattern (see the map above); the field then stays empty until it is reseeded or a note disturbs it.
The status line under the field shows the values the chemistry is using right now.

### Injection

| Control | Range | Default | What it does |
|---|---|---|---|
| **Injection** | 0 … 1 | 0.35 | How much of the reactant a note-on converts at its key's place, scaled by velocity. 0 plays the field without changing it |
| **Injection Radius** | 2 … 6 cells | 4 | The size of the disturbance |
| **Disturbance Rate** | 0 … 8 per second | 0 | How often a **held** note disturbs the field again, each time a little further from its key's place (a spiral), with the note's velocity and the current Injection and Radius. Stops when the note is released; nothing happens while the field is frozen |

Velocity always scales the injection, whatever the Velocity control (which only concerns loudness) says. With the
default Scan circle, A4 and D4 sit almost exactly on the path: playing them changes the default waveform directly.

### Scan

| Control | Range | Default | What it does |
|---|---|---|---|
| **Field Blend** | 0 … 1 | 0.65 | What Scan and Spectrum read: at 0 where the reactant is used up (smoother), at 1 where the product is (sharper). Colony always measures the product |
| **Scan Path** | Circle, Figure Eight, Trefoil Trace | Circle | The path's shape. Scan only |
| **Scan Center X**, **Scan Center Y** | 0 … 1 | 0.5 | Where the path is. The field wraps around: 0 and 1 are the same place. Scan only |
| **Scan Radius** | 0.08 … 0.45 of the field | 0.32 | The path's size. Scan only |
| **Path Orbit** | 0 … 1 | 0 | The path's centre wanders around its setting, up to a quarter of the field: the waveform changes even on a pattern that stands still. Scan only |
| **Path Spin** | −1 … 1 | 0 | Turns the Figure Eight and the Trefoil about their centre, one way or the other. Does nothing to a circle, which is the same whichever way it is turned. Scan only |
| **Path Breathe** | 0 … 1 | 0 | The path grows and shrinks around its radius, by up to half: brighter when larger. Scan only |
| **Path Morph** | 0 … 1 | 0 | Bends the path towards the next shape (Circle → Figure Eight → Trefoil → Circle) and back. Scan only |
| **Probe Cross** | 0 … 1 | 0 | A second probe, half the field away, bends where the first one reads along its path: two regions interact in one waveform. Changes the tone even without motion. Scan only |

The editor draws the path where the audio engine is reading it at that moment, and the second probe's path as a thin
line. Scan motion never changes which note you hear, but a waveform that is changing has partials that are
momentarily a little sharp or flat: in five of the six Scan presets by less than 0.2 Hz, in Rupture (which is meant
to be unstable) by several hertz. Turn Motion Rate or the depths down for a steadier pitch.

### Spectrum

| Control | Range | Default | What it does |
|---|---|---|---|
| **Spectral Tilt** | 0 … 1.5 | 0.25 | Harmonic n is scaled by n to the power of minus this. 0 leaves the field's spectrum as measured. Spectrum only |
| **Spectral Focus** | 0 … 1 | 0 | At 0 structures of every direction are averaged. Towards 1 only those lying across the Spectral Angle count (a lobe about 17° wide), so the same field sounds different from different angles. Spectrum only |
| **Spectral Angle** | 0 … 180° | 0° | The direction Spectral Focus listens along. With Stereo Width, left and right listen up to 45° to either side of it. Spectrum only |
| **Spectral Spin** | −1 … 1 | 0 | Turns the Spectral Angle by itself. Needs Spectral Focus above 0 to be heard. Spectrum only |

Spectrum's partials never move in pitch: only their strengths change.

### Colony

| Control | Range | Default | What it does |
|---|---|---|---|
| **Resonance Decay** | 0.04 … 4 s | 0.7 s | Time for a resonator to fall to 37 % of its level |
| **Inharmonicity** | 0 … 1 | 0.35 | Stretch and field-dependent detuning of the resonators |
| **Activity Excitation** | 0 … 1 | 0.65 | How strongly a change in a region pulls its resonator's level towards the region's fullness. At 0 a note is its strike and nothing more |

### Stereo, anchor, output

| Control | Range | Default | What it does |
|---|---|---|---|
| **Stereo Width** | 0 … 1 | 0.3 | Scan: left and right read two paths a little apart. Spectrum: left hears horizontal structure, right vertical. Colony: the four columns of regions are panned. 0 is exact mono (both channels identical) |
| **Pitch Anchor** | 0 … 1 | 0.2 | See above |
| **Output** | −60 dB … +6 dB | −6 dB | Output level |

Each voice has a fixed 12 dB of headroom that does not change with the number of notes, so one note is quieter than
a chord and adding notes never turns the others down. Nothing normalizes a quiet field: a faint pattern is a faint
sound. The output passes through a protective ceiling that is transparent below 0.85 of full scale and never lets
the signal exceed 0.99; the editor shows when it is working.

### Envelope

| Control | Range | Default | What it does |
|---|---|---|---|
| **Attack** | 2 ms … 10 s | 25 ms | Time to rise from silence to full level |
| **Decay** | 2 ms … 10 s | 350 ms | Time to fall from full level to the sustain level |
| **Sustain** | 0 … 1 | 0.75 | Level held while the key (or the pedal) is down |
| **Release** | 2 ms … 20 s | 1 s | Time to fade to silence after the key and the pedal are up |
| **Velocity** | 0 … 1 | 0.8 | How much key velocity changes loudness. 0 plays every note at full level |

## Playing

- **Polyphony:** eight voices. A ninth note takes the quietest releasing voice, or the oldest. The field is not per
  voice: there is one.
- **Pitch bend:** ±2 semitones, per channel. **Sustain pedal** (CC64), **all notes off** (CC123), **all sound off**
  (CC120) and **reset controllers** (CC121) work per channel.
- **No latency.** The plugin reports none and adds none.
- **Releases** can last up to 20 seconds; the plugin reports that tail to the host.
- No MPE, no per-note expression, no microtonal tuning, no tempo sync, no built-in effects. Morphogenesis is made to
  be followed by other plugins in the host.

## The editor

The window opens at 1100 × 840 and can be resized down to 780 × 520 (the lower panels then scroll) and up to
2200 × 1400. Top row: preset arrows and menu, Save / Load for your own preset files, the engine the next note will
use (or the world that plays), and Panic (silences every note; the patch and the field are not touched). Left: the field and, under it, the readout view. Middle: Engine,
World, Field, Motion, Note injection, Stereo and pitch. Right: the three engines' own controls, each labelled
with the notes it affects. Bottom: envelope, level, the output scope and meters, and the counters. Real captures
are in `docs/verification/screenshots/`.

- The **field view** shows the audio engine's own field, about 30 times a second: nothing in the picture is
  animated by the editor. You can look at the reactant (U), the product (V) or what Scan and Spectrum read (Blend).
  The six seed places, the places of recent notes and, for Scan, the left and right paths are drawn over it.
- The **Scan**, **Spectrum** and **Colony** views show the waveform the next ticks ramp to, the harmonic amplitudes
  of both channels, and the sixteen regions with how full each is and how much it just changed.
- The status line says whether the field is evolving, frozen, stopped (rate 0), has low contrast, or was paused by a
  solver fault (which should never happen with any setting; if it does, Reseed clears it and please report it), with
  the model time, the tick count and the effective rate.
- What you hear lags the picture by one tick (a 60th of a second): the sound ramps to each new readout.
- Before the host has started the audio engine the editor shows a **preview** of the seed field, labelled as such.
- Every control is a normal host parameter: drags, the mouse wheel, typed values and double-click-to-default are
  recorded as automation like any other edit.
- If the editor cannot open (no usable OpenGL), the instrument still plays and every control is available in the
  host's own parameter view.

## Presets

Eighteen factory presets, six per engine. Each one is a starting chemistry, a way of reading it and a way of
moving. The first set was heard by the owner as static and alike; this second set was made in answer and **has not
been auditioned yet**. What is claimed below is measured on one note held for a minute, not heard.

**Scan:** Bioluminescence (warm pad; a small circle that wanders and breathes), Living Reed (low lead; a turning,
bending figure eight), Labyrinth Choir (dense sustained, field only; a drifting trefoil with a second probe),
Blooming Glass (struck, remembers notes; a held note keeps planting spots), Pulsing Coral (bass on a field that
swells and collapses by itself), Rupture (harsh restless drone, field only; everything at full depth).

**Spectrum:** Harmonic Garden (organ that re-registers as the listening direction turns), Ionic Cathedral (upper
partials that fade in and out one by one), Cellular Mist (soft; takes half a minute to become something else),
Prismatic Colony (stereo shimmer, field only; left and right listen at right angles), Chemical Organ (for keys;
changes gently), Crystal Lattice (a band of harmonics that slides up and down).

**Colony** (all six are the field alone, Anchor 0): Spore Bells (a held key plants a spot a second on a field
where product dies; each rings the bell partials of its region), Metallic Habitat (the same idea with full
inharmonicity: clangs), Glass Germination (the same, almost harmonic, long ring: the tone grows outwards from the
key's place), Insectoid Cavern (a field that never settles; sixteen partials flicker), Crumbling Shell (a dry
crackle, eight disturbances a second; percussion on short notes), Symbiotic Pulse (a harmonic drone that swells and
collapses with the field over half a minute). In the first three, different keys ring different partials, and what
you played before is still in the field for a while.

In every Scan and Spectrum preset a held note changes measurably within two seconds and keeps changing; the numbers
are in `docs/adr/0006-motion.md`.

Fourteen of the eighteen have the Anchor at 0.1 or below: what you hear is the field.

**World** (ten presets, one per world, listed after the three engines in the menu): Struck Rooms, Ring Harp, Spiral
Harp, Struck Sheet, Beaten Sheet, Sinking Drum, Damped Drum, Remembering Drum, Burst, Footsteps. Each sets the
World, full Sustain, a Release of four seconds and Output −3 dB, and leaves everything else at its default (so
the World control alone steps from one to the next). They are
described under "The World engine"; **none has been auditioned in the plugin**. Struck Rooms, Remembering Drum and
Burst answer short and repeated notes; the others want notes held for seconds with room after them.

Your own presets are saved as `.morphogenesispreset` files, which hold the same 41 values and can be exchanged.
Preset files and projects saved before the World control existed (40 values) or before the Motion controls
existed (27 values) still load, with World off and Motion off, and sound as they did.

## Installing

Packages are unsigned and not released. To install a locally built package for your user only:

```bash
cargo xtask install --from dist/morphogenesis-0.1.0-linux-x86_64
```

It copies `Morphogenesis.clap` to `~/.clap` and the `Morphogenesis.vst3` folder to `~/.vst3` on Linux (on Windows:
`%LOCALAPPDATA%\Programs\Common\CLAP\` and `%LOCALAPPDATA%\Programs\Common\VST3\`), verifies the package first,
and refuses to overwrite an installed copy unless you pass `--force`; a forced install that fails leaves the
installed copy in place. Other folders: `--clap-dir`, `--vst3-dir`. No administrator rights are needed; `INSTALL.txt`
in the package says the same for copying by hand.

## Known limitations

- A project restores the recipe, not the grown field (above).
- The World engine is monophonic, has a highest pitch near 500 Hz at 48 kHz, is heavy on the processor and has
  not been auditioned in the plugin ("The World engine").
- The field only advances while the host processes audio.
- A held Colony note dies away on a field that has settled (above): that is the engine, not a fault. Its three
  sparse presets (Spore Bells, Metallic Habitat, Glass Germination) are the quietest of the eighteen and already
  sit at the top of the Output range.
- Colony's average tone depends mostly on Inharmonicity; its presets differ more in how they move and in which
  partials the field lets through. In the top two octaves the upper partials are masked and they sound more alike.
- A new instance plays the default patch, in which every Motion control is off: a still pattern sounds still
  until you load a preset or turn Motion up.
- Presets differ more in how they move than in their average tone: the Spectrum presets all emphasize harmonics
  3 to 7 of the note, because a chemical pattern has one characteristic size.
- Motion is a sum of fixed slow sines: it never repeats exactly, but it is not random and not tempo-synced.
- Bright Scan waveforms carry some aliasing (measured at about 35 dB below the signal in the worst case found, 50 dB
  and more typically).
- Windows packages built on the development machine are GNU builds; MSVC builds come from CI.
