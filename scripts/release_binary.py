"""Install an exact bumpthis CLI release from its Linux archive and SHA256SUMS."""

import hashlib
import io
from pathlib import Path
import platform
import re
import tarfile
import urllib.request
from urllib.parse import urlsplit

UPSTREAM_ASSETS = "https://github.com/kirchDev/bumpthis/releases/download"

NUMBER = r"(?:0|[1-9][0-9]*)"
PRERELEASE = rf"(?:{NUMBER}|[0-9A-Za-z-]*[A-Za-z-][0-9A-Za-z-]*)"
BUILD = r"[0-9A-Za-z-]+"
TAG = re.compile(rf"v{NUMBER}\.{NUMBER}\.{NUMBER}(?:-{PRERELEASE}(?:\.{PRERELEASE})*)?(?:\+{BUILD}(?:\.{BUILD})*)?")


def validate_tag(tag):
    if not TAG.fullmatch(tag):
        raise ValueError("version must be an exact CLI release tag such as v1.2.3")
    return tag


def install_release(tag, directory, *, system=None, machine=None, asset_base=UPSTREAM_ASSETS):
    """Install one verified executable in the caller's private directory."""
    validate_tag(tag)
    system = system or platform.system()
    machine = machine or platform.machine()
    arch = {"x64": "x86_64", "amd64": "x86_64", "x86_64": "x86_64",
            "arm64": "aarch64", "aarch64": "aarch64"}.get(machine.lower())
    if system.lower() != "linux" or arch is None:
        raise ValueError(f"unsupported runner {system}/{machine}; use Linux X64 or ARM64")

    asset = f"bumpthis-{arch}-unknown-linux-musl.tar.gz"
    url = urlsplit(asset_base)
    if (url.scheme != "https" or not url.hostname or url.username is not None
            or "?" in asset_base or "#" in asset_base):
        raise ValueError("asset-base-url must be an HTTPS directory URL without credentials, query or fragment")
    base = f"{asset_base.rstrip('/')}/{tag}"
    with urllib.request.urlopen(f"{base}/SHA256SUMS") as response:
        sums = response.read().decode("utf-8").splitlines()
    entry = re.compile(rf"([0-9a-fA-F]{{64}}) [ *]{re.escape(asset)}")
    hashes = [match[1].lower() for line in sums if (match := entry.fullmatch(line))]
    if len(hashes) != 1:
        raise ValueError(f"expected one SHA256SUMS entry for {asset}")
    with urllib.request.urlopen(f"{base}/{asset}") as response:
        archive = response.read()
    if hashlib.sha256(archive).hexdigest() != hashes[0]:
        raise ValueError(f"SHA256SUMS mismatch for {asset}")

    with tarfile.open(fileobj=io.BytesIO(archive), mode="r:gz") as tar:
        members = tar.getmembers()
        if (len(members) != 1 or not members[0].isreg()
                or members[0].name not in ("bumpthis", "./bumpthis")):
            raise ValueError(f"{asset} must contain a single executable named bumpthis")
        tar.extract(members[0], directory, filter="data")
    return Path(directory) / "bumpthis"
