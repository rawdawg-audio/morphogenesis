# Benchmark (TDD §14, MOR-06 / MOR-12)

`cargo xtask bench --seconds 10`, Morphogenesis 0.1.0, revision `39c4bb56d3734da20881f1ef8e4a62fbef9388a7+dirty`.

* CPU: 12th Gen Intel(R) Core(TM) i7-12650H (16 logical cores)
* OS: linux 5.15.167.4-microsoft-standard-WSL2
* CPUs this run was allowed on: 0-15
* Load average of the machine when the run started (1, 5, 15 minutes): 13.47 15.86 20.64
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
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1875 | all | 678.1 | 441.8 | 1421.2 | 1794.2 | 4735.3 | 5355.4 | 33.6 % | 100.4 % | 1 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 600 | with a tick | 1151.3 | 1036.9 | 1535.7 | 2236.4 | 4994.0 | 5355.4 | 41.9 % | 100.4 % | 1 |
| 8 voices on three engines, automation | 48 | 256 | 3/2/3 | 1275 | no tick | 455.5 | 396.5 | 645.7 | 1039.9 | 2606.8 | 4735.3 | 19.5 % | 88.8 % | 0 |

### What each core case ran (read from the engine at the end)

| Case | kHz | Block | Ticks | Substeps in the last tick | Model time | std(q) at the end | Voices S/Sp/C at the end | Steals | Injections | Telemetry frames read |
|---|---:|---:|---:|---:|---:|---:|---|---:|---:|---:|
| 8 voices on three engines, automation | 48 | 256 | 606 | 16 | 4848 | 0.3880 | 3/2/3 | 0 | 8 | 304 |

The reseed and state-load cases start the field again from its seed every second tick, so their model time and
contrast are those of a field two ticks old. No case reported a solver, readout, voice or output fault.

**`--world-only`: of the classic cases only the first was run, as a reference taken in the same run.**

## World engine (ADR 0009)

One case per world: 48 kHz, 256-frame blocks (deadline 5.333 ms), one held note, the world's medium at its own
rate and its body on every sample; underneath, the same worst-case chemical field and the voice that carries the
note, both unheard. *Mean of deadline* is the share of one core the instrument takes with that world. The World
engine has no cost target; these are measurements. A world whose blocks pass the deadline **cannot play in real
time at this block size on this machine in this state**.

