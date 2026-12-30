# Benchmark (TDD §14, MOR-06 / MOR-12)

`cargo xtask bench --seconds 10 --package dist/morphogenesis-0.1.0-linux-x86_64`, Morphogenesis 0.1.0, revision `1355e27f2f17b45cc577057d49543291a56a87c6+dirty`.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Load average of the machine when the run started (1, 5, 15 minutes): 10.89 12.01 6.70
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
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 321.7 | 241.7 | 725.5 | 785.7 | 815.5 | 832.4 | 14.7 % | 15.6 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 538.9 | 484.8 | 768.5 | 807.3 | 816.9 | 832.4 | 15.1 % | 15.6 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 219.5 | 204.9 | 297.9 | 334.6 | 397.7 | 439.8 | 6.3 % | 8.2 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 7500 | all | 68.1 | 45.5 | 287.8 | 324.2 | 517.7 | 781.7 | 24.3 % | 58.6 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 600 | with a tick | 307.5 | 294.6 | 393.2 | 520.9 | 667.7 | 781.7 | 39.1 % | 58.6 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 6900 | no tick | 47.3 | 44.6 | 60.0 | 80.1 | 148.1 | 544.8 | 6.0 % | 40.9 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 7500 | all | 103.9 | 83.9 | 307.5 | 337.2 | 536.8 | 907.4 | 25.3 % | 68.1 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 600 | with a tick | 321.7 | 315.5 | 353.1 | 545.5 | 595.0 | 907.4 | 40.9 % | 68.1 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 6900 | no tick | 85.0 | 82.6 | 95.0 | 128.7 | 223.5 | 396.2 | 9.7 % | 29.7 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 7500 | all | 190.2 | 163.8 | 387.7 | 464.6 | 661.2 | 876.5 | 34.8 % | 65.7 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 600 | with a tick | 413.2 | 393.5 | 533.5 | 670.0 | 710.8 | 876.5 | 50.3 % | 65.7 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 6900 | no tick | 170.8 | 162.8 | 218.1 | 272.1 | 425.6 | 628.1 | 20.4 % | 47.1 % | 0 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 30000 | all | 16.5 | 10.4 | 17.7 | 241.9 | 424.8 | 2034.4 | 72.6 % | 610.3 % | 58 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 600 | with a tick | 264.1 | 241.8 | 423.9 | 483.0 | 525.6 | 588.1 | 144.9 % | 176.4 % | 57 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 29400 | no tick | 11.4 | 10.4 | 16.6 | 20.1 | 58.2 | 2034.4 | 6.0 % | 610.3 % | 1 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 480000 | all | 1.4 | 0.9 | 1.3 | 1.6 | 278.1 | 1094.9 | 7.6 % | 5255.6 % | 799 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 600 | with a tick | 355.6 | 296.9 | 506.2 | 548.7 | 834.9 | 1094.9 | 2633.7 % | 5255.6 % | 600 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 479400 | no tick | 1.0 | 0.9 | 1.3 | 1.5 | 9.5 | 263.5 | 7.4 % | 1265.0 % | 199 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 250.1 | 169.3 | 459.0 | 630.8 | 709.8 | 804.1 | 11.8 % | 15.1 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 420.6 | 402.8 | 615.3 | 663.0 | 713.2 | 804.1 | 12.4 % | 15.1 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 169.8 | 163.2 | 229.2 | 288.9 | 369.5 | 446.7 | 5.4 % | 8.4 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 556.6 | 363.2 | 1052.2 | 1287.4 | 1565.1 | 1812.2 | 24.1 % | 34.0 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 985.5 | 979.1 | 1258.5 | 1349.5 | 1565.1 | 1657.8 | 25.3 % | 31.1 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 354.7 | 341.2 | 497.3 | 561.8 | 658.5 | 1812.2 | 10.5 % | 34.0 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 574.1 | 368.5 | 1054.3 | 1164.2 | 2404.2 | 7276.4 | 21.8 % | 136.4 % | 1 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 1033.2 | 1008.8 | 1114.5 | 1332.8 | 3253.0 | 7276.4 | 25.0 % | 136.4 % | 1 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 358.1 | 348.4 | 399.9 | 444.3 | 651.0 | 1105.6 | 8.3 % | 20.7 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 593.1 | 372.3 | 1076.1 | 1158.0 | 3949.1 | 20389.7 | 21.7 % | 382.3 % | 2 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 1043.5 | 1023.9 | 1130.4 | 1364.9 | 2850.9 | 5636.9 | 25.6 % | 105.7 % | 1 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 381.1 | 352.6 | 407.2 | 468.1 | 2154.1 | 20389.7 | 8.8 % | 382.3 % | 1 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1875 | all | 342.0 | 135.1 | 807.9 | 914.6 | 1266.1 | 3362.5 | 17.1 % | 63.0 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 600 | with a tick | 781.7 | 766.2 | 860.8 | 1043.0 | 2198.4 | 3362.5 | 19.6 % | 63.0 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1275 | no tick | 135.1 | 130.0 | 163.3 | 179.1 | 262.5 | 382.7 | 3.4 % | 7.2 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1875 | all | 343.2 | 134.3 | 805.4 | 866.4 | 1477.2 | 2625.7 | 16.2 % | 49.2 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 600 | with a tick | 781.1 | 772.0 | 836.5 | 982.6 | 1477.2 | 2625.7 | 18.4 % | 49.2 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1275 | no tick | 137.2 | 130.0 | 163.6 | 191.2 | 435.7 | 1899.2 | 3.6 % | 35.6 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1875 | all | 1180.4 | 1166.4 | 1948.2 | 2137.4 | 20815.7 | 21428.2 | 40.1 % | 401.8 % | 6 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 600 | with a tick | 1648.4 | 1426.6 | 2017.9 | 2249.6 | 3976.3 | 21428.2 | 42.2 % | 401.8 % | 1 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1275 | no tick | 960.2 | 748.3 | 1229.1 | 1337.4 | 20796.5 | 21122.2 | 25.1 % | 396.0 % | 5 |
| field only, no voices | 48 | 256 | 0/0/0 | 1875 | all | 220.8 | 4.8 | 670.3 | 774.4 | 1246.2 | 20732.7 | 14.5 % | 388.7 % | 1 |
| field only, no voices | 48 | 256 | 0/0/0 | 600 | with a tick | 679.8 | 634.9 | 721.5 | 1034.0 | 1385.7 | 20732.7 | 19.4 % | 388.7 % | 1 |
| field only, no voices | 48 | 256 | 0/0/0 | 1275 | no tick | 4.8 | 4.6 | 5.2 | 5.8 | 38.2 | 58.0 | 0.1 % | 1.1 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 369.7 | 360.1 | 417.8 | 532.4 | 905.1 | 1209.9 | 10.0 % | 22.7 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 374.1 | 367.6 | 421.8 | 493.6 | 649.1 | 707.4 | 9.3 % | 13.3 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 367.6 | 354.8 | 413.2 | 577.0 | 905.1 | 1209.9 | 10.8 % | 22.7 % | 0 |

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
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 632.7 | 411.2 | 1102.4 | 1374.7 | 3359.2 | 11152.7 | 25.8 % | 209.1 % | 2 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 1097.4 | 1031.3 | 1335.2 | 1686.9 | 10383.3 | 11152.7 | 31.6 % | 209.1 % | 2 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 413.9 | 390.2 | 574.4 | 697.3 | 1340.0 | 2130.4 | 13.1 % | 39.9 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 492.1 | 385.9 | 1051.2 | 1380.6 | 3866.6 | 4490.2 | 25.9 % | 84.2 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 821.8 | 898.2 | 1348.8 | 1492.9 | 4003.1 | 4490.2 | 28.0 % | 84.2 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 336.9 | 361.1 | 582.6 | 677.6 | 1388.4 | 3866.6 | 12.7 % | 72.5 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 232.5 | 159.7 | 401.5 | 496.9 | 657.5 | 824.7 | 9.3 % | 15.5 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 387.1 | 378.5 | 439.0 | 570.7 | 762.1 | 824.7 | 10.7 % | 15.5 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 159.8 | 155.3 | 178.5 | 257.5 | 392.7 | 507.8 | 4.8 % | 9.5 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 230.0 | 158.2 | 398.7 | 483.8 | 683.1 | 764.6 | 9.1 % | 14.3 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 384.8 | 375.6 | 452.5 | 619.0 | 749.1 | 764.6 | 11.6 % | 14.3 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 157.1 | 154.5 | 179.1 | 230.6 | 326.8 | 413.0 | 4.3 % | 7.7 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 227.0 | 156.8 | 396.7 | 485.9 | 625.5 | 806.7 | 9.1 % | 15.1 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 380.6 | 373.9 | 443.1 | 568.6 | 636.0 | 806.7 | 10.7 % | 15.1 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 154.7 | 149.6 | 184.8 | 288.6 | 359.9 | 525.6 | 5.4 % | 9.9 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 224.8 | 156.7 | 391.6 | 449.6 | 635.7 | 806.2 | 8.4 % | 15.1 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 377.6 | 370.7 | 432.3 | 531.1 | 727.4 | 806.2 | 10.0 % | 15.1 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 152.8 | 149.1 | 170.6 | 244.5 | 318.4 | 443.2 | 4.6 % | 8.3 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 230.3 | 156.2 | 403.9 | 480.4 | 589.6 | 809.9 | 9.0 % | 15.2 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 387.8 | 379.3 | 445.7 | 556.6 | 624.0 | 809.9 | 10.4 % | 15.2 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 156.3 | 152.6 | 174.3 | 245.9 | 369.8 | 420.1 | 4.6 % | 7.9 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 230.0 | 155.5 | 402.4 | 453.4 | 586.8 | 655.0 | 8.5 % | 12.3 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 386.5 | 380.1 | 441.1 | 520.9 | 605.9 | 655.0 | 9.8 % | 12.3 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 156.4 | 154.2 | 174.8 | 245.1 | 433.8 | 535.0 | 4.6 % | 10.0 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 236.5 | 159.4 | 417.0 | 546.8 | 696.7 | 919.1 | 10.3 % | 17.2 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 396.1 | 380.3 | 510.0 | 588.8 | 727.8 | 919.1 | 11.0 % | 17.2 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 161.4 | 154.1 | 213.2 | 296.8 | 396.2 | 505.6 | 5.6 % | 9.5 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 216.2 | 150.2 | 387.2 | 439.4 | 700.2 | 781.9 | 8.2 % | 14.7 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 365.4 | 357.0 | 421.0 | 581.2 | 734.4 | 781.9 | 10.9 % | 14.7 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 145.9 | 143.7 | 166.7 | 222.7 | 328.1 | 521.3 | 4.2 % | 9.8 % | 0 |

Load average when the run ended: 10.48 11.84 6.76. Other work on the machine during a run shows up in the upper percentiles and in
the count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.
