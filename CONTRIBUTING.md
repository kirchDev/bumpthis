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

release-please cuts releases from `main` once the promotion PR has carried `dev` there; your `feat:` and `fix:` commits decide the version. Don't bump a version or edit a `CHANGELOG.md` yourself.

## License

By contributing, you agree that your contributions will be licensed under the [MIT License](LICENSE).
