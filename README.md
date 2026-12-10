<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/_assets/brand/wordmark-dark.svg">
    <img src="docs/_assets/brand/wordmark.svg" alt="bumpthis" height="48">
  </picture>
</h1>

**Releases that explain themselves: the version, the reason, the notes, the release**

[![Status: early development](https://img.shields.io/badge/status-early%20development-f59e0b?style=flat-square)](https://github.com/kirchDev/bumpthis/issues)
[![License: MIT](https://img.shields.io/github/license/kirchDev/bumpthis?style=flat-square&color=10b981)](LICENSE)

</div>

---

> [!IMPORTANT]
> **Status:** No version has been published yet. Build from source to try it. Release binaries and the container image follow with the first release.

## 🤔 Why

bumpthis covers the release workflow of release-please and semantic-release, including monorepos. From Conventional Commits it calculates the next version, writes the changelog, opens a release pull request, then tags and publishes the release.

It also answers what those tools leave open: what will ship, and why. Each bump traces back to the commit and rule that caused it, and a quiet component comes with the reason it has nothing to release.

## 📦 Install & run

With the [Rust toolchain](https://rustup.rs/) installed, run

```bash
cargo install --git https://github.com/kirchDev/bumpthis --locked bumpthis
```

Then, in a checkout with its release history and tags:

```bash
bumpthis next      # 1.4.0 (minor)
bumpthis explain   # which commit triggers which bump, and by which rule
```

See [Installation](docs/1.getting-started/1.installation.md) for the release binaries, the container image and the agent skills.

<details>
<summary>All read-only commands</summary>

| Command               | Answers                                                     |
| :-------------------- | :---------------------------------------------------------- |
| `bumpthis next`       | Which version comes next, and which kind of bump it is      |
| `bumpthis explain`    | Which commit or PR leads to which bump, and by which rule   |
| `bumpthis changelog`  | A preview of the release notes                              |
| `bumpthis lint "…"`   | Whether a PR title or commit message is a valid Conventional Commit |
| `bumpthis doctor`     | Why no release happens, with a concrete fix                 |
| `bumpthis components` | The components of a monorepo and their next versions       |
| `bumpthis mcp`        | Starts the MCP server over stdio                            |

</details>

To prepare and publish a release, see [Manage a release pull request](docs/3.guides/03.manage-a-release-pull-request.md) and [Publish a release](docs/3.guides/04.publish-a-release.md).

## ✨ Features

- **🔍 Explains every bump** — each version points back to the commit or PR and the rule that caused it.
- **🩺 Diagnoses silence** — `doctor` answers "why is nothing released?" and says what to do.
- **🏷️ Git tags are the only state** — no manifest and no state file, so a local run and a CI run give the same result.
- **✈️ Offline, no token** — `next`, `explain`, `changelog` and `lint` need only the checkout. [How a version is decided](docs/2.concepts/1.how-a-version-is-decided.md)
- **📝 One release note per identified PR** — and a revert removes the entry it reverts.
- **📦 Monorepos** — components with their own versions, [linked groups, version families and dependents](docs/3.guides/01.release-a-monorepo.md).
- **🤖 Built for agents** — `--json` on every command with a [versioned schema](docs/4.reference/2.json-output.md), and a read-only [MCP server](docs/3.guides/12.connect-an-agent.md).
- **🔁 Runs in your CI** — [GitHub, GitLab, Bitbucket, Forgejo, Gitea and Woodpecker](docs/3.guides/11.run-in-ci.md).
- **🦀 Checks Rust APIs** — `next --check-api` [compares the bump with the public API](docs/3.guides/14.check-a-rust-api.md).

## ⚙️ Configuration

Configuration is optional. `bumpthis init` previews and writes a `bumpthis.toml`, and can import an existing [release-please, release-me or semantic-release setup](docs/3.guides/10.import-a-release-configuration.md).

```toml
[type-bumps]
docs = "patch"

[components.api]
path = "packages/api"
```

All keys and defaults are in the [configuration reference](docs/4.reference/1.configuration.md).

## 📚 Documentation

The [documentation](docs/index.md) holds the guides, the reference and the [architecture decisions](docs/99.adr/index.md).

## 🤝 Contributing

PRs welcome — branch off `dev` and open the PR against `dev`. Conventional Commits required (enforced via commitlint). Husky runs the project's linters/formatters on `git commit`.

> [!TIP]
> Run `pnpm check:fix` before pushing, then `pnpm check` — it is the gate CI runs, `cargo fmt`, `cargo clippy` and `cargo test` included.

On Linux, the offline CLI tests use `strace` to deny socket creation in the command and its subprocesses. See [CONTRIBUTING.md](CONTRIBUTING.md) for the full workflow, and the [issue tracker](https://github.com/kirchDev/bumpthis/issues) for progress and priorities.

<details>
<summary>Repository layout</summary>

| Crate           | Role                                                                    |
| :-------------- | :---------------------------------------------------------------------- |
| `crates/core`   | Commit parsing, bump rules and changelog rendering — no I/O, WASM-ready |
| `crates/git`    | Reads commits and tags from the repository                              |
| `crates/config` | Loads the configuration                                                 |
| `crates/forge`  | GitHub, GitLab, Bitbucket Cloud, Forgejo (Codeberg) and Gitea adapters  |
| `crates/cli`    | The `bumpthis` binary                                                   |
| `crates/mcp`    | The MCP server behind `bumpthis mcp`                                    |
| `crates/playground` | The core as WebAssembly, with the browser demo                      |

The Node package at the root is only the meta layer — lint, format, commit hooks and the `pnpm check` gate.

</details>

## 🛣️ Versioning

The crates follow [Semantic Versioning](https://semver.org/) on one shared version line, and only changed crates and their dependents release. bumpthis prepares the release PR and publishes the verified tags and per-crate release notes. See the [release instructions](CONTRIBUTING.md#releases).

## 📄 License

[MIT](LICENSE) © [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev)
