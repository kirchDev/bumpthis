---
name: bumpthis
description: Use the bumpthis CLI to predict a release from Conventional Commits, explain its version, preview release notes, check a title, or diagnose a quiet release.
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

For `doctor`, exit 0 means all clear, 1 means findings, and 2 means execution
failed. For each finding, use its `code` and optional `location` to identify
what needs attention. Apply the relevant `suggestion` within the user's scope,
then rerun `doctor` to see whether unavailable checks can now finish.

Use `bumpthis --help` to list commands and `bumpthis <command> --help` for options.
