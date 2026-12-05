"""Read the commit and tags from a successful native release report."""

import re
import subprocess


def git(*args):
    return subprocess.check_output(["git", *args], text=True).strip()


def release_tags(report):
    if type(report["schemaVersion"]) is not int or report["schemaVersion"] != 1:
        raise ValueError("expected release JSON schema version 1")
    if report["command"] != "release" or report["ok"] is not True:
        raise ValueError("expected a successful version 1 release result")
    commit = report["data"]["commit"]
    tags = report["data"]["tags"]
    if not re.fullmatch(r"[0-9a-f]{40}", commit) or not isinstance(tags, list) or not tags:
        raise ValueError("expected a verified release commit and its tags")
    if not all(isinstance(tag, str) and tag for tag in tags):
        raise ValueError("expected nonempty release tag names")
    return commit, tags
