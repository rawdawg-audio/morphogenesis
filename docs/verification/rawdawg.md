# The rawDAWg journey (MOR-14)

Morphogenesis run inside an **unmodified** rawDAWg, the reference host, in both formats, on 2026-12-30. rawDAWg was
not patched or configured for this, and its checkout was only read.

| | |
|---|---|
| Host source | `rawdawg-audio/rawDAWg` at `9c4b8a0ac9bbe246a189d7b4a10bde9e436162a0` (branch `fix/lost-recordings`, committed 2026-12-28 17:52 -03:00). The owner's checkout stood at that commit with `git status --short` empty, before the first run and after the last |
| Host build | built for this run from a `git clone --no-hardlinks` of that checkout **in a scratch directory**, with its own target directory: `cargo build --release --locked --offline -p rawdawg` (Rust 1.99.0, no network), 3 min 45 s; `rawdawg --version` → `rawdawg 0.1.0`; SHA-256 of the binary `5ecaaa9d773a7a067ed927dd03514febe0d62a9833c0113d4c9ad46ead84666e`. Nothing was built or written in the owner's checkout |
| Plugin build | the package `dist/morphogenesis-0.1.0-linux-x86_64` made by `cargo xtask package` at commit `0bc0e76` (the commits made since, up to `ac699db`, change documents and scripts only). SHA-256 `41a54f81…5fcce6` (`Morphogenesis.clap`), `e53cfae3…30cb00` (`Morphogenesis.vst3/Contents/x86_64-linux/Morphogenesis.so`), as in its `SHA256SUMS`. Copies of it were placed in the scratch plugin folders; it was not rebuilt |
| Sibling effects (for the chain) | the owners' existing local packages, copied, not built: `Mutation.clap` 0.1.0 (`14cb9874…f6478e`), `Event Horizon.clap` 0.1.0 (`620c8506…14e2c2`) |
| Machine | WSL2 (Ubuntu 22.04.4, kernel 5.15.167.4) on Windows 11, i7-12650H, X11 through WSLg, software OpenGL (`LIBGL_ALWAYS_SOFTWARE=1`, Mesa 23.2.1 llvmpipe), **no sound card**. Busy with other work of this repository at the time (load average 12 to 35 during the recorded runs) |

**Nothing here was heard.** Every level is either a count of lit meter pixels in a screenshot, a number read from
the plugin's own window in a screenshot, or a **measurement of the audio the host produced**, kept in a file by the
audio device the journey gives the host (next section). A meter in a picture and a peak in a file are not audio that
somebody listened to; MOR-15 is the owner's.

## The audio device: real time and a recording, without a sound card

On this machine rawDAWg offers `alsa:null` and `alsa:pulse`. Through `null` the host renders some forty times
faster than real time ([host finding 7](rawdawg-host-findings.md)): Attractor's journey could therefore not observe
its live pictures, a pedal or a release. `pulse` is WSLg's sound server, which leads to the Windows machine's
loudspeakers: it was not used (it would have been audible, and it fails here more often than not).

The journey writes an `.asoundrc` into the **scratch** home that defines one more device, `alsa:journey`: ALSA's
`file` device over `null`, whose "file" is a pipe into `scripts/rawdawg_drive.py --pace`. That reader takes the
samples at the stream's own rate and keeps them. The host's audio thread blocks on the full pipe, so:

* **the host runs in real time** (checked in every session: never more audio than time went by; the plugin's field
  clock, 60 ticks per second of audio, reads accordingly in the screenshots);
