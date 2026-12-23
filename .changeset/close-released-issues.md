---
'bumpthis': minor
---

## Fixed issues close with the release

bumpthis now closes the issues that a release fixes when their pull requests merged into an integration branch.

After the update, repositories with `integration-branches` on GitHub or GitLab close and comment on these issues after each stable release. The publishing token needs to write issues. On GitHub that is `issues: write`, which callers of `reusable-release.yml` request with its `close-released-issues` input. Without it, the run reports the missing access and the release still succeeds. Set `close-released-issues = false` to keep the issues open.
