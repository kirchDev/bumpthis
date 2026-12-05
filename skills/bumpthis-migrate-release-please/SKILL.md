---
name: bumpthis-migrate-release-please
description: Migrate a GitHub repository from release-please to bumpthis. Compare each package's release prediction, plan configuration and workflow changes, then apply the confirmed plan on a migration branch.
---

# Migrate from release-please

Run `bumpthis --version` first. This skill targets CLI major 0 and JSON schema major 1. Check `schemaVersion` before reading `data` or `error` on each JSON response. If either major differs, stop and show the install command with `vX.Y.Z` replaced by the installed CLI's exact tag:

```sh
pnpm dlx skills add https://github.com/kirchDev/bumpthis/tree/vX.Y.Z/skills/bumpthis-migrate-release-please
```

For a source build, use the skill from the same commit.

## Plan before changing anything

1. Identify the repository, release target branch and its exact tip. Use a clean checkout of that revision with complete history and tags. Inventory the package paths, release-please config and manifest, workflow inputs, release jobs and consumers of their outputs. Include custom config paths or action-only settings in the report if the importer cannot read them.
2. Record release-please's own forecast. With the version used by the existing workflow, run `release-please release-pr --dry-run --repo-url OWNER/REPO --target-branch TARGET`, passing the same config, manifest and relevant overrides. This reads the remote target. Record each package's proposed version and changes, including packages with no release pending. If the run fails or the local and remote tips differ, resolve the baseline before comparing.
3. Check bumpthis's import with `bumpthis components --config-source release-please-config.json --json`, then `bumpthis next --config-source release-please-config.json --component NAME --json` for each component. Capture stderr, diagnostics and the JSON result. Native config takes precedence even with a source selector. If one already exists, report the collision and plan how to reconcile it. Match packages by path and show release-please's version beside the imported forecast.
4. Inventory open release-please PRs by repository, target and head. Save URLs, package versions, included commits, file updates, manual edits and use of `autorelease:` labels. Present the proposed file changes, release jobs, replacement PRs and label cleanup. List **every unmapped setting** with its source, key, affected package, reason and proposed disposition. Include version blockers and manual workflow steps even if prediction fails.
5. **Wait for the human to confirm the plan before any changes**, including creating a branch, running `init`, editing files, pushing, closing PRs or changing labels. `bumpthis init` can write on its first invocation. Surface any version difference with `bumpthis explain --config-source release-please-config.json --component NAME --json`; ask for an adjustment or explicit acceptance of the specific new version.

## Apply the confirmed plan

1. Create a dedicated migration branch at the recorded target tip. If the target moved, refresh the comparison. Run `bumpthis init --config-source release-please-config.json`. Use `--accept-omissions` or `--overwrite` only for the omissions or overwrite the human approved. Preserve each diagnostic. A version-affecting omission requires an agreed mapping or equivalent native rule.
2. At the same commit, run `bumpthis next --component NAME --json` for every component using the generated native config. Show each release-please baseline and native version side by side, including quiet states. On a mismatch, **stop**, show `bumpthis explain --component NAME --json`, and continue only after the human accepts that difference or the adjusted config produces the agreed result.
3. Replace directly owned `googleapis/release-please-action` steps with `kirchDev/bumpthis@<verified commit SHA>`. Set the action's `version` input to the matching published CLI tag. Check out the full target history and tags. For PR preparation use `command: release-pr --target TARGET --write` with the job's GitHub token and contents/pull-requests write permissions. For an existing release phase, preserve its approvals and wire the verified merged managed PR number into `release --pr NUMBER --target TARGET --write`. Keep release execution in that phase. Verify triggers, permissions and every downstream output or condition. Record external reusable workflows, unavailable artifacts and unsupported automation as manual steps with their owners.
4. Remove the approved release-please config and manifest only after their replacements are verified. Preserve changelogs, historical tags and unrelated workflows. Run the repository's checks and commit the reviewed migration with a Conventional Commit. Offer a migration PR, pushing only its dedicated branch.
5. At the confirmed cutover, once the migration has landed on the release target and the old writer is inactive, recheck the recorded PRs and target. Have bumpthis open its managed release PR with the approved prepare job or `bumpthis release-pr --target TARGET --write`. Compare its base, commit range, package versions and file updates to the old PRs. If coverage matches, close the superseded open PRs with a link to the replacement. If it differs, keep them open and report what is missing. Remove obsolete `autorelease:` labels only where the confirmed plan covers their use; preserve labels still used elsewhere.

Report the migration branch and commit, comparison by package, every unmapped setting and decision, checks, old and replacement PR URLs, and any pending cutover or manual jobs. A migration PR awaiting integration still has a pending cutover.
