import hashlib
import io
import json
import os
import subprocess
import sys
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import release_image as image


class ReleaseAssets(unittest.TestCase):
    def test_prepare_exact_cli_archives(self):
        for fault in [None, "checksum", "missing", "duplicate", "unexpected member"]:
            with self.subTest(fault=fault), tempfile.TemporaryDirectory() as root:
                assets = Path(root)
                checksums = []
                for arch in ("x86_64", "aarch64"):
                    name = f"bumpthis-{arch}-unknown-linux-musl.tar.gz"
                    archive = assets / name
                    with tarfile.open(archive, "w:gz") as tar:
                        member = tarfile.TarInfo("bumpthis")
                        member.size = len(arch)
                        tar.addfile(member, io.BytesIO(arch.encode()))
                        if fault == "unexpected member":
                            tar.addfile(tarfile.TarInfo("another"))
                    checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
                    checksums.append(f"{checksum}  {name}")
                if fault == "checksum":
                    checksums[0] = "0" * 64 + checksums[0][64:]
                if fault == "missing":
                    checksums.pop()
                if fault == "duplicate":
                    checksums.append(checksums[0])
                (assets / "SHA256SUMS").write_text("\n".join(checksums))
                if fault:
                    with self.assertRaises(ValueError):
                        image.prepare(assets)
                else:
                    image.prepare(assets)
                    for platform, expected in [("amd64", b"x86_64"), ("arm64", b"aarch64")]:
                        self.assertEqual((assets / platform / "bumpthis").read_bytes(), expected)


def index(version="1.2.3", arches=("amd64", "arm64")):
    return json.dumps({
        "schemaVersion": 2,
        "mediaType": "application/vnd.oci.image.index.v1+json",
        "annotations": {"org.opencontainers.image.version": version},
        "manifests": [
            {"mediaType": "application/vnd.oci.image.manifest.v1+json",
             "digest": "sha256:" + hashlib.sha256(arch.encode()).hexdigest(),
             "platform": {"os": "linux", "architecture": arch}}
            for arch in arches
        ],
    }).encode()


class Registry:
    """An in-memory registry with immutable digest references and mutable tags."""

    def __init__(self):
        self.refs = {}
        self.writes = []

    def store(self, raw):
        digest = "sha256:" + hashlib.sha256(raw).hexdigest()
        self.refs[digest] = raw
        return digest

    def tags(self):
        return [tag for tag in self.refs if ":" not in tag]

    def inspect(self, ref):
        return self.refs.get(ref)

    def tag(self, digest, tag):
        self.refs[tag] = self.refs[digest]
        self.writes.append(tag)


class ImageTags(unittest.TestCase):
    def test_version_is_verified_before_tagging_and_on_retry(self):
        for state in ("new", "retry", "missing arm", "wrong binary", "wrong version"):
            with self.subTest(state=state):
                registry = Registry()
                version = "1.2.3"
                raw = index("1.2.4" if state == "wrong version" else version,
                            ("amd64",) if state == "missing arm" else ("amd64", "arm64"))
                digest = registry.store(raw)
                if state != "new":
                    registry.tag(digest, version)
                    registry.writes.clear()

                def build():
                    self.assertEqual(state, "new", "retry must reuse the existing digest")
                    return digest

                verified = []
                def verify(arch, child):
                    verified.append(arch)
                    self.assertIn(child.encode(), raw)
                    if state == "wrong binary" and arch == "arm64":
                        raise ValueError("binary differs from release")

                if state in ("new", "retry"):
                    self.assertEqual(image.publish(registry, version, build, verify), digest)
                    self.assertCountEqual(verified, ["amd64", "arm64"])
                else:
                    with self.assertRaises(ValueError):
                        image.publish(registry, version, build, verify)
                self.assertEqual(registry.writes, [version] if state == "new" else [])

    def test_latest_selects_complete_newer_stable_even_on_an_older_retry(self):
        for current, available, expected in [
            (None, ["0.9.9"], "0.9.9"),
            ("1.2.0", ["1.3.0-rc.2"], None),
            ("1.2.0", ["1.1.0", "1.2.0"], None),
            ("1.2.0", ["1.9.0", "1.10.0", "2.0.0-rc.1"], "1.10.0"),
            ("1.2.0+build.1", ["1.2.0+build.2"], None),
        ]:
            with self.subTest(current=current, available=available):
                registry = Registry()
                for version in available:
                    registry.tag(registry.store(index(version)), version.replace("+", "_"))
                if current:
                    registry.tag(registry.store(index(current)), "latest")
                registry.writes.clear()
                image.promote_latest(registry)
                self.assertEqual(registry.writes, ["latest"] if expected else [])
                self.assertEqual(registry.inspect("latest"), index(expected or current))

    def test_incomplete_candidate_does_not_move_latest(self):
        registry = Registry()
        registry.tag(registry.store(index("1.2.2")), "latest")
        registry.tag(registry.store(index("1.2.3", ("amd64",))), "1.2.3")
        with self.assertRaises(ValueError):
            image.promote_latest(registry)
        self.assertEqual(registry.inspect("latest"), index("1.2.2"))


