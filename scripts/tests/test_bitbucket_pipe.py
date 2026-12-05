"""Run the pipe entry point in a local Pipelines checkout."""

from contextlib import chdir
import hashlib
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
PIPE = SCRIPTS.parent / "bitbucket/pipe.py"


class BitbucketPipe(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        build = subprocess.check_output(
            ["cargo", "build", "--locked", "--offline", "-p", "bumpthis", "--message-format=json"],
            cwd=SCRIPTS.parent, text=True,
        )
        cls.cli = next(Path(msg["executable"]) for line in build.splitlines()
                       if (msg := json.loads(line)).get("executable"))

    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "image-bin"
        self.bin.mkdir()
        shutil.copy(PIPE, self.bin)
        shutil.copy(SCRIPTS / "release_binary.py", self.bin)
        (self.bin / "bumpthis").symlink_to(self.cli)
        (self.bin / "bundled-cli-tag").write_text("v0.0.0\n")
        self.repo = self.root / "clone"
        self.output = self.root / "pipeline variables"
        self.output.write_text("OTHER_STEP_VALUE=keep\n")
        self.env = {
            "PATH": os.environ["PATH"],
            "HOME": temp.name, "GIT_CONFIG_NOSYSTEM": "1",
            "BITBUCKET_CLONE_DIR": str(self.repo),
            "BITBUCKET_PIPELINES_VARIABLES_PATH": str(self.output),
        }
        self.repo.mkdir()
        self.git("init", "--quiet", "--template=")
        self.git("commit", "--allow-empty", "-qm", "chore: base")
        self.git("tag", "v2.1.0")

    def git(self, *args):
        subprocess.run(["git", "-c", "user.name=Tester", "-c", "user.email=t@example.invalid",
                        *args], env=self.env, cwd=self.repo, check=True)

    def invoke(self, **variables):
        return subprocess.run([sys.executable, "-I", self.bin / PIPE.name], env={**self.env, **variables},
                              cwd=self.root, capture_output=True, text=True)

    def test_next_appends_the_prediction_for_later_steps(self):
        for message, variables, expected in [
            ("docs: guide", {}, ("false", "", "none")),
            ("fix: typo", {"BUMPTHIS_COMMAND": "next --json"}, ("true", "2.1.1", "patch")),
            ("feat: search", {"BUMPTHIS_COMMAND": "--json next"}, ("true", "2.2.0", "minor")),
            ("feat!: new api", {}, ("true", "3.0.0", "major")),
        ]:
            with self.subTest(message=message):
                self.git("commit", "--allow-empty", "-qm", message)
                before = self.output.read_text()
                run = self.invoke(**variables)
                self.assertEqual(run.returncode, 0, run.stderr)
                pending, version, bump = expected
                self.assertEqual(self.output.read_text(), before +
                                 f"BUMPTHIS_PENDING={pending}\nBUMPTHIS_NEXT_VERSION={version}\n"
                                 f"BUMPTHIS_BUMP={bump}\n")

    def test_pipe_changes_release_the_adapter_independently_of_the_cli(self):
        self.git("tag", "-d", "v2.1.0")  # The runtime fixture starts with a CLI-only tag.
        shutil.copy(SCRIPTS.parent / "bumpthis.toml", self.repo)
        component = self.repo / "bitbucket"
        component.mkdir()
        shutil.copy(SCRIPTS.parent / "bitbucket/pyproject.toml", component)
        self.git("add", ".")
        self.git("commit", "-qm", "chore: configure components")
        self.git("tag", "-a", "bumpthis-bitbucket-v1.2.3", "-m", "prior pipe release")
        shutil.copy(PIPE, self.repo / PIPE.relative_to(SCRIPTS.parent))
        self.git("add", ".")
        self.git("commit", "-qm", "fix: support the runner")
        result = subprocess.check_output([self.cli, "components", "--json"], cwd=self.repo, env=self.env)
        rows = json.loads(result)["data"]["components"]
        pending = {row["name"]: row["nextVersion"] for row in rows if row["pending"]}
        self.assertEqual(pending, {"bumpthis-bitbucket": "1.2.4"})

    def test_command_exit_status_and_prediction_only_outputs(self):
        for command, status in [
            ('lint "feat: search for files"', 0),
            ('lint "bad title"', 1),
            ("next --help", 0),
            ('next --component missing', 2),
        ]:
            with self.subTest(command=command):
                run = self.invoke(BUMPTHIS_COMMAND=command)
                self.assertEqual(run.returncode, status, run.stderr)
                self.assertEqual(self.output.read_text(), "OTHER_STEP_VALUE=keep\n")
        self.assertNotEqual(self.invoke(BUMPTHIS_COMMAND=" ").returncode, 0)

    def test_invalid_predictions_leave_previous_outputs_intact(self):
        for pending, version, bump in [
            (True, "not-a-version", "minor"),
            (True, "2.1.1\nOTHER=value", "patch"),
            (False, "2.1.0", "none"),
        ]:
            with self.subTest(version=version):
                self.output.write_text("OTHER_STEP_VALUE=keep\n")
                data = {"pending": pending, "nextVersion": version, "bump": bump}
                report = {"schemaVersion": 1, "command": "next", "ok": True, "data": data}
                result = subprocess.CompletedProcess([], 0, stdout=json.dumps(report).encode())
                with (
                    chdir(self.root), patch.dict(os.environ, self.env, clear=True),
                    patch.object(sys, "path", sys.path.copy()),
                    patch("subprocess.run", return_value=result),
                    self.assertRaises(SystemExit) as failure,
                ):
                    runpy.run_path(str(self.bin / PIPE.name), run_name="__main__")
                self.assertNotEqual(failure.exception.code, 0)
                self.assertEqual(self.output.read_text(), "OTHER_STEP_VALUE=keep\n")

    def test_selects_bundled_or_verified_release_before_running(self):
        base = "https://github.com/kirchDev/bumpthis/releases/download/v1.2.3/"
        name = "bumpthis-x86_64-unknown-linux-musl.tar.gz"
        archive = io.BytesIO()
        with tarfile.open(fileobj=archive, mode="w:gz") as tar:
            script = b"#!/bin/sh\nexit 17\n"
            member = tarfile.TarInfo("bumpthis")
            member.mode = 0o755
            member.size = len(script)
            tar.addfile(member, io.BytesIO(script))
        checksum = hashlib.sha256(archive.getvalue()).hexdigest()
        for version, manifest, expected, downloads in [
            ("", "", 0, []),
            ("v0.0.0", "", 0, []),
            ("v1.2.3", f"{checksum}  {name}", 17, ["SHA256SUMS", name]),
            ("v1.2.3", "0" * 64 + "  " + name, "mismatch", ["SHA256SUMS", name]),
            ("v1.2.3", "", "SHA256SUMS entry", ["SHA256SUMS"]),
            ("latest", "", "exact CLI release tag", []),
        ]:
            with self.subTest(version=version, manifest=manifest):
                assets = {base + "SHA256SUMS": manifest.encode(), base + name: archive.getvalue()}
                variables = {**self.env, "BUMPTHIS_COMMAND": 'lint "feat: change"',
                             "BUMPTHIS_VERSION": version}
                with (
                    chdir(self.root), patch.dict(os.environ, variables, clear=True),
                    patch.object(sys, "path", sys.path.copy()),
                    patch("platform.system", return_value="Linux"),
                    patch("platform.machine", return_value="x86_64"),
                    patch("urllib.request.urlopen", side_effect=lambda url: io.BytesIO(assets[url])) as fetch,
                    self.assertRaises(SystemExit) as result,
                ):
                    runpy.run_path(str(self.bin / PIPE.name), run_name="__main__")
                if isinstance(expected, int):
                    self.assertEqual(result.exception.code, expected)
                else:
                    self.assertIn(expected, result.exception.code)
                self.assertEqual([call.args[0] for call in fetch.call_args_list],
                                 [base + asset for asset in downloads])
                self.assertEqual(self.output.read_text(), "OTHER_STEP_VALUE=keep\n")

    def test_example_exposes_the_pipe_results_in_the_downstream_step(self):
        def yaml_file(path):
            reader = ("import {readFileSync} from 'node:fs'; import {parse} from 'yaml'; "
                      "console.log(JSON.stringify(parse(readFileSync(process.argv[1], 'utf8'))));")
            return json.loads(subprocess.check_output(
                ["node", "--input-type=module", "-e", reader, path], cwd=SCRIPTS.parent,
            ))

        metadata = yaml_file("pipe.yml")
        pipeline = yaml_file("examples/bitbucket/bitbucket-pipelines.yml")
        self.assertEqual(pipeline["clone"]["depth"], "full")
        producer, consumer = (step["step"] for step in pipeline["pipelines"]["default"])
        call, = producer["script"]
        self.assertEqual(call["pipe"], "docker://" + metadata["image"])
        self.assertEqual(metadata["image"], "ghcr.io/kirchdev/bumpthis-bitbucket:@PIPE_VERSION@")
        for message, expected in [("docs: guide", "No release pending."),
                                  ("feat: search", "Next version: 2.2.0 (minor)")]:
            with self.subTest(message=message):
                self.git("commit", "--allow-empty", "-qm", message)
                run = self.invoke(BUMPTHIS_COMMAND=call["variables"]["BUMPTHIS_COMMAND"])
                self.assertEqual(run.returncode, 0, run.stderr)
                exported = dict(line.split("=", 1) for line in self.output.read_text().splitlines())
                shared = {key: exported[key] for key in producer["output-variables"]}
                downstream = subprocess.check_output(["sh", "-eu", "-c", "\n".join(consumer["script"])],
                                                     env=shared, text=True)
                self.assertEqual(downstream.strip(), expected)
