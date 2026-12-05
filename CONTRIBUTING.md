# Contributing to bumpthis

This project follows the [Contributor Covenant Code of Conduct](CODE_OF_CONDUCT.md). By participating, you agree to uphold it.

## Reporting issues

- **Questions, ideas, possible bugs**: the [Discord forum](https://discord.kirch.dev/).
- **Confirmed bugs**: a [Bug report](https://github.com/kirchDev/bumpthis/issues/new?template=bug_report.yml), with a minimal reproduction.
- **Features**: a [Feature request](https://github.com/kirchDev/bumpthis/issues/new?template=feature_request.yml).
- **Security vulnerabilities**: **never** a public issue — follow [SECURITY.md](SECURITY.md).

## Development setup

Requires [rustup](https://rustup.rs/), Node **24+** and pnpm **12**. `rust-toolchain.toml` pins the Rust version, and rustup installs it on the first `cargo` call. After cloning, `pnpm install` wires the husky hooks. `pnpm check` is the gate CI runs — lint, format and the policy check for the meta layer, then `cargo fmt`, `cargo clippy` and `cargo test` for the workspace. Keep it green before you push; `pnpm check:fix` fixes lint and format.

## Branching & PRs

1. Branch off `dev` and open the PR against `dev`. Never push to `main`.
2. Conventional Commits, enforced by commitlint. Mark a breaking change with `!` or a `BREAKING CHANGE:` footer.
3. One concern per PR.
4. Changing behaviour? Update the README, the docs or the comment beside it.

Husky lints and formats staged files on commit; if a hook fails, fix it and commit again — **no `--no-verify`** unless explicitly asked.

## AI agents

Agent guidance lives in [`AGENTS.md`](AGENTS.md). Claude Code (v2.1.277+) loads it only while no `CLAUDE.md` or `CLAUDE.local.md` sits in or above the working directory — don't add a `CLAUDE.md`.

## Releases

bumpthis releases all workspace members together. Merge the promotion PR from `dev` into `main` with a merge commit to preserve its Conventional Commits. The highest member bump determines the shared version. The CLI tag is `v<version>` and the other crates use `<component>-v<version>`. Add each new member to the components and the linked group in `bumpthis.toml`.

### Rehearse locally

With the locked Cargo dependencies cached, run `cargo test --locked --offline -p bumpthis --test release_pr rehearses_the_first_workspace_release`. The rehearsal creates a tagless Git repository with this workspace's sources, manifests, Cargo.lock and native config. The GitHub API fixture supplies a signed commit object and records the managed PR and release notes. The test merges the PR locally, rebuilds with the generated lockfile, checks every annotated tag at the merge commit and repeats publication to check for duplicate writes.

### Cut a release

**The first public release is on hold.** The maintainer must review the complete implementation and separately approve the first live operation. A passing rehearsal, green CI or a merge grants no publication approval. Live acceptance remains outstanding until the managed PR, its verified tags and forge notes, the publisher handoffs and a repeat run have been checked on GitHub.

1. After approval, open **Actions → Release → Run workflow**, select `main` and choose `prepare`. Leave the PR number empty and confirm approval. Only a repository maintainer or admin can run the writer. It builds the CLI from the reviewed full commit SHA in `release.yml`, using that revision's Rust toolchain and committed Cargo.lock. Updating the bootstrap requires a reviewed change to the pin and another rehearsal.
2. Open the managed PR from `bumpthis/release/main`. A writer selects **Approve workflows to run** in the PR merge box. GitHub queues CI and CodeQL for approval when the workflow token opens, synchronizes or reopens the PR. A second `prepare` refreshes the same PR. After a head change, approve the new runs if prompted. [GitHub workflow-token event behavior](https://docs.github.com/en/actions/concepts/security/github_token#when-github_token-triggers-workflow-runs)
3. Review the shared versions, path dependencies, Cargo.lock and each crate's dated changelog. Confirm that the current head shows **Verified** for the Actions bot, the lint and format job actually ran, `CI / Gate` passed and the required CodeQL analysis reported for that head. Use **Create a merge commit** once the ruleset permits the merge.
4. Dispatch **Release** on `main` again, choose `publish`, enter the merged **managed release PR** number and confirm approval. bumpthis verifies the merge and publishes annotated tags and per-crate notes at its exact commit. The binary publisher receives the successful release JSON. Its verified CLI tag also selects the image to publish.
5. Verify the forge notes, tags, Linux archives, SHA-256 checksums and image for that CLI tag. To resume an interrupted publication, repeat `publish` with the same PR number. bumpthis checks the existing records before completing missing writes.

Both operations use the repository-scoped `GITHUB_TOKEN` and the same pinned CLI with `--github-actions-signing`. Prepare submits the planned Git tree and single parent through the GitHub API under the Actions bot identity. GitHub supplies the signature. bumpthis checks the verified identity, returned SHA, tree, parent and managed message before updating the branch. Publish checks GitHub's verification for the merged PR's original head before writing tags or notes. The former `74a457a` bootstrap predates this mode. The only operator inputs are the dispatch operation, its approval and, for publish, the merged PR number. GitHub supplies the token and signing key. [GitHub bot signature verification](https://docs.github.com/en/authentication/managing-commit-signature-verification/about-commit-signature-verification#signature-verification-for-bots)

### Publish the GitLab Catalog component

The external GitLab project distributes the reviewed component from this repository. Its releases use stable SemVer tags such as `1.0.0`, independent of the CLI image version. Increment the component major for breaking changes to inputs, outputs or job behavior, minor for compatible features, and patch for compatible fixes.

1. Select the reviewed full bumpthis commit SHA. From a checkout at that SHA, set `source_sha` to it and assemble the files into a new local directory. This step works offline and can be rehearsed before publication approval.

   ```sh
   scratch=$(mktemp -d)
   python3 scripts/export_gitlab_component.py "$source_sha" "$scratch/catalog"
   ```

   The export contains the template, Catalog README, license, consumer example, tag pipeline and `SOURCE_COMMIT`. Run `pnpm check:gitlab` to exercise the export against two local revisions and run the component and downstream job on generated histories.

2. After separate owner approval for the first publication, the owner creates the external GitLab project, adds a project description, enables **CI/CD Catalog project** in project settings and grants consumers read access. Configure a Linux runner with the GitLab CLI (`glab` on PATH) for the release job. Restrict release tags to the maintainers who publish the component.
3. For the first version and every update, open a merge request in that project with the exported files at its root. Replace the previous export, including removal of obsolete exported files. Record the source SHA and proposed component version in the merge request. From the same reviewed bumpthis SHA, repeat the export into a fresh directory and compare it to a clean checkout of the proposed Catalog commit with `diff -ru --exclude=.git "$scratch/catalog" "$catalog_checkout"`. Resolve any difference upstream and regenerate the export before approval.
4. After the Catalog change is approved and merged, the owner tags that exact merged commit with the new component version. Its tag pipeline uses GitLab's `release` keyword to create the release in the Catalog project. The job log and the version's `SOURCE_COMMIT` identify the reviewed bumpthis source. To ship a correction, repeat the export and review with a new SemVer tag.

**Checks awaiting the first approved release**

- Confirm the CLI image publication builds and verifies the released binary and Python interpreter in both Linux image variants, and passes the amd64 runtime smoke test.
- Find the released component version in the GitLab CI/CD Catalog. On GitLab.com, resolve its versioned include and pull the released CLI image on a consumer runner.
- Run the consumer example on pending and no-release histories. Verify that GitLab uploads `.bumpthis-gitlab.env` and passes all three variables to the downstream job, including the empty `BUMPTHIS_NEXT_VERSION=` for a no-release history.
- Repeat the include, image pull, report upload and downstream checks on self-managed GitLab using a tagged import or mirror of the component and a registry mirror of the multi-platform image.

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
