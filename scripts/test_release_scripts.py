#!/usr/bin/env python3
"""Tests of the release logic in scripts/release/ and of scripts/check_test_inventory.py.

    python3 scripts/test_release_scripts.py            # the script logic (no network, no cargo)
    python3 scripts/test_release_scripts.py --package  # also: a real package with wrong expectations

Each test runs the real script the Release workflow runs, in a throw-away git repository or on
real files, and checks both that the good case passes and that each bad case fails closed.
Nothing here touches the network, a remote, or this repository's tags.
"""
import contextlib
import io
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
REL = ROOT / "scripts" / "release"
sys.path.insert(0, str(REL))
sys.path.insert(0, str(ROOT / "scripts"))
import check_ci  # noqa: E402
import check_pins  # noqa: E402
import check_test_inventory  # noqa: E402
import verify_lock  # noqa: E402

BASH = shutil.which("bash")


def git(cwd, *args):
    env = dict(os.environ, GIT_AUTHOR_NAME="t", GIT_AUTHOR_EMAIL="t@example.invalid", GIT_COMMITTER_NAME="t", GIT_COMMITTER_EMAIL="t@example.invalid")
    return subprocess.run(["git", "-c", "init.defaultBranch=main", "-c", "tag.gpgSign=false", "-c", "commit.gpgSign=false", *args], cwd=cwd, env=env, capture_output=True, encoding="utf-8", errors="replace", check=True).stdout.strip()


class Repo:
    """A throw-away repository with a Cargo.toml like this workspace's."""

    def __init__(self, version="0.1.0"):
        self.dir = Path(tempfile.mkdtemp(prefix="mor-release-test-"))
        (self.dir / "Cargo.toml").write_text(
            '[workspace]\nmembers = []\n\n[workspace.package]\nversion = "%s"\nedition = "2021"\n\n[workspace.dependencies]\nserde = { version = "=1.0.230" }\n' % version
        , encoding="utf-8")
        git(self.dir, "init", "-q")
        git(self.dir, "add", "-A")
        git(self.dir, "commit", "-q", "-m", "one")
        self.sha = git(self.dir, "rev-parse", "HEAD")

    def commit(self, text="x"):
        (self.dir / "file").write_text(text, encoding="utf-8")
        git(self.dir, "add", "-A")
        git(self.dir, "commit", "-q", "-m", text)
        return git(self.dir, "rev-parse", "HEAD")

    def tag(self, name, annotated=False, at=None):
        args = ["tag"] + (["-a", "-m", name] if annotated else []) + [name] + ([at] if at else [])
        git(self.dir, *args)

    def resolve(self, **env):
        out = self.dir / "out.txt"
        if out.exists():
            out.unlink()
        full = dict(os.environ, GITHUB_OUTPUT=str(out))
        for k in ("EVENT_NAME", "INPUT_BUMP", "INPUT_DRY_RUN", "REF_NAME", "SHA"):
            full.pop(k, None)
        full.update(env)
        p = subprocess.run([BASH, str(REL / "resolve_version.sh")], cwd=self.dir, env=full, capture_output=True, encoding="utf-8", errors="replace")
        values = dict(line.split("=", 1) for line in out.read_text(encoding="utf-8").splitlines()) if out.exists() else {}
        return p.returncode, values, p.stderr

    def close(self):
        shutil.rmtree(self.dir, ignore_errors=True)


class ResolveVersion(unittest.TestCase):
    def setUp(self):
        self.repo = Repo()
        self.addCleanup(self.repo.close)

    def dispatch(self, bump="patch", dry="false", sha=None):
        return self.repo.resolve(EVENT_NAME="workflow_dispatch", INPUT_BUMP=bump, INPUT_DRY_RUN=dry, SHA=sha or self.repo.sha)

    def test_first_dispatch_bumps_the_cargo_version(self):
        code, v, err = self.dispatch()
        self.assertEqual(code, 0, err)
        self.assertEqual(v, {"tag": "v0.1.1", "version": "0.1.1", "ref": self.repo.sha, "sha": self.repo.sha, "prerelease": "false", "dry_run": "false"})
        self.assertEqual(self.dispatch("minor")[1]["version"], "0.2.0")
        self.assertEqual(self.dispatch("major")[1]["version"], "1.0.0")
        self.assertEqual(git(self.repo.dir, "tag", "-l"), "", "resolving creates no tag")

    def test_dispatch_bumps_from_the_highest_stable_tag(self):
        for t in ("v0.1.0", "v0.9.0", "v0.10.2", "v0.10.3-rc.1", "v1.0.0-beta.2", "vnext", "v2", "v0.10.2.1"):
            self.repo.tag(t)
        self.assertEqual(self.dispatch("patch")[1]["version"], "0.10.3", "0.10.2 is the highest stable tag (not 0.9.0, not a prerelease)")
        self.assertEqual(self.dispatch("minor")[1]["version"], "0.11.0")
        self.assertEqual(self.dispatch("major")[1]["version"], "1.0.0")

    def test_dry_run_is_reported_and_validated(self):
        code, v, _ = self.dispatch(dry="true")
        self.assertEqual((code, v["dry_run"]), (0, "true"))
        self.assertNotEqual(self.dispatch(dry="yes")[0], 0)

    def test_an_existing_target_tag_is_refused(self):
        # The target is always above the highest stable tag, so it can only already exist if a
        # tag appeared after the tags were listed (a concurrent release). Simulate exactly that:
        # the listing sees no tags, the existence check does.
        r = Repo("0.5.0")
        self.addCleanup(r.close)
        r.tag("v0.5.1")
        shim = r.dir / "shim"
        shim.mkdir()
        real = shutil.which("git")
        (shim / "git").write_text('#!/usr/bin/env bash\nif [ "$1" = "tag" ] && [ "$2" = "-l" ]; then exit 0; fi\nexec "%s" "$@"\n' % real, encoding="utf-8")
        (shim / "git").chmod(0o755)
        code, v, err = r.resolve(EVENT_NAME="workflow_dispatch", INPUT_BUMP="patch", INPUT_DRY_RUN="false", SHA=r.sha, PATH=f"{shim}{os.pathsep}{os.environ['PATH']}")
        self.assertNotEqual(code, 0, "an existing target tag must stop the release")
        self.assertIn("tag v0.5.1 already exists", err)
        self.assertEqual(v, {}, "nothing is written to the outputs on failure")
        # Without the race the same repository simply moves on to the next version.
        code, v, err = r.resolve(EVENT_NAME="workflow_dispatch", INPUT_BUMP="patch", INPUT_DRY_RUN="false", SHA=r.sha)
        self.assertEqual((code, v.get("version")), (0, "0.5.2"), err)

    def test_bad_dispatch_inputs_are_refused(self):
        self.assertNotEqual(self.dispatch("huge")[0], 0)
        self.assertNotEqual(self.dispatch(sha="deadbeef")[0], 0, "a short hash")
        self.assertNotEqual(self.dispatch(sha="0" * 40)[0], 0, "a commit that is not in the checkout")
        self.assertNotEqual(self.repo.resolve(EVENT_NAME="schedule", SHA=self.repo.sha)[0], 0)
        self.assertNotEqual(self.repo.resolve(EVENT_NAME="pull_request", SHA=self.repo.sha)[0], 0)
        self.assertNotEqual(self.repo.resolve(SHA=self.repo.sha)[0], 0, "no event name")
        (self.repo.dir / "Cargo.toml").write_text("[workspace]\nmembers = []\n", encoding="utf-8")
        self.assertNotEqual(self.dispatch()[0], 0, "no version to bump")

    def test_tag_push_uses_the_tag_and_validates_it(self):
        self.repo.tag("v0.1.0")
        code, v, err = self.repo.resolve(EVENT_NAME="push", REF_NAME="v0.1.0", SHA=self.repo.sha)
        self.assertEqual(code, 0, err)
        self.assertEqual(v, {"tag": "v0.1.0", "version": "0.1.0", "ref": "v0.1.0", "sha": self.repo.sha, "prerelease": "false", "dry_run": "false"})
        self.repo.tag("v1.2.3-rc.1")
        code, v, _ = self.repo.resolve(EVENT_NAME="push", REF_NAME="v1.2.3-rc.1", SHA=self.repo.sha)
        self.assertEqual((code, v["version"], v["prerelease"]), (0, "1.2.3-rc.1", "true"))
        # An annotated tag is resolved to its commit.
        self.repo.tag("v2.0.0", annotated=True)
        code, v, err = self.repo.resolve(EVENT_NAME="push", REF_NAME="v2.0.0", SHA=self.repo.sha)
        self.assertEqual((code, v.get("sha")), (0, self.repo.sha), err)

    def test_malformed_tags_are_refused(self):
        for bad in ("v1", "v1.2", "v1.2.3.4", "v01.2.3", "v1.2.3-", "v1.2.3+build", "v1.2.x", "1.2.3", "release-1.2.3", "v1.2.3 ", "v1.2.3-rc_1", "v"):
            try:
                self.repo.tag(bad)
            except subprocess.CalledProcessError:
                pass  # git itself refuses some of these names
            code, v, _ = self.repo.resolve(EVENT_NAME="push", REF_NAME=bad, SHA=self.repo.sha)
            self.assertNotEqual(code, 0, f"{bad!r} was accepted")
            self.assertEqual(v, {})

    def test_a_tag_that_points_elsewhere_or_does_not_exist_is_refused(self):
        self.repo.tag("v0.3.0")
        newer = self.repo.commit("two")
        code, _, err = self.repo.resolve(EVENT_NAME="push", REF_NAME="v0.3.0", SHA=newer)
        self.assertNotEqual(code, 0)
        self.assertIn("points at", err)
        self.assertNotEqual(self.repo.resolve(EVENT_NAME="push", REF_NAME="v0.4.0", SHA=newer)[0], 0, "a tag that is not there")


