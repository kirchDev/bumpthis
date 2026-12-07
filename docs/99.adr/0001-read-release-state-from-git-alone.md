---
title: Read release state from Git alone
description: Tags and commits decide the version, so a local run and a CI run agree.
status: accepted
date: 2026-12-07
---

# ADR-0001 — Read release state from Git alone

## Context

A release tool has to know what was released last and what has changed since. Tools that keep this in a manifest have a second record beside the Git tags, and the two can disagree. Tools that read comments or labels from the forge while predicting need a token, and a local run without one gives a different answer than CI.

bumpthis is meant to answer "what will ship and why" on any checkout, before anything is published.

## Decision

We will derive the last release and every pending change from Git tags and commits alone. There is no manifest and no state file.

Forge data may improve the text of a release note. It never changes the predicted version. An instruction given on the forge, such as a comment command on the release pull request, takes effect by being written into the release commit, where later predictions read it from Git.

## Consequences

- The same commit, tags and configuration give the same version locally and in CI, offline and without a token.
- A shallow clone or missing tags make a prediction wrong or impossible, so every CI integration has to fetch the full history.
- The commit message of a merged release pull request carries meaning. A squash merge has to keep it.
- Version files can drift from the tags. The tags win, and `doctor` reports the difference.

## Alternatives considered

**A manifest file.** It makes the last version quick to read, but it is a second source that has to be kept in step with the tags.

**Reading comments and labels at prediction time.** It needs no extra commit, but the state then lives only on the forge and a local run without a token disagrees with CI.
