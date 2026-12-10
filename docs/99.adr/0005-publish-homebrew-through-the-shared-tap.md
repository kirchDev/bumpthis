---
title: Publish Homebrew through the shared tap
description: The existing release archives supply the formula for macOS and Linux.
status: accepted
date: 2026-12-09
---

## Context

Homebrew users need an install command for bumpthis. The shared `kirchDev/homebrew-tap` already ships other tools from their release archives. Homebrew Core would put formula updates on a separate review schedule.

## Decision

Use the shared tap and reuse the stable CLI archives for macOS and Linux on Intel and Arm. Add the first formula through a pull request for the maintainer to merge.

After a stable CLI release is public, verify the downloaded archives with GitHub artifact attestations tied to the release workflow and commit. Update the formula only for a newer version and use a Release App token scoped to the tap's contents. Pass the original formula's blob SHA when committing so a concurrent change is refused.

## Consequences

The tap runs its existing audits and platform installation tests. Homebrew updates depend on the Release App's access to the tap and on GitHub returning valid provenance for all four archives.
