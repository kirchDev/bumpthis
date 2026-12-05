# Bitbucket Pipelines pipe

Copy [bitbucket-pipelines.yml](bitbucket-pipelines.yml) to the root of your Bitbucket repository. Keep the full clone so bumpthis can read release tags and their commit history. The example uses a versioned pipe image and passes the Pipelines shared variables file into the pipe. Replace the example image tag with a released pipe version when available. Registry publication and external listing await maintainer approval.

| Pipe variable | Default | Meaning |
| --- | --- | --- |
| `BUMPTHIS_COMMAND` | `next` | CLI command and arguments. Use quotes for a single argument with spaces, as in `lint "feat: add search"`. |
| `BUMPTHIS_VERSION` | Bundled CLI | Exact CLI release tag, including the `v` prefix. For example, `v1.2.3`. |

The pipe and CLI have independent versions. The pipe image contains the CLI from an exact bumpthis image tag. Omitting `BUMPTHIS_VERSION` or selecting that same CLI tag uses the bundled binary offline. For another tag, the pipe downloads the matching Linux release archive and its `SHA256SUMS` from the upstream bumpthis release. An invalid tag, unavailable download or failed checksum stops the step before the command runs.

A successful `next` appends three lines to `BITBUCKET_PIPELINES_VARIABLES_PATH`. Declare all three names under the producing step’s `output-variables` to read them in later steps of the same pipeline.

| Shared variable | Release pending | No release pending |
| --- | --- | --- |
| `BUMPTHIS_PENDING` | `true` | `false` |
| `BUMPTHIS_NEXT_VERSION` | Predicted version | Empty string |
| `BUMPTHIS_BUMP` | `patch`, `minor` or `major` | `none` |

Other commands forward their output and exit status. Only a successful prediction writes shared variables.

For a local image build, use the repository root as the build context and supply the immutable OCI tag of the CLI to bundle. The build checks that tag against the executable’s version. OCI tags encode SemVer build metadata with `_` in place of `+`.

```sh
docker build -f bitbucket/Dockerfile --build-arg CLI_IMAGE_TAG="${CLI_IMAGE_TAG:?}" -t bumpthis-bitbucket:local .
```
