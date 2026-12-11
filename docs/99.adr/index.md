---
title: Decisions
description: Every architecture decision recorded for bumpthis.
icon: lucide:gavel
fullWidth: true
---

A decision earns an ADR when it constrains work that comes later and its reasoning would otherwise be lost: a choice between real alternatives, a convention every part of the project has to follow, a trade-off that looks like a mistake until the reason is known. Feature behaviour, rules and parameters are not decisions this log records; they live on pages that can be edited. Records are short and append-only — a reversed decision is written as a new ADR that supersedes the old one, never as an edit or an amendment to it.

| ADR                                                                              | Decision                                                   | Status   | Date       |
| :------------------------------------------------------------------------------- | :--------------------------------------------------------- | :------- | :--------- |
| [ADR-0001](/adr/0001-read-release-state-from-git-alone)                          | Read release state from Git alone                          | accepted | 2026-12-07 |
| [ADR-0002](/adr/0002-keep-the-core-free-of-io)                                   | Keep the core free of I/O                                  | accepted | 2026-12-07 |
| [ADR-0003](/adr/0003-release-bumpthis-with-its-own-action)                       | Release bumpthis with its own Action                       | accepted | 2026-12-07 |
| [ADR-0004](/adr/0004-run-offline-plugins-in-webassembly)                         | Run offline plugins in WebAssembly                         | accepted | 2026-12-08 |
| [ADR-0005](/adr/0005-publish-homebrew-through-the-shared-tap)                    | Publish Homebrew through the shared tap                    | accepted | 2026-12-09 |
| [ADR-0006](/adr/0006-separate-bump-decisions-from-version-schemes)               | Separate bump decisions from version schemes               | accepted | 2026-12-10 |
| [ADR-0007](/adr/0007-prepare-and-verify-releases-through-a-managed-pull-request) | Prepare and verify releases through a managed pull request | accepted | 2026-12-10 |
| [ADR-0008](/adr/0008-run-registry-plugins-at-the-publication-boundary)           | Run registry plugins at the publication boundary           | accepted | 2026-12-10 |
| [ADR-0009](/adr/0009-keep-platform-versions-separate-from-release-identity)      | Keep platform versions separate from release identity      | accepted | 2026-12-10 |
| [ADR-0010](/adr/0010-publish-documentation-from-the-cli-release-tag)             | Publish documentation from the CLI release tag             | accepted | 2026-12-10 |
