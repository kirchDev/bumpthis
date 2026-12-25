#!/usr/bin/env bash
set -euo pipefail

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
case "$1" in
  release)
    # The offline rehearsal also builds crates outside the CLI dependency graph.
    cargo fetch --locked --target "$(rustc --print host-tuple)"
    # The two fixture builds share dependencies and keep separate binaries.
    CARGO_BUILD_BUILD_DIR="$PWD/target" node scripts/ci-cli-tests.mjs 0 2 release
    # Keep library tests on the runner that restores Rust dependencies.
    cargo test --locked --workspace --exclude bumpthis
    ;;
  release-second)
    CARGO_BUILD_BUILD_DIR="$PWD/target" node scripts/ci-cli-tests.mjs 1 2 release
    ;;
  workspace)
    node scripts/ci-cli-tests.mjs 0 1
    ;;
  *) exit 2 ;;
esac
