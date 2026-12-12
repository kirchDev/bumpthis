# Contributing to bumpthis

## Code of Conduct

This project follows the [Contributor Covenant Code of Conduct](CODE_OF_CONDUCT.md). By participating, you agree to uphold it.

## Reporting issues

- **Questions, ideas, possible bugs**: the [Discord forum](https://discord.kirch.dev/).
- **Confirmed bugs**: a [Bug report](https://github.com/kirchDev/bumpthis/issues/new?template=bug_report.yml), with a minimal reproduction.
- **Features**: a [Feature request](https://github.com/kirchDev/bumpthis/issues/new?template=feature_request.yml).
- **Security vulnerabilities**: **never** a public issue — follow [SECURITY.md](SECURITY.md).

## Development setup

Requires [rustup](https://rustup.rs/), Node **24+** and pnpm **12**. `rust-toolchain.toml` pins the Rust version, and rustup installs it on the first `cargo` call. After cloning, `pnpm install` wires the husky hooks. `pnpm check` is the gate CI runs — lint, format, the policy check and the comparison note test, then `cargo fmt`, `cargo clippy` and `cargo test` for the workspace and the WASM playground's build and test. Keep it green before you push; `pnpm check:fix` fixes lint and format. On Linux, the offline CLI tests use `strace` to deny socket creation in the command and its subprocesses.

The [contributing pages](docs/8.contributing/index.md) explain why the repository is set up this way and hold the maintainer steps, including how to run and publish [the website](docs/8.contributing/8.website.md).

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

## Comparison pages

Give every Partly rating a short hover note that explains the limitation or condition, verified against the project's documentation or code. Add a Yes or No note only when the rating would otherwise be misleading. See the [comparison page guidelines](docs/8.contributing/8.website.md#comparison-pages) for table structure and verification.

## Brand

Use `b!` for the mark and `bumpthis!` for the wordmark in plain text. The exclamation mark comes from Conventional Commits such as `feat!: remove the legacy API`, where it tells bumpthis the change is breaking. Only the exclamation mark is emerald. The letters use the ink color. The SVGs outline DejaVu Sans Mono Bold (700), so they render without a font file.

| Theme | Exclamation mark | Ink       | Background | ANSI truecolor    | ANSI 256  |
| ----- | ---------------- | --------- | ---------- | ----------------- | --------- |
| Light | `#047857`        | `#15171e` | `#ffffff`  | `38;2;4;120;87`   | `38;5;29` |
| Dark  | `#34d399`        | `#e8ebf2` | `#0b0f17`  | `38;2;52;211;153` | `38;5;43` |

`bumpthis --version` and `-V` show the bold wordmark with an emerald bang on a color terminal and print plain `bumpthis <version>` when stdout is redirected, `NO_COLOR` is nonempty, `TERM=dumb`, or `CLICOLOR=0`.

Use `wordmark.svg` for the full name and `mark.svg` for the compact mark. Both have a `-dark.svg` variant. The favicon follows the color scheme, and `favicon-small.svg` is tuned for 16 px. The [brand directory](docs/_assets/brand/) contains the artwork and [theme.json](docs/_assets/brand/theme.json). The [branding page](docs/8.contributing/9.branding.md) lists every asset and where it is used. When updating the artwork, copy the favicon and both wordmarks to `apps/www/public/` for the [docs site](docs/8.contributing/8.website.md).

## Branching & PRs

1. Branch off `dev` and open the PR against `dev`. Never push to `main`.
2. Conventional Commits, enforced by commitlint. Mark a breaking change with `!` or a `BREAKING CHANGE:` footer.
3. One concern per PR.
4. Changing behaviour? Update the README, the docs or the comment beside it.

Husky lints and formats staged files on commit; if a hook fails, fix it and commit again — **no `--no-verify`** unless explicitly asked.

## Releases

The crates share one version line: merging the promotion PR from `dev` into `main` with a merge commit opens or refreshes the managed release PR, and merging that PR publishes the crates that changed and their dependents. [Cut a release](docs/8.contributing/5.cut-a-release.md) covers the rehearsal, the release steps and retries, with [registry access](docs/8.contributing/6.registry-access.md) and the [GitLab Catalog component](docs/8.contributing/7.publish-the-gitlab-component.md) on their own pages.

## Agent instructions

Agent guidance lives in [`AGENTS.md`](AGENTS.md); don't add a `CLAUDE.md`, because Claude Code (v2.1.277+) loads `AGENTS.md` only while no `CLAUDE.md` or `CLAUDE.local.md` sits in or above the working directory.

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
