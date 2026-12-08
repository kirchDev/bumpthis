# Contributing to bumpthis

This project follows the [Contributor Covenant Code of Conduct](CODE_OF_CONDUCT.md). By participating, you agree to uphold it.

## Reporting issues

- **Questions, ideas, possible bugs**: the [Discord forum](https://discord.kirch.dev/).
- **Confirmed bugs**: a [Bug report](https://github.com/kirchDev/bumpthis/issues/new?template=bug_report.yml), with a minimal reproduction.
- **Features**: a [Feature request](https://github.com/kirchDev/bumpthis/issues/new?template=feature_request.yml).
- **Security vulnerabilities**: **never** a public issue — follow [SECURITY.md](SECURITY.md).

## Development setup

Requires [rustup](https://rustup.rs/), Node **24+** and pnpm **12**. `rust-toolchain.toml` pins the Rust version, and rustup installs it on the first `cargo` call. After cloning, `pnpm install` wires the husky hooks. `pnpm check` is the gate CI runs — lint, format and the policy check for the meta layer, then `cargo fmt`, `cargo clippy` and `cargo test` for the workspace and the WASM playground's build and test. Keep it green before you push; `pnpm check:fix` fixes lint and format.

## Branching & PRs

1. Branch off `dev` and open the PR against `dev`. Never push to `main`.
2. Conventional Commits, enforced by commitlint. Mark a breaking change with `!` or a `BREAKING CHANGE:` footer.
3. One concern per PR.
4. Changing behaviour? Update the README, the docs or the comment beside it.

Husky lints and formats staged files on commit; if a hook fails, fix it and commit again — **no `--no-verify`** unless explicitly asked.

## AI agents

Agent guidance lives in [`AGENTS.md`](AGENTS.md). Claude Code (v2.1.277+) loads it only while no `CLAUDE.md` or `CLAUDE.local.md` sits in or above the working directory — don't add a `CLAUDE.md`.

## Releases

The crates share one version line. A release contains the crates that changed and the crates that depend on them, all at the next shared version. The others keep their version. The CLI also releases when a crate it uses changes. Merge the promotion PR from `dev` into `main` with a merge commit to preserve its Conventional Commits. The CLI tag is `v<version>` and the other crates use `<component>-v<version>`. Add each new member to the components and the version family in `bumpthis.toml`.

### Rehearse locally

With the locked Cargo dependencies cached, run `cargo test --locked --offline -p bumpthis --test release_pr rehearses_the_first_workspace_release`. The rehearsal creates a tagless Git repository with this workspace's sources, manifests, Cargo.lock and native config. The GitHub API fixture supplies a signed commit object and records the managed PR and release notes. The test merges the PR locally, rebuilds with the generated lockfile, checks every annotated tag at the merge commit and repeats publication to check for duplicate writes.

Run `pnpm check:distribution` to pack the six crates, install the CLI from those files, and exercise the npm launcher with local tarballs. The check makes no registry writes.

### One-time registry setup

An owner runs the setup from the repository root in an interactive Bash terminal with `curl` and `jq` installed. Repeat any step to resume after an interruption. The distribution change can merge into `dev` before setup. Wait to merge its managed release PR on `main` until all twelve packages exist and their trusted publishers are configured. Check that the first registry release includes the CLI and its five internal crates. A `0.0.0` placeholder cannot satisfy a dependency on an internal crate version already released on GitHub.

#### crates.io

Use a checkout of `dev` with the distribution change and all six Cargo versions still at `0.0.0`. Sign in to crates.io with an owner credential and publish the placeholders in dependency order.

```bash
cargo login
bash scripts/setup-registries.sh cargo
```

The script skips versions already in the public index and waits for each new entry. crates.io allows an initial burst of five new crate names and refills one slot every ten minutes. If Cargo reports HTTP 429, wait until the retry time printed by Cargo, then rerun the same command. [crates.io rate limits](https://crates.io/docs/rate-limits)

In each crate's **Settings → Trusted Publishing**, check for a matching **GitHub Actions** publisher and add it if it is missing. [crates.io trusted publishing](https://crates.io/docs/trusted-publishing)

| Field             | Value         |
| ----------------- | ------------- |
| Repository owner  | `kirchDev`    |
| Repository name   | `bumpthis`    |
| Workflow filename | `release.yml` |
| Environment       | `release`     |

#### npm

Use npm **11.15.0 or later** for `npm trust` and sign in with an owner account that has 2FA enabled. Expect browser 2FA prompts when signing in, publishing and configuring trust. [npm trust CLI](https://docs.npmjs.com/cli/v11/commands/npm-trust/)

```bash
npm --version
# If your npm is older than 11.15.0:
npm install -g 'npm@^11.15.0'
npm login --registry https://registry.npmjs.org
```

Publish the placeholders. The script skips versions already visible and waits for each new one to appear in the public registry. npm may assign `latest` to the `0.0.0` placeholder alongside `bootstrap`. A bare install can receive this placeholder without an executable until the first stable release.

```bash
bash scripts/setup-registries.sh npm
```

When the first workflow publish is ready to run within two days, configure the trusted publishers. The script waits for public package records, skips matching configurations and prompts you to confirm each new one.

```bash
bash scripts/setup-registries.sh npm-trust
```

The first successful publish binds each trusted publisher to the repository. If a configuration expires, find its ID with `npm trust list <package>`, revoke it with `npm trust revoke --id <id> <package>` if it is still listed, and repeat the trust step. [npm trusted publisher expiry](https://docs.npmjs.com/trusted-publishers/#trusted-publisher-configuration-expiry)

### Cut a release

The publish job runs in the GitHub environment `release`, which accepts only `main` and has no required reviewers. Merging the managed PR is the approval to publish. The organisation's Release App opens the managed PR, signs its commit and creates the tags and releases. The workflow mints a token for this repository from the App key in Bitwarden, which needs the secret `BWS_ACCESS_TOKEN`. The CLI is compiled in a separate job without credentials. The maintainer owns the first live publication.

1. Promote `dev` into `main` with a merge commit. The push starts **Release**, which builds the CLI from that checkout with its committed lockfile. The repository's own Action runs `release-pr --github-app-signing` with that binary to open or refresh `bumpthis/release/main`. This works even before a CLI binary has been published.
2. Review the versions, dependencies, Cargo.lock and dated changelogs in the managed PR. Check the Release App's **Verified** signature and the required checks for the current head, then use **Create a merge commit**. This merge starts the publication.
3. The push for that merge builds the Linux, macOS and Windows CLI archives, `SHA256SUMS` and SPDX documents. Follow the run in **Actions → Release**. After the build, the local Action runs `bumpthis release` with the merged PR number. It verifies the managed commit, tags it and attaches the binaries, checksums and signed evidence before making the CLI release public.
4. The publish job sends the released crates to crates.io. The npm job packs the verified archives from that run and publishes the launcher last. The image workflow receives the CLI tag from the successful release result.
5. To resume an interrupted run, choose **Re-run failed jobs** on the original run. Publication reuses the staged build inputs, checks the existing tags, assets, signatures and package checksums, and completes missing writes.

Use `alpha`, `beta` or `rc` as the prerelease channel when releasing bumpthis. If the npm job reports that `latest` is behind, an owner runs the `npm dist-tag add` command printed by the job and reruns the failed job.

Self-release is this repository's exception to the shared-workflow rule. CI, CodeQL and promotion still call `kirchDev/workflows`.

### Publish the GitLab Catalog component

The external GitLab project distributes the reviewed component from this repository. Its releases use stable SemVer tags such as `1.0.0`, independent of the CLI image version. Increment the component major for breaking changes to inputs, outputs or job behavior, minor for compatible features, and patch for compatible fixes.

1. Select the reviewed full bumpthis commit SHA. From a checkout at that SHA, set `source_sha` to it and assemble the files into a new local directory. This step works offline and can be rehearsed before publication approval.

   ```sh
   scratch=$(mktemp -d)
   cargo run --locked -p bumpthis --example export_gitlab_component -- "$source_sha" "$scratch/catalog"
   ```

   The export contains the template, Catalog README, license, consumer example, tag pipeline and `SOURCE_COMMIT`. Run `pnpm check:gitlab` to exercise the export against two local revisions and run the component and downstream job on generated histories.

2. After separate owner approval for the first publication, the owner creates the external GitLab project, adds a project description, enables **CI/CD Catalog project** in project settings and grants consumers read access. Configure a Linux runner with the GitLab CLI (`glab` on PATH) for the release job. Restrict release tags to the maintainers who publish the component.
3. For the first version and every update, open a merge request in that project with the exported files at its root. Replace the previous export, including removal of obsolete exported files. Record the source SHA and proposed component version in the merge request. From the same reviewed bumpthis SHA, repeat the export into a fresh directory and compare it to a clean checkout of the proposed Catalog commit with `diff -ru --exclude=.git "$scratch/catalog" "$catalog_checkout"`. Resolve any difference upstream and regenerate the export before approval.
4. After the Catalog change is approved and merged, the owner tags that exact merged commit with the new component version. Its tag pipeline uses GitLab's `release` keyword to create the release in the Catalog project. The job log and the version's `SOURCE_COMMIT` identify the reviewed bumpthis source. To ship a correction, repeat the export and review with a new SemVer tag.

**Checks awaiting the first approved release**

- Confirm the CLI image contains the released binaries for Linux amd64 and arm64 and runs a prediction against a mounted checkout.
- Find the released component version in the GitLab CI/CD Catalog. On GitLab.com, resolve its versioned include and pull the released CLI image on a consumer runner.
- Run the consumer example on pending and no-release histories. Verify that GitLab uploads `.bumpthis-gitlab.env` and passes all three variables to the downstream job, including the empty `BUMPTHIS_NEXT_VERSION=` for a no-release history.
- Repeat the include, image pull, report upload and downstream checks on self-managed GitLab using a tagged import or mirror of the component and a registry mirror of the multi-platform image.

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
