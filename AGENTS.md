# AGENTS.md

bumpthis is a Rust CLI and MCP server that predicts and explains the next release version from Conventional Commits. The code is a Cargo workspace under `crates/` (`core`, `git`, `config`, `forge` for the forge interface and its GitHub and GitLab adapters, `cli` with the binary `bumpthis`, `mcp`); the Node package at the root is only the meta layer around it: lint, format, hooks and the gate. Why the meta defaults are set the way they are is in `docs/1.concepts/`.

## Commands

| Command          | Note                                                                                                                                                                                         |
| :--------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check`     | **The gate**, and what CI runs: `oxlint`, `oxfmt`, `tsc`, the permission-policy parity check, then `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`. |
| `pnpm check:fix` | Fixes lint and format, Rust included. `pnpm format` only checks.                                                                                                                             |

## Rust workspace

- **`crates/core` takes no I/O dependency** — no filesystem, process, network or clock, so the CLI, the MCP server and a WASM build share one result. Reading Git belongs in `crates/git`, reading files in `crates/config`.
- **Write each member's `version` and `license = "MIT"` as literals** — release-please's `cargo-workspace` plugin rejects `version.workspace = true`.
- **A path dependency between members also carries `version`** (`{ path = "../core", version = "…" }`); release-please bumps only that form.
- **A new crate goes into `release-please-config.json`** (`packages` and the `linked-versions` components) and into `.release-please-manifest.json` at the current shared version. All crates share one version; `bumpthis` is tagged `v1.2.3`, the others `<crate>-v1.2.3`.
- **Never bump a version or edit a `CHANGELOG.md` by hand** — release-please owns both.
- **A publishing job goes into `.github/workflows/release.yml`**, beside the release-please call and gated on `needs.release-please.outputs.release-created`.
- **The toolchain is pinned in `rust-toolchain.toml`**; raise it there, not in CI. Edition 2024.

## Meta layer

- **Node 24, pnpm 12**, pinned in `.nvmrc`, `engines` and `packageManager`. Keep `minimumReleaseAge: 4320` and `nodeLinker: isolated` in `pnpm-workspace.yaml`; leave `pmOnFail` unset (reason in the file).
- **oxc, not eslint/prettier** — `.oxlintrc.json`, `.oxfmtrc.json`. `README.md` and `AGENTS.md` stay out of `oxfmt`.
- **TypeScript without a build step**: `scripts/check-policy-parity.ts` and the `*.config.ts` run on Node's type stripping; `tsconfig.json` sets `erasableSyntaxOnly` — no enums, no parameter properties.
- **Conventional Commits**, enforced by commitlint on commit-msg; Husky runs `lint-staged` on pre-commit. Never `--no-verify` unless asked.
- **Never paste a workflow body into `.github/workflows/`.** Every file there is a stub calling `kirchDev/workflows`, pinned to a commit SHA with the version as a trailing comment; a missing capability is an input on the body or an own job beside the call.
- **Dependabot security blocks never get `target-branch`** (reason in `.github/dependabot.yml`).

## Branching

- **Branch off `dev` and open PRs into `dev`.** The promotion PR rolls `dev` into `main`, where release-please releases.
- **Merge the promotion PR with a merge commit, never a squash** — a squash turns every `feat:`/`fix:` into one `chore:` and nothing is released.

## Permission policy

- **`.claude/settings.json` and `.codex/rules/default.rules` carry the same block list and change together**; `pnpm check:policy` proves it. A gap the two rule languages force goes into `DELIBERATE` in `scripts/check-policy-parity.ts` and the rules header.
- **`deny` holds only what a mistaken yes cannot undo; `allow` holds only what runs many times per session.** Everything else prompts.
- **Never allow a rule that runs arbitrary code** — one such rule voids the whole block list. That is why the Claude allow entries for `pnpm` and `cargo` are exact commands without `:*`, and why the Codex file has no allow rules: a `prefix_rule` always matches open-endedly.

## Agent setup

- **`.tituskirch-skills.json` is changed through the `tituskirch-skills-config` skill.** The skills are installed with `pnpm dlx skills add TitusKirch/skills`, never vendored; `pnpm skills:update` refreshes the project-scoped ones.
