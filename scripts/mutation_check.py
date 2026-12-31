#!/usr/bin/env python3
"""Mutation check: remove one behaviour at a time and confirm its test fails.

Each entry breaks a single place in production code (Rust, a release script or a workflow), runs
the test targets that are supposed to guard it, expects one of their tests to FAIL, and puts the
file back. A mutation whose guard still passes is reported as SURVIVED (a gap, or an equivalent
mutant: the report says which once it has been analysed). A mutant that does not compile is
INVALID: a compile error is not a detection.

    python3 scripts/mutation_check.py --check                  # every pattern occurs exactly once; nothing is run
    python3 scripts/mutation_check.py [--work DIR] [--offline] [--scope core,py] [--only NAME,NAME]
    python3 scripts/mutation_check.py --jobs 6 --out docs/verification/mutation.md      # the full run, six private copies
    python3 scripts/mutation_check.py --shard K/N --work DIR --rows F                   # every N-th mutation; results to F
    python3 scripts/mutation_check.py --merge F... --out M                              # one report from the shards' results

**The tree this script lives in is never mutated.** Before anything runs, the files of the
repository (tracked, and untracked but not ignored) are copied to `<work>/tree`; the mutations are
applied there, and cargo builds into `<work>/target`. `--work` defaults to `target/mutation` of
this repository. A later run refreshes the copy file by file (only files whose bytes differ are
rewritten, so the build cache of the copy stays valid), which also repairs a copy that a killed
run left mutated. Several copies (`--shard`, `--jobs`) can run at the same time; each has its own
`target/`.

Before a mutation is applied, its guard is run once on the unmutated copy and must pass: a test
that fails anyway would otherwise count as a detection. A guard whose test target does not exist
is NOT RUN, never a pass. A pattern that does not occur exactly once is an error of this list
(exit 2), not a survivor: nothing is run until it is fixed.

With `--widen` (the default for mutants of the core) a mutant that survives its own guard is run
once more against every test target of the core, so the report can tell a mutant that another
suite happens to catch from one that nothing catches.

Exit 0: every mutation was killed by its guard. Exit 1: survivors, invalid mutants or guards that
were not run. Exit 2: the list or the command line is wrong.
"""
import hashlib
import json
import os
import re
import shutil
import signal
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent

# Package and directory of each guard prefix. A guard is "<prefix>/<test target>", "<prefix>/lib"
# (the unit tests of the package) or "py/<unittest class of scripts/test_release_scripts.py>".
PACKAGES = {
    "core": ("morphogenesis-core", "crates/core"),
    "editor": ("morphogenesis-editor", "crates/editor"),
    "clap": ("morphogenesis-clap", "crates/clap"),
    "vst3": ("morphogenesis-vst3", "crates/vst3"),
}

M01 = ["core/mor01_field"]
M02 = ["core/mor02_interaction"]
M03 = ["core/mor03_sonification"]
M04 = ["core/mor04_audio"]
M05T = ["core/mor05_timeline"]
M05V = ["core/mor05_voices"]
M06 = ["core/mor06_realtime"]
M07 = ["core/mor07_state"]
M11 = ["core/mor11_factory"]
M13 = ["core/mor13_motion"]
M14 = ["core/mor14_world"]
LIB = ["core/lib"]

INTERIOR = "let (a, b) = cell(k, uc[x], (uc[x - 1] + uc[x + 1]) + (ut[x] + ub[x]), vc[x], (vc[x - 1] + vc[x + 1]) + (vt[x] + vb[x]));"
STEP_LOOP = (
    "            if self.field.apply_pending() {\n"
    "                self.field_dirty = true;\n"
    "            }\n"
    "            for _ in 0..self.clock.take_steps(rate) {\n"
    "                if self.field.step(&chemistry).is_err() {\n"
    "                    break;\n"
    "                }\n"
    "                steps += 1;\n"
    "            }\n"
)
STEPS_THEN_INJECTION = (
    "            for _ in 0..self.clock.take_steps(rate) {\n"
    "                if self.field.step(&chemistry).is_err() {\n"
    "                    break;\n"
    "                }\n"
    "                steps += 1;\n"
    "            }\n"
    "            if self.field.apply_pending() {\n"
    "                self.field_dirty = true;\n"
    "            }\n"
)
TABLE_RAMP = "((l0 + g * (l1 - l0)) * b.taper, (r0 + g * (r1 - r0)) * b.taper, b.taper)"
ANCHOR_BLEND = "((1.0 - c.anchor) * field_l + c.anchor * sine, (1.0 - c.anchor) * field_r + c.anchor * sine)"
NOTE_OFF_CALL = "self.bank.note_off(origin, &addr, n, self.smooth[P::Sustain.index()]);"
KEY_UP_RELEASE = (
    "        if h.voice != NO_VOICE {\n"
    "            self.release_voice(h.voice as usize, release_samples, sustain);\n"
    "        }\n"
    "        self.ledger_remove(index);\n"
    "        true"
)
CI_TEST_LINUX = "          xvfb-run -a cargo test --workspace --locked --no-fail-fast 2>&1 | tee test.log\n        env:\n          MOR_REQUIRE_DISPLAY: \"1\"\n"
CI_TEST_WINDOWS = "          cargo test --workspace --locked --no-fail-fast 2>&1 | tee test.log\n        env:\n          MOR_REQUIRE_DISPLAY: \"1\"\n          GALLIUM_DRIVER: llvmpipe\n"

