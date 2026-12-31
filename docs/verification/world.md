# The World presets against the scenes they come from (ADR 0009)

2026-12-31, this machine, release build of the tree this file is committed with. **Measurements of files, not a
listening result: nobody has listened to the World engine in the plugin (MOR-15).**

## The renders

Each World preset rendered through the production engine on the phrase its scene of the fifth offline round was
rendered with (`artifacts/excitable5/`, ADR 0008), at velocity 1.0, 48 kHz:

```bash
cargo xtask render --preset "Struck Rooms" --input hits --seconds 60 --release-seconds 25 --out artifacts/world/01-struck-rooms--reference--struck-in-rooms.wav
```

and so on for the ten (`--input hits`, `sparse` or `long`: the scenes' three phrases, added to `render` for this).
`artifacts/` is not committed; the commands regenerate the files, and the name of each says which scene to put
it next to.

| File in `artifacts/world/` | Phrase | Seconds | Peak | RMS | Ends in exact silence | Protection frames | Faults | SHA-256 (first 12) |
|---|---|---:|---:|---:|---|---:|---:|---|
| `01-struck-rooms--reference--struck-in-rooms.wav` | hits | 60.50 | 0.1889 | 0.0192 | yes | 0 | 0 | `1444db8e6204` |
| `02-ring-harp--harp--a-ring-strums-the-strings.wav` | sparse | 62.51 | 0.3418 | 0.0377 | yes | 0 | 0 | `947725e7f661` |
| `03-spiral-harp--harp--spirals-turn.wav` | long | 61.00 | 0.4904 | 0.0757 | yes | 0 | 0 | `e8b35c7446a4` |
| `04-struck-sheet--plate--struck-sheet.wav` | sparse | 62.51 | 0.3408 | 0.0614 | yes | 0 | 0 | `018c09d23aaa` |
| `05-beaten-sheet--plate--beaten-by-pacemakers.wav` | long | 61.00 | 0.2505 | 0.0313 | yes | 0 | 0 | `c1e649a61494` |
| `06-sinking-drum--weight--the-ring-bends-the-drum.wav` | sparse | 62.51 | 0.4052 | 0.0555 | yes | 0 | 0 | `3ad2dbfea879` |
| `07-damped-drum--damper--pacemakers-chop-a-ringing-drum.wav` | sparse | 62.51 | 0.6066 | 0.0506 | yes | 0 | 0 | `2ed47d08eee2` |
| `08-remembering-drum--memory--hits-rewrite-the-drum.wav` | hits | 60.50 | 0.5564 | 0.0373 | yes | 0 | 0 | `59c3fd8eeec7` |
| `09-burst--burst--dead-drum-live-medium.wav` | hits | 60.50 | 0.1397 | 0.0350 | yes | 0 | 0 | `81c1e090437d` |
| `10-footsteps--footsteps--fronts-that-take-seconds.wav` | long | 61.00 | 0.4163 | 0.0553 | yes | 0 | 0 | `5f122d1f9af4` |

The files are longer than the scenes' sixty seconds by what still sounded when the phrase ended (the presets'
four-second release and the body's ring).

## Against the scenes

The scenes' files were scaled to a common level when they were written, so levels are compared after aligning the
first note. *Level envelope*: RMS in steps of 0.1 s, in dB, correlated over the sixty seconds. *Band spectrum*:
power in 24 third-octave bands from 50 Hz to 12.7 kHz over the first 58 s (8192-point Hann windows), each file
normalized to its strongest band; the mean and the largest difference between the two files, in dB. The largest
difference is often a band 80 dB down in both and says little; the mean says more.

| Preset | Scene | Level envelope, correlation | Band spectrum: mean / largest difference |
|---|---|---:|---:|
| Struck Rooms | `reference--struck-in-rooms` | 0.96 | 3.6 dB / 9.7 dB |
| Ring Harp | `harp--a-ring-strums-the-strings` | 1.00 | 0.0 dB / 0.2 dB |
| Spiral Harp | `harp--spirals-turn` | 0.62 | 0.8 dB / 5.4 dB |
| Struck Sheet | `plate--struck-sheet` | 0.79 | **11.3 dB** / 40.9 dB |
| Beaten Sheet | `plate--beaten-by-pacemakers` | 0.74 | 3.3 dB / 40.4 dB |
| Sinking Drum | `weight--the-ring-bends-the-drum` | 1.00 | 0.0 dB / 0.0 dB |
| Damped Drum | `damper--pacemakers-chop-a-ringing-drum` | 1.00 | 0.0 dB / 0.0 dB |
| Remembering Drum | `memory--hits-rewrite-the-drum` | 0.99 | 0.3 dB / 1.6 dB |
| Burst | `burst--dead-drum-live-medium` | 0.49 | **10.4 dB** / 29.3 dB |
| Footsteps | `footsteps--fronts-that-take-seconds` | 0.84 | 0.9 dB / 11.1 dB |

* **Ring Harp, Sinking Drum, Damped Drum, Remembering Drum** are their scenes, to within the numbers above.
* **Spiral Harp, Beaten Sheet, Footsteps** have their scenes' spectra; their level envelopes differ because the
  scenes' medium pushed the body all the time (also before the first note and after the last), while the
  instrument is silent without a note (ADR 0009), and because spirals in single precision do not repeat the
  scene's spirals turn for turn.
* **Struck Rooms, Struck Sheet and Burst differ on the keys above A2**, Struck Rooms a little, the other two a
  lot. Note by note (the same window of both files; level against the scene's after aligning the first note;
  for Burst, thirteen of the phrase's thirty-one notes: the ones with room around them):

| Burst, key | A2 | A3 | E2 | A2 | A4 | A1 | E3 | A2 | C4 | A2 | C5 | C2 | A2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| level against the scene, dB | 0.0 | −6.8 | −4.1 | −4.4 | **−29.8** | −6.4 | +1.1 | −0.1 | −7.7 | −4.3 | **−24.3** | −5.1 | −0.3 |

| Struck Sheet, key | A2 | E3 | A3 | E2 | E4 | A2 | A1 | C4 | C3 | A4 | C2 | A2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| level against the scene, dB | 0.0 | −1.9 | −3.4 | −3.1 | −9.9 | −7.4 | −6.8 | −11.4 | −8.4 | −12.7 | −8.0 | −13.4 |

| Struck Rooms: band spectrum against the scene, mean difference | notes on keys up to A2 | notes on keys above A2 |
|---|---:|---:|
| | 1.1 dB | 4.8 dB |

### The cause: the medium's rate limit

In these three worlds the medium is clocked by the key. The scenes had no limit on its rate (up to 4.8 steps per
sample on C5); `world.rs` steps it at most once per sample (`STEPS_PER_SAMPLE_MAX`, set for cost). The same three
presets rendered with the limit raised to 8 (an experiment: one constant changed, rendered, put back; **not in
the committed code**):

| Preset, limit lifted | Band spectrum against the scene, mean | Level against the scene, note by note |
|---|---:|---|
| Struck Rooms | 0.5 dB | within 0.7 dB on every note |
| Burst | 0.5 dB | within 0.7 dB on every note |
| Struck Sheet | 4.2 dB | 0 to −5.2 dB |

So the limit is what separates Burst and Struck Rooms from their scenes, and most of what separates Struck Sheet
from its scene (the rest is not explained here; the retuning rule of ADR 0009 changes what a ringing plate keeps
when a higher key is struck). Whether to raise the limit, and to what, is the owner's decision: the medium's cost
grows in proportion (ADR 0009, "Where the plugin differs from the offline scenes").

## What this does not show

How any of it sounds. That the differences measured are the ones that matter to the ear, or that the ones not
measured do not. Anything at a sample rate other than 48 kHz. Real-time behaviour (`bench-world.md`).
