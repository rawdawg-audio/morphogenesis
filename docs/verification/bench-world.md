# Benchmark (TDD §14, MOR-06 / MOR-12)

`cargo xtask bench --seconds 10`, Morphogenesis 0.1.0, revision `1af3d4e49d1139ddf97d5729822ed85f1cb0141f+dirty`.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Load average of the machine when the run started (1, 5, 15 minutes): 26.89 31.91 37.88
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
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 967.3 | 431.6 | 2224.1 | 8364.4 | 22947.5 | 31783.6 | 156.8 % | 595.9 % | 35 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 1654.3 | 1066.0 | 3504.6 | 15039.2 | 23016.0 | 31783.6 | 282.0 % | 595.9 % | 21 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 644.0 | 398.9 | 1173.4 | 5827.7 | 20762.4 | 22947.5 | 109.3 % | 430.3 % | 14 |

### What each core case ran (read from the engine at the end)

| Case | kHz | Block | Ticks | Substeps in the last tick | Model time | std(q) at the end | Voices S/Sp/C at the end | Steals | Injections | Telemetry frames read |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|---:|
| 8 voices on three engines, automation | 48 | 256 | 606 | 16 | 4848 | 0.3880 | 3/2/3 | 0 | 8 | 304 |

The reseed and state-load cases start the field again from its seed every second tick, so their model time and
contrast are those of a field two ticks old. No case reported a solver, readout, voice or output fault.

**`--world-only`: of the classic cases only the first was run, as a reference taken in the same run.**

## World engine (ADR 0009)

48 kHz, 256-frame blocks (deadline 5.333 ms), one held note, the world's medium at its own rate and its body on
every sample; underneath, the same worst-case chemical field and the voice that carries the note, both unheard.
Every world on A2; then the three whose medium is clocked by the key on A3, A4 and C5, where the medium takes 2, 4
and 4.8 steps per sample (ADR 0009): their cost grows with the key. *Mean of deadline* is the share of one core the instrument takes with that world. The World
engine has no cost target; these are measurements. A world whose blocks pass the deadline **cannot play in real
time at this block size on this machine in this state**.

| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |
|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| World: Struck Rooms on A2 | 48 | 256 | 1/0/0 | 1875 | all | 5754.8 | 4742.8 | 11916.2 | 26644.7 | 35392.9 | 46283.4 | 499.6 % | 867.8 % | 813 |
| World: Struck Rooms on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 6295.2 | 4917.1 | 15829.0 | 27420.8 | 29315.8 | 31513.0 | 514.1 % | 590.9 % | 276 |
| World: Struck Rooms on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 5500.4 | 4596.6 | 10365.8 | 26341.5 | 35392.9 | 46283.4 | 493.9 % | 867.8 % | 537 |
| World: Ring Harp on A2 | 48 | 256 | 1/0/0 | 1875 | all | 3381.4 | 3528.1 | 4931.7 | 6410.8 | 14997.2 | 24244.0 | 120.2 % | 454.6 % | 34 |
| World: Ring Harp on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 3827.2 | 4070.2 | 5131.6 | 10914.6 | 14997.2 | 20409.2 | 204.6 % | 382.7 % | 20 |
| World: Ring Harp on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 3171.7 | 3429.9 | 4301.2 | 5336.3 | 9863.6 | 24244.0 | 100.1 % | 454.6 % | 14 |
| World: Spiral Harp on A2 | 48 | 256 | 1/0/0 | 1875 | all | 3037.6 | 2587.4 | 4817.6 | 6711.3 | 24380.6 | 29332.9 | 125.8 % | 550.0 % | 44 |
| World: Spiral Harp on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 3316.7 | 2827.3 | 5069.5 | 6178.9 | 10493.6 | 10598.9 | 115.9 % | 198.7 % | 19 |
| World: Spiral Harp on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 2906.3 | 2426.8 | 4205.7 | 7196.1 | 24380.6 | 29332.9 | 134.9 % | 550.0 % | 25 |
| World: Struck Sheet on A2 | 48 | 256 | 1/0/0 | 1875 | all | 11067.0 | 10502.7 | 17595.7 | 36063.0 | 48709.3 | 76940.7 | 676.2 % | 1442.6 % | 1843 |
| World: Struck Sheet on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 11485.2 | 11016.2 | 17654.2 | 36113.3 | 45179.7 | 48709.3 | 677.1 % | 913.3 % | 595 |
| World: Struck Sheet on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 10870.2 | 10314.2 | 17497.9 | 35609.8 | 47972.9 | 76940.7 | 667.7 % | 1442.6 % | 1248 |
| World: Beaten Sheet on A2 | 48 | 256 | 1/0/0 | 1875 | all | 5926.6 | 5334.1 | 11209.1 | 25984.9 | 32498.9 | 37847.2 | 487.2 % | 709.6 % | 938 |
| World: Beaten Sheet on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 6256.1 | 5901.7 | 11565.9 | 25915.0 | 27883.9 | 37304.8 | 485.9 % | 699.5 % | 375 |
| World: Beaten Sheet on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 5771.5 | 5218.7 | 11129.3 | 26226.3 | 31925.1 | 37847.2 | 491.7 % | 709.6 % | 563 |
| World: Sinking Drum on A2 | 48 | 256 | 1/0/0 | 1875 | all | 3079.9 | 2782.2 | 4861.8 | 5700.6 | 7217.8 | 7763.4 | 106.9 % | 145.6 % | 46 |
| World: Sinking Drum on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 3350.5 | 3030.5 | 5155.0 | 6112.9 | 7161.7 | 7673.1 | 114.6 % | 143.9 % | 26 |
| World: Sinking Drum on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 2952.5 | 2647.7 | 4625.8 | 5615.8 | 6819.5 | 7763.4 | 105.3 % | 145.6 % | 20 |
| World: Damped Drum on A2 | 48 | 256 | 1/0/0 | 1875 | all | 3644.6 | 3047.6 | 6034.8 | 7514.9 | 14692.6 | 15894.2 | 140.9 % | 298.0 % | 223 |
| World: Damped Drum on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 3987.3 | 3311.7 | 6581.7 | 7546.7 | 14692.6 | 15892.4 | 141.5 % | 298.0 % | 110 |
| World: Damped Drum on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 3483.3 | 2839.9 | 5705.6 | 7278.3 | 11308.8 | 15894.2 | 136.5 % | 298.0 % | 113 |
| World: Remembering Drum on A2 | 48 | 256 | 1/0/0 | 1875 | all | 6088.0 | 4850.1 | 19264.3 | 27773.7 | 39050.0 | 43063.1 | 520.8 % | 807.4 % | 719 |
| World: Remembering Drum on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 6264.1 | 5375.2 | 14206.5 | 27517.6 | 33396.0 | 39050.0 | 516.0 % | 732.2 % | 308 |
| World: Remembering Drum on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 6005.2 | 4693.7 | 20172.9 | 28264.1 | 36727.5 | 43063.1 | 530.0 % | 807.4 % | 411 |
| World: Burst on A2 | 48 | 256 | 1/0/0 | 1875 | all | 8247.8 | 8049.9 | 11008.5 | 28287.2 | 31989.6 | 41728.3 | 530.4 % | 782.4 % | 1670 |
| World: Burst on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 8687.9 | 8526.6 | 11544.6 | 27793.4 | 31989.6 | 35139.4 | 521.1 % | 658.9 % | 554 |
| World: Burst on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 8040.7 | 7823.0 | 10677.4 | 28287.2 | 30062.8 | 41728.3 | 530.4 % | 782.4 % | 1116 |
| World: Footsteps on A2 | 48 | 256 | 1/0/0 | 1875 | all | 3403.0 | 3299.5 | 4990.6 | 9188.9 | 25114.7 | 34298.7 | 172.3 % | 643.1 % | 59 |
| World: Footsteps on A2 | 48 | 256 | 1/0/0 | 600 | with a tick | 3776.2 | 3713.0 | 5375.8 | 9188.9 | 24990.7 | 25114.7 | 172.3 % | 470.9 % | 31 |
| World: Footsteps on A2 | 48 | 256 | 1/0/0 | 1275 | no tick | 3227.4 | 3204.1 | 4400.0 | 7633.5 | 24595.4 | 34298.7 | 143.1 % | 643.1 % | 28 |
| World: Struck Rooms on A3 | 48 | 256 | 1/0/0 | 1875 | all | 8521.6 | 8579.1 | 12126.9 | 14127.3 | 31609.8 | 35980.6 | 264.9 % | 674.6 % | 1816 |
| World: Struck Rooms on A3 | 48 | 256 | 1/0/0 | 600 | with a tick | 8951.2 | 9050.8 | 12603.1 | 15277.5 | 18836.0 | 35980.6 | 286.5 % | 674.6 % | 593 |
| World: Struck Rooms on A3 | 48 | 256 | 1/0/0 | 1275 | no tick | 8319.4 | 8404.9 | 11720.4 | 13537.3 | 21886.2 | 34722.6 | 253.8 % | 651.0 % | 1223 |
| World: Struck Rooms on A4 | 48 | 256 | 1/0/0 | 1875 | all | 22989.4 | 22834.4 | 42784.5 | 61250.1 | 79635.8 | 103742.6 | 1148.4 % | 1945.2 % | 1875 |
| World: Struck Rooms on A4 | 48 | 256 | 1/0/0 | 600 | with a tick | 23590.1 | 23408.0 | 43958.7 | 61818.7 | 79635.8 | 103742.6 | 1159.1 % | 1945.2 % | 600 |
| World: Struck Rooms on A4 | 48 | 256 | 1/0/0 | 1275 | no tick | 22706.8 | 22684.7 | 42360.4 | 60972.6 | 66876.0 | 95196.8 | 1143.2 % | 1784.9 % | 1275 |
| World: Struck Rooms on C5 | 48 | 256 | 1/0/0 | 1875 | all | 29926.3 | 25272.1 | 54964.3 | 68751.8 | 106611.3 | 125464.2 | 1289.1 % | 2352.5 % | 1875 |
| World: Struck Rooms on C5 | 48 | 256 | 1/0/0 | 600 | with a tick | 30811.3 | 25868.1 | 57465.0 | 70058.1 | 92660.8 | 96794.7 | 1313.6 % | 1814.9 % | 600 |
| World: Struck Rooms on C5 | 48 | 256 | 1/0/0 | 1275 | no tick | 29509.8 | 24983.5 | 54000.4 | 65054.3 | 106611.3 | 125464.2 | 1219.8 % | 2352.5 % | 1275 |
| World: Struck Sheet on A3 | 48 | 256 | 1/0/0 | 1875 | all | 21633.0 | 17774.6 | 37943.0 | 48307.4 | 62860.7 | 77695.9 | 905.8 % | 1456.8 % | 1875 |
| World: Struck Sheet on A3 | 48 | 256 | 1/0/0 | 600 | with a tick | 22157.4 | 18396.6 | 37900.8 | 48487.2 | 62456.5 | 77695.9 | 909.1 % | 1456.8 % | 600 |
| World: Struck Sheet on A3 | 48 | 256 | 1/0/0 | 1275 | no tick | 21386.2 | 17457.5 | 37972.1 | 48054.3 | 57879.6 | 65914.4 | 901.0 % | 1235.9 % | 1275 |
| World: Struck Sheet on A4 | 48 | 256 | 1/0/0 | 1875 | all | 30383.8 | 25380.7 | 56210.6 | 67684.1 | 84009.9 | 95245.8 | 1269.1 % | 1785.9 % | 1875 |
| World: Struck Sheet on A4 | 48 | 256 | 1/0/0 | 600 | with a tick | 31020.9 | 25905.2 | 61370.1 | 69840.9 | 78923.6 | 95245.8 | 1309.5 % | 1785.9 % | 600 |
| World: Struck Sheet on A4 | 48 | 256 | 1/0/0 | 1275 | no tick | 30084.0 | 25095.9 | 55397.8 | 66377.0 | 81639.0 | 85247.0 | 1244.6 % | 1598.4 % | 1275 |
| World: Struck Sheet on C5 | 48 | 256 | 1/0/0 | 1875 | all | 27124.8 | 25712.9 | 40824.9 | 67327.8 | 89747.7 | 105202.9 | 1262.4 % | 1972.6 % | 1875 |
| World: Struck Sheet on C5 | 48 | 256 | 1/0/0 | 600 | with a tick | 27477.0 | 26114.4 | 41093.9 | 58790.1 | 77206.3 | 90270.9 | 1102.3 % | 1692.6 % | 600 |
| World: Struck Sheet on C5 | 48 | 256 | 1/0/0 | 1275 | no tick | 26959.1 | 25521.4 | 40822.9 | 69188.9 | 88209.0 | 105202.9 | 1297.3 % | 1972.6 % | 1275 |
| World: Burst on A3 | 48 | 256 | 1/0/0 | 1875 | all | 12756.9 | 12310.2 | 16964.0 | 33045.2 | 43076.6 | 45868.0 | 619.6 % | 860.0 % | 1875 |
| World: Burst on A3 | 48 | 256 | 1/0/0 | 600 | with a tick | 13209.0 | 12826.0 | 17476.0 | 33471.3 | 39682.5 | 42799.9 | 627.6 % | 802.5 % | 600 |
| World: Burst on A3 | 48 | 256 | 1/0/0 | 1275 | no tick | 12544.2 | 12086.7 | 16291.2 | 32888.7 | 43076.6 | 45868.0 | 616.7 % | 860.0 % | 1275 |
| World: Burst on A4 | 48 | 256 | 1/0/0 | 1875 | all | 23783.0 | 21451.0 | 41873.8 | 66034.1 | 108725.3 | 163818.9 | 1238.1 % | 3071.6 % | 1875 |
| World: Burst on A4 | 48 | 256 | 1/0/0 | 600 | with a tick | 24390.9 | 22044.7 | 43006.7 | 64977.5 | 99235.7 | 111501.1 | 1218.3 % | 2090.6 % | 600 |
| World: Burst on A4 | 48 | 256 | 1/0/0 | 1275 | no tick | 23497.0 | 21185.9 | 41254.7 | 66034.1 | 106452.8 | 163818.9 | 1238.1 % | 3071.6 % | 1275 |
| World: Burst on C5 | 48 | 256 | 1/0/0 | 1875 | all | 20209.0 | 18931.5 | 31988.6 | 43238.3 | 65256.3 | 95056.5 | 810.7 % | 1782.3 % | 1875 |
| World: Burst on C5 | 48 | 256 | 1/0/0 | 600 | with a tick | 20679.0 | 19220.0 | 32573.3 | 46696.7 | 52407.4 | 78659.7 | 875.6 % | 1474.9 % | 600 |
| World: Burst on C5 | 48 | 256 | 1/0/0 | 1275 | no tick | 19987.8 | 18719.6 | 31740.2 | 41591.2 | 58830.1 | 95056.5 | 779.8 % | 1782.3 % | 1275 |