* **what the host played is a file** (48 kHz, stereo, 32-bit float, the host's own choice), which the script
  measures: exact zeros, peaks, RMS over time, how long a note sounds, the frequency of a tone.

Nothing is played, and no sound server takes part in a session. This is ordinary ALSA configuration read from the
home directory the host is given; the host is not modified and is given no option it does not have (`--device`).
The host's tool bar counts "xruns" with this device (its writes block): they belong to the device.

## Isolation

Everything rawDAWg reads or writes was redirected into an empty scratch directory (one per run): `HOME`,
`XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_STATE_HOME`, the catalogue (`--catalog`), the plugin
folders (`$HOME/.clap`, `$HOME/.vst3`), the audio device (`$HOME/.asoundrc`) and the projects (copies of rawDAWg's
own `fixtures/demo.rawdawg`, taken from the scratch clone); `CLAP_PATH` and `VST3_PATH` were removed from the
environment. These are what the host honours at this revision (read from its source:
`crates/plugin-host/src/scan.rs:31-72`, `crates/app/src/plugins.rs:21-26`, `prefs.rs:129`, `ui/presets.rs:258`,
`ui/mod.rs:529`; it reads no `VST3_PATH`).

**Before the first run and after the last** (07:39 and 08:47), one script recorded: a listing with sizes and
modification times of the owner's `~/.config/rawdawg`, `~/.local/share/rawdawg`, `~/.cache/rawdawg`,
`~/.local/state/rawdawg`, `~/.clap`, `~/.vst3`, the SHA-256 of every file in them, and for the rawDAWg, Attractor,
Mandelbrot, Event Horizon and Mutation checkouts the commit, the branch, `git status --short`, `git diff --stat` and
hashes of the diff and of the untracked files. **The two records are byte-identical** (SHA-256 `3fb656cd…5b3cad`
both). In them:

| | Before = after |
|---|---|
| `~/.config/rawdawg` | `preferences.json`, 454 bytes, 2026-11-28 14:55:39, SHA-256 `0bc7e0c4…431e1f` |
| `~/.local/share/rawdawg` | the empty folder `unsaved`, 2026-11-28 |
| `~/.cache/rawdawg`, `~/.local/state/rawdawg`, `~/.clap`, `~/.vst3` | do not exist |
| rawDAWg | `9c4b8a0`, `fix/lost-recordings`, no change, nothing untracked |
| Attractor | `e3cc681`, `fix/preset-arrows`, no change, nothing untracked (the uncommitted owner work mentioned in `AGENTS.md` was not there any more at 07:39; nothing of the checkout was touched) |
| Mandelbrot, Event Horizon, Mutation | `039e02a` (`impl/mandelbrot-v0.1`), `f45c0a2` (`main`), `086e0d1` (`progress-after-merge`): no change, nothing untracked |

In a scratch home the host created `.config/rawdawg/plugins-live.json`, `.config/pulse/cookie` and
`.cache/mesa_shader_cache`; in a project copy, `recovery/lock.json` and, at each Save,
`recovery/project.previous.json`.

Three things that are not "nothing", stated so that the isolation claim is exact:

* The first of the two records ran `git status` in the five checkouts without `GIT_OPTIONAL_LOCKS=0`, which allows
  git to refresh a checkout's index file (cached file times, no content); every later git command set it.
* Whenever rawDAWg lists audio devices it opens `alsa:pulse` to ask what it supports, which connects to WSLg's sound
  server (hence the `pulse/cookie` in the scratch home). And while the audio device was being worked out, 27
  one-second test streams were sent through that server on purpose, **each of digital silence**: the host's test
  tone multiplied by zero in an ALSA `route` stage placed before it, with a `file` stage after the multiplication
  to prove it (peak 0.0 in every one), and three sessions of the host's window were tried on the same silenced
  chain (their streams failed at once). No session of the journey used it.
* Once, while the driver was being written, an X error ended the driver without its cleanup and left one rawDAWg
  process (started by this work, on a scratch project) running for a minute and a half; it was stopped by its
  process ID, and the driver now records X errors instead of dying of them.

## How it was driven

`--scan-plugins`, `--headless-render`, `--list-audio-devices`, `--audio-smoke`, `--open`, `--device`, `--catalog`
and `--ui-preset` are rawDAWg's own command line. The interactive part (open the plugin window, click and drag in
it, Play, Stop, Undo, Redo, drag in the host's list, File › Save) was done with **real X11 pointer input** (the
XTEST extension, every fake event confirmed by the server before the next) by
[`scripts/rawdawg_drive.py`](../../scripts/rawdawg_drive.py); window contents were saved with `XGetImage`.
[`scripts/rawdawg_journey.py`](../../scripts/rawdawg_journey.py) runs the whole journey and **checks the results
itself**: saved project files are parsed, meter pixels counted, regions of the editor compared pixel for pixel, the
audio measured. It exits non-zero on a failed check, and with status 3 when the desktop's pointer was moved by
someone else. What a check cannot read (text in a picture) is marked "screenshot" below: the PNG was opened and
read.

