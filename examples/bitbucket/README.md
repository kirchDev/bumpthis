# Bitbucket Pipelines pipe

After the first approved publication, choose a `bumpthis-bitbucket-v<version>` release and download its `bitbucket-pipelines.yml` asset to the root of your Bitbucket repository. That pipeline calls the public image directly with `pipe: docker://ghcr.io/kirchdev/bumpthis-bitbucket:<version>`. Keep the full clone so bumpthis can read release tags and their commit history. [bumpthis releases](https://github.com/kirchDev/bumpthis/releases)

The [source pipeline](bitbucket-pipelines.yml) and [pipe metadata](../../pipe.yml) contain the template marker `@PIPE_VERSION@`. The released files contain the immutable image tag in its place. Bitbucket can run this image by its `docker://` reference without a separate Bitbucket repository. [Bitbucket's custom pipe image references](https://support.atlassian.com/bitbucket-cloud/kb/bitbucket-cloud-resolving-unable-to-find-image-workspace-repo-latest-locally-error-when-pulling-custom-pipes-image/)

| Pipe variable | Default | Meaning |
| --- | --- | --- |
| `BUMPTHIS_COMMAND` | `next` | CLI command and arguments. Use quotes for a single argument with spaces, as in `lint "feat: add search"`. |
| `BUMPTHIS_VERSION` | Bundled CLI | Exact CLI release tag, including the `v` prefix. For example, `v1.2.3`. |

Omitting `BUMPTHIS_VERSION` or selecting the bundled CLI tag uses the local binary offline. For another tag, the pipe downloads the matching Linux release archive and its `SHA256SUMS` from the upstream bumpthis release. An invalid tag, unavailable download or failed checksum stops the step before the command runs.

A successful `next` prints the CLI’s JSON result and appends three lines to `BITBUCKET_PIPELINES_VARIABLES_PATH`. Pass this path into the pipe and declare all three names under the producing step’s `output-variables` to read them in later steps of the same pipeline.

| Shared variable | Release pending | No release pending |
| --- | --- | --- |
| `BUMPTHIS_PENDING` | `true` | `false` |
| `BUMPTHIS_NEXT_VERSION` | Predicted version | Empty string |
| `BUMPTHIS_BUMP` | `patch`, `minor` or `major` | `none` |

Other commands forward their output and exit status. Only a successful prediction writes shared variables.

## How the pipe is released

The managed release PR updates the independent `bumpthis-bitbucket` component in `bitbucket/pyproject.toml`. When a maintainer approves adapter publication, the release workflow verifies the annotated pipe tag and the CLI release pinned by `crates/cli/Cargo.toml` at that commit. It builds the Linux amd64 and arm64 pipe images from the CLI index digest. Each image records its pipe version, source commit, CLI release tag and CLI index digest in OCI labels. Image tags encode SemVer build metadata with `_` in place of `+`.

After the image is verified, the workflow attaches the rendered `pipe.yml` and `bitbucket-pipelines.yml` to the matching GitHub release. A retry reuses identical assets and stops on conflicting content. The first registry publication and external listing await maintainer approval.
