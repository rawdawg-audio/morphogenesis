# Benchmark (TDD §14, MOR-06 / MOR-12)

`cargo xtask bench --seconds 10 --package dist/morphogenesis-0.1.0-linux-x86_64 --target-minutes 10`, Morphogenesis 0.1.0, revision `7a1e409042bd6f31b04317216e826e013980795c`.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Load average of the machine when the run started (1, 5, 15 minutes): 21.50 21.89 14.48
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
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 286.7 | 197.6 | 522.8 | 722.0 | 864.7 | 880.7 | 13.5 % | 16.5 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 475.0 | 448.9 | 673.6 | 809.7 | 866.6 | 880.7 | 15.2 % | 16.5 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 198.0 | 190.7 | 273.7 | 335.2 | 392.8 | 426.3 | 6.3 % | 8.0 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 7500 | all | 70.7 | 47.7 | 298.5 | 348.5 | 539.9 | 669.3 | 26.1 % | 50.2 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 600 | with a tick | 318.9 | 305.4 | 453.9 | 542.4 | 604.8 | 669.3 | 40.7 % | 50.2 % | 0 |
| 8 voices on three engines, automation | 48 | 64 | 3/2/3 | 6900 | no tick | 49.1 | 46.9 | 62.4 | 95.0 | 221.7 | 260.2 | 7.1 % | 19.5 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 7500 | all | 120.7 | 92.7 | 342.1 | 416.6 | 651.7 | 666.3 | 31.2 % | 50.0 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 600 | with a tick | 373.3 | 351.0 | 558.8 | 656.3 | 663.6 | 666.3 | 49.2 % | 50.0 % | 0 |
| 8 voices on three engines, automation | 96 | 128 | 3/2/3 | 6900 | no tick | 98.8 | 92.4 | 148.8 | 202.5 | 306.7 | 497.5 | 15.2 % | 37.3 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 7500 | all | 212.9 | 184.3 | 433.7 | 513.4 | 737.2 | 936.9 | 38.5 % | 70.3 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 600 | with a tick | 462.1 | 443.1 | 619.6 | 762.7 | 814.8 | 936.9 | 57.2 % | 70.3 % | 0 |
| 8 voices on three engines, automation | 192 | 256 | 3/2/3 | 6900 | no tick | 191.2 | 181.8 | 258.6 | 339.6 | 420.9 | 646.3 | 25.5 % | 48.5 % | 0 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 30000 | all | 21.7 | 13.8 | 24.2 | 317.9 | 557.3 | 781.0 | 95.4 % | 234.3 % | 205 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 600 | with a tick | 347.8 | 317.9 | 557.3 | 628.8 | 663.7 | 781.0 | 188.6 % | 234.3 % | 205 |
| 8 voices on three engines, automation | 48 | 16 | 3/2/3 | 29400 | no tick | 15.0 | 13.8 | 21.9 | 29.3 | 100.1 | 242.1 | 8.8 % | 72.6 % | 0 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 480000 | all | 1.4 | 0.9 | 1.4 | 1.8 | 285.0 | 682.2 | 8.8 % | 3274.4 % | 737 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 600 | with a tick | 332.0 | 302.9 | 519.1 | 595.9 | 643.5 | 682.2 | 2860.5 % | 3274.4 % | 600 |
| 8 voices on three engines, automation | 48 | 1 | 3/2/3 | 479400 | no tick | 1.0 | 0.9 | 1.4 | 1.8 | 4.9 | 233.7 | 8.6 % | 1121.5 % | 137 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 314.1 | 212.2 | 700.6 | 871.5 | 931.7 | 972.7 | 16.3 % | 18.2 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 533.1 | 481.9 | 851.1 | 900.6 | 963.1 | 972.7 | 16.9 % | 18.2 % | 0 |
| 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 211.1 | 193.2 | 311.3 | 334.5 | 380.6 | 396.7 | 6.3 % | 7.4 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 289.1 | 196.9 | 551.6 | 840.5 | 1100.7 | 1111.1 | 15.8 % | 20.8 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 492.8 | 457.0 | 789.5 | 1047.2 | 1102.9 | 1111.1 | 19.6 % | 20.8 % | 0 |
| note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 193.3 | 180.1 | 277.6 | 411.7 | 647.6 | 845.2 | 7.7 % | 15.8 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 354.6 | 246.2 | 759.2 | 942.1 | 1272.5 | 1289.9 | 17.7 % | 24.2 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 607.5 | 554.5 | 906.1 | 1013.0 | 1285.7 | 1289.9 | 19.0 % | 24.2 % | 0 |
| repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 235.6 | 219.5 | 328.3 | 418.9 | 582.1 | 630.8 | 7.9 % | 11.8 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 324.0 | 224.7 | 630.5 | 820.0 | 951.3 | 1153.8 | 15.4 % | 21.6 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 552.0 | 529.7 | 794.8 | 900.5 | 952.9 | 1153.8 | 16.9 % | 21.6 % | 0 |
| repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 216.7 | 211.7 | 284.6 | 359.5 | 488.4 | 508.7 | 6.7 % | 9.5 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1875 | all | 183.7 | 76.4 | 466.2 | 609.0 | 729.8 | 1211.1 | 11.4 % | 22.7 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 600 | with a tick | 414.9 | 393.2 | 595.6 | 668.7 | 1097.6 | 1211.1 | 12.5 % | 22.7 % | 0 |
| Scan alone, 8 voices | 48 | 256 | 8/0/0 | 1275 | no tick | 74.9 | 69.6 | 106.5 | 131.5 | 263.8 | 533.3 | 2.5 % | 10.0 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1875 | all | 166.2 | 71.0 | 426.5 | 554.3 | 657.5 | 742.9 | 10.4 % | 13.9 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 600 | with a tick | 375.9 | 360.3 | 493.0 | 583.9 | 703.4 | 742.9 | 10.9 % | 13.9 % | 0 |
| Spectrum alone, 8 voices | 48 | 256 | 0/8/0 | 1275 | no tick | 67.5 | 64.7 | 88.3 | 111.8 | 148.9 | 173.4 | 2.1 % | 3.3 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1875 | all | 566.8 | 479.1 | 891.5 | 1124.5 | 1446.9 | 1934.1 | 21.1 % | 36.3 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 600 | with a tick | 796.5 | 766.1 | 1092.5 | 1251.2 | 1517.7 | 1934.1 | 23.5 % | 36.3 % | 0 |
| Colony alone, 8 voices | 48 | 256 | 0/0/8 | 1275 | no tick | 458.7 | 450.7 | 569.4 | 646.8 | 861.0 | 1187.5 | 12.1 % | 22.3 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 1875 | all | 105.5 | 2.0 | 366.7 | 506.2 | 623.2 | 633.4 | 9.5 % | 11.9 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 600 | with a tick | 325.5 | 306.8 | 490.4 | 553.3 | 631.2 | 633.4 | 10.4 % | 11.9 % | 0 |
| field only, no voices | 48 | 256 | 0/0/0 | 1275 | no tick | 2.0 | 1.9 | 3.6 | 4.0 | 7.9 | 16.5 | 0.1 % | 0.3 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 220.1 | 206.6 | 284.9 | 436.1 | 661.0 | 930.0 | 8.2 % | 17.4 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 224.3 | 212.9 | 288.2 | 430.5 | 661.0 | 661.1 | 8.1 % | 12.4 % | 0 |
| frozen field, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 218.2 | 205.5 | 280.5 | 436.1 | 572.4 | 930.0 | 8.2 % | 17.4 % | 0 |
| every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 335.4 | 221.4 | 641.6 | 894.9 | 1061.3 | 1215.5 | 16.8 % | 22.8 % | 0 |
| every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 593.4 | 564.8 | 848.4 | 980.0 | 1187.0 | 1215.5 | 18.4 % | 22.8 % | 0 |
| every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 214.0 | 205.8 | 278.5 | 336.5 | 458.9 | 591.4 | 6.3 % | 11.1 % | 0 |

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
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 335.7 | 232.4 | 728.5 | 876.9 | 910.8 | 1305.8 | 16.4 % | 24.5 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 558.6 | 512.2 | 861.8 | 891.7 | 983.7 | 1305.8 | 16.7 % | 24.5 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 230.8 | 216.5 | 329.6 | 355.5 | 385.1 | 458.4 | 6.7 % | 8.6 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 308.3 | 225.4 | 555.9 | 755.8 | 879.6 | 888.1 | 14.2 % | 16.7 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 503.7 | 477.1 | 684.2 | 869.1 | 882.1 | 888.1 | 16.3 % | 16.7 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 216.4 | 205.1 | 297.8 | 346.0 | 458.5 | 507.9 | 6.5 % | 9.5 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 285.7 | 200.2 | 510.4 | 650.0 | 761.3 | 1044.7 | 12.2 % | 19.6 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 479.2 | 466.8 | 579.4 | 731.9 | 825.2 | 1044.7 | 13.7 % | 19.6 % | 0 |
| CLAP: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 194.6 | 189.3 | 231.6 | 284.7 | 337.7 | 577.3 | 5.3 % | 10.8 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1875 | all | 284.1 | 199.4 | 517.9 | 630.4 | 729.5 | 801.9 | 11.8 % | 15.0 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 600 | with a tick | 477.3 | 465.5 | 603.8 | 688.9 | 733.6 | 801.9 | 12.9 % | 15.0 % | 0 |
| VST3: 8 voices on three engines, steady | 48 | 256 | 3/2/3 | 1275 | no tick | 193.1 | 188.8 | 230.2 | 287.3 | 346.3 | 570.1 | 5.4 % | 10.7 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 274.5 | 191.1 | 503.5 | 648.6 | 773.2 | 916.4 | 12.2 % | 17.2 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 466.8 | 449.9 | 609.1 | 740.8 | 795.1 | 916.4 | 13.9 % | 17.2 % | 0 |
| CLAP: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 184.0 | 177.7 | 234.0 | 280.8 | 314.7 | 322.2 | 5.3 % | 6.0 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1875 | all | 292.8 | 204.1 | 548.1 | 688.8 | 825.7 | 937.7 | 12.9 % | 17.6 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 600 | with a tick | 498.1 | 477.2 | 672.7 | 778.3 | 827.9 | 937.7 | 14.6 % | 17.6 % | 0 |
| VST3: note storm (a steal and an injection every 128 frames) | 48 | 256 | 3/2/3 | 1275 | no tick | 196.2 | 191.2 | 242.2 | 301.0 | 348.3 | 430.5 | 5.6 % | 8.1 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 285.7 | 198.3 | 533.3 | 686.6 | 803.1 | 964.5 | 12.9 % | 18.1 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 486.7 | 470.3 | 660.9 | 753.7 | 825.8 | 964.5 | 14.1 % | 18.1 % | 0 |
| CLAP: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 191.1 | 186.8 | 238.2 | 286.0 | 347.9 | 437.1 | 5.4 % | 8.2 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 290.1 | 200.5 | 533.2 | 708.8 | 843.1 | 936.6 | 13.3 % | 17.6 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 490.1 | 473.2 | 650.3 | 788.5 | 843.2 | 936.6 | 14.8 % | 17.6 % | 0 |
| VST3: repeated reseed (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 195.9 | 188.4 | 261.0 | 335.4 | 378.9 | 387.6 | 6.3 % | 7.3 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 257.8 | 182.1 | 486.0 | 581.8 | 858.9 | 1169.6 | 10.9 % | 21.9 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 437.3 | 427.3 | 544.4 | 762.9 | 873.0 | 1169.6 | 14.3 % | 21.9 % | 0 |
| CLAP: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 173.4 | 169.4 | 218.3 | 286.3 | 398.8 | 407.5 | 5.4 % | 7.6 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1875 | all | 237.8 | 166.0 | 445.5 | 534.4 | 688.7 | 886.9 | 10.0 % | 16.6 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 600 | with a tick | 403.3 | 386.0 | 492.4 | 594.2 | 791.4 | 886.9 | 11.1 % | 16.6 % | 0 |
| VST3: repeated state load (every second tick) | 48 | 256 | 3/2/3 | 1275 | no tick | 159.9 | 154.4 | 188.7 | 267.2 | 350.8 | 364.1 | 5.0 % | 6.8 % | 0 |
| CLAP: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 264.5 | 177.3 | 492.4 | 580.4 | 756.7 | 784.5 | 10.9 % | 14.7 % | 0 |
| CLAP: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 461.5 | 456.1 | 539.6 | 716.6 | 758.4 | 784.5 | 13.4 % | 14.7 % | 0 |
| CLAP: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 171.8 | 171.2 | 199.0 | 269.9 | 386.2 | 406.1 | 5.1 % | 7.6 % | 0 |
| VST3: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1875 | all | 254.8 | 176.0 | 492.1 | 568.7 | 742.2 | 834.4 | 10.7 % | 15.6 % | 0 |
| VST3: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 600 | with a tick | 445.7 | 430.0 | 534.4 | 670.2 | 771.7 | 834.4 | 12.6 % | 15.6 % | 0 |
| VST3: every motion control at full depth, 8 voices on three engines | 48 | 256 | 3/2/3 | 1275 | no tick | 165.0 | 158.2 | 199.7 | 254.4 | 319.4 | 411.4 | 4.8 % | 7.7 % | 0 |

## TDD §14 target case, 10 minutes of audio

Target (a design hypothesis of the TDD, for a dedicated machine): 48 kHz, 256-frame blocks (deadline 5.333 ms), the
worst admitted field (Evolution Rate 480, 16 substeps on every tick), both stereo channels of every readout, eight
voices including Colony, telemetry (core rows) and automation: p99 ≤ 1.6 ms, p99.9 ≤ 2.7 ms, no block over the
deadline in 10 minutes.

| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |
|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 260.7 | 188.5 | 464.8 | 573.2 | 791.4 | 3919.2 | 10.7 % | 73.5 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 428.4 | 421.5 | 533.4 | 670.0 | 917.8 | 2082.4 | 12.6 % | 39.0 % | 0 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 181.9 | 177.6 | 223.9 | 309.9 | 439.6 | 3919.2 | 5.8 % | 73.5 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 259.0 | 188.3 | 463.4 | 563.4 | 786.9 | 1891.2 | 10.6 % | 35.5 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 424.2 | 414.8 | 522.6 | 665.9 | 966.8 | 1873.0 | 12.5 % | 35.1 % | 0 |
| CLAP: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 181.2 | 177.0 | 221.7 | 305.8 | 459.5 | 1891.2 | 5.7 % | 35.5 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 112500 | all | 259.0 | 187.7 | 460.2 | 562.1 | 834.8 | 2213.0 | 10.5 % | 41.5 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 36000 | with a tick | 424.2 | 418.1 | 522.2 | 668.4 | 1027.3 | 2213.0 | 12.5 % | 41.5 % | 0 |
| VST3: 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 76500 | no tick | 181.2 | 177.8 | 224.1 | 313.7 | 450.2 | 2116.6 | 5.9 % | 39.7 % | 0 |

* core: p99 is 0.573 ms (within the target); p99.9 is 0.791 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).
* CLAP: p99 is 0.563 ms (within the target); p99.9 is 0.787 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).
* VST3: p99 is 0.562 ms (within the target); p99.9 is 0.835 ms (within the target); 0 of 112500 blocks exceeded the 5.333 ms deadline (within the target).


Load average when the run ended: 4.87 15.80 13.08. Other work on the machine during a run shows up in the upper percentiles and in
the count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.