```bash
python3 scripts/rawdawg_journey.py --rawdawg-bin <rawDAWg build>/rawdawg --rawdawg-src <rawDAWg clone> \
    --package dist/morphogenesis-0.1.0-linux-x86_64 --scratch <empty scratch dir> --out <screenshot dir> \
    --mutation <mutation>/dist/mutation-0.1.0-linux-x86_64/Mutation.clap \
    --event-horizon "<event-horizon>/dist/event-horizon-0.1.0-linux-x86_64/Event Horizon.clap"
```

The pixel positions in the script were measured for this pair of programs from screenshots of the plugin's window
inside the host (the script's header says how) and `CALIBRATED` is set for rawDAWg `9c4b8a0` and Morphogenesis
0.1.0.

The projects are the host's demo project with `channels[0].instrument` replaced by Morphogenesis carrying a saved,
non-default state: **Engine Spectrum, Seed 7, Feed 0.042 and Kill 0.057 (the user guide's "stripes and labyrinths"
regime), Evolution Rate 120, Scan Radius 0.2, Release 300 ms, Output −3 dB**; and the pattern replaced by a
three-note chord (C3 G3 E4) held for 3.5 s of a 4 s loop at 60 BPM. The other sessions change one thing each:
Evolution Rate 0; one short note under a pedal; one held note with a bend; one held note under an automation curve
(the last three with Pitch Anchor 1, so that the note carries a sine at its pitch); the chord through two inserts.
The controller events, the automation curve and the inserts were written into the project file in the host's own
format, not drawn in the host.

Recorded log: [logs/rawdawg-journey.txt](logs/rawdawg-journey.txt). **Run E** is the whole journey in both formats
with the final scripts: exit status 0, 7 setup checks, 4 offline checks, **48 of 48 checks per format**, no
disturbance. Run D is the lost-edit series of host finding 9. Runs A to C are earlier complete runs, kept as
excerpts with everything that failed in them (see "Reliability" below). The screenshots are run E's.

## What was exercised, per format

How checked: **script** = the script's own check in run E; **audio** = the script's measurement of the audio the
host produced; **screenshot** = read from the PNG by the person writing this. PASS on a "script" or "audio" row
means that check passed in run E.

| # | Step | How it was checked | CLAP | VST3 |
|---|---|---|---|---|
| 1 | Scan of copies in the per-user plugin folders | script: found, `quarantined: 0`, `instrument: true`, `effect: false`, `gui: true`; name `Morphogenesis`, vendor `leo-aa88`, version `0.1.0`; ID `com.leo-aa88.morphogenesis` / class `29DADC96D6A74DADAFBB299077E6F839` | PASS | PASS |
| 2 | Instrument of a channel, loaded with a saved state | screenshot `…-01-host-opened`: the host's list shows `Spectrum`, `0.0420`, `0.0570`, `120.0 t/s`, Seed `7` (the default patch would show `Scan`, `0.0350`, `0.0600`, `180.0 t/s`, `2026`); script: the state saved later still holds mode 1 | PASS | PASS |
| 3 | Parameters listed with the plugin's own text | screenshot: `4 cells`, `Circle`, `Off`, `120.0 t/s`; Engine and Scan Path as drop-downs, Freeze Field as a check box (VST3: also a number box for Seed and a drop-down for Injection Radius) | PASS | PASS |
| 4 | Editor embedded in the host's window | script: "Open plugin window" makes a window `Morphogenesis — Synth` with a 1100×700 child; screenshot `clap-02`: header, field view, the three columns of controls, envelope, scope and meters drawn | PASS | PASS |
| 5 | The field view shows the real field, not the preview | screenshot: "Evolving · model time 1100.0 · tick 550 · seed 7 · contrast 0.318", the caption "Snapshot of the audio thread's field"; no preview label | PASS | PASS |
| 6 | The field moves while the host processes (transport stopped, no note) | script: 140 387 of 162 408 pixels of the field view differ between two grabs a second apart; screenshots: model time and tick advance at 60 ticks a second of real time | PASS | PASS |
| 7 | **Freeze from the editor** | script: after a click on Freeze Field, 0 pixels of the field view change in a second, and the host's list changed (its check box); screenshot `clap-03`: "On · chemistry and injection stopped", "Frozen · model time 1296.0 · rate 0 t/s (0 steps…)", the tick counter still counting | PASS | PASS |
| 8 | **Reseed from the editor** | script: after Freeze is released and Reseed clicked, the Seed value's pixels changed and the field view moves again (113 799 / 113 112 pixels a second); screenshot `clap-04`: Seed 8, six fresh patches, model time back at 98.0; script: the saved state holds seed 8 | PASS | PASS |
| 9 | A drag in the editor reaches the host | script: Evolution Rate dragged in the editor (120 → 350.4 t/s): the editor's value changed, the host's list changed; screenshot `…-07b-host-playing`: the list reads `350.4 t/s`, Seed `8`, "unsaved" | PASS | PASS |
| 10 | The host's Undo and Redo of an edit made in the editor | script: after Undo the editor shows the Evolution Rate it opened with, after Redo the dragged one; screenshot `clap-06`: 120.0 t/s, Seed still 8, and the field started again (model time 131.5) | PASS | PASS |
| 11 | Notes from the host's pattern | script: the master meter goes from 0 lit pixels to 1026 / 1076; the editor's level bars from 0 bright pixels to 722; audio: exact zeros for the 23 s before Play, then peak 0.160 / 0.161 (−15.9 dBFS), RMS −28.6 dBFS | PASS | PASS |
| 12 | Voices, meters, scope and **injection marks** while the chord sounds | screenshot `…-07-editor-playing`: "Sounding now: Scan 0 · Spectrum 3 · Colony 0", `Voices 3/8`, L −20.5 dB R −20.8 dB, a waveform in the scope, `Notes injected 3`, three note discs on the field, `Protection 0`, all fault counters 0 | PASS | PASS |
| 13 | Stop: notes end, silence, nothing stuck | script: 2 s after Stop the master meter has 0 lit pixels; audio: the sound lasts 3.82 s / 3.72 s (3.5 s of chord and its 0.3 s release) and the output is **exactly zero** from there to the end of the session (6.6 s / 6.4 s); script: 5 s after Stop the editor's level bars are dark; screenshot: `Voices 0/8`, −90.0 dB | PASS | PASS |
| 14 | Save | script: File › Save rewrote `project.json` (revision 5 / 6); the plugin state inside holds Spectrum, seed 8, Freeze off, Evolution Rate 350.4 (CLAP: exactly; VST3: controller 350.4, component 350.40000915527344, [host finding 8](rawdawg-host-findings.md)) | PASS | PASS |
| 15 | Quit, reopen: the patch is recalled | script: the editor's Evolution Rate and Seed are pixel-identical to the ones before the save; screenshot `…-11-editor-reopened`: `350.4 t/s`, Seed `8` | PASS | PASS |
| 16 | … and the field starts again from the seed (a state is a recipe) | script (observation): the field view is not the picture before the save; screenshot: tick 556 / 550 and model time 3247 / 3212 at the first grab, nine seconds after the host started, where the session before had run on (CLAP: tick 2042 at its last grab) | PASS, as designed | PASS, as designed |
| 17 | A drag in the host's parameter list reaches the plugin and its editor | script: the editor's value changed; screenshot `clap-12`: `134.4 t/s` | PASS | PASS |
| 18 | The host's Undo and Redo of its own edit reach the editor | script: after Undo the editor shows the saved value again; after Redo it changes again. Observation: with CLAP, Redo brought back 153.6, not 134.4 ([host finding 11](rawdawg-host-findings.md)); with VST3, 134.4 | PASS | PASS |
| 19 | Plays again after reopening; Stop ends it; Save holds the host's edit | script: meter 1056 / 1026 lit pixels, then 0; audio as in rows 11 and 13; saved revision 8 / 9 with the new Evolution Rate | PASS | PASS |
| 20 | **A note changes the field** (Evolution Rate 0: no chemistry) | script: 0 pixels of the field view change in a second before any note; after one chord 5459 pixels differ, all in a band at the height where the keys lie; then again 0 pixels change in a second. Screenshots `…-20-field-at-rest`, `…-22-field-after-the-chord`: "Stopped (rate 0) · model time 0.0" in both, six patches before, **nine after** (three new ones, at C3, G3 and E4), contrast 0.210 → 0.225, `Notes injected 3`, and other bars in the harmonic readout | PASS | PASS |
| 21 | Sustain pedal from the host's pattern | audio: C4 for 0.5 s, CC64 down at 0.25 s and up at 3 s; the note sounds for 3.32 s (CLAP) and 0.80 s (VST3) | PASS | **BLOCKED by the host**: it sends a VST3 plugin no controllers ([finding 2](rawdawg-host-findings.md)) |
| 22 | Pitch bend from the host's pattern | audio: A4, the wheel to its top at 2 s: 440 Hz then 494 Hz, +200 cents (CLAP); 440 Hz then 440 Hz (VST3) | PASS | **BLOCKED by the host** (finding 2) |
| 23 | Host automation of a plugin parameter: the sound | audio: a pattern curve on Output from 0 dB to −30 dB over 3 s under a held note: −23.9 dBFS at 0.6 s, −43.9 dBFS at 2.6 s, −20.0 dB where the curve says −20 dB | PASS | PASS |
| 24 | … and the editor shows it | script (finding) and screenshots `…-31/32-editor-automation-…`: CLAP: Output reads −10.8 dB, then −28.3 dB, and its slider moves. VST3: Output reads `0.0 dB` both times while the plugin's meters read −25.4 dB, then −42.9 dB | PASS | **BLOCKED by the host**: it does not tell the edit controller ([finding 10](rawdawg-host-findings.md)) |
| 25 | Offline export containing the plugin | script: `--headless-render` exits 0 with peak 0.000 in both formats (0.340 with the host's own synth) | **BLOCKED by the host**: it leaves third-party plugins out ([finding 1](rawdawg-host-findings.md)) | **BLOCKED by the host** |
| 26 | Morphogenesis → Mutation → Event Horizon as inserts of its strip (the effects as CLAP) | script: the strip's and the master's meters go from 0 to 1744 lit pixels; audio: peak 0.157 (−16.1 dBFS), sound from Play to 13.6 s of the 14.1 s session (the reverberation outlasts Stop by more than five seconds), then zeros. Screenshot `clap-41`: "Insert 1 · 2 fx", Mutation and Event Horizon "On", "output latency 2048 frames (42.7 ms)" | PASS | PASS |
| 27 | Real time, and silence when nothing sounds | script, every session: one audio stream, never more audio than time went by; audio: exact zeros before Play in every session, while the field evolves | PASS | PASS |

Per format in run E: 48 script checks passed, none failed. Of the 27 rows: CLAP 26 PASS and 1 BLOCKED by the host;
VST3 23 PASS and 4 BLOCKED by the host. No row failed because of the plugin.

Screenshots kept (run E; each was opened and read):

* `rawdawg-clap-01-host-opened.png`, `rawdawg-vst3-01-host-opened.png`: the host with "Morphogenesis — Synth", "Open
  plugin window" and its parameter list showing the saved patch (Spectrum, 0.0420, 0.0570, 0.160, 0.500,
  120.0 t/s, Off, 7, 0.350, 4 cells, 0.650, Circle); the device "Journey: paced in real time, kept in a file, never
  play…" in the tool bar; dark meter, "voices 0".
* `rawdawg-clap-02-editor-opened.png`: the editor as it opens: the field as six rounded cells of a labyrinth in the
  making, the seeds' crosses and circles, the harmonic readout, "Evolving · model time 1100.0 · rate 120 t/s (4
  steps × 0.5 × 60) · tick 550 · seed 7", "frames dropped 7 · gaps 1", `Voices 0/8`, −90.0 dB.
