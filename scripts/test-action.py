"""Exercise the action entry point with local release assets and the workspace CLI."""

import hashlib
import io
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tarfile
import tempfile
import unittest
from contextlib import chdir
from unittest.mock import patch

ACTION = Path(__file__).with_name("github-action.py").resolve()
CLI = Path(sys.argv.pop(1)).resolve()
BASE = "https://github.com/kirchDev/bumpthis/releases/download/v1.2.3/"


class ActionTest(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        repo = self.root / "repository"
        repo.mkdir()
        self.enterContext(chdir(repo))
        self.output = self.root / "output"
        self.path = self.root / "path"
        self.enterContext(patch.dict(os.environ, {
            "RUNNER_OS": "Linux", "RUNNER_ARCH": "X64", "RUNNER_TEMP": temp.name,
            "BUMPTHIS_VERSION": "v1.2.3", "BUMPTHIS_COMMAND": "next", "BUMPTHIS_ASSET_BASE_URL": "",
            "GITHUB_OUTPUT": str(self.output), "GITHUB_PATH": str(self.path),
            "GIT_CONFIG_GLOBAL": os.devnull, "GIT_CONFIG_NOSYSTEM": "1",
            "FIXTURE_CLI": str(CLI),
        }))
        self.git("init", "-q", "--template=")
        self.git("commit", "-qm", "chore: base", "--allow-empty")
        self.git("tag", "v2.1.0")
        self.assets = {}
        sums = []
        for triple in ("x86_64", "aarch64"):
            name = f"bumpthis-{triple}-unknown-linux-musl.tar.gz"
            archive = io.BytesIO()
            with tarfile.open(fileobj=archive, mode="w:gz") as tar:
                script = b'#!/bin/sh\nexec "$FIXTURE_CLI" "$@"\n'
                member = tarfile.TarInfo("bumpthis")
                member.mode = 0o755
                member.size = len(script)
                tar.addfile(member, io.BytesIO(script))
            self.assets[BASE + name] = archive.getvalue()
            sums.append(f"{hashlib.sha256(archive.getvalue()).hexdigest()}  {name}\n")
        self.assets[BASE + "SHA256SUMS"] = "".join(sums).encode()
        self.download = self.enterContext(patch(
            "urllib.request.urlopen", side_effect=lambda url: io.BytesIO(self.assets[url])
        ))

    def git(self, *args):
        subprocess.run(["git", "-c", "user.name=Tester", "-c",
                        "user.email=test@example.invalid", *args], check=True)

    def invoke(self, **env):
        self.output.write_text("")
        self.path.write_text("")
        with patch.dict(os.environ, env), self.assertRaises(SystemExit) as result:
            runpy.run_path(str(ACTION), run_name="__main__")
        return result.exception.code

    def test_pull_request_calculation_uses_the_installed_cli_and_base(self):
        preview = runpy.run_path(str(ACTION.with_name("pr-preview.py")))
        self.assertEqual(self.invoke(BUMPTHIS_COMMAND="--version"), 0)
        base = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        branch = subprocess.check_output(["git", "branch", "--show-current"], text=True).strip()
        pr = {"number": 43, "state": "open", "base": {"sha": base, "ref": branch},
              "head": {"sha": "f" * 40}, "changed_files": 101}
        def forge(path):
            if path == "pulls/43":
                return pr
            if path == "pulls/43/files?per_page=100&page=1":
                return [{"filename": f"file-{i}"} for i in range(100)]
            if path == "pulls/43/files?per_page=100&page=2":
                return [{"filename": "new/path", "previous_filename": "old/path"}]
            self.fail(path)
        with patch.dict(os.environ, {"PATH": self.path.read_text().strip() + os.pathsep + os.environ["PATH"]}):
            for title, state, summary in [
                ("feat: add search", "success", "2.2.0"),
                ("docs: guide", "success", "No release pending"),
                ("not a conventional title", "failure", "Conventional Commit"),
            ]:
                with self.subTest(title=title):
                    pr["title"] = title
                    report = preview["calculate"](forge, pr)
                    self.assertEqual(report["state"], state)
                    self.assertIn(summary, report["summary"])
            pr["changed_files"] += 1
            for title, state, detail in [("fix: search", "success", "incomplete"),
                                         ("missing type", "failure", "Conventional Commit")]:
                with self.subTest(incomplete=True, title=title):
                    pr["title"] = title
                    report = preview["calculate"](forge, pr)
                    self.assertEqual(report["state"], state)
                    self.assertIn(detail, report["summary"])
        self.assertEqual(subprocess.check_output(["git", "status", "--porcelain"]), b"")
        self.assertEqual(subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(), base)

    def test_rename_on_later_files_page_selects_both_components(self):
        preview = runpy.run_path(str(ACTION.with_name("pr-preview.py")))
        self.assertEqual(self.invoke(BUMPTHIS_COMMAND="--version"), 0)
        Path("bumpthis.toml").write_text("[components.api]\npath='api'\n[components.ui]\npath='ui'\n")
        self.git("add", "bumpthis.toml")
        self.git("commit", "-qm", "chore: configure components")
        self.git("tag", "api-v1.2.0")
        self.git("tag", "ui-v2.0.0")
        Path("api").mkdir()
        Path("api/old").write_text("base feature")
        self.git("add", "api/old")
        self.git("commit", "-qm", "feat: pending endpoint")
        base = subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip()
        self.git("checkout", "--detach", "-q", base)
        pr = {"number": 43, "state": "open", "base": {"sha": base, "ref": "dev"},
              "head": {"sha": "f" * 40}, "title": "fix: move endpoint", "changed_files": 101}
        responses = {
            "pulls/43": pr,
            "pulls/43/files?per_page=100&page=1": [{"filename": f"docs/{i}"} for i in range(100)],
            "pulls/43/files?per_page=100&page=2": [{"filename": "ui/new", "previous_filename": "api/old"}],
        }
        with patch.dict(os.environ, {"PATH": self.path.read_text().strip() + os.pathsep + os.environ["PATH"]}):
            report = preview["calculate"](responses.__getitem__, pr)
        self.assertEqual(report["state"], "success")
        self.assertIn("1.3.0", report["summary"])
        self.assertIn("2.0.1", report["summary"])

    def test_next_outputs_follow_the_checked_out_history(self):
        for message, command, expected in [
            ("docs: guide", "next", "pending=false\nnext-version=\nbump=none\n"),
            ("fix: typo", "next", "pending=true\nnext-version=2.1.1\nbump=patch\n"),
            ("feat: search", "next --json", "pending=true\nnext-version=2.2.0\nbump=minor\n"),
        ]:
            with self.subTest(message=message):
                self.git("commit", "-qm", message, "--allow-empty")
                self.assertEqual(self.invoke(BUMPTHIS_COMMAND=command), 0)
                self.assertEqual(self.output.read_text(), expected)

    def test_command_exit_status_and_empty_outputs(self):
        for command, status in [
            ('lint "feat: search for files"', 0), ('lint "bad title"', 1),
            ('next --component missing', 2),
        ]:
            with self.subTest(command=command):
                self.assertEqual(self.invoke(BUMPTHIS_COMMAND=command), status)
                self.assertEqual(self.output.read_text(), "")

    def test_predictions_on_forges_with_mirrored_release_assets(self):
        self.git("commit", "-qm", "fix: handle mirrors", "--allow-empty")
        for server, prefix, base, arch in [
            ("https://forgejo.example", "FORGEJO", "https://forgejo.example/tools/bumpthis/releases/download", "ARM64"),
            ("https://gitea.example", "GITEA", "https://gitea.example/git/tools/bumpthis/releases/download/", "X64"),
            ("https://codeberg.org", "GITHUB", "https://assets.example/bumpthis", "X64"),
        ]:
            with self.subTest(server=server):
                release = base.rstrip("/") + "/v1.2.3/"
                mirror = {url.replace(BASE, release): content for url, content in self.assets.items()}
                env = {f"{prefix}_SERVER_URL": server, f"{prefix}_OUTPUT": str(self.output),
                       f"{prefix}_PATH": str(self.path)}
                with patch.dict(self.assets, mirror, clear=True), patch.dict(os.environ):
                    del os.environ["GITHUB_OUTPUT"], os.environ["GITHUB_PATH"]
                    status = self.invoke(**env, RUNNER_ARCH=arch, BUMPTHIS_ASSET_BASE_URL=base)
                self.assertEqual(status, 0)
                self.assertEqual(self.output.read_text(), "pending=true\nnext-version=2.1.1\nbump=patch\n")
                self.assertTrue(os.access(Path(self.path.read_text().strip()) / "bumpthis", os.X_OK))

    def test_rejects_bad_inputs_before_download(self):
        for env, diagnostic in [
            ({"RUNNER_OS": "macOS"}, "macOS/X64"),
            ({"RUNNER_ARCH": "X86"}, "Linux/X86"),
            ({"BUMPTHIS_VERSION": "v1.2.3-rc..1"}, "exact CLI release tag"),
            ({"BUMPTHIS_VERSION": "latest"}, "exact CLI release tag"),
            ({"BUMPTHIS_VERSION": "v1.2.3/../other"}, "exact CLI release tag"),
            ({"BUMPTHIS_ASSET_BASE_URL": "http://mirror.example/assets"}, "asset-base-url"),
            ({"BUMPTHIS_ASSET_BASE_URL": "file:///tmp/assets"}, "asset-base-url"),
            ({"BUMPTHIS_ASSET_BASE_URL": "https:///assets"}, "asset-base-url"),
            ({"BUMPTHIS_ASSET_BASE_URL": "https://user@mirror.example/assets"}, "asset-base-url"),
            ({"BUMPTHIS_ASSET_BASE_URL": "https://mirror.example/assets?tag=x"}, "asset-base-url"),
            ({"BUMPTHIS_ASSET_BASE_URL": "https://mirror.example/assets#v1"}, "asset-base-url"),
        ]:
            with self.subTest(env=env):
                self.assertIn(diagnostic, str(self.invoke(**env)))
                self.download.assert_not_called()
                self.assertEqual(self.path.read_text(), "")

    def test_rejects_unverified_archives_before_installing(self):
        manifest = self.assets[BASE + "SHA256SUMS"]
        for contents, diagnostic in [
            (manifest.splitlines()[1], "SHA256SUMS entry"),
            (manifest + manifest, "SHA256SUMS entry"),
            (b"0" * 64 + manifest[64:], "mismatch"),
        ]:
            with self.subTest(diagnostic=diagnostic):
                self.assets[BASE + "SHA256SUMS"] = contents
                self.assertIn(diagnostic, str(self.invoke()))
                self.assertEqual(self.path.read_text(), "")
                self.assertEqual(self.output.read_text(), "")

    def test_installs_exact_linux_asset_and_runs_command(self):
        for arch, triple in [("X64", "x86_64"), ("ARM64", "aarch64"),
                             ("amd64", "x86_64"), ("arm64", "aarch64"), ("", "aarch64")]:
            with self.subTest(arch=arch), patch("platform.machine", return_value="aarch64"):
                self.download.reset_mock()
                self.assertEqual(self.invoke(RUNNER_ARCH=arch, BUMPTHIS_COMMAND="explain"), 0)
                urls = [call.args[0] for call in self.download.call_args_list]
                self.assertCountEqual(urls, [BASE + "SHA256SUMS",
                    BASE + f"bumpthis-{triple}-unknown-linux-musl.tar.gz"])
                self.assertTrue(os.access(Path(self.path.read_text().strip()) / "bumpthis", os.X_OK))
                self.assertEqual(self.output.read_text(), "")


if __name__ == "__main__":
    unittest.main()
