#!/usr/bin/env python3
"""The Morphogenesis user journey in an unmodified rawDAWg, with machine-checked results (MOR-14).

A verification aid, not part of the plugin and not run by CI: it needs a built
rawDAWg, an X display and the two Morphogenesis bundles. Everything rawDAWg reads or
writes is redirected into a scratch directory (home, configuration, data, cache,
catalogue, plugin folders, project copies, the audio device); the rawDAWg checkout is
only read.

    python3 scripts/rawdawg_journey.py --rawdawg-bin /path/to/rawdawg --rawdawg-src /path/to/rawDAWg \\
        --package dist/morphogenesis-0.1.0-linux-x86_64 --scratch /path/to/empty/scratch \\
        --out docs/verification/screenshots \\
        [--mutation /path/to/Mutation.clap --event-horizon "/path/to/Event Horizon.clap"] \\
        | tee docs/verification/logs/rawdawg-journey.txt

`--package` is a directory with the package layout: `Morphogenesis.clap` and
`Morphogenesis.vst3/Contents/x86_64-linux/Morphogenesis.so`. `--rawdawg-src` is only read
(`fixtures/demo.rawdawg`, the commit).

What it does (`--steps` chooses; the numbers are the headings of the log), for the CLAP and then the VST3 build:

 1. scan      copies the bundles into the scratch plugin folders and scans them;
 2. offline   renders the demo project offline with rawDAWg's own synth and with Morphogenesis (a host finding);
 3. live      opens a project whose instrument is Morphogenesis with a saved, non-default state; opens the editor;
              Freeze, Reseed and one slider (`DRAGGED`) in the editor; the host's Undo and Redo; plays a chord;
              stops; saves; checks the saved state and the audio the host produced;
 4. reopen    reopens the saved project; checks the editor shows the saved patch; drags the same parameter in the
              host's parameter list; Undo, Redo; plays and stops again; saves; checks the saved state;
 5. inject    the same patch with Evolution Rate 0 (no chemistry): the field picture may only change by a note;
 6. pedal, bend   a short note under a held sustain pedal; a held note with a pitch bend: what the host
              delivers is measured in the audio (a host finding per format, not a check of the plugin);
 7. auto      a host automation curve on Output: measured in the audio, and seen in the editor;
 8. chain     with --mutation and --event-horizon: Morphogenesis through both as insert effects;
 9. lostedit  (only when named in --steps) one click in the editor, then File › Save, `--trials` times: counts
              how often the saved project lacks the click (a host finding).

**The audio device.** rawDAWg's only usable device on a machine without a sound card is ALSA's `null`, which
takes samples as fast as they are made: the host then renders some forty times faster than real time and
nothing timed can be observed. This script writes an `.asoundrc` into the *scratch* home that defines an
ALSA `file` device whose "file" is a pipe into `rawdawg_drive.py --pace`: that reader takes the samples at
the stream's own rate, so the host runs in real time, and keeps them, so that what the host produced can be
measured. Nothing is played, and no sound server is used. Every level below is therefore either a count of
lit meter pixels in a screenshot or a measurement of that file. Neither is audio that somebody heard.

**How the pixel positions were obtained.** rawDAWg at 9c4b8a0 in its default 1440x900 window and
Morphogenesis's editor at its initial 1100x700, both under software OpenGL at scale 1: the positions below
were measured in screenshots taken by `rawdawg_drive.py` of the plugin's window inside the host (the knob
positions of two sliders with known values give the track of a slider; buttons and value texts were read
off the picture), then confirmed by the first runs: each one is used by a check that fails when the click
or the region misses. A layout change in either program shows up as a failed check, not as a pass.
"""
import argparse
import array
import base64
import copy
import hashlib
import json
import math
import os
import shutil
import struct
import subprocess
import sys
import time
import wave
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.dirname(HERE)

# rawDAWg's main window (1440x900), measured at 9c4b8a0.
PLAY, STOP, UNDO, REDO = "126,43", "173,43", "506,43", "560,43"
FILE_MENU, FILE_SAVE, OPEN_PLUGIN = "26,14", "53,101", "497,506"
# The host's own parameter list: the slider of `DRAGGED` (its track is x 350..437 at y 674), dragged down.
HOST_PARAM_DRAG = "413,674,375,674"
HOST_LIST = (228, 560, 520, 870)  # the host's parameter list (x0, x1, y0, y1)
STATUS_METER = (100, 720, 878, 894)  # master meter in the status bar (its place moves with the status text)
MIXER_MASTER, MIXER_INSERT = (262, 290, 370, 525), (412, 440, 370, 525)
# Morphogenesis's editor: its initial size (crates/editor/src/lib.rs, INITIAL_SIZE) and the positions in it.
EDITOR_SIZE = (1100, 700)
EDITOR_PARAM_DRAG = "618,236,660,236"  # the slider of `DRAGGED` (track x 596..683), dragged up from the knob at 120 t/s
EDITOR_FREEZE, EDITOR_RESEED = "619,258", "621,303"  # the Freeze Field toggle, the Reseed button
EDITOR_AWAY = "560,690"  # empty: the pointer rests here so that no tooltip covers a grab
EDITOR_FIELD = (8, 412, 65, 467)  # the field view
EDITOR_PARAM_VALUE = (692, 772, 228, 246)  # the number next to the slider of `DRAGGED`
EDITOR_SEED_VALUE = (692, 772, 273, 291)  # the number next to Seed
EDITOR_OUTPUT_VALUE = (536, 600, 590, 608)  # the number next to Output
EDITOR_BARS = ((854, 908, 571, 581), (962, 1016, 571, 581))  # the L and R level bars
CALIBRATED = True  # for rawDAWg 9c4b8a0 and Morphogenesis 0.1.0 (0bc0e76); see the header
# The state key of the parameter both drags move.
DRAGGED = "evolution"
EDITOR_WINDOW, EDITOR_CHILD, MAIN = "Morphogenesis — Synth", "^Morphogenesis$", "^rawDAWg"
DEVICE = "journey"  # the ALSA device defined in the scratch home

