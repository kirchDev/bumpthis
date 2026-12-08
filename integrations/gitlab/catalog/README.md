# bumpthis GitLab CI/CD component

Use the `bumpthis` component to predict the next release from Conventional Commits. The consumer example at `examples/gitlab/.gitlab-ci.yml` includes the same template from GitHub and reads its prediction in a downstream job.

Pin the component with a Catalog release such as `@1.0.0`. Set the required `version` input to the released bumpthis CLI image tag. Set `image` to a registry mirror if needed. The `command` input defaults to `next` and takes the subcommand first, followed by its arguments.

A successful `next` exports `BUMPTHIS_PENDING`, `BUMPTHIS_NEXT_VERSION` and `BUMPTHIS_BUMP`. With no pending release their values are `false`, the empty string and `none`.

Each release records the full commit from kirchDev/bumpthis in `SOURCE_COMMIT`. On self-managed GitLab, import or mirror this project with its tags and use its local project path in the include.