| Case | kHz | Block | Voices S/Sp/C | Blocks | Which | Mean µs | p50 µs | p95 µs | p99 µs | p99.9 µs | Max µs | p99 of deadline | Max of deadline | Over deadline |
|---|---:|---:|---|---:|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| World: Struck Rooms | 48 | 256 | 1/0/0 | 1875 | all | 4772.6 | 4333.1 | 7838.2 | 11318.6 | 15633.6 | 17051.1 | 212.2 % | 319.7 % | 422 |
| World: Struck Rooms | 48 | 256 | 1/0/0 | 600 | with a tick | 5405.1 | 4880.2 | 8543.4 | 12726.5 | 15191.9 | 17051.1 | 238.6 % | 319.7 % | 212 |
| World: Struck Rooms | 48 | 256 | 1/0/0 | 1275 | no tick | 4475.0 | 3990.5 | 7309.0 | 10613.5 | 15349.0 | 15977.9 | 199.0 % | 299.6 % | 210 |
| World: Ring Harp | 48 | 256 | 1/0/0 | 1875 | all | 4470.8 | 4197.6 | 6494.9 | 9139.6 | 14809.7 | 15803.9 | 171.4 % | 296.3 % | 252 |
| World: Ring Harp | 48 | 256 | 1/0/0 | 600 | with a tick | 4968.9 | 4636.1 | 6944.8 | 9875.5 | 14809.7 | 15803.9 | 185.2 % | 296.3 % | 120 |
| World: Ring Harp | 48 | 256 | 1/0/0 | 1275 | no tick | 4236.4 | 3893.7 | 6243.8 | 9088.1 | 10233.7 | 15162.4 | 170.4 % | 284.3 % | 132 |
| World: Spiral Harp | 48 | 256 | 1/0/0 | 1875 | all | 4049.4 | 3963.8 | 5166.2 | 6171.2 | 8289.1 | 11743.0 | 115.7 % | 220.2 % | 66 |
| World: Spiral Harp | 48 | 256 | 1/0/0 | 600 | with a tick | 4540.7 | 4354.7 | 5687.9 | 6949.5 | 8261.1 | 11743.0 | 130.3 % | 220.2 % | 46 |
| World: Spiral Harp | 48 | 256 | 1/0/0 | 1275 | no tick | 3818.3 | 3674.7 | 4779.7 | 5572.5 | 7131.4 | 9445.0 | 104.5 % | 177.1 % | 20 |
| World: Struck Sheet | 48 | 256 | 1/0/0 | 1875 | all | 8057.5 | 7720.1 | 10441.4 | 13112.9 | 18089.6 | 20821.8 | 245.9 % | 390.4 % | 1875 |
| World: Struck Sheet | 48 | 256 | 1/0/0 | 600 | with a tick | 8548.1 | 8190.7 | 11009.7 | 13112.9 | 14936.3 | 18089.6 | 245.9 % | 339.2 % | 600 |
| World: Struck Sheet | 48 | 256 | 1/0/0 | 1275 | no tick | 7826.6 | 7487.0 | 9980.0 | 13111.0 | 17287.6 | 20821.8 | 245.8 % | 390.4 % | 1275 |
| World: Beaten Sheet | 48 | 256 | 1/0/0 | 1875 | all | 5997.1 | 5751.6 | 8052.2 | 10138.7 | 14308.8 | 17932.3 | 190.1 % | 336.2 % | 1350 |
| World: Beaten Sheet | 48 | 256 | 1/0/0 | 600 | with a tick | 6517.9 | 6165.1 | 8601.6 | 10710.6 | 12411.4 | 17932.3 | 200.8 % | 336.2 % | 597 |
| World: Beaten Sheet | 48 | 256 | 1/0/0 | 1275 | no tick | 5752.0 | 5429.5 | 7809.5 | 9733.8 | 11673.1 | 15977.0 | 182.5 % | 299.6 % | 753 |
| World: Sinking Drum | 48 | 256 | 1/0/0 | 1875 | all | 5517.0 | 5273.2 | 7326.2 | 9278.5 | 13201.6 | 15221.3 | 174.0 % | 285.4 % | 887 |
| World: Sinking Drum | 48 | 256 | 1/0/0 | 600 | with a tick | 5997.5 | 5650.4 | 7836.8 | 9413.2 | 12094.1 | 12119.9 | 176.5 % | 227.2 % | 483 |
| World: Sinking Drum | 48 | 256 | 1/0/0 | 1275 | no tick | 5290.9 | 4945.4 | 6954.2 | 9168.7 | 13201.6 | 15221.3 | 171.9 % | 285.4 % | 404 |
| World: Damped Drum | 48 | 256 | 1/0/0 | 1875 | all | 5464.1 | 5230.5 | 7351.8 | 9396.7 | 11703.5 | 15284.5 | 176.2 % | 286.6 % | 846 |
| World: Damped Drum | 48 | 256 | 1/0/0 | 600 | with a tick | 5965.8 | 5619.5 | 7727.0 | 10505.2 | 11828.7 | 15284.5 | 197.0 % | 286.6 % | 523 |
| World: Damped Drum | 48 | 256 | 1/0/0 | 1275 | no tick | 5228.1 | 4902.6 | 7005.2 | 8804.7 | 11079.7 | 11703.5 | 165.1 % | 219.4 % | 323 |
| World: Remembering Drum | 48 | 256 | 1/0/0 | 1875 | all | 5559.8 | 5244.1 | 7718.6 | 9632.7 | 12751.5 | 13624.7 | 180.6 % | 255.5 % | 866 |
| World: Remembering Drum | 48 | 256 | 1/0/0 | 600 | with a tick | 6104.6 | 5712.5 | 8209.8 | 10796.2 | 12751.5 | 13332.9 | 202.4 % | 250.0 % | 490 |
| World: Remembering Drum | 48 | 256 | 1/0/0 | 1275 | no tick | 5303.4 | 4963.5 | 7349.5 | 9085.4 | 10482.2 | 13624.7 | 170.4 % | 255.5 % | 376 |
| World: Burst | 48 | 256 | 1/0/0 | 1875 | all | 6730.7 | 6454.3 | 8820.0 | 11325.1 | 14576.8 | 15993.0 | 212.3 % | 299.9 % | 1863 |
| World: Burst | 48 | 256 | 1/0/0 | 600 | with a tick | 7224.5 | 6875.9 | 9385.6 | 11590.5 | 12672.7 | 12915.1 | 217.3 % | 242.2 % | 600 |
| World: Burst | 48 | 256 | 1/0/0 | 1275 | no tick | 6498.3 | 6165.7 | 8508.4 | 10794.6 | 14576.8 | 15993.0 | 202.4 % | 299.9 % | 1263 |
| World: Footsteps | 48 | 256 | 1/0/0 | 1875 | all | 4256.2 | 4110.7 | 5570.3 | 7365.2 | 11236.7 | 12983.9 | 138.1 % | 243.4 % | 120 |
| World: Footsteps | 48 | 256 | 1/0/0 | 600 | with a tick | 4771.9 | 4526.8 | 6275.7 | 7856.2 | 11054.9 | 11236.7 | 147.3 % | 210.7 % | 69 |
| World: Footsteps | 48 | 256 | 1/0/0 | 1275 | no tick | 4013.6 | 3824.6 | 5176.9 | 6613.5 | 8940.2 | 12983.9 | 124.0 % | 243.4 % | 51 |