SHA_A = "a" * 40
SHA_B = "b" * 40


def run(sha, status="completed", conclusion="success", created="2026-12-11T10:00:00Z", ident=1, event="push"):
    return {"databaseId": ident, "headSha": sha, "status": status, "conclusion": conclusion, "createdAt": created, "event": event}


class CheckCi(unittest.TestCase):
    def test_a_green_run_for_the_exact_commit_passes(self):
        ok, msg = check_ci.decide([run(SHA_A)], SHA_A)
        self.assertTrue(ok, msg)

    def test_missing_runs_fail(self):
        self.assertFalse(check_ci.decide([], SHA_A)[0])
        self.assertFalse(check_ci.decide(None, SHA_A)[0])
        self.assertFalse(check_ci.decide({"headSha": SHA_A}, SHA_A)[0])

    def test_a_green_run_for_another_commit_is_stale(self):
        ok, msg = check_ci.decide([run(SHA_B), run(SHA_B, ident=2)], SHA_A)
        self.assertFalse(ok)
        self.assertIn("no CI run for", msg)

    def test_failed_cancelled_and_unfinished_runs_fail(self):
        cases = (
            ("completed", "failure"),
            ("completed", "cancelled"),
            ("completed", "skipped"),
            ("completed", None),
            ("in_progress", None),
            ("queued", None),
            ("completed", "timed_out"),
            # Inconsistent data must not pass either: a run that is not finished is not green,
            # whatever its conclusion field says.
            ("in_progress", "success"),
            ("queued", "success"),
            (None, "success"),
        )
        for status, conclusion in cases:
            self.assertFalse(check_ci.decide([run(SHA_A, status, conclusion)], SHA_A)[0], (status, conclusion))

    def test_only_a_run_on_a_push_counts(self):
        # A pull-request run is filed under the branch's head commit but tested the merge with
        # the base branch: not the tree a tag on that commit releases.
        for event in ("pull_request", "pull_request_target", "workflow_dispatch", "schedule", None):
            ok, msg = check_ci.decide([run(SHA_A, event=event)], SHA_A)
            self.assertFalse(ok, f"a green {event} run was accepted")
            self.assertIn("push", msg)
        # A green pull-request run does not rescue a failed push run, nor hide a green one.
        red_push = run(SHA_A, "completed", "failure", created="2026-12-11T10:00:00Z", ident=1)
        green_pr = run(SHA_A, created="2026-12-11T11:00:00Z", ident=2, event="pull_request")
        self.assertFalse(check_ci.decide([red_push, green_pr], SHA_A)[0])
        red_pr = run(SHA_A, "completed", "failure", created="2026-12-11T11:00:00Z", ident=2, event="pull_request")
        self.assertTrue(check_ci.decide([run(SHA_A), red_pr], SHA_A)[0])
        # A run list without the event field cannot be judged.
        bare = {k: v for k, v in run(SHA_A).items() if k != "event"}
        self.assertFalse(check_ci.decide([bare], SHA_A)[0])

    def test_the_newest_run_decides(self):
        old_green = run(SHA_A, created="2026-12-11T10:00:00Z", ident=1)
        new_red = run(SHA_A, "completed", "failure", created="2026-12-11T11:00:00Z", ident=2)
        new_running = run(SHA_A, "in_progress", None, created="2026-12-11T12:00:00Z", ident=3)
        self.assertFalse(check_ci.decide([old_green, new_red], SHA_A)[0], "a later failed re-run revokes an earlier pass")
        self.assertFalse(check_ci.decide([new_red, old_green], SHA_A)[0], "whatever order the list is in")
        self.assertFalse(check_ci.decide([old_green, new_running], SHA_A)[0], "a re-run in progress is not yet green")
        old_red = run(SHA_A, "completed", "failure", created="2026-12-11T09:00:00Z", ident=0)
        self.assertTrue(check_ci.decide([old_red, old_green, run(SHA_B, "completed", "failure", created="2026-12-11T13:00:00Z", ident=9)], SHA_A)[0])

    def test_command_line(self):
        def call(stdin, *args):
            return subprocess.run([sys.executable, str(REL / "check_ci.py"), *args], input=stdin, capture_output=True, encoding="utf-8", errors="replace").returncode

        self.assertEqual(call(json.dumps([run(SHA_A)]), "--sha", SHA_A), 0)
        self.assertEqual(call(json.dumps([run(SHA_B)]), "--sha", SHA_A), 1)
        self.assertEqual(call("not json", "--sha", SHA_A), 1)
        self.assertEqual(call("", "--sha", SHA_A), 1)
        self.assertEqual(call(json.dumps([run(SHA_A)]), "--sha", "abc"), 2)
        self.assertEqual(call(json.dumps([run(SHA_A)])), 2)


CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"


def metadata(deps, extra_packages=()):
    """`cargo metadata` output of a one-member workspace with the given dependencies."""
    member = {"name": "morphogenesis-core", "version": "0.1.0", "id": "path+file:///ws/crates/core#0.1.0", "source": None, "dependencies": list(deps)}
    serde = {"name": "serde", "version": "1.0.230", "id": f"{CRATES_IO}#serde@1.0.230", "source": CRATES_IO, "dependencies": []}
    return {"packages": [member, serde, *extra_packages], "workspace_members": [member["id"]]}


