"""Run a bumpthis command in Woodpecker's checked-out workspace."""

import os
from pathlib import Path
import shlex
import subprocess
import sys
import tarfile
import tempfile

BIN = Path(__file__).resolve().parent
sys.path.insert(0, str(BIN))
from release_binary import install_release, validate_tag


def main():
    args = shlex.split(os.environ.get("PLUGIN_COMMAND", "next"))
    if not args:
        raise ValueError("command must contain a bumpthis subcommand")

    # A runner may mount a checkout owned by a different user.
    index = int(os.environ.get("GIT_CONFIG_COUNT", 0))
    os.environ.update({
        "GIT_CONFIG_COUNT": str(index + 1),
        f"GIT_CONFIG_KEY_{index}": "safe.directory",
        f"GIT_CONFIG_VALUE_{index}": str(Path.cwd()),
    })
    bundled = (BIN / "bundled-cli-tag").read_text().strip()
    version = os.environ.get("PLUGIN_VERSION") or bundled
    if validate_tag(version) == bundled:
        return subprocess.run([BIN / "bumpthis", *args]).returncode

    with tempfile.TemporaryDirectory(prefix="bumpthis-") as directory:
        executable = install_release(version, directory)
        return subprocess.run([executable, *args]).returncode


if __name__ == "__main__":
    try:
        status = main()
        sys.exit(128 - status if status < 0 else status)
    except (OSError, ValueError, tarfile.TarError) as error:
        sys.exit(f"bumpthis Woodpecker plugin: {error}")
