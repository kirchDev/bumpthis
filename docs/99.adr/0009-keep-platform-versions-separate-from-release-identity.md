---
title: Keep platform versions separate from release identity
description: Derive platform versions from the main scheme and check them before changing the release.
status: accepted
date: 2026-12-10
---

# ADR-0009 — Keep platform versions separate from release identity

## Context

Git history needs one version for each component release. Platforms can require different spellings or ordering, and some cannot represent the same set of releases. Independent conversions at packaging time can disagree with the values reviewed in the release changes.

## Decision

Keep the main scheme's version as the component's Git release identity. Run each active platform target against that version before writing release state. Share the rendering and validation rules across previews, file edits and publication. Keep the rules in the I/O-free core and supply project files and history from the callers.

Expose conversions and diagnostics to the caller. If a target cannot represent the version, stop before writing unless a configured mapping gives it a valid value. Suggestions leave the choice with the caller.

## Consequences

One release can satisfy several platform contracts while keeping a single history in Git. Adding a platform can make a previously valid release plan fail for projects that activate it. A target that needs project or historical evidence must receive that evidence through the existing I/O boundaries.
