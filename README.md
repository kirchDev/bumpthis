<div align="center">

<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/_assets/brand/wordmark-dark.svg">
    <img src="docs/_assets/brand/wordmark.svg" alt="bumpthis" height="48">
  </picture>
</h1>

**Releases that explain themselves: the version, the reason, the notes, the release**

[![crates.io](https://img.shields.io/crates/v/bumpthis.svg?style=flat-square&color=4f46e5)](https://crates.io/crates/bumpthis)
[![Tests](https://img.shields.io/github/actions/workflow/status/kirchDev/bumpthis/ci.yml?branch=main&style=flat-square&label=tests)](https://github.com/kirchDev/bumpthis/actions/workflows/ci.yml)
[![Status: early development](https://img.shields.io/badge/status-early%20development-f59e0b?style=flat-square)](https://github.com/kirchDev/bumpthis/issues)
[![License: MIT](https://img.shields.io/github/license/kirchDev/bumpthis?style=flat-square&color=10b981)](LICENSE)

**[📚 Documentation](https://bumpthis.dev)**

</div>

---

```bash
bumpthis next      # 1.4.0 (minor)
bumpthis explain   # which commit triggers which bump, and by which rule
```

That's it. bumpthis reads your Conventional Commits and tags, predicts the next version and shows the commit and rule behind it — then prepares the release PR, tags the merge and publishes the release.

## 📦 Install & run

```bash
curl -fsSL https://raw.githubusercontent.com/kirchDev/bumpthis/main/install.sh | sh   # Linux, macOS
brew install kirchdev/tap/bumpthis
npm install -g bumpthis
cargo install --locked bumpthis
```

Run it in a checkout with its release history and tags. Release binaries, the container image, the GitHub Action and the agent skills are covered in [Installation](https://bumpthis.dev/getting-started/installation); your [first run](https://bumpthis.dev/getting-started/first-run) walks through the read-only commands.

## 🎨 Assets & branding

The wordmark `bumpthis!` and the mark `b!` end in the Conventional Commits marker for a breaking change, with only the exclamation mark in emerald.

> [!NOTE]
> The wordmark is **AI-assisted placeholder artwork** — a stand-in to be replaced at some point, with no fixed timeline. No image generator was involved: it is typeset, not drawn.

Files, colours, typeface and licence are on the [Branding](https://bumpthis.dev/contributing/branding) page.

## 🤝 Contributing

PRs welcome — branch off `dev`, use Conventional Commits and keep `pnpm check` green. See [CONTRIBUTING.md](CONTRIBUTING.md).

## 🛣️ Versioning

The crates follow [Semantic Versioning](https://semver.org/) on one shared version line, and only changed crates and their dependents release. bumpthis releases itself through its managed release PR — see [CHANGELOG.md](crates/cli/CHANGELOG.md) and the [release instructions](CONTRIBUTING.md#releases).

## 📄 License

[MIT](LICENSE) © [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev)
