---
title: Run registry plugins at the publication boundary
description: Let trusted tools handle registry access while bumpthis verifies the artifacts and owns retries.
status: accepted
date: 2026-12-10
---

# ADR-0008 — Run registry plugins at the publication boundary

## Context

Adding a package registry can require ecosystem build tools, credentials and network access. The offline extensions described in [ADR-0004](/adr/0004-run-offline-plugins-in-webassembly) deliberately lack those capabilities. An opaque publish command would also leave the host unable to distinguish a completed upload from an interrupted one.

## Decision

Run digest-pinned registry programs from the configuration that governs publication. Use a versioned protocol that separates looking up existing artifacts, building them and uploading them. The program performs registry-specific work. The host checks the built contents against the registry before skipping a file and looks up uploads to verify their result.

Publication owns this capability. Prediction and MCP stay on the offline side of the boundary.

## Consequences

A registry can be added without wiring its tooling into core prediction. A retry can reuse a matching upload and stop on conflicting bytes. A project that enables a registry program must trust it as part of the release job, and its build has to reproduce the artifact bytes for a retry to recognize them.
