---
title: Prepare and verify releases through a managed pull request
description: Put the proposed release in Git for review and verify the integrated changes before publication.
status: accepted
date: 2026-12-10
---

# ADR-0007 — Prepare and verify releases through a managed pull request

## Context

Preparing a release changes tracked files and publishing it changes external systems. A preview is useful only if reviewers can inspect the changes that will actually ship. Recalculating after review can pick up newer commits or different settings.

## Decision

Use a managed pull request as the default release path. Preparation writes the proposed changes to a commit on a branch the tool owns. Refreshing replaces that proposal against the observed target and managed head.

Publication verifies the forge merge and the integrated changes against the managed proposal. Use the resulting target commit to tag and package the release. Read publication settings from the revision that governed the proposal. A verified merge makes the reviewed result eligible for publication.

## Consequences

The release changes go through the project's normal review and checks. Publication can retry from the same Git evidence after an interruption. This path depends on the forge exposing enough information to verify the merge. It also requires a way to distinguish the managed proposal from independent edits.

## Alternatives considered

A single write against the target is useful where a project chooses a direct release. Making it the default would remove the review point between preparation and publication.