* `rawdawg-clap-03-editor-frozen.png`: Freeze Field "On · chemistry and injection stopped"; "Frozen · model time
  1296.0 · rate 0 t/s (0 steps × 0.5 × 60) · tick 712".
* `rawdawg-clap-04-editor-reseeded.png`: Seed 8; six fresh round patches on a dark field; "Evolving · model time
  98.0 · tick 984 · seed 8 · contrast 0.435"; another harmonic readout.
* `rawdawg-clap-06-editor-after-undo.png`: after the host's Undo: Evolution Rate 120.0 t/s, Seed 8, the field
  started again (model time 131.5 at tick 1290). At the very bottom, the tops of a line of amber text: see "A defect
  of the plugin's editor" below.
* `rawdawg-clap-07-editor-playing.png`, `rawdawg-vst3-07-editor-playing.png`: the chord sounding (row 12): the
  evolving field with three shaded note discs at mid height (one cut by the left edge: the field wraps), Evolution
  Rate 350.4 t/s, Seed 8, model time 1095, "rate 360 t/s (12 steps…)", the scope, L −20.5 dB R −20.8 dB.
* `rawdawg-clap-07b-host-playing.png`: the host while it plays: position 1:2, Stop lit, both bars of the status-bar
  meter lit, "Redid: Edit sound", "unsaved", the list at 350.4 t/s and Seed 8.
