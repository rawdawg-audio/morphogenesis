# ADR 0008 — The dynamics as the sound: three offline experiments

Status: exploratory; **nothing adopted, nothing in the plugin** · 2026-12-30
Code: `xtask/src/dynamics.rs` (`cargo xtask dynamics`, the first round), `xtask/src/excitable.rs` (`cargo xtask
excitable`, the second; `--round 3` and `--round 4`), `mor_core::analysis::pitch`. Evidence: `docs/verification/dynamics.md`,
`docs/verification/excitable.md` and its `-round3`, `-round4`, the files in `artifacts/dynamics/` and
`artifacts/excitable*/` (not committed;
the commands regenerate them).

## Why

The owner's third listening (2026-12-30, the set with Colony rebuilt): most presets **evolve in pitch**, which was
never the objective ("they should evolve in tone, not in pitch"); the instrument **sounds like an ordinary
synthesizer**; and the reason given: "you are completely throwing away what could produce an interesting sound,
which is the dynamics of the underlying physical phenomena".

That is a verdict on the architecture, not on preset values. By construction, Scan is a table oscillator whose
table is read from the field sixty times a second and crossfaded, Spectrum is an additive oscillator whose
harmonic levels are a radial average of the field, and Colony is a bank of sixteen resonators that follows
sixteen regional averages. Each reduces the field to a slow summary; what reaches the ear is an oscillator with
slowly moving settings. Motion (ADR 0006) then moved those settings with sums of sines, which is what a
modulation matrix does. The held-note test of `mor11_factory` rewarded spectral movement and had no requirement
that the pitch stay on the key; two of its floors (the centroid range, the flux) were met partly by overtones
taking turns, which is heard as pitch.

## The owner's direction

Stop adding parameters, retuning presets and extending the existing sonification architecture. Build three
isolated experimental prototypes: accelerated temporal sonification, event-driven resonator excitation, and a
coupled reaction–diffusion/acoustic wave simulation. Render 60-second samples of each before integrating
anything. No conventional LFOs, pitch anchors, independently running oscillators or artificial modulation.
Compare each against a frozen-field control: the contribution of the evolving system must be unmistakably
audible. Investigate other dynamical systems if Gray–Scott cannot sustain complexity. Audible novelty, diversity
and emergent behaviour come before compatibility, parameter count, preset quantity and test coverage in this
phase. Nothing is integrated until the owner has auditioned it.

Until the owner decides otherwise the plugin, its presets and its tests stay as they are at `b880118`.

## The experiments (`xtask/src/dynamics.rs`)

Every sample is either the state of a simulated medium or a passive resonator that the medium struck. All play
one phrase (A2, E3, A3, A2, about 14 s each, a second of nothing between). A note-on disturbs the medium at the
key's place, as in the instrument.

1. **`time`: accelerated temporal sonification.** The medium is stepped fast enough for its evolution to be
   audio; the output is its state at two fixed places (left, right), with the mean removed. The key sets how fast
   time runs: a medium with a period of its own is clocked so that its period is the key's, one without runs
   48 000 steps a second on A2 and in proportion elsewhere. Releasing the key stops time.
2. **`events`: event-driven resonator excitation.** The medium runs 2400 steps a second. When a cell's activity
   crosses 0.3 (a front arrives or leaves), a passive bank of resonators at the harmonics of the held key is
   struck: as hard as the cell changed in that step, at the moment inside the step when it crossed, with the
   harmonic weights of a string plucked at the cell's height, to the left or right by the cell's column.
3. **`coupled`: a membrane coupled to the medium.** A wave equation on the same 64×64 torus (leapfrog, one step
   per sample; the key sets the wave speed so that the lowest mode is the key) is pushed, cell by cell, by how
   much the medium changed in its last step; the membrane's displacement (bounded by `tanh`) is added to the
   stimulus of FitzHugh–Nagumo and Ginzburg–Landau cells. Gray–Scott is coupled one way only: the production
   solver has no per-cell input. A note-on also plucks the membrane.

