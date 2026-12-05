"""Install the selected bumpthis release and run it in the caller's checkout."""

import json
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import sys
import tarfile
import tempfile
# Isolated Python omits the entry point's directory from the module path.
sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_binary import UPSTREAM_ASSETS, install_release


def action_file(name):
    for prefix in ("GITHUB", "FORGEJO", "GITEA"):
        if path := os.environ.get(f"{prefix}_{name}"):
            return path
    raise ValueError(f"runner did not provide an Actions {name} file")


def install():
    directory = Path(tempfile.mkdtemp(prefix="bumpthis-", dir=os.environ["RUNNER_TEMP"]))
    try:
        executable = install_release(
            os.environ["BUMPTHIS_VERSION"], directory,
            system=os.environ.get("RUNNER_OS"), machine=os.environ.get("RUNNER_ARCH"),
            asset_base=os.environ.get("BUMPTHIS_ASSET_BASE_URL") or UPSTREAM_ASSETS,
        )
    except Exception:
        shutil.rmtree(directory)
        raise
    with open(action_file("PATH"), "a", encoding="utf-8") as path:
        print(directory, file=path)
    return executable


def main():
    args = shlex.split(os.environ["BUMPTHIS_COMMAND"])
    if not args:
        raise ValueError("command must contain a bumpthis subcommand")
    executable = install()
    if args[0] != "next":
        return subprocess.run([executable, *args]).returncode

    if "--json" not in args:
        args.append("--json")
    result = subprocess.run([executable, *args], stdout=subprocess.PIPE)
    sys.stdout.buffer.write(result.stdout)
    if result.returncode:
        return result.returncode

    report = json.loads(result.stdout)
    if report["schemaVersion"] != 1 or report["command"] != "next" or report["ok"] is not True:
        raise ValueError("expected a successful version 1 next result")
    data = report["data"]
    pending, version, bump = data["pending"], data["nextVersion"], data["bump"]
    if pending is False and version is None and bump == "none":
        version = ""
    elif not (pending is True and isinstance(version, str) and
              re.fullmatch(r"[a-zA-Z0-9.+-]+", version) and bump in ("major", "minor", "patch")):
        raise ValueError("invalid prediction in next result")
    with open(action_file("OUTPUT"), "a", encoding="utf-8") as output:
        print(f"pending={str(pending).lower()}\nnext-version={version}\nbump={bump}", file=output)
    return 0


if __name__ == "__main__":
    try:
        status = main()
        sys.exit(128 - status if status < 0 else status)
    except (OSError, ValueError, KeyError, tarfile.TarError) as error:
        sys.exit(f"bumpthis action: {error}")