def dep(name="serde", req="=1.0.230", source=CRATES_IO, **more):
    return {"name": name, "req": req, "source": source, "kind": None, **more}


class Pins(unittest.TestCase):
    def test_exact_crates_io_pins_and_workspace_paths_pass(self):
        ok = metadata([dep(), dep("mor-editor", "*", None, path="/ws/crates/editor"), dep("x11rb", "=0.14.0", kind="dev", target="cfg(unix)")])
        self.assertEqual(check_pins.check(ok), [])
        self.assertEqual(check_pins.check(metadata([dep(req="=1.0.0-rc.1")])), [], "an exact pre-release is exact")

    def test_every_loose_requirement_is_refused(self):
        for req in ("1.0.230", "^1.0.230", "~1.0", "*", ">=1", "=1.0", "=1", "1", "", "=1.0.230, <2", ">=1.0.230, =1.0.230"):
            problems = check_pins.check(metadata([dep(req=req)]))
            self.assertEqual(len(problems), 1, f"`{req}` was accepted")
            self.assertIn("not an exact pin", problems[0])

    def test_git_other_registries_and_outside_paths_are_refused(self):
        git = "git+https://github.com/example/serde?rev=abc#abc"
        self.assertTrue(check_pins.check(metadata([dep(source=git)])), "a Git dependency")
        self.assertTrue(check_pins.check(metadata([dep(source="registry+https://example.invalid/index")])), "another registry")
        transitive = {"name": "evil", "version": "1.0.0", "id": f"{git}#evil@1.0.0", "source": git, "dependencies": []}
        problems = check_pins.check(metadata([dep()], [transitive]))
        self.assertEqual(len(problems), 1, "a Git source anywhere in the resolved graph")
        outside = {"name": "local", "version": "1.0.0", "id": "path+file:///elsewhere#1.0.0", "source": None, "dependencies": []}
        self.assertTrue(check_pins.check(metadata([dep()], [outside])), "a path package that is not a workspace member")

    def test_input_that_is_not_metadata_is_an_error_not_a_pass(self):
        def call(stdin):
            return subprocess.run([sys.executable, str(ROOT / "scripts" / "check_pins.py")], input=stdin, capture_output=True, encoding="utf-8", errors="replace").returncode

        self.assertEqual(call(json.dumps(metadata([dep()]))), 0)
        self.assertEqual(call(json.dumps(metadata([dep(req="1")]))), 1)
        self.assertEqual(call(""), 2)
        self.assertEqual(call("{}"), 2)
        self.assertEqual(call(json.dumps({"packages": [], "workspace_members": []})), 1, "an empty workspace proves nothing")

    def test_the_real_workspace_passes(self):
        # The check CI runs, on this repository (the step that used to match `resolver = "2"`).
        resolved = subprocess.run(["cargo", "metadata", "--format-version", "1", "--locked"], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")
        self.assertEqual(resolved.returncode, 0, resolved.stderr)
        self.assertEqual(check_pins.check(json.loads(resolved.stdout)), [])


LOCK = """# This file is automatically @generated by Cargo.
version = 4

[[package]]
name = "morphogenesis-core"
version = "0.1.0"
dependencies = [
 "serde",
 "serde_json",
]

[[package]]
name = "serde"
version = "1.0.230"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "aaaa"

[[package]]
name = "serde_json"
version = "1.0.157"
source = "registry+https://github.com/rust-lang/crates.io-index"
checksum = "bbbb"
dependencies = [
 "serde",
]

[[package]]
name = "xtask"
version = "0.1.0"
dependencies = [
 "morphogenesis-core",
]
"""


class VerifyLock(unittest.TestCase):
    def stamped(self, version="0.2.0"):
        return LOCK.replace('name = "morphogenesis-core"\nversion = "0.1.0"', f'name = "morphogenesis-core"\nversion = "{version}"').replace('name = "xtask"\nversion = "0.1.0"', f'name = "xtask"\nversion = "{version}"')

    def test_only_workspace_versions_changed(self):
        self.assertEqual(verify_lock.compare(LOCK, self.stamped(), "0.2.0"), [])
        self.assertEqual(verify_lock.compare(LOCK, LOCK, "0.1.0"), [], "stamping the version that is already there")

    def test_external_changes_are_refused(self):
        after = self.stamped()
        cases = {
            "version": after.replace('version = "1.0.230"', 'version = "1.0.231"'),
            "checksum": after.replace('checksum = "aaaa"', 'checksum = "cccc"'),
            "source": after.replace('name = "serde_json"\nversion = "1.0.157"\nsource = "registry+https://github.com/rust-lang/crates.io-index"', 'name = "serde_json"\nversion = "1.0.157"\nsource = "git+https://example.invalid/serde_json"'),
            "added": after + '\n[[package]]\nname = "sneaky"\nversion = "9.9.9"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "dddd"\n',
            "removed": after.replace('[[package]]\nname = "serde"\nversion = "1.0.230"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\nchecksum = "aaaa"\n\n', ""),
            "external deps": after.replace('checksum = "bbbb"\ndependencies = [\n "serde",\n]', 'checksum = "bbbb"\ndependencies = [\n "serde",\n "sneaky",\n]'),
        }
        for name, text in cases.items():
            self.assertNotEqual(verify_lock.compare(LOCK, text, "0.2.0"), [], f"a changed external {name} was accepted")

    def test_workspace_changes_other_than_the_version_are_refused(self):
        after = self.stamped()
        self.assertNotEqual(verify_lock.compare(LOCK, after, "0.3.0"), [], "the lock says 0.2.0, the release is 0.3.0")
        self.assertNotEqual(verify_lock.compare(LOCK, after.replace('name = "xtask"\nversion = "0.2.0"', 'name = "xtask"\nversion = "0.1.0"'), "0.2.0"), [], "one crate was not stamped")
        self.assertNotEqual(verify_lock.compare(LOCK, after.replace(' "serde",\n "serde_json",\n]', ' "serde",\n]'), "0.2.0"), [], "a workspace crate lost a dependency")
        self.assertNotEqual(verify_lock.compare(LOCK, after.replace('name = "xtask"', 'name = "ytask"'), "0.2.0"), [], "a workspace crate was renamed")
        self.assertNotEqual(verify_lock.compare(LOCK, "version = 4\n", "0.2.0"), [], "an empty lockfile")

    def test_the_real_lockfile_parses_and_matches_itself(self):
        text = (ROOT / "Cargo.lock").read_text(encoding="utf-8")
        packages = verify_lock.parse(text)
        own = sorted(p["name"] for p in packages if "source" not in p)
        self.assertEqual(own, ["morphogenesis-clap", "morphogenesis-core", "morphogenesis-editor", "morphogenesis-vst3", "xtask"])
        self.assertGreater(len(packages), 200)
        version = own and next(p["version"] for p in packages if p["name"] == "morphogenesis-core")
        self.assertEqual(verify_lock.compare(text, text, version), [])
        # No Git or path-registry sources anywhere in the graph.
        self.assertTrue(all(p.get("source", "registry+https://github.com/rust-lang/crates.io-index") == "registry+https://github.com/rust-lang/crates.io-index" for p in packages))

    def test_malformed_lockfiles_are_errors_not_passes(self):
        with tempfile.TemporaryDirectory() as d:
            a, b = Path(d) / "a.lock", Path(d) / "b.lock"
            a.write_text(LOCK, encoding="utf-8")
            b.write_text(LOCK + "\n[[package]]\nname = \"broken\"\n", encoding="utf-8")
            code = subprocess.run([sys.executable, str(REL / "verify_lock.py"), str(a), str(b), "0.1.0"], capture_output=True, encoding="utf-8", errors="replace").returncode
            self.assertEqual(code, 1)
            code = subprocess.run([sys.executable, str(REL / "verify_lock.py"), str(a), str(Path(d) / "missing.lock"), "0.1.0"], capture_output=True, encoding="utf-8", errors="replace").returncode
            self.assertEqual(code, 1)
            self.assertEqual(subprocess.run([sys.executable, str(REL / "verify_lock.py"), str(a), str(a), "0.1.0"], capture_output=True, encoding="utf-8", errors="replace").returncode, 0)


class StampVersion(unittest.TestCase):
    """Runs the real stamp script in a copy of a tiny workspace with a stand-in `cargo`."""

    def workspace(self, cargo_script):
        d = Path(tempfile.mkdtemp(prefix="mor-stamp-test-"))
        self.addCleanup(shutil.rmtree, d, True)
        (d / "Cargo.toml").write_text('[workspace]\nmembers = ["a"]\n\n[workspace.package]\nversion = "0.1.0"\nedition = "2021"\n\n[workspace.dependencies]\nserde = "=1.0.230"\n', encoding="utf-8")
        (d / "Cargo.lock").write_text(LOCK, encoding="utf-8")
        cargo = d / "fake-cargo"
        cargo.write_text("#!/usr/bin/env bash\n" + cargo_script, encoding="utf-8")
        cargo.chmod(0o755)
        return d, cargo

    def stamp(self, d, cargo, version):
        return subprocess.run([BASH, str(REL / "stamp_version.sh"), version], cwd=d, env=dict(os.environ, CARGO=str(cargo)), capture_output=True, encoding="utf-8", errors="replace")

    def test_a_clean_stamp(self):
        # What `cargo update --workspace` does: rewrite the workspace crates' versions.
        d, cargo = self.workspace('v=$(sed -n \'/^\\[workspace.package\\]/,/^\\[/{s/^version = "\\(.*\\)"$/\\1/p}\' Cargo.toml | head -1)\npython3 - "$v" <<\'PY\'\nimport re,sys\ns=open("Cargo.lock", encoding="utf-8").read()\nfor n in ("morphogenesis-core","xtask"):\n    s=s.replace(\'name = "%s"\\nversion = "0.1.0"\' % n, \'name = "%s"\\nversion = "%s"\' % (n, sys.argv[1]))\nopen("Cargo.lock", "w", encoding="utf-8").write(s)\nPY\n')
        p = self.stamp(d, cargo, "0.4.2")
        self.assertEqual(p.returncode, 0, p.stdout + p.stderr)
        self.assertIn('version = "0.4.2"', (d / "Cargo.toml").read_text(encoding="utf-8"))
        self.assertIn('serde = "=1.0.230"', (d / "Cargo.toml").read_text(encoding="utf-8"), "only the workspace version line is touched")
        self.assertIn('name = "xtask"\nversion = "0.4.2"', (d / "Cargo.lock").read_text(encoding="utf-8"))

    def test_a_lockfile_that_drifts_stops_the_build(self):
        d, cargo = self.workspace('sed -i \'s/version = "1.0.230"/version = "1.0.231"/\' Cargo.lock\n')
        p = self.stamp(d, cargo, "0.4.2")
        self.assertNotEqual(p.returncode, 0, "an external dependency changed during the stamp")
        self.assertIn("Cargo.lock changed beyond", p.stdout + p.stderr)

    def test_a_lockfile_that_was_not_refreshed_stops_the_build(self):
        d, cargo = self.workspace("exit 0\n")
        p = self.stamp(d, cargo, "0.4.2")
        self.assertNotEqual(p.returncode, 0, "the workspace crates still say 0.1.0")

    def test_a_stamp_that_does_not_land_stops_the_build(self):
        d, cargo = self.workspace("exit 0\n")
        (d / "Cargo.toml").write_text('[workspace]\nmembers = ["a"]\n\n[package]\nversion = "0.1.0"\n', encoding="utf-8")
        p = self.stamp(d, cargo, "0.4.2")
        self.assertNotEqual(p.returncode, 0)
        self.assertIn("version stamp failed", p.stdout + p.stderr)

    def test_bad_versions_are_refused_before_anything_is_touched(self):
        d, cargo = self.workspace("exit 0\n")
        before = (d / "Cargo.toml").read_text(encoding="utf-8")
        for bad in ("", "1.2", "v1.2.3", "1.2.3; rm -rf x", "01.2.3", "1.2.3-"):
            p = self.stamp(d, cargo, bad) if bad else subprocess.run([BASH, str(REL / "stamp_version.sh")], cwd=d, capture_output=True, encoding="utf-8", errors="replace")
            self.assertNotEqual(p.returncode, 0, repr(bad))
            self.assertEqual((d / "Cargo.toml").read_text(encoding="utf-8"), before)


class Inventory(unittest.TestCase):
    def log(self, targets, failed=None, empty=None):
        lines = []
        for t in targets:
            if t.startswith("unit:"):
                source = "main" if t == "unit:xtask" else "lib"
                lines.append(f"     Running unittests src/{source}.rs (target/debug/deps/{t[5:]}-0123456789abcdef)")
            else:
                lines.append(f"     Running {t} (target/debug/deps/x)")
            if t == failed:
                lines.append("test result: FAILED. 3 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out")
            elif t == empty:
                lines.append("test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out")
            else:
                lines.append("test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out")
        return "\n".join(lines)

    def test_every_test_file_in_the_repository_is_expected(self):
        expected = check_test_inventory.expected_targets()
        on_disk = sorted(f"tests/{f.name}" for d in list((ROOT / "crates").glob("*/tests")) + [ROOT / "xtask" / "tests"] for f in d.glob("*.rs"))
        self.assertEqual(sorted(expected), on_disk, "every file directly under a tests/ directory is a target")
        self.assertNotIn("tests/mod.rs", expected, "tests/common/mod.rs is a module, not a target")

    def test_every_mandatory_gate_target_is_in_the_tree(self):
        # The targets of the acceptance gates (TDD §12). One that is missing here is a gate without a test.
        self.assertEqual(check_test_inventory.missing_mandatory(check_test_inventory.expected_targets()), [])
        for name in ("mor01_field", "mor02_interaction", "mor03_sonification", "mor04_audio", "mor05_timeline", "mor05_voices", "mor06_realtime", "mor07_state",
                     "mor08_editor", "mor09_clap_abi", "mor09_clap_editor_path", "mor09_clap_gui", "mor10_vst3_abi", "mor10_vst3_gui", "mor11_factory", "mor12_resilience"):
            self.assertIn(name, check_test_inventory.MANDATORY)

    def test_a_mandatory_target_that_is_not_in_the_tree_fails_the_check(self):
        present = [f"tests/{name}.rs" for name in check_test_inventory.MANDATORY]
        self.assertEqual(check_test_inventory.missing_mandatory(present), [])
        self.assertEqual(check_test_inventory.missing_mandatory([t for t in present if "mor06_realtime" not in t]), ["tests/mor06_realtime.rs"])
        self.assertEqual(len(check_test_inventory.missing_mandatory([])), len(check_test_inventory.MANDATORY))
        # Through the command line: a log that covers everything in the tree is still refused when
        # a gate's target is not in the tree at all (it was deleted, so nothing lists it).
        expected = check_test_inventory.expected_targets() + check_test_inventory.expected_unit_targets()
        saved = check_test_inventory.MANDATORY
        self.addCleanup(setattr, check_test_inventory, "MANDATORY", saved)
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "test.log"
            log.write_text(self.log(expected), encoding="utf-8")
            for mandatory, code in ((("mor01_field",), 0), (("mor01_field", "mor99_deleted"), 1)):
                check_test_inventory.MANDATORY = mandatory
                out = io.StringIO()
                with contextlib.redirect_stdout(out):
                    self.assertEqual(check_test_inventory.main(["check_test_inventory.py", str(log)]), code, out.getvalue())
                self.assertEqual("mor99_deleted.rs is a mandatory test target" in out.getvalue(), code == 1)

    def test_a_test_that_was_not_run_is_not_a_pass(self):
        expected = check_test_inventory.expected_targets()
        good = self.log(expected)
        self.assertEqual(check_test_inventory.check(good, expected)[0], [])
        # What an embedding test prints without a display (shown with --nocapture, or by a harness that prints it).
        skipped = good + "\nNOT RUN: no display available (set MOR_REQUIRE_DISPLAY to make this a failure)\n"
        problems, _ = check_test_inventory.check(skipped, expected)
        self.assertEqual(len(problems), 1, problems)
        self.assertIn("NOT RUN: no display available", problems[0])
        self.assertEqual(len(check_test_inventory.check(good.replace("     Running", "\x1b[1m     NOT RUN: x\x1b[0m\n     Running", 1), expected)[0]), 1, "also in a coloured log")
        self.assertEqual(check_test_inventory.check(good + "\ntest prints_the_words_NOT RUN_in_the_middle ... ok\n", expected)[0], [], "only a line that starts with it")
        # `#[ignore]` is a skip too.
        ignored = good.replace("7 passed; 0 failed; 0 ignored", "7 passed; 0 failed; 2 ignored", 1)
        self.assertEqual(check_test_inventory.check(ignored, expected)[0], [f"{expected[0]} skipped 2 ignored test(s)"])

    def test_unit_tests_are_test_targets_too(self):
        units = check_test_inventory.expected_unit_targets()
        self.assertEqual(units, ["unit:mor_core", "unit:mor_editor", "unit:morphogenesis_vst3", "unit:xtask"], "members whose sources have tests")
        expected = check_test_inventory.expected_targets() + units
        self.assertEqual(check_test_inventory.check(self.log(expected), expected)[0], [])
        # `cargo test --workspace --exclude xtask`, or `-p morphogenesis-core`: the package tests are gone.
        without = [t for t in expected if t != "unit:xtask"]
        self.assertEqual(check_test_inventory.check(self.log(without), expected)[0], ["unit:xtask did not run"])
        self.assertEqual(check_test_inventory.check(self.log(expected, empty="unit:mor_core"), expected)[0], ["unit:mor_core ran no tests"])
        # The executable's name on Windows.
        windows = self.log(expected).replace("/", "\\").replace("0123456789abcdef)", "0123456789abcdef.exe)")
        self.assertEqual(check_test_inventory.check(windows, expected)[0], [])

    def test_a_coloured_log_is_read_like_a_plain_one(self):
        # CI sets CARGO_TERM_COLOR=always: cargo then styles its status words even in a file.
        expected = check_test_inventory.expected_targets() + check_test_inventory.expected_unit_targets()
        plain = self.log(expected)
        coloured = plain.replace("     Running", "\x1b[1m\x1b[92m     Running\x1b[0m").replace("test result: ok.", "test result: \x1b[32mok\x1b[0m.")
        self.assertNotEqual(coloured, plain)
        self.assertEqual(check_test_inventory.check(coloured, expected)[0], [])
        self.assertEqual(check_test_inventory.check(self.log(expected[:-1]).replace("     Running", "\x1b[1m\x1b[92m     Running\x1b[0m"), expected)[0], [f"{expected[-1]} did not run"])

    def test_a_complete_log_passes_and_gaps_fail(self):
        expected = check_test_inventory.expected_targets()
        self.assertEqual(check_test_inventory.check(self.log(expected), expected)[0], [])
        problems, _ = check_test_inventory.check(self.log(expected[:-1]), expected)
        self.assertEqual(problems, [f"{expected[-1]} did not run"], "a test target that was filtered out")
        problems, _ = check_test_inventory.check(self.log(expected, failed=expected[2]), expected)
        self.assertEqual(len(problems), 1)
        problems, _ = check_test_inventory.check(self.log(expected, empty=expected[3]), expected)
        self.assertEqual(problems, [f"{expected[3]} ran no tests"], "a target whose tests were all compiled out")
        self.assertNotEqual(check_test_inventory.check("", expected)[0], [])
        # Windows path separators in the log are understood.
        windows = self.log(expected).replace("Running tests/", "Running tests\\")
        self.assertEqual(check_test_inventory.check(windows, expected)[0], [])


class MutationHarness(unittest.TestCase):
    """scripts/mutation_check.py mutates a private copy of the tree, never the tree itself, and refuses a list that does not fit."""

    def setUp(self):
        import mutation_check

        self.m = mutation_check
        self.tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self.tmp.cleanup)
        self.root = Path(self.tmp.name) / "repo"
        self.copy = Path(self.tmp.name) / "work" / "tree"
        (self.root / "src").mkdir(parents=True)
        (self.root / "src" / "engine.rs").write_text("let gain = 0.25;\n", encoding="utf-8")
        (self.root / "Cargo.toml").write_text("[workspace]\n", encoding="utf-8")
        (self.root / "target" / "debug").mkdir(parents=True)
        (self.root / "target" / "debug" / "big.o").write_text("build output", encoding="utf-8")

    def snapshot(self):
        return {str(f.relative_to(self.root)): (f.read_bytes(), f.stat().st_mtime_ns) for f in self.root.rglob("*") if f.is_file()}

    def test_the_copy_holds_the_sources_and_the_tree_is_only_read(self):
        before = self.snapshot()
        written, removed, digest = self.m.sync_tree(self.root, self.copy)
        self.assertEqual((written, removed), (2, 0))
        self.assertEqual((self.copy / "src" / "engine.rs").read_text(encoding="utf-8"), "let gain = 0.25;\n")
        self.assertFalse((self.copy / "target").exists(), "build output is not copied")
        self.assertEqual(self.snapshot(), before, "the tree the copy is made from is never written to")
        # A second run changes nothing in the copy (cargo's cache for it stays valid) and gives the same digest.
        stamp = (self.copy / "src" / "engine.rs").stat().st_mtime_ns
        self.assertEqual(self.m.sync_tree(self.root, self.copy), (0, 0, digest))
        self.assertEqual((self.copy / "src" / "engine.rs").stat().st_mtime_ns, stamp)

    def test_a_copy_left_mutated_by_a_killed_run_is_put_right(self):
        _, _, digest = self.m.sync_tree(self.root, self.copy)
        (self.copy / "src" / "engine.rs").write_text("let gain = 0.5;\n", encoding="utf-8")
        (self.copy / "src" / "left_over.rs").write_text("stale", encoding="utf-8")
        self.assertEqual(self.m.sync_tree(self.root, self.copy), (1, 1, digest))
        self.assertEqual((self.copy / "src" / "engine.rs").read_text(encoding="utf-8"), "let gain = 0.25;\n")
        self.assertFalse((self.copy / "src" / "left_over.rs").exists())
        # A change of the sources changes the digest the report quotes.
        (self.root / "src" / "engine.rs").write_text("let gain = 0.125;\n", encoding="utf-8")
        self.assertNotEqual(self.m.sync_tree(self.root, self.copy)[2], digest)

    def test_a_list_that_does_not_fit_the_tree_is_an_error_not_a_survivor(self):
        def problems(*mutations):
            return self.m.pattern_problems(list(mutations), self.root)

        good = ("gain", "the gain is doubled", "src/engine.rs", "0.25", "0.5", ["core/lib"])
        self.assertEqual(problems(good), [])
        self.assertEqual(len(problems(("gone", "x", "src/engine.rs", "0.75", "0.5", ["core/lib"]))), 1, "a pattern that is not in the file")
        self.assertEqual(len(problems(("twice", "x", "src/engine.rs", " ", "_", ["core/lib"]))), 1, "a pattern that occurs more than once")
        self.assertEqual(len(problems(("nofile", "x", "src/absent.rs", "a", "b", ["core/lib"]))), 1)
        self.assertEqual(len(problems(("same", "x", "src/engine.rs", "0.25", "0.25", ["core/lib"]))), 1, "a mutation that changes nothing")
        self.assertEqual(len(problems(good, good)), 1, "a name used twice")
        self.assertEqual(len(problems(("mixed", "x", "src/engine.rs", "0.25", "0.5", ["core/lib", "py/Pins"]))), 1, "guards of two kinds")
        self.assertEqual(len(problems(("unknown", "x", "src/engine.rs", "0.25", "0.5", ["nowhere/lib"]))), 1)

    def test_the_real_list_fits_this_tree_and_its_guards_are_named_correctly(self):
        self.assertEqual(self.m.pattern_problems(self.m.MUTATIONS, ROOT), [])
        self.assertGreater(len(self.m.MUTATIONS), 150)
        for name, _what, _rel, _old, _new, guards in self.m.MUTATIONS:
            argv, shown = self.m.command(guards, offline=True)
            self.assertTrue(guards, name)
            if guards[0].startswith("py/"):
                for guard in guards:
                    self.assertIn(guard[3:], globals(), f"{name}: no test class {guard[3:]} in this file")
            else:
                self.assertEqual(argv[:5], ["cargo", "test", "--locked", "--offline", "--no-fail-fast"], name)
                self.assertNotIn("--offline", shown)

    def test_a_new_report_keeps_the_analysis_written_by_hand(self):
        out = Path(self.tmp.name) / "docs" / "mutation.md"
        self.m.write_report(out, "# table one\n")
        self.assertEqual(out.read_text(encoding="utf-8"), "# table one\n")
        out.write_text("# table one\n\n" + self.m.KEPT + "\n\n## Survivors\n\nanalysed.\n", encoding="utf-8")
        self.m.write_report(out, "# table two\n")
        text = out.read_text(encoding="utf-8")
        self.assertTrue(text.startswith("# table two\n"))
        self.assertNotIn("table one", text)
        self.assertTrue(text.endswith(self.m.KEPT + "\n\n## Survivors\n\nanalysed.\n"))
        self.assertEqual(text.count(self.m.KEPT), 1)

    def test_a_guard_that_has_not_been_written_is_not_run_and_verdicts_are_judged_from_what_ran(self):
        (self.root / "crates" / "core" / "tests").mkdir(parents=True)
        (self.root / "crates" / "core" / "tests" / "mor01_field.rs").write_text("", encoding="utf-8")
        self.assertEqual(self.m.missing_targets(["core/lib", "core/mor01_field"], self.root), [])
        self.assertEqual(self.m.missing_targets(["core/mor01_field", "core/mor07_state"], self.root), ["core/mor07_state"])
        cargo = ["cargo", "test"]
        failed = "     Running tests/x.rs\ntest a ... FAILED\ntest result: FAILED. 0 passed; 1 failed\n"
        self.assertEqual(self.m.judge(cargo, 101, failed), ("KILLED", ["a"]))
        self.assertEqual(self.m.judge(cargo, 0, "test result: ok. 3 passed; 0 failed\n")[0], "SURVIVED")
        self.assertTrue(self.m.judge(cargo, 101, "error[E0425]: cannot find value\nerror: could not compile `x`\n")[0].startswith("INVALID"), "a compile error is not a detection")
        self.assertTrue(self.m.judge(cargo, 101, "something else went wrong\n")[0].startswith("INVALID"), "a failure without a failing test is not a detection")
        self.assertTrue(self.m.judge(cargo, None, "")[0].startswith("KILLED (the guard did not finish"))
        self.assertTrue(self.m.passes(cargo, 0, "test result: ok. 3 passed; 0 failed\n"))
        self.assertFalse(self.m.passes(cargo, 0, "test result: ok. 0 passed; 0 failed\n"), "a baseline that runs nothing guards nothing")
        self.assertFalse(self.m.passes(cargo, 101, "test result: ok. 3 passed; 0 failed\n"))


