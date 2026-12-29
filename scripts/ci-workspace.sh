#!/usr/bin/env bash
set -euo pipefail

export CARGO_PROFILE_DEV_DEBUG=0 CARGO_INCREMENTAL=0
case "$1" in
  release)
    # The offline rehearsal also builds crates outside the CLI dependency graph.
    host=$(rustc --print host-tuple)
    cargo fetch --locked --target "$host"
    # The two fixture builds share dependencies and keep separate binaries.
    export CARGO_BUILD_BUILD_DIR="$PWD/target"
    other=(cargo test --locked --workspace --exclude bumpthis)
    ;;
  # The other jobs cover release_pr, so this one builds only the rest.
  workspace) exec node scripts/ci-cli-tests.mjs 0 1 ;;
  # Share Cargo settings so the test build can reuse Clippy's dependencies.
  typecheck) pnpm typecheck:static ;;
  *) exit 2 ;;
esac

# Build once before the other suite needs the same dependencies.
release=(cargo test --locked -p bumpthis --test release_pr)
names=$("${release[@]}" -- --list | node scripts/ci-release-tests.mjs "$1")
[[ -n $names ]]
release+=(-- --exact)
while IFS= read -r name; do release+=("$name"); done <<< "$names"
if [[ $1 == typecheck ]]; then exec "${release[@]}"; fi

# Keep suite logs together and wait for both results even if one fails.
log=$(mktemp "${TMPDIR:-/tmp}/bumpthis-tests.XXXXXX")
trap 'cat "$log"; rm -f -- "$log"' EXIT
"${release[@]}" &
pid=$!
status=0
"${other[@]}" > "$log" 2>&1 || status=$?
wait "$pid" || status=$?
exit "$status"
