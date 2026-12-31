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
| `rooms--as-liked.wav` | reference | -21 -20 -23 -22 -22 -21 | 0 … 9 % | 21 dB | -8 dB | 4834895 | the second round's `struck-in-rooms`, unchanged: two rooms, gaps of six cells |
| `rooms--narrow-gaps.wav` | how fast the sound changes rooms | -20 -19 -23 -22 -21 -21 | 0 … 9 % | 19 dB | -8 dB | 4834895 | gaps of two cells: the rooms are almost separate drums and the sound crosses slowly |
| `rooms--wide-gaps.wav` | how fast the sound changes rooms | -20 -19 -23 -21 -21 -21 | 0 … 7 % | 18 dB | -8 dB | 4834895 | gaps of sixteen cells: nearly one drum with two baffles |
| `rooms--unequal.wav` | two different drums | -21 -21 -23 -21 -22 -22 | 0 … 8 % | 21 dB | -8 dB | 4834895 | walls at columns 0 and 20: a narrow room and a wide one, each with its own partials (left pickup in the narrow one) |
| `rooms--four.wav` | more rooms | -20 -21 -23 -19 -21 -22 | 0 … 8 % | 19 dB | -8 dB | 4834895 | four rooms in a ring, one gap in each wall: the sound has two ways round |
| `rooms--serpentine.wav` | a long folded room | -21 -21 -24 -22 -22 -22 | 0 … 6 % | 20 dB | -7 dB | 4834895 | five lanes joined end to end by gaps at alternate ends: one long folded tube, struck somewhere along it and heard in the first and the fourth lane |
| `rooms--slow-recovery.wav` | refractory periods: hits that remember | -20 -21 -24 -21 -22 -21 | 0 … 100 % | 21 dB | -5 dB | 4834895 | recovery a hundred times slower in places (0.0005 to 0.004): what a hit fired stays refractory for up to seconds, so the same key struck again finds a different medium each time |
| `rooms--long-ring.wav` | hearing the sound change rooms | -21 -17 -17 -18 -17 -18 | 0 … 50 % | 13 dB | -48 dB | 4547241 | twelve notes of three seconds, the membrane ringing 2.5 s: time to hear a hit leave one room for the other |
| `rooms--medium-louder.wav` | more of the medium | -18 -17 -21 -20 -18 -20 | 0 … 49 % | 14 dB | -48 dB | 4834895 | the medium pushes the membrane four times as hard |
| `rooms--pacemaker-next-door.wav` | a beat behind the wall | -26 -17 -21 -31 -21 -29 | 0 … 18 % | 21 dB | -12 dB | 48000 | a slow medium (800 steps a second) with a pacemaker in the left room only: its beat thumps that room's membrane and leaks through the gaps, while hits pluck either room |
