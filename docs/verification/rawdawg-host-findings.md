# rawDAWg host findings (to report upstream; nothing was changed in rawDAWg)

Reference host: rawDAWg, `rawdawg-audio/rawDAWg`, at `9c4b8a0ac9bbe246a189d7b4a10bde9e436162a0` (2026-12-28 17:52
-03:00, branch `fix/lost-recordings`; the owner's checkout was clean at that commit before and after). The checkout
was only read: the host was built from a `git clone --no-hardlinks` of it in a scratch directory
(`cargo build --release --locked --offline -p rawdawg`, Rust 1.99.0, `rawdawg 0.1.0`, binary SHA-256
`5ecaaa9d…ad84666e`), so nothing was written into the checkout, not even a build directory.

Attractor recorded the same host at `15e35b3` (its `docs/verification/rawdawg-host-findings.md`) and Mandelbrot at
`ef18f64`. **Every item below was rechecked on `9c4b8a0`**, and each says how the fact was established: **confirmed
by running** (the runs are in [rawdawg.md](rawdawg.md) and [logs/rawdawg-journey.txt](logs/rawdawg-journey.txt)) or
**read from source** (not exercised). Line numbers are those of `9c4b8a0`. Nothing here is specific to
Morphogenesis, and Morphogenesis contains no code path that depends on rawDAWg.

What is new in *how* these were established: the journey gives the host an audio device that is paced in real time
and keeps what the host plays (section 7). Controllers, bend and automation are therefore **measured in the audio
the host produced**, where Attractor's journey could only read the source.

## Summary against the historical findings

| # | Historical finding (Attractor, rawDAWg `15e35b3`) | Now (`9c4b8a0`) | How established |
|---|---|---|---|
| 1 | Offline export and `--headless-render` leave third-party instruments out | **Still true**: silent, exit 0, no warning | confirmed by running, and read from source |
| 2 | No VST3 `IMidiMapping`: no pitch bend, sustain or channel-mode messages for a VST3 instrument | **Still true**, and now measured: a pedal and a bend in the pattern do not reach the VST3 build | **confirmed by running** (Attractor: read from source only), and read from source |
| 3 | Controllers reach a CLAP plugin only as MIDI, and only if note port 0 lists the MIDI dialect | **Still true** in the source; measured: the same pedal and bend do reach the CLAP build | delivery confirmed by running; the dialect read from source |
| 4 | Plugin output events (`NOTE_END`, gestures) are not read | **Still true**. It has a consequence that was not known: finding 9 | read from source; the consequence confirmed by running |
| 5 | An instrument's latency is read and compensated | Not rechecked with an instrument: Morphogenesis reports 0. The mixer shows the insert chain's latency (2048 frames with Mutation) | read from a screenshot (the chain); otherwise not exercised |
| 6 | Project file shape, command line, isolation by `HOME` and the XDG variables | **Still true**; new: a project lock file, and `--device` takes any ALSA device of the (scratch) home's `.asoundrc` | confirmed by running |
| 7 | The `null` audio device is not paced | **Still true** (the host's own one-second test tone runs 50 to 270 seconds of audio; some 40 times real time with the plugin). A way round it without a sound card is described | confirmed by running |
| 8 | Parameter values are carried as 32-bit floats | **Still true** | confirmed by running |

New on this revision (not in Attractor's or Mandelbrot's findings):

| # | Finding | Formats | How established |
|---|---|---|---|
| 9 | **A click in a plugin's own window is often missed by the host** (8 of 24 here): not recorded as an edit, not offered to Undo, and **not written by File › Save** if nothing else is edited afterwards | CLAP | **confirmed by running** (3 of 12 and 5 of 12 trials lost the click; VST3 0 of 18), and read from source (a cause that accounts for one in six) |
| 10 | **Automation that plays is not passed to the VST3 edit controller**: the sound follows the curve, the plugin's own window keeps showing the old value | VST3 | confirmed by running, and read from source |
| 11 | The state the host records when a drag in its own parameter list ends can lack the drag's last value | CLAP | observed in two of four CLAP runs (B and E); read from source |

Hosting that works on this revision, by running, in both formats: scan and classification, a saved state restored
on load, the embedded editor, pointer input, edits in both directions, Undo and Redo of both (they reload the
plugin's state), pattern notes and note-offs, a pattern automation curve, the mixer strip and an insert chain, File ›
Save and reopening. See [rawdawg.md](rawdawg.md).

## 1. Offline export and `--headless-render` do not run third-party plugins

Status: **confirmed by running** and read from source. Unchanged since `15e35b3`.

```text
rawdawg --headless-render base.rawdawg         --output base.wav --mode pattern --tail 2   → peak 0.340   (rawDAWg's own synth)
rawdawg --headless-render offline-clap.rawdawg --output clap.wav --mode pattern --tail 2   → peak 0.000   (Morphogenesis, CLAP)
rawdawg --headless-render offline-vst3.rawdawg --output vst3.wav --mode pattern --tail 2   → peak 0.000   (Morphogenesis, VST3)
```

All three exit 0 and print no warning. The same instrument in the live engine produces sound (measured, see
[rawdawg.md](rawdawg.md)), so the plugin and the projects are sound: the offline path leaves the instrument out.

* `crates/audio-engine/src/offline.rs:143` compiles the project with `compile(…)`;
  `crates/audio-engine/src/plan.rs:599-607` makes that `compile_with(…, &mut crate::externals::NoExternals)`;
  `NoExternals` (`crates/audio-engine/src/externals.rs:24-30`) returns `Ok(None)` for every instance, which the plan
  turns into a stand-in: silent for an instrument (it is listed in `CompileOutput::missing_plugins`, which the
  offline path does not look at).
* `--headless-render` (`crates/app/src/cli.rs:169-229`) and File › Export (`crates/app/src/ui/export.rs:343-346`, the
  same `export_project`) take this path. Neither prints or shows a warning about left-out plugins, although
  rawDAWg's own `docs/PLUGIN_API.md` §3 says of a placeholder that "export requires explicit confirmation".

Consequence for Morphogenesis: **offline export of a channel played by Morphogenesis is silence.** A bounce of its
sound has to be recorded from the live engine; the journey's audio measurements were made that way (section 7).

**Minimal reproduction (any third-party instrument):** copy `fixtures/demo.rawdawg`, replace `channels[0].instrument`
with a third-party instrument instance (shape in section 6), run
`rawdawg --headless-render <copy> --output a.wav --mode pattern --tail 2`. Expected: the instrument is in `a.wav`, or
the export refuses or warns. Actual: silence for that channel, exit 0.

## 2. VST3: no `IMidiMapping`, so no pitch bend, sustain or channel-mode messages

Status: **confirmed by running**, and read from source.

By running (both in the host's own pattern, 60 BPM; the level and pitch were measured in the audio the host
produced; Pitch Anchor 1, so the note carries a sine at its pitch; release 0.3 s):

| Pattern | CLAP | VST3 |
|---|---|---|
| C4 for 0.5 s; CC64 down at 0.25 s, up at 3 s | the note sounds for 3.32 s (held until the pedal comes up) | the note sounds for **0.80 s** (it ends with its key: the pedal never arrived) |
| A4 for 3.5 s; pitch bend to the top of the wheel at 2 s | 440 Hz, then 494 Hz: +200 cents (the plugin's range is 2 semitones) | 440 Hz, then **440 Hz**: +0 cents |

From source: `grep -rci midimapping crates/` finds nothing in the host. The VST3 adapter's event translation
(`crates/plugin-host/src/vst3.rs:1663-1783`) has arms for note on, note off and choke, panic, note pressure and note
expression, and parameter values, and then `_ => {}`: `EventKind::Control`, `EventKind::PitchBend` and
`EventKind::ChannelPressure` are dropped for a VST3 instrument. The plugin's controller is never asked
`getMidiControllerAssignment`.

Morphogenesis implements the standard mapping (`crates/vst3/src/lib.rs`, `IMidiMapping`: bend, CC64, CC120, CC121,
CC123 on 16 channels, as hidden parameters 1000…1079); it is exercised through the real ABI by `mor10_vst3_abi` and
`cargo xtask abi-smoke`, not by this host.

**Minimal reproduction (any VST3 instrument that implements `IMidiMapping`):** a pattern with one short note and a
CC64 held past its end, or a held note and a pitch-bend event. Expected: the note is held, the pitch moves. Actual:
neither; no parameter change arrives.

## 3. CLAP: controllers only as MIDI, and only if note port 0 lists the MIDI dialect

Status: delivery **confirmed by running** (the table in section 2: the pedal holds the note, the bend moves the
pitch by 200 cents); the mechanism **read from source** (`crates/plugin-host/src/clap.rs`).

* Only note port 0 is examined; `supported_dialects` decides (`clap.rs:296-299`).
* Notes go as `CLAP_EVENT_NOTE_ON/OFF/CHOKE` with a real note ID when the port lists the CLAP dialect
  (`clap.rs:932-966`); as MIDI otherwise.
* Control changes, pitch bend and channel pressure are sent **only as `CLAP_EVENT_MIDI`, and only if the port also
  lists the MIDI dialect** (`clap.rs:982-992`). Morphogenesis's note port lists both (`crates/clap/src/lib.rs:1142`),
  so in this host its notes arrive as native note events and its bend and pedal as MIDI events on the same port. Its
  rule that a key-up only ends a note of its own dialect does not get in the way: the host sends each note's on and
  off in the same dialect, and the journey's notes all ended (the output returned to exact zero after every Stop).
* Note pressure and note expression events are sent to any plugin that takes CLAP notes (`clap.rs:993-1005`);
  Morphogenesis ignores them (well-formed, unsupported).

## 4. Plugin output events are not read

Status: **read from source**. Every `process` call is given `OutputEvents::void()` (`clap.rs:864-870`, used at
`clap.rs:1072`), whose `try_push` accepts every event and discards it. So `NOTE_END`, and the parameter values and
gestures a plugin reports from its editor, never reach the host. The process status (`CONTINUE` / `SLEEP`) is
ignored too: the plugin is processed in every block (seen by running: the field of Morphogenesis advances while the
transport is stopped and no note sounds, sixty ticks a second).

Instead the host **polls** every parameter of a CLAP plugin on its main thread and compares. That is where finding 9
comes from.

## 5. Latency of an instrument

Not rechecked with an instrument: Morphogenesis reports no latency in any mode. Read from the screenshot of the mixer
with Morphogenesis → Mutation → Event Horizon on one strip: "output latency 2048 frames (42.7 ms)", and "2048 fr"
beside Mutation in the insert list, so an insert's latency is read and shown. Whether notes are moved earlier by it
was not examined.

## 6. Project files, command line and isolation (confirmed by running)

A third-party instrument replaces `channels[i].instrument`:

```json
{
  "id": "<uuid>", "format": "clap", "type_id": "com.leo-aa88.morphogenesis",
  "display_name": "Morphogenesis", "vendor": "leo-aa88", "version": "0.1.0", "state_version": 1,
  "state": { "format": "clap", "plugin_id": "com.leo-aa88.morphogenesis", "clap_state_b64": "<base64 of the state>" },
  "bypass": false, "mix": 1.0
}
```

VST3: `"format": "vst3"`, `"type_id"` = `29DADC96D6A74DADAFBB299077E6F839`, and
`"state": {"format":"vst3","plugin_id":"<same>","vst3_component_b64":"…","vst3_controller_b64":"…"}`.
`"state": null` means plugin defaults. An insert effect is the same object in `mixer.channels[i].inserts`. A
controller event of a pattern lane is `{"id","tick","channel","kind":"cc","cc":64,"value":1.0}` or
`{…,"kind":"pitch_bend","value":1.0}` (−1…1). An automation curve that belongs to a pattern is an entry of
`automation` with `"target": {"instance_id": <the instrument's id>, "param_id": <the plugin's own parameter id>}`,
points in normalized values and `"pattern_id"`; the host's parameter list offers it as "Automate in this pattern"
(right-click).

* Used: `--scan-plugins`, `--catalog FILE`, `--open PATH`, `--headless-render PROJECT --output FILE --mode pattern
  --tail S`, `--device alsa:<name>`, `--ui-preset advanced|mixer`, `--list-audio-devices`, `--audio-smoke`,
  `--version`.
* Linux search paths (`crates/plugin-host/src/scan.rs:31-72`): `$HOME/.clap`, `/usr/lib/clap`,
  `/usr/local/lib/clap`, `CLAP_PATH`; `$HOME/.vst3`, `/usr/lib/vst3`, `/usr/local/lib/vst3`. No `VST3_PATH`. The four
  system folders do not exist on this machine; `CLAP_PATH` was removed from the environment.
* Preferences, the catalogue, the crash marker `plugins-live.json`, presets and unsaved-project recovery go through
  `directories::ProjectDirs` (`crates/app/src/prefs.rs:129`, `plugins.rs:21-26`, `ui/presets.rs:258`,
  `ui/mod.rs:529`): `$XDG_CONFIG_HOME/rawdawg`, `$XDG_DATA_HOME/rawdawg`, falling back to `$HOME`. With `HOME` and
  the XDG variables pointed at a scratch directory the host wrote only there (verified: [rawdawg.md](rawdawg.md),
  "Isolation"). With a `--ui-preset` the host does not autosave (`ui/mod.rs:528`).
* New since `15e35b3`: an opened project is locked by `recovery/lock.json` inside the project folder
  (`crates/project/src/lock.rs`). A host that is killed leaves the file; the next one reclaims it when the process
  is gone. A host that is *still running* makes the next one open the project read-only behind a dialog that covers
  the transport buttons: a driver must not leave a host behind (the journey's driver did once while it was being
  written, by dying on an X error; it now survives those).
* Windows was not looked at (Mandelbrot found that the configuration folder cannot be redirected there).

## 7. The `null` audio device is not paced, and how the journey got real time and the audio without a sound card

Status: **confirmed by running**.

`rawdawg --list-audio-devices` offers `alsa:null` and `alsa:pulse` on this machine. ALSA's `null` takes samples as
fast as they are written and the host's audio thread does not pace itself: the host's own one-second test tone
(`--audio-smoke --device alsa:null`) ran millions of frames in its second (between 2 511 120 and 13 232 880 in the
runs here) where a second is 48 000, and with Morphogenesis
as the instrument the plugin's own tick counter (60 ticks per second of audio) read 22 898 eight seconds after the
host started and 27 812 two seconds later: about forty times real time. At that pace nothing timed can be observed,
and Morphogenesis's field (which advances with the processed samples) has settled before a screenshot can be taken.

`alsa:pulse` is WSLg's sound server (it leads to the Windows machine's loudspeakers). It was **not used for the
journey**: it would have been audible, and it is unreliable here (a one-second stream of digital silence through it
failed with "ALSA function 'snd_pcm_avail_delay' failed with error 'I/O error (5)'" in 16 of 27 tries, and at once
in the three sessions of the host's window that were tried on it).

What the journey uses instead, defined entirely in the *scratch* home's `.asoundrc`:

```text
pcm.journey {
    type file
    slave.pcm "null"
    file "|exec python3 <morphogenesis>/scripts/rawdawg_drive.py --pace %r %c %f <scratch>/capture/stream"
    format "raw"
    hint { show on description "Journey: paced in real time, kept in a file, never played" }
}
```

ALSA's `file` device writes what the host plays into a pipe; the reader takes it at the stream's own rate (48 000
frames a second) and keeps it. The host's audio thread blocks on the full pipe, so **the host runs in real time**
(every session of the journey is checked for it: no more audio than time went by), and **the audio the host
produced is a file** that can be measured. Nothing is played and no sound server is involved. The host negotiates
48 000 Hz, two channels, 32-bit float, 240 frames. Its tool bar counts "xruns" with this device (the blocked
writes); they are the device's, not the plugin's: the kept audio has no gaps (the plugin's own "frames dropped" and
"gaps" counters stay at 0 or single digits in the screenshots).

## 8. Parameter values are carried as 32-bit floats

Status: **confirmed by running** (`set_param(&mut self, id, normalized: f32)` at `clap.rs:747`, `vst3.rs:1413`).

* A drag of Evolution Rate in the host's parameter list stores **134.4000005722046** in the plugin, in both formats.
* VST3 only: an edit made in the plugin's editor (`performEdit`, Evolution Rate 350.4) reaches the processor through
  the host as `f32`: the saved component state holds 350.40000915527344, the controller state 350.4. With CLAP the
  editor's edit does not pass through the host and the saved value is exactly 350.4.

For Morphogenesis the difference is far below anything audible or visible (the editor shows `350.4 t/s` either
way), and its editor compares a patch with the factory presets with a tolerance for this reason.

## 9. CLAP: a click in the plugin's own window is often missed, and then it is not saved

Status: **confirmed by running**, and read from source. New.

By running: open a project whose instrument is the CLAP build, open the plugin's window, click **Reseed** once (Seed
7 becomes 8; the plugin's window and the host's own parameter list both show 8), wait two seconds, File › Save,
quit, read `project.json`:

| Format | Trials | The click is missing from the saved project (Seed 7, revision 0) |
|---|---|---|
| CLAP | 12 (the same steps typed as driver commands, while the journey was written) | **3** (trials 2, 3, 12) |
| CLAP | 12 (`rawdawg_journey.py --steps scan,lostedit`, the recorded run D) | **5** (trials 1, 3, 6, 11, 12) |
| VST3 | 6 + 12 (the same two series) | 0 |

In every one of the 42 trials the host did save: it rewrote `project.json` and left `recovery/project.previous.json`
(checked for each), and in the screenshots kept of the first series its status line reads "Saved …". In the lost
trials its Undo button is grey (it recorded no edit), although its own parameter list shows Seed 8, and so does the
plugin's window. The same miss is why, in the recorded run A, one Undo in the CLAP session took back three edits
made in the plugin's window at once: a click that was missed is recorded only together with the next edit that is
noticed.

Cause, from source: the host reads no output events (finding 4), so it learns of an edit in a CLAP plugin's window
by polling. Two places poll, one after the other, in every UI frame (`crates/app/src/ui/mod.rs:3381-3382`):

* `poll_plugins()` (`ui/mod.rs:3660-3676`) calls `refresh_values()` on every hosted plugin in **every sixth frame**:
  it re-reads all parameter values into the host's cache and reports nothing;
* `poll_plugin_editors()` then calls `editor_idle()`, which decides whether the editor edited something by
  `let before = self.values.clone(); self.refresh_values(); … edited: before != self.values`
  (`crates/plugin-host/src/clap.rs:543-545`).

In a sixth frame the first call has already put the new value into the cache when the second one compares, so a
change that arrived since the frame before is **not seen as an edit**: no commit is scheduled
(`crates/app/src/plugins.rs:397-415`), nothing enters the undo history, and File › Save, which commits only the
edits that are waiting (`ui/project_files.rs:1249-1256`), writes the project without it. A drag is noticed because
it lasts many frames; a click changes the value once, and one frame in six is the wrong one. That accounts for 4 of
24; 8 were measured, on a machine that was busy with other work at the time (slow, uneven UI frames), and the
difference was not investigated. The VST3 adapter is told of every edit by `performEdit` (`vst3.rs:1176-1188`,
`had_edits`) and does not depend on the comparison.

The plugin does what CLAP asks: it reports the value and the gesture in its output events (which this host
discards) and its `get_value` and `state.save` read the same store (`crates/clap/src/lib.rs:1204-1207`,
`1286-1291`), so the state the host would have saved was the right one. (`clap_host_state.mark_dirty` is not what is
missing: CLAP says a parameter change implies it, and this host does not implement that extension either.)

Consequence for Morphogenesis's users in rawDAWg, CLAP build: **a last click in the plugin's window (Reseed, Freeze,
an Engine or Scan Path button, a preset arrow) can be missing after Save and reopen**: a third of the time in
these trials. Any further edit that is noticed (any drag) puts it in. The VST3 build is not affected. Nothing in the plugin can or
should work around it.

**Minimal reproduction (any CLAP plugin whose window has a button that changes a parameter):** click it once, wait,
save, quit, reopen; repeat a dozen times. Expected: the change is there every time. Actual: missing several times
in a dozen. With this repository:

```bash
python3 scripts/rawdawg_journey.py --rawdawg-bin <rawDAWg build>/rawdawg --rawdawg-src <rawDAWg checkout> \
    --package dist/morphogenesis-0.1.0-linux-x86_64 --scratch <empty dir> --out <dir> --steps scan,lostedit --trials 12
```

## 10. VST3: automation that plays is not passed to the edit controller

Status: **confirmed by running**, and read from source. New.

By running: a pattern automation curve on Output (0 dB falling to −30 dB over 3 s) under a held note, in both
formats. The audio follows it identically: −23.9 dBFS at 0.6 s, −43.9 dBFS at 2.6 s, −20.0 dB where the curve says
−20 dB. In the plugin's window:

| | CLAP | VST3 |
|---|---|---|
| The Output control, one second into the curve and 1.7 s later | −10.8 dB, then −28.3 dB: it moves | **0.0 dB both times**: it does not move |
| The plugin's level meters at those moments | −25.3 dB, then −42.8 dB | −25.4 dB, then −42.9 dB |

(Screenshots `rawdawg-clap-32-…`, `rawdawg-vst3-31-…`, `rawdawg-vst3-32-…`; run E.)

From source: the engine sends a playing curve to the plugin's processing half as parameter events
(`crates/audio-engine/src/engine.rs:3222`, `3234`; `crates/plugin-host/src/vst3.rs:1776-1781` puts them into the
processor's `IParameterChanges`). The edit controller is told a value only by the main-thread `set_param`
(`vst3.rs:1413-1418`, `setParamNormalized`), which the host's own parameter list, MIDI mappings, Undo and state
loading use, and automation playback does not. In VST3 the processor and the controller are separate components and
it is the host that keeps the controller in step with what it automates.

Consequence for Morphogenesis's users in rawDAWg, VST3 build: while a curve plays, the automated control in the
plugin's window stands still at its last value; the sound, the meters, the scope and the field (all drawn from the
processor's telemetry) are right. A plugin could mirror its processor's values into its editor to hide this in such
a host; Morphogenesis does not (its VST3 editor shows the controller's values, as the standard has it), and whether
it should is the owner's decision, not something to add for one host.

**Minimal reproduction (any VST3 plugin with an editor):** right-click a parameter in the host's list, "Automate in
this pattern", draw a slope, open the plugin's window, press Play. Expected: the control in the plugin's window
follows. Actual: it stands still while the sound changes.

## 11. CLAP: the state recorded at the end of a drag in the host's list can lack the last value

Status: **observed in two of four runs** of the CLAP build (recorded runs B and E; not in A, not in C; never with
VST3), and read from source. New, minor.

A drag of Evolution Rate in the host's own parameter list ended on 134.4 t/s (the host's list and the plugin's
window both showed it). Undo brought 350.4 back; **Redo brought 153.6**, the value of the drag's last step but one,
and File › Save wrote 153.59999656677246. In the other two runs Redo brought 134.4 and Save wrote
134.4000005722046.

From source: for an active CLAP instance the host's `set_param` only updates its cache; the value travels to the
plugin with the next audio block (`clap.rs:747-766`). When the drag ends, `finish_gesture`
(`crates/app/src/ui/instrument_panel.rs:236-248`) asks the plugin for its state in the same UI frame. If the last
value was set in that very frame, the audio thread has not delivered it yet and the recorded state is one step
behind. A person who stops moving before letting go does not meet it; the journey's synthetic drag (ten steps, 50 ms
apart, release right after the last) did when a UI frame was slow.

## 12. What the journey confirmed about hosting (by running)

* The scanner classifies both builds as an instrument with an editor, reads name, vendor and version, and
  quarantines nothing.
* A project that names the plugin and carries its state restores that state on load, in both formats; the host's
  list shows the plugin's own text (`Spectrum`, `0.0420`, `120.0 t/s`, `4 cells`, `Circle`). Engine and Scan Path
  are offered as drop-downs, Freeze Field as a check box; for VST3, Seed has a number box and Injection Radius a
  drop-down as well (from the step counts).
* The editor is embedded in a host-owned X11 window (`Morphogenesis — Synth`) at 1100×700 in both formats; pointer
  input reaches it.
* An edit in the editor is noticed by the host in both formats (with the exception of finding 9): the list follows,
  the status line reads "Recorded plugin window edit (Morphogenesis)", and the project can be saved with it. A drag
  in the host's list reaches the plugin and its open editor in both formats.
* Undo and Redo of an edit made in the plugin's window, and of one made in the host's list, reach the plugin in both
  formats. The host does it by loading the earlier state into the plugin, so for Morphogenesis **every Undo and Redo
  restarts the field from its seed** (a state is a recipe; the plugin says "The host restored a state").
* Pattern notes reach the instrument while the transport runs; its output reaches the channel's mixer strip, two
  insert effects on that strip (Mutation, Event Horizon) and the master. After Stop the notes end and the output
  returns to exact zero.
* A pattern automation curve on a plugin parameter plays in both formats (finding 10 is about the window, not the
  sound).
* File › Save writes the plugin's state into `project.json`; reopening restores it.
