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
| `reference--struck-in-rooms.wav` | the standout, unchanged | -21 -20 -23 -22 -22 -21 | 0 … 9 % | 21 dB | -8 dB | 4834895 | a membrane clamped by the walls of two rooms, plucked; the medium wakes where the membrane moves and pushes back |
| `harp--a-ring-strums-the-strings.wav` | another body: strings; a slow medium | -21 -20 -20 -21 -20 -20 | 0 … 13 % | 19 dB | -13 dB | 35999 | sixty-four strings in eight pitches of a scale on the key. Nothing plucks them: each note sends one ring through a slow medium (600 steps a second), and the ring strums the strings as it crosses them, outwards both ways from the key's row, then again where it meets itself |
| `harp--spirals-turn.wav` | another body: strings; a figure that repeats by itself | -16 -13 -22 -25 -18 -15 | 3 … 15 % | 16 dB | -25 dB | 23999 | the same strings under spirals that turn in a slow medium (400 steps a second): each turn strums a figure, the same one until a note's ring disturbs the spirals |
| `plate--struck-sheet.wav` | another body: a stiff plate | -23 -18 -18 -18 -18 -14 | 0 … 47 % | 16 dB | -51 dB | 4547241 | a stiff plate with almost no tension, struck and left to ring four seconds: partials crowded at the bottom and far apart at the top; the medium wakes under the hit and pushes back |
| `plate--beaten-by-pacemakers.wav` | another body, beaten instead of struck | -14 -20 -27 -31 -20 -17 | 0 … 26 % | 18 dB | -20 dB | 48000 | the plate with no pluck: three pacemakers of different period send rings through a slow medium (800 steps a second) and every front knocks on the plate |
| `weight--the-ring-bends-the-drum.wav` | the medium as weight, not as a push | -18 -18 -18 -17 -18 -17 | 0 … 11 % | 17 dB | -3 dB | 72000 | a plucked membrane ringing three seconds while the note's ring crosses a slow medium (1200 steps a second): where the medium is raised the membrane is seven times heavier, so its partials sink and come back as the ring passes. The medium does not push at all |
| `damper--pacemakers-chop-a-ringing-drum.wav` | the medium as a damper (found: the ring only dies faster; no chopping was measured) | -22 -22 -21 -23 -23 -21 | 0 … 28 % | 21 dB | 0 dB | 48000 | a plucked membrane ringing four seconds over three pacemakers in a slow medium (800 steps a second): each passing front damps the membrane under it, so the ring is cut into pieces by the beat, differently at the two pickups |
| `memory--hits-rewrite-the-drum.wav` | another medium: one that keeps what a hit did | -20 -24 -27 -25 -26 -25 | 0 … 100 % | 23 dB | 4 dB | 144000 | a medium with two stable states: each hit flips a patch at its key's place, and the patch stays. Flipped cells weigh the membrane down eleven times, so every hit retunes the drum for all the hits after it; the same key struck again does not sound the same |
| `burst--dead-drum-live-medium.wav` | the medium is nearly all of the sound | -18 -18 -20 -18 -19 -19 | 0 … 44 % | 12 dB | -52 dB | 4834895 | a membrane that rings only a twentieth of a second, and a medium that pushes twenty times as hard: a hit is a thud, and then the burst of whatever the hit woke |
| `footsteps--fronts-that-take-seconds.wav` | the slowest time scale | -16 -18 -23 -27 -17 -16 | 0 … 27 % | 18 dB | -17 dB | 9000 | three pacemakers in a medium at 150 steps a second, no pluck: a ring takes seconds to cross the field and knocks on the membrane column by column, eight times a second, while the three sources drift against each other |
