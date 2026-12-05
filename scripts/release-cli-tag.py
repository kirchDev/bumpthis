"""Write the publisher's cli-tag output from a successful bumpthis release --json."""

import json
import re
import subprocess
import sys
import tomllib

from release_report import git, release_tags


def cli_tag(report):
    commit, tags = release_tags(report)

    # The workspace reserves the unprefixed v{version} namespace for crates/cli.
    candidates = [tag for tag in tags if re.match(r"v[0-9]+\.[0-9]+\.[0-9]+(?:[-+]|$)", tag)]
    if not candidates:
        return ""
    package = tomllib.loads(git("show", f"{commit}:crates/cli/Cargo.toml"))["package"]
    tag = candidates[0]
    if package["name"] != "bumpthis" or candidates != [f"v{package['version']}"]:
        raise ValueError("CLI tag does not match the released bumpthis manifest")
    ref = f"refs/tags/{tag}"
    if (
        git("cat-file", "-t", ref) != "tag"
        or git("rev-parse", "--verify", f"{ref}^{{commit}}") != commit
    ):
        raise ValueError("CLI tag does not identify the verified release commit")
    return tag


if __name__ == "__main__":
    try:
        tag = cli_tag(json.load(sys.stdin))
    except (ValueError, KeyError, TypeError, subprocess.CalledProcessError) as error:
        sys.exit(f"Cannot select CLI release tag: {error}")
    print(f"cli-tag={tag}")
