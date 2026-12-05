"""Publish the bumpthis CLI image from the verified Linux release assets."""

import hashlib
import json
import re
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path


ARCHES = {"amd64": "x86_64", "arm64": "aarch64"}


def prepare(assets):
    lines = (assets / "SHA256SUMS").read_text().splitlines()
    for arch, rust_arch in ARCHES.items():
        name = f"bumpthis-{rust_arch}-unknown-linux-musl.tar.gz"
        archive = assets / name
        checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
        pattern = rf"([0-9a-f]{{64}}) [ *]{re.escape(name)}"
        matches = [match[1] for line in lines if (match := re.fullmatch(pattern, line))]
        if matches != [checksum]:
            raise ValueError(f"Missing, duplicate or incorrect checksum for {name}")
        with tarfile.open(archive, "r:gz") as tar:
            members = tar.getmembers()
            if (len(members) != 1 or not members[0].isreg()
                    or members[0].name not in ("bumpthis", "./bumpthis")):
                raise ValueError(f"Expected a single bumpthis executable in {name}")
            (assets / arch).mkdir()
            (assets / arch / "bumpthis").write_bytes(tar.extractfile(members[0]).read())


def content_digest(raw):
    return "sha256:" + hashlib.sha256(raw).hexdigest()


def manifest_digest(value):
    if not isinstance(value, str) or not re.fullmatch(r"sha256:[0-9a-f]{64}", value):
        raise ValueError(f"Invalid manifest digest: {value!r}")
    return value


def platforms(raw, version):
    index = json.loads(raw)
    if (index["schemaVersion"] != 2 or index["mediaType"] != "application/vnd.oci.image.index.v1+json"
            or index["annotations"]["org.opencontainers.image.version"] != version):
        raise ValueError(f"Expected an OCI image index for {version}")
    children = {}
    for entry in index["manifests"]:
        platform = entry["platform"]
        arch = platform["architecture"]
        if (platform["os"] != "linux" or arch in children
                or entry["mediaType"] != "application/vnd.oci.image.manifest.v1+json"):
            raise ValueError(f"Unexpected image descriptor: {entry}")
        children[arch] = manifest_digest(entry["digest"])
    if children.keys() != ARCHES.keys():
        raise ValueError(f"Expected linux/amd64 and linux/arm64, got {list(children)}")
    return children


def publish(registry, version, build, verify):
    tag = version.replace("+", "_")
    existing = registry.inspect(tag)
    digest = manifest_digest(build()) if existing is None else content_digest(existing)
    raw = registry.inspect(digest)
    if raw is None or content_digest(raw) != digest:
        raise ValueError(f"Cannot verify index {digest}")
    for arch, child in platforms(raw, version).items():
        verify(arch, child)
    if existing is None:
        registry.tag(digest, tag)
    if registry.inspect(tag) != raw:
        raise ValueError(f"Version tag {tag} differs from verified index {digest}")
    return digest


NUMBER = r"(?:0|[1-9][0-9]*)"
IDENT = r"[0-9A-Za-z-]+"
VERSION = re.compile(rf"({NUMBER})\.({NUMBER})\.({NUMBER})(?:-({IDENT}(?:\.{IDENT})*))?(?:\+{IDENT}(?:\.{IDENT})*)?")


def stable_key(version):
    parsed = VERSION.fullmatch(version)
    if parsed and parsed[4] is None:
        return tuple(map(int, parsed.group(1, 2, 3)))
    return None


def promote_latest(registry):
    # Actions can coalesce pending jobs in a concurrency group. Reconcile all
    # published stable tags under the latest lock, even on an older retry.
    candidates = []
    for tag in registry.tags():
        version = tag.replace("_", "+")
        key = stable_key(version)
        if key is not None:
            candidates.append((key, version, tag))
    if not candidates:
        return
    key, version, tag = max(candidates)
    raw = registry.inspect(tag)
    platforms(raw, version)
    latest = registry.inspect("latest")
    if latest is not None:
        current = json.loads(latest)["annotations"]["org.opencontainers.image.version"]
        platforms(latest, current)
        if current == version and latest != raw:
            raise ValueError(f"latest conflicts with immutable version {tag}")
        if key <= stable_key(current):
            return
    registry.tag(content_digest(raw), "latest")
    if registry.inspect("latest") != raw:
        raise ValueError("latest differs from the verified version index")


IMAGE = "ghcr.io/kirchdev/bumpthis"
DOCKERFILE = Path(__file__).resolve().parents[1] / "Dockerfile"


