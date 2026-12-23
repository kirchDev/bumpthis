---
name: bumpthis
description: Use the bumpthis CLI to predict a release from Conventional Commits, explain its version, preview release notes, check a title, show the release impact of a commit or pull request before it lands, or diagnose a quiet release.
---

# Inspect a release with bumpthis

Run `bumpthis --version` first. This skill targets CLI major 0 and JSON schema major 1.
If the CLI major differs, or a JSON response has a different
`schemaVersion`, stop and warn the user. Show the matching install command,
replacing `X.Y.Z` with the version of the installed CLI.

```sh
pnpm dlx skills add https://github.com/kirchDev/bumpthis/tree/bumpthis-vX.Y.Z/skills/bumpthis
```

For a source build, use the skill from the same commit.

A release is quiet only when the CLI says so with `ok: true` and
`pending: false`. If the binary is missing, a major differs, `ok` is false or
stdout is not one JSON document, report the result as unknown and give the
reason. Do not work out a version from the commit types yourself.

Run these commands in the repository you want to inspect. In a monorepo, start
with `components` and pass `--component NAME` when a command needs a selection.

| Question                                   | Command                                      | Read from `data`                                                          |
| ------------------------------------------ | -------------------------------------------- | ------------------------------------------------------------------------- |
| What version comes next?                   | `bumpthis next --json`                       | `pending`, `nextVersion` (null when quiet), and `bump`                    |
| Why that bump?                             | `bumpthis explain --json`                    | `decidingCommit` and the rule for each entry in `commits`                 |
| What will the release notes say?           | `bumpthis changelog --json`                  | `markdown` for the preview or `entries` for individual changes            |
| Will this PR title or commit message pass? | `bumpthis lint --json "fix: restore search"` | `valid`, the prospective bump on acceptance, and any `findings`           |
| Why is a release missing or unexpected?    | `bumpthis doctor --json`                     | `findings`, skipped checks in `unavailable`, and context in `information` |
| Which packages will release?               | `bumpthis components --json`                 | Each name and prediction in `components`, plus `unassignedPaths`          |

With `--json`, parse the single document on stdout even on a nonzero exit.
Check the integer `schemaVersion` before reading fields. Ignore additional
fields within the supported major. A breaking change requires a new major.
Read `data` when `ok` is true. When `ok` is false, report `error.code`,
`error.message` and `error.suggestion`.

## Check a proposed title

Use this for a commit or pull request that has not landed. The HEAD that
`impact` reads must not contain the change yet, otherwise `beforeNextVersion`
already includes it.

For staged changes, run this in the repository:

```sh
git rev-parse HEAD
git branch --show-current
git status --porcelain
bumpthis components --json
git -c core.quotePath=false diff --cached --name-only --no-renames
bumpthis lint --component web --json 'feat: add a menu'
bumpthis impact --json <<'JSON'
{"message": "feat: add a menu", "paths": ["web/menu.ts"]}
JSON
```

`lint` checks the title and gives the bump of the title alone. `impact` takes the
title and the changed paths, relative to the repository root, and returns one row
per affected component. No rows means that no component owns the paths you passed.
A null `afterNextVersion` means that the change triggers no release.

`git diff --cached` lists staged changes only, so it misses a change that is
already committed. For a pull request, take the paths from its file list and
include the old path of each renamed file. Or compare the branch with its base,
where `BASE_DIR` is an existing checkout of the base and `BASE_SHA` its revision:

```sh
git -C BASE_DIR rev-parse HEAD
git -c core.quotePath=false diff --name-only --no-renames BASE_SHA...HEAD
bumpthis impact --path BASE_DIR --json <<'JSON'
{"message": "feat: add a menu", "paths": ["web/menu.ts"]}
JSON
```

Pass `--path BASE_DIR` to `components` and `lint` too, and report the revision,
branch and local changes of that checkout.

If you cannot get the paths or the list is empty, report the impact as unknown.
`impact` succeeds without paths and returns no rows, which looks like a change
that affects no component.

Outside a repository, `lint` still succeeds with the default rules, and can
return `preOneBump` and `stableBump` instead of `bump`. That says nothing about a
repository, so stop if `git rev-parse HEAD` fails.

Label the result as hypothetical. It is not part of the release history.

## Inspect a pending release

```sh
git rev-parse HEAD
git branch --show-current
git status --porcelain
bumpthis components --json
bumpthis next --component api --json
bumpthis explain --component api --json
```

A release is pending when `pending` is true and `nextVersion` is a string. The
CLI calculates it from the commits since the last release tag. Label the result
as a prediction from committed history. It does not mean that a release pull
request is open or that the version is published.

## Report the result

In both cases, leave out `--component` when `components` lists only `.`. Report
these five points and never mix the two kinds of result:

| Point            | Proposed title                                                    | Pending release                                                                     |
| ---------------- | ----------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| Component        | Each `name` that `impact` returns                                 | The selected name                                                                   |
| Repository state | Revision, branch, local changes and any configuration notice      | The same                                                                            |
| Evidence         | The title and the paths                                           | `decidingCommit` and `commits`                                                      |
| Predicted effect | `beforeNextVersion`, `afterNextVersion` and `bump`, if it lands   | `currentVersion`, `nextVersion` and `bump` at that revision                         |
| Uncertainties    | The final title, paths or base can differ, and local tags can lag | Local tags and history can lag behind the remote, and local changes are not counted |

The CLI does not name the revision, so take it from Git. Predictions read commits
at HEAD but the configuration in the working copy. An uncommitted
`bumpthis.toml` therefore counts, and only a notice on stderr says so.

| Case                              | CLI result                                                              | Meaning                                                                         |
| --------------------------------- | ----------------------------------------------------------------------- | ------------------------------------------------------------------------------- |
| Quiet component                   | `ok: true`, `pending: false`, `nextVersion: null`                       | Nothing to release for this component at this revision                          |
| Change that triggers a release    | `beforeNextVersion: null` and a string `afterNextVersion`               | The component is quiet now and would release with this change                   |
| Breaking change                   | `bump: "major"` from 1.0.0 on, `minor` by default below 1.0.0           | Report the bump from the CLI, not the one you expect from `!`                   |
| Ambiguous component in a monorepo | `ok: false`, `cli.component_required`, exit code 2                      | Take the names from `components`. If the request does not settle which one, ask |
| Invalid title                     | `lint` gives `valid: false` and exit code 1, `impact` gives `ok: false` | Report the `findings`. The release impact is unknown until the title is fixed   |

These steps only read. They create no commits or tags, publish nothing and change
no configuration. Do not run `git fetch` for them, because it can create local
tags. Name missing remote tags as an uncertainty instead.

## Other tasks

For `doctor`, exit 0 means all clear, 1 means findings, and 2 means execution
failed. For each finding, use its `code` and optional `location` to identify
what needs attention. Apply the relevant `suggestion` within the user's scope,
then rerun `doctor` to see whether unavailable checks can now finish.

Use `bumpthis --help` to list commands and `bumpthis <command> --help` for options.

Only for a request to migrate from another release tool, use the skill for
[release-please](https://github.com/kirchDev/bumpthis/blob/main/skills/bumpthis-migrate-release-please/SKILL.md)
or [release-me](https://github.com/kirchDev/bumpthis/blob/main/skills/bumpthis-migrate-release-me/SKILL.md).
