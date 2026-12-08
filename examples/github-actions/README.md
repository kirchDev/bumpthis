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

Copy [the PR workflow](../../.github/workflows/pr-preview.yml) into your repository’s `.github/workflows/` directory. `BUMPTHIS_CLI_VERSION` at the top of the file pins the CLI release. Choose one that supports every key in your configuration.

GitHub blocks `pull_request_target` in public repositories by default, and the run ends in `startup_failure` without any job. Under **Settings → Actions → Policies**, add an active policy that targets `.github/workflows/pr-preview.yml` and allows the `pull_request_target` event.

Opening, reopening, synchronizing or editing a PR refreshes one bot-owned comment and the `bumpthis / PR title` commit status on its current head. The forecast adds one hypothetical squash commit with the current title to the base revision. Changed paths select the components, including both sides of renames. The next version includes changes already pending on the base. The title bump describes the proposed change.

The calculation job reads the base checkout and PR metadata. A separate publisher runs the pinned CLI without a checkout, verifies the open PR’s base, head and title, and records delivery in the job summary. The workflow serializes runs per PR. Installation uses the pinned Action’s `--version` command and the executable it places on `PATH`. Tests exercise the installer, Git history and forge responses locally.

CI adapters use `bumpthis ci-run PROVIDER -- "$BUMPTHIS_COMMAND"` to pass a quoted command string. The CLI preserves the command's exit status and writes runner variables for successful predictions. Woodpecker forwards ordinary CLI output. On Actions, a successful `release --json` also writes its compact JSON document to the `result` output.
