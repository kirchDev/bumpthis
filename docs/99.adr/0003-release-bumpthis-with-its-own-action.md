---
title: Release bumpthis with its own Action
description: This repository publishes itself and does not call the shared release workflows.
status: accepted
date: 2026-12-07
---

# ADR-0003 — Release bumpthis with its own Action

## Context

Repositories in this organisation call shared workflow bodies from `kirchDev/workflows` instead of carrying their own. bumpthis is itself a release tool and ships a GitHub Action. Publishing it through another release pipeline would leave its own release path unused by the project that maintains it.

The first release also had no published binary to start from.

## Decision

We will release bumpthis with the Action in this repository, running a CLI built from the same checkout. The binary and image workflows live here as well. No release or publishing workflow from `kirchDev/workflows` is called. CI, CodeQL and the promotion pull request keep calling the shared bodies.

Publication waits for approval through a protected GitHub environment.

## Consequences

- Each release exercises the path that users of the Action rely on.
- A release needs no previously published version.
- A defect in bumpthis can block its own release, and the fix has to go through the same path.
- Improvements to the shared publishing workflows do not arrive here by a version bump. This repository maintains its own.

## Alternatives considered

**Publishing through `kirchDev/workflows`.** It follows the convention of the other repositories, but ties a release tool to a second release pipeline. The maintainer rejected it so that bumpthis stays independent.
