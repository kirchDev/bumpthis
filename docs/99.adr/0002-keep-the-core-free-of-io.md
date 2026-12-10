---
title: Keep the core free of I/O
description: Release logic lives in one crate without filesystem, process, network or clock access.
status: accepted
date: 2026-12-07
---

# ADR-0002 — Keep the core free of I/O

## Context

The CLI, the MCP server and the browser playground all answer the same question: which bump does a list of commits cause? If each of them read its own inputs inside the release logic, the answers could differ, and the logic could not run in a browser.

## Decision

We will keep commit parsing, bump rules and changelog rendering in `crates/core`, which performs no I/O and depends on nothing that does: no filesystem, process, network or clock. Other crates read Git, configuration and forges, and hand the core plain data. Dates are passed in.

## Consequences

- Every front end calls the same functions and gets the same result, and the core compiles to WebAssembly.
- Release rules can be tested with plain values, without a repository.
- A rule that needs a new input has to have it read elsewhere and passed through, which takes more plumbing than reading it in place.
- A dependency that performs I/O is ruled out for the core, however convenient it is.
