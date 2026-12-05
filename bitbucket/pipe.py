"""Run bumpthis in a Bitbucket checkout and export successful next predictions."""

import json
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


def run_command(executable, args):
    prediction = args[0] == "next" or args[:2] == ["--json", "next"]
    if not prediction or "-h" in args or "--help" in args:
        return subprocess.run([executable, *args]).returncode
    if "--json" not in args:
        args.append("--json")
    result = subprocess.run([executable, *args], stdout=subprocess.PIPE)
    sys.stdout.buffer.write(result.stdout)
    if result.returncode:
        return result.returncode

    report = json.loads(result.stdout)
    schema = report["schemaVersion"]
    if (type(schema) is not int or schema != 1
            or report["command"] != "next" or report["ok"] is not True):
        raise ValueError("expected a successful version 1 next result")
    data = report["data"]
    pending, version, bump = data["pending"], data["nextVersion"], data["bump"]
    if pending is False and version is None and bump == "none":
        version = ""
    elif pending is True and isinstance(version, str) and bump in ("major", "minor", "patch"):
        validate_tag(f"v{version}")
    else:
        raise ValueError("invalid prediction in next result")
    with open(os.environ["BITBUCKET_PIPELINES_VARIABLES_PATH"], "a", encoding="utf-8") as file:
        file.write(f"BUMPTHIS_PENDING={str(pending).lower()}\n"
                   f"BUMPTHIS_NEXT_VERSION={version}\nBUMPTHIS_BUMP={bump}\n")
    return 0


def main():
    checkout = Path(os.environ["BITBUCKET_CLONE_DIR"]).resolve(strict=True)
    os.chdir(checkout)
    index = int(os.environ.get("GIT_CONFIG_COUNT", "0"))
    os.environ.update({
        "GIT_CONFIG_COUNT": str(index + 1),
        f"GIT_CONFIG_KEY_{index}": "safe.directory",
        f"GIT_CONFIG_VALUE_{index}": str(checkout),
    })
    args = shlex.split(os.environ.get("BUMPTHIS_COMMAND", "next"))
    if not args:
        raise ValueError("command must contain a bumpthis subcommand")
    bundled = (BIN / "bundled-cli-tag").read_text().strip()
    version = os.environ.get("BUMPTHIS_VERSION") or bundled
    if validate_tag(version) == bundled:
        return run_command(BIN / "bumpthis", args)
    with tempfile.TemporaryDirectory(prefix="bumpthis-pipe-") as directory:
        return run_command(install_release(version, directory), args)


if __name__ == "__main__":
    try:
        status = main()
        sys.exit(128 - status if status < 0 else status)
    except (OSError, ValueError, KeyError, TypeError, tarfile.TarError) as error:
        sys.exit(f"bumpthis pipe: {error}")