Systems: Gray–Scott through the **production solver** (restless: Feed 0.018, Kill 0.047; growing: 0.030, 0.057);
FitzHugh–Nagumo (oscillating: I 0.5, ε 0.3; excitable: I 0, ε 0.08), the Brusselator (a 2, b 6.5) and the complex
Ginzburg–Landau equation (b 2, c −1.2 and −0.7: every cell oscillates and, past the Benjamin–Feir line, the field
never synchronises), by plain Euler steps. **Control:** the same render with the medium frozen once the first note
has begun, written at the gain of its partner.

## What was measured (not heard)

`docs/verification/dynamics.md` holds the table. The pitch columns come from a model (subharmonic summation,
`analysis::pitch`, tested on signals whose answer is known), not from a listener.

* **A medium that synchronises is an oscillator.** Accelerated time on FitzHugh–Nagumo and the Brusselator gives
  a tone exactly on the key that does not change (flux 0.00 to 0.12, one degree of freedom): the whole field
  locks to one period. Novel in mechanism, ordinary in result.
* **A medium that does not synchronise has no pitch of its own.** Gray–Scott in its restless regime and
  Ginzburg–Landau turbulence, accelerated, are noise with a colour: 52 to 70 % of the energy off any harmonic
  grid, the pitch model jumping about 600 times a minute.
* **A passive resonator struck by such a medium is on the key and keeps changing.** Events from Ginzburg–Landau
  turbulence: on the key in 98 % of the windows, flux 0.32, the level at the end of a 14-second note 2 dB above
  its start; from restless Gray–Scott: 91 %, flux 0.27, but 24 dB down by the end of the note; the membrane
  pushed by restless Gray–Scott keeps its level, with the pitch model moving between the membrane's modes (a
  torus membrane is a drum: its modes are not harmonics).
* **The controls are silent.** With the medium frozen: exact silence in `time`; one strike that decays in
  `events` (57 dB down by the end of the note) and in `coupled` (156 dB down).
* **Two failures.** Coupled to the membrane, excitable FitzHugh–Nagumo goes quiet (its waves die out once the
  first disturbance has passed: 49 dB below the others, hardly above its own control) and oscillating
  FitzHugh–Nagumo locks into a static tone that is not the key.
* **Gray–Scott.** As a source of events at 2400 steps a second it fades within a note; at audio rate it is a
  steady noise source. Whether that is "insufficient" is the owner's ear to say; Ginzburg–Landau turbulence is
  the system here that stays busy indefinitely.

Cost, for later: the production solver at one step per sample is about 0.7 of a core at 64×64 (14 µs a step);
2400 steps a second is about 3 %; the membrane and the resonator banks are small. None of this was built for real
time.

## What the owner heard, and the second round (`xtask/src/excitable.rs`)

The owner auditioned the first round and named two renders as the most interesting, both on the **excitable**
FitzHugh–Nagumo medium: `events--fitzhugh-nagumo-excitable` and `coupled--fitzhugh-nagumo-excitable`. The
measurements above had ranked both low (the first "not on the key", the second a "failure" because it goes
quiet). **The measures were wrong about what matters**, and the owner then said so in terms: pitch accuracy and a
steady level are not proxies for musical quality; silence, intermittent activity, inharmonicity and
unpredictable transients are wanted. The direction for the second round: develop those two; investigate
heterogeneous excitability, refractory periods, spiral formation, collisions, obstacles, boundary conditions and
two-way acoustic coupling; a diverse set of offline renders (sustained textures, rhythmic bursts, isolated
percussion, evolving resonances, emergent polyrhythms), each owing its behaviour to the simulated dynamics;
nothing integrated yet.

What is in the two chosen files, measured afterwards:

* **Events.** The strongest thing in the spectrum is not the resonators' key but a harmonic series on 129.5 Hz:
  a front crossing one column of cells after another, 18.53 steps apart at 2400 steps a second. It is the pitch
  of the wave's own speed over the grid, filtered by the resonators of whichever key is down, with a pulse every
  100 ms from the spirals' turning and a wide stereo image (a strike is panned by its column).
