<div align="center">

# 🧰 bumpthis

**Releases that explain themselves: the version, the reason, the notes, the release**

[![Status: early development](https://img.shields.io/badge/status-early%20development-f59e0b?style=flat-square)](https://github.com/kirchDev/bumpthis/issues)
[![License: MIT](https://img.shields.io/github/license/kirchDev/bumpthis?style=flat-square&color=10b981)](LICENSE)

</div>

---

> [!IMPORTANT]
> **Status:** The Rust workspace exists and `bumpthis --version` works today. Prediction, explanation and changelog previews come first. Publishing follows with release pull requests, Git tags and releases.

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

Nothing is published yet. Build from source with the [Rust toolchain](https://rustup.rs/):

```bash
cargo install --git https://github.com/kirchDev/bumpthis --locked bumpthis
```

## 🚀 Quick start

```bash
bumpthis --version
```

That is the one command that works today. The commands of the first version:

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
- **✈️ Offline, no token** — `next`, `explain`, `changelog` and `lint` read the local repository and nothing else.
- **↩️ Reverts cancel out** — a revert removes the entry it reverts; when nothing is left, there is no bump and no entry.
- **🤖 Built for agents** — `--json` on every command with a versioned schema, and an MCP server with read-only tools.

Configure bump rules, component paths and tag templates with an optional file at the repository root. See the [configuration reference](docs/2.configuration.md) for all keys and defaults.

## 🤖 MCP server

`bumpthis mcp` will speak MCP over stdio, so a client such as Claude Code starts it in the project folder:

```bash
claude mcp add bumpthis -- bumpthis mcp
```

The planned tools are `next_version`, `explain_bump`, `preview_changelog`, `lint_title` and `impact_of_change`. Each takes an optional `path`, so one server can answer for other repositories too. The server is read-only.

## 🗂️ Layout

| Crate           | Role                                                                    |
| :-------------- | :---------------------------------------------------------------------- |
| `crates/core`   | Commit parsing, bump rules and changelog rendering — no I/O, WASM-ready |
| `crates/git`    | Reads commits and tags from the repository                              |
| `crates/config` | Loads the configuration                                                 |
| `crates/cli`    | The `bumpthis` binary                                                   |
| `crates/mcp`    | The MCP server behind `bumpthis mcp`                                    |

The Node package at the root is only the meta layer — lint, format, commit hooks and the `pnpm check` gate.

## 🗺️ Roadmap

Prediction and explanation come first, including local changelog previews. Publishing comes second, starting with release pull requests and continuing through tags and releases. Follow progress and priorities in the [issue tracker](https://github.com/kirchDev/bumpthis/issues).

## 🤝 Contributing

PRs welcome — branch off `dev` and open the PR against `dev`. Conventional Commits required (enforced via commitlint). Husky runs the project's linters/formatters on `git commit`.

> [!TIP]
> Run `pnpm check:fix` before pushing, then `pnpm check` — it is the gate CI runs, `cargo fmt`, `cargo clippy` and `cargo test` included.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full workflow.

## 🛣️ Versioning

[Semantic Versioning](https://semver.org/) via [release-please](https://github.com/googleapis/release-please) — all crates share one version; the release notes land in `crates/cli/CHANGELOG.md` with the first release.

## 📄 License

[MIT](LICENSE) © [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev)
