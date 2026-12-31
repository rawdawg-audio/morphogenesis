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
| `01-struck-rooms--reference--struck-in-rooms.wav` | hits | 60.50 | 0.2371 | 0.0218 | yes | 0 | 0 | `d92fba6ad506` |
| `02-ring-harp--harp--a-ring-strums-the-strings.wav` | sparse | 62.51 | 0.3418 | 0.0377 | yes | 0 | 0 | `947725e7f661` |
| `03-spiral-harp--harp--spirals-turn.wav` | long | 61.00 | 0.4904 | 0.0757 | yes | 0 | 0 | `e8b35c7446a4` |
| `04-struck-sheet--plate--struck-sheet.wav` | sparse | 62.51 | 0.4783 | 0.0574 | yes | 0 | 0 | `145928e8dce5` |
| `05-beaten-sheet--plate--beaten-by-pacemakers.wav` | long | 61.00 | 0.2505 | 0.0313 | yes | 0 | 0 | `c1e649a61494` |
| `06-sinking-drum--weight--the-ring-bends-the-drum.wav` | sparse | 62.51 | 0.4052 | 0.0555 | yes | 0 | 0 | `3ad2dbfea879` |
| `07-damped-drum--damper--pacemakers-chop-a-ringing-drum.wav` | sparse | 62.51 | 0.6066 | 0.0506 | yes | 0 | 0 | `2ed47d08eee2` |
| `08-remembering-drum--memory--hits-rewrite-the-drum.wav` | hits | 60.50 | 0.5564 | 0.0373 | yes | 0 | 0 | `59c3fd8eeec7` |
| `09-burst--burst--dead-drum-live-medium.wav` | hits | 60.50 | 0.1560 | 0.0406 | yes | 0 | 0 | `25497443bf24` |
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
| Struck Rooms | `reference--struck-in-rooms` | 1.00 | 0.4 dB / 2.3 dB |
| Ring Harp | `harp--a-ring-strums-the-strings` | 1.00 | 0.0 dB / 0.2 dB |
| Spiral Harp | `harp--spirals-turn` | 0.62 | 0.8 dB / 5.4 dB |
| Struck Sheet | `plate--struck-sheet` | 0.96 | 2.6 dB / 8.6 dB |
| Beaten Sheet | `plate--beaten-by-pacemakers` | 0.74 | 3.3 dB / 40.4 dB |
| Sinking Drum | `weight--the-ring-bends-the-drum` | 1.00 | 0.0 dB / 0.0 dB |
| Damped Drum | `damper--pacemakers-chop-a-ringing-drum` | 1.00 | 0.0 dB / 0.0 dB |
| Remembering Drum | `memory--hits-rewrite-the-drum` | 0.99 | 0.3 dB / 1.6 dB |
| Burst | `burst--dead-drum-live-medium` | 1.00 | 0.5 dB / 4.2 dB |
| Footsteps | `footsteps--fronts-that-take-seconds` | 0.84 | 0.9 dB / 11.1 dB |

* **Struck Rooms, Ring Harp, Sinking Drum, Damped Drum, Remembering Drum and Burst** are their scenes, to within
  the numbers above. Burst, note by note (thirteen of its phrase's thirty-one notes, the ones with room around
  them; level against the scene's after aligning the first note): between 0.0 and −0.7 dB on every one, A4 and C5
  included.
* **Struck Sheet** is close: 2.6 dB in the average band, and its notes 0 to 5 dB below the scene's:

| Struck Sheet, key | A2 | E3 | A3 | E2 | E4 | A2 | A1 | C4 | C3 | A4 | C2 | A2 |
|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| level against the scene, dB | 0.0 | −1.4 | −2.3 | −2.0 | −5.2 | −2.6 | −3.0 | −4.7 | −1.8 | −4.6 | −2.7 | −3.7 |

  What is left is not explained here. The retuning rule of ADR 0009 (a ringing plate is scaled down when a higher
  key is struck, where the scene's plate gained energy) points the same way: the scene grows louder from note to
  note and the plugin less so.
* **Spiral Harp, Beaten Sheet, Footsteps** have their scenes' spectra; their level envelopes differ because the
  scenes' medium pushed the body all the time (also before the first note and after the last), while the
  instrument is silent without a note (ADR 0009), and because spirals in single precision do not repeat the
  scene's spirals turn for turn. (Beaten Sheet's largest band difference is a band more than 80 dB down in both.)

### The medium's rate limit: before and after the owner's decision

In Struck Rooms, Struck Sheet and Burst the medium is clocked by the key. The scenes had no limit on its rate (up
to 4.8 steps per sample on C5). `world.rs` first stepped it at most once per sample, a limit set for cost, and
the three presets then left their scenes above A2:

| With the limit at 1 (as first built) | Band spectrum against the scene, mean | Level against the scene |
|---|---:|---|
| Struck Rooms | 3.6 dB | notes above A2: 4.8 dB in the average band (1.1 dB up to A2) |
| Struck Sheet | 11.3 dB | −9.9 dB on E4, −11.4 dB on C4, −12.7 dB on A4 |
| Burst | 10.4 dB | −6.8 dB on A3, −7.7 dB on C4, **−29.8 dB on A4, −24.3 dB on C5** |

On 2026-12-31 the owner had the limit raised. It is five steps per sample now (`STEPS_PER_SAMPLE_MAX`): that
reaches just above B4 at 48 kHz, as high as the body itself goes, and covers every key of the scenes' phrases. The
tables at the top of this section are with that limit. The price is processor time on high keys
(`bench-world.md`).

## What this does not show

How any of it sounds. That the differences measured are the ones that matter to the ear, or that the ones not
measured do not. Anything at a sample rate other than 48 kHz. Real-time behaviour (`bench-world.md`).
