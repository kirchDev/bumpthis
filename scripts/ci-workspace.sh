#!/usr/bin/env bash
set -euo pipefail

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
pnpm cargo:clippy
cargo test --locked --workspace --exclude bumpthis
# The release_pr target runs separately in check:release.
node scripts/ci-cli-tests.mjs cli 0 1