# Spectrum, seed 7, Feed and Kill in the "stripes and labyrinths" regime of the user guide, a slower field, a
# smaller scan path, a shorter release, more output (the default patch: Scan, seed 2026, 0.035 / 0.060,
# Evolution Rate 180, radius 0.32, release 1 s, -6 dB). The twenty-seven keys of a version 1 state, which the plugin still reads (ADR 0006): the
# motion parameters then take their defaults. A document with one of the 27 missing is refused.
STATE = {
    "kind": "morphogenesis-state",
    "version": 1,
    "params": {
        "mode": 1, "feed": 0.042, "kill": 0.057, "diffusion_u": 0.16, "diffusion_ratio": 0.5, "evolution": 120.0, "freeze": 0, "seed": 7,
        "injection": 0.35, "inject_radius": 4, "field_blend": 0.65, "scan_path": 0, "scan_x": 0.5, "scan_y": 0.5, "scan_radius": 0.2,
        "width": 0.3, "anchor": 0.2, "spectral_tilt": 0.25, "colony_decay": 0.7, "colony_inharm": 0.35, "colony_excite": 0.65,
        "attack_ms": 25.0, "decay_ms": 350.0, "sustain": 0.75, "release_ms": 300.0, "velocity": 0.8, "output_db": -3.0,
    },
}  # fmt: skip
RELEASE_S = STATE["params"]["release_ms"] / 1000.0
CLAP_ID = "com.leo-aa88.morphogenesis"
VST3_CLASS = "29DADC96D6A74DADAFBB299077E6F839"  # crates/vst3/src/lib.rs, PROCESSOR_CID
OUTPUT_PARAM = 126  # the host-visible ID of Output in both formats (crates/core/src/params.rs)
OUTPUT_RANGE = (-60.0, 6.0)
ALL_STEPS = "scan,offline,live,reopen,inject,pedal,bend,auto,chain"  # and, only when asked for: lostedit

failures = []
disturbances = []
tally = {}


def check(what, ok, detail=""):
    print(f"  {'ok  ' if ok else 'FAIL'} {what}{' (' + detail + ')' if detail else ''}")
    if not ok:
        failures.append(what)
    section = tally.setdefault(check.section, [0, 0])
    section[0 if ok else 1] += 1


check.section = "setup"


def read_png(path):
    if not os.path.exists(path):
        # The step that should have taken it failed (and was reported): compare against nothing.
        return []
    with open(path, "rb") as f:
        data = f.read()
    pos, idat, width, height = 8, b"", 0, 0
    while pos < len(data):
        length, kind = struct.unpack(">I4s", data[pos : pos + 8])
        body = data[pos + 8 : pos + 8 + length]
        pos += 12 + length
        if kind == b"IHDR":
            width, height = struct.unpack(">II", body[:8])
        elif kind == b"IDAT":
            idat += body
    raw = zlib.decompress(idat)
    stride = 3 * width + 1
    return [raw[y * stride + 1 : (y + 1) * stride] for y in range(height)]


def meter_pixels(path, box):
    """Counts the lit (green or amber) pixels of a level meter inside `box` (x0, x1, y0, y1); -1 without a picture."""
    rows = read_png(path)
    if not rows:
        return -1
    x0, x1, y0, y1 = box
    count = 0
    for y in range(y0, y1):
        row = rows[y]
        for x in range(x0, x1):
            r, g, b = row[3 * x], row[3 * x + 1], row[3 * x + 2]
            green = g > 170 and r < 160 and b < 180 and g - r > 50
            amber = r > 200 and 140 < g < 215 and b < 150
            if green or amber:
                count += 1
    return count


def bright_pixels(path, boxes):
    """Counts the pixels inside the boxes that are clearly lighter than the editor's background; -1 without a picture."""
    rows = read_png(path)
    if not rows:
        return -1
    return sum(1 for x0, x1, y0, y1 in boxes for y in range(y0, y1) for x in range(x0, x1) if max(rows[y][3 * x : 3 * x + 3]) > 120)


def region(path, box):
    rows = read_png(path)
    if not rows:
        return None
    x0, x1, y0, y1 = box
    return b"".join(rows[y][3 * x0 : 3 * x1] for y in range(y0, y1))


def same(a, b, box):
    """The region is pixel-identical in two screenshots (both must exist)."""
    return os.path.exists(a) and os.path.exists(b) and region(a, box) == region(b, box)


def differ(a, b, box):
    """The region differs between two screenshots (both must exist)."""
    return os.path.exists(a) and os.path.exists(b) and region(a, box) != region(b, box)


