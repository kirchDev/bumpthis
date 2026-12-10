---
title: Separate bump decisions from version schemes
description: Built-in schemes turn resolved release decisions into ordered versions and tag text.
status: accepted
date: 2026-12-10
---

# ADR-0006 — Separate bump decisions from version schemes

## Context

Conventional Commits and release rules decide which bump a change deserves. SemVer and CalVer use that decision differently. Adding a scheme should keep the existing commit classification and explanations intact.

## Decision

The core has one interface for built-in version schemes. Each scheme calculates the next version, orders release versions, and supplies the version text for stable releases and prereleases.

Callers resolve the bump and supply the baseline, scoped tags, UTC date and target as needed. Callers also select eligible tags and version family members.

## Consequences

- A scheme can change how a version advances without changing how a commit is classified.
- Scheme calculations run without I/O. Identical inputs give identical predictions, and a prediction reserves no version.
- External callers select from the built-in schemes. Adding a scheme requires a core change.

See [the documentation](/reference/configuration#calendar-nightly-and-snapshot-versions).