* `rawdawg-clap-11-editor-reopened.png`, `rawdawg-vst3-11-editor-reopened.png`: after quit and reopen: 350.4 t/s,
  Seed 8, a labyrinth that has had 3247 / 3212 units of model time since the host started (tick 556 / 550).
* `rawdawg-clap-12-editor-after-host-edit.png`: after the drag in the host's list: Evolution Rate 134.4 t/s, "rate
  150 t/s (5 steps…)".
* `rawdawg-clap-20-field-at-rest.png`, `rawdawg-clap-22-field-after-the-chord.png`,
  `rawdawg-vst3-22-field-after-the-chord.png`: row 20. In the last two the meters read about −46 dB: the editor's
  meters fall back slowly (some 16 dB a second) after the output has gone to zero.
* `rawdawg-clap-32-editor-automation-late.png`: Output −28.3 dB with its slider to the left, Pitch Anchor 1.000, one
  note disc, a sine in the scope, L −42.8 dB.
* `rawdawg-vst3-31-editor-automation-early.png`, `rawdawg-vst3-32-editor-automation-late.png`: the same moments in
  the VST3 build: Output `0.0 dB` in both, the meters at −25.4 dB and −42.9 dB (row 24).
* `rawdawg-clap-41-chain-playing.png`: the mixer while Morphogenesis plays through Mutation and Event Horizon: the
  "Insert 1" strip (marked "2 fx") and the master strip both show level; the insert list; "output latency 2048
  frames (42.7 ms)".