* **Coupled.** Each note is a pluck of the membrane (a torus membrane: partials at 1, √2, 2, √5 … of the key)
  whose first two seconds are almost the control's, followed by a tail that the control does not have: the
  medium keeps pushing the membrane for another twelve seconds, 13 to 30 dB under the pluck, throbbing 13 times
  a second.

The second round (`cargo xtask excitable --out artifacts/excitable`, 17 renders of 60 s with a frozen control
each in `controls/`; `docs/verification/excitable.md`) gives the medium a layout: recovery rate (the refractory
time) that varies over the field; cells that do not conduct, as obstacles and as walls with gaps (no-flux edges,
which in the coupled renders can clamp the membrane too); and pacemakers, patches of the same medium whose
constant stimulus is above the oscillation threshold, which fire by themselves. Notes either send a ring from
their key's place or plant a broken front there; one phrase is four long notes, the other thirty-one short ones
at uneven distances, some too close together for the medium to have recovered. What the renders do, measured on
the files (level over time, share of silence, repeating periods of the envelope):

| Aim | Renders | What was found |
|---|---|---|
| Isolated percussion | `events--single-rings`, `events--rings-in-rooms`, `coupled--struck-membrane-wakes-the-medium`, `coupled--struck-in-rooms` | each note is one event that dies; the coupled pair is silent a fifth of the time; a hit soon after another meets refractory cells and comes out different |
| Rhythmic bursts | `events--one-pacemaker`, `coupled--pacemakers-beat-the-membrane` | a pulse every 170 ms at 2400 steps a second, every 260 ms through the membrane at 800 |
| Emergent polyrhythms | `events--two-pacemakers-two-rooms`, `events--three-pacemakers`, `events--spirals-on-obstacles` | two rooms: periods of 580 and 700 ms side by side; three pacemakers in one medium: 200, 250 and 380 ms, weaker, because rings annihilate where they meet and the fastest source takes ground |
| Sustained textures | `events--uneven-medium`, `coupled--two-way-uneven`, `coupled--spirals-on-obstacles` | continuous, with no strong repeating period in the uneven medium (the most irregular of the set) |
| Intermittent | `events--graded-medium-notes-plant-spirals` | silent half of the time: a planted front lives a few seconds and dies |
| A pitch from the waves | `events--waves-at-the-key` | the medium's clock follows the key so that the front tone lands on the note |
| Evolving resonances | `coupled--slow-medium-two-way` | **not what was aimed at:** it locks into a perfectly regular pulse every 50 ms |

Not achieved or not examined in this round: spirals were not verified to pin to the obstacles (only that the
render differs from the plain one); nothing here was searched, every scene was set once or twice; the coupled
`as-chosen` is a rebuild (the medium now also runs between notes and its push is spread over the samples of a
step), not the first round's file bit for bit, while the events `as-chosen` has the same strike count as the
first round's.

## The owner's ranking of the second round, and rounds three and four

The owner ranked all seventeen renders of the second round (2026-12-30):

| Verdict | Renders |
|---|---|
| Most interesting | `coupled--as-chosen`, `coupled--pacemakers-beat-the-membrane`, `coupled--struck-in-rooms`, `coupled--struck-membrane-wakes-the-medium`, `events--one-pacemaker` |
| **The standout: "most interesting, otherworldly"** | `coupled--struck-in-rooms` |
| Interesting | `coupled--spirals-on-obstacles`, `events--as-chosen`, `events--three-pacemakers` |
| Mild | `coupled--two-way-uneven`, `events--spirals-on-obstacles`, `events--two-pacemakers-two-rooms`, `events--uneven-medium` |
| Almost inaudible | `coupled--slow-medium-two-way`, `events--waves-at-the-key` |
| Not interesting | `events--graded-medium-notes-plant-spirals` |

What that says, measured on the files afterwards. Four of the five at the top are coupled renders, and all five
are made of separate events: hits, thumps, pulses (4 to 19 onsets a second, peaks 15 to 25 dB over the average).
The continuous textures are all "mild". The two "almost inaudible" ones have 67 and 93 % of their energy below
200 Hz: scaling files to a common RMS had left them 12 to 16 dB down in A-weighted level, so later rounds are
scaled by A-weighted level. (One of the top five is as bass-heavy, so that is not the whole story.)

