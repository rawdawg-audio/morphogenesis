# ADR 0003 — The reaction-diffusion field: solver, seed, injection, clock

Status: accepted; one numerical guard added and recorded below · 2026-12-30
Contract: TDD §3, §4.1, §15. Code: `crates/core/src/field/`. Evidence: `mor01_field`, `mor02_interaction`.

## The field

One `Field` per engine: `u` and `v` on a 64×64 torus, row-major (`y·64 + x`), `f64`, with candidate buffers of the
same size, the pending injection fractions, the seed it grew from, a fault latch and a step count. Cell `(x, y)` sits
at integer coordinates; the grid wraps with period 64 on both axes. `N`, `dt = 0.5`, 60 ticks per second and 16
substeps per tick are constants: there are no quality modes.

## The substep (TDD §3.2, implemented as written)

```text
1. diffusion   U = (1 − 4αu)·u + αu·(uL + uR + uT + uB)          αu = Du·dt ≤ 0.12
               V = (1 − 4αv)·v + αv·(vL + vR + vT + vB)          αv = Dv·dt ≤ 0.09,  Dv = Du·R
2. reaction    q = dt·V²,   U_r = U/(1 + q),   d = U − U_r,   V_r = V + d
3. feed/kill   u' = (1 − a) + a·U_r,   v' = b·V_r                a = exp(−F·dt),  b = exp(−(F + k)·dt)
```

Every cell is computed from the committed arrays into the candidate arrays (`solver::substep`); the interior of a
row is a plain loop and the two wrapping columns are handled apart, with the same expression, so the result does not
depend on which path a cell takes (`mor01`: a translated field gives the translated result, bit for bit). `U_r` is
computed as `U/(1 + q)` and the transfer as the difference, the non-negative form the TDD suggests: `0 ≤ d ≤ U`
holds in floating point, not only in exact arithmetic.

The candidate is then checked (`solver::check`): the mass is summed in eight fixed lanes, and the envelope is `u, v
≥ 0`, `u ≤ 1 + 1e−9`, `v ≤ N²·(1 + 1e−7)`, `Σ(u + v) ≤ N²·(1 + 1e−7)`, everything finite. Only then are the buffers
swapped. A refused candidate is the solver fault of ADR 0002.

### The one guard that is not in the TDD's formulas: the floor on `v`

A product concentration below `1e−30` is taken as exactly zero at the end of stage 3 (`solver::V_FLOOR`).

*Why.* In an extinction regime `v` decays by `b` per substep without end. Around `1e−308` it enters the subnormal
range, where it stays for about 500 model-time units before reaching zero, and arithmetic on subnormal numbers can
be a hundred times slower: every one of the 4096 cells would be on that path for seconds, on the audio thread. This
is the same class of guard as Attractor's `flush_tiny` and DC floor.

*What it does to the contract.* It removes less than `N²·1e−30` of mass per substep, in the direction the removal
term acts anyway; it cannot make a value negative or create mass; it is 28 orders of magnitude below anything a
living field holds. TDD §3.2 allows an explicit roundoff correction that does not conceal faults; this is that, and
it is not counted because it is not a fault. `mor01_field::an_extinct_field_reaches_exact_zero_without_subnormals`
runs 30 000 substeps of the extinction diagnostic and finds no subnormal value and nothing positive below the floor.

## Measured accuracy (production substep, `mor01_field`, this machine, 2026-12-30)

Against the unsplit semi-discrete system integrated by classical RK4 at `dt = 1/32` (itself checked against `dt =
1/64` to `1e−7`), from the seeded initial field, at `T = 5`:

| F | k | Du | R | seed | joint error, dt ½ | U error | V error, dt ½ | V, dt ¼ | V, dt ⅛ | V, dt 1/16 |
|---|---|---|---|---|---|---|---|---|---|---|
| 0.035 | 0.060 | 0.16 | 0.5 | 2026 | 0.0172 | 0.0121 | 0.1047 | 0.0579 | 0.0305 | 0.0157 |
| 0.030 | 0.057 | 0.16 | 0.5 | 7 | 0.0176 | 0.0124 | 0.1037 | 0.0572 | 0.0302 | 0.0155 |
| 0.022 | 0.051 | 0.16 | 0.5 | 4242 | 0.0188 | 0.0132 | 0.1015 | 0.0558 | 0.0294 | 0.0151 |
| 0.060 | 0.062 | 0.16 | 0.5 | 2026 | 0.0162 | 0.0114 | 0.1115 | 0.0622 | 0.0330 | 0.0170 |
| 0.014 | 0.054 | 0.16 | 0.5 | 2026 | 0.0182 | 0.0128 | 0.0983 | 0.0539 | 0.0283 | 0.0145 |
| 0.080 | 0.045 | 0.24 | 0.75 | 2026 | 0.0165 | 0.0117 | 0.1251 | 0.0706 | 0.0377 | 0.0195 |
| 0.010 | 0.075 | 0.08 | 0.25 | 65535 | 0.0136 | 0.0095 | 0.0881 | 0.0481 | 0.0252 | 0.0129 |
| 0.045 | 0.045 | 0.24 | 0.25 | 1 | 0.0221 | 0.0149 | 0.1196 | 0.0665 | 0.0352 | 0.0181 |

Errors are `‖Δ‖₂ / max(1, ‖reference‖₂)`. Halving the step halves the error (ratios 1.8 to 1.95): first order, as
designed. The prototype targets (joint ≤ 0.10, V ≤ 0.20 at `dt = ½`) hold at every corner tested; they stay
prototype targets. The production step equals an independently written staged step to `1e−13` over 40 steps on the
actual grid. Long-horizon pointwise agreement is not expected or claimed.

Regimes with the production solver and the real seed mixer (`Du 0.16`, `R 0.5`, seed 2026; std of `v` at model times
60 / 300 / 900 / 1800), next to the TDD's preliminary NumPy figures, which used fixed patch centres:

| F / k | production | TDD §15 preliminary | what it is |
|---|---|---|---|
| 0.035 / 0.060 | 0.1064 / 0.0846 / 0.0972 / 0.1126 | 0.1058 / 0.0846 / 0.0971 / 0.1112 | still evolving |
| 0.030 / 0.057 | 0.1220 / 0.1110 / 0.1088 / 0.1088 | 0.1213 / 0.1114 / 0.1081 / 0.1081 | substantial contrast, settling |
| 0.060 / 0.062 | 0.0800 / 0.0673 / 0.0671 / 0.0671 | 0.0792 / 0.0673 / 0.0671 / 0.0671 | settled pattern |
| 0.014 / 0.054 | 0.1266 / 0.00001 / 0 / 0 | 0.1265 / 0.00001 / ~0 / ~0 | extinction |

All 108 combinations of the corners and centres of (F, k, Du, R) with three seeds run 1500 substeps with no fault
and no value outside the envelope.

## The initial field (TDD §3.3)

`u = 1`, `v = 0`, then six raised-cosine patches: centre `((col + ½)·64/3, (row + ½)·64/2)` for `col = 0…2`, `row =
0…1`, moved by `(2h − 1)·3` cells on each axis, radius `4 + 2h` cells, `w = ½(1 + cos(π·d/r))` for periodic distance
`d < r`, patches combined by maximum, `u = 1 − ½w`, `v = ½w`.

The hash is indexed SplitMix64: output `i` of the generator started at the seed is `mix(seed + (i + 1)·0x9E3779B97F4A7C15)`
with the published finalizer (`0xBF58476D1CE4E5B9`, `0x94D049BB133111EB`), and `h` is its high 53 bits divided by
`2^53`. Patch `p` uses outputs `3p`, `3p + 1`, `3p + 2` (x, y, radius). The spectral phases (ADR 0004) use the same
function started at `seed XOR 0x4D4F525048415345` ("MORPHASE"), so they are independent of the patch layout.