### The worlds side by side

| World | Mean of deadline (share of one core) | p99 of deadline | p99.9 of deadline | Max of deadline | Blocks over the deadline |
|---|---:|---:|---:|---:|---:|
| Struck Rooms on A2 | 108 % | 500 % | 664 % | 868 % | 813 of 1875 |
| Ring Harp on A2 | 63 % | 120 % | 281 % | 455 % | 34 of 1875 |
| Spiral Harp on A2 | 57 % | 126 % | 457 % | 550 % | 44 of 1875 |
| Struck Sheet on A2 | 208 % | 676 % | 913 % | 1443 % | 1843 of 1875 |
| Beaten Sheet on A2 | 111 % | 487 % | 609 % | 710 % | 938 of 1875 |
| Sinking Drum on A2 | 58 % | 107 % | 135 % | 146 % | 46 of 1875 |
| Damped Drum on A2 | 68 % | 141 % | 275 % | 298 % | 223 of 1875 |
| Remembering Drum on A2 | 114 % | 521 % | 732 % | 807 % | 719 of 1875 |
| Burst on A2 | 155 % | 530 % | 600 % | 782 % | 1670 of 1875 |
| Footsteps on A2 | 64 % | 172 % | 471 % | 643 % | 59 of 1875 |
| Struck Rooms on A3 | 160 % | 265 % | 593 % | 675 % | 1816 of 1875 |
| Struck Rooms on A4 | 431 % | 1148 % | 1493 % | 1945 % | 1875 of 1875 |
| Struck Rooms on C5 | 561 % | 1289 % | 1999 % | 2352 % | 1875 of 1875 |
| Struck Sheet on A3 | 406 % | 906 % | 1179 % | 1457 % | 1875 of 1875 |
| Struck Sheet on A4 | 570 % | 1269 % | 1575 % | 1786 % | 1875 of 1875 |
| Struck Sheet on C5 | 509 % | 1262 % | 1683 % | 1973 % | 1875 of 1875 |
| Burst on A3 | 239 % | 620 % | 808 % | 860 % | 1875 of 1875 |
| Burst on A4 | 446 % | 1238 % | 2039 % | 3072 % | 1875 of 1875 |
| Burst on C5 | 379 % | 811 % | 1224 % | 1782 % | 1875 of 1875 |

Blocks over the deadline in this run: **Struck Rooms on A2 (813 of 1875), Ring Harp on A2 (34 of 1875), Spiral Harp on A2 (44 of 1875), Struck Sheet on A2 (1843 of 1875), Beaten Sheet on A2 (938 of 1875), Sinking Drum on A2 (46 of 1875), Damped Drum on A2 (223 of 1875), Remembering Drum on A2 (719 of 1875), Burst on A2 (1670 of 1875), Footsteps on A2 (59 of 1875), Struck Rooms on A3 (1816 of 1875), Struck Rooms on A4 (1875 of 1875), Struck Rooms on C5 (1875 of 1875), Struck Sheet on A3 (1875 of 1875), Struck Sheet on A4 (1875 of 1875), Struck Sheet on C5 (1875 of 1875), Burst on A3 (1875 of 1875), Burst on A4 (1875 of 1875), Burst on C5 (1875 of 1875)**. No block over the deadline but a p99 above half of it: none.

Load average when the run ended: 15.71 22.40 30.90. Other work on the machine during a run shows up in the upper percentiles and in
the count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.
