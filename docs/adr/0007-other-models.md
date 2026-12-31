# ADR 0007 — FitzHugh–Nagumo and the Brusselator: an investigation, not an addition

Status: investigation done; **nothing adopted**; the decision is the owner's · 2026-12-30

## Question

After the first listening the owner asked to "investigate FitzHugh–Nagumo and Brusselator systems for oscillatory
and traveling-wave behavior" (ADR 0006). The TDD fixes the instrument to Gray–Scott and puts other models out of
scope for 0.1 (§1), so this is a study with numbers, run offline, and a recommendation.

## What was run

`cargo xtask models --out artifacts/models` (source `xtask/src/models.rs`; the report of the run on this commit is
`docs/verification/models.md`, the pictures `docs/verification/screenshots/models.png`). Both models on the
instrument's 64×64 periodic grid, five-point Laplacian, from the instrument's six seed patches (each patch raises
`u`, and a displaced copy raises `v`, so that a wave starting there is broken on one side):

* FitzHugh–Nagumo: `u_t = Du∇²u + u − u³/3 − v + I`, `v_t = Dv∇²v + ε(u + 0.7 − 0.8v)`; 27 settings of `I`, `ε`
  and the diffusion pair.
* Brusselator: `u_t = Du∇²u + a − (b + 1)u + u²v`, `v_t = Dv∇²v + b·u − u²v`; 18 settings.

Classical RK4 is the reference integrator (steps 0.05 and 0.01). The states are mapped to the bounded `q` and read
by the **production** readouts, so the columns about sound come from the instrument's own code; five Gray–Scott
settings run the production solver beside them. The moving regimes were then repeated with forward Euler at six
steps. 87 runs, about half a minute.

## Findings

1. **Both models have travelling waves that never stop, on this grid.**
   - FitzHugh–Nagumo, excitable (`I 0, ε 0.08, Dv 0`): a train of wave fronts that circles the torus for ever.
     Contrast of `q` 0.365, steady to 0.001; every cell is passed every 78 time units; the Scan waveform's
     harmonic shape changes by 0.38 between measurements two time units apart.
   - FitzHugh–Nagumo, oscillatory with a fast inhibitor (`I 0.5, ε 0.3, Dv 0`): arcs of wave fronts, period 16,
     contrast 0.44, Scan change 0.60.
   - Brusselator far above its Hopf threshold with equal diffusion (`a 2, b 6.5`, threshold 5): spirals and
     targets, period 10.5, contrast 0.36, Scan change 0.40.
2. **Most of both parameter spaces is of no use to this instrument.**
   - Where the inhibitor diffuses faster (the Turing side: 9 of 27 FitzHugh–Nagumo settings, 11 of 18
     Brusselator settings) the pattern stands still: change 0.000. That is the same static picture as
     Gray–Scott's settled spots, which is what the owner heard.
   - Near the Hopf threshold, or with a slow inhibitor, the field oscillates **as a whole**: the mean of `q`
     swings by 0.49…0.66 while its contrast is 0.007…0.08. Scan and Spectrum remove the mean, so a field that
     breathes uniformly is silent in them: these regimes would fade in and out of silence, or stay there.
   - Seven FitzHugh–Nagumo settings return to rest: every wave the seed started annihilated. Silent at Anchor 0.
3. **Gray–Scott already has both kinds of motion**, in the same measurement: the restless region (F 0.018 / k
   0.051: change 0.455 of the contrast per 60 time units, Scan change 0.27) and a region that swells and fades
   (F 0.022 / k 0.0475). What it lacks is a *travelling* structure with a steady level: its restless regime is a
   turnover of spots, statistically the same from moment to moment (ADR 0006).
4. **Cost and stability.**
   - FitzHugh–Nagumo with forward Euler reproduces the reference's contrast and period up to a step of 0.2
     (0.5 still runs but drifts from the reference: the period 5 % off in one regime, the contrast nearly doubled in another; 1.0 diverges). A substep costs about what a Gray–Scott split
     substep costs. At the instrument's cap of 960 substeps a second that is 192 time units a second: the
     excitable wave train would pass a cell up to 2.5 times a second, and as slowly as wanted below that.
   - The Brusselator is stiffer: forward Euler works up to 0.05 at `b 6.5` and diverges from 0.1; its wave
     regimes sit well above threshold, where `u` and `v` both reach about 8.
   - **Neither has what ADR 0003 is built on.** There is no conserved mass and no positivity to check a
     candidate against: FitzHugh–Nagumo's variables are signed (measured −2.01…1.97 and −0.67…1.59), bounded
     only by the cubic; the Brusselator's are positive in the continuum but forward Euler does not keep them so.
     The envelope check, the fault latch as defined, and the note injection (a mass-conserving transfer of
     reactant to product) do not carry over. Each would need its own invariant, failure model and injection law.
5. **To the readouts a wave train is periodic.** A travelling wave returns the same field after one passage, so
   the timbre would cycle with the wave's period: motion, but a loop, where spirals (the Brusselator picture)
   are less regular. And a wave field has one wavelength, like a spot pattern: Spectrum would again show one
   bump (shell change 0.08…0.28).

## Recommendation

Do not add a model now. The motion the owner asked for is delivered by ADR 0006 on the existing field, and has
not been heard yet; a second solver is a second instrument's worth of invariants, tests and presets.

If, after listening, a travelling-wave field is still wanted, **FitzHugh–Nagumo in its excitable regime is the
candidate**, and the Brusselator is not: it is cheap, stable with forward Euler at a comfortable step, bounded,
and its natural interaction is musical (a note is an excitation that launches a wave; with a silent rest state
between notes at Anchor 0). What adopting it would take, none of it done:

- an ADR for the solver with its own invariant region, envelope check and fault model, and the MOR-01 suite
  written again for it against an independent reference;
- an injection law (a bounded kick of `u`) and its MOR-02 tests;
- a model selector (a new parameter, so state version 3), and what Feed, Kill and the two diffusions mean under
  it, or parameters of its own;
- a mapping to `q`, presets, the survey, and the owner's listening.

The TDD's §1 would have to be amended by the owner first.

## Limits of this study

One seed, one initial condition per model, finite runs (1400 and 350 time units), a coarse grid of settings.
The regime labels are thresholds on the measured numbers. Costs were measured with the runs sharing the machine.
Nobody has listened to anything.
