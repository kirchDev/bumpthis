# Predict a release in GitHub Actions

After a CLI release containing `ci-run`, copy [predict.yml](predict.yml) into your repository’s `.github/workflows/` directory. Replace the illustrative `v1.2.3` with an exact published CLI tag. The action commit SHA pins the installer, and the `version` input pins the executable. The action checks the archive against the same release’s `SHA256SUMS` before installation.

Use a Linux x86_64 or arm64 runner with Bash, curl, GNU tar and sha256sum. Check out the full history and tags with `fetch-depth: 0` so bumpthis can find the previous release. The installed `bumpthis` executable is also available on `PATH` in later steps of the job.

The default command is `next`. A successful prediction sets the following string outputs.

| Output | Pending release | No pending release |
| --- | --- | --- |
| `pending` | `true` | `false` |
| `next-version` | Predicted version, such as `1.4.0` | Empty string |
| `bump` | `major`, `minor`, or `patch` | `none` |

Both outcomes exit successfully. Use the `command` input to pass a subcommand and arguments, such as `next --component api` or `explain`. Quote arguments containing spaces. Other commands return the CLI’s exit status and leave the prediction outputs unset.

To run the same action on Forgejo, Gitea, or Codeberg, or to select an HTTPS release-asset mirror with `asset-base-url`, use the action revision pinned in the [Forgejo and Gitea example](../forgejo-gitea-actions/README.md).

## Preview a pull request before merging

Copy [the PR preview example](pr-preview.yml) into your repository’s `.github/workflows/` directory. `BUMPTHIS_CLI_VERSION` at the top of the file pins the CLI release. Choose one that supports every key in your configuration.

GitHub blocks `pull_request_target` in public repositories by default, and the run ends in `startup_failure` without any job. Under **Settings → Actions → Policies**, add an active policy that targets `.github/workflows/pr-preview.yml` and allows the `pull_request_target` event.

The **bumpthis / PR title** check on the current PR head contains the release preview. The forecast follows the repository's merge settings and the base branch's rules, preferring squash, then a merge commit, then rebase. It includes changes already pending on the base and shows the PR's contribution for each affected component. Managed release PRs get title lint and a pointer to the changelog in the PR body.

The calculation job reads the base checkout and PR metadata with `contents: read` and `pull-requests: read`. The publisher uses `GITHUB_TOKEN` with `checks: write` and `pull-requests: read`. It runs the pinned CLI without a checkout, verifies the open PR’s base, head and title, and records delivery in the job summary. The example uses `publish --no-comment` for check-only delivery, so any earlier preview comments remain in the timeline. The workflow serializes runs per PR.

To have your GitHub App own the check, grant it Checks write access and mint a repository-scoped installation token in the publish job with Checks write and Pull requests read. See step 3 of [Preview GitHub pull requests](../../docs/6.integrate/1.run-in-ci.md#preview-github-pull-requests) for how to pass the token and identify the App to the CLI.

CI adapters use `bumpthis ci-run PROVIDER -- "$BUMPTHIS_COMMAND"` to pass a quoted command string. The CLI preserves the command's exit status and writes runner variables for successful predictions. Woodpecker forwards ordinary CLI output. On Actions, a successful `release --json` also writes its compact JSON document to the `result` output.
