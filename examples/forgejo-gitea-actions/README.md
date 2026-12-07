# Predict a release on Forgejo, Gitea, or Codeberg

After a CLI release containing `ci-run`, copy [predict.yml](predict.yml) into `.forgejo/workflows/` on Forgejo or Codeberg, or `.gitea/workflows/` on Gitea. Enable Actions on the repository and set `runs-on` to a registered Linux x86_64 or arm64 runner. The job environment needs Git, Bash, curl, GNU tar, sha256sum, and Node.js for the checkout action.

The workflow pins both actions by full URL and commit SHA. Set `version` to the exact CLI release tag to install. Checkout fetches the complete history and tags so the default `next` command can find the previous version. The step exposes `pending`, `next-version`, and `bump`, and places the verified executable on the job’s PATH. See the [shared action inputs and outputs](../github-actions/README.md).

## Run from mirrors

If the runner cannot reach GitHub, replace **both** `uses` URLs with fully qualified URLs of reachable Git mirrors containing the pinned commits. Keep each `@<sha>` suffix. Uncomment `asset-base-url` and set it to the HTTPS directory where your instance serves the CLI assets. For a release-asset mirror on your forge, this can be `https://forge.example/tools/bumpthis/releases/download`.

The action appends the `version` tag to that directory. A mirror supporting both Linux architectures for `v1.2.3` has the following layout.

```text
v1.2.3/SHA256SUMS
v1.2.3/bumpthis-x86_64-unknown-linux-musl.tar.gz
v1.2.3/bumpthis-aarch64-unknown-linux-musl.tar.gz
```

Mirror the original checksum manifest and archives together. The action verifies the selected archive against the manifest from that same directory before running it. Omitting `asset-base-url` uses the upstream GitHub release assets.
