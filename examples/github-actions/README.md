# Predict a release in GitHub Actions

After the first CLI binary release, copy [predict.yml](predict.yml) into your repository’s `.github/workflows/` directory. Replace the illustrative `v1.2.3` with an exact published CLI tag. The action commit SHA pins the installer, and the `version` input pins the executable. The action checks the archive against the same release’s `SHA256SUMS` before installation.

Use a Linux x86_64 or arm64 runner with Bash and Python 3.12 or later. Check out the full history and tags with `fetch-depth: 0` so bumpthis can find the previous release. The installed `bumpthis` executable is also available on `PATH` in later steps of the job.

The default command is `next`. A successful prediction sets the following string outputs.

| Output | Pending release | No pending release |
| --- | --- | --- |
| `pending` | `true` | `false` |
| `next-version` | Predicted version, such as `1.4.0` | Empty string |
| `bump` | `major`, `minor`, or `patch` | `none` |

Both outcomes exit successfully. Use the `command` input to pass a subcommand and arguments, such as `next --component api` or `explain`. Quote arguments containing spaces. Other commands return the CLI’s exit status and leave the prediction outputs unset.

To run the same action on Forgejo, Gitea, or Codeberg, or to select an HTTPS release-asset mirror with `asset-base-url`, use the action revision pinned in the [Forgejo and Gitea example](../forgejo-gitea-actions/README.md).
