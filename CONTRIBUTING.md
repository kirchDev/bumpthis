# Contributing to bumpthis

This project follows the [Contributor Covenant Code of Conduct](CODE_OF_CONDUCT.md). By participating, you agree to uphold it.

## Reporting issues

- **Questions, ideas, possible bugs**: the [Discord forum](https://discord.kirch.dev/).
- **Confirmed bugs**: a [Bug report](https://github.com/kirchDev/bumpthis/issues/new?template=bug_report.yml), with a minimal reproduction.
- **Features**: a [Feature request](https://github.com/kirchDev/bumpthis/issues/new?template=feature_request.yml).
- **Security vulnerabilities**: **never** a public issue — follow [SECURITY.md](SECURITY.md).

## Development setup

Requires [rustup](https://rustup.rs/), Node **24+** and pnpm **12**. `rust-toolchain.toml` pins the Rust version, and rustup installs it on the first `cargo` call. After cloning, `pnpm install` wires the husky hooks. `pnpm check` is the gate CI runs — lint, format and the policy check for the meta layer, then `cargo fmt`, `cargo clippy` and `cargo test` for the workspace and the WASM playground's build and test. Keep it green before you push; `pnpm check:fix` fixes lint and format. On Linux, the offline CLI tests use `strace` to deny socket creation in the command and its subprocesses.

### Repository layout

| Crate               | Role                                                                    |
| :------------------ | :---------------------------------------------------------------------- |
| `crates/core`       | Commit parsing, bump rules and changelog rendering — no I/O, WASM-ready |
| `crates/git`        | Reads commits and tags from the repository                              |
| `crates/config`     | Loads the configuration                                                 |
| `crates/forge`      | GitHub, GitLab, Bitbucket Cloud, Forgejo (Codeberg) and Gitea adapters  |
| `crates/cli`        | The `bumpthis` binary                                                   |
| `crates/mcp`        | The MCP server behind `bumpthis mcp`                                    |
| `crates/playground` | The core as WebAssembly, with the browser demo                          |

The Node package at the root is only the meta layer — lint, format, commit hooks and the `pnpm check` gate.

## Brand

Use `b!` for the mark and `bumpthis!` for the wordmark in plain text. The exclamation mark comes from Conventional Commits such as `feat!: remove the legacy API`, where it tells bumpthis the change is breaking. Only the exclamation mark is emerald. The letters use the ink color. The SVGs outline DejaVu Sans Mono Bold (700), so they render without a font file.

| Theme | Exclamation mark | Ink       | Background | ANSI truecolor    | ANSI 256  |
| ----- | ---------------- | --------- | ---------- | ----------------- | --------- |
| Light | `#047857`        | `#15171e` | `#ffffff`  | `38;2;4;120;87`   | `38;5;29` |
| Dark  | `#34d399`        | `#e8ebf2` | `#0b0f17`  | `38;2;52;211;153` | `38;5;43` |

`bumpthis --version` and `-V` show the bold wordmark with an emerald bang on a color terminal and print plain `bumpthis <version>` when stdout is redirected, `NO_COLOR` is nonempty, `TERM=dumb`, or `CLICOLOR=0`.

Use `wordmark.svg` for the full name and `mark.svg` for the compact mark. Both have a `-dark.svg` variant. The favicon follows the color scheme, and `favicon-small.svg` is tuned for 16 px. The [brand directory](docs/_assets/brand/) contains the artwork and [theme.json](docs/_assets/brand/theme.json). When updating the artwork, copy the favicon and both wordmarks to `apps/www/public/` for the docs site.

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

### Registry access

All six crates and six npm packages exist and trust `release.yml` in `kirchDev/bumpthis` with the environment `release`. The workflow publishes without a stored registry token.

A new crate or npm platform package needs the same setup by an owner before its first release:

1. Publish a `0.0.0` placeholder under the new name.
2. For a crate, add the **GitHub Actions** publisher under **Settings → Trusted Publishing** with the values above. [crates.io trusted publishing](https://crates.io/docs/trusted-publishing)
3. For an npm package, run this command with npm **11.15.0 or later** in an interactive terminal. [npm trust CLI](https://docs.npmjs.com/cli/v11/commands/npm-trust/)

```bash
npm trust github <package> --repo kirchDev/bumpthis --file release.yml --environment release --allow-publish
```

An npm trusted publisher expires unless the workflow publishes the package within two days. If it expires, find its ID with `npm trust list <package>`, revoke it with `npm trust revoke --id <id> <package>` if it is still listed, and add it again. [npm trusted publisher expiry](https://docs.npmjs.com/trusted-publishers/#trusted-publisher-configuration-expiry)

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
