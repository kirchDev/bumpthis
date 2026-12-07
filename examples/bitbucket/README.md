# Bitbucket Pipelines pipe

Copy the [example pipeline](bitbucket-pipelines.yml) to the root of your repository. Replace the illustrative `1.2.3` in the image reference with a published CLI version. Keep the full clone so bumpthis can read release tags and their commit history.

| Pipe variable | Default | Meaning |
| --- | --- | --- |
| `BUMPTHIS_COMMAND` | `next` | CLI command and arguments. Use quotes for a single argument with spaces, as in `lint "feat: add search"`. |
| `BUMPTHIS_VERSION` | Bundled CLI | Exact CLI release tag, including the `v` prefix. For example, `v1.2.3`. |

The pipe runs the CLI bundled in the image. To use a different release, change the image tag. If you also set `BUMPTHIS_VERSION`, it must match the bundled CLI tag.

A successful `next` prints the CLI’s JSON result and appends three lines to `BITBUCKET_PIPELINES_VARIABLES_PATH`. Pass this path into the pipe and declare all three names under the producing step’s `output-variables` to read them in later steps of the same pipeline.

| Shared variable | Release pending | No release pending |
| --- | --- | --- |
| `BUMPTHIS_PENDING` | `true` | `false` |
| `BUMPTHIS_NEXT_VERSION` | Predicted version | Empty string |
| `BUMPTHIS_BUMP` | `patch`, `minor` or `major` | `none` |

Other commands forward their output and exit status. Only a successful prediction writes shared variables.