def changed(a, b, box):
    """How many pixels of the region differ between two screenshots, and the box that holds them (relative to the region)."""
    ra, rb = region(a, box), region(b, box)
    if ra is None or rb is None:
        return -1, None
    width = box[1] - box[0]
    xs, ys = [], []
    for i in range(0, len(ra), 3):
        if ra[i : i + 3] != rb[i : i + 3]:
            xs.append((i // 3) % width)
            ys.append((i // 3) // width)
    return len(xs), ((min(xs), max(xs), min(ys), max(ys)) if xs else None)


class Capture:
    """What the host wrote to its audio device during one session: interleaved stereo floats."""

    def __init__(self, directory):
        self.rate, self.samples, self.pieces = 48000, array.array("f"), 0
        for name in sorted(n for n in os.listdir(directory) if n.endswith(".raw")):
            path = os.path.join(directory, name)
            with open(path + ".info", encoding="utf-8") as f:
                rate, channels, sample_format = f.read().split()
            with open(path, "rb") as f:
                data = f.read()
            if channels != "2" or sample_format not in ("FLOAT_LE", "S32_LE"):
                continue
            self.rate = int(rate)
            data = data[: len(data) - len(data) % 8]
            if sample_format == "FLOAT_LE":
                piece = array.array("f")
                piece.frombytes(data)
            else:
                ints = array.array("i")
                ints.frombytes(data)
                piece = array.array("f", (v / 2147483648.0 for v in ints))
            if sys.byteorder != "little":
                piece.byteswap()
            self.samples += piece
            self.pieces += 1
        self.frames = len(self.samples) // 2
        self.seconds = self.frames / self.rate
        # RMS of both channels in windows of 20 ms
        self.hop = self.rate // 50
        self.envelope = []
        for i in range(0, self.frames - self.hop + 1, self.hop):
            seg = self.samples[2 * i : 2 * (i + self.hop)]
            self.envelope.append(math.sqrt(sum(v * v for v in seg) / len(seg)))

    def peak(self, t0=0.0, t1=None):
        seg = self.samples[2 * int(t0 * self.rate) : 2 * int((self.seconds if t1 is None else t1) * self.rate)]
        return max((abs(v) for v in seg), default=0.0)

    def rms(self, t0, t1):
        seg = self.samples[2 * int(t0 * self.rate) : 2 * int(t1 * self.rate)]
        return math.sqrt(sum(v * v for v in seg) / len(seg)) if seg else 0.0

    def bursts(self, threshold=1e-4, gap=0.1):
        """(start, end) in seconds of every stretch that sounds, joined across pauses shorter than `gap`."""
        out = []
        for i, level in enumerate(self.envelope):
            if level > threshold:
                t = i * self.hop / self.rate
                if out and t - out[-1][1] <= gap:
                    out[-1][1] = t + self.hop / self.rate
                else:
                    out.append([t, t + self.hop / self.rate])
        return [(a, b) for a, b in out]

    def tone(self, t0, t1, low, high):
        """The frequency between `low` and `high` Hz (1 Hz steps) with the most energy in t0..t1."""
        step = 4  # 12 kHz is plenty for a few hundred hertz
        first, last = int(t0 * self.rate), int(t1 * self.rate)
        mono = [sum(self.samples[2 * i : 2 * i + 2 * step]) for i in range(first, last - step, step)]
        best, best_power = 0.0, -1.0
        for hz in range(int(low), int(high) + 1):
            coefficient = 2.0 * math.cos(2.0 * math.pi * hz * step / self.rate)
            s1 = s2 = 0.0
            for v in mono:
                s1, s2 = v + coefficient * s1 - s2, s1
            power = s1 * s1 + s2 * s2 - coefficient * s1 * s2
            if power > best_power:
                best, best_power = float(hz), power
        return best

    def save_wav(self, path):
        with wave.open(path, "wb") as w:
            w.setnchannels(2)
            w.setsampwidth(2)
            w.setframerate(self.rate)
            w.writeframes(array.array("h", (max(-32768, min(32767, round(v * 32767.0))) for v in self.samples)).tobytes())


def db(ratio):
    return 20.0 * math.log10(ratio) if ratio > 0 else float("-inf")


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--rawdawg-bin", required=True, help="the rawdawg executable to run (never written to)")
    ap.add_argument("--rawdawg-src", required=True, help="the checkout that binary was built from (read only): fixtures/demo.rawdawg, the commit")
    ap.add_argument("--package", required=True, help="a directory holding Morphogenesis.clap and Morphogenesis.vst3/ (the package layout)")
    ap.add_argument("--scratch", required=True, help="an empty or absent directory; everything rawDAWg touches goes here")
    ap.add_argument("--out", required=True, help="directory for the screenshots")
    ap.add_argument("--mutation", help="path to a Mutation.clap to use as the first insert effect")
    ap.add_argument("--event-horizon", help="path to an Event Horizon.clap to use as the last insert effect")
    ap.add_argument("--formats", default="clap,vst3", help="which builds to take through steps 3 to 8 (default: clap,vst3)")
    ap.add_argument("--steps", default=ALL_STEPS, help=f"which steps to run (default: {ALL_STEPS}); scan always runs")
    ap.add_argument("--trials", type=int, default=12, help="how many times the lostedit step repeats (default: 12)")
    ap.add_argument("--allow-uncalibrated", action="store_true", help="run although the positions have not been measured (to take the first screenshots)")
    args = ap.parse_args()
    if not CALIBRATED and not args.allow_uncalibrated:
        sys.exit("the pixel positions in this script are not measured for Morphogenesis's editor yet (see its header); nothing was run")
    steps = set(args.steps.split(","))

    binary = os.path.abspath(os.path.expanduser(args.rawdawg_bin))
    source = os.path.abspath(os.path.expanduser(args.rawdawg_src))
    demo = os.path.join(source, "fixtures", "demo.rawdawg")
    scratch, out, package = (os.path.abspath(p) for p in (args.scratch, args.out, args.package))
    if os.path.exists(scratch) and os.listdir(scratch):
        sys.exit(f"{scratch} is not empty: give an empty scratch directory")
    home, captures, audio = os.path.join(scratch, "home"), os.path.join(scratch, "capture"), os.path.join(scratch, "audio")
    for d in (home, os.path.join(scratch, "projects"), captures, audio, out):
        os.makedirs(d, exist_ok=True)
    # Screenshots of an earlier run must not stand in for a step that fails now (only of the formats run now).
    for old in os.listdir(out):
        if old.endswith(".png") and any(old.startswith(f"rawdawg-{fmt}-") for fmt in args.formats.split(",")):
            os.remove(os.path.join(out, old))
    env = dict(
        os.environ,
        HOME=home,
        XDG_CONFIG_HOME=f"{home}/.config",
        XDG_DATA_HOME=f"{home}/.local/share",
        XDG_CACHE_HOME=f"{home}/.cache",
        XDG_STATE_HOME=f"{home}/.local/state",
    )
    env.pop("CLAP_PATH", None)
    env.pop("VST3_PATH", None)  # rawDAWg does not read it; removed all the same
    catalog = os.path.join(scratch, "catalog.json")

    def show(text):
        return text.replace(scratch, "<scratch>").replace(source, "<rawDAWg>").replace(os.path.dirname(binary), "<rawDAWg build>").replace(ROOT, "<morphogenesis>")

    def run(command, **kw):
        print("$", show(" ".join(command)))
        return subprocess.run(command, capture_output=True, encoding="utf-8", errors="replace", check=False, **kw)

    def drive(project, preset, *steps_):
        """One session of the host on `project`; returns what it wrote to its audio device."""
        for old in os.listdir(captures):
            os.remove(os.path.join(captures, old))
        denv = dict(os.environ, RAWDAWG_BIN=binary, RAWDAWG_SCRATCH=scratch, RAWDAWG_DEVICE=f"alsa:{DEVICE}")
        began = time.monotonic()
        done = subprocess.run(
            [sys.executable, os.path.join(HERE, "rawdawg_drive.py"), project, preset, *steps_], env=denv, capture_output=True, encoding="utf-8", errors="replace", check=False
        )
        problems = [line for line in done.stdout.splitlines() if "no window" in line or "exited early" in line or "unknown" in line or line.startswith("grab: no") or line.startswith("save: no")]
        for line in done.stdout.splitlines():
            if line.startswith("movewin:"):
                print("  " + line)
            if line.startswith("disturbed:"):
                print("  " + line)
                disturbances.append(line)
        wall = time.monotonic() - began
        time.sleep(0.5)  # the reader at the end of the audio pipe finishes after the host
        capture = Capture(captures)
        name = os.path.basename(project).replace(".rawdawg", "")
        # One stream, and no more audio than time went by: the host ran in real time. (Half a second of
        # tolerance: the reader still empties the pipe after the host is gone. Through ALSA's `null` the
        # host would have made some forty times as much.)
        check(
            f"rawDAWg driven through {os.path.basename(project)} ({preset}), its audio stream kept, in real time",
            done.returncode in (0, 3) and not problems and capture.pieces == 1 and 3.0 < capture.seconds <= wall + 0.5,
            "; ".join(problems) or f"{capture.seconds:.1f} s of audio in {wall:.1f} s, {capture.pieces} stream(s)",
        )
        if capture.frames:
            capture.save_wav(os.path.join(audio, f"{name}-{len(os.listdir(audio)):02d}.wav"))
        return capture

    def shot(name):
        return os.path.join(out, f"rawdawg-{name}.png")

    version = run([binary, "--version"]).stdout.strip()
    sha = run(["git", "-C", source, "rev-parse", "HEAD"], env=dict(os.environ, GIT_OPTIONAL_LOCKS="0")).stdout.strip()
    dirty = run(["git", "-C", source, "status", "--porcelain"], env=dict(os.environ, GIT_OPTIONAL_LOCKS="0")).stdout.strip()
    print(f"host: {version}, built from {sha}{' with uncommitted changes' if dirty else ' (clean checkout)'}")

    def sha256(path):
        with open(path, "rb") as f:
            return hashlib.sha256(f.read()).hexdigest()

    print(f"host binary SHA-256 {sha256(binary)}")

    print("\n== 1. copy the bundles into the scratch plugin folders, define the audio device, scan")
    os.makedirs(f"{home}/.clap", exist_ok=True)
    os.makedirs(f"{home}/.vst3", exist_ok=True)
    shutil.copy(os.path.join(package, "Morphogenesis.clap"), f"{home}/.clap/Morphogenesis.clap")
    shutil.copytree(os.path.join(package, "Morphogenesis.vst3"), f"{home}/.vst3/Morphogenesis.vst3")
    effects_wanted = [p for p in (args.mutation, args.event_horizon) if p]
    for path in effects_wanted:
        shutil.copy(path, f"{home}/.clap/")
    for path in (f"{home}/.clap/Morphogenesis.clap", f"{home}/.vst3/Morphogenesis.vst3/Contents/x86_64-linux/Morphogenesis.so", *(os.path.join(home, ".clap", os.path.basename(p)) for p in effects_wanted)):
        print(f"  SHA-256 {sha256(path)}  {show(path)}")
    with open(f"{home}/.asoundrc", "w", encoding="utf-8") as f:
        f.write(
            f"# Written by rawdawg_journey.py: the host's audio goes to a reader that paces it in real time and keeps it.\n"
            f"pcm.{DEVICE} {{\n    type file\n    slave.pcm \"null\"\n"
            f"    file \"|exec {sys.executable} {os.path.join(HERE, 'rawdawg_drive.py')} --pace %r %c %f {captures}/stream\"\n"
            f"    format \"raw\"\n    hint {{ show on description \"Journey: paced in real time, kept in a file, never played\" }}\n}}\n"
        )
    done = run([binary, "--list-audio-devices"], env=env)
    devices = [d["id"] for d in json.loads(done.stdout)["devices"]] if done.returncode == 0 else []
    print(f"  audio devices the host offers: {', '.join(devices)}")
    check(f"the host offers the paced device alsa:{DEVICE} defined in the scratch home", f"alsa:{DEVICE}" in devices)
    # Why that device: how fast the host's own one-second test tone goes through ALSA's `null`.
    began = time.monotonic()
    done = run([binary, "--audio-smoke", "--device", "alsa:null"], env=env)
    frames = int(done.stdout.split(" frames ")[1].split()[0]) if " frames " in done.stdout else 0
    print(f"  observed: on alsa:null the host's test tone ran {frames} frames at 48000 Hz in {time.monotonic() - began:.1f} s (a second of tone is 48000 frames): the null device is not paced")
    done = run([binary, "--scan-plugins", "--catalog", catalog], env=env)
    report = json.loads(done.stdout) if done.returncode == 0 else {"plugins": [], "quarantined": -1}
    found = {(p["format"], p["id"]): p for p in report["plugins"]}
    for p in report["plugins"]:
        print(f"  scanned {p['format']} {p['id']} '{p['name']}' {p['version']} vendor {p['vendor']} instrument={p['instrument']} effect={p['effect']} gui={p['gui']}")
    check("nothing quarantined", report["quarantined"] == 0)
    for key in (("clap", CLAP_ID), ("vst3", VST3_CLASS)):
        p = found.get(key)
        check(f"{key[0]} Morphogenesis is listed as an instrument with an editor, not an effect", bool(p) and p["instrument"] and not p["effect"] and p["gui"])
        check(f"{key[0]} name, vendor and version are the declared ones", bool(p) and (p["name"], p["vendor"], p["version"]) == ("Morphogenesis", "leo-aa88", "0.1.0"))
    # the insert chain, in the order given: Mutation, then Event Horizon
    effects = [next((p for p in report["plugins"] if p["effect"] and p["name"] == name), None) for name in ("Mutation", "Event Horizon")]
    effects = [e for e in effects if e]
    if effects_wanted:
        check("the sibling effects scanned as effects", len(effects) == len(effects_wanted), ", ".join(e["name"] for e in effects))

    def blob(**changes):
        state = copy.deepcopy(STATE)
        state["params"].update(changes)
        return base64.b64encode(json.dumps(state, indent=2).encode()).decode()

    def instrument(fmt, **changes):
        b = blob(**changes)
        if fmt == "clap":
            return CLAP_ID, {"format": "clap", "plugin_id": CLAP_ID, "clap_state_b64": b}
        return VST3_CLASS, {"format": "vst3", "plugin_id": VST3_CLASS, "vst3_component_b64": b, "vst3_controller_b64": b}

    def note(n, tick, length, pitch):
        return {"id": f"00000000-0000-0000-0000-0000000a{n:04d}", "tick": tick, "duration_ticks": length, "pitch": pitch, "velocity": 0.9, "channel": 0}

    def controller(n, tick, **kind):
        return {"id": f"00000000-0000-0000-0000-0000000c{n:04d}", "tick": tick, "channel": 0, **kind}

    # Patterns: 960 ticks a quarter, 60 BPM, so 960 ticks are one second; the pattern is 3840 ticks and loops.
    patterns = {
        "chord": ([note(1, 0, 3360, 48), note(2, 0, 3360, 55), note(3, 0, 3360, 64)], []),
        # half a second of C4; the pedal goes down while it sounds and comes up at 3 s
        "pedal": ([note(1, 0, 480, 60)], [controller(1, 240, kind="cc", cc=64, value=1.0), controller(2, 2880, kind="cc", cc=64, value=0.0)]),
        # A4 for 3.5 s; the bend wheel goes to its top at 2 s
        "bend": ([note(1, 0, 3360, 69)], [controller(1, 0, kind="pitch_bend", value=0.0), controller(2, 1920, kind="pitch_bend", value=1.0), controller(3, 3600, kind="pitch_bend", value=0.0)]),
        "note": ([note(1, 0, 3360, 69)], []),
    }  # fmt: skip

    def project(name, fmt=None, inserts=(), pattern=None, automation=None, **changes):
        """A copy of the demo project with Morphogenesis as the instrument (state `STATE` with `changes`)."""
        path = os.path.join(scratch, "projects", f"{name}.rawdawg")
        shutil.copytree(demo, path)
        with open(os.path.join(path, "project.json"), encoding="utf-8") as f:
            doc = json.load(f)
        doc["name"] = name
        if fmt:
            type_id, state = instrument(fmt, **changes)
            old = doc["channels"][0]["instrument"]
            doc["channels"][0]["instrument"] = {
                "id": old["id"], "format": fmt, "type_id": type_id, "display_name": "Morphogenesis", "vendor": "leo-aa88",
                "version": found.get((fmt, type_id), {}).get("version", ""), "state_version": 1, "state": state, "bypass": False, "mix": 1.0,
            }  # fmt: skip
        if pattern:
            doc["tempo"] = [{"tick": 0, "us_per_quarter": 1000000}]
            lane = doc["patterns"][0]["lanes"][0]
            lane["notes"], lane["controllers"] = patterns[pattern]
        if automation:
            # a curve that belongs to the pattern: it plays whenever the pattern plays (what the host's
            # "Automate in this pattern" creates), written into the file here instead of drawn
            doc["automation"] = [{
                "id": "00000000-0000-0000-0000-0000a0700001", "name": "Synth · Output",
                "target": {"instance_id": doc["channels"][0]["instrument"]["id"], "param_id": OUTPUT_PARAM},
                "points": [
                    {"id": f"00000000-0000-0000-0000-0000a0a0{n:04d}", "tick": tick, "value": (level - OUTPUT_RANGE[0]) / (OUTPUT_RANGE[1] - OUTPUT_RANGE[0]), "interpolation": "linear"}
                    for n, (tick, level) in enumerate(automation)
                ],
                "mode": "read", "disabled": False, "pattern_id": doc["patterns"][0]["id"],
            }]  # fmt: skip
        if inserts:
            doc["mixer"]["channels"][1]["inserts"] = [{
                "id": f"00000000-0000-0000-0000-0000e400{n:04d}", "format": e["format"], "type_id": e["id"],
                "display_name": e["name"], "vendor": e["vendor"], "version": e["version"], "state_version": 1,
                "state": None, "bypass": False, "mix": 1.0,
            } for n, e in enumerate(inserts)]  # fmt: skip
        with open(os.path.join(path, "project.json"), "w", encoding="utf-8") as f:
            json.dump(doc, f, indent=1)
        return path

    def saved(path):
        """Revision and, per state blob of the instrument, the saved (mode, seed, freeze, value of `DRAGGED`)."""
        with open(os.path.join(path, "project.json"), encoding="utf-8") as f:
            doc = json.load(f)
        state = doc["channels"][0]["instrument"]["state"] or {}
        out_ = {}
        for k, v in state.items():
            if k.endswith("_b64"):
                p = json.loads(base64.b64decode(v))["params"]
                out_[k] = (p["mode"], p["seed"], p["freeze"], p[DRAGGED])
        return doc["revision"], out_

    def sound(capture, what, quiet_before=True):
        """Checks every session that plays shares: silence, then sound within the ceiling, then silence."""
        bursts = capture.bursts()
        if not bursts:
            check(f"{what}: the host's output holds sound", False, f"peak {capture.peak():.4f} in {capture.seconds:.1f} s")
            return None
        first, last = bursts[0][0], bursts[-1][1]
        if quiet_before:
            check(f"{what}: the host's output is exactly zero before Play", capture.peak(0.0, max(0.0, first - 0.1)) == 0.0 and first > 1.0, f"{first:.2f} s of zeros")
        peak = capture.peak(first, last)
        check(f"{what}: sound while the pattern plays, below the ceiling", 0.01 < peak <= 0.99, f"peak {peak:.3f} ({db(peak):.1f} dBFS), RMS {db(capture.rms(first, last)):.1f} dBFS over {last - first:.2f} s")
        tail = capture.seconds - last
        check(f"{what}: after Stop the output returns to exactly zero and stays there", tail > 0.8 and capture.peak(last + 0.1) == 0.0, f"the last {tail:.2f} s are zeros")
        return bursts

    if "offline" in steps:
        print("\n== 2. offline render (host finding: are third-party instruments in it?)")
        check.section = "offline"
        peaks = {}
        for name, fmt in (("base", None), ("offline-clap", "clap"), ("offline-vst3", "vst3")):
            wav = os.path.join(scratch, f"{name}.wav")
            done = run([binary, "--headless-render", project(name, fmt), "--output", wav, "--mode", "pattern", "--tail", "2"], env=env)
            print("  " + show((done.stdout.strip() + " " + done.stderr.strip()).strip()))
            peaks[name] = float(done.stdout.split("peak ")[1].split(",")[0]) if "peak " in done.stdout else None
            check(f"headless render of {name} exits 0", done.returncode == 0)
        check("the native synth is in the offline render", (peaks["base"] or 0) > 0.05, f"peak {peaks['base']}")
        silent = peaks["offline-clap"] == 0.0 and peaks["offline-vst3"] == 0.0
        print(f"  FINDING: offline render with Morphogenesis as the instrument is {'silent, exit 0' if silent else 'NOT silent'} (clap peak {peaks['offline-clap']}, vst3 peak {peaks['offline-vst3']})")

    for fmt in [f for f in args.formats.split(",") if f in ("clap", "vst3")]:
        check.section = fmt
        s = lambda n: shot(f"{fmt}-{n}")  # noqa: E731
        opening = ("wait:5", f"origin:{MAIN}")
        editor = (f"open:{OPEN_PLUGIN}={EDITOR_WINDOW}", "wait:1.5", f"movewin:{EDITOR_WINDOW}=860,250", "wait:1", f"origin:{EDITOR_CHILD}", f"move:{EDITOR_AWAY}", "wait:0.5")

        def save(path):
            # File › Save, until the host has rewritten the project file (it does at every Save, changed or not)
            return (f"save:{FILE_MENU},{FILE_SAVE}={os.path.join(path, 'project.json')}", "wait:1")

        # The pointer leaves a control a moment after the release, never in the same frame: the editor reads a
        # release and a move that arrive together as a drag that ended where the pointer went.
        away = ("wait:0.3", f"move:{EDITOR_AWAY}")
        live = os.path.join(scratch, "projects", f"live-{fmt}.rawdawg")

        if "live" in steps:
            print(f"\n== 3. {fmt}: open with a saved state, open the editor, Freeze, Reseed, drag a slider, Undo, Redo, play a chord, stop, save")
            live = project(f"live-{fmt}", fmt, pattern="chord")
            capture = drive(
                live, "advanced", *opening, f"grab:{MAIN}={s('01-host-opened')}", *editor,
                f"grab:{EDITOR_CHILD}={s('02-editor-opened')}", "wait:1", f"grab:{EDITOR_CHILD}={s('02b-editor-a-second-later')}",
                f"click:{EDITOR_FREEZE}", *away, "wait:0.7", f"grab:{EDITOR_CHILD}={s('03-editor-frozen')}", "wait:1",
                f"grab:{EDITOR_CHILD}={s('03b-editor-frozen-a-second-later')}", f"grab:{MAIN}={s('03c-host-after-freeze')}",
                f"click:{EDITOR_FREEZE}", *away, "wait:1", f"click:{EDITOR_RESEED}", *away, "wait:0.5",
                f"grab:{EDITOR_CHILD}={s('04-editor-reseeded')}", "wait:1", f"grab:{EDITOR_CHILD}={s('04b-editor-reseeded-a-second-later')}",
                f"drag:{EDITOR_PARAM_DRAG}", *away, "wait:1", f"grab:{EDITOR_CHILD}={s('05-editor-edited')}", f"grab:{MAIN}={s('05b-host-after-editor-edits')}",
                f"origin:{MAIN}", f"click:{UNDO}", "wait:1", f"grab:{EDITOR_CHILD}={s('06-editor-after-undo')}", f"grab:{MAIN}={s('06a-host-after-undo')}",
                f"click:{REDO}", "wait:1", f"grab:{EDITOR_CHILD}={s('06b-editor-after-redo')}",
                f"click:{PLAY}", "wait:1.5", f"grab:{EDITOR_CHILD}={s('07-editor-playing')}", f"grab:{MAIN}={s('07b-host-playing')}", "wait:1.2",
                f"grab:{EDITOR_CHILD}={s('07c-editor-playing-later')}",
                f"click:{STOP}", "wait:2", f"grab:{MAIN}={s('08-host-stopped')}",
                "wait:1", *save(live), f"grab:{MAIN}={s('09-host-saved')}", f"grab:{EDITOR_CHILD}={s('09b-editor-after-stop-and-save')}", "kill",
            )  # fmt: skip
            check(f"the editor opened as a {EDITOR_SIZE[0]}x{EDITOR_SIZE[1]} child of the host's window", len(read_png(s("02-editor-opened"))) == EDITOR_SIZE[1])
            n, _ = changed(s("02-editor-opened"), s("02b-editor-a-second-later"), EDITOR_FIELD)
            check("the field view moves while the host only processes (no note, transport stopped)", n > 500, f"{n} pixels of the field view changed in a second")
            n, _ = changed(s("03-editor-frozen"), s("03b-editor-frozen-a-second-later"), EDITOR_FIELD)
            check("Freeze in the editor: the field view is still", n == 0, f"{n} pixels changed in a second")
            check("the host's parameter list followed the Freeze made in the editor", differ(s("01-host-opened"), s("03c-host-after-freeze"), HOST_LIST))
            check("Reseed in the editor: the Seed value changed", differ(s("02-editor-opened"), s("04-editor-reseeded"), EDITOR_SEED_VALUE))
            n, _ = changed(s("04-editor-reseeded"), s("04b-editor-reseeded-a-second-later"), EDITOR_FIELD)
            check("after Freeze is released and the field reseeded, the field view moves again", n > 500, f"{n} pixels changed in a second")
            check(f"the editor's value of `{DRAGGED}` changed with the drag", differ(s("04b-editor-reseeded-a-second-later"), s("05-editor-edited"), EDITOR_PARAM_VALUE))
            check("the host's parameter list followed the editor's edits", differ(s("03c-host-after-freeze"), s("05b-host-after-editor-edits"), HOST_LIST))
            check(f"the host's Undo takes the editor's last edit back (the editor shows the value of `{DRAGGED}` it opened with)", same(s("06-editor-after-undo"), s("02-editor-opened"), EDITOR_PARAM_VALUE))
            # Not a check: whether the host recorded each click in the editor as an undo step of its own is the
            # host's bookkeeping, and with CLAP it misses about one click in six (step 9, the host findings).
            alone = same(s("06-editor-after-undo"), s("04-editor-reseeded"), EDITOR_SEED_VALUE)
            print("  observed: that Undo took back " + ("the drag alone (the Seed is still the reseeded one)" if alone else "more than the drag (the Seed is not the reseeded one any more): the host had not recorded the Reseed as a step of its own"))
            check("the host's Redo brings the edit back", same(s("06b-editor-after-redo"), s("05-editor-edited"), EDITOR_PARAM_VALUE))
            idle, playing, stopped = (meter_pixels(s(n), STATUS_METER) for n in ("01-host-opened", "07b-host-playing", "08-host-stopped"))
            check("master meter is dark before playback", idle == 0, f"{idle} lit pixels")
            check("master meter shows level while the pattern plays Morphogenesis", playing > 40, f"{playing} lit pixels")
            # The editor's bars fall back slowly (a meter's decay, some 16 dB a second): looked at again after the save.
            lit = [bright_pixels(s(n), EDITOR_BARS) for n in ("06b-editor-after-redo", "07-editor-playing", "09b-editor-after-stop-and-save")]
            check("the editor's own level bars: dark, lit while playing, dark again 5 s after Stop", lit[0] == 0 and lit[1] > 100 and lit[2] == 0, f"bright pixels {lit[0]}, {lit[1]}, {lit[2]}")
            check("2 s after Stop the master meter is dark again (the notes ended with the host's note-offs)", stopped == 0, f"{stopped} lit pixels")
            bursts = sound(capture, "the chord")
            if bursts:
                # 3.5 s of chord and its release, as often as the 4 s pattern came round before Stop
                print(f"  observed: sounding stretches (s) {', '.join(f'{a:.2f}-{b:.2f}' for a, b in bursts)}; the notes are 3.5 s long with a release of {RELEASE_S} s, the pattern 4 s")
            revision, states = saved(live)
            check("the project was saved by the host", revision >= 1, f"revision {revision}")
            want = STATE["params"]
            check(
                "the saved plugin state holds the patch and the editor's edits (Spectrum, the next seed, Freeze off, another rate)",
                bool(states) and all(m == want["mode"] and seed == want["seed"] + 1 and fr == 0 and d != want[DRAGGED] for m, seed, fr, d in states.values()),
                f"(mode, seed, freeze, {DRAGGED}) {states}",
            )
            first = states

        if "reopen" in steps:
            print(f"\n== 4. {fmt}: reopen, check the editor, edit in the host's parameter list, Undo, Redo, play, stop, save")
            _, first = saved(live)
            capture = drive(
                live, "advanced", *opening, f"grab:{MAIN}={s('10-host-reopened')}", *editor, f"grab:{EDITOR_CHILD}={s('11-editor-reopened')}",
                f"origin:{MAIN}", f"drag:{HOST_PARAM_DRAG}", "wait:1.2", f"grab:{EDITOR_CHILD}={s('12-editor-after-host-edit')}", f"grab:{MAIN}={s('12b-host-after-host-edit')}",
                f"click:{UNDO}", "wait:1", f"grab:{EDITOR_CHILD}={s('13-editor-after-host-undo')}", f"click:{REDO}", "wait:1", f"grab:{EDITOR_CHILD}={s('13b-editor-after-host-redo')}",
                f"click:{PLAY}", "wait:1.5", f"grab:{MAIN}={s('14-host-playing-again')}", f"click:{STOP}", "wait:2", f"grab:{MAIN}={s('14b-host-stopped-again')}",
                *save(live), f"grab:{MAIN}={s('15-host-saved-again')}", "kill",
            )  # fmt: skip
            check(f"after reopening, the editor's value of `{DRAGGED}` is the one saved (pixel-identical to before the save)", same(s("11-editor-reopened"), s("06b-editor-after-redo"), EDITOR_PARAM_VALUE))
            check("after reopening, the editor's Seed is the reseeded one (pixel-identical)", same(s("11-editor-reopened"), s("04-editor-reseeded"), EDITOR_SEED_VALUE))
            # Not a check: a state is a recipe, so the reopened field starts again from its seed and is not the
            # picture that was on screen before the save.
            print(f"  observed: the reopened editor's field view is {'pixel-identical to' if same(s('11-editor-reopened'), s('09b-editor-after-stop-and-save'), EDITOR_FIELD) else 'not pixel-identical to'} the one before the save (a state is a recipe: the field starts again from the seed)")
            check(f"the editor's value of `{DRAGGED}` follows the host's parameter change", differ(s("12-editor-after-host-edit"), s("11-editor-reopened"), EDITOR_PARAM_VALUE))
            check("the host's Undo of its own parameter edit reaches the editor", same(s("13-editor-after-host-undo"), s("11-editor-reopened"), EDITOR_PARAM_VALUE))
            check("the host's Redo of it reaches the editor", differ(s("13b-editor-after-host-redo"), s("13-editor-after-host-undo"), EDITOR_PARAM_VALUE))
            # Not a check: the value the host recorded for its own drag is the host's bookkeeping; with CLAP it can
            # be the one of the drag's last step but one (the host findings).
            exact = same(s("13b-editor-after-host-redo"), s("12-editor-after-host-edit"), EDITOR_PARAM_VALUE)
            print("  observed: the value that Redo brought back is " + ("the one the drag ended on" if exact else "NOT the one the drag ended on: the host had recorded another (read the screenshots 12 and 13b)"))
            again, after = meter_pixels(s("14-host-playing-again"), STATUS_METER), meter_pixels(s("14b-host-stopped-again"), STATUS_METER)
            check("the reopened project plays again, and Stop ends it again (master meter)", again > 40 and after == 0, f"{again} lit pixels playing, {after} after Stop")
            sound(capture, "the reopened project")
            revision, states = saved(live)
            want = STATE["params"]
            check(
                "the saved plugin state holds the host's edit",
                revision >= 2 and bool(states) and all(m == want["mode"] and seed == want["seed"] + 1 and d != first[k][3] for k, (m, seed, _, d) in states.items()),
                f"revision {revision}, (mode, seed, freeze, {DRAGGED}) {states}",
            )
            print(f"  saved (mode, seed, freeze, {DRAGGED}) after the editor's edits: {first}; after the host's edit: {states}")

        if "inject" in steps:
            print(f"\n== 5. {fmt}: Evolution Rate 0 (no chemistry): only a note can change the field")
            inject = project(f"inject-{fmt}", fmt, pattern="chord", evolution=0.0)
            capture = drive(
                inject, "advanced", *opening, *editor, f"grab:{EDITOR_CHILD}={s('20-field-at-rest')}", "wait:1", f"grab:{EDITOR_CHILD}={s('20b-field-at-rest-a-second-later')}",
                f"origin:{MAIN}", f"click:{PLAY}", "wait:1.5", f"grab:{EDITOR_CHILD}={s('21-field-while-the-chord-sounds')}", f"click:{STOP}", "wait:2",
                f"grab:{EDITOR_CHILD}={s('22-field-after-the-chord')}", "wait:1", f"grab:{EDITOR_CHILD}={s('22b-field-after-the-chord-a-second-later')}", "kill",
            )  # fmt: skip
            n, _ = changed(s("20-field-at-rest"), s("20b-field-at-rest-a-second-later"), EDITOR_FIELD)
            check("with Evolution Rate 0 the field view is still before any note", n == 0, f"{n} pixels changed in a second")
            n, box = changed(s("20-field-at-rest"), s("22-field-after-the-chord"), EDITOR_FIELD)
            check("after one chord the field view is another picture (three notes were injected)", n > 300, f"{n} pixels changed, inside x {box[0]}..{box[1]}, y {box[2]}..{box[3]} of the view" if box else f"{n} pixels changed")
            n, _ = changed(s("22-field-after-the-chord"), s("22b-field-after-the-chord-a-second-later"), EDITOR_FIELD)
            check("and it stays that picture: the field keeps what the notes did after they ended", n == 0, f"{n} pixels changed in a second")
            sound(capture, "the chord on the resting field")

        if "pedal" in steps:
            print(f"\n== 6a. {fmt}: sustain pedal from the host's pattern (a host finding, measured in the audio)")
            capture = drive(project(f"pedal-{fmt}", fmt, pattern="pedal", anchor=1.0), "advanced", *opening, f"click:{PLAY}", "wait:5", f"click:{STOP}", "wait:2", "kill")
            bursts = capture.bursts()
            length = bursts[0][1] - bursts[0][0] if bursts else 0.0
            # the key is down for 0.5 s and the release is RELEASE_S; the pedal is down from 0.25 s to 3 s
            without, held = 0.5 + RELEASE_S, 3.0 + RELEASE_S
            check("the pedal measurement is one of the two possible outcomes", abs(length - without) < 0.2 or abs(length - held) < 0.2, f"the note sounds for {length:.2f} s; {without:.1f} s without the pedal, {held:.1f} s with it")
            print(f"  FINDING: {fmt}: the host's CC64 {'reaches the plugin (the note is held until the pedal comes up)' if abs(length - held) < 0.2 else 'does NOT reach the plugin (the note ends with its key)'}")

        if "bend" in steps:
            print(f"\n== 6b. {fmt}: pitch bend from the host's pattern (a host finding, measured in the audio)")
            capture = drive(project(f"bend-{fmt}", fmt, pattern="bend", anchor=1.0), "advanced", *opening, f"click:{PLAY}", "wait:5", f"click:{STOP}", "wait:2", "kill")
            bursts = capture.bursts()
            if bursts and bursts[0][1] - bursts[0][0] > 3.4:
                start = bursts[0][0]
                before, after = capture.tone(start + 0.6, start + 1.6, 400, 540), capture.tone(start + 2.4, start + 3.3, 400, 540)
                cents = 1200.0 * math.log2(after / before)
                check("the bend measurement is valid: A4 before the bend", abs(before - 440.0) <= 2.0, f"{before:.0f} Hz before, {after:.0f} Hz after")
                print(f"  FINDING: {fmt}: the host's pitch bend {'reaches the plugin' if abs(cents) > 50 else 'does NOT reach the plugin'}: {cents:+.0f} cents after the wheel went to its top (the plugin's range is 2 semitones)")
            else:
                check("the bend measurement is valid: a note of 3.5 s was found", False, f"sounding stretches {bursts}")

        if "auto" in steps:
            print(f"\n== 7. {fmt}: host automation of Output (0 dB falling to -30 dB over 3 s of the pattern)")
            auto = project(f"auto-{fmt}", fmt, pattern="note", automation=((0, 0.0), (2880, -30.0), (3840, -30.0)), anchor=1.0, output_db=0.0)
            capture = drive(
                auto, "advanced", *opening, *editor, f"grab:{EDITOR_CHILD}={s('30-editor-before-automation')}", f"origin:{MAIN}", f"click:{PLAY}", "wait:1",
                f"grab:{EDITOR_CHILD}={s('31-editor-automation-early')}", "wait:1.7", f"grab:{EDITOR_CHILD}={s('32-editor-automation-late')}", "wait:2", f"click:{STOP}", "wait:2", "kill",
            )  # fmt: skip
            bursts = capture.bursts(threshold=1e-5)
            if bursts and bursts[0][1] - bursts[0][0] > 3.0:
                start = bursts[0][0]
                early, late = capture.rms(start + 0.5, start + 0.7), capture.rms(start + 2.5, start + 2.7)
                # the curve is linear in decibels: -6 dB at 0.6 s, -26 dB at 2.6 s
                check("the level of a held note follows the curve", -24.0 < db(late / early) < -16.0, f"{db(early):.1f} dBFS at 0.6 s, {db(late):.1f} dBFS at 2.6 s: {db(late / early):+.1f} dB, the curve says -20 dB")
            else:
                check("the level of a held note follows the curve", False, f"no note of 3.5 s in the audio: {bursts}")
            # Not a check of the plugin: with VST3 the host has to tell the edit controller (setParamNormalized)
            # what it sends to the processor; with CLAP the plugin sees the events itself.
            follows = differ(s("31-editor-automation-early"), s("32-editor-automation-late"), EDITOR_OUTPUT_VALUE)
            print(f"  FINDING: {fmt}: while the automation plays, the editor's Output control {'moves with it' if follows else 'does NOT move (its meters do: read the screenshots)'}")

        if "chain" in steps and effects:
            names = " → ".join(e["name"] for e in effects)
            print(f"\n== 8. {fmt}: Morphogenesis → {names} as inserts of its mixer strip")
            routed = project(f"routed-{fmt}", fmt, inserts=effects, pattern="chord")
            capture = drive(
                routed, "mixer", *opening, f"grab:{MAIN}={s('40-chain-idle')}", f"click:{PLAY}", "wait:1.6",
                f"grab:{MAIN}={s('41-chain-playing')}", f"click:{STOP}", "wait:6", "kill",
            )  # fmt: skip
            for label, box in ((f"insert strip (after {names})", MIXER_INSERT), ("master strip", MIXER_MASTER)):
                idle, playing = meter_pixels(s("40-chain-idle"), box), meter_pixels(s("41-chain-playing"), box)
                check(f"{label}: dark when idle, level while playing", idle == 0 and playing > 40, f"{idle} -> {playing} lit pixels")
            bursts = capture.bursts()
            peak = capture.peak()
            check("the chain's output holds sound, below full scale", bool(bursts) and 0.01 < peak <= 1.0, f"peak {peak:.3f} ({db(peak):.1f} dBFS)" + (f", sounding {bursts[0][0]:.2f}-{bursts[-1][1]:.2f} s of {capture.seconds:.2f} s" if bursts else ""))

        if "lostedit" in steps:
            print(f"\n== 9. {fmt}: one click in the editor (Reseed: Seed {STATE['params']['seed']} becomes {STATE['params']['seed'] + 1}), two seconds, File › Save: is the click in the saved project? {args.trials} times (a host finding)")
            outcomes = []
            for trial in range(args.trials):
                clicked = project(f"click-{fmt}-{trial:02d}", fmt, pattern="chord")
                drive(clicked, "advanced", *opening, *editor, "wait:0.5", f"click:{EDITOR_RESEED}", *away, "wait:2", f"origin:{MAIN}", *save(clicked), "kill")
                revision, states = saved(clicked)
                seeds = sorted({seed for _, seed, _, _ in states.values()})
                outcomes.append((revision, seeds))
                print(f"  trial {trial + 1}: saved revision {revision}, seed {seeds}")
            valid = all(seeds in ([STATE["params"]["seed"]], [STATE["params"]["seed"] + 1]) for _, seeds in outcomes)
            check("every trial saved the old seed or the new one", valid)
            lost = sum(1 for _, seeds in outcomes if seeds == [STATE["params"]["seed"]])
            print(f"  FINDING: {fmt}: the click was missing from the saved project in {lost} of {len(outcomes)} trials")

    print("\ntally (ok / failed): " + ", ".join(f"{k} {v[0]}/{v[1]}" for k, v in tally.items()))
    if disturbances:
        # The desktop has one pointer, and someone else moved it while this ran: clicks may have
        # landed anywhere. Neither a pass nor a finding about the plugin.
        print(f"\nDISTURBED: the pointer was moved by another source {len(disturbances)} time(s); {len(failures)} failed checks. Repeat the run.")
        return 3
    print(f"\n{'PASSED' if not failures else 'FAILED'}: {len(failures)} failed checks")
    for f in failures:
        print("  failed:", f)
    return 1 if failures else 0


if __name__ == "__main__":
    sys.exit(main())
