<div align="center">

# 🧰 bumpthis

**Know your next release before you cut it — the version, the reason, the notes**

[![Status: early development](https://img.shields.io/badge/status-early%20development-f59e0b?style=flat-square)](https://github.com/kirchDev/bumpthis/issues)
[![License: MIT](https://img.shields.io/github/license/kirchDev/bumpthis?style=flat-square&color=10b981)](LICENSE)

</div>

---

> [!IMPORTANT]
> **bumpthis is at the very beginning.** The Cargo workspace exists and `bumpthis --version` runs, but no command below is implemented yet. Everything in this README describes the planned first version, tracked as [issues](https://github.com/kirchDev/bumpthis/issues).

```bash
bumpthis next      # 1.4.0 (minor)
bumpthis explain   # which commit triggers which bump, and by which rule
```

That's it — once the first version ships: one command tells you which version comes next, and the second tells you why.

## 🤔 Why

"Which version comes next?", "why is nothing being released?" and "what would this PR title trigger?" are hard to answer before a release tool has already acted. bumpthis (bump this) answers them up front, from your Conventional Commits and Git tags, locally and without a token — for people at the terminal and for agents over MCP.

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

What comes first and what comes later is tracked as [issues](https://github.com/kirchDev/bumpthis/issues), the first version under the [`v0.1.0` milestone](https://github.com/kirchDev/bumpthis/milestones).

## 🤝 Contributing

PRs welcome — branch off `dev` and open the PR against `dev`. Conventional Commits required (enforced via commitlint). Husky runs the project's linters/formatters on `git commit`.

> [!TIP]
> Run `pnpm check:fix` before pushing, then `pnpm check` — it is the gate CI runs, `cargo fmt`, `cargo clippy` and `cargo test` included.

See [CONTRIBUTING.md](CONTRIBUTING.md) for the full workflow.

## 🛣️ Versioning

[Semantic Versioning](https://semver.org/) via [release-please](https://github.com/googleapis/release-please) — all crates share one version; the release notes land in `crates/cli/CHANGELOG.md` with the first release.

## 📄 License

[MIT](LICENSE) © [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev)
