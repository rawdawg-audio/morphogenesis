# Benchmark (TDD §14, MOR-06 / MOR-12)

`cargo xtask bench --seconds 10 --package dist/morphogenesis-0.1.0-linux-x86_64 --target-minutes 10`, Morphogenesis 0.1.0, revision `500f5ee68deb5767c675f2bce27b7bf89fbb5695+dirty`.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Load average of the machine when the run started (1, 5, 15 minutes): 2.03 4.27 12.76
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
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 239.7 | 172.3 | 423.7 | 482.7 | 633.4 | 878.1 | 9.1 % | 16.5 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 396.9 | 395.8 | 467.6 | 547.5 | 701.6 | 878.1 | 10.3 % | 16.5 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 165.7 | 167.2 | 186.5 | 245.2 | 361.1 | 431.7 | 4.6 % | 8.1 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 7500 | all | 60.7 | 43.0 | 265.4 | 290.7 | 368.0 | 622.7 | 21.8 % | 46.7 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 600 | with a tick | 271.6 | 273.0 | 304.1 | 376.3 | 483.2 | 622.7 | 28.2 % | 46.7 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 6900 | no tick | 42.4 | 42.9 | 48.4 | 56.2 | 137.7 | 381.7 | 4.2 % | 28.6 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 7500 | all | 102.8 | 84.9 | 304.3 | 339.2 | 459.3 | 678.3 | 25.4 % | 50.9 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 600 | with a tick | 314.3 | 315.3 | 363.6 | 496.1 | 615.6 | 678.3 | 37.2 % | 50.9 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 6900 | no tick | 84.4 | 83.7 | 96.6 | 162.0 | 293.8 | 459.3 | 12.1 % | 34.5 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 7500 | all | 182.7 | 165.0 | 378.8 | 435.3 | 584.6 | 830.2 | 32.6 % | 62.3 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 600 | with a tick | 400.2 | 396.4 | 479.2 | 612.5 | 762.0 | 830.2 | 45.9 % | 62.3 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 6900 | no tick | 163.8 | 161.7 | 189.6 | 264.7 | 388.2 | 719.4 | 19.9 % | 54.0 % | 0 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 30000 | all | 15.6 | 10.9 | 12.5 | 242.9 | 295.2 | 543.8 | 72.9 % | 163.1 % | 14 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 600 | with a tick | 245.1 | 242.9 | 295.2 | 387.7 | 443.0 | 543.8 | 116.3 % | 163.1 % | 14 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 29400 | no tick | 10.9 | 10.8 | 12.2 | 17.9 | 65.5 | 212.4 | 5.4 % | 63.7 % | 0 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 480000 | all | 1.0 | 0.7 | 0.8 | 0.9 | 206.3 | 601.1 | 4.3 % | 2885.1 % | 717 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 600 | with a tick | 228.4 | 220.1 | 277.5 | 376.5 | 444.9 | 601.1 | 1807.1 % | 2885.1 % | 600 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 479400 | no tick | 0.7 | 0.7 | 0.8 | 0.9 | 5.6 | 260.2 | 4.2 % | 1248.8 % | 117 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 222.7 | 159.0 | 403.3 | 439.7 | 528.6 | 606.4 | 8.2 % | 11.4 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 373.3 | 365.7 | 428.8 | 492.6 | 580.2 | 606.4 | 9.2 % | 11.4 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 151.8 | 146.4 | 175.8 | 246.9 | 352.0 | 409.7 | 4.6 % | 7.7 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 230.6 | 159.6 | 418.3 | 502.4 | 662.8 | 673.4 | 9.4 % | 12.6 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 392.1 | 388.2 | 470.1 | 564.9 | 662.8 | 670.6 | 10.6 % | 12.6 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 154.7 | 151.0 | 187.0 | 271.5 | 399.1 | 673.4 | 5.1 % | 12.6 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 243.0 | 165.2 | 433.2 | 574.1 | 864.9 | 1137.1 | 10.8 % | 21.3 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 414.0 | 405.2 | 525.2 | 649.0 | 1083.4 | 1137.1 | 12.2 % | 21.3 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 162.5 | 159.5 | 193.2 | 292.9 | 395.1 | 551.4 | 5.5 % | 10.3 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 243.8 | 166.5 | 430.5 | 516.9 | 643.8 | 841.2 | 9.7 % | 15.8 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 412.9 | 408.7 | 472.6 | 616.4 | 649.3 | 841.2 | 11.6 % | 15.8 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 164.2 | 162.6 | 185.8 | 260.9 | 330.0 | 386.3 | 4.9 % | 7.2 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1875 | all | 122.3 | 49.9 | 303.3 | 345.9 | 550.7 | 641.5 | 6.5 % | 12.0 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 600 | with a tick | 280.5 | 274.8 | 326.8 | 457.8 | 622.2 | 641.5 | 8.6 % | 12.0 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1275 | no tick | 47.8 | 46.5 | 53.6 | 67.5 | 121.4 | 269.6 | 1.3 % | 5.1 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1875 | all | 133.2 | 52.6 | 310.6 | 470.3 | 540.6 | 1380.0 | 8.8 % | 25.9 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 600 | with a tick | 302.6 | 297.0 | 406.8 | 509.6 | 540.6 | 666.8 | 9.6 % | 12.5 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1275 | no tick | 53.5 | 51.3 | 68.8 | 89.0 | 211.6 | 1380.0 | 1.7 % | 25.9 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1875 | all | 414.6 | 346.1 | 621.1 | 772.2 | 1844.7 | 2607.0 | 14.5 % | 48.9 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 600 | with a tick | 580.5 | 573.1 | 707.4 | 852.2 | 1844.7 | 1931.9 | 16.0 % | 36.2 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1275 | no tick | 336.5 | 330.8 | 402.1 | 540.8 | 917.9 | 2607.0 | 10.1 % | 48.9 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 1875 | all | 81.4 | 1.5 | 261.4 | 294.9 | 434.3 | 467.2 | 5.5 % | 8.8 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 600 | with a tick | 251.3 | 250.3 | 272.4 | 357.1 | 454.7 | 467.2 | 6.7 % | 8.8 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 1275 | no tick | 1.5 | 1.4 | 1.6 | 1.9 | 8.7 | 10.2 | 0.0 % | 0.2 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 156.4 | 156.8 | 171.6 | 227.1 | 377.7 | 394.4 | 4.3 % | 7.4 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 158.5 | 159.3 | 174.5 | 227.1 | 297.1 | 394.4 | 4.3 % | 7.4 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 155.4 | 155.3 | 168.8 | 222.5 | 333.3 | 380.7 | 4.2 % | 7.1 % | 0 |
| every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 242.3 | 162.5 | 454.9 | 533.6 | 703.9 | 958.2 | 10.0 % | 18.0 % | 0 |
| every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 427.5 | 427.6 | 500.5 | 616.0 | 847.0 | 958.2 | 11.5 % | 18.0 % | 0 |
| every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 155.2 | 155.2 | 178.3 | 266.1 | 330.1 | 354.7 | 5.0 % | 6.6 % | 0 |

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
| every motion control at full depth, 8 voices on three engines | 48 | 256 | 606 | 16 | 4848 | 0.1525 | 3/2/3 | 0 | 648 | 304 |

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
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 252.6 | 177.7 | 437.3 | 558.0 | 822.3 | 1906.4 | 10.5 % | 35.7 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 413.9 | 410.8 | 489.4 | 701.0 | 807.5 | 822.3 | 13.1 % | 15.4 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 176.7 | 172.1 | 213.0 | 309.7 | 521.1 | 1906.4 | 5.8 % | 35.7 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 248.2 | 178.6 | 434.3 | 537.3 | 682.7 | 909.9 | 10.1 % | 17.1 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 407.3 | 401.4 | 502.0 | 618.4 | 882.7 | 909.9 | 11.6 % | 17.1 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 173.4 | 169.4 | 206.7 | 290.5 | 386.1 | 579.7 | 5.4 % | 10.9 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 276.8 | 180.3 | 500.4 | 965.3 | 1162.3 | 1859.0 | 18.1 % | 34.9 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 468.8 | 422.4 | 821.4 | 1020.3 | 1597.2 | 1859.0 | 19.1 % | 34.9 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 186.5 | 169.6 | 302.7 | 433.9 | 453.2 | 482.5 | 8.1 % | 9.0 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 234.6 | 165.8 | 423.4 | 496.7 | 676.2 | 781.1 | 9.3 % | 14.6 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 394.8 | 395.4 | 468.1 | 594.0 | 714.3 | 781.1 | 11.1 % | 14.6 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 159.3 | 157.9 | 194.6 | 244.3 | 333.0 | 413.1 | 4.6 % | 7.7 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 235.1 | 163.3 | 416.3 | 504.2 | 682.4 | 762.6 | 9.5 % | 14.3 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 400.4 | 397.2 | 465.0 | 598.7 | 720.6 | 762.6 | 11.2 % | 14.3 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 157.3 | 155.2 | 179.4 | 250.4 | 318.3 | 427.5 | 4.7 % | 8.0 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 223.6 | 158.6 | 409.4 | 468.6 | 578.1 | 618.7 | 8.8 % | 11.6 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 378.9 | 383.2 | 445.8 | 556.2 | 614.0 | 618.7 | 10.4 % | 11.6 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 150.5 | 149.3 | 174.6 | 232.1 | 346.7 | 360.0 | 4.4 % | 6.7 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 242.0 | 167.6 | 452.9 | 526.2 | 700.2 | 933.6 | 9.9 % | 17.5 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 413.8 | 409.7 | 486.4 | 577.6 | 710.6 | 933.6 | 10.8 % | 17.5 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 161.2 | 158.3 | 189.5 | 271.9 | 344.9 | 383.9 | 5.1 % | 7.2 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 251.8 | 173.5 | 452.5 | 585.0 | 741.6 | 1060.0 | 11.0 % | 19.9 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 426.8 | 419.4 | 518.5 | 627.0 | 807.2 | 1060.0 | 11.8 % | 19.9 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 169.4 | 166.3 | 206.8 | 262.2 | 438.8 | 651.2 | 4.9 % | 12.2 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 239.9 | 165.4 | 432.2 | 575.5 | 802.1 | 1120.2 | 10.8 % | 21.0 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 410.8 | 403.9 | 507.4 | 675.6 | 829.7 | 1120.2 | 12.7 % | 21.0 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 159.5 | 158.2 | 182.3 | 254.6 | 417.7 | 463.9 | 4.8 % | 8.7 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 234.9 | 162.2 | 413.4 | 461.0 | 649.7 | 954.5 | 8.6 % | 17.9 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 396.3 | 397.6 | 444.1 | 538.0 | 811.9 | 954.5 | 10.1 % | 17.9 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 159.0 | 161.4 | 175.0 | 229.7 | 268.9 | 322.7 | 4.3 % | 6.1 % | 0 |
| CLAP: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 245.6 | 162.7 | 453.2 | 525.8 | 810.7 | 1038.1 | 9.9 % | 19.5 % | 0 |
| CLAP: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 432.1 | 431.2 | 501.8 | 672.6 | 904.6 | 1038.1 | 12.6 % | 19.5 % | 0 |
| CLAP: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 157.8 | 158.4 | 175.1 | 232.9 | 309.2 | 321.8 | 4.4 % | 6.0 % | 0 |
| VST3: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 256.0 | 166.3 | 484.1 | 670.4 | 786.4 | 1207.6 | 12.6 % | 22.6 % | 0 |
| VST3: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 449.3 | 434.3 | 629.4 | 752.9 | 808.5 | 1207.6 | 14.1 % | 22.6 % | 0 |
| VST3: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 165.0 | 161.1 | 227.8 | 298.9 | 400.1 | 469.1 | 5.6 % | 8.8 % | 0 |

