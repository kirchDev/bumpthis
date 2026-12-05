"""Run the Woodpecker entry point from a fixture image layout in a local checkout."""

import hashlib
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]


class WoodpeckerTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        self.bin = self.root / "bin"
        self.bin.mkdir()
        shutil.copy(ROOT / "woodpecker/plugin.py", self.bin)
        shutil.copy(ROOT / "scripts/release_binary.py", self.bin)
        target = Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
        (self.bin / "bumpthis").symlink_to((target / "debug/bumpthis").resolve())
        (self.bin / "bundled-cli-tag").write_text("v2.3.4\n")
        self.repo = self.root / "checkout"
        self.repo.mkdir()
        self.env = {"PATH": os.environ["PATH"], "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1"}
        for args in [
            ["init", "-q", "--template="],
            ["commit", "--allow-empty", "-qm", "chore: base"],
            ["tag", "v2.0.0"],
            ["commit", "--allow-empty", "-qm", "fix: search"],
        ]:
            subprocess.run(["git", "-c", "user.name=CI", "-c", "user.email=ci@example.org", *args],
                           cwd=self.repo, env=self.env, check=True)

    def invoke(self, **settings):
        # Replace the HTTPS boundary in the child process. Any unplanned URL fails.
        runner = """
import os, runpy, sys, urllib.request
from pathlib import Path
from unittest.mock import patch

def download(url):
    base = "https://github.com/kirchDev/bumpthis/releases/download/v1.2.3-rc.1+build.2/"
    assert url.startswith(base), url
    return (Path(os.environ["ASSETS"]) / url.removeprefix(base)).open("rb")

with patch.object(urllib.request, "urlopen", download), patch("platform.machine", return_value=os.environ["ARCH"]):
    runpy.run_path(sys.argv[1], run_name="__main__")
"""
        env = {**self.env, "ASSETS": str(self.root / "assets"), "ARCH": "x86_64",
               "GIT_TEST_ASSUME_DIFFERENT_OWNER": "true", **settings}
        return subprocess.run([sys.executable, "-I", "-c", runner, self.bin / "plugin.py"],
                              cwd=self.repo, env=env, capture_output=True, text=True)

    def test_bundled_cli_runs_in_checkout(self):
        for settings, status, output in [
            ({}, 0, "2.0.1"),
            ({"PLUGIN_COMMAND": "next --json", "PLUGIN_VERSION": "v2.3.4"}, 0, '"nextVersion"'),
            ({"PLUGIN_COMMAND": 'lint "feat: search by name"'}, 0, ""),
            ({"PLUGIN_COMMAND": 'lint "bad title"'}, 1, ""),
            ({"PLUGIN_COMMAND": 'lint "fix: $(touch injected)"'}, 0, ""),
        ]:
            with self.subTest(settings=settings):
                result = self.invoke(**settings)
                self.assertEqual(result.returncode, status, result.stderr)
                self.assertIn(output, result.stdout)
                self.assertFalse((self.repo / "injected").exists())

    def test_exact_override_requires_verified_platform_asset(self):
        assets = self.root / "assets"
        assets.mkdir()
        tag = "v1.2.3-rc.1+build.2"
        for arch in ("x86_64", "aarch64"):
            name = f"bumpthis-{arch}-unknown-linux-musl.tar.gz"
            archive = assets / name
            with tarfile.open(archive, "w:gz") as tar:
                script = b'#!/bin/sh\nprintf "%s\\n" "$@"\nexit 17\n'
                member = tarfile.TarInfo("bumpthis")
                member.mode = 0o755
                member.size = len(script)
                tar.addfile(member, io.BytesIO(script))
            checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
            line = f"{checksum}  {name}\n"
            for manifest, status, expected in [
                (line, 17, "lint\nfeat: search by name\n"),
                ("", 1, "expected one SHA256SUMS entry"),
                (line + line, 1, "expected one SHA256SUMS entry"),
                ("0" * 64 + line[64:], 1, "SHA256SUMS mismatch"),
            ]:
                with self.subTest(arch=arch, expected=expected):
                    (assets / "SHA256SUMS").write_text(manifest)
                    result = self.invoke(ARCH=arch, PLUGIN_VERSION=tag, PLUGIN_COMMAND='lint "feat: search by name"')
                    self.assertEqual(result.returncode, status, result.stderr)
                    if status == 17:
                        self.assertEqual(result.stdout, expected)
                    else:
                        self.assertEqual(result.stdout, "")
                        self.assertIn(expected, result.stderr)

    def test_invalid_settings_fail_before_running(self):
        for settings, diagnostic in [
            ({"PLUGIN_VERSION": "latest"}, "exact CLI release tag"),
            ({"PLUGIN_VERSION": "v01.2.3"}, "exact CLI release tag"),
            ({"PLUGIN_VERSION": "v1.2.3-01"}, "exact CLI release tag"),
            ({"PLUGIN_COMMAND": "   "}, "command must contain"),
            ({"PLUGIN_COMMAND": 'next "'}, "No closing quotation"),
        ]:
            with self.subTest(settings=settings):
                result = self.invoke(**settings)
                self.assertNotEqual(result.returncode, 0)
                self.assertIn(diagnostic, result.stderr)
                self.assertEqual(result.stdout, "")