class RegistryTransport(unittest.TestCase):
    def test_only_absent_manifest_allows_a_new_version(self):
        for message, absent in [
            ('msg="reading manifest 1.2.3: manifest unknown"', True),
            ("reading manifest 1.2.3: name unknown: repository not found", True),
            ("unauthorized: authentication required", False),
            ("registry returned 503 Service Unavailable", False),
        ]:
            with self.subTest(message=message):
                result = subprocess.CompletedProcess([], 1, stderr=message.encode())
                with patch("release_image.subprocess.run", return_value=result):
                    if absent:
                        self.assertIsNone(image.Ghcr().inspect("1.2.3"))
                    else:
                        with self.assertRaises(RuntimeError):
                            image.Ghcr().inspect("1.2.3")


class MountedCheckout(unittest.TestCase):
    def test_build_needs_no_target_execution(self):
        instructions = [line.split()[0].upper() for line in image.DOCKERFILE.read_text().splitlines()
                        if line.strip() and not line.lstrip().startswith("#")]
        self.assertNotIn("RUN", instructions)

    def test_verification_requires_python_in_each_child_without_starting_it(self):
        for arch in image.ARCHES:
            with self.subTest(arch=arch), tempfile.TemporaryDirectory() as tmp:
                assets = Path(tmp)
                (assets / arch).mkdir()
                (assets / arch / "bumpthis").write_bytes(b"fixture")

                def docker(args, *, check):
                    if args[1] == "cp" and args[-2].endswith(":/usr/bin/python3"):
                        self.assertIn("-L", args)
                        raise subprocess.CalledProcessError(1, args)
                    if args[1] == "cp":
                        Path(args[-1]).write_bytes(b"fixture")

                with patch("release_image.subprocess.check_output", return_value="container"), \
                        patch("release_image.subprocess.run", side_effect=docker) as run, \
                        patch("release_image.smoke_mount"):
                    with self.assertRaises(subprocess.CalledProcessError):
                        image.verify_binary(assets, arch, "fixture-digest")
                    run.assert_called_with(["docker", "rm", "container"], check=True)

    def test_image_commands_predict_from_a_generated_checkout(self):
        # Model only Docker's bind mount and process launch. Git and the built
        # CLI read the actual temporary checkout, including the shell override.
        root = image.DOCKERFILE.parent
        build = subprocess.check_output(
            ["cargo", "build", "--locked", "-p", "bumpthis", "--message-format=json"], cwd=root,
        )
        binary = next(Path(msg["executable"]) for line in build.splitlines()
                      if (msg := json.loads(line)).get("executable") and msg["target"]["name"] == "bumpthis")
        recipe = image.DOCKERFILE.read_text().splitlines()
        workdir = next(line.split()[1] for line in recipe if line.startswith("WORKDIR "))
        entrypoint = next(json.loads(line.removeprefix("ENTRYPOINT "))
                          for line in recipe if line.startswith("ENTRYPOINT "))
        self.assertIn("COPY --chmod=0755 ${TARGETARCH}/bumpthis /usr/local/bin/bumpthis", recipe)
        execute = subprocess.check_output

        def local_docker(args):
            mount = args[args.index("-v") + 1]
            checkout, target, mode = mount.rsplit(":", 2)
            self.assertEqual((target, mode), (workdir, "ro"))
            argv = args[args.index("fixture-image") + 1:]
            program = [args[args.index("--entrypoint") + 1]] if "--entrypoint" in args else entrypoint
            env = dict(os.environ, PATH=path)
            return execute([*program, *argv], cwd=checkout, env=env)

        with tempfile.TemporaryDirectory() as tmp:
            # A failing interpreter models a missing standard library in the image.
            (Path(tmp) / "python3").symlink_to("/bin/false")
            for working in [True, False]:
                path = os.pathsep.join([str(binary.parent), os.environ["PATH"]])
                if not working:
                    path = tmp + os.pathsep + path
                with self.subTest(python=working), patch("release_image.subprocess.check_output", side_effect=local_docker):
                    if working:
                        image.smoke_mount("fixture-image")
                    else:
                        with self.assertRaises(subprocess.CalledProcessError):
                            image.smoke_mount("fixture-image")
