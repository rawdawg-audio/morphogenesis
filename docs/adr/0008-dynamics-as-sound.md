# ADR 0008 — The dynamics as the sound: three offline experiments

Status: exploratory; **nothing adopted, nothing in the plugin** · 2026-12-30
Code: `xtask/src/dynamics.rs` (`cargo xtask dynamics`), `mor_core::analysis::pitch`. Evidence:
`docs/verification/dynamics.md`, the files in `artifacts/dynamics/` (not committed; the command regenerates them).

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

## Accepted limits of this ADR

Nobody has listened to these files. The parameters of each experiment were set once to get a bounded, audible
result, not searched. The Euler steps of the three other systems are not verified against a reference as the
production solver is. The experiments are monophonic in the sense that one medium has one clock.
