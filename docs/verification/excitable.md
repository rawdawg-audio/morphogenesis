# The excitable medium: second round of offline experiments

`cargo xtask excitable --out artifacts/excitable`. Files to listen to; nothing here is in the plugin. Each
file is scaled to −20 dBFS RMS (peak at most 0.95); its control (the medium frozen once the first note has begun)
is in `controls/` at the same gain.

*Level by ten seconds*: RMS of each sixth of the file after scaling, dBFS: how the sound comes and goes. *Excited*:
the share of the medium that is firing, lowest and highest over the minute. *Loudest moment over the whole*: peak
against RMS. *Control*: RMS of the frozen control against the render.

| File | aimed at | level by ten seconds | excited | loudest moment over the whole | control | strikes or steps | what happens |
|---|---|---|---|---:|---:|---:|---|
| `events--as-chosen.wav` | reference | -25 -24 -26 -24 -19 -21 | 3 … 14 % | 22 dB | -17 dB | 2739619 | the first round's render: six broken fronts at the start curl into spirals; 2400 steps a second |
| `events--single-rings.wav` | isolated percussion | -20 -20 -26 -18 -23 -21 | 0 … 18 % | 20 dB | -18 dB | 205630 | the medium rests; each note sends one ring out from its key's place, which meets itself round the torus and dies; 1200 steps a second. Notes in quick succession find the medium refractory |
| `events--rings-in-rooms.wav` | isolated percussion, rhythmic bursts | -20 -19 -24 -18 -23 -20 | 0 … 9 % | 20 dB | -18 dB | 115566 | the same in two rooms joined by two gaps: a ring breaks on the walls, passes a gap and comes back; 1200 steps a second |
| `events--one-pacemaker.wav` | rhythmic bursts | -22 -24 -30 -18 -17 -18 | 0 … 26 % | 15 dB | -20 dB | 5687893 | a patch that fires by itself sends ring after ring into a resting medium; notes add rings of their own, which collide with them |
| `events--two-pacemakers-two-rooms.wav` | emergent polyrhythms | -23 -25 -25 -17 -17 -22 | 0 … 19 % | 18 dB | -14 dB | 1133488 | two rooms joined by two gaps, a pacemaker in each with a different recovery (0.05 and 0.11), so a different period, at 800 steps a second; each room hears the other through the gaps |
| `events--three-pacemakers.wav` | emergent polyrhythms | -23 -23 -23 -21 -18 -19 | 0 … 26 % | 20 dB | -16 dB | 1894387 | three pacemakers of different recovery (0.04, 0.08, 0.13) in one open medium at 800 steps a second: their rings annihilate where they meet, and the fastest slowly takes the field |
| `events--spirals-on-obstacles.wav` | emergent polyrhythms, sustained texture | -25 -24 -28 -25 -20 -24 | 3 … 14 % | 23 dB | -13 dB | 2486137 | three obstacles of different size; the broken fronts of the start curl and may pin to them, each turning at a rate set by what it turns round |
| `events--uneven-medium.wav` | sustained texture, unpredictable transients | -24 -25 -25 -23 -19 -23 | 1 … 12 % | 22 dB | -12 dB | 1585264 | recovery varies smoothly between 0.03 and 0.14 over the field: wave trains break where a slow region cannot follow a fast one |
| `events--graded-medium-notes-plant-spirals.wav` | evolving, intermittent | -26 -27 -60 -27 -20 -51 | 0 … 12 % | 25 dB | -9 dB | 34522 | recovery rises from 0.035 at the sides to 0.13 in the middle; the medium rests until a note, and each note plants a broken front at its key's place |
| `events--waves-at-the-key.wav` | a playable pitch from the waves themselves | -24 -21 -19 -19 -21 -18 | 3 … 13 % | 7 dB | -52 dB | 2336747 | as chosen, but the medium's clock follows the key: a front crosses one column of cells per cycle of the key (18.53 steps), so the tone of the wave's own speed lands on the note |
| `coupled--as-chosen.wav` | reference | -24 -26 -48 -26 -24 -47 | 4 … 14 % | 26 dB | -2 dB | 3958781 | the first round's render: one step of the medium per sample on A2, a pluck per note, weak coupling both ways |
| `coupled--struck-membrane-wakes-the-medium.wav` | isolated percussion | -19 -20 -22 -21 -21 -21 | 0 … 2 % | 20 dB | -8 dB | 4834895 | the medium rests and is not touched by the note: only the pluck's wave on the membrane can excite it (a strong push back), and what fires pushes the membrane a little in turn. A second hit soon after finds cells refractory |
| `coupled--struck-in-rooms.wav` | isolated percussion, evolving resonances | -20 -19 -23 -21 -21 -21 | 0 … 9 % | 21 dB | -8 dB | 4834895 | the same with walls that clamp the membrane too: two drums of odd shape joined by gaps, in a medium of uneven recovery |
| `coupled--pacemakers-beat-the-membrane.wav` | rhythmic bursts, emergent polyrhythms | -19 -21 -26 -28 -20 -16 | 0 … 26 % | 17 dB | -19 dB | 48000 | no pluck: three pacemakers of different period send rings through a slow medium (800 steps a second) and every passing front thumps the membrane, which is tuned by the held key |
| `coupled--two-way-uneven.wav` | sustained texture, evolving resonances | -20 -21 -20 -19 -20 -20 | 4 … 48 % | 8 dB | -32 dB | 3958781 | audio-rate medium of uneven recovery with spirals from the start, coupled strongly both ways: the membrane's waves can start and stop excitation, and the excitation drives the membrane |
| `coupled--spirals-on-obstacles.wav` | sustained texture, evolving resonances | -20 -20 -19 -20 -20 -21 | 0 … 49 % | 11 dB | -61 dB | 3958781 | audio-rate medium with three obstacles that also clamp the membrane; spirals from the start; a pluck per note |
| `coupled--slow-medium-two-way.wav` | evolving resonances (found: it locks into a pulse) | -32 -36 -37 -37 -17 -14 | 0 … 55 % | 11 dB | -43 dB | 287999 | a slow medium (4800 steps a second) of uneven recovery, resting; a note plucks the membrane and plants a broken front; strong coupling both ways, so the ringing membrane keeps re-exciting cells as they recover |
