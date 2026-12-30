# Benchmark (TDD §14, MOR-06 / MOR-12)

`cargo xtask bench --seconds 10 --package dist/morphogenesis-0.1.0-linux-x86_64 --target-minutes 10`, Morphogenesis 0.1.0, revision `0bc0e76793d3752b80539e6e419f72291e7ba0a6+dirty`.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Load average of the machine when the run started (1, 5, 15 minutes): 5.09 7.05 5.80
* Compiler: Rust 1.99.0 (b940084d7 2026-09-28) (release profile: opt-level 3, thin LTO, 4 codegen units), target `x86_64-unknown-linux-gnu`
* Length of each case: 10 s of audio after 0.1 s of warm-up
* Measured: wall-clock time of each process call on one thread at normal priority. For the core that is
  `Engine::process` plus the telemetry publish, with telemetry on (as with an open editor; a reader takes every frame
  between calls). Building the event list, reading telemetry and issuing a state load are the host's side of a call and
  are not in the timed part.
* Every case runs the whole instrument: the 64×64 field, Evolution Rate 480 (16 substeps on every tick, the cap),
  all three readouts for both stereo channels on every tick (Stereo Width above 0), and the voices listed. The tool
  refuses a case whose last tick did not run the stated substeps, whose voices are not the stated ones, or whose
  field went flat (a flat field has cheaper readouts). The field ticks 60 times per second of audio: rows *with a
  tick* are the blocks that contain one, rows *no tick* the others.
* Automation: one point every 64 frames on each of 16 continuous parameters (feed, kill, diffusion_u, diffusion_ratio, field_blend, scan_x, scan_y, scan_radius, width, anchor, spectral_tilt, colony_decay, colony_inharm, colony_excite, sustain, output_db); the chemistry moves within a few
  per cent of the patch so the field keeps its pattern.
* Blocks are processed back to back, faster than real time: the lengths are lengths of audio, not of the run, and
  the caches stay warmer than they would between the callbacks of an audio device.

**This is a software measurement on a shared, virtualized development machine. It is not a real-time device test and
not the dedicated-hardware evidence TDD §14 asks for.** A block that took longer than its deadline here was usually
pre-empted by the operating system; with an audio device it would be an xrun. At small block sizes a block that
contains a tick cannot meet the block's deadline by design (TDD §14): the tick's work is the same whatever the block size.

## Core engine

| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |
|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 233.6 | 160.7 | 405.7 | 475.6 | 573.3 | 623.5 | 8.9 % | 11.7 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 390.3 | 382.6 | 450.9 | 553.5 | 580.2 | 623.5 | 10.4 % | 11.7 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 159.8 | 156.7 | 177.5 | 250.6 | 398.4 | 457.4 | 4.7 % | 8.6 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 7500 | all | 57.7 | 39.2 | 262.3 | 281.3 | 344.4 | 426.7 | 21.1 % | 32.0 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 600 | with a tick | 268.3 | 266.3 | 295.3 | 347.1 | 407.9 | 426.7 | 26.0 % | 32.0 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 6900 | no tick | 39.4 | 39.1 | 43.3 | 52.8 | 167.3 | 275.8 | 4.0 % | 20.7 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 7500 | all | 96.8 | 76.7 | 297.5 | 328.7 | 413.0 | 591.2 | 24.7 % | 44.3 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 600 | with a tick | 309.6 | 303.4 | 352.9 | 451.9 | 566.3 | 591.2 | 33.9 % | 44.3 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 6900 | no tick | 78.3 | 76.4 | 87.3 | 118.8 | 255.5 | 413.0 | 8.9 % | 31.0 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 7500 | all | 171.9 | 152.7 | 374.2 | 399.9 | 516.5 | 1660.4 | 30.0 % | 124.5 % | 1 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 600 | with a tick | 381.8 | 378.9 | 421.5 | 516.5 | 566.4 | 606.4 | 38.7 % | 45.5 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 6900 | no tick | 153.7 | 152.5 | 165.8 | 209.0 | 332.4 | 1660.4 | 15.7 % | 124.5 % | 1 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 30000 | all | 13.8 | 9.1 | 10.2 | 224.9 | 253.7 | 458.2 | 67.5 % | 137.5 % | 7 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 600 | with a tick | 230.0 | 224.9 | 253.7 | 343.5 | 451.9 | 458.2 | 103.1 % | 137.5 % | 7 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 29400 | no tick | 9.4 | 9.1 | 10.0 | 15.0 | 38.7 | 233.0 | 4.5 % | 69.9 % | 0 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 480000 | all | 0.9 | 0.6 | 0.7 | 0.7 | 210.9 | 408.6 | 3.6 % | 1961.1 % | 648 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 600 | with a tick | 224.1 | 219.9 | 248.4 | 317.6 | 349.8 | 408.6 | 1524.6 % | 1961.1 % | 600 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 479400 | no tick | 0.6 | 0.6 | 0.7 | 0.7 | 2.0 | 231.0 | 3.5 % | 1108.9 % | 48 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 218.8 | 147.9 | 388.4 | 442.9 | 559.7 | 671.1 | 8.3 % | 12.6 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 372.4 | 368.3 | 410.4 | 526.6 | 572.2 | 671.1 | 9.9 % | 12.6 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 146.6 | 144.4 | 158.5 | 264.7 | 380.5 | 443.1 | 5.0 % | 8.3 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 211.0 | 143.2 | 380.1 | 422.3 | 565.9 | 969.1 | 7.9 % | 18.2 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 363.6 | 359.8 | 399.7 | 468.5 | 579.0 | 969.1 | 8.8 % | 18.2 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 139.3 | 137.7 | 153.8 | 175.3 | 289.5 | 367.2 | 3.3 % | 6.9 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 217.7 | 147.8 | 390.5 | 418.3 | 495.8 | 572.3 | 7.8 % | 10.7 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 373.1 | 372.1 | 410.7 | 462.1 | 530.9 | 572.3 | 8.7 % | 10.7 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 144.5 | 144.4 | 156.7 | 175.9 | 249.9 | 294.5 | 3.3 % | 5.5 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 220.0 | 148.2 | 394.0 | 451.5 | 589.7 | 664.9 | 8.5 % | 12.5 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 375.6 | 369.7 | 429.3 | 498.5 | 619.3 | 664.9 | 9.3 % | 12.5 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 146.8 | 144.4 | 168.3 | 221.0 | 271.8 | 535.4 | 4.1 % | 10.0 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1875 | all | 119.3 | 47.1 | 285.0 | 305.9 | 442.4 | 647.3 | 5.7 % | 12.1 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 600 | with a tick | 274.2 | 273.9 | 297.8 | 374.1 | 456.4 | 647.3 | 7.0 % | 12.1 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1275 | no tick | 46.5 | 46.9 | 50.9 | 57.3 | 92.5 | 180.5 | 1.1 % | 3.4 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1875 | all | 118.4 | 47.0 | 282.6 | 301.3 | 365.9 | 505.2 | 5.7 % | 9.5 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 600 | with a tick | 272.0 | 272.5 | 291.7 | 359.4 | 457.1 | 505.2 | 6.7 % | 9.5 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1275 | no tick | 46.1 | 46.8 | 50.1 | 54.9 | 66.2 | 154.8 | 1.0 % | 2.9 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1875 | all | 372.2 | 307.3 | 544.3 | 586.5 | 690.5 | 767.2 | 11.0 % | 14.4 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 600 | with a tick | 522.6 | 516.5 | 568.0 | 664.6 | 749.5 | 767.2 | 12.5 % | 14.4 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1275 | no tick | 301.5 | 296.0 | 324.3 | 371.3 | 522.3 | 660.0 | 7.0 % | 12.4 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 1875 | all | 73.3 | 1.3 | 232.7 | 255.5 | 326.6 | 377.5 | 4.8 % | 7.1 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 600 | with a tick | 226.3 | 224.3 | 243.7 | 302.0 | 353.0 | 377.5 | 5.7 % | 7.1 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 1275 | no tick | 1.3 | 1.3 | 1.4 | 1.6 | 2.4 | 8.3 | 0.0 % | 0.2 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 145.3 | 144.4 | 157.0 | 177.8 | 293.0 | 350.5 | 3.3 % | 6.6 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 147.9 | 146.9 | 160.0 | 185.7 | 293.0 | 350.5 | 3.5 % | 6.6 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 144.1 | 144.2 | 155.5 | 171.5 | 208.4 | 324.9 | 3.2 % | 6.1 % | 0 |

### What each core case ran (read from the engine at the end)

