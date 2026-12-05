<div align="center">

# 🧰 bumpthis

**Releases that explain themselves: the version, the reason, the notes, the release**

[![Status: early development](https://img.shields.io/badge/status-early%20development-f59e0b?style=flat-square)](https://github.com/kirchDev/bumpthis/issues)
[![License: MIT](https://img.shields.io/github/license/kirchDev/bumpthis?style=flat-square&color=10b981)](LICENSE)

</div>

---

> [!IMPORTANT]
> **Status:** The CLI can predict the next version locally. Run `bumpthis --help` to see the commands available in your build. Publishing follows with release pull requests, Git tags and releases.

## 🤔 Why

bumpthis will cover the release workflow of release-please and semantic-release, including monorepos. From Conventional Commits it will calculate the next version, write the changelog, open a release pull request, then tag and publish the release.

bumpthis will also add features those tools leave out. Before publishing, you’ll be able to ask what will ship and why.

```bash
bumpthis next      # 1.4.0 (minor)
bumpthis explain   # which commit triggers which bump, and by which rule
```

The CLI will trace each bump to the commit and rule that triggered it, and explain why a component has nothing to release. It will detect how each pull request was merged and cancel out a reverted change in both the version calculation and the notes.

Git tags will be the only release state, so there’s no manifest to maintain. You’ll be able to preview a release locally and offline, with a token needed only for publishing. Agents will get the same answers through the CLI’s versioned `--json` schema or the MCP server.

## 📦 Installation

### Linux release binaries

Each CLI release publishes a static executable for each Linux target. Download assets from `https://github.com/kirchDev/bumpthis/releases/download/<tag>/<asset>` using the exact CLI tag, such as `v1.2.3`.

| Linux architecture | Release asset |
| :--- | :--- |
| x86_64 | `bumpthis-x86_64-unknown-linux-musl.tar.gz` |
| arm64 | `bumpthis-aarch64-unknown-linux-musl.tar.gz` |

Each `bumpthis-<target-triple>.tar.gz` contains only the executable `bumpthis` at its root. The same release provides `SHA256SUMS` with a SHA-256 checksum for every archive. After downloading your archive and `SHA256SUMS` into an empty directory, verify the archive before extracting it. For x86_64, run

```bash
archive=bumpthis-x86_64-unknown-linux-musl.tar.gz
awk -v file="$archive" '$2 == file' SHA256SUMS | sha256sum --check --strict - &&
  tar -xzf "$archive"
```

### Container image

For CLI releases with image support, set `BUMPTHIS_VERSION` to the released version without its leading `v`. The same image tag supports Linux amd64 and arm64. Mount a checkout with its history and tags at `/repo` to predict the next version.

```sh
docker run --rm -v "$PWD:/repo:ro" "ghcr.io/kirchdev/bumpthis:${BUMPTHIS_VERSION:?}" next
```

A generic CI shell step can use the runner’s checked-out workspace and save the prediction as JSON. The image includes Git, a POSIX shell and `bumpthis` on PATH.

```sh
docker run --rm -v "$PWD:/repo:ro" --entrypoint sh \
  "ghcr.io/kirchdev/bumpthis:${BUMPTHIS_VERSION:?}" -ec 'bumpthis next --json' > prediction.json
```

Version tags are immutable. Prereleases have their own tags, and `latest` follows the newest published stable version. For versions with SemVer build metadata, use `_` in place of `+` in the image tag.

### Bitbucket Pipelines pipe

Run a bumpthis command and pass its prediction to later steps with the [Bitbucket pipe and example pipeline](examples/bitbucket/README.md).

### GitLab CI/CD component

The [example `.gitlab-ci.yml`](examples/gitlab/.gitlab-ci.yml) includes the versioned `bumpthis` component and shows a downstream job that reads its prediction. Replace the example project path and component version after the first Catalog publication. The required `version` input pins the CLI image independently, using its OCI tag (for example `1.2.3` or `1.2.3-rc.1_build.2`). The `image` input selects the image repository and defaults to `ghcr.io/kirchdev/bumpthis`.

The job uses the runner’s checkout with full history and tags. The `command` input defaults to `next` and takes the subcommand first, followed by flags or quoted arguments, such as `next --component api` or `lint "feat: add search"`. A successful `next` publishes a dotenv report. Jobs with `needs: [{ job: bumpthis, artifacts: true }]` receive these variables in their scripts.

| Variable | Release pending | No release pending |
| :--- | :--- | :--- |
| `BUMPTHIS_PENDING` | `true` | `false` |
| `BUMPTHIS_NEXT_VERSION` | Predicted version | Empty string |
| `BUMPTHIS_BUMP` | `major`, `minor`, or `patch` | `none` |

Other commands return their CLI exit status. Reserve `.bumpthis-gitlab.env` in the job workspace for the result of a successful prediction.

**Self-managed GitLab.** Import or mirror the component project into a project on your instance, preserving its release tags and [template](templates/bumpthis.yml). Use the local project path after `$CI_SERVER_FQDN/` in the include and grant consumers read access. For a private registry, mirror the complete multi-platform bumpthis image under its original version tag, set `image` to that repository without a tag, and configure the runner’s registry credentials. The example uses a Linux Docker runner.

**First publication.** The owner will publish the first version from a reviewed source commit after separate release approval. The [Catalog publication procedure](CONTRIBUTING.md#publish-the-gitlab-catalog-component) covers the external project, versioning and subsequent updates. Release verification still requires finding that version in the Catalog, resolving its versioned include in a consumer pipeline, pulling the released image, and confirming that GitLab delivers the three dotenv values to the downstream job for pending and empty histories. Repeat the include, image pull and downstream checks on a self-managed instance using the mirrored project and registry.

### Woodpecker CI plugin

The [example Woodpecker pipeline](examples/woodpecker/.woodpecker.yml) checks out the full history and tags, then runs `next --json` in the workspace. Its image tag identifies the **plugin** version. Replace the illustrative tag with a published plugin tag after the first approved publication.

| Step setting | Default | Behavior |
| :--- | :--- | :--- |
| `command` | `next` | CLI command and arguments, such as `next --json` or `lint "feat: add search"`. Quotes group arguments. The plugin passes them directly to the CLI and returns its output and exit status. |
| `version` | CLI bundled in the image | Exact CLI tag including `v`, such as `v1.2.3`. Selecting a different tag downloads its Linux amd64 or arm64 release archive and verifies it against that release’s `SHA256SUMS` before execution. |

The default and an explicit match for the bundled tag work offline. An unavailable or unverified override fails the step. The pipeline needs network access to the upstream release assets only when selecting a different CLI.

The managed release PR versions `bumpthis-woodpecker` independently of the Rust workspace. At the annotated `bumpthis-woodpecker-v{version}` tag, [the plugin manifest](woodpecker/pyproject.toml) records the plugin version and [the CLI manifest](crates/cli/Cargo.toml) records the exact bundled CLI version. A plugin-only release reuses that CLI’s published image. When both components release together, the plugin waits for the CLI image.

After separate owner approval, a repository admin selects `publish-adapters` on the existing **Release → publish** dispatch for the merged managed release PR. The publisher builds the [plugin Dockerfile](woodpecker/Dockerfile) from the verified release commit and pins its CLI base by OCI index digest. It verifies the linux/amd64 and linux/arm64 images before assigning `ghcr.io/kirchdev/bumpthis-woodpecker:{version}` (with `_` for SemVer `+`). Retrying verifies the existing version tag. External Woodpecker catalog listing requires separate approval.

### Build from source

With the [Rust toolchain](https://rustup.rs/) installed, run

```bash
cargo install --git https://github.com/kirchDev/bumpthis --locked bumpthis
```

### Agent skills

Install with the [skills.sh CLI](https://skills.sh/) and select the skills you need.

```bash
pnpm dlx skills add kirchDev/bumpthis
```

| Skill | Use it to |
| :--- | :--- |
| [bumpthis](skills/bumpthis/SKILL.md) | Predict and explain a release, preview notes, or diagnose a quiet release with the CLI. |
| [bumpthis-migrate-release-please](skills/bumpthis-migrate-release-please/SKILL.md) | Plan and apply a migration from release-please. |
| [bumpthis-migrate-release-me](skills/bumpthis-migrate-release-me/SKILL.md) | Plan and apply a migration from release-me. |

Pass `--skill NAME` to install one skill. To pin it to the installed CLI, run `bumpthis --version` and replace `vX.Y.Z` with that exact release tag. For a source build, use the matching checkout.

```bash
pnpm dlx skills add kirchDev/bumpthis --skill bumpthis
pnpm dlx skills add https://github.com/kirchDev/bumpthis/tree/vX.Y.Z/skills/bumpthis
pnpm dlx skills add /path/to/bumpthis --skill bumpthis
```

## 🚀 Quick start

To predict a version offline, run this in a checkout with its release history and tags.

```bash
bumpthis next
```

The first version includes the following commands as they land.

| Command               | Answers                                                     |
| :-------------------- | :---------------------------------------------------------- |
| `bumpthis next`       | Which version comes next, and which kind of bump it is      |
| `bumpthis explain`    | Which commit or PR leads to which bump, and by which rule   |
| `bumpthis changelog`  | A preview of the release notes                              |
| `bumpthis lint "…"`   | Whether a PR title or commit message is a valid Conventional Commit |
| `bumpthis doctor`     | Why no release happens, with a concrete fix                 |
| `bumpthis components` | The components of a monorepo and their next versions       |
| `bumpthis mcp`        | Starts the MCP server over stdio                            |

## ✨ Features

All planned for the first version:

- **🔍 Explains every bump** — each version points back to the commit or PR and the rule that caused it.
- **🩺 Diagnoses silence** — `doctor` answers "why is nothing released?" and says what to do; every error message carries a fix.
- **🏷️ Git tags are the only state** — no manifest and no state file, so a local run and a CI run give the same result.
- **✈️ Offline, no token** — `next`, `explain`, `changelog` and `lint` work with the local checkout and its optional bumpthis configuration. By default they make no network requests and read no forge tokens or credentials. A CI job can run them with an empty environment. Fetch the history and tags you want to inspect before going offline.
- **One release note per identified PR** — `explain` shows how each commit was attributed. Merge ancestry, a `(#123)` subject suffix or a `Pull-Request: #123` trailer can establish identity offline. Pass `--github` to `explain` or `changelog` to look up merged PRs and titles for a github.com checkout with `GITHUB_TOKEN` or `GH_TOKEN`. The highest surviving commit bump determines the version in either mode.
- **↩️ Reverts cancel out** — a revert removes the entry it reverts; when nothing is left, there is no bump and no entry.
- **🤖 Built for agents** — `--json` on every command with a versioned schema, and an MCP server with read-only tools.

Configure bump rules, component paths and tag templates with an optional file at the repository root. See the [configuration reference](docs/2.configuration.md) for all keys and defaults.

### Compare a Rust library’s public API

Run `bumpthis next --check-api` to check the predicted bump against the public API at the last release tag and at HEAD. For a configured crate, use `bumpthis next --component api --check-api`. The check builds temporary copies of both committed revisions with `cargo-semver-checks`. Install the checker with `cargo install cargo-semver-checks --locked` and cache the library’s dependencies before running offline.

For example, removing a public function after `v1.2.3` in a `fix:` commit still predicts `1.2.4 (patch)`. The check warns that the public API requires a major bump. Before 1.0, a breaking change requires a minor bump by default. If a release tag, checker or build input is missing, the command returns the prediction and explains how to make the check available.

## 🤖 MCP server

`bumpthis mcp` serves read-only tools over stdio. With `bumpthis` on your PATH, register it in Claude Code from the project directory:

```bash
claude mcp add bumpthis -- bumpthis mcp
```

For another stdio client, set the command to `bumpthis` and the arguments to `["mcp"]`. The client launches the server and closes its input to stop it.

Call `list_components` with `{}` or an optional `path` to get the same JSON document as `bumpthis components --json`. Use the names in `data.components` to select a component for the other tools.

Call `next_version` with `{}` to predict the next release in the launch directory. An optional `path` selects another checkout or a subdirectory, using an absolute path or one relative to the launch directory. For a repository with multiple configured components, supply its name, for example `{"path":"../service","component":"api"}`. The result includes the current version, next version, bump kind, and whether a release is pending.

Call `impact_of_change` with a proposed PR title or full commit `message`. For example, `{"message":"fix: restore search","paths":["packages/api/search.rs"]}` previews every component that owns a changed path. Paths are relative to the repository root. Omit `paths` to preview a named `component` or the sole component. As with `next_version`, `path` selects the checkout. Each row in `data.components` gives the component name, the proposal’s own `bump`, and the predicted `beforeNextVersion` and `afterNextVersion`. A null version means no release is pending.

Call `explain_bump` with `{}` or an optional `path` to get the same JSON document as `bumpthis explain --json`. It includes each unreleased commit’s bump and rule, plus the ID of the deciding commit when a release is pending.

Call `preview_changelog` with `{}` for the launch directory or pass `{"path":"../service"}` for another checkout. As in `bumpthis changelog --json`, `data.markdown` holds the rendered release notes and `data.entries` lists the changes in the same order. The list is empty when no release is pending.

Call `lint_title` with a PR title or full commit message in the required `title` string. Optionally supply `path`, `component`, and either `branch` or `line` to select the version context. The tool returns the same document as `bumpthis lint --json`, including the prospective bump. An invalid title is a successful tool call (`isError: false`) with `valid: false`, diagnostics, and a suggested correction.

Call `doctor` with `{}` to inspect the launch directory or pass `{"path":"../service"}` to inspect another checkout. It returns the same findings, suggested fixes, and unavailable checks as `bumpthis doctor --json`.

## 🗂️ Layout

| Crate           | Role                                                                    |
| :-------------- | :---------------------------------------------------------------------- |
| `crates/core`   | Commit parsing, bump rules and changelog rendering — no I/O, WASM-ready |
| `crates/git`    | Reads commits and tags from the repository                              |
| `crates/config` | Loads the configuration                                                 |
| `crates/forge`  | GitHub, GitLab, Bitbucket Cloud, Forgejo (Codeberg) and Gitea adapters  |
| `crates/cli`    | The `bumpthis` binary                                                   |
| `crates/mcp`    | The MCP server behind `bumpthis mcp`                                    |

The Node package at the root is only the meta layer — lint, format, commit hooks and the `pnpm check` gate.

## 🗺️ Roadmap

Prediction and explanation come first, including local changelog previews. Publishing comes second, starting with release pull requests and continuing through tags and releases. Follow progress and priorities in the [issue tracker](https://github.com/kirchDev/bumpthis/issues).

## 🤝 Contributing

PRs welcome — branch off `dev` and open the PR against `dev`. Conventional Commits required (enforced via commitlint). Husky runs the project's linters/formatters on `git commit`.

> [!TIP]
> Run `pnpm check:fix` before pushing, then `pnpm check` — it is the gate CI runs, `cargo fmt`, `cargo clippy` and `cargo test` included.

On Linux, the offline CLI tests use `strace` to deny socket creation in the command and its subprocesses.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full workflow.

## 🛣️ Versioning

All crates share one [Semantic Versioning](https://semver.org/) version. bumpthis prepares the release PR and publishes the verified tags and per-crate release notes. See the [release instructions](CONTRIBUTING.md#releases).

## 📄 License

[MIT](LICENSE) © [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev)
