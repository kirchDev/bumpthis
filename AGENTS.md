# AGENTS.md

bumpthis is a Rust CLI and MCP server that predicts and explains the next release version from Conventional Commits. The code is a Cargo workspace under `crates/` (`core`, `git`, `config`, `forge`, `cli` with the binary `bumpthis`, `mcp`, `playground` for the WASM demo); the Node package at the root is only the meta layer around it: lint, format, hooks and the gate. Why the meta defaults are set the way they are is in `docs/8.contributing/`, and architecture decisions are in `docs/99.adr/`.

## Commands

| Command          | Note                                                                                                                                                                                         |
| :--------------- | :------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `pnpm check`     | **The gate**, and what CI runs: `oxlint`, `oxfmt`, `tsc`, the permission-policy parity and comparison note checks, then `cargo fmt --all --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, the WASM playground build with its test and the distribution package check. |
| `pnpm check:fix` | Fixes lint and format, Rust included. `pnpm format` only checks.                                                                                                                             |

## Rust workspace

- **`crates/core` takes no I/O dependency** — no filesystem, process, network or clock, so the CLI, the MCP server and a WASM build share one result. Reading Git belongs in `crates/git`, reading files in `crates/config`.
- **Write each member’s `version` and `license = "MIT"` as literals.** Give each path dependency between members a `version` so bumpthis can update its requirement.
- **Add a new crate to `bumpthis.toml`** with a component rooted at its crate directory and membership in the `workspace` version family. Changed crates and their dependents release at the next shared version, the others keep theirs. The CLI uses `v{version}` and the other members use `{component}-v{version}`.
- **Leave versions, Cargo.lock release edits and dated changelog sections to the managed release PR.** On a push to `main`, the local Action uses a CLI built from the checkout to open or refresh the managed PR. Review the verified Release App commit and required checks before merging.
- **Merging the managed release PR publishes.** There is no second approval; the `release` environment only restricts the publish job to `main`. The merge builds the archives and checksums. The CLI attaches them through its artifact policy and the successful release result supplies the CLI tag for the image. See `docs/8.contributing/1.releases.md` for rehearsal and retries, and `docs/8.contributing/6.registry-access.md` for registry setup.
- **The toolchain is pinned in `rust-toolchain.toml`**; raise it there, not in CI. Edition 2024.

## Meta layer

- **Node 24, pnpm 12**, pinned in `.nvmrc`, `engines` and `packageManager`. Keep `minimumReleaseAge: 4320` and `nodeLinker: isolated` in `pnpm-workspace.yaml`; leave `pmOnFail` unset (reason in the file).
- **oxc, not eslint/prettier** — `.oxlintrc.json`, `.oxfmtrc.json`. `README.md` and `AGENTS.md` stay out of `oxfmt`.
- **TypeScript without a build step**: `scripts/check-policy-parity.ts` and the `*.config.ts` run on Node's type stripping; `tsconfig.json` sets `erasableSyntaxOnly` — no enums, no parameter properties.
- **Conventional Commits**, enforced by commitlint on commit-msg; Husky runs `lint-staged` on pre-commit. Never `--no-verify` unless asked.
- **Never paste a workflow body into `.github/workflows/`.** Self-release, including the binary and image workflows, and `reusable-release.yml` for consuming repositories are the exceptions to the shared-workflow rule. For CI, CodeQL and promotion, call released shared helpers from `kirchDev/workflows` by commit SHA with the version as a trailing comment.
- **Dependabot security blocks never get `target-branch`** (reason in `.github/dependabot.yml`).

## Branching

- **Branch off `dev` and open PRs into `dev`.** The promotion PR rolls `dev` into `main`, from which bumpthis prepares releases.
- **Merge the promotion PR with a merge commit, never a squash** — a squash turns every `feat:`/`fix:` into one `chore:` and nothing is released.

## Comparison pages

- **Give every Partly cell a short hover note.** Verify the limitation or condition in the project's documentation or code. Add a Yes or No note only if the rating would otherwise be misleading.
- Give each area a `##` heading and its own table. Put the review date once in the introduction, keep source links out of rating cells and notes, and omit rows you cannot verify. See [The website](docs/8.contributing/8.website.md#comparison-pages).

## Permission policy

- **`.claude/settings.json` and `.codex/rules/default.rules` carry the same block list and change together**; `pnpm check:policy` proves it. A gap the two rule languages force goes into `DELIBERATE` in `scripts/check-policy-parity.ts` and the rules header.
- **`deny` holds only what a mistaken yes cannot undo; `allow` holds only what runs many times per session.** Everything else prompts.
- **Never allow a rule that runs arbitrary code** — one such rule voids the whole block list. That is why the Claude allow entries for `pnpm` and `cargo` are exact commands without `:*`, and why the Codex file has no allow rules: a `prefix_rule` always matches open-endedly.

## Agent setup

- **`.tituskirch-skills.json` is changed through the `tituskirch-skills-config` skill.** The skills are installed with `pnpm dlx skills add TitusKirch/skills`, never vendored; `pnpm skills:update` refreshes the project-scoped ones.
