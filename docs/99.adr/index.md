---
title: Architecture decisions
description: The decision log — every architecture decision recorded for this project.
---

# Architecture decisions

A decision earns an ADR when it constrains work that comes later and its reasoning would otherwise be lost: a choice between real alternatives, a convention every part of the project has to follow, a trade-off that looks like a mistake until the reason is known. Feature behaviour, rules and parameters are not decisions this log records; they live on pages that can be edited. Records are short and append-only — a reversed decision is written as a new ADR that supersedes the old one, never as an edit or an amendment to it.

| ADR                                                      | Decision                             | Status   | Date       |
| :------------------------------------------------------- | :----------------------------------- | :------- | :--------- |
| [ADR-0001](0001-read-release-state-from-git-alone.md)    | Read release state from Git alone    | accepted | 2026-12-07 |
| [ADR-0002](0002-keep-the-core-free-of-io.md)             | Keep the core free of I/O            | accepted | 2026-12-07 |
| [ADR-0003](0003-release-bumpthis-with-its-own-action.md) | Release bumpthis with its own Action | accepted | 2026-12-07 |
| [ADR-0004](0004-run-offline-plugins-in-webassembly.md)   | Run offline plugins in WebAssembly   | accepted | 2026-12-08 |