The field is written directly, in six neighbourhoods of at most 14×14 cells after one fill: nothing is warmed up at
prepare, reset, reseed or note-on. Total mass is `N²`; the field is non-trivial at once (std of `v` about 0.071 for
every seed tested). `mor01` compares it with a brute-force reference over all cells and all patches.

## Injection (TDD §4.1)

A key's place is `cx = 64·((key mod 12) + ½)/12`, `cy = 64·(⌊key/12⌋ + ½)/11`: the pitch class along x, the octave
along y. A note-on with dose `amount·velocity > 0` adds `α = amount·velocity·½(1 + cos(π·d/R))` for `d < R` to the
pending fraction of each cell by `p ← 1 − (1 − p)(1 − α)` (`injection::Pending::add`): any number of notes, in any
order, in fixed memory, never above 1. The neighbourhood is 14×14 candidate cells around the floor of the centre; no
cell is visited twice. On the next tick one transfer `d = p·u`, `u ← u − d`, `v ← v + d` is applied before the
substeps and `p` is cleared: each cell's `u + v`, and so the total mass, is unchanged.

Velocity, Injection and Injection Radius are read at the note-on. A note-on with velocity 0 (possible for native
notes) plays and does not inject. Eight marks (position, radius, peak dose, tick) are kept for the editor.

**A useful coincidence, measured, not designed in:** with the default Scan path (a circle of radius 0.32 around the
centre), A4 (key 69) and D4 (key 62) sit 1.8 cells from the path, so playing them changes the default patch's
waveform directly; `mor02` uses that for the memory test.

## The clock (TDD §3.4)

`Clock::advance` adds 60 to an integer accumulator on every processed sample and ticks when it reaches the (integer)
sample rate, subtracting it: 60 ticks per `f_s` samples exactly, the first on sample `⌈f_s/60⌉ − 1`, spacing within
one sample of `f_s/60`. Fractional and non-finite rates are refused at preparation rather than rounded
(`PrepareSpec::validate`): the accumulator needs a whole rate, and a rounded one would drift.

Each tick adds `Rate/(60·dt)` to a step credit and takes `⌊credit⌋` substeps, at most 16, carrying the remainder:
`Rate = 480` is exactly 16 per tick, the default 180 is 6. A request beyond the admitted range is cut to 16 and the
excess dropped, never queued. Reseed, load and reset zero the credit; Freeze keeps it.

## Order inside a tick, and the rules around it (TDD §6)

1. If a reseed is scheduled (a Seed value different from the current one, or a state load): the field is written
   from the newest seed, the fault latch and the credit are cleared. **The pending injection is kept**: the Seed
   event already discarded what was pending before it, so what is there now came from notes after it.
2. If Freeze is on, or a fault is latched: the pending injection is discarded and nothing else happens. Otherwise
   the pending transfer is applied and this tick's substeps run with the chemistry as smoothed at this sample.
3. The readouts are measured (ADR 0004).

A solver fault on a tick that also had an injection pending: the transfer of step 2 is applied first and is itself
valid (it only moves reactant to product), so it is part of the committed field the refused substep leaves behind.
Nothing remains pending afterwards. Faults do not occur with admitted settings; the order is stated so that it is
not left to interpretation.

Consequences, each tested in `mor02`: Seed then note injects into the new field; note then Seed loses the injection;
several Seed changes leave the last seed; setting the seed it already has is not a reseed; a state load reseeds even
with the same seed; turning Freeze on forgets what was pending, and nothing is caught up when it is released; Rate 0
stops the chemistry but not injections; a reseed is carried out even while frozen (it is deliberate), after which
the new field stays frozen.

## Proposed amendments for the owner (none applied)

None for this ADR beyond recording the floor above, which was applied because without it an admitted setting stalls
the audio thread.