| Case | kHz | Block | Ticks | Substeps in the last tick | Model time | std(q) at the end | Voices S/Sp/C at the end | Steals | Injections | Telemetry frames read |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|---:|
| 8 voices on three engines, automation | 48 | 256 | 606 | 16 | 4848 | 0.3880 | 3/2/3 | 0 | 8 | 304 |
| 8 voices on three engines, automation | 48 | 64 | 606 | 16 | 4848 | 0.3880 | 3/2/3 | 0 | 8 | 304 |
| 8 voices on three engines, automation | 96 | 128 | 606 | 16 | 4848 | 0.3833 | 3/2/3 | 0 | 8 | 304 |
| 8 voices on three engines, automation | 192 | 256 | 606 | 16 | 4848 | 0.3873 | 3/2/3 | 0 | 8 | 304 |
| 8 voices on three engines, automation | 48 | 16 | 606 | 16 | 4848 | 0.3880 | 3/2/3 | 0 | 8 | 304 |
| 8 voices on three engines, automation | 48 | 1 | 606 | 16 | 4848 | 0.3880 | 3/2/3 | 0 | 8 | 304 |
| 8 voices on three engines, steady | 48 | 256 | 606 | 16 | 4848 | 0.3871 | 3/2/3 | 0 | 8 | 304 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 606 | 16 | 4848 | 0.3905 | 3/3/2 | 3788 | 3796 | 304 |
| repeated reseed (every second tick) | 48 | 256 | 606 | 16 | 16 | 0.3229 | 3/2/3 | 0 | 8 | 304 |
| repeated state load (every second tick) | 48 | 256 | 606 | 16 | 8 | 0.2929 | 3/2/3 | 0 | 8 | 304 |
| Scan alone, 8 voices | 48 | 256 | 606 | 16 | 4848 | 0.3871 | 8/0/0 | 0 | 8 | 304 |
| Spectrum alone, 8 voices | 48 | 256 | 606 | 16 | 4848 | 0.3871 | 0/8/0 | 0 | 8 | 304 |
| Colony alone, 8 voices | 48 | 256 | 606 | 16 | 4848 | 0.3871 | 0/0/8 | 0 | 8 | 304 |
| field only, no voices | 48 | 256 | 606 | 16 | 4848 | 0.3904 | 0/0/0 | 0 | 0 | 304 |
| frozen field, 8 voices on three engines | 48 | 256 | 606 | 0 | 0 | 0.2111 | 3/2/3 | 0 | 0 | 304 |

The reseed and state-load cases start the field again from its seed every second tick, so their model time and
contrast are those of a field two ticks old. No case reported a solver, readout, voice or output fault.

## Packaged adapters, through their real entry points

`Morphogenesis.clap` loaded with `dlopen` and driven through `clap_entry` → factory → `process` (clack-host), and
`Morphogenesis.vst3` through `GetPluginFactory` → `IComponent`/`IAudioProcessor::process`, from the verified package `dist/morphogenesis-0.1.0-linux-x86_64`.
The patch arrives through the state call, notes and automation as the format's own events: the adapter's event
translation, parameter publishing, meter and note-end handling are inside the timed call. The editor is closed, so
telemetry is **off** in these rows (in the core rows it is on). The engine's counters are not readable through the
ABI; the tool checks that every sample is finite and at or below the ceiling and that the output is not silent.

| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |
|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 226.5 | 158.3 | 390.0 | 429.2 | 597.9 | 725.8 | 8.0 % | 13.6 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 377.0 | 374.5 | 410.9 | 512.5 | 693.6 | 725.8 | 9.6 % | 13.6 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 155.6 | 154.6 | 169.3 | 216.7 | 336.4 | 467.9 | 4.1 % | 8.8 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 223.1 | 158.5 | 379.8 | 416.8 | 492.4 | 559.5 | 7.8 % | 10.5 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 365.8 | 365.2 | 403.4 | 453.7 | 496.8 | 559.5 | 8.5 % | 10.5 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 156.0 | 156.1 | 168.6 | 189.0 | 296.4 | 329.6 | 3.5 % | 6.2 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 214.7 | 148.2 | 377.6 | 401.1 | 482.8 | 499.4 | 7.5 % | 9.4 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 363.5 | 362.0 | 393.2 | 444.9 | 485.1 | 499.4 | 8.3 % | 9.4 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 144.7 | 144.9 | 155.7 | 180.6 | 263.4 | 376.5 | 3.4 % | 7.1 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 217.8 | 147.8 | 379.2 | 407.1 | 481.3 | 614.5 | 7.6 % | 11.5 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 368.7 | 366.5 | 393.5 | 450.3 | 608.9 | 614.5 | 8.4 % | 11.5 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 146.8 | 146.9 | 156.0 | 177.9 | 249.7 | 289.7 | 3.3 % | 5.4 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 224.3 | 152.5 | 404.9 | 456.0 | 686.6 | 869.6 | 8.5 % | 16.3 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 383.3 | 376.0 | 442.2 | 527.3 | 860.0 | 869.6 | 9.9 % | 16.3 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 149.5 | 147.0 | 173.8 | 217.0 | 373.6 | 418.2 | 4.1 % | 7.8 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 214.1 | 145.8 | 387.6 | 429.8 | 661.5 | 1071.5 | 8.1 % | 20.1 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 368.9 | 363.1 | 414.6 | 490.3 | 777.1 | 1071.5 | 9.2 % | 20.1 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 141.3 | 139.1 | 157.0 | 214.9 | 293.0 | 339.9 | 4.0 % | 6.4 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 213.2 | 148.3 | 374.8 | 404.4 | 556.3 | 577.6 | 7.6 % | 10.8 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 359.2 | 356.7 | 395.5 | 512.7 | 576.9 | 577.6 | 9.6 % | 10.8 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 144.4 | 144.4 | 158.1 | 176.6 | 247.0 | 325.9 | 3.3 % | 6.1 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 218.5 | 147.3 | 392.9 | 462.5 | 636.5 | 779.7 | 8.7 % | 14.6 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 376.1 | 369.1 | 432.2 | 540.0 | 754.0 | 779.7 | 10.1 % | 14.6 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 144.3 | 143.6 | 158.4 | 198.3 | 269.3 | 320.9 | 3.7 % | 6.0 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 218.7 | 148.6 | 385.8 | 424.5 | 583.0 | 588.0 | 8.0 % | 11.0 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 370.3 | 366.5 | 404.9 | 483.4 | 586.6 | 588.0 | 9.1 % | 11.0 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 147.4 | 145.7 | 157.8 | 203.9 | 398.1 | 559.0 | 3.8 % | 10.5 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 214.9 | 147.7 | 376.0 | 395.8 | 470.2 | 595.0 | 7.4 % | 11.2 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 361.3 | 360.6 | 389.5 | 424.0 | 483.1 | 595.0 | 8.0 % | 11.2 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 146.0 | 146.9 | 158.0 | 176.2 | 198.4 | 331.2 | 3.3 % | 6.2 % | 0 |

## TDD §14 target case, 10 minutes of audio

Target (a design hypothesis of the TDD, for a dedicated machine): 48 kHz, 256-frame blocks (deadline 5.333 ms), the
worst admitted field (Evolution Rate 480, 16 substeps on every tick), both stereo channels of every readout, eight
voices including Colony, telemetry (core rows) and automation: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms, no block over the
deadline in 10 minutes.

| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |
|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 226.9 | 157.1 | 396.0 | 435.3 | 597.3 | 1454.3 | 8.2 % | 27.3 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 380.7 | 377.9 | 418.6 | 508.4 | 690.9 | 1133.9 | 9.5 % | 21.3 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 154.6 | 153.4 | 168.5 | 213.0 | 341.4 | 1454.3 | 4.0 % | 27.3 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 225.9 | 158.2 | 390.4 | 432.0 | 616.7 | 1713.6 | 8.1 % | 32.1 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 375.1 | 372.8 | 414.0 | 519.4 | 744.7 | 1713.6 | 9.7 % | 32.1 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 155.7 | 154.4 | 169.9 | 219.9 | 371.2 | 797.4 | 4.1 % | 15.0 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 228.6 | 160.0 | 390.1 | 480.7 | 748.2 | 1473.8 | 9.0 % | 27.6 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 376.3 | 367.9 | 436.7 | 601.9 | 901.2 | 1473.8 | 11.3 % | 27.6 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 159.1 | 155.7 | 183.4 | 268.1 | 418.0 | 965.0 | 5.0 % | 18.1 % | 0 |

* core: p99 is 0.435 ms (within the target); p99.9 is 0.597 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).
* CLAP: p99 is 0.432 ms (within the target); p99.9 is 0.617 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).
* VST3: p99 is 0.481 ms (within the target); p99.9 is 0.748 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).


Load average when the run ended: 2.16 5.56 5.38. Other work on the machine during a run shows up in the upper percentiles and in
the count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.
