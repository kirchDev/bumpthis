---
title: bumpthis documentation
description: Predict, explain and publish releases from Conventional Commits, locally and in CI.
icon: lucide:book-open-text
---

bumpthis reads your Git history and answers which version comes next and why. It can then prepare the release pull request, tag the merge and publish the release.

Start with the [installation](/getting-started/installation). The sections follow a release from prediction through preparation to publication. The [README](https://github.com/kirchDev/bumpthis/blob/main/README.md) gives the short overview.

## Getting started

Install bumpthis, try it in an existing Git checkout with the default commit rules, then add a configuration when you need different rules or separate package versions.

::page-cards{path="/getting-started"}
::

## Concepts

Learn how bumpthis turns Git history and configuration into a release decision, and which revision each command reads.

::page-cards{path="/concepts"}
::

## Predict

These pages shape the version bumpthis predicts before you prepare a release. The keys they use are listed in the [configuration reference](/reference/configuration).

::page-cards{path="/predict"}
::

## Prepare

Preparing a release turns a prediction into a reviewed commit. These pages cover the release pull request, the files and notes it writes, and how to steer the result.

::page-cards{path="/prepare"}
::

## Publish

Once the managed release pull request merges, `bumpthis release` turns it into tags, forge releases and registry packages. These pages cover publication, signed evidence and the announcements that follow.

::page-cards{path="/publish"}
::

## Integrate

bumpthis gives the same prediction wherever you run it. These pages connect it to CI pipelines, scripts, agents over MCP and the browser playground.

::page-cards{path="/integrate"}
::

## Reference

::page-cards{path="/reference"}
::

## Contributing

::page-cards{path="/contributing"}
::