class Workflows(unittest.TestCase):
    """Static checks of the workflow files: what must never be weakened by an edit."""

    def setUp(self):
        self.ci = (ROOT / ".github" / "workflows" / "ci.yml").read_text(encoding="utf-8")
        self.release = (ROOT / ".github" / "workflows" / "release.yml").read_text(encoding="utf-8")

    def test_every_action_is_pinned_to_a_commit(self):
        import re

        for name, text in (("ci.yml", self.ci), ("release.yml", self.release)):
            uses = re.findall(r"uses:\s*(\S+)", text)
            self.assertTrue(uses, name)
            for u in uses:
                self.assertRegex(u, r"^[\w.-]+/[\w.-]+@[0-9a-f]{40}$", f"{name}: `{u}` is not pinned to a commit SHA")

    @staticmethod
    def jobs(text):
        """Splits a workflow into {job name: its text}."""
        import re

        body = text[text.index("\njobs:\n") + len("\njobs:\n"):]
        parts = re.split(r"(?m)^  ([A-Za-z0-9_-]+):\n", body)
        return dict(zip(parts[1::2], parts[2::2]))

    def test_permissions_are_read_only_except_for_publishing(self):
        import re

        self.assertIn("permissions:\n  contents: read", self.ci)
        self.assertIn("permissions:\n  contents: read", self.release)
        for name, text in (("ci.yml", self.ci), ("release.yml", self.release)):
            self.assertNotIn("write-all", text, name)
        # Every permission that is granted for writing, whatever its scope.
        written = lambda text: re.findall(r"(?m)^\s*([a-z-]+):\s*write\b", text)  # noqa: E731
        self.assertEqual(written(self.ci), [], "CI never writes")
        self.assertEqual(written(self.release), ["contents"], "exactly one job may write, and only contents")
        jobs = self.jobs(self.release)
        self.assertEqual(sorted(jobs), ["build", "publish", "version"])
        self.assertEqual(written(jobs["publish"]), ["contents"])
        self.assertIn("if: needs.version.outputs.dry_run != 'true'", jobs["publish"], "a dry run never reaches the publishing job")
        self.assertIn("needs: [version, build]", jobs["publish"])

    def test_release_uses_the_tested_scripts_and_never_persists_credentials(self):
        for script in ("resolve_version.sh", "check_ci.py", "stamp_version.sh", "archive.sh", "notes.sh"):
            self.assertIn(f"scripts/release/{script}", self.release, f"release.yml does not run {script}")
        checkouts = self.release.count("uses: actions/checkout@")
        self.assertEqual(checkouts, 3)
        self.assertEqual(self.release.count("persist-credentials: false"), checkouts, "every checkout of the release drops its credentials")
        self.assertNotIn("secrets.PAT", self.release)
        self.assertNotRegex(self.release, r"git push|git commit", "a release never commits or pushes from the workflow")
        self.assertIn("cancel-in-progress: false", self.release)
        self.assertIn("fail-fast: true", self.release)
        self.assertNotIn("schedule:", self.release)
        self.assertNotIn("branches:", self.release, "no publication on branch pushes")
        self.assertIn("--json databaseId,headSha,status,conclusion,createdAt,event", self.release, "check_ci.py needs the event of each run")

    def test_ci_runs_the_full_gate_on_both_systems_without_a_hard_coded_version(self):
        jobs = self.jobs(self.ci)
        self.assertEqual(sorted(jobs), ["audit", "linux", "windows"])
        self.assertIn("ubuntu-22.04", jobs["linux"])
        self.assertIn("windows-2022", jobs["windows"])
        # Each system runs every step of the gate itself: once in the file is not enough.
        for system in ("linux", "windows"):
            for needle in (
                "cargo fmt --all -- --check",
                "cargo clippy --workspace --all-targets --locked -- -D warnings",
                "cargo test --workspace --locked --no-fail-fast 2>&1 | tee test.log",
                "scripts/check_test_inventory.py test.log",
                "cargo build --workspace --release --locked",
                "cargo xtask package",
                'cargo xtask abi-smoke --package "dist/$PACKAGE" --expect-version "$VERSION"',
                "scripts/test_release_scripts.py --package",
                'MOR_REQUIRE_DISPLAY: "1"',
            ):
                self.assertIn(needle, jobs[system], f"the {system} job lost `{needle}`")
            # Every step that runs tests makes a missing display a failure: once in the job is not enough.
            steps = re.split(r"(?m)^      - ", jobs[system])
            running = [step for step in steps if re.search(r"(?m)^\s+(run: )?(xvfb-run -a )?(taskset -c 0 )?cargo test (?!.*--no-run)", step)]
            self.assertGreaterEqual(len(running), 1, system)
            for step in running:
                self.assertIn('MOR_REQUIRE_DISPLAY: "1"', step, f"a test step of the {system} job may skip without a display: {step.splitlines()[0]}")
        for needle in ("cargo deny check licenses sources", "cargo about generate about.hbs", "scripts/check_pins.py"):
            self.assertIn(needle, jobs["audit"], f"the audit job lost `{needle}`")
        # cargo-about installs its command only with the `cli` feature (without it, `cargo install`
        # succeeds and installs nothing: the first CI run failed on that), and each tool is run once
        # right after it is installed.
        installs = [line.strip() for line in jobs["audit"].splitlines() if line.strip().startswith("cargo install")]
        self.assertEqual(installs, ["cargo install --locked cargo-deny@0.20.2", "cargo install --locked --features cli cargo-about@0.9.2"])
        for check in ("cargo deny --version", "cargo about --version"):
            self.assertIn(check, jobs["audit"])
        self.assertIn("cancel-in-progress: true", self.ci)
        # No subset of the suite: a `cargo test` line is the whole workspace, or the build of it.
        # The one exception is a second run, on Linux and after the whole suite, of the embedding
        # tests on a single CPU core (the scheduling in which the editor thread's teardown raced
        # with the host's thread): it adds to the suite and replaces nothing.
        whole = ("cargo test --workspace --locked --no-fail-fast 2>&1 | tee test.log", "cargo test --workspace --locked --no-run")
        again = "taskset -c 0 cargo test --locked -p morphogenesis-clap -p morphogenesis-vst3 --test mor09_clap_gui --test mor10_vst3_gui"
        seen_again = 0
        for line in self.ci.splitlines():
            command = line.strip()
            if command.startswith("#") or "cargo test" not in command:
                continue
            command = command.removeprefix("run: ").removeprefix("xvfb-run -a ")
            if command == again:
                seen_again += 1
                continue
            self.assertIn(command, whole, f"ci.yml runs a subset of the tests: `{line.strip()}`")
        self.assertEqual(seen_again, 1, "the one-core run of the embedding tests")
        self.assertIn(again, jobs["linux"])
        self.assertLess(jobs["linux"].index(whole[0]), jobs["linux"].index(again), "the one-core run comes after the whole suite")
        for text in (self.ci, self.release):
            self.assertNotIn("continue-on-error", text, "a step that may fail without failing the job")
            self.assertNotRegex(text, r"morphogenesis-0\.\d+\.\d+", "a package path with a hard-coded version")
        # The benchmark is informational and the artifact is the package directory.
        for system in ("linux", "windows"):
            self.assertIn("cargo xtask bench --seconds 5", jobs[system])
            self.assertIn(f"name: morphogenesis-{system}-x86_64\n          path: dist/", jobs[system])
            self.assertIn('cd "dist/$PACKAGE" && sha256sum -c SHA256SUMS', jobs[system])
        # The software OpenGL used for the Windows embedding tests is pinned by hash and never packaged.
        self.assertRegex(self.ci, r"\$sha = \"[0-9a-f]{64}\"")
        self.assertIn("Mesa archive checksum mismatch", self.ci)


    def test_everything_the_workflows_call_exists(self):
        # A workflow cannot be run here; what it names can be looked up.
        for name, text in (("ci.yml", self.ci), ("release.yml", self.release)):
            scripts = set(re.findall(r"scripts/[\w/.-]+\.(?:py|sh)", text))
            self.assertTrue(scripts, name)
            for script in sorted(scripts):
                self.assertTrue((ROOT / script).is_file(), f"{name} runs {script}, which does not exist")
            commands = set(re.findall(r"cargo xtask ([a-z-]+)", text))
            self.assertTrue(commands, name)
            xtask = (ROOT / "xtask" / "src" / "main.rs").read_text(encoding="utf-8")
            for command in sorted(commands):
                self.assertIn(f'"{command}" =>', xtask, f"{name} runs `cargo xtask {command}`, which xtask does not have")
            for package in set(re.findall(r"-p (morphogenesis-[a-z0-9]+)", text)):
                self.assertTrue(any(f'name = "{package}"' in f.read_text(encoding="utf-8") for f in (ROOT / "crates").glob("*/Cargo.toml")), f"{name}: no package {package}")
            for target in set(re.findall(r"--test (\w+)", text)):
                self.assertTrue(list((ROOT / "crates").glob(f"*/tests/{target}.rs")), f"{name}: no test target {target}")
        for path in ("about.hbs", "about.toml", "deny.toml", "rust-toolchain.toml", "Cargo.lock", "LICENSE"):
            self.assertTrue((ROOT / path).is_file(), path)
        # The payload names the release scripts and the notes promise are the ones `xtask package` writes.
        package = (ROOT / "xtask" / "src" / "package.rs").read_text(encoding="utf-8")
        archive = (REL / "archive.sh").read_text(encoding="utf-8")
        for item in ("Morphogenesis.clap", "Morphogenesis.vst3", "LICENSE", "THIRD-PARTY-NOTICES.md", "INSTALL.txt", "SHA256SUMS"):
            self.assertIn(item, archive)
            self.assertIn(item, package)
        self.assertIn('package="morphogenesis-${version}-${platform}-x86_64"', archive)