## TDD §14 target case, 10 minutes of audio

Target (a design hypothesis of the TDD, for a dedicated machine): 48 kHz, 256-frame blocks (deadline 5.333 ms), the
worst admitted field (Evolution Rate 480, 16 substeps on every tick), both stereo channels of every readout, eight
voices including Colony, telemetry (core rows) and automation: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms, no block over the
deadline in 10 minutes.

| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |
|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 250.9 | 180.4 | 441.6 | 556.4 | 870.8 | 2980.2 | 10.4 % | 55.9 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 413.2 | 409.1 | 503.0 | 701.5 | 1052.3 | 2980.2 | 13.2 % | 55.9 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 174.5 | 171.8 | 213.7 | 305.4 | 510.4 | 1948.1 | 5.7 % | 36.5 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 253.4 | 181.0 | 444.3 | 556.9 | 849.9 | 3058.3 | 10.4 % | 57.3 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 417.4 | 411.6 | 507.5 | 725.1 | 989.0 | 3058.3 | 13.6 % | 57.3 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 176.3 | 173.3 | 214.6 | 306.0 | 446.9 | 1001.2 | 5.7 % | 18.8 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 246.9 | 177.5 | 432.2 | 535.3 | 815.9 | 1413.2 | 10.0 % | 26.5 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 404.5 | 401.5 | 482.9 | 658.3 | 971.6 | 1349.8 | 12.3 % | 25.3 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 172.7 | 171.1 | 202.8 | 323.0 | 504.8 | 1413.2 | 6.1 % | 26.5 % | 0 |

* core: p99 is 0.556 ms (within the target); p99.9 is 0.871 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).
* CLAP: p99 is 0.557 ms (within the target); p99.9 is 0.850 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).
* VST3: p99 is 0.535 ms (within the target); p99.9 is 0.816 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).


Load average when the run ended: 1.46 3.44 11.59. Other work on the machine during a run shows up in the upper percentiles and in
the count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.