# (name, what is removed, file, exact old text, mutated text, guards)
MUTATIONS = [
    # ---- MOR-01: the Gray–Scott substep (TDD §3.2) -----------------------------------------------
    ("diffusion-in-place-u", "diffusion of u reads the left neighbour it has just written: an in-place Gauss–Seidel sweep (MOR-01)",
     "crates/core/src/field/solver.rs", INTERIOR, INTERIOR.replace("(uc[x - 1] + uc[x + 1])", "(ou[x - 1] + uc[x + 1])"), M01),
    ("diffusion-in-place-v", "diffusion of v reads the left neighbour it has just written (MOR-01)",
     "crates/core/src/field/solver.rs", INTERIOR, INTERIOR.replace("(vc[x - 1] + vc[x + 1])", "(ov[x - 1] + vc[x + 1])"), M01),
    ("stencil-row-twice", "the stencil of u takes the row above twice and never the row below (MOR-01)",
     "crates/core/src/field/solver.rs", INTERIOR, INTERIOR.replace("(ut[x] + ub[x])", "(ut[x] + ut[x])"), M01),
    ("stencil-centre-weight", "the centre weight of the u stencil is 1 − 2αu: the weights do not sum to 1 (MOR-01)",
     "crates/core/src/field/solver.rs", "cu: 1.0 - 4.0 * au,", "cu: 1.0 - 2.0 * au,", M01),
    ("wrap-x-low", "the left edge does not wrap: column 0 reads itself instead of column 63 (MOR-01)",
     "crates/core/src/field/solver.rs", "let (l, r) = ((x + mask) & mask, (x + 1) & mask);", "let (l, r) = (x.saturating_sub(1), (x + 1) & mask);", M01),
    ("wrap-x-high", "the right edge does not wrap: column 63 reads itself instead of column 0 (MOR-01)",
     "crates/core/src/field/solver.rs", "let (l, r) = ((x + mask) & mask, (x + 1) & mask);", "let (l, r) = ((x + mask) & mask, (x + 1).min(mask));", M01),
    ("wrap-y-low", "the top edge does not wrap: row 0 reads itself instead of row 63 (MOR-01)",
     "crates/core/src/field/solver.rs", "let (row, up, down) = (y * n, ((y + mask) & mask) * n, ((y + 1) & mask) * n);",
     "let (row, up, down) = (y * n, y.saturating_sub(1) * n, ((y + 1) & mask) * n);", M01),
    ("wrap-y-high", "the bottom edge does not wrap: row 63 reads itself instead of row 0 (MOR-01)",
     "crates/core/src/field/solver.rs", "let (row, up, down) = (y * n, ((y + mask) & mask) * n, ((y + 1) & mask) * n);",
     "let (row, up, down) = (y * n, ((y + mask) & mask) * n, (y + 1).min(mask) * n);", M01),
    ("diffusion-ratio-ignored", "v diffuses as fast as u: the Diffusion Ratio does nothing (MOR-01)",
     "crates/core/src/field/solver.rs", "Chemistry { feed, kill, du, dv: du * ratio }", "Chemistry { feed, kill, du, dv: du }", M01 + M02),
    ("diffusion-swapped", "u diffuses with Dv and v with Du (MOR-01)",
     "crates/core/src/field/solver.rs", "let (au, av) = (c.du * dt, c.dv * dt);", "let (au, av) = (c.dv * dt, c.du * dt);", M01),
    ("feed-kill-reversed", "the solver is given Kill as its feed and Feed as its kill (MOR-01)",
     "crates/core/src/field/solver.rs", "Chemistry { feed, kill, du, dv: du * ratio }", "Chemistry { feed: kill, kill: feed, du, dv: du * ratio }", M01 + M02),
    ("feed-kill-reversed-engine", "the engine hands the Kill parameter to the solver as feed and Feed as kill (MOR-01, MOR-02)",
     "crates/core/src/engine.rs", "m.swung(motion::FEED, self.smooth[P::Feed.index()],", "m.swung(motion::FEED, self.smooth[P::Kill.index()],",
     M01 + M02 + M05T),
    ("feed-uses-kill", "the replenishment of u decays with k instead of F (MOR-01)",
     "crates/core/src/field/solver.rs", "let a = (-c.feed * dt).exp();", "let a = (-c.kill * dt).exp();", M01),
    ("removal-without-feed", "v is removed at rate k instead of F + k (MOR-01)",
     "crates/core/src/field/solver.rs", "b: (-(c.feed + c.kill) * dt).exp(),", "b: (-c.kill * dt).exp(),", M01),
    ("feed-missing", "u is never replenished: the (1 − a) term of the feed is gone (MOR-01)",
     "crates/core/src/field/solver.rs", "(k.one_minus_a + k.a * ur, if vk < V_FLOOR { 0.0 } else { vk })", "(k.a * ur, if vk < V_FLOOR { 0.0 } else { vk })", M01),
    ("transfer-omitted", "the reaction transfer u → v is omitted (MOR-01)",
     "crates/core/src/field/solver.rs", "let ur = u / (1.0 + q);", "let ur = u;", M01),
    ("transfer-explicit", "the reaction is an explicit Euler step u − u·q, which can go negative, instead of the positivity-preserving u/(1 + q) (MOR-01)",
     "crates/core/src/field/solver.rs", "let ur = u / (1.0 + q);", "let ur = u - u * q;", M01),
    ("transfer-loses-mass", "half of what leaves u in the reaction never arrives in v (MOR-01)",
     "crates/core/src/field/solver.rs", "let vr = v + d;", "let vr = v + 0.5 * d;", M01),
    ("reaction-order", "the reaction rate is dt·V instead of dt·V² (MOR-01)",
     "crates/core/src/field/solver.rs", "let q = k.dt * v * v;", "let q = k.dt * v;", M01),
    ("time-step", "the fixed time step is 0.25 instead of 0.5 (MOR-01)",
     "crates/core/src/field/mod.rs", "pub const DT: f64 = 0.5;", "pub const DT: f64 = 0.25;", M01),
    ("underflow-floor", "an extinct product decays through the subnormal range instead of reaching exactly zero (MOR-01, MOR-06)",
     "crates/core/src/field/solver.rs", "(k.one_minus_a + k.a * ur, if vk < V_FLOOR { 0.0 } else { vk })", "(k.one_minus_a + k.a * ur, vk)", M01 + M06),
    # ---- MOR-01: the envelope check and the fault latch ------------------------------------------
    ("check-mass", "the mass bound of a candidate is not checked (MOR-01)",
     "crates/core/src/field/solver.rs", "    if mass > MASS_MAX || s.v_max > MASS_MAX {", "    if false && (mass > MASS_MAX || s.v_max > MASS_MAX) {", M01),
    ("check-negative", "a candidate with a negative concentration is admitted (MOR-01)",
     "crates/core/src/field/solver.rs", "    if s.u_min < 0.0 || s.v_min < 0.0 {", "    if false && (s.u_min < 0.0 || s.v_min < 0.0) {", M01),
    ("check-u-above-one", "a candidate with u above 1 is admitted (MOR-01)",
     "crates/core/src/field/solver.rs", "    if s.u_max > U_MAX {", "    if false && s.u_max > U_MAX {", M01),
    ("check-non-finite", "a candidate holding a NaN or an infinity is admitted (MOR-01)",
     "crates/core/src/field/solver.rs", "    if !mass.is_finite() {", "    if false && !mass.is_finite() {", M01),
    ("fault-commits-candidate", "a refused candidate is committed all the same: the last good field is lost (MOR-01)",
     "crates/core/src/field/mod.rs", "            Err(violation) => {\n                self.fault = Some(violation);",
     "            Err(violation) => {\n                std::mem::swap(&mut self.v, &mut self.v_next);\n                self.fault = Some(violation);", M01),
    ("fault-not-latched", "a refused candidate does not pause the field (MOR-01)",
     "crates/core/src/field/mod.rs", "            Err(violation) => {\n                self.fault = Some(violation);", "            Err(violation) => {", M01),
    ("fault-uncounted", "a refused candidate is not counted (MOR-01)",
     "crates/core/src/field/mod.rs", "                self.faults = self.faults.saturating_add(1);\n                self.pending.discard();", "                self.pending.discard();", M01),
    ("fault-keeps-pending", "a refused candidate leaves the pending injection in place (MOR-01, MOR-02)",
     "crates/core/src/field/mod.rs", "                self.faults = self.faults.saturating_add(1);\n                self.pending.discard();",
     "                self.faults = self.faults.saturating_add(1);", M01 + M02),
    ("reseed-keeps-fault", "a reseed does not clear the fault latch: the field stays paused (MOR-01)",
     "crates/core/src/field/mod.rs", "        self.seed = seed;\n        self.fault = None;\n", "        self.seed = seed;\n", M01 + M02),
    ("reseed-keeps-model-time", "a reseed does not start the model time over (MOR-01)",
     "crates/core/src/field/mod.rs", "        self.fault = None;\n        self.steps = 0;\n", "        self.fault = None;\n", M01 + M02),
    ("static-field", "a substep counts model time but never commits its candidate: a field that only pretends to evolve (MOR-01)",
     "crates/core/src/field/mod.rs",
     "                std::mem::swap(&mut self.u, &mut self.u_next);\n                std::mem::swap(&mut self.v, &mut self.v_next);\n                self.steps += 1;",
     "                self.steps += 1;", M01),
    ("static-field-engine", "the engine never runs a substep: the field under the notes is a still picture (MOR-01, MOR-02)",
     "crates/core/src/engine.rs", "for _ in 0..self.clock.take_steps(rate) {", "for _ in 0..self.clock.take_steps(rate).min(0) {", M02 + M04 + M05T),
    # ---- MOR-01: the seeded initial field (TDD §3.3) ---------------------------------------------
    ("seed-ignored", "the initial field does not depend on the Seed (MOR-01)",
     "crates/core/src/field/seed.rs", "let h = |k: u64| unit(splitmix64(seed as u64, 3 * i as u64 + k));",
     "let h = |k: u64| unit(splitmix64(2026, 3 * i as u64 + k));", M01),
    ("seed-mixer", "the seed mixer is not SplitMix64 (MOR-01)",
     "crates/core/src/field/seed.rs", "    z = (z ^ (z >> 30)).wrapping_mul(MIX1);", "    z = (z ^ (z >> 31)).wrapping_mul(MIX1);", LIB + M01),
    ("seed-low-bits", "the hash is normalized from its low 53 bits instead of its high 53 (MOR-01)",
     "crates/core/src/field/seed.rs", "(hash >> 11) as f64 * (1.0 / 9_007_199_254_740_992.0)",
     "(hash & ((1u64 << 53) - 1)) as f64 * (1.0 / 9_007_199_254_740_992.0)", LIB + M01),
    ("seed-no-jitter", "the six patches sit on the bare lattice: no jitter (MOR-01)",
     "crates/core/src/field/seed.rs", "pub const JITTER: f64 = 3.0;", "pub const JITTER: f64 = 0.0;", M01),
    ("seed-radius-hash", "a patch takes its radius from the hash of its y jitter (MOR-01)",
     "crates/core/src/field/seed.rs", "radius: RADIUS_MIN + (RADIUS_MAX - RADIUS_MIN) * h(2),", "radius: RADIUS_MIN + (RADIUS_MAX - RADIUS_MIN) * h(1),", M01),
    ("seed-mass", "the initial field adds product without removing reactant: its mass is not N² (MOR-01)",
     "crates/core/src/field/seed.rs", "        u[i] = 1.0 - 0.5 * w[i];", "        u[i] = 1.0;", M01),
    ("seed-flat-patches", "the initial patches are flat discs instead of raised cosines (MOR-01)",
     "crates/core/src/field/seed.rs", "let weight = 0.5 * (1.0 + cos_turns(0.5 * d / p.radius));", "let weight = 1.0;", M01),
    ("seed-change-ignored", "a new Seed restarts the field from the old seed (MOR-02)",
     "crates/core/src/engine.rs", "            self.field.reseed(self.values.seed());", "            self.field.reseed(self.field.seed());", M02 + M05T),
    ("seed-change-no-restart", "a new Seed does not restart the field at all (MOR-02)",
     "crates/core/src/engine.rs", "                self.field.discard_pending();\n                self.reinit = true;\n            }\n            P::Freeze",
     "                self.field.discard_pending();\n            }\n            P::Freeze", M02 + M05T),
    ("seed-change-keeps-pending", "notes played before a Seed change still disturb the new field (MOR-02)",
     "crates/core/src/engine.rs", "            P::Seed => {\n                self.field.discard_pending();\n", "            P::Seed => {\n", M02 + M05T),
    ("reseed-keeps-credit", "a reseed keeps the fractional step credit of the old field (MOR-02, MOR-05)",
     "crates/core/src/engine.rs", "            self.motion.restart(self.values.seed());\n            self.clock.clear_credit();\n",
     "            self.motion.restart(self.values.seed());\n", M02 + M05T),
    ("restore-keeps-field", "a state load with the same seed keeps the field it found: a state is no longer a recipe (MOR-02, MOR-07)",
     "crates/core/src/engine.rs", "        self.field.discard_pending();\n        self.reinit = true;\n        self.world.select(", "        self.field.discard_pending();\n        self.world.select(", M02),
    ("restore-keeps-pending", "notes played before a state load still disturb the loaded field (MOR-02)",
     "crates/core/src/engine.rs", "        self.field.discard_pending();\n        self.reinit = true;\n        self.world.select(", "        self.reinit = true;\n        self.world.select(", M02),
    ("reset-keeps-clock", "a host reset keeps the tick phase and the step credit (MOR-02, MOR-05)",
     "crates/core/src/engine.rs", "        self.world_channel = 0;\n        self.clock.reset();\n", "        self.world_channel = 0;\n", M02 + M05V),
    # ---- ADR 0006: motion ------------------------------------------------------------------------
    ("motion-clock-stopped", "the motion clock does not advance: every preset stands still again (ADR 0006)",
     "crates/core/src/motion.rs", "        let step = rate / TICK_HZ as f64;", "        let step = 0.0 * rate / TICK_HZ as f64;", M13 + M11),
    ("motion-one-ratio", "every destination moves at the Motion Rate itself: the motion repeats (ADR 0006)",
     "crates/core/src/motion.rs", "let p = self.phase[j] + step * RATIOS[j] * gain;", "let p = self.phase[j] + step * gain;", M13),
    ("motion-ignores-seed", "the motion phases start the same for every seed (ADR 0006)",
     "crates/core/src/motion.rs", "seed::motion_phase(seed, j)", "seed::motion_phase(0, j)", M13),
    ("motion-survives-reseed", "a Seed change restarts the field but not the motion clock (ADR 0006)",
     "crates/core/src/engine.rs", "            self.field.reseed(self.values.seed());\n            self.motion.restart(self.values.seed());\n",
     "            self.field.reseed(self.values.seed());\n", M13),
    ("motion-survives-reset", "a host reset restarts the field but not the motion clock (ADR 0006)",
     "crates/core/src/engine.rs", "        self.field.reset(self.values.seed());\n        self.motion.restart(self.values.seed());\n",
     "        self.field.reset(self.values.seed());\n", M13),
    ("drift-unclamped", "a drifted Feed, Kill or Diffusion can leave the range the solver was verified on (ADR 0006)",
     "crates/core/src/motion.rs", "        if v < min {\n            min\n        } else if v > max {\n            max\n        } else {\n            v\n        }",
     "        let _ = (min, max);\n        v", M13),
    ("drift-feed-ignored", "Feed Drift does not reach the solver (ADR 0006)",
     "crates/core/src/engine.rs",
     "m.swung(motion::FEED, self.smooth[P::Feed.index()], motion::FEED_SWING, self.smooth[P::DriftFeed.index()], feed.min, feed.max),",
     "m.swung(motion::FEED, self.smooth[P::Feed.index()], 0.0, self.smooth[P::DriftFeed.index()], feed.min, feed.max),", M13),
    ("path-circle-turned", "Path Spin rotates the circle too: the waveform's phase turns and the note is detuned (ADR 0006)",
     "crates/core/src/readout/scan.rs", "        if path == ScanPath::Circle {\n            p\n        } else {", "        if false {\n            p\n        } else {", M13),
    ("path-morph-ignored", "Path Morph does not bend the path (ADR 0006)",
     "crates/core/src/readout/scan.rs", "(a.0 + self.morph * (b.0 - a.0), a.1 + self.morph * (b.1 - a.1))", "(a.0, a.1)", M13),
    ("probe-not-centred", "the second probe's mean is not removed before it bends the first one's reading (ADR 0006)",
     "crates/core/src/readout/scan.rs", "depth * (scratch[m] - b_mean));", "depth * scratch[m]);", M13),
    ("probe-same-place", "the second probe reads at the first probe's centre (ADR 0006)",
     "crates/core/src/readout/scan.rs", "let s = bilinear(q, bx + r * p.0, by + r * p.1);", "let s = bilinear(q, cx + r * p.0, cy + r * p.1);", M13),
    ("lobe-unnormalized", "the directional reading is not scaled by 1/mean(cos^64): focusing loses level (ADR 0006)",
     "crates/core/src/readout/spectrum.rs", "let scale = LOBE_GAIN / (CELLS as f64 * CELLS as f64);", "let scale = 1.0 / (CELLS as f64 * CELLS as f64);", M13),
    ("lobe-wide", "the directional lobe is cos^8: wide enough to average the anisotropy away (ADR 0006)",
     "crates/core/src/readout/spectrum.rs", "            for _ in 0..5 {\n                w *= w;", "            for _ in 0..2 {\n                w *= w;", M13),
    ("focus-ignored", "Spectral Focus is ignored: the spectrum is the radial average whatever the angle (ADR 0006)",
     "crates/core/src/readout/spectrum.rs", "let p = if focus == 0.0 { radial } else { (1.0 - focus) * radial + focus * lobe[n] };", "let p = radial + 0.0 * (focus + lobe[n]);", M13 + M11),
    ("pulse-at-the-key", "every pulse of a held note lands on the key's own place (ADR 0006)",
     "crates/core/src/engine.rs", "field.inject_at(cx + reach * c, cy + reach * s, velocity, amount, radius, tick);", "field.inject_at(cx + 0.0 * reach * c, cy + 0.0 * reach * s, velocity, amount, radius, tick);", M13),
    ("pulse-after-release", "a released note keeps disturbing the field (ADR 0006)",
     "crates/core/src/voice.rs", "            if v.is_idle() || v.env.stage() == Stage::Release {\n                continue;", "            if v.is_idle() {\n                continue;", M13),
    ("pulse-while-frozen", "a held note's pulses are queued while the field is frozen (ADR 0006)",
     "crates/core/src/engine.rs", "                if open {\n                    let (cx, cy)", "                if true {\n                    let (cx, cy)", M13),
    ("state-v1-takes-new-keys", "a version 1 document may carry the motion parameters (ADR 0006, MOR-07)",
     "crates/core/src/state.rs", "        Some(J::Int(v)) if *v == 1.0 => V1_PARAMS,", "        Some(J::Int(v)) if *v == 1.0 => PARAM_COUNT,", M07),
    ("state-missing-defaulted", "a version 2 document may leave parameters out: they are defaulted (ADR 0006, MOR-07)",
     "crates/core/src/state.rs", "            if d.id.index() >= count {", "            if true {", M07),
    # ---- ADR 0009: the World engine and its hook in the instrument -------------------------------
    ("world-not-struck", "an admitted note-on does not strike the world: nothing plucks the body or kicks the medium (ADR 0009)",
     "crates/core/src/engine.rs", "                        if self.world.kind() != 0 {\n                            self.world_channel",
     "                        if false {\n                            self.world_channel", M14),
    ("world-not-heard", "the world's sample does not replace the voices': the classic engine keeps sounding (ADR 0009)",
     "crates/core/src/engine.rs", "        if self.world.kind() != 0 {\n            return self.world_frame();\n        }",
     "        if false {\n            return self.world_frame();\n        }", M14),
    ("world-freeze-ignored", "Freeze does not stop the medium (ADR 0009)",
     "crates/core/src/engine.rs", "let (l, r) = self.world.tick(held, sounding, self.values.frozen(), self.bend_ratio[self.world_channel]);",
     "let (l, r) = self.world.tick(held, sounding, false, self.bend_ratio[self.world_channel]);", M14),
    ("world-kick-while-frozen", "a note kicks a frozen medium: the kick waits and goes off when Freeze ends (ADR 0009)",
     "crates/core/src/engine.rs", "self.world.strike(key, velocity, key_hz(key as f64), !self.values.frozen());",
     "self.world.strike(key, velocity, key_hz(key as f64), true);", M14),
    ("world-bend-of-channel-0", "the body is bent by channel 0's wheel, whatever channel the note is on (ADR 0009)",
     "crates/core/src/engine.rs", "let (l, r) = self.world.tick(held, sounding, self.values.frozen(), self.bend_ratio[self.world_channel]);",
     "let (l, r) = self.world.tick(held, sounding, self.values.frozen(), self.bend_ratio[0]);", M14),
    ("world-rings-through-the-release", "the body rings its full time until the release has ended, not until the key goes up (ADR 0009)",
     "crates/core/src/engine.rs", "        let held = sounding && self.bank.any_down();", "        let held = sounding;", M14),
    ("world-always-sounding", "the world is told a note is down for ever: the body never rings out (ADR 0009)",
     "crates/core/src/engine.rs", "        let sounding = self.bank.is_sounding();\n        if sounding {\n            let controls = self.controls();\n            let _ = self.bank.tick",
     "        let sounding = true;\n        if sounding {\n            let controls = self.controls();\n            let _ = self.bank.tick", M14),
    ("world-idle-while-running", "the engine reports idle while a world's medium runs: a host may stop processing, and the medium with it (ADR 0009)",
     "crates/core/src/engine.rs", "            && !(self.world.kind() != 0 && (!self.values.frozen() || self.world.ringing()))\n", "", M14),
    ("world-load-keeps-the-medium", "a state load of the same world does not start it anew: what the medium had become stays (ADR 0009)",
     "crates/core/src/engine.rs", "        self.reinit = true;\n        self.world.select(self.values.world(), self.values.seed());",
     "        self.reinit = true;\n        if self.world.kind() != self.values.world() {\n            self.world.select(self.values.world(), self.values.seed());\n        }", M14),
    ("world-reset-keeps-the-medium", "a host reset leaves medium and body as they were (ADR 0009)",
     "crates/core/src/engine.rs", "        self.world.select(self.values.world(), self.values.seed());\n        self.world_channel = 0;", "        self.world_channel = 0;", M14),
    ("world-seed-ignored", "a new Seed does not start the world anew (ADR 0009)",
     "crates/core/src/engine.rs", "                P::Seed => self.world.reseed(self.values.seed()),", "                P::Seed => {}", M14),
    ("world-panic-keeps-ringing", "the panic button leaves the body ringing (ADR 0009)",
     "crates/core/src/engine.rs", "        self.bank.panic();\n        self.world.hush();\n        for c in 0..CHANNELS {", "        self.bank.panic();\n        for c in 0..CHANNELS {", M14),
    ("world-choke-keeps-ringing", "an all-sound-off or a choke that leaves no voice leaves the body ringing (ADR 0009)",
     "crates/core/src/engine.rs", "        if self.bank.active_voices() == 0 {\n            self.world.hush();", "        if false {\n            self.world.hush();", M14),
    ("world-picture-is-the-field", "the published frame holds the chemical field while a world plays: the editor would draw what is not heard (ADR 0009)",
     "crates/core/src/engine.rs", "        if self.world.kind() != 0 {\n            // A world plays: the picture is its medium (ADR 0009).", "        if false {\n            // A world plays: the picture is its medium (ADR 0009).", M14),
    ("world-kick-uncapped", "kicks pile up on one place without a cap: the medium leaves the range where its step is stable (ADR 0009)",
     "crates/core/src/world.rs", "bump(x, y, cx, cy, radius)).min(KICK_CEILING);", "bump(x, y, cx, cy, radius));", M14),
    ("world-retune-pumps", "a new note retunes the body without scaling it: every step up multiplies what it holds (ADR 0009)",
     "crates/core/src/world.rs", "        if !self.moved || hz <= old {\n            return;\n        }", "        if hz.is_finite() {\n            return;\n        }", LIB),
    ("world-body-uncapped", "the body is not held under its ceiling: whatever pumps it runs away (ADR 0009)",
     "crates/core/src/world.rs", "            if peak > ceiling {\n                let scale = ceiling / peak;", "            if false {\n                let scale = ceiling / peak;", LIB),
    ("world-decays-into-subnormals", "a body under a held note is never set to rest: it rings down into subnormal numbers (ADR 0009)",
     "crates/core/src/world.rs", "            if peak < FLUSH {", "            if peak < 0.0 {", LIB),
    ("world-feedback-squares-subnormals", "the body's push on the medium squares displacements of any size: subnormal numbers in the medium's step (ADR 0009)",
     "crates/core/src/world.rs", "let x = if w.abs() < 1.0e-15 { 0.0 } else { w.clamp(-6.0, 6.0) };", "let x = w.clamp(-6.0, 6.0);", LIB),
    ("world-medium-one-step-a-sample", "a medium clocked by the key is stepped at most once per sample: above A2 it falls behind the key (ADR 0009)",
     "crates/core/src/world.rs", "const STEPS_PER_SAMPLE_MAX: f64 = 5.0;", "const STEPS_PER_SAMPLE_MAX: f64 = 1.0;", M14),
    ("world-residue-kept", "motion below the stillness threshold stays in the body when a note ends: the next note does not start from rest (ADR 0009)",
     "crates/core/src/world.rs", "            if self.moved {\n                self.hush();\n            }\n            return (0.0, 0.0);", "            return (0.0, 0.0);", LIB),
    ("world-frozen-clock-runs", "a frozen medium's clock keeps counting: a frozen, still world changes from sample to sample (ADR 0009)",
     "crates/core/src/world.rs", "        if !frozen {\n            self.credit += per_sample;\n        }", "        self.credit += per_sample;", M14),
    ("state-v2-takes-world", "a version 2 document may carry the World key it never had (ADR 0009, MOR-07)",
     "crates/core/src/state.rs", "pub const V2_PARAMS: usize = 40;", "pub const V2_PARAMS: usize = 41;", M07),
    ("state-v2-refused", "version 2 documents are not read any more: no session saved before ADR 0009 loads (MOR-07)",
     "crates/core/src/state.rs", "        Some(J::Int(v)) if *v == 2.0 => V2_PARAMS,\n", "", M07),
    # ---- MOR-02: what a note does to the field (TDD §4.1) ----------------------------------------
    ("injection-ignored", "a note-on does not disturb the field (MOR-02)",
     "crates/core/src/engine.rs", "                        if self.injection_open() {", "                        if false && self.injection_open() {", M02),
    ("injection-immediate", "the transfer is applied on the note's own sample instead of on the next field tick (MOR-02)",
     "crates/core/src/engine.rs",
     "self.field.inject(key, velocity, self.values.get(P::Injection), self.values.inject_radius(), self.ticks as u32);",
     "self.field.inject(key, velocity, self.values.get(P::Injection), self.values.inject_radius(), self.ticks as u32);\n                            self.field.apply_pending();",
     M02 + M05T),
    ("injection-after-steps", "the transfer is applied after the tick's substeps instead of before them (MOR-02)",
     "crates/core/src/engine.rs", STEP_LOOP, STEPS_THEN_INJECTION, M02),
    ("injection-needs-rate", "with Evolution Rate 0 the pending injection is never applied (MOR-02)",
     "crates/core/src/engine.rs", "            if self.field.apply_pending() {", "            if rate > 0.0 && self.field.apply_pending() {", M02),
    ("freeze-injects", "a note played while Freeze is on is queued for the field (MOR-02)",
     "crates/core/src/engine.rs", "!self.values.frozen() && (self.field.fault().is_none() || self.reinit)", "(self.field.fault().is_none() || self.reinit)", M02 + M05T),
    ("freeze-evolves", "Freeze does not stop the chemistry (MOR-02)",
     "crates/core/src/engine.rs", "        if self.values.frozen() {\n            // No chemistry", "        if false && self.values.frozen() {\n            // No chemistry", M02 + M05T),
    ("freeze-on-keeps-pending", "turning Freeze on does not forget the pending injection (MOR-02)",
     "crates/core/src/engine.rs", "            P::Freeze if v >= 0.5 => self.field.discard_pending(),", "            P::Freeze if v >= 0.5 => {}", M02 + M05T),
    ("freeze-drops-credit", "Freeze throws the fractional step credit away (MOR-02, TDD §3.4)",
     "crates/core/src/engine.rs", "            self.field.discard_pending();\n        } else if self.field.fault().is_some() {",
     "            self.field.discard_pending();\n            self.clock.clear_credit();\n        } else if self.field.fault().is_some() {", M02 + M05T),
    ("rejection-keeps-pending", "a rejected call leaves its predecessors' pending injection in place (MOR-02, MOR-05)",
     "crates/core/src/engine.rs", "        self.clear_bends();\n        self.field.discard_pending();\n    }\n\n    fn clear_bends", "        self.clear_bends();\n    }\n\n    fn clear_bends", M05T + M05V),
    ("key-place-x", "a key's place is not centred in its twelfth of the field (MOR-02)",
     "crates/core/src/field/injection.rs", "(N as f64 * ((key % 12) as f64 + 0.5) / 12.0,", "(N as f64 * ((key % 12) as f64) / 12.0,", M02),
    ("key-place-swapped", "pitch class and octave are swapped: the key's x is its octave (MOR-02)",
     "crates/core/src/field/injection.rs", "(N as f64 * ((key % 12) as f64 + 0.5) / 12.0, N as f64 * ((key / 12) as f64 + 0.5) / 11.0)",
     "(N as f64 * ((key / 12) as f64 + 0.5) / 11.0, N as f64 * ((key % 12) as f64 + 0.5) / 12.0)", M02),
    ("kernel-flat", "the injection kernel is a flat disc instead of a raised cosine (MOR-02)",
     "crates/core/src/field/injection.rs", "let alpha = peak * 0.5 * (1.0 + cos_turns(0.5 * d / rf));", "let alpha = peak;", M02),
    ("kernel-no-wrap-x", "the injection kernel does not wrap across the left and right seam (MOR-02)",
     "crates/core/src/field/injection.rs", "let ddx = wrap_delta(x as f64 - cx);", "let ddx = x as f64 - cx;", M02),
    ("kernel-no-wrap-y", "the injection kernel does not wrap across the top and bottom seam (MOR-02)",
     "crates/core/src/field/injection.rs", "let ddy = wrap_delta(y as f64 - cy);", "let ddy = y as f64 - cy;", M02),
    ("kernel-radius-unclamped", "an injection radius outside 2…6 cells is used as given (MOR-02)",
     "crates/core/src/field/injection.rs", "let r = radius.clamp(RADIUS_MIN, RADIUS_MAX);", "let r = radius;", M02),
    ("dose-ignores-velocity", "the dose does not depend on the velocity (MOR-02)",
     "crates/core/src/field/injection.rs", "let peak = amount * velocity;", "let peak = amount;", M02),
    ("dose-ignores-amount", "the dose does not depend on Injection Amount (MOR-02)",
     "crates/core/src/field/injection.rs", "let peak = amount * velocity;", "let peak = velocity;", M02),
    ("dose-zero-marks", "a dose of zero still counts as an injection and leaves a mark (MOR-02)",
     "crates/core/src/field/injection.rs", "        if !(peak > 0.0) {", "        if !(peak >= 0.0) {", M02),
    ("composition-additive", "simultaneous notes add their doses: the pending fraction can pass 1 (MOR-02)",
     "crates/core/src/field/injection.rs", "*p = 1.0 - (1.0 - *p) * (1.0 - alpha);", "*p += alpha;", M02),
    ("composition-overwrites", "a later note replaces the dose of an earlier one (MOR-02)",
     "crates/core/src/field/injection.rs", "*p = 1.0 - (1.0 - *p) * (1.0 - alpha);", "*p = alpha;", M02),
    ("transfer-creates-mass", "the injection adds product without removing reactant (MOR-02)",
     "crates/core/src/field/injection.rs", "            u[i] -= d;\n            v[i] += d;", "            v[i] += d;", M02),
    ("transfer-destroys-mass", "half of the injected reactant never arrives as product (MOR-02)",
     "crates/core/src/field/injection.rs", "            u[i] -= d;\n            v[i] += d;", "            u[i] -= d;\n            v[i] += 0.5 * d;", M02),
    ("pending-not-cleared", "the pending fractions are not cleared when they are applied: the next note repeats the last one (MOR-02)",
     "crates/core/src/field/injection.rs", "            self.p[i] = 0.0;\n        }\n        self.any = false;\n        true", "        }\n        self.any = false;\n        true", M02),
    ("discard-keeps-pending", "discarding the pending injection does nothing (MOR-02)",
     "crates/core/src/field/injection.rs", "        if self.any {\n            self.p.fill(0.0);", "        if false {\n            self.p.fill(0.0);", M02 + M05T),
    # ---- MOR-02, MOR-05: the sample clock (TDD §3.4) ---------------------------------------------
    ("clock-block-quantized", "the field only ticks on the first sample of a call: the clock follows the host's blocks, not the samples (MOR-05)",
     "crates/core/src/engine.rs", "        if self.clock.advance() {\n            self.field_tick();", "        if self.clock.advance() && self.bank.now == 0 {\n            self.field_tick();", M05T + M02),
    ("clock-tick-rate", "the field ticks 50 times a second instead of 60 (MOR-01, MOR-05)",
     "crates/core/src/field/mod.rs", "pub const TICK_HZ: u32 = 60;", "pub const TICK_HZ: u32 = 50;", LIB + M01 + M05T),
    ("clock-drops-remainder", "the accumulator starts from 0 after a tick: the remainder is lost and ticks drift at rates 60 does not divide (MOR-05)",
     "crates/core/src/field/clock.rs", "            self.acc -= self.rate;", "            self.acc = 0;", LIB + M05T),
    ("clock-late-tick", "the tick needs the accumulator to pass the sample rate, not to reach it (MOR-05)",
     "crates/core/src/field/clock.rs", "        if self.acc >= self.rate {", "        if self.acc > self.rate {", LIB + M05T),
    ("clock-interval-floor", "the interval to the next tick is rounded down: the readout ramp ends a sample early (MOR-03, MOR-05)",
     "crates/core/src/field/clock.rs", "(self.rate - self.acc).div_ceil(TICK_HZ)", "(self.rate - self.acc) / TICK_HZ", LIB + M03 + M05T),
    ("credit-forgets-dt", "the step credit forgets the time step: the field evolves at half the stated rate (MOR-05)",
     "crates/core/src/field/clock.rs", "self.credit += rate / (TICK_HZ as f64 * DT);", "self.credit += rate / TICK_HZ as f64;", LIB + M02),
    ("credit-fraction-dropped", "the fractional step credit is not carried to the next tick (MOR-05)",
     "crates/core/src/field/clock.rs", "        if self.credit >= 1.0 {\n            self.credit = 0.0;\n        }\n        steps", "        self.credit = 0.0;\n        steps", LIB + M02),
    ("credit-backlog", "steps beyond the cap are queued and caught up later (MOR-05, MOR-06)",
     "crates/core/src/field/clock.rs", "        if self.credit >= 1.0 {\n            self.credit = 0.0;\n        }\n        steps", "        steps", LIB + M06),
    ("step-cap", "a tick may run 32 substeps instead of 16 (MOR-01, MOR-06)",
     "crates/core/src/field/mod.rs", "pub const MAX_STEPS: u32 = 16;", "pub const MAX_STEPS: u32 = 32;", LIB + M01 + M06),
    ("rejection-stops-clock", "a rejected call stops the field clock for its frames (MOR-05)",
     "crates/core/src/engine.rs", "            for _ in 0..frames {\n                self.advance_timeline();", "            for _ in 0..0 {\n                self.advance_timeline();", M05T),
    # ---- MOR-03: the readout quantity and the ramp between ticks (TDD §4.2, §5) ------------------
    ("readout-never-refreshed", "the readouts ignore that the field changed: a moving field under a still waveform (MOR-02, MOR-03)",
     "crates/core/src/engine.rs", "        if self.field_dirty || input != self.last_input {", "        if input != self.last_input {", M02 + M03 + M04),
    ("readout-skipped-early", "the readout is skipped one tick too early: the ramp ends on a stale bank (MOR-03, MOR-05)",
     "crates/core/src/engine.rs", "        if self.quiet_ticks < 2 {", "        if self.quiet_ticks < 1 {", M02 + M03 + M04 + M05T),
    ("q-blend-reversed", "Field Blend is reversed: B weighs the depletion and 1 − B the product (MOR-03)",
     "crates/core/src/readout/mod.rs", "let q = 2.0 * ((1.0 - input.blend) * (1.0 - u[i]) + input.blend * a) - 1.0;",
     "let q = 2.0 * (input.blend * (1.0 - u[i]) + (1.0 - input.blend) * a) - 1.0;", M03),
    ("activity-unsaturated", "the product is read as v instead of v/(v + ¼) (MOR-03)",
     "crates/core/src/readout/colony.rs", "    v / (v + SATURATION)", "    v", M03),
    ("ramp-jumps", "a tick plays the new readout at once: a step in the waveform sixty times a second (MOR-03, MOR-04)",
     "crates/core/src/readout/mod.rs", "        self.ramp_pos = 0;\n        self.ramp_len = interval.max(1);", "        self.ramp_pos = interval.max(1);\n        self.ramp_len = interval.max(1);", M03 + M04),
    ("ramp-stuck", "the ramp never advances: the voices keep playing the readout before the last tick (MOR-03)",
     "crates/core/src/readout/mod.rs", "        if self.ramp_pos < self.ramp_len {\n            self.ramp_pos += 1;", "        if self.ramp_pos < self.ramp_len {\n            self.ramp_pos += 0;", M03 + M04),
    ("ramp-too-long", "the ramp is twice the tick interval: it is half way when the banks change roles (MOR-03, MOR-04)",
     "crates/core/src/readout/mod.rs", "        self.ramp_len = interval.max(1);\n        self.ramp_inv", "        self.ramp_len = 2 * interval.max(1);\n        self.ramp_inv", M03 + M04),
    ("readout-fault-played", "a readout that is not finite replaces the last good one (MOR-03)",
     "crates/core/src/readout/mod.rs", "        if !ok {\n            self.faults = self.faults.saturating_add(1);\n            let (a, b)",
     "        if false && !ok {\n            self.faults = self.faults.saturating_add(1);\n            let (a, b)", M03),
    ("stereo-paths-swapped", "the left channel scans the right channel's path (MOR-03)",
     "crates/core/src/readout/mod.rs", "let shift = if c == 0 { -STEREO_OFFSET * input.width } else { STEREO_OFFSET * input.width };",
     "let shift = if c == 0 { STEREO_OFFSET * input.width } else { -STEREO_OFFSET * input.width };", M03),
    ("tiles-not-means", "a tile's activity is the sum over its cells, not the mean (MOR-03)",
     "crates/core/src/readout/mod.rs", "bank.tiles = tiles.map(|t| if t < 1.0e-30 { 0.0 } else { t / cells });", "bank.tiles = tiles.map(|t| if t < 1.0e-30 { 0.0 } else { t });", M03),
    ("tiles-transposed", "the tiles are indexed column-major (MOR-03)",
     "crates/core/src/readout/mod.rs", "tiles[ty * TILE_AXIS + tx] += tile;", "tiles[tx * TILE_AXIS + ty] += tile;", M03),
    ("excitation-whole-tick", "the re-excitation runs for the whole tick instead of 2 ms (MOR-03)",
     "crates/core/src/readout/mod.rs", "(self.excite_any && self.ramp_pos < self.excite_len).then_some(self.excite)", "self.excite_any.then_some(self.excite)", M03),
    ("spectrum-flat-not-silent", "a flat field is transformed all the same: the rounding of its mean becomes a spectrum (MOR-03)",
     "crates/core/src/readout/mod.rs", "let flat = self.measured.q_var < scan::FLAT * scan::FLAT;", "let flat = false;", M03),
    # ---- MOR-03: Scan (TDD §5.1) -----------------------------------------------------------------
    ("scan-nearest-y", "Scan does not interpolate between rows (MOR-03)",
     "crates/core/src/readout/scan.rs", "    top + ty * (bottom - top)", "    top", M03),
    ("scan-nearest-x", "Scan does not interpolate between columns in the upper row (MOR-03)",
     "crates/core/src/readout/scan.rs", "let top = q[y0 + x0] + tx * (q[y0 + x1] - q[y0 + x0]);", "let top = q[y0 + x0];", M03),
    ("scan-wrap-x", "Scan's sampling does not wrap across the right seam (MOR-03)",
     "crates/core/src/readout/scan.rs", "let (x0, x1, y0, y1) = (ix & MASK, (ix + 1) & MASK, (iy & MASK) * N, ((iy + 1) & MASK) * N);",
     "let (x0, x1, y0, y1) = (ix & MASK, ((ix & MASK) + 1).min(MASK), (iy & MASK) * N, ((iy + 1) & MASK) * N);", M03),
    ("scan-wrap-y", "Scan's sampling does not wrap across the bottom seam (MOR-03)",
     "crates/core/src/readout/scan.rs", "let (x0, x1, y0, y1) = (ix & MASK, (ix + 1) & MASK, (iy & MASK) * N, ((iy + 1) & MASK) * N);",
     "let (x0, x1, y0, y1) = (ix & MASK, (ix + 1) & MASK, (iy & MASK) * N, ((iy & MASK) + 1).min(MASK) * N);", M03),
    ("scan-axes-swapped", "Scan reads the field with x and y swapped (MOR-03)",
     "crates/core/src/readout/scan.rs", "let s = bilinear(q, cx + r * shape[m].0, cy + r * shape[m].1);", "let s = bilinear(q, cy + r * shape[m].1, cx + r * shape[m].0);", M03),
    ("scan-mean-kept", "the mean of the path samples is not removed (MOR-03)",
     "crates/core/src/readout/scan.rs", "        *s -= mean;", "        *s -= 0.0 * mean;", M03),
    ("scan-flat-not-silent", "a flat path is analysed all the same: a uniform field is not exactly silent (MOR-03)",
     "crates/core/src/readout/scan.rs", "    if peak < FLAT {", "    if false && peak < FLAT {", M03),
    ("scan-normalizes", "Scan scales every waveform to full level: a quiet field is boosted (MOR-03)",
     "crates/core/src/readout/scan.rs", "let scale = if bound > 1.0 { 1.0 / bound } else { 1.0 };", "let scale = 1.0 / bound;", M03),
    ("scan-unbounded", "Scan's coefficients are never scaled down: the truncated waveform can pass 1 (MOR-03)",
     "crates/core/src/readout/scan.rs", "let scale = if bound > 1.0 { 1.0 / bound } else { 1.0 };", "let scale = 1.0;", M03 + M04),
    ("path-figure-eight", "the Figure Eight is a diagonal line: y follows sin t instead of sin 2t (MOR-03)",
     "crates/core/src/readout/scan.rs", "points[ScanPath::FigureEight.index()][m] = (s1, s2);", "points[ScanPath::FigureEight.index()][m] = (s1, s1);", M03),
    ("path-trefoil", "the Trefoil Trace uses sin 2t for y instead of sin 3t (MOR-03)",
     "crates/core/src/readout/scan.rs", "points[ScanPath::Trefoil.index()][m] = (c2, s3);", "points[ScanPath::Trefoil.index()][m] = (c2, s2);", M03),
    ("path-circle", "the Circle is traversed with x and y exchanged (MOR-03)",
     "crates/core/src/readout/scan.rs", "points[ScanPath::Circle.index()][m] = (c1, s1);", "points[ScanPath::Circle.index()][m] = (s1, c1);", M03),
    # ---- MOR-03: Spectrum (TDD §5.2) -------------------------------------------------------------
    ("spectrum-power-scale", "the shell powers are normalized by N² instead of N⁴: Parseval fails by a factor of 4096 (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "let scale = 1.0 / (CELLS as f64 * CELLS as f64);", "let scale = 1.0 / CELLS as f64;", M03),
    ("spectrum-coefficient-scale", "the 2-D coefficients are normalized by N instead of N² (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "self.grid[(jy % N) * N + (jx % N)] * (1.0 / CELLS as f64)", "self.grid[(jy % N) * N + (jx % N)] * (1.0 / N as f64)", M03),
    ("spectrum-rows-only", "the columns are never transformed: the spectrum is a stack of 1-D transforms (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "            self.fft.process_with_scratch(&mut self.column, &mut self.scratch);\n", "", M03),
    ("spectrum-mean-kept", "the mean of q is not removed before the transform (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "*g = C64::new(*s - mean, 0.0);", "*g = C64::new(*s, 0.0);", M03),
    ("spectrum-shell-floor", "a bin's shell is its radius rounded down (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "shell[jy * N + jx] = k2.sqrt().round() as u8;", "shell[jy * N + jx] = k2.sqrt().floor() as u8;", M03),
    ("spectrum-directions-swapped", "the kx-weighted power goes to the ky sum and back: left and right are exchanged (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "            out.x[n] += px;\n            out.y[n] += p - px;", "            out.y[n] += px;\n            out.x[n] += p - px;", M03),
    ("spectrum-tilt-sign", "Spectral Tilt raises the high harmonics instead of lowering them (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "p.sqrt() * (-tilt * self.ln_n[n]).exp()", "p.sqrt() * (tilt * self.ln_n[n]).exp()", M03),
    ("spectrum-power-as-amplitude", "a harmonic's amplitude is the shell's power, not its square root (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "p.sqrt() * (-tilt * self.ln_n[n]).exp()", "p * (-tilt * self.ln_n[n]).exp()", M03),
    ("spectrum-normalizes", "Spectrum scales every field to full level: a quiet field is boosted (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "let scale = if sum > 1.0 { 1.0 / sum } else { 1.0 };", "let scale = 1.0 / sum;", M03),
    ("spectrum-double-count", "each harmonic is built with twice its amplitude (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "let half = 0.5 * amplitudes[n];", "let half = amplitudes[n];", M03),
    ("spectrum-phase-ignores-seed", "the shell phases do not depend on the Seed (MOR-03)",
     "crates/core/src/readout/spectrum.rs", "sin_cos_turns(crate::field::seed::shell_phase(seed, n))", "sin_cos_turns(crate::field::seed::shell_phase(2026, n))", M03),
    ("spectrum-phase-domain", "the shell phases reuse the hashes of the initial patches (MOR-03)",
     "crates/core/src/field/seed.rs", "unit(splitmix64(seed as u64 ^ PHASE_DOMAIN, n as u64))", "unit(splitmix64(seed as u64, n as u64))", LIB + M03),
    # ---- MOR-03, MOR-04: the band-limited tables and the note that reads them (TDD §5.3) ---------
    ("table-no-band-limit", "every table holds all 64 harmonics: the band limit is gone (MOR-03, MOR-04)",
     "crates/core/src/readout/wavetable.rs", "            for n in 1..=*cutoff {", "            for n in 1..=MAX_HARMONIC {", M03 + M04),
    ("table-no-conjugate", "the negative-frequency half of the spectrum is missing: every table is half as loud (MOR-03)",
     "crates/core/src/readout/wavetable.rs", "                self.buffer[TABLE - n] = coefficients[n].conj();\n", "", M03),
    ("table-end-point", "the stored end point is not the first sample: a step once per cycle (MOR-03, MOR-04)",
     "crates/core/src/readout/wavetable.rs", "            table[TABLE] = table[0];", "            table[TABLE] = 0.0;", M03 + M04),
    ("table-analysis-scale", "the analysis normalizes by 128 instead of 256 (MOR-03)",
     "crates/core/src/readout/wavetable.rs", "        let scale = 1.0 / TABLE as f64;", "        let scale = 2.0 / TABLE as f64;", M03),
    ("table-nearest", "a table is read without interpolation (MOR-04)",
     "crates/core/src/readout/wavetable.rs", "        t[i] + (pos - i as f64) * (t[i + 1] - t[i])", "        t[i]", M03 + M04),
    ("mip-always-full", "every note reads the 64-harmonic table, whatever its pitch (MOR-03, MOR-04)",
     "crates/core/src/readout/wavetable.rs", "        if s >= 2.0 * MAX_HARMONIC as f64 {", "        if s >= 0.0 {", M03 + M04),
    ("mip-limit", "partials are admitted up to 0.96 of the sample rate instead of 0.48 (MOR-03, MOR-04)",
     "crates/core/src/readout/wavetable.rs", "pub const SAFE: f64 = 0.48;", "pub const SAFE: f64 = 0.96;", M03 + M04),
    ("mip-hard-switch", "the tables switch abruptly instead of blending over an octave (MOR-03, MOR-04)",
     "crates/core/src/readout/wavetable.rs", "let weight = (s / CUTOFFS[h] as f64).log2().clamp(0.0, 1.0);", "let weight = 1.0;", M03 + M04),
    ("partial-mask-off", "the mask of a partial is always 1: nothing fades towards 0.48 of the sample rate (MOR-03, MOR-04)",
     "crates/core/src/trig.rs", "    if x <= MASK_FULL {", "    if x <= MASK_FULL || x.is_finite() {", LIB + M03 + M04),
    ("fundamental-untapered", "the field waveform is not tapered by the fundamental's mask (MOR-04)",
     "crates/core/src/voice.rs", TABLE_RAMP, "((l0 + g * (l1 - l0)), (r0 + g * (r1 - r0)), b.taper)", M03 + M04),
    ("table-swap", "a voice reads the new table at once instead of ramping to it (MOR-03, MOR-04)",
     "crates/core/src/voice.rs", TABLE_RAMP, "(l1 * b.taper, r1 * b.taper, b.taper)", M03 + M04),
    ("phase-reset-at-tick", "every field tick resets the phase of the sounding voices (MOR-04)",
     "crates/core/src/voice.rs", "        for v in self.voices.iter_mut() {\n            if !v.is_idle() && v.mode == Mode::Colony {\n                v.resonators.flush();",
     "        for v in self.voices.iter_mut() {\n            v.phase = 0.0;\n            if !v.is_idle() && v.mode == Mode::Colony {\n                v.resonators.flush();", M04 + M05T),
    ("hidden-carrier", "with Pitch Anchor 0 a quiet sine is still mixed in (MOR-03)",
     "crates/core/src/voice.rs", "            (field_l, field_r)\n        };", "            (field_l + 1.0e-3 * sin_turns(self.phase), field_r)\n        };", M03 + M04),
    ("anchor-keeps-field", "Pitch Anchor 1 still carries the field waveform (MOR-03)",
     "crates/core/src/voice.rs", ANCHOR_BLEND, "(field_l + c.anchor * sine, field_r + c.anchor * sine)", M03 + M04),
    ("anchor-untapered", "the anchor sine is not masked near the limit (MOR-04)",
     "crates/core/src/voice.rs", "let sine = sin_turns(self.phase) * taper;", "let sine = sin_turns(self.phase);", M04),
    ("scan-plays-spectrum", "Scan notes read the Spectrum tables and Spectrum notes the Scan tables (MOR-04)",
     "crates/core/src/voice.rs", "let (from, to) = if mode == Mode::Scan {", "let (from, to) = if mode != Mode::Scan {", M03 + M04),
    ("pitch-reference", "A4 is 432 Hz (MOR-04)",
     "crates/core/src/engine.rs", "    440.0 * ((key - 69.0) / 12.0).exp2()", "    432.0 * ((key - 69.0) / 12.0).exp2()", LIB + M04),
    ("bend-ignored", "the pitch bend does not change the pitch (MOR-04)",
     "crates/core/src/voice.rs", "let x = self.base_hz * bend_ratio * c.inv_rate;", "let x = self.base_hz * c.inv_rate;", M04),
    # ---- MOR-03, MOR-04: Colony (TDD §5.4) -------------------------------------------------------
    ("resonance-undamped", "the resonators do not decay: resonance without damping (MOR-03)",
     "crates/core/src/readout/colony.rs", "            self.re[i] = f.rho * (c * re - s * im);\n            self.im[i] = f.rho * (s * re + c * im);",
     "            self.re[i] = c * re - s * im;\n            self.im[i] = s * re + c * im;", M03 + M04),
    ("decay-ignores-time", "ρ is 1 whatever Resonance Decay says (MOR-03)",
     "crates/core/src/readout/colony.rs", "    (-1.0 / (seconds * sample_rate)).exp()", "    (-0.0 / (seconds * sample_rate)).exp()", M03 + M04),
    ("resonator-no-rotation", "the resonators decay without rotating: no oscillation (MOR-03)",
     "crates/core/src/readout/colony.rs", "            let (s, c) = sin_cos_turns(xi);", "            let (s, c) = (0.0 * xi, 1.0);", M03 + M04),
    ("ratios-harmonic", "Inharmonicity does not stretch the ratios (MOR-03)",
     "crates/core/src/readout/colony.rs", "            n * (1.0 + inharmonicity * n * n / 256.0).sqrt()", "            n + 0.0 * inharmonicity", M03),
    ("ratios-ignore-activity", "the ratios do not follow the tile activities (MOR-03)",
     "crates/core/src/readout/colony.rs", "    let depth = 0.2 * inharmonicity;", "    let depth = 0.0 * inharmonicity;", M03),
    ("ratio-zero-moves", "the first resonator's ratio follows its tile: the note's pitch reference drifts (MOR-03, MOR-04)",
     "crates/core/src/readout/colony.rs", "    for i in 1..TILES {\n        r[i] = stretch[i]", "    for i in 0..TILES {\n        r[i] = stretch[i]", M03 + M04),
    ("excitation-unbounded", "the re-excitation of one tick is not limited to 0.2 (MOR-03)",
     "crates/core/src/readout/colony.rs", ".clamp(0.0, EXCITE_MAX);", ".clamp(0.0, 1.0);", M03),
    ("excitation-per-sample", "every sample of the interval applies the whole excitation (MOR-03)",
     "crates/core/src/readout/colony.rs", "        1.0 - (1.0 - total).powf(1.0 / samples as f64)", "        total + 0.0 * samples as f64", M03),
    ("excitation-towards-real-axis", "the excitation pulls towards the real axis, as the TDD had it before ADR 0004's amendment: modes above 500 Hz are not fed and a held note dies (MOR-03, MOR-11)",
     "crates/core/src/readout/colony.rs", "                if squared >= FLOOR_SQ {", "                if squared >= f64::MAX {", M03 + M11),
    ("excitation-towards-one", "the excitation pulls every resonator towards 1, not towards its tile: an empty tile sounds (MOR-03)",
     "crates/core/src/readout/colony.rs", "let k = (1.0 - e[i]) + e[i] * f.target[i] / squared.sqrt();", "let k = (1.0 - e[i]) + e[i] / squared.sqrt();", M03),
    ("excitation-additive", "the excitation adds to the modulus instead of moving it towards the activity: not a convex combination, the unit bound is lost (MOR-03)",
     "crates/core/src/readout/colony.rs", "let k = (1.0 - e[i]) + e[i] * f.target[i] / squared.sqrt();", "let k = 1.0 + e[i] * f.target[i] / squared.sqrt();", M03),
    ("excitation-by-power", "the excitation divides by the squared modulus: quiet resonators are thrown outwards (MOR-03)",
     "crates/core/src/readout/colony.rs", "let k = (1.0 - e[i]) + e[i] * f.target[i] / squared.sqrt();", "let k = (1.0 - e[i]) + e[i] * f.target[i] / squared;", M03),
    ("excitation-empty-stays-empty", "a resonator that has decayed to nothing is never excited again (MOR-03)",
     "crates/core/src/readout/colony.rs", "                    self.re[i] = (1.0 - e[i]) * re + e[i] * f.target[i];", "                    self.re[i] = (1.0 - e[i]) * re;", M03),
    ("excitation-keeps-imaginary", "the excitation of an empty resonator is not convex: the imaginary part is left alone (MOR-03)",
     "crates/core/src/readout/colony.rs", "                    self.im[i] = (1.0 - e[i]) * im;", "                    self.im[i] = im;", M03),
    ("strike-ignores-field", "a note strikes every resonator at 1, whatever the field holds (MOR-03)",
     "crates/core/src/readout/colony.rs", "        self.re = *a;", "        self.re = [1.0 + 0.0 * a[0]; TILES];", M03 + M04),
    ("strike-stale", "a Colony note strikes with the readout before the last tick, not the most recent one (MOR-03)",
     "crates/core/src/engine.rs", "                    tiles: self.readouts.target().tiles,", "                    tiles: self.readouts.previous().tiles,", M03 + M04 + M07),
    ("colony-unmasked", "modes above 0.48 of the sample rate are not masked: they fold (MOR-03, MOR-04)",
     "crates/core/src/readout/colony.rs", "columns[i & (TILE_AXIS - 1)] += re * nyquist_mask(xi);", "columns[i & (TILE_AXIS - 1)] += re + 0.0 * nyquist_mask(xi);", M03 + M04),
    ("colony-scale", "Colony's output is scaled by a quarter instead of a half (MOR-03)",
     "crates/core/src/readout/colony.rs", "pub const OUTPUT_SCALE: f64 = 1.0 / 2.0;", "pub const OUTPUT_SCALE: f64 = 1.0 / 4.0;", M03 + M04),
    ("colony-scale-eighth", "Colony's output is scaled by an eighth, as the TDD had it before ADR 0004's amendment: its presets fall out of the other engines' range (MOR-03, MOR-11)",
     "crates/core/src/readout/colony.rs", "pub const OUTPUT_SCALE: f64 = 1.0 / 2.0;", "pub const OUTPUT_SCALE: f64 = 1.0 / 8.0;", M03 + M11),
    ("colony-pan-swapped", "the tile columns are panned the wrong way round (MOR-03)",
     "crates/core/src/readout/colony.rs", "        ((1.0 - p) * 0.5, (1.0 + p) * 0.5)", "        ((1.0 + p) * 0.5, (1.0 - p) * 0.5)", M03),
    ("colony-pan-by-row", "the resonators are panned by tile row instead of tile column (MOR-03)",
     "crates/core/src/readout/colony.rs", "columns[i & (TILE_AXIS - 1)] += re * nyquist_mask(xi);", "columns[i / TILE_AXIS] += re * nyquist_mask(xi);", M03),
    ("colony-no-flush", "decayed resonators are not set to zero: they reach the subnormal range (MOR-06)",
     "crates/core/src/readout/colony.rs", " < FLOOR_SQ {", " < 0.0 * FLOOR_SQ {", M06),
    # ---- MOR-05: lost note-offs (in addition to the ownership mutants below) ---------------------
    ("note-off-lost", "the engine drops every note-off (MOR-05)",
     "crates/core/src/engine.rs", NOTE_OFF_CALL, "let _ = (origin, addr, n);", M05V),
    ("key-up-not-released", "a key-up forgets the logical note without releasing its voice: the note hangs (MOR-05)",
     "crates/core/src/voice.rs", KEY_UP_RELEASE, "        self.ledger_remove(index);\n        true", M05V),
    ("pedal-up-lost", "lifting the pedal releases nothing (MOR-05)",
     "crates/core/src/voice.rs", "        if was && !down {", "        if false && was && !down {", M05V),
    ("midi-note-off-dropped", "MIDI note-off messages (0x80) are ignored (MOR-05)",
     "crates/core/src/midi.rs", "        0x90 | 0x80 => Some(EventKind::NoteOff {", "        0x90 => Some(EventKind::NoteOff {", LIB + M05V),
    # ---- MOR-06: allocation on the field tick (in addition to the ported ones below) -------------
    ("rt-tick-allocation", "the field tick allocates (MOR-06)",
     "crates/core/src/engine.rs", "        self.ticks += 1;\n        let interval = self.clock.interval();",
     "        self.ticks += 1;\n        std::hint::black_box(vec![0u8; 64]);\n        let interval = self.clock.interval();", M06),
    ("rt-guard-blind", "the counting allocator of the real-time tests counts nothing (MOR-06)",
     "test-support/alloc_guard.rs", "            let _ = counter.try_with(|c| c.set(c.get() + 1));", "            let _ = counter.try_with(|c| c.set(c.get()));", M06),
    # ---- Ported from Attractor's list: the code these break was adapted from Attractor (ADR 0001) and each
    #      pattern still occurs exactly once here. Voices, events, parameters, state, transport, adapters. ----
    ('voice-gain', 'the fixed voice gain is 1/2 instead of 1/4 (MOR-04)',
     'crates/core/src/voice.rs', 'pub const VOICE_GAIN: f64 = 0.25;', 'pub const VOICE_GAIN: f64 = 0.5;',
     ['core/mor03_sonification', 'core/mor04_audio']),
    ('output-gain', 'Output in dB is converted as a power ratio (MOR-04)',
     'crates/core/src/engine.rs', '    10f64.powf(db / 20.0)', '    10f64.powf(db / 10.0)',
     ['core/mor04_audio', 'core/mor05_timeline']),
    ('ceiling-bypassed', 'the soft ceiling is bypassed (MOR-04)',
     'crates/core/src/engine.rs', 'let (ol, or) = (soft_ceiling(pl), soft_ceiling(pr));', 'let (ol, or) = (pl, pr);',
     ['core/mor03_sonification', 'core/mor04_audio']),
    ('ceiling-knee', 'the ceiling starts shaping at 0.5 instead of 0.85 (MOR-04)',
     'crates/core/src/engine.rs', 'pub const CEILING_KNEE: f32 = 0.85;', 'pub const CEILING_KNEE: f32 = 0.5;',
     ['core/lib']),
    ('protection-meter', 'the protection counter never counts (MOR-04)',
     'crates/core/src/engine.rs', '        if pre > CEILING_KNEE {', '        if pre > 100.0 * CEILING_KNEE {',
     ['core/mor03_sonification', 'core/mor04_audio']),
    ('scope-not-output', "the scope's channels are swapped: it is not the output (MOR-04)",
     'crates/core/src/engine.rs', 'self.scope[at] = [a, b];', 'self.scope[at] = [b, a];',
     ['core/mor03_sonification', 'core/mor04_audio']),
    ('traced-voice', 'the meter traces the oldest voice instead of the newest (MOR-05)',
     'crates/core/src/voice.rs', 'best.is_none_or(|b| v.serial > self.voices[b].serial)', 'best.is_none_or(|b| v.serial < self.voices[b].serial)',
     ['core/mor05_voices']),
    ('bend-range', 'the pitch-bend range is an octave (MOR-04)',
     'crates/core/src/midi.rs', 'pub const BEND_RANGE: f64 = 2.0;', 'pub const BEND_RANGE: f64 = 12.0;',
     ['core/mor04_audio']),
    ('release-to-zero', 'the release does not reach zero (MOR-05)',
     'crates/core/src/envelope.rs', 'self.from * (1.0 - self.pos as f64 / self.len as f64)', 'self.from * (1.0 - 0.5 * self.pos as f64 / self.len as f64)',
     ['core/lib']),
    ('decay-target', 'the decay heads for half the sustain level (MOR-05)',
     'crates/core/src/envelope.rs', '1.0 + (sustain - 1.0) * (self.pos as f64 / self.len as f64)', '1.0 + (0.5 * sustain - 1.0) * (self.pos as f64 / self.len as f64)',
     ['core/lib']),
    ('attack-shape', 'the attack is not linear (MOR-05)',
     'crates/core/src/envelope.rs', 'Stage::Attack => self.pos as f64 / self.len as f64,', 'Stage::Attack => (self.pos as f64 / self.len as f64).sqrt(),',
     ['core/lib']),
    ('release-from-current', 'a release starts from full level instead of the current value (MOR-05)',
     'crates/core/src/envelope.rs', '        let from = self.peek(sustain);', '        let from = 1.0 + 0.0 * self.peek(sustain);',
     ['core/mor05_voices']),
    ('sustain-frozen', 'the sustain stage does not follow the Sustain control (MOR-05)',
     'crates/core/src/envelope.rs', '            Stage::Sustain => sustain,', '            Stage::Sustain => 0.5 + 0.0 * sustain,',
     ['core/lib']),
    ('velocity-law', 'velocity does not change the level (MOR-05)',
     'crates/core/src/voice.rs', '((1.0 - c.velocity) + c.velocity * self.velocity)', '(1.0 + 0.0 * (c.velocity + self.velocity))',
     ['core/mor05_voices']),
    ('tail-held', 'a held note reports a finite tail (MOR-05)',
     'crates/core/src/engine.rs', '        if self.bank.any_held() {\n            Tail::Infinite', '        if false && self.bank.any_held() {\n            Tail::Infinite',
     ['core/mor05_voices']),
    ('note-identity', 'a note-off ignores the note ID (MOR-05)',
     'crates/core/src/voice.rs', 'let found = self.oldest_down(|h| h.origin == origin && addr.matches(h.channel, h.key, h.note_id)).or_else(|| {', 'let found = self.oldest_down(|h| h.origin == origin && h.channel == channel && h.key == key).or_else(|| {',
     ['core/mor05_voices']),
    ('origin-scope', 'a native key-up ends a MIDI note (MOR-05)',
     'crates/core/src/voice.rs', 'let found = self.oldest_down(|h| h.origin == origin && addr.matches(h.channel, h.key, h.note_id)).or_else(|| {', 'let found = self.oldest_down(|h| addr.matches(h.channel, h.key, h.note_id)).or_else(|| {',
     ['core/mor05_voices']),
    ('origin-scope-wildcard', 'a native wildcard key-up releases MIDI notes too (MOR-05)',
     'crates/core/src/voice.rs', 'if h.key_down && h.origin == origin && addr.matches(h.channel, h.key, h.note_id) && self.key_up(i, release_samples, sustain)', 'if h.key_down && addr.matches(h.channel, h.key, h.note_id) && self.key_up(i, release_samples, sustain)',
     ['core/mor05_voices']),
    ('fifo-order', 'a key-up ends the newest press of the key instead of the oldest (MOR-05)',
     'crates/core/src/voice.rs', 'best.is_none_or(|(_, serial)| h.serial < serial)', 'best.is_none_or(|(_, serial)| h.serial > serial)',
     ['core/mor05_voices']),
    ('stale-release', "a stolen note's ledger entry keeps pointing at the slot: its late key-up releases the newer note (MOR-05)",
     'crates/core/src/voice.rs', '            if self.ledger[i].voice == slot as u8 {', '            if self.ledger[i].voice == slot as u8 && slot > MAX_VOICES {',
     ['core/mor05_voices']),
    ('fault-ownership', "a faulted note's ledger entry is dropped: its late key-up releases a newer note (MOR-05)",
     'crates/core/src/voice.rs', '                if self.ledger[i].key_down {\n                    self.ledger[i].voice = NO_VOICE;\n                } else {', '                if false && self.ledger[i].key_down {\n                    self.ledger[i].voice = NO_VOICE;\n                } else {',
     ['core/mor05_voices']),
    ('sustain-scope', 'pedal up releases the deferred notes of every channel (MOR-05)',
     'crates/core/src/voice.rs', 'if h.channel as usize == c && !h.key_down {', 'if !h.key_down {',
     ['core/mor05_voices']),
    ('sustain-defer', 'the pedal does not hold released keys (MOR-05)',
     'crates/core/src/voice.rs', 'if self.sustain[h.channel as usize & (CHANNELS - 1)] && h.voice != NO_VOICE {', 'if false && self.sustain[h.channel as usize & (CHANNELS - 1)] && h.voice != NO_VOICE {',
     ['core/mor05_voices']),
    ('steal-order', 'the newest voice is stolen instead of the oldest (MOR-05)',
     'crates/core/src/voice.rs', 'if v.serial < self.voices[oldest].serial {', 'if v.serial > self.voices[oldest].serial {',
     ['core/mor05_voices']),
    ('steal-released-first', 'a held voice is stolen although a releasing one exists (MOR-05)',
     'crates/core/src/voice.rs', '            if v.env.stage() == Stage::Release {\n                // A release does not depend', '            if v.env.stage() != Stage::Release {\n                // A release does not depend',
     ['core/mor05_voices']),
    ('steal-quietest', 'the loudest releasing voice is stolen (MOR-05)',
     'crates/core/src/voice.rs', 'if pick.is_none_or(|(_, best)| level < best) {', 'if pick.is_none_or(|(_, best)| level > best) {',
     ['core/mor05_voices']),
    ('steal-fade-length', 'the steal fade is 64 samples instead of 32 (MOR-05)',
     'crates/core/src/voice.rs', 'pub const STEAL_FADE: u32 = 32;', 'pub const STEAL_FADE: u32 = 64;',
     ['core/mor05_voices']),
    ('fault-poisons-output', "a voice whose sample is not a number is not ended: the value reaches the sum (MOR-05)",
     'crates/core/src/voice.rs', '        if !(out.0.is_finite() && out.1.is_finite()) {\n            return Err(Fault);\n        }', '        if false && !(out.0.is_finite() && out.1.is_finite()) {\n            return Err(Fault);\n        }',
     ['core/mor05_voices']),
    ('ledger-overflow', 'a full note ledger is not cleared (MOR-05)',
     'crates/core/src/voice.rs', '            self.stats.ledger_overflows = self.stats.ledger_overflows.saturating_add(1);\n            self.panic();\n', '            self.stats.ledger_overflows = self.stats.ledger_overflows.saturating_add(1);\n',
     ['core/mor05_voices']),
    ('residual-eviction-end', "an evicted residual's note is never reported as ended (MOR-05)",
     'crates/core/src/voice.rs', '                self.push_end(r.origin, r.channel, r.key, r.note_id);\n                self.stats.residual_evictions', '                self.stats.residual_evictions',
     ['core/mor05_voices']),
    ('choke-residual', 'a choke leaves the residual of a stolen note fading (MOR-05)',
     'crates/core/src/voice.rs', '            if r.active && addr.matches(r.channel, r.key, r.note_id) {', '            if false && r.active && addr.matches(r.channel, r.key, r.note_id) {',
     ['core/mor05_voices']),
    ('choke-ledger', 'a choke forgets the voice but keeps the logical note (MOR-05)',
     'crates/core/src/voice.rs', '            if addr.matches(h.channel, h.key, h.note_id) {\n                self.ledger_remove(i);', '            if false && addr.matches(h.channel, h.key, h.note_id) {\n                self.ledger_remove(i);',
     ['core/mor05_voices']),
    ('cc123-pedal', 'All Notes Off leaves the pedal down (MOR-05)',
     'crates/core/src/voice.rs', '        let c = channel as usize & (CHANNELS - 1);\n        self.sustain[c] = false;\n', '        let c = channel as usize & (CHANNELS - 1);\n',
     ['core/mor05_voices']),
    ('cc123-channel', 'All Notes Off releases every channel (MOR-05)',
     'crates/core/src/voice.rs', '            if h.channel as usize == c {\n                if h.voice != NO_VOICE {', '            if h.channel as usize == c || true {\n                if h.voice != NO_VOICE {',
     ['core/mor05_voices']),
    ('cc120-releases', 'All Sound Off only releases (MOR-05)',
     'crates/core/src/engine.rs', '                self.bank.all_sound_off(channel);\n', '                let n = self.release_samples();\n                self.bank.all_notes_off(channel, n, self.smooth[P::Sustain.index()]);\n',
     ['core/mor05_voices']),
    ('cc121-bend', 'Reset Controllers leaves the bend where it was (MOR-05)',
     'crates/core/src/engine.rs', '                self.bend_target[c] = 0.0;\n                self.bend_moving |= 1 << c;\n                let n = self.release_samples();', '                let n = self.release_samples();',
     ['core/mor05_voices']),
    ('reset-serial', 'a reset keeps the note-on serial: a reset engine is not a new engine (MOR-05)',
     'crates/core/src/voice.rs', '        self.next_serial = 0;\n', '',
     ['core/mor05_voices']),
    ('panic-pedal', 'the panic leaves pedals down (MOR-05)',
     'crates/core/src/voice.rs', '        self.choke(&NoteAddr::ALL);\n        self.held = 0;\n        self.sustain = [false; CHANNELS];', '        self.choke(&NoteAddr::ALL);\n        self.held = 0;',
     ['core/mor05_voices']),
    ('release-end', 'a note whose release ended is never reported as ended (MOR-05)',
     'crates/core/src/voice.rs', '                        v.end();\n                        self.push_end(origin, channel, key, note_id);', '                        v.end();\n                        let _ = (origin, channel, key, note_id);',
     ['core/mor05_voices']),
    ('midi-velocity-zero', 'a MIDI note-on with velocity 0 starts a note (MOR-05)',
     'crates/core/src/midi.rs', '        0x90 if d2 > 0 => Some(EventKind::NoteOn', '        0x90 if d2 < 200 => Some(EventKind::NoteOn',
     ['core/mor05_voices']),
    ('midi-cc64-threshold', 'the sustain pedal is down from controller value 1 (MOR-05)',
     'crates/core/src/midi.rs', '64 => Some(EventKind::Sustain { channel, down: d2 >= 64 }),', '64 => Some(EventKind::Sustain { channel, down: d2 >= 1 }),',
     ['core/lib']),
    ('event-offset', 'events are applied at the start of their block (MOR-05)',
     'crates/core/src/engine.rs', '            let at = e.offset as usize;\n            if at > cursor {', '            let at = 0 * e.offset as usize;\n            if at > cursor {',
     ['core/mor05_timeline']),
    ('admission-order', 'a call with offsets that go backwards is processed (MOR-05)',
     'crates/core/src/engine.rs', 'let ordered = list.windows(2).all(|w| w[0].offset <= w[1].offset);', 'let ordered = list.windows(2).all(|w| w[0].offset <= w[1].offset) || true;',
     ['core/mor05_timeline']),
    ('admission-range', 'a call with an offset outside the block is processed (MOR-05)',
     'crates/core/src/engine.rs', 'let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames);', 'let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames) || true;',
     ['core/mor05_timeline']),
    ('admission-edge-rejected', "an event at the block length (the next call's first frame) rejects the call (MOR-05)",
     'crates/core/src/engine.rs', 'let in_block = list.last().is_none_or(|e| (e.offset as usize) <= frames);', 'let in_block = list.last().is_none_or(|e| (e.offset as usize) < frames);',
     ['core/mor05_timeline']),
    ('admission-budget', 'a call with more than 4096 events is processed (MOR-05)',
     'crates/core/src/engine.rs', '        if events.overflowed() || !ordered || !in_block {', '        if !ordered || !in_block {',
     ['core/mor05_timeline']),
    ('rejection-keeps-notes', 'a rejected call keeps its notes sounding (MOR-05)',
     'crates/core/src/engine.rs', '        self.rejected_calls = self.rejected_calls.saturating_add(1);\n        self.bank.panic();', '        self.rejected_calls = self.rejected_calls.saturating_add(1);',
     ['core/mor05_timeline']),
    ('rejection-counter', 'a rejected call is not counted (MOR-05)',
     'crates/core/src/engine.rs', '        self.rejected_calls = self.rejected_calls.saturating_add(1);\n', '',
     ['core/mor05_timeline']),
    ('flush-notes', 'a zero-frame call starts notes (MOR-05)',
     'crates/core/src/engine.rs', '            for e in list {\n                match e.kind {\n                    EventKind::Param { id, plain } => self.set_param(id, plain),\n                    // Not applied (no note changes in a flush), but not hidden either.\n                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),\n                }\n            }', '            for e in list {\n                self.handle(&e.kind);\n            }',
     ['core/mor05_timeline']),
    ('flush-ignored', 'a zero-frame call applies nothing (MOR-05)',
     'crates/core/src/engine.rs', '            for e in list {\n                match e.kind {\n                    EventKind::Param { id, plain } => self.set_param(id, plain),\n                    // Not applied (no note changes in a flush), but not hidden either.\n                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),\n                }\n            }', '            let _ = list;',
     ['core/mor05_timeline']),
    ('flush-uncounted', 'performance events ignored by a zero-frame call are not counted (MOR-05)',
     'crates/core/src/engine.rs', '                    _ => self.flush_ignored = self.flush_ignored.saturating_add(1),', '                    _ => {}',
     ['core/mor05_timeline']),
    ('tail-tombstone', 'a tombstone keeps the reported tail infinite (MOR-05)',
     'crates/core/src/voice.rs', 'self.ledger[..self.held].iter().any(|h| h.voice != NO_VOICE)\n', 'self.held > 0\n',
     ['core/mor05_voices']),
    ('malformed-admitted', 'malformed single events are applied and not counted (MOR-05)',
     'crates/core/src/engine.rs', '        if !kind.is_well_formed() {', '        if false && !kind.is_well_formed() {',
     ['core/mor05_timeline']),
    ('sort-key', 'the merge orders same-offset events by arrival before rank (MOR-05)',
     'crates/core/src/midi.rs', '(events[i].offset, order[i].0, order[i].1);', '(events[i].offset, order[i].1, order[i].0);',
     ['core/lib']),
    ('buffer-grows', 'the event buffer admits more than 4096 events (MOR-05)',
     'crates/core/src/midi.rs', '        if self.events.len() < MAX_EVENTS {', '        if self.events.len() < 2 * MAX_EVENTS {',
     ['core/lib']),
    ('stepped-rounding', 'automation of a discrete parameter is not rounded (MOR-07)',
     'crates/core/src/params.rs', 'Some(if self.is_stepped() { v.round() } else { v })', 'Some(v)',
     ['core/lib']),
    ('automation-clamp', 'out-of-range automation is not clamped (MOR-07)',
     'crates/core/src/params.rs', 'let v = flush_tiny(plain).clamp(self.min, self.max);', 'let v = flush_tiny(plain);',
     ['core/lib']),
    ('automation-non-finite', 'NaN automation is admitted (MOR-07)',
     'crates/core/src/params.rs', '    pub fn sanitize_plain(&self, plain: f64) -> Option<f64> {\n        if !plain.is_finite() {', '    pub fn sanitize_plain(&self, plain: f64) -> Option<f64> {\n        if false && !plain.is_finite() {',
     ['core/lib']),
    ('log-mapping', 'the logarithmic parameter mapping is linear (MOR-07)',
     'crates/core/src/params.rs', 'Mapping::Log => self.min * (self.max / self.min).powf(n),', 'Mapping::Log => self.min + n * (self.max - self.min),',
     ['core/lib']),
    ('tiny-values', 'a control value of 1e-300 is admitted as it is (MOR-06)',
     'crates/core/src/params.rs', '    if v.abs() < TINY {', '    if v.abs() < 0.0 * TINY {',
     ['core/mor06_realtime']),
    ('rt-allocation', 'an allocation on the audio path (MOR-06)',
     'crates/core/src/engine.rs', '        let frames = left.len().min(right.len());\n', '        let frames = left.len().min(right.len());\n        std::hint::black_box(vec![0u8; 64]);\n',
     ['core/mor06_realtime']),
    ('rt-deallocation', 'the event buffer gives its memory back on every call (MOR-06)',
     'crates/core/src/midi.rs', '    pub fn clear(&mut self) {\n        self.events.clear();', '    pub fn clear(&mut self) {\n        self.events.clear();\n        self.events.shrink_to_fit();',
     ['core/mor06_realtime']),
    ('note-end-queue-grows', 'the note-end queue grows instead of dropping its oldest entry (MOR-06)',
     'crates/core/src/voice.rs', '        if self.ends.len() >= NOTE_END_CAPACITY {', '        if false && self.ends.len() >= NOTE_END_CAPACITY {',
     ['core/mor06_realtime']),
    ('state-range', 'a state document with an out-of-range value is accepted (MOR-07)',
     'crates/core/src/params.rs', 'plain.is_finite() && plain >= self.min && plain <= self.max && (!self.is_stepped() || plain.fract() == 0.0)', 'plain.is_finite() && (!self.is_stepped() || plain.fract() == 0.0)',
     ['core/mor07_state']),
    ('state-integral', 'a state document with a fractional value of a discrete parameter is accepted (MOR-07)',
     'crates/core/src/params.rs', 'plain.is_finite() && plain >= self.min && plain <= self.max && (!self.is_stepped() || plain.fract() == 0.0)', 'plain.is_finite() && plain >= self.min && plain <= self.max',
     ['core/mor07_state']),
    ('state-unknown-key', 'an unknown top-level key is accepted (MOR-07)',
     'crates/core/src/state.rs', 'if !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {', 'if false && !required.contains(&key.as_str()) && !optional.contains(&key.as_str()) {',
     ['core/mor07_state']),
    ('state-unknown-param', 'an unknown parameter key is skipped instead of refused (MOR-07)',
     'crates/core/src/state.rs', 'let id = ParamId::from_key(key).filter(|id| id.index() < count).ok_or_else(|| StateError::UnknownKey(format!("params.{key}")))?;',
     'let Some(id) = ParamId::from_key(key).filter(|id| id.index() < count) else { continue };',
     ['core/mor07_state']),
    ('state-missing-param', 'a missing parameter is not noticed (MOR-07)',
     'crates/core/src/state.rs', '        if values[d.id.index()].is_nan() {', '        if false && values[d.id.index()].is_nan() {',
     ['core/mor07_state']),
    ('state-duplicate-key', 'a duplicate key is accepted: the last one wins (MOR-07)',
     'crates/core/src/state.rs', '            if !seen.insert(key.clone()) {', '            if false && !seen.insert(key.clone()) {',
     ['core/mor07_state']),
    ('state-size-limit', 'a document over 64 KiB is parsed (MOR-07)',
     'crates/core/src/state.rs', '    if bytes.len() > MAX_STATE_BYTES {', '    if bytes.len() > 100 * MAX_STATE_BYTES {',
     ['core/mor07_state']),
    ('state-kind', 'a document of another kind is accepted (MOR-07)',
     'crates/core/src/state.rs', '        Some(J::Str(k)) if k == kind => {}', '        Some(J::Str(k)) if k == kind || !k.is_empty() => {}',
     ['core/mor07_state']),
    ('state-version', 'a document of another version is accepted (MOR-07)',
     'crates/core/src/state.rs', '        Some(J::Int(v)) if *v == STATE_VERSION as f64 => PARAM_COUNT,', '        Some(J::Int(v)) if *v == STATE_VERSION as f64 || *v > 1.0 => PARAM_COUNT,',
     ['core/mor07_state']),
    ('state-non-finite', 'a non-finite number in a document is accepted by the reader (MOR-07)',
     'crates/core/src/state.rs', '        if v.is_finite() {\n            Ok(J::Num(v))', '        if v.is_finite() || true {\n            Ok(J::Num(v))',
     ['core/mor07_state']),
    ('state-canonical-integers', 'discrete parameters are written as decimals: the pinned bytes change (MOR-07)',
     'crates/core/src/state.rs', '        format!("{}", v as i64)', '        number(v)',
     ['core/mor07_state']),
    ('state-key-renamed', "a parameter's state key is renamed (MOR-07)",
     'crates/core/src/params.rs', '        "release_ms",', '        "release",',
     ['core/mor07_state']),
    ('param-id-moved', 'the first host-visible parameter ID moves (MOR-07)',
     'crates/core/src/params.rs', 'pub const FIRST_ID: u32 = 100;', 'pub const FIRST_ID: u32 = 101;',
     ['core/mor07_state']),
    ('preset-name', 'a preset name of any length and content is accepted (MOR-07)',
     'crates/core/src/state.rs', '    if name.trim().is_empty() || name.len() > MAX_NAME_BYTES || name != name.trim() || name.chars().any(|c| c.is_control()) {', '    if name.trim().is_empty() {',
     ['core/mor07_state']),
    ('preset-description', 'a preset description of any length is accepted (MOR-07)',
     'crates/core/src/state.rs', "    if description.len() > MAX_DESCRIPTION_BYTES || description.chars().any(|c| c.is_control() && c != '\\n') {", "    if description.chars().any(|c| c.is_control() && c != '\\n') {",
     ['core/mor07_state']),
    ('queue-order', 'the edit queue stores a value in the next slot (MOR-06)',
     'crates/core/src/rt.rs', 'self.value[tail & self.mask].store(event.value.to_bits(), Ordering::Relaxed);', 'self.value[(tail + 1) & self.mask].store(event.value.to_bits(), Ordering::Relaxed);',
     ['core/lib']),
    ('queue-overwrite', 'a full edit queue overwrites its oldest edit (MOR-06)',
     'crates/core/src/rt.rs', '        if tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        self.value[', '        if false && tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        self.value[',
     ['core/lib']),
    ('ring-overwrite', 'a full telemetry ring overwrites instead of refusing (MOR-06)',
     'crates/core/src/rt.rs', '        if tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        let base', '        if false && tail.wrapping_sub(head) > self.mask {\n            return false;\n        }\n        let base',
     ['core/lib']),
    ('mailbox-twice', 'a restored patch is delivered again on every call (MOR-06)',
     'crates/core/src/rt.rs', '        if s1 & 1 == 1 || s1 == *last_seen {', '        if s1 & 1 == 1 {',
     ['core/lib']),
    ('edit-age', 'an edit made before a restore is taken for one made after it (MOR-06)',
     'crates/core/src/rt.rs', 'd if d < EDIT_EPOCHS / 2 => EditAge::Ahead,', 'd if d < EDIT_EPOCHS => EditAge::Ahead,',
     ['core/lib']),
    ('backlog-gesture', 'a gesture may start with no room left for its end (MOR-06)',
     'crates/core/src/rt.rs', 'if self.open[i] || used + 2 > self.capacity {', 'if self.open[i] || used + 1 > self.capacity {',
     ['core/lib']),
    ('meter-peaks', 'meter peaks do not accumulate between two reads (MOR-06)',
     'crates/core/src/rt.rs', 'if f32::from_bits(w[i]) > f32::from_bits(self.words[i].load(Ordering::Relaxed)) {', 'if true {',
     ['core/lib']),
    ('overlay-ignores-motion', 'the editor draws the scan path as set, not as the audio thread bent and turned it (ADR 0006, MOR-08)',
     'crates/editor/src/field_view.rs', '            let p = moved.blend(*a, *b);', '            let _ = (&moved, b);\n            let p = *a;',
     ['editor/mor08_editor']),
    ('overlay-hides-probe', 'the second probe is not drawn (ADR 0006, MOR-08)',
     'crates/editor/src/field_view.rs', '    (m.cross > 0.0).then(|| path_around(shapes, frame, m.probe_x, m.probe_y))', '    (m.cross > 2.0).then(|| path_around(shapes, frame, m.probe_x, m.probe_y))',
     ['editor/mor08_editor']),
    ('telemetry-always-on', 'the audio thread publishes pictures with no editor open (MOR-08)',
     'crates/core/src/rt.rs', '        if !self.enabled.load(Ordering::Relaxed) {\n            return;\n        }', '        if false && !self.enabled.load(Ordering::Relaxed) {\n            return;\n        }',
     ['editor/mor08_editor']),
    ('editor-gesture-end', 'a slider drag never sends its end (MOR-08)',
     'crates/editor/src/ui.rs', '            if self.dragging == Some(id) {\n                port.end(id);\n                self.dragging = None;\n            }', '            if self.dragging == Some(id) {\n                self.dragging = None;\n            }',
     ['editor/mor08_editor']),
    ('editor-closing-gesture', 'closing the editor in the middle of a drag leaves the gesture open (MOR-08)',
     'crates/editor/src/ui.rs', '        if let Some(id) = self.dragging.take() {\n            port.end(id);\n        }\n        self.editing = None;\n        if let Some(t) = port.telemetry() {', '        if let Some(id) = self.dragging.take() {\n            let _ = id;\n        }\n        self.editing = None;\n        if let Some(t) = port.telemetry() {',
     ['editor/mor08_editor']),
    ('editor-restore-ignored', 'a host restore during a drag does not end the gesture (MOR-08)',
     'crates/editor/src/ui.rs', '        if self.seen_restores.is_some_and(|seen| seen != now) {', '        if false && self.seen_restores.is_some_and(|seen| seen != now) {',
     ['editor/mor08_editor']),
    ('editor-refused-begin', 'a refused gesture still sends values (MOR-08)',
     'crates/editor/src/ui.rs', '            if port.begin(id) {\n                self.dragging = Some(id);\n            } else {', '            if port.begin(id) || true {\n                self.dragging = Some(id);\n            } else {',
     ['editor/mor08_editor']),
    ('editor-busy-meter-live', 'an incomplete meter reading is shown as live data (MOR-08)',
     'crates/editor/src/ui.rs', '        if let Some((m, seq)) = reading.filter(|(_, seq)| *seq != self.meter_seq) {', '        if let Some((m, seq)) = Some(reading.unwrap_or((Meter::default(), self.meter_seq.wrapping_add(1)))).filter(|(_, seq)| *seq != self.meter_seq) {',
     ['editor/mor08_editor']),
    ('clap-event-offset', 'CLAP: events are applied at the start of the block (MOR-09)',
     'crates/clap/src/lib.rs', '    let time = event.header().time();', '    let time = 0 * event.header().time();',
     ['clap/mor09_clap_abi']),
    ('clap-latency', 'CLAP: the plugin reports a latency of 16 frames it does not have (MOR-09)',
     'crates/clap/src/lib.rs', '        mor_core::LATENCY_FRAMES\n', '        mor_core::LATENCY_FRAMES + 16\n',
     ['clap/mor09_clap_abi']),
    ('clap-rejected-published', 'CLAP: automation of a rejected call reaches the store the host reads back (MOR-09)',
     'crates/clap/src/lib.rs', '        if status.rejected {\n            self.shared.core.rejected_calls.fetch_add(1, Ordering::Relaxed);\n        } else {\n            publish_params(&self.events, &self.shared.core.params);\n        }\n        self.report_note_ends(events.output);', '        if status.rejected {\n            self.shared.core.rejected_calls.fetch_add(1, Ordering::Relaxed);\n        }\n        publish_params(&self.events, &self.shared.core.params);\n        self.report_note_ends(events.output);',
     ['clap/mor09_clap_abi']),
    ('clap-accepted-unpublished', "CLAP: accepted automation is not published to the host's store (MOR-09)",
     'crates/clap/src/lib.rs', '        if let EventKind::Param { id, plain } = e.kind {\n            params.set(id, plain);', '        if let EventKind::Param { id, plain } = e.kind {\n            let _ = (id, plain, params);',
     ['clap/mor09_clap_abi']),
    ('clap-note-end-midi', 'CLAP: NOTE_END is sent for notes that arrived as MIDI (MOR-09)',
     'crates/clap/src/lib.rs', '            if end.origin == Origin::Midi {\n                return true;', '            if false && end.origin == Origin::Midi {\n                return true;',
     ['clap/mor09_clap_abi']),
    ('clap-note-end-missing', 'CLAP: NOTE_END is never sent (MOR-09)',
     'crates/clap/src/lib.rs', 'out.try_push(NoteEndEvent::new(end.offset, pckn)).is_ok()', '{\n                    let _ = (&out, pckn);\n                    true\n                }',
     ['clap/mor09_clap_abi']),
    ('clap-never-sleeps', 'CLAP: the plugin never sleeps (MOR-09)',
     'crates/clap/src/lib.rs', '        if status.idle && self.nothing_pending() {', '        if false && status.idle && self.nothing_pending() {',
     ['clap/mor09_clap_abi']),
    ('clap-sleeps-early', 'CLAP: the plugin sleeps while a note still sounds (MOR-09)',
     'crates/clap/src/lib.rs', '        if status.idle && self.nothing_pending() {', '        if self.nothing_pending() {',
     ['clap/mor09_clap_abi']),
    ('clap-panic-ignored', "CLAP: the editor's panic request is dropped (MOR-09)",
     'crates/clap/src/lib.rs', '        if core.panic.load(Ordering::Relaxed) && core.panic.swap(false, Ordering::AcqRel) {\n            self.engine.panic();', '        if core.panic.load(Ordering::Relaxed) && core.panic.swap(false, Ordering::AcqRel) {',
     ['clap/mor09_clap_editor_path']),
    ('clap-restore-dropped', 'CLAP: a state loaded while playing never reaches the engine (MOR-09)',
     'crates/clap/src/lib.rs', '        engine.restore(&values);', '        let _ = &values;',
     ['clap/mor09_clap_abi']),
    ('clap-budget', 'CLAP: an input list over the event budget is traversed (MOR-09)',
     'crates/clap/src/lib.rs', '    buffer.clear();\n    if input.len() as usize > MAX_EVENTS {', '    buffer.clear();\n    if false && input.len() as usize > MAX_EVENTS {',
     ['clap/mor09_clap_abi']),
    ('clap-stepped-flag', 'CLAP: discrete parameters are not flagged as stepped (MOR-09)',
     'crates/clap/src/lib.rs', '            flags |= ParamInfoFlags::IS_STEPPED;', '            flags |= ParamInfoFlags::empty();',
     ['clap/mor09_clap_abi']),
    ('clap-tail-held', 'CLAP: a held note reports a zero tail (MOR-09)',
     'crates/clap/src/lib.rs', '        Tail::Infinite => TAIL_INFINITE,', '        Tail::Infinite => 0,',
     ['clap/mor09_clap_abi']),
    ('vst3-note-offset', 'VST3: note events are applied at the start of the block (MOR-10)',
     'crates/vst3/src/lib.rs', 'let at = offset_of(event.sampleOffset);', 'let at = offset_of(0 * event.sampleOffset);',
     ['vst3/mor10_vst3_abi']),
    ('vst3-point-offset', 'VST3: parameter points are applied at the start of the block (MOR-10)',
     'crates/vst3/src/lib.rs', 'let at = offset_of(offset);', 'let at = offset_of(0 * offset);',
     ['vst3/mor10_vst3_abi']),
    ('vst3-notes-first', 'VST3: notes are applied before parameters at the same offset (MOR-10)',
     'crates/vst3/src/lib.rs', 'push_ranked_checked(events, at, RANK_NOTE, note);', 'push_ranked_checked(events, at, 0 * RANK_NOTE, note);',
     ['vst3/mor10_vst3_abi']),
    ('vst3-controllers-first', 'VST3: controllers are applied before parameters at the same offset (MOR-10)',
     'crates/vst3/src/lib.rs', 'push_ranked_checked(events, at, raw_id, midi_event(channel, kind, value));', 'push_ranked_checked(events, at, 0 * raw_id, midi_event(channel, kind, value));',
     ['vst3/mor10_vst3_abi']),
    ('vst3-unsorted', 'VST3: the queues and the event list are not merged by offset (MOR-10)',
     'crates/vst3/src/lib.rs', '        events.sort();\n', '',
     ['vst3/mor10_vst3_abi']),
    ('vst3-latency', 'VST3: the plugin reports a latency of 16 frames it does not have (MOR-10)',
     'crates/vst3/src/lib.rs', '        mor_core::LATENCY_FRAMES\n', '        mor_core::LATENCY_FRAMES + 16\n',
     ['vst3/mor10_vst3_abi']),
    ('vst3-rejected-published', 'VST3: automation of a rejected call reaches the store the host reads back (MOR-10)',
     'crates/vst3/src/lib.rs', '        if !status.rejected {\n            // What the host reads back', '        if !status.rejected || true {\n            // What the host reads back',
     ['vst3/mor10_vst3_abi']),
    ('vst3-no-release', 'VST3: restarting processing leaves keys and pedals held (MOR-10)',
     'crates/vst3/src/lib.rs', '        if self.release_pending.swap(false, Ordering::AcqRel) {\n            engine.release_all();', '        if self.release_pending.swap(false, Ordering::AcqRel) {',
     ['vst3/mor10_vst3_abi']),
    ('vst3-skipped-uncounted', 'VST3: a call that finds the engine taken is not counted (MOR-10)',
     'crates/vst3/src/lib.rs', '            self.link.skipped_blocks.fetch_add(1, Ordering::Relaxed);\n', '',
     ['vst3/lib']),
    ('vst3-restore-cuts', 'VST3: a state set while playing cuts the notes (MOR-10)',
     'crates/vst3/src/lib.rs', '            engine.restore(&values);\n', '            engine.restore(&values);\n            engine.panic();\n',
     ['vst3/mor10_vst3_abi']),
    ('vst3-queue-cap', 'VST3: more parameter queues than exist are traversed without rejecting the call (MOR-10)',
     'crates/vst3/src/lib.rs', '            if declared > MAX_QUEUES {\n                events.mark_overflowed();', '            if declared > MAX_QUEUES {',
     ['vst3/mor10_vst3_abi']),
    ('vst3-silence-flags', 'VST3: every block is flagged as silent (MOR-10)',
     'crates/vst3/src/lib.rs', 'silenceFlags = if status.silent { 0b11 } else { 0 }', 'silenceFlags = if status.silent || true { 0b11 } else { 0 }',
     ['vst3/mor10_vst3_abi']),
    ('vst3-sample-size', 'VST3: 64-bit processing is advertised (MOR-10)',
     'crates/vst3/src/lib.rs', '        if symbolicSampleSize as SymbolicSampleSizes == SymbolicSampleSizes_::kSample32 {', '        if symbolicSampleSize as SymbolicSampleSizes == SymbolicSampleSizes_::kSample32 || true {',
     ['vst3/mor10_vst3_abi']),
    ('vst3-tail-held', 'VST3: a held note reports a finite tail (MOR-10)',
     'crates/vst3/src/lib.rs', '        if self.held.load(Ordering::Acquire) {', '        if false && self.held.load(Ordering::Acquire) {',
     ['vst3/mor10_vst3_abi']),
    ('vst3-panic-ignored', "VST3: the editor's panic request is dropped (MOR-10)",
     'crates/vst3/src/lib.rs', '        if self.link.panic.swap(false, Ordering::AcqRel) {\n            engine.panic();', '        if self.link.panic.swap(false, Ordering::AcqRel) {',
     ['vst3/mor10_vst3_abi']),
    # ---- MOR-13: the test inventory, the workflows, the release guards and this check itself -----
    ("inventory-missing-target", "a test target that did not run does not fail the inventory (MOR-13: skipped ABI and real-time tests)",
     "scripts/check_test_inventory.py", '            problems.append(f"{target} did not run")', "            pass", ["py/Inventory"]),
    ("inventory-empty-target", "a test target that ran no test passes the inventory (MOR-13)",
     "scripts/check_test_inventory.py", "            elif passed == 0:", "            elif passed < 0:", ["py/Inventory"]),
    ("inventory-mandatory-list", "a mandatory gate target that was deleted from the tree is not missed (MOR-13)",
     "scripts/check_test_inventory.py", "    return [f\"tests/{name}.rs\" for name in MANDATORY if f\"tests/{name}.rs\" not in present]", "    return []", ["py/Inventory"]),
    ("inventory-skip-marker", "a test that printed NOT RUN passes the inventory (MOR-13: no silent display skip)",
     "scripts/check_test_inventory.py", "    skipped = sorted(set(SKIP.findall(text)))", "    skipped = []", ["py/Inventory"]),
    ("ci-linux-subset", "the Ubuntu job tests the core only: the ABI and editor targets are skipped (MOR-13)",
     ".github/workflows/ci.yml", "xvfb-run -a cargo test --workspace --locked --no-fail-fast 2>&1 | tee test.log",
     "xvfb-run -a cargo test -p morphogenesis-core --locked --no-fail-fast 2>&1 | tee test.log", ["py/Workflows"]),
    ("ci-linux-display-optional", "the Ubuntu job lets the embedding tests skip without a display (MOR-13)",
     ".github/workflows/ci.yml", CI_TEST_LINUX, CI_TEST_LINUX.replace('        env:\n          MOR_REQUIRE_DISPLAY: "1"\n', ""), ["py/Workflows"]),
    ("ci-windows-display-optional", "the Windows job lets the embedding tests skip without a window (MOR-13)",
     ".github/workflows/ci.yml", CI_TEST_WINDOWS, CI_TEST_WINDOWS.replace('          MOR_REQUIRE_DISPLAY: "1"\n', ""), ["py/Workflows"]),
    ("ci-inventory-skipped", "the Ubuntu job does not check that every test target ran (MOR-13)",
     ".github/workflows/ci.yml", "        run: python3 scripts/check_test_inventory.py test.log\n", "        run: true\n", ["py/Workflows"]),
    ("ci-about-without-cli", "CI installs cargo-about without the feature that builds its command (MOR-13)",
     ".github/workflows/ci.yml", "          cargo install --locked --features cli cargo-about@0.9.2", "          cargo install --locked cargo-about@0.9.2", ["py/Workflows"]),
    ("ci-action-by-tag", "an action is pinned to a tag instead of a commit (MOR-13)",
     ".github/workflows/release.yml", "uses: softprops/action-gh-release@4b16ca36ffa01f3b44351ceb81325d21f48602d5 # v3.1.1", "uses: softprops/action-gh-release@v3.1.1", ["py/Workflows"]),
    ("release-stale-ci", "a green CI run for another commit lets a release through (MOR-13)",
     "scripts/release/check_ci.py", 'for_commit = [r for r in runs if isinstance(r, dict) and r.get("headSha") == sha]', "for_commit = [r for r in runs if isinstance(r, dict)]", ["py/CheckCi"]),
    ("release-unfinished-ci", "an unfinished CI run counts as green (MOR-13)",
     "scripts/release/check_ci.py", 'if status != "completed":', 'if status != "completed" and status is None:', ["py/CheckCi"]),
    ("release-failed-ci", "a failed CI run counts as green (MOR-13)",
     "scripts/release/check_ci.py", 'if conclusion != "success":', 'if conclusion != "success" and conclusion is None:', ["py/CheckCi"]),
    ("release-pull-request-ci", "a green pull-request run counts for a release (MOR-13)",
     "scripts/release/check_ci.py", 'mine = [r for r in for_commit if r.get("event") == "push"]', "mine = for_commit", ["py/CheckCi"]),
    ("release-tag-conflict", "an existing target tag does not stop a release (MOR-13)",
     "scripts/release/resolve_version.sh", '    fail "tag ${tag} already exists"', '    echo "tag ${tag} already exists" >&2', ["py/ResolveVersion"]),
    ("release-tag-elsewhere", "a tag that points at another commit is released (MOR-13)",
     "scripts/release/resolve_version.sh", '  [ "$tagged" = "$commit" ] || fail', '  [ "$tagged" = "$commit" ] || echo', ["py/ResolveVersion"]),
    ("release-bad-stamp", "a version stamp that did not land goes unnoticed (MOR-13)",
     "scripts/release/stamp_version.sh", 'if [ "$stamped" != "$version" ]; then', 'if [ "$stamped" != "$version" ] && false; then', ["py/StampVersion"]),
    ("release-lock-unchecked", "the lockfile is not compared after the stamp (MOR-13)",
     "scripts/release/stamp_version.sh", '"$python" "$here/verify_lock.py" "$before" Cargo.lock "$version"\n', "", ["py/StampVersion"]),
    ("release-lock-checksum", "a changed checksum in the lockfile goes unnoticed (MOR-13)",
     "scripts/release/verify_lock.py", '        if a.get("checksum") != b.get("checksum"):', '        if a.get("checksum") != b.get("checksum") and False:', ["py/VerifyLock"]),
    ("release-lock-added", "an external package added by the stamp goes unnoticed (MOR-13)",
     "scripts/release/verify_lock.py", '        problems.append(f"external package added or changed: {key[0]} {key[1]}")', "        pass", ["py/VerifyLock"]),
    ("release-dry-run", "a dry run reaches the publishing job (MOR-13)",
     ".github/workflows/release.yml", "    if: needs.version.outputs.dry_run != 'true'\n", "", ["py/Workflows"]),
    ("pins-loose", "a caret requirement passes the pin check (MOR-13)",
     "scripts/check_pins.py", 'EXACT = re.compile(r"^=\\d+\\.\\d+\\.\\d+(-[0-9A-Za-z.-]+)?$")', 'EXACT = re.compile(r"^[=^]?\\d+\\.\\d+\\.\\d+(-[0-9A-Za-z.-]+)?$")', ["py/Pins"]),
    ("pins-git-source", "a package from a Git source anywhere in the graph passes the pin check (MOR-13)",
     "scripts/check_pins.py", "            if source != CRATES_IO:", "            if source != CRATES_IO and False:", ["py/Pins"]),
    ("mutation-stale-copy", "the private copy keeps a file a killed run left mutated (MOR-13)",
     "scripts/mutation_check.py", "        if not target.is_file() " "or target.read_bytes() != data:", "        if not target.is_file():", ["py/MutationHarness"]),
    ("mutation-missing-pattern", "a mutation whose pattern is not in the file is not reported (MOR-13)",
     "scripts/mutation_check.py", "        if count != 1:\n            problems.append(", "        if count > 1:\n            problems.append(", ["py/MutationHarness"]),
]


def package_of(guards):
    """The one prefix all guards of a mutation share."""
    prefixes = {g.split("/", 1)[0] for g in guards}
    if len(prefixes) != 1 or not prefixes <= set(PACKAGES) | {"py"}:
        raise ValueError(f"guards {guards} must share one known prefix")
    return prefixes.pop()


def command(guards, offline=False):
    """The command that runs `guards`: (argv, the text shown in the report)."""
    prefix = package_of(guards)
    targets = [g.split("/", 1)[1] for g in guards]
    if prefix == "py":
        return [sys.executable, "scripts/test_release_scripts.py"] + targets, "python3 scripts/test_release_scripts.py " + " ".join(targets)
    args = ["-p", PACKAGES[prefix][0]]
    for t in targets:
        args += ["--lib"] if t == "lib" else ["--test", t]
    # Every target of the guard runs even when an earlier one fails, so the report names every test that noticed.
    return ["cargo", "test", "--locked"] + (["--offline"] if offline else []) + ["--no-fail-fast"] + args, "cargo test --locked --no-fail-fast " + " ".join(args)


def missing_targets(guards, tree):
    """Guards whose test target is not in `tree` (a suite that has not been written yet)."""
    prefix = package_of(guards)
    if prefix == "py":
        return []
    return [g for g in guards if not g.endswith("/lib") and not (tree / PACKAGES[prefix][1] / "tests" / (g.split("/", 1)[1] + ".rs")).is_file()]


def core_targets(tree):
    """Every guard of the core that exists in `tree`: its unit tests and all its test targets."""
    return ["core/lib"] + [f"core/{f.stem}" for f in sorted((tree / "crates" / "core" / "tests").glob("*.rs"))]


def run(argv, tree, target_dir, timeout):
    """Runs a guard in `tree`. Returns (exit code or None after a timeout, output)."""
    env = dict(os.environ, CARGO_TARGET_DIR=str(target_dir), CARGO_TERM_COLOR="never")
    p = subprocess.Popen(argv, cwd=tree, env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding="utf-8", errors="replace", start_new_session=True)
    try:
        out, _ = p.communicate(timeout=timeout)
        return p.returncode, out
    except subprocess.TimeoutExpired:
        # The test executables are grandchildren: end the whole group.
        try:
            os.killpg(p.pid, signal.SIGKILL)
        except (ProcessLookupError, PermissionError):
            p.kill()
        out, _ = p.communicate()
        return None, out


def judge(argv, code, out):
    """Returns (verdict, failed tests) for the run of a guard on a mutated tree."""
    if code is None:
        return "KILLED (the guard did not finish in time)", []
    if argv[0] != "cargo":
        failed = re.findall(r"^(?:FAIL|ERROR): (\w+)", out, re.M)
        ran = bool(re.search(r"^Ran \d+ tests?", out, re.M))
        if "SyntaxError" in out or "ImportError" in out or not ran:
            return "INVALID (mutant does not build)", []
    else:
        failed = re.findall(r"^test (\S+) \.\.\. FAILED", out, re.M)
        if "error[E" in out or "could not compile" in out or "error: " in out.split("Running")[0]:
            return "INVALID (mutant does not build)", []
    if code != 0 and failed:
        return "KILLED", failed
    if code != 0:
        return "INVALID (the run failed without a failing test)", []
    return "SURVIVED", []


def passes(argv, code, out):
    """`True` if a guard ran at least one test and all passed (the unmutated baseline)."""
    if code != 0:
        return False
    if argv[0] != "cargo":
        ran = re.search(r"^Ran (\d+) tests?", out, re.M)
        return ran is not None and int(ran.group(1)) > 0
    return sum(int(n) for n in re.findall(r"test result: ok\. (\d+) passed", out)) > 0


def pattern_problems(mutations, tree):
    """What is wrong with the list itself: a name used twice, a pattern that does not occur exactly once, a mutation that changes nothing, guards that cannot be run together."""
    problems = []
    names = [m[0] for m in mutations]
    for name in sorted({n for n in names if names.count(n) > 1}):
        problems.append(f"{name}: the name is used {names.count(name)} times")
    for name, _what, rel, old, new, guards in mutations:
        path = tree / rel
        if not path.is_file():
            problems.append(f"{name}: {rel} does not exist")
            continue
        count = path.read_text(encoding="utf-8").count(old)
        if count != 1:
            problems.append(f"{name}: pattern found {count} times in {rel}")
        if old == new:
            problems.append(f"{name}: the mutation changes nothing")
        try:
            package_of(guards)
        except ValueError as e:
            problems.append(f"{name}: {e}")
    return problems


SKIPPED_DIRS = {".git", "dist", "artifacts", "__pycache__", "node_modules"}


def source_files(root):
    """The files of the repository at `root`, relative: tracked, and untracked but not ignored."""
    listed = subprocess.run(["git", "ls-files", "-z", "--cached", "--others", "--exclude-standard"], cwd=root, capture_output=True)
    if listed.returncode == 0 and listed.stdout:
        names = [n.decode("utf-8", errors="surrogateescape") for n in listed.stdout.split(b"\0") if n]
        return sorted(n for n in names if (root / n).is_file())
    # Not a git checkout (an unpacked archive, a copy): everything but build output.
    out = []
    for folder, dirs, files in os.walk(root):
        dirs[:] = [d for d in dirs if d not in SKIPPED_DIRS and not d.startswith("target")]
        out += [(Path(folder) / f).relative_to(root).as_posix() for f in files]
    return sorted(out)


def sync_tree(root, tree):
    """Makes `tree` a copy of the files of `root`. Returns (files written, files removed, digest).

    Only files whose bytes differ are written, so cargo's cache for the copy stays valid, and a
    file that an interrupted run left mutated is put right. `root` is only read."""
    names = source_files(root)
    wanted = set(names)
    written = removed = 0
    digest = hashlib.sha256()
    tree.mkdir(parents=True, exist_ok=True)
    for name in names:
        data = (root / name).read_bytes()
        digest.update(name.encode("utf-8", errors="surrogateescape") + b"\0" + hashlib.sha256(data).digest())
        target = tree / name
        if not target.is_file() or target.read_bytes() != data:
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
            shutil.copymode(root / name, target)
            written += 1
    for folder, dirs, files in os.walk(tree):
        dirs[:] = [d for d in dirs if d != ".git"]
        for f in files:
            path = Path(folder) / f
            if path.relative_to(tree).as_posix() not in wanted:
                path.unlink()
                removed += 1
    return written, removed, digest.hexdigest()


def head_commit(root):
    """The commit of the tree, and whether it differs from it (changed or untracked files)."""
    head = subprocess.run(["git", "rev-parse", "HEAD"], cwd=root, capture_output=True, encoding="utf-8", errors="replace").stdout.strip()
    dirty = subprocess.run(["git", "status", "--porcelain"], cwd=root, capture_output=True, encoding="utf-8", errors="replace").stdout.strip()
    return head or "unknown", bool(dirty)


def report(rows, source, how):
    """The report: one row per mutation, in the order of the list."""
    commit, dirty, digest = source
    lines = [
        "# Mutation checks",
        "",
        f"Produced by {how} from commit `{commit}`{' with uncommitted changes' if dirty else ''} (digest of the copied tree `{digest[:16]}`).",
        "Each row breaks one place in production code (the engine, an adapter, a test support file, a release script or a",
        "workflow) in a private copy of the tree, runs the guard, and puts the file back. KILLED means a test of the",
        "guard failed, as it must; the last column names it. Every guard passed on the unmutated copy first. A mutant",
        "that does not build is INVALID, never KILLED. SURVIVED means the guard still passed: analysed below.",
        "NOT RUN means the guard's test target does not exist yet.",
        "",
        "| # | Mutation | File | Behaviour removed | Guard | Result | Failing test |",
        "|---:|---|---|---|---|---|---|",
    ]
    for i, (name, what, rel, shown, verdict, failed) in enumerate(rows, 1):
        lines.append(f"| {i} | `{name}` | `{rel}` | {what} | `{shown}` | {verdict} | {failed} |")
    killed = sum(1 for r in rows if r[4].startswith("KILLED"))
    survived = sum(1 for r in rows if r[4].startswith("SURVIVED"))
    not_run = sum(1 for r in rows if r[4].startswith("NOT RUN"))
    other = len(rows) - killed - survived - not_run
    lines += ["", f"{killed} of {len(rows)} mutations killed, {survived} survived, {not_run} not run, {other} invalid. The tree the copy was made from was never written to."]
    return "\n".join(lines) + "\n", killed


KEPT = "<!-- Everything from this line on is written by hand; `scripts/mutation_check.py --out` keeps it. -->"


def write_report(out_path, text):
    """Writes the generated table to `out_path`, keeping the hand-written analysis that follows the `KEPT` line."""
    kept = ""
    if out_path.is_file():
        old = out_path.read_text(encoding="utf-8")
        if KEPT in old:
            kept = old[old.index(KEPT):]
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(text + ("\n" + kept if kept else ""), encoding="utf-8")


def merge(files, out_path, wanted=None):
    """One report from the row files of several shards. `wanted`: the names the run was asked for
    (all of the list when it is not given); one of them without a result makes the run incomplete."""
    by_name = {}
    sources, seconds = set(), 0.0
    for f in files:
        data = json.loads(Path(f).read_text(encoding="utf-8"))
        sources.add(tuple(data["source"]))
        seconds = max(seconds, data.get("seconds", 0.0))
        for row in data["rows"]:
            by_name[row[0]] = tuple(row)
    if len(sources) != 1:
        print(f"the shards ran on different trees: {sorted(sources)}", file=sys.stderr)
        return 2
    rows = [by_name[m[0]] for m in MUTATIONS if m[0] in by_name]
    absent = [m[0] for m in MUTATIONS if m[0] not in by_name]
    how = f"`python3 scripts/mutation_check.py` in {len(files)} private copies (shards), merged,"
    text, killed = report(rows, next(iter(sources)), how)
    if absent:
        text += f"\n{len(absent)} mutations of the list were not part of this run: " + ", ".join(f"`{n}`" for n in absent) + ".\n"
    if out_path:
        write_report(out_path, text)
    print(f"{killed}/{len(rows)} killed; {len(absent)} of the list not part of the run; slowest shard {seconds:.0f} s")
    if wanted is None:
        # Merged by hand: only the whole list is a complete run.
        return 0 if killed == len(rows) and not absent else 1
    lost = sorted(set(wanted) - set(by_name))
    if lost:
        print(f"no result for {len(lost)} mutations that were asked for: {', '.join(lost)}", file=sys.stderr)
        return 2
    return 0 if killed == len(rows) else 1


def option(argv, name, default=None):
    return argv[argv.index(name) + 1] if name in argv else default


def selected(argv):
    """The mutations the command line asks for, with their index in the list."""
    only = option(argv, "--only")
    scope = option(argv, "--scope")
    shard = option(argv, "--shard")
    chosen = list(enumerate(MUTATIONS))
    if only:
        names = only.split(",")
        unknown = sorted(set(names) - {m[0] for m in MUTATIONS})
        if unknown:
            raise ValueError(f"--only: no mutation is called {', '.join(unknown)}")
        chosen = [(i, m) for i, m in chosen if m[0] in names]
    if scope:
        scopes = set(scope.split(","))
        if not scopes <= set(PACKAGES) | {"py"}:
            raise ValueError(f"--scope takes a comma-separated subset of {sorted(set(PACKAGES) | {'py'})}")
        chosen = [(i, m) for i, m in chosen if package_of(m[5]) in scopes]
    if shard:
        k, n = (int(x) for x in shard.split("/"))
        if not 0 <= k < n:
            raise ValueError("--shard K/N needs 0 <= K < N")
        chosen = [(i, m) for position, (i, m) in enumerate(chosen) if position % n == k]
    return chosen


def run_jobs(argv, jobs, work, out_path):
    """Runs the selection in `jobs` private copies at once and merges their results."""
    passed = [a for i, a in enumerate(argv) if a not in ("--jobs", "--out", "--work") and (i == 0 or argv[i - 1] not in ("--jobs", "--out", "--work"))]
    children, row_files = [], []
    for k in range(jobs):
        rows = work / f"rows-{k}.json"
        if rows.exists():
            rows.unlink()
        row_files.append(rows)
        log = open(work / f"shard-{k}.log", "w", encoding="utf-8")
        cmd = [sys.executable, str(Path(__file__).resolve())] + passed + ["--shard", f"{k}/{jobs}", "--work", str(work / f"shard-{k}"), "--rows", str(rows)]
        children.append((subprocess.Popen(cmd, stdout=log, stderr=subprocess.STDOUT), log))
    worst = 0
    for k, (child, log) in enumerate(children):
        code = child.wait()
        log.close()
        print(f"shard {k}/{jobs}: exit {code} (log: {work / f'shard-{k}.log'})", flush=True)
        worst = max(worst, code)
    done = [str(f) for f in row_files if f.exists()]
    if worst >= 2 or len(done) != jobs:
        print("a shard did not finish; nothing was merged", file=sys.stderr)
        return 2
    return merge(done, out_path, wanted=[m[0] for _, m in selected(passed)])


def main():
    # What is printed holds non-ASCII text; the locale does not get to choose its encoding.
    for stream in (sys.stdout, sys.stderr):
        if hasattr(stream, "reconfigure"):
            stream.reconfigure(encoding="utf-8", errors="replace")
    argv = sys.argv[1:]
    out_path = Path(option(argv, "--out")).resolve() if "--out" in argv else None
    if "--check" in argv:
        problems = pattern_problems(MUTATIONS, ROOT)
        for p in problems:
            print(p)
        print(f"{len(MUTATIONS)} mutations, {'all patterns found exactly once' if not problems else 'PROBLEMS above'}")
        return 2 if problems else 0
    if "--merge" in argv:
        files = [a for a in argv[argv.index("--merge") + 1:] if a.endswith(".json")]
        if not files:
            print("--merge needs the row files (.json) of the shards", file=sys.stderr)
            return 2
        return merge(files, out_path)
    try:
        chosen = selected(argv)
        timeout = float(option(argv, "--timeout", "900"))
        jobs = int(option(argv, "--jobs", "1"))
    except ValueError as e:
        print(e, file=sys.stderr)
        return 2
    work = Path(option(argv, "--work", str(ROOT / "target" / "mutation"))).resolve()
    rows_path = Path(option(argv, "--rows")).resolve() if "--rows" in argv else None
    offline = "--offline" in argv
    widen = "--no-widen" not in argv
    if out_path and ("--only" in argv or "--shard" in argv or "--scope" in argv):
        print("--out records a complete run: it cannot be combined with --only, --scope or --shard (use --rows, then --merge)", file=sys.stderr)
        return 2
    if work == ROOT or ROOT in work.parents and work.relative_to(ROOT).parts[0] != "target":
        print("--work must be outside the repository or under its target/ directory", file=sys.stderr)
        return 2
    work.mkdir(parents=True, exist_ok=True)
    if jobs > 1:
        return run_jobs(argv, jobs, work, out_path)

    tree, target_dir = work / "tree", work / "target"
    written, removed, digest = sync_tree(ROOT, tree)
    commit, dirty = head_commit(ROOT)
    source = (commit, dirty, digest)
    print(f"private copy {tree}: {written} files written, {removed} removed; commit {commit[:12]}{' + uncommitted changes' if dirty else ''}, digest {digest[:16]}", flush=True)
    # The list must fit the tree before anything is run: a pattern that is not there is an error of the list.
    problems = pattern_problems([m for _, m in chosen], tree)
    if problems:
        for p in problems:
            print(p, file=sys.stderr)
        print("the mutation list does not fit this tree; nothing was run", file=sys.stderr)
        return 2

    started = time.time()
    baselines = {}

    def baseline(guards):
        key = tuple(guards)
        if key not in baselines:
            argv_, _ = command(guards, offline)
            code, out = run(argv_, tree, target_dir, timeout)
            baselines[key] = passes(argv_, code, out)
            if not baselines[key]:
                print(f"baseline of {' '.join(guards)} does not pass:\n" + "\n".join(out.splitlines()[-25:]), flush=True)
        return baselines[key]

    def mutated_run(path, original, mutated, guards):
        argv_, _ = command(guards, offline)
        try:
            path.write_text(mutated, encoding="utf-8")
            code, out = run(argv_, tree, target_dir, timeout)
        finally:
            path.write_text(original, encoding="utf-8")
        if path.read_text(encoding="utf-8") != original:
            raise RuntimeError(f"{path} was not restored")
        return judge(argv_, code, out)

    def interrupted(signum, _frame):
        raise KeyboardInterrupt(f"signal {signum}")

    for name in ("SIGTERM", "SIGHUP"):
        if hasattr(signal, name):
            signal.signal(getattr(signal, name), interrupted)

    rows = []
    for _index, (name, what, rel, old, new, guards) in chosen:
        _, shown = command(guards)
        absent = missing_targets(guards, tree)
        if absent:
            verdict, failed = f"NOT RUN (the guard does not exist yet: {', '.join(g.split('/', 1)[1] for g in absent)})", []
        elif not baseline(guards):
            verdict, failed = "INVALID (the guard does not pass, or runs nothing, without the mutation)", []
        else:
            path = tree / rel
            original = path.read_text(encoding="utf-8")
            t0 = time.time()
            verdict, failed = mutated_run(path, original, original.replace(old, new), guards)
            if verdict == "SURVIVED" and widen and package_of(guards) == "core":
                wider = core_targets(tree)
                if set(wider) - set(guards) and baseline(wider):
                    second, caught = mutated_run(path, original, original.replace(old, new), wider)
                    if second.startswith("KILLED"):
                        verdict = "SURVIVED its guard; killed by the rest of the core suite: " + (", ".join(sorted(set(caught)))[:160] or "timeout")
                    else:
                        verdict = "SURVIVED every test target of the core"
            print(f"{name}: {verdict} [{time.time() - t0:.0f} s] {', '.join(failed[:2])}", flush=True)
        if verdict.startswith(("NOT RUN", "INVALID (the guard")):
            print(f"{name}: {verdict}", flush=True)
        rows.append((name, what, rel, shown, verdict, ", ".join(sorted(set(failed)))[:160]))

    # The copy holds the unmutated files again (each was compared right after its run), and the
    # tree it was made from was only ever read.
    if rows_path:
        rows_path.parent.mkdir(parents=True, exist_ok=True)
        rows_path.write_text(json.dumps({"source": source, "seconds": time.time() - started, "rows": rows}, indent=1), encoding="utf-8")
    text, killed = report(rows, source, "`python3 scripts/mutation_check.py`")
    if out_path:
        write_report(out_path, text)
    print(f"{killed}/{len(rows)} killed in {time.time() - started:.0f} s")
    return 0 if killed == len(rows) else 1


if __name__ == "__main__":
    sys.exit(main())