class LocaleIndependence(unittest.TestCase):
    """The scripts read UTF-8 sources and logs. A Windows runner's Python defaults to the ANSI code
    page: the first CI run that reached the inventory check died there with a UnicodeDecodeError."""

    SCRIPTS = sorted(p for d in ("scripts", "scripts/release") for p in (ROOT / d).glob("*.py"))

    def test_every_text_read_write_and_subprocess_names_its_encoding(self):
        self.assertGreaterEqual(len(self.SCRIPTS), 8)
        for path in self.SCRIPTS:
            source = path.read_text(encoding="utf-8")
            # Written in two halves so that this file does not contain what it forbids.
            for needle in (".read_text" + "()", "text=" + "True", "universal_" + "newlines", "json.load(sys." + "stdin)"):
                self.assertFalse(needle in source, f"{path.name} leaves an encoding to the locale: `{needle}`")
            for call in re.findall(r"\bopen\([^()]*(?:\([^()]*\)[^()]*)*\)", source):
                binary = re.search(r"""["'][rwa]b["']""", call)
                self.assertTrue(binary or "encoding=" in call, f"{path.name}: `{call}` opens text without an encoding")
            for call in re.findall(r"\.write_text\((?:[^()]|\([^()]*\))*\)", source):
                self.assertIn("encoding=", call, f"{path.name}: `{call[:60]}` writes text without an encoding")

    def test_the_inventory_check_reads_the_sources_under_an_ascii_locale(self):
        # The strictest stand-in for a foreign code page that a Linux machine offers: with the C
        # locale and Python's UTF-8 mode and locale coercion switched off, the default is ASCII.
        self.assertTrue(any(ord(c) > 127 for f in (ROOT / "crates").rglob("src/*.rs") for c in f.read_text(encoding="utf-8")), "no non-ASCII source left to trip over")
        env = dict(os.environ, LC_ALL="C", LANG="C", PYTHONUTF8="0", PYTHONCOERCECLOCALE="0")
        with tempfile.TemporaryDirectory() as d:
            log = Path(d) / "test.log"
            log.write_text("     Running unittests src/lib.rs (target/debug/deps/mor_core-0123456789abcdef)\n", encoding="utf-8")
            p = subprocess.run([sys.executable, str(ROOT / "scripts" / "check_test_inventory.py"), str(log)], env=env, capture_output=True, encoding="utf-8", errors="replace")
        self.assertNotIn("Traceback", p.stderr, p.stderr)
        self.assertEqual(p.returncode, 1, p.stdout + p.stderr)  # a log with almost nothing in it: targets are missing, and it says so
        self.assertIn("tests/mor01_field.rs did not run", p.stdout + p.stderr)

    def test_the_workflows_put_python_in_utf8_mode(self):
        for name in ("ci.yml", "release.yml"):
            self.assertIn('PYTHONUTF8: "1"', (ROOT / ".github" / "workflows" / name).read_text(encoding="utf-8"), name)