## What the editor showed while playing

Unlike in Attractor's journey, the host ran in real time, so the pictures are the ones a user would see: the field
view is drawn from the audio thread's own frames ("frames dropped" between 0 and 7 and "gaps" 0 or 1 at a
session's first grab, and the same numbers at its later ones), model time advances by the Evolution Rate per
second, and the tick counter by 60. While the chord sounds the three notes are drawn where they inject, the engine
counter reads "Spectrum 3", the scope shows the output and the meters about −20 dB, where the audio file says peak
−15.9 dBFS and RMS −28.6 dBFS for the same seconds. With the chemistry stopped (row 20), a chord leaves three new
patches in the field that are still there after the notes ended and the output is silent: the field remembers the
notes, which is the instrument's point. Whether that is *audible* in a later note is measured elsewhere (`mor02`),
not here.

Two things a user of rawDAWg will notice, both the design working as specified:

* **Every Undo and Redo of the host restarts the field.** The host undoes by loading an earlier state into the
  plugin, and a load writes the field anew from its seed (a state is a recipe). Undoing a small change of any
  control therefore also takes the field back to its beginning; the plugin says "The host restored a state".
* After Stop the editor's level bars take a few seconds to fall back, while the output is already exactly zero.

## A defect of the plugin's editor (found here, fixed afterwards in `0016694`)