### The worlds side by side

| World | Mean of deadline (share of one core) | p99 of deadline | p99.9 of deadline | Max of deadline | Blocks over the deadline |
|---|---:|---:|---:|---:|---:|
| Struck Rooms | 89 % | 212 % | 293 % | 320 % | 422 of 1875 |
| Ring Harp | 84 % | 171 % | 278 % | 296 % | 252 of 1875 |
| Spiral Harp | 76 % | 116 % | 155 % | 220 % | 66 of 1875 |
| Struck Sheet | 151 % | 246 % | 339 % | 390 % | 1875 of 1875 |
| Beaten Sheet | 112 % | 190 % | 268 % | 336 % | 1350 of 1875 |
| Sinking Drum | 103 % | 174 % | 248 % | 285 % | 887 of 1875 |
| Damped Drum | 102 % | 176 % | 219 % | 287 % | 846 of 1875 |
| Remembering Drum | 104 % | 181 % | 239 % | 255 % | 866 of 1875 |
| Burst | 126 % | 212 % | 273 % | 300 % | 1863 of 1875 |
| Footsteps | 80 % | 138 % | 211 % | 243 % | 120 of 1875 |

Blocks over the deadline in this run: **Struck Rooms (422 of 1875), Ring Harp (252 of 1875), Spiral Harp (66 of 1875), Struck Sheet (1875 of 1875), Beaten Sheet (1350 of 1875), Sinking Drum (887 of 1875), Damped Drum (846 of 1875), Remembering Drum (866 of 1875), Burst (1863 of 1875), Footsteps (120 of 1875)**. No block over the deadline but a p99 above half of it: none.

Load average when the run ended: 17.77 16.71 20.44. Other work on the machine during a run shows up in the upper percentiles and in
the count of blocks over the deadline; a run with a load average well above 1 is not a measurement of the plugin alone.
