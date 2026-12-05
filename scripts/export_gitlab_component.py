"""Export the reviewed bumpthis component to a new local Catalog project directory."""

import re
import subprocess
import sys
from pathlib import Path


def export(commit, output):
    git = ["git", "--no-replace-objects", "cat-file"]
    if (not re.fullmatch(r"[0-9a-f]{40}", commit)
            or subprocess.check_output([*git, "-t", commit]).strip() != b"commit"):
        raise ValueError("expected the full SHA of a reviewed bumpthis commit")

    sources = {
        "templates/bumpthis.yml": "templates/bumpthis.yml",
        "catalog/.gitlab-ci.yml": ".gitlab-ci.yml",
        "catalog/README.md": "README.md",
        "examples/gitlab/.gitlab-ci.yml": "examples/gitlab/.gitlab-ci.yml",
        "LICENSE": "LICENSE",
    }
    files = {target: subprocess.check_output([*git, "blob", f"{commit}:{source}"])
             for source, target in sources.items()}
    files["SOURCE_COMMIT"] = (commit + "\n").encode()

    output.mkdir()
    for name, contents in files.items():
        path = output / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(contents)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        sys.exit("Usage: export_gitlab_component.py <reviewed-full-sha> <new-directory>")
    try:
        export(sys.argv[1], Path(sys.argv[2]))
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(str(error))