*Fixed after the journey: the message is now drawn in the editor's header, shortened to the room on the row with
the whole text as its tooltip, and `mor08_editor` checks that it lies inside the window. The journey was not
re-run with the fixed build; the description below is what the journey saw.*

**The editor's message line does not fit in its window at the default size.** At 1100×700 the line where the
editor reports what happened ("The host restored a state", "Panic: every note was silenced", preset errors, stolen
voices, rejected edits) is laid out below the last row of counters, at the bottom edge: only the top two or three
pixels of its amber letters are visible (`rawdawg-clap-06-editor-after-undo.png`, bottom left, at y ≈ 690; the same
in `…-07-editor-playing.png` of both formats, since the message stays). The content is in a scroll area, so the line
can be scrolled to, but nothing tells the user that there is something to scroll to.

Reproduction, in any host or in the embedding tests: open the editor at its default size and make it show a
message: load a state while it is open (in rawDAWg: change a control, then the host's Undo) or press the editor's
Panic. Expected: the message is readable. Actual: it is cut off by the bottom edge. Where: `crates/editor/src/ui.rs`,
`status_line` (the `ui.colored_label(theme::WARN, &self.status)` after the last panel), drawn after `output_panel`
with no room reserved for it. The existing editor screenshots (`editor-1100x700-*.png`) were taken with no message
showing.

## What was not exercised

| Step | Status | Why, and how to do it |
|---|---|---|
| Hearing it | NOT RUN | No sound card, and nobody listening. Open a project of a run's scratch `projects/` folder with a real device. The kept audio of each session (`<scratch>/audio/*.wav`) can be listened to, but that is MOR-15, the owner's |
| Sustain and pitch bend in the VST3 build, in this host | BLOCKED by the host | Finding 2. Covered at the ABI by `mor10_vst3_abi` and `cargo xtask abi-smoke`, not by a host |
| The editor following automation in the VST3 build, in this host | BLOCKED by the host | Finding 10 |
| Offline export, bounce | BLOCKED by the host | Finding 1: `--headless-render` was run and is silent. File › Export in the window was not clicked (the same function, by the source) |
| Engines Scan and Colony played in the host | NOT RUN | The journey's patch is Spectrum throughout; the other engines are covered by the core and ABI suites. Change `"mode"` in the script's `STATE` |
| Factory presets, Save / Load of preset files, Panic, Engine and Scan Path buttons, value typing, resizing the plugin window, closing and reopening it | NOT RUN in the host | Driven in `mor08_editor` and the embedding tests, not here |
| Adding the instrument through the host's browser; drawing the automation curve and the controllers in the host | NOT RUN | They were written into the project file in the host's format. In the host: Browser › Plugins; right-click a parameter › "Automate in this pattern" |
| Song mode, automation clips on the Automation track, MIDI learn, recording | NOT RUN | Only the pattern transport was used |
| Live MIDI keyboard, typing keyboard | NOT RUN | No MIDI device; synthetic key events do not reach a window under WSLg. Notes came from the host's pattern |
| Host Panic | NOT RUN | Read from source only: a panic releases every note and resets the plugin (CLAP `reset()`; VST3 `setProcessing` off and on) |
| More than one instance; another sample rate than 48 kHz; another block size than 240 frames | NOT RUN | The host's own choices with this device were used |
| The effects of the chain as VST3 | NOT RUN | Their CLAP builds were used with both builds of the instrument |
| rawDAWg on Windows | NOT RUN | Would use the owner's live settings (Mandelbrot's finding about the configuration folder); needs the owner or a disposable account |
| Other hosts (REAPER, Bitwig, …), validators | NOT RUN | None is installed; see [hosts-and-validators.md](hosts-and-validators.md) |

