# Security Policy

## Scope

bumpthis is a command-line tool and MCP server that reads a Git repository and predicts its next release version. Its own release tooling is not published yet; until the first release, the supported version is the **tip of `main`**. Once releases exist, the latest release is supported.

## Reporting a Vulnerability

**Please do not file a public GitHub issue for security problems.**

Examples of what counts as a vulnerability here:

- A crafted repository, commit message, tag or configuration file that makes bumpthis execute code, read or write outside the repository, or exhaust memory.
- The MCP server exposing more than its read-only tools, or acting on a path it was not given.
- A shipped workflow with overly broad `permissions`, or an Action that could leak secrets.
- A dependency that introduces a known CVE.

Use one of the following private channels:

1. **GitHub Private Vulnerability Reporting** (preferred): open a private advisory at <https://github.com/kirchDev/bumpthis/security/advisories/new>.
2. **Email**: [titus.kirch@kirch.dev](mailto:titus.kirch@kirch.dev). PGP available on request.

Please include:

- A description of the vulnerability and its impact.
- Steps to reproduce.
- Any suggested fix, if you have one.

### What to expect

| Stage                        | Target timeline                                   |
| :--------------------------- | :------------------------------------------------ |
| Acknowledgement of report    | within **3 business days**                        |
| Initial assessment & triage  | within **7 business days**                        |
| Patch released (if accepted) | depends on severity — critical issues prioritised |
| Public disclosure & advisory | coordinated with reporter after the patch ships   |

## Credit

Reporters who follow this process responsibly are credited in the release notes and the corresponding GitHub Security Advisory, unless they prefer to remain anonymous.

---

Maintained by [Titus Kirch](https://github.com/TitusKirch/) / [IT-Dienstleistungen Titus Kirch](https://kirch.dev).