What is in the standout (`struck-in-rooms`) that its open-torus sibling lacks: the walls clamp the membrane, so
its partials are a dense set that are not harmonics and change with where it is struck (1.10, 1.41, 2.24, 2.68,
2.97, 3.62 … of the key against 1.41, 2.24, 3.00, 3.60 …); and after a hit the sound **moves from the struck room
to the other** through the gaps (the far pickup is 2.4 dB under the near one in the first 150 ms and 2.5 dB over
it from half a second on). In both, the medium supplies about half of the signal. Repeats of one hit are identical:
the medium has recovered in between.

**Round three** (`cargo xtask excitable --round 3`, `docs/verification/excitable-round3.md`, 18 renders): what was
ranked highest, further. *Struck:* the two references, a slow medium that answers a hit, a boxed square drum, a
drum pinned by obstacles, long refractory times, a long ring. *Beaten:* the reference, one slow pacemaker (a beat
every 500 ms), two drums in two rooms, pacemakers that hear the membrane, pacemakers played against with hits, a
beat broken by an uneven medium, the reference three times as fast. *Pulse:* the events reference, slow, played
against, in a box. Found, on the files: the hit-based renders are silent a fifth to a third of the time; the
pacemakers that listen fall silent for twenty seconds in the middle of the minute and come back; the "broken
beat" did not break (a steady 520 ms: the uneven medium slowed the pacemaker instead); "the medium answers" locks
into a 40 ms pulse whenever it wakes.

**Round four** (`cargo xtask excitable --round 4`, `docs/verification/excitable-round4.md`, 10 renders): the
standout at the centre. Gaps of two, six (the reference) and sixteen cells; a narrow and a wide room; four rooms
in a ring; five lanes folded into one long tube; recovery a hundred times slower, so that a hit leaves the medium
changed for the next; a long ring to hear the sound change rooms; the medium four times as loud; a pacemaker
behind the wall. Found: with the slow recovery the whole medium fires on the first hit and stays excited for a
long time rather than remembering hit by hit; with the long ring or the louder medium the medium is nearly all of
the signal (the control is 48 dB under the render).

Rounds three and four have not been heard.

## Round five: renders that differ in kind

The owner on rounds three and four: "too similar", "slight variations of the same stuff". Measured afterwards on
the files (loudness-matched band shape and the modulation spectrum of the envelope; 0 the same, 1.41 nothing in
common): in the rooms round the nearest neighbour of a render was 0.10 to 0.28 away in tone and 0.02 to 0.09 in
rhythm. They were copies: one scene with a gap, a wall or a ring time nudged. Two listening rounds of the owner
were spent on them.

Round five (`cargo xtask excitable --round 5`, `docs/verification/excitable-round5.md`) changes one thing in kind
per render and keeps only the standout as reference: another body (a stiff plate; sixty-four strings in a scale,
strummed by whatever crosses them), another action of the medium (as weight that sinks the partials, as a damper),
another medium (two stable states, so a hit leaves a patch flipped), other time scales (a burst at audio rate;
fronts that take seconds). Ten renders were delivered; nearest neighbours are 0.5 to 0.8 apart in tone, except
`memory` and `weight` (0.22: both a plucked membrane that the medium weighs down). Known misses: the damper
render only dies faster, no chopping was measured; a render with a stop for the membrane to knock against came
out as clicks twice and was left out. Not heard.

The owner on round five (2026-12-31): "this direction is better"; `harp--a-ring-strums-the-strings` was almost
inaudible. Cause, measured: a slack (low) string moves far more than a tight one under the same push, so one low
note came out some 24 dB over the high ones and set the file's gain (level by ten seconds: −32 −31 −32 −19 −40
−24 dBFS). In that render the push now grows with the string's tension; re-rendered, it is −21 −20 −20 −21 −20
−20. No other render was changed.

## Accepted limits of this ADR

Nobody has listened to these files. The parameters of each experiment were set once to get a bounded, audible
result, not searched. The Euler steps of the three other systems are not verified against a reference as the
production solver is. The experiments are monophonic in the sense that one medium has one clock.