## Reliability of the driver and of the checks

The journey uses the desktop's one pointer, which it shares with whoever is at the machine and with WSLg. The
driver compares the pointer with where it put it before and after every click and drag, presses only when the
window it aims at is under the pointer, and ends a run in which this did not hold as **DISTURBED** (exit status 3):
neither a pass nor a finding. Five complete runs were recorded, all on the same host build and plugin package:

| Run | What | Result |
|---|---|---|
| A, 08:06 | both formats | exit 1, 11 failed checks. Ten were a check added just before ("no more audio than time went by") with a bound that was too tight: 12.2 s of audio in 12.1 s, because the reader empties the pipe for a moment after the host is gone; the bound now allows half a second (through `null` the host would have made forty times as much). One was "the host's Undo took back the drag alone" in the CLAP session: it took back three edits, which is [host finding 9](rawdawg-host-findings.md) and now an observation, not a check |
| B, 08:22 | both formats | exit 1: VST3 48 of 48; CLAP 47 of 48. The one failure compared the value after the host's Redo with the value its drag had ended on, pixel for pixel: the host brought back another value ([host finding 11](rawdawg-host-findings.md)). The check now asks whether Redo reached the editor, and prints which value came back |
| C, 08:29 | CLAP only | exit 1, 6 failed checks, on a machine at load average 15 to 35. In five, the host had not taken the click on File › Save (the screenshot shows the menu still open with "Save" highlighted and "unsaved"), so nothing was saved and everything that reads the saved file failed. In one, Stop came before the automated note had ended, because Play had been taken late. Since then the driver's Save waits until the host has rewritten the project file and clicks the entry again if it has not, clicks are held 120 ms, and the three audio measurements play past the end of the pattern |
| D, 08:32 | the lost-edit trials, both formats | exit 0 (its outcome is a finding, not a check): CLAP 5 of 12 lost, VST3 0 of 12 |
| **E, 08:40** | **both formats, final scripts** | **exit 0: 48 of 48 per format**, no disturbance |

A failed check was never turned into a pass: each of the three kinds that failed in runs A to C was either wrong
about the measuring device, or tested a behaviour of the host that turned out to vary and is now reported as a host
finding with the varying result printed. No failure was a result of the plugin that came out wrong after the input
had demonstrably arrived.

Before the recorded runs, while the script was being written: one run ended DISTURBED (the pointer was moved by
another source before a drag: nothing was pressed); and one showed that when a synthetic pointer leaves a slider
in the same instant as the button is released, the editor reads the release and the move together and the slider
ends where the pointer went (Evolution Rate 0.0 instead of 350.4). The driver now leaves a control 0.3 s after the
release. A hand cannot cross the window within one frame, so this is not listed as a defect; on a machine whose
frames are slow, a fast flick at the moment of release could move a slider further than meant.
