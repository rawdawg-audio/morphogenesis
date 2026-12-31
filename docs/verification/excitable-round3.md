# The excitable medium: offline experiments

`cargo xtask excitable` (the second round) or `cargo xtask excitable --round 3` (the third). Files to listen to;
nothing here is in the plugin. Each file is scaled to a common level (the second round to −20 dBFS RMS, the third
to −23 dB A-weighted; peak at most 0.95); its control (the medium frozen once the first note has begun)
is in `controls/` at the same gain.

*Level by ten seconds*: RMS of each sixth of the file after scaling, dBFS: how the sound comes and goes. *Excited*:
the share of the medium that is firing, lowest and highest over the minute. *Loudest moment over the whole*: peak
against RMS. *Control*: RMS of the frozen control against the render.

| File | aimed at | level by ten seconds | excited | loudest moment over the whole | control | strikes or steps | what happens |
|---|---|---|---|---:|---:|---:|---|
| `struck--as-liked.wav` | reference | -20 -20 -22 -21 -22 -21 | 0 … 2 % | 20 dB | -8 dB | 4834895 | the second round's `struck-membrane-wakes-the-medium`, unchanged |
| `struck--rooms-as-liked.wav` | reference | -21 -20 -23 -22 -22 -21 | 0 … 9 % | 21 dB | -8 dB | 4834895 | the second round's `struck-in-rooms`, unchanged |
| `struck--the-medium-answers.wav` | isolated percussion with an answer | -36 -27 -34 -11 -43 -25 | 0 … 50 % | 18 dB | -52 dB | 144000 | a slow medium (2400 steps a second) that pushes hard: the pluck wakes cells near it, and the ring they send out thumps the membrane front by front for a second or two after the hit |
| `struck--boxed-drum.wav` | isolated percussion, another shape | -20 -19 -23 -22 -21 -21 | 0 … 2 % | 21 dB | -9 dB | 4834895 | one square room with walls all round: the membrane is clamped at its edge (a square drum, other partials than the torus) and the medium's rings die at the walls |
| `struck--pinned-drum.wav` | isolated percussion, another shape | -21 -20 -23 -23 -22 -22 | 0 … 2 % | 18 dB | -9 dB | 4834895 | three obstacles pin the membrane where they stand and block the medium: a drum with three fingers on it |
| `struck--long-refractory.wav` | isolated percussion, refractory periods | -18 -15 -19 -17 -18 -18 | 0 … 46 % | 14 dB | -47 dB | 4834895 | recovery between 0.015 and 0.15 over the field: some places need a long time before they can fire again, so quick repeats of a hit wake a different part of the medium each time |
| `struck--long-ring.wav` | evolving resonances | -21 -17 -18 -19 -18 -16 | 0 … 55 % | 10 dB | -61 dB | 4547241 | the membrane rings for 2.5 s and the medium pushes four times as hard: what the hit woke keeps colouring the ring |
| `beaten--as-liked.wav` | reference | -17 -19 -24 -25 -18 -13 | 0 … 26 % | 17 dB | -19 dB | 48000 | the second round's `pacemakers-beat-the-membrane`, unchanged |
| `beaten--one-slow-pacemaker.wav` | rhythmic bursts | -17 -19 -24 -28 -19 -17 | 0 … 18 % | 19 dB | -19 dB | 48000 | one pacemaker with a long recovery (0.03) in a slow medium: a slower beat, each ring thumping the membrane column by column as it spreads |
| `beaten--two-drums.wav` | emergent polyrhythms | -14 -16 -22 -25 -17 -14 | 0 … 19 % | 16 dB | -16 dB | 48000 | two rooms whose walls clamp the membrane: two drums side by side, a pacemaker of different period in each (recovery 0.05 and 0.11), joined through two gaps |
| `beaten--the-pacemakers-listen.wav` | emergent rhythm, two-way coupling | -13 -16 -44 -49 -16 -13 | 0 … 25 % | 15 dB | -23 dB | 48000 | three pacemakers, and the membrane pushes back on the medium: each beat's ringing reaches the others and can make them fire early. Notes pluck the membrane too |
| `beaten--played-against.wav` | emergent rhythm, collisions | -26 -19 -22 -32 -24 -32 | 0 … 27 % | 23 dB | -13 dB | 48000 | three pacemakers and thirty-one hits: every hit plucks the membrane and sends a ring of its own into the medium, which annihilates the pacemakers' rings where they meet and resets the beat |
| `beaten--broken-beat.wav` | unpredictable transients | -20 -23 -28 -33 -23 -21 | 0 … 14 % | 23 dB | -12 dB | 48000 | one pacemaker in a medium of very uneven recovery (0.02 to 0.15): rings break where a slow region cannot follow, so beats go missing or arrive in pieces |
| `beaten--fast.wav` | rhythmic bursts | -14 -14 -15 -26 -17 -16 | 0 … 28 % | 15 dB | -17 dB | 144000 | the reference at 2400 steps a second: the same three pacemakers three times as fast |
| `pulse--as-liked.wav` | reference | -17 -19 -25 -14 -13 -13 | 0 … 26 % | 15 dB | -20 dB | 5687893 | the second round's `events--one-pacemaker`, unchanged: rings from one pacemaker strike resonators tuned to the key |
| `pulse--slow.wav` | rhythmic bursts | -19 -21 -22 -19 -17 -19 | 0 … 26 % | 19 dB | -13 dB | 1885963 | the same at 800 steps a second: a beat every half second, each one a sweep across the resonators |
| `pulse--played-against.wav` | emergent rhythm, collisions | -19 -13 -20 -13 -17 -17 | 0 … 25 % | 15 dB | -19 dB | 2829956 | one pacemaker and thirty-one hits, each sending its own ring into the medium: rings annihilate where they meet |
| `pulse--in-a-box.wav` | rhythmic bursts, boundary conditions | -15 -18 -27 -23 -12 -10 | 0 … 24 % | 14 dB | -19 dB | 2744340 | one pacemaker in a square room with walls all round, off centre: each ring dies at the walls at different times on each side |