class Ghcr:
    def __init__(self, image=IMAGE):
        self.image = image

    def reference(self, ref):
        separator = "@" if ref.startswith("sha256:") else ":"
        return f"docker://{self.image}{separator}{ref}"

    def inspect(self, ref):
        result = subprocess.run(["skopeo", "inspect", "--raw", self.reference(ref)], capture_output=True)
        if result.returncode == 0:
            return result.stdout
        error = result.stderr.decode()
        if re.search(r': (manifest unknown|name unknown)(?:[\s:"]|$)', error, re.IGNORECASE):
            return None
        raise RuntimeError(error)

    def tags(self):
        return json.loads(subprocess.check_output(["skopeo", "list-tags", f"docker://{self.image}"]))["Tags"]

    def tag(self, digest, tag):
        subprocess.run(["skopeo", "copy", "--all", "--preserve-digests",
                        self.reference(digest), self.reference(tag)], check=True)


def build_index(assets, version, *, image=IMAGE, dockerfile=DOCKERFILE, build_args=(), context=None):
    metadata = assets / "build-result.json"
    subprocess.run([
        "docker", "buildx", "build", "--platform", "linux/amd64,linux/arm64",
        "--file", dockerfile, "--metadata-file", metadata, "--provenance=false", "--sbom=false",
        "--annotation", f"index:org.opencontainers.image.version={version}",
        "--output", f"type=image,name={image},push-by-digest=true,push=true,oci-mediatypes=true",
        *build_args, context or assets,
    ], check=True)
    return json.loads(metadata.read_text())["containerimage.digest"]


def verify_binary(assets, arch, child):
    ref = f"{IMAGE}@{child}"
    container = subprocess.check_output(
        ["docker", "create", "--platform", f"linux/{arch}", ref], text=True,
    ).strip()
    try:
        binary = assets / "installed-bumpthis"
        subprocess.run(["docker", "cp", f"{container}:/usr/local/bin/bumpthis", binary], check=True)
        if binary.read_bytes() != (assets / arch / "bumpthis").read_bytes():
            raise ValueError(f"{ref} does not contain the released {arch} binary")
        # Debian's python3 is a symlink. Follow it in the stopped child so the
        # arm64 check verifies the interpreter without executing target code.
        subprocess.run(["docker", "cp", "-L", f"{container}:/usr/bin/python3",
                        assets / "installed-python3"], check=True)
    finally:
        subprocess.run(["docker", "rm", container], check=True)
    if arch == "amd64":
        smoke_mount(ref)


def smoke_mount(ref):
    with tempfile.TemporaryDirectory() as tmp:
        subprocess.run(["git", "init", "-q", "--template=", tmp], check=True)
        subprocess.run(["git", "-C", tmp, "-c", "user.name=CI", "-c", "user.email=ci@example.org",
                        "-c", "commit.gpgsign=false",
                        "commit", "-q", "--allow-empty", "-m", "feat: fixture"], check=True)
        run = ["docker", "run", "--rm", "--network=none", "-v", f"{tmp}:/repo:ro"]
        shell_check = """python3 -I -c 'import json, os, pathlib, re, shlex, subprocess, sys'
bumpthis next --json"""
        for cmd in ([ref, "next", "--json"], ["--entrypoint", "sh", ref, "-ec", shell_check]):
            report = json.loads(subprocess.check_output([*run, *cmd]))
            if report["data"]["nextVersion"] != "0.1.0":
                raise ValueError("Image could not predict the fixture's next version")


def publish_release(tag):
    version = tag.removeprefix("v")
    if version == tag or not VERSION.fullmatch(version) or len(version) > 128:
        raise ValueError(f"Expected a CLI version tag representable in GHCR, got {tag!r}")
    with tempfile.TemporaryDirectory() as tmp:
        assets = Path(tmp)
        archives = [f"bumpthis-{arch}-unknown-linux-musl.tar.gz" for arch in ARCHES.values()]
        patterns = []
        for name in ["SHA256SUMS", *archives]:
            patterns.extend(["--pattern", name])
        subprocess.run([
            "gh", "release", "download", tag, "--repo", "kirchDev/bumpthis", "--dir", assets,
            *patterns,
        ], check=True)
        prepare(assets)
        digest = publish(Ghcr(), version, lambda: build_index(assets, version),
                         lambda arch, child: verify_binary(assets, arch, child))
        print(f"{IMAGE}:{version.replace('+', '_')} verified at {digest}")


if __name__ == "__main__":
    if sys.argv[1:] == ["latest"]:
        promote_latest(Ghcr())
    elif len(sys.argv) == 3 and sys.argv[1] == "publish":
        publish_release(sys.argv[2])
    else:
        sys.exit("Usage: release_image.py publish <verified-cli-tag> | latest")
