# The dynamics as the sound: three offline experiments

`cargo xtask dynamics --out artifacts/dynamics`. Files to listen to, and what a model measures in them; nothing
here is in the plugin. Every render plays the same phrase: A2 from 0.5 to 14 s, E3 from 15 to 29 s, A3 from 30 to
44 s, A2 from 45 to 57 s. A control is the same render with the medium frozen once the first note has begun, at
the gain of its partner.

*Level*: RMS of the whole file before scaling, the control's relative to its partner. *On the key*, *range*,
*jumps*: the pitch model on the first note (A2, seconds 2 to 13). *Off the harmonics*: share of the energy further
than 35 cents from every harmonic of the key. *Flux*: mean change of the loudness-matched band shape per half
second. *Freedom*: how many independent ways the harmonic distribution moves (1 is one slider). *Faster than
2 Hz*: share of that movement above 2 Hz. *Last 4 s of the note*: level of seconds 10 to 14 against 1 to 5.

| File | level | on the key | pitch, st from the key | range, st | jumps / min | off the harmonics | flux | freedom | faster than 2 Hz | last 4 s of the note | |
|---|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---|
| `time--gray-scott-restless.wav` | -22.1 dB | 0 % | -10.1 | 6.9 | 598 | 70 % | 0.18 | 1.1 | 87 % | +0 dB | no period of its own: 48 000 steps a second on A2 |
| `time--gray-scott-restless--frozen-control.wav` | -29.7 dB to it | 0 % | +33.2 | 0.0 | 0 | 0 % | 0.00 | 1.0 | 0 % | +0 dB | no period of its own: 48 000 steps a second on A2 |
| `time--fitzhugh-nagumo-oscillating.wav` | 0.2 dB | 100 % | -0.1 | 0.1 | 0 | 0 % | 0.12 | 1.1 | 7 % | +0 dB | its own period is 82 steps: clocked at 82 steps per cycle of the key |
| `time--fitzhugh-nagumo-oscillating--frozen-control.wav` | -31.4 dB to it | 0 % | +33.2 | 0.0 | 0 | 0 % | 0.00 | 1.0 | 0 % | +0 dB | its own period is 82 steps: clocked at 82 steps per cycle of the key |
| `time--fitzhugh-nagumo-excitable.wav` | -4.5 dB | 0 % | +14.6 | 0.0 | 0 | 77 % | 0.00 | 1.0 | 0 % | +0 dB | its own period is 394 steps: clocked at 394 steps per cycle of the key |
| `time--fitzhugh-nagumo-excitable--frozen-control.wav` | -28.8 dB to it | 0 % | +33.2 | 0.0 | 0 | 0 % | 0.00 | 1.0 | 0 % | +0 dB | its own period is 394 steps: clocked at 394 steps per cycle of the key |
| `time--brusselator.wav` | 4.0 dB | 100 % | -0.3 | 0.0 | 0 | 0 % | 0.01 | 1.0 | 16 % | -0 dB | its own period is 258 steps: clocked at 258 steps per cycle of the key |
| `time--brusselator--frozen-control.wav` | -30.4 dB to it | 0 % | +33.2 | 0.0 | 0 | 0 % | 0.00 | 1.0 | 1 % | +0 dB | its own period is 258 steps: clocked at 258 steps per cycle of the key |
| `time--ginzburg-landau-turbulent.wav` | -6.2 dB | 1 % | -10.4 | 10.8 | 570 | 55 % | 0.15 | 1.1 | 89 % | +0 dB | no period of its own: 48 000 steps a second on A2 |
| `time--ginzburg-landau-turbulent--frozen-control.wav` | -30.4 dB to it | 0 % | +33.2 | 0.0 | 0 | 0 % | 0.00 | 1.0 | 1 % | +0 dB | no period of its own: 48 000 steps a second on A2 |
| `time--ginzburg-landau-gentle.wav` | -4.3 dB | 1 % | -6.4 | 10.3 | 609 | 52 % | 0.16 | 1.0 | 85 % | -0 dB | its own period is 524 steps: clocked at 524 steps per cycle of the key |
| `time--ginzburg-landau-gentle--frozen-control.wav` | -30.1 dB to it | 0 % | +33.2 | 0.0 | 0 | 0 % | 0.00 | 1.0 | 1 % | +0 dB | its own period is 524 steps: clocked at 524 steps per cycle of the key |
| `events--gray-scott-restless.wav` | 1.4 dB | 91 % | +0.0 | 12.0 | 11 | 0 % | 0.27 | 2.8 | 17 % | -24 dB | 1056955 strikes in 60 s |
| `events--gray-scott-restless--frozen-control.wav` | -4.1 dB to it | 100 % | +0.0 | 0.0 | 0 | 0 % | 0.03 | 1.0 | 0 % | -58 dB | 12998 strikes in 60 s |
| `events--gray-scott-growing.wav` | -1.6 dB | 100 % | +0.0 | 0.0 | 0 | 0 % | 0.14 | 1.7 | 9 % | -57 dB | 8578 strikes in 60 s |
| `events--gray-scott-growing--frozen-control.wav` | -19.4 dB to it | 100 % | +0.0 | 0.0 | 0 | 0 % | 0.03 | 1.0 | 0 % | -58 dB | 3113 strikes in 60 s |
| `events--fitzhugh-nagumo-excitable.wav` | 10.7 dB | 0 % | +2.8 | 0.0 | 11 | 53 % | 0.11 | 2.0 | 2 % | -0 dB | 2739619 strikes in 60 s |
| `events--fitzhugh-nagumo-excitable--frozen-control.wav` | -17.1 dB to it | 100 % | +0.0 | 0.0 | 0 | 0 % | 0.03 | 1.0 | 0 % | -57 dB | 27828 strikes in 60 s |
| `events--ginzburg-landau-turbulent.wav` | -7.0 dB | 98 % | +0.0 | 0.0 | 22 | 0 % | 0.32 | 2.4 | 14 % | +2 dB | 2083500 strikes in 60 s |
| `events--ginzburg-landau-turbulent--frozen-control.wav` | -22.5 dB to it | 100 % | +0.0 | 0.0 | 0 | 0 % | 0.03 | 1.0 | 0 % | -58 dB | 19270 strikes in 60 s |
| `coupled--fitzhugh-nagumo-excitable.wav` | -49.1 dB | 0 % | +12.2 | 19.2 | 78 | 54 % | 0.10 | 1.9 | 1 % | -24 dB | 3574862 steps of the medium; it pushes the membrane with 0.00005 and is pushed back with 0.3 |
| `coupled--fitzhugh-nagumo-excitable--frozen-control.wav` | -1.5 dB to it | 85 % | +0.2 | 5.7 | 189 | 37 % | 0.05 | 2.2 | 100 % | -156 dB | 2401 steps of the medium; it pushes the membrane with 0.00005 and is pushed back with 0.3 |
| `coupled--fitzhugh-nagumo-oscillating.wav` | -6.1 dB | 0 % | +29.0 | 0.0 | 0 | 99 % | 0.00 | 1.1 | 1 % | +1 dB | 3574862 steps of the medium; it pushes the membrane with 0.00005 and is pushed back with 0.3 |
| `coupled--fitzhugh-nagumo-oscillating--frozen-control.wav` | -44.3 dB to it | 85 % | +0.2 | 5.7 | 189 | 36 % | 0.06 | 2.5 | 100 % | -156 dB | 2401 steps of the medium; it pushes the membrane with 0.00005 and is pushed back with 0.3 |
| `coupled--ginzburg-landau-turbulent.wav` | -17.2 dB | 75 % | +0.2 | 18.2 | 94 | 23 % | 0.19 | 1.0 | 13 % | +0 dB | 3574862 steps of the medium; it pushes the membrane with 0.0002 and is pushed back with 0.2 |
| `coupled--ginzburg-landau-turbulent--frozen-control.wav` | -31.5 dB to it | 100 % | +0.2 | 0.1 | 0 | 38 % | 0.05 | 2.2 | 100 % | -156 dB | 2401 steps of the medium; it pushes the membrane with 0.0002 and is pushed back with 0.2 |
| `coupled--gray-scott-restless.wav` | -13.2 dB | 38 % | +0.0 | 18.0 | 360 | 60 % | 0.28 | 1.1 | 43 % | +0 dB | 3574862 steps of the medium; it pushes the membrane with 0.05 and is pushed back with 0 |
| `coupled--gray-scott-restless--frozen-control.wav` | -27.5 dB to it | 100 % | -0.1 | 0.1 | 0 | 24 % | 0.04 | 4.4 | 100 % | -156 dB | 2401 steps of the medium; it pushes the membrane with 0.05 and is pushed back with 0 |
