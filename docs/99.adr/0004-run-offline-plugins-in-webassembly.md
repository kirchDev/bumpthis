---
title: Run offline plugins in WebAssembly
description: Extension points share pins and a versioned protocol. Each kind has a different trust boundary.
status: accepted
date: 2026-12-08
---

# ADR-0004 — Run offline plugins in WebAssembly

## Context

Version-file and commit-rule extensions must work in offline previews, including MCP. A registry extension needs packaging tools, credentials and network access to check existing releases and publish missing files.

## Decision

Use an embedded pure Rust WebAssembly interpreter for version files and commit rules. Give each call fresh memory and a work budget. Supply only the JSON input for the operation. The interpreter provides no host imports.

Registry extensions are trusted programs. Only publication code may start them. It must load the program and configuration from the revision that governs publication settings. Read-only commands and MCP may inspect their pins.

Check every plugin against a configured SHA-256 before loading it. Only an explicit install can download a plugin. A protocol error or trap stops the operation and identifies the plugin.

## Consequences

The native executable carries an interpreter. The core receives plain data. Projects can reproduce offline previews from a Git revision and a populated user cache.

See [the documentation](/reference/plugins#webassembly-protocol-1).
