---
title: Publish documentation from the CLI release tag
description: Match the default documentation and release notes to the CLI people can install.
status: accepted
date: 2026-12-10
---

# ADR-0010 — Publish documentation from the CLI release tag

## Context

The development branch can document features before users can install them. A workspace release can also publish supporting components without publishing the CLI. Readers need to know which instructions apply to the CLI they have.

## Decision

Use the latest public CLI release tag for the default published documentation, version and release notes. Show the default branch alongside it as a separate edition. Build the checkout edition for pull requests and check its links before publication. Keep deployment credentials in the publishing job and the hosted infrastructure outside this repository.

## Consequences

Published instructions advance with the CLI release. Changes on the default branch can be published separately in its edition. A docs build depends on access to both repository content and the public CLI release.