class PackageExpectations(unittest.TestCase):
    """Needs a built package (`--package`): wrong expectations about a real package must fail."""

    @classmethod
    def setUpClass(cls):
        version = None
        for line in (ROOT / "Cargo.toml").read_text(encoding="utf-8").splitlines():
            if line.startswith("version = "):
                version = line.split('"')[1]
                break
        platform = "windows" if os.name == "nt" else "linux"
        cls.version = version
        cls.package = ROOT / "dist" / f"morphogenesis-{version}-{platform}-x86_64"
        if not cls.package.is_dir():
            # Asked for with `--package`: a missing package is a failure, never a skip.
            raise AssertionError(f"{cls.package} does not exist (run `cargo xtask package` first)")

    def smoke(self, package, version):
        return subprocess.run(["cargo", "xtask", "abi-smoke", "--package", str(package), "--expect-version", version], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")

    def test_the_real_package_passes_and_wrong_expectations_fail(self):
        good = self.smoke(self.package, self.version)
        self.assertEqual(good.returncode, 0, good.stdout + good.stderr)
        self.assertIn("ABI smoke test passed", good.stdout)
        wrong = self.smoke(self.package, "9.9.9")
        self.assertEqual(wrong.returncode, 3, "a package of another version must fail as a package (exit code 3): " + wrong.stdout + wrong.stderr)
        # No package, no files: a usage error, with its own code.
        nothing = subprocess.run(["cargo", "xtask", "abi-smoke"], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")
        self.assertEqual(nothing.returncode, 2, nothing.stdout + nothing.stderr)

    def test_the_version_the_binaries_report_is_checked_not_only_the_folder_name(self):
        # Without `--package` there is no folder name to compare: only what each plugin says about itself.
        def files(version):
            command = ["cargo", "xtask", "abi-smoke", "--clap", str(self.package / "Morphogenesis.clap"), "--vst3", str(self.package / "Morphogenesis.vst3"), "--expect-version", version]
            return subprocess.run(command, cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")

        good = files(self.version)
        self.assertEqual(good.returncode, 0, good.stdout + good.stderr)
        wrong = files("9.9.9")
        self.assertNotEqual(wrong.returncode, 0, "binaries of another version passed")
        self.assertIn("reports version", wrong.stdout + wrong.stderr)
        self.assertIn("expected 9.9.9", wrong.stdout + wrong.stderr)
        # Each format on its own, so neither check hides behind the other.
        for flag, name, code in (("--clap", "Morphogenesis.clap", 4), ("--vst3", "Morphogenesis.vst3", 5)):
            one = subprocess.run(["cargo", "xtask", "abi-smoke", flag, str(self.package / name), "--expect-version", "9.9.9"], cwd=ROOT, capture_output=True, encoding="utf-8", errors="replace")
            self.assertEqual(one.returncode, code, f"{name} of another version: exit code {one.returncode}, expected {code}")
            self.assertIn("reports version", one.stdout + one.stderr, name)

    def test_tampered_copies_fail(self):
        with tempfile.TemporaryDirectory() as d:
            for case in ("corrupt", "checksums", "missing", "missing notices", "extra", "renamed"):
                copy = Path(d) / case / self.package.name
                shutil.copytree(self.package, copy)
                if case == "corrupt":
                    with open(copy / "Morphogenesis.clap", "ab") as f:
                        f.write(b"x")
                elif case == "checksums":
                    sums = (copy / "SHA256SUMS").read_text(encoding="utf-8")
                    first = sums[0]
                    (copy / "SHA256SUMS").write_text(("0" if first != "0" else "1") + sums[1:], encoding="utf-8")
                elif case == "missing":
                    (copy / "LICENSE").unlink()
                elif case == "missing notices":
                    (copy / "THIRD-PARTY-NOTICES.md").unlink()
                elif case == "extra":
                    (copy / "opengl32.dll").write_bytes(b"not part of the product")
                else:
                    renamed = copy.with_name(self.package.name.replace(self.version, "0.0.0"))
                    copy.rename(renamed)
                    copy = renamed
                p = self.smoke(copy, self.version)
                self.assertEqual(p.returncode, 3, f"a {case} package: exit code {p.returncode}, expected 3 (not exactly the payload): {p.stdout}{p.stderr}")
                self.assertNotIn("ABI smoke test passed", p.stdout)


if __name__ == "__main__":
    with_package = "--package" in sys.argv
    argv = [a for a in sys.argv if a != "--package"]
    if not with_package:
        del PackageExpectations
    unittest.main(argv=argv, verbosity=1)
