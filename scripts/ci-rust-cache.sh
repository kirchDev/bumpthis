#!/usr/bin/env bash
set -euo pipefail

cache_spec() {
  case "${RUNNER_OS:-}-${RUNNER_ARCH:-}" in
    Linux-X64)
      host=x86_64-unknown-linux-gnu
      build="$host-dev-no-debuginfo+wasm32-wasip1-release"
      target_paths=$'target/debug\ntarget/release\ntarget/wasm32-wasip1/release'
      ;;
    Windows-X64)
      host=x86_64-pc-windows-msvc
      build="$host-release"
      target_paths=$(printf 'target/release\ntarget/%s/release' "$host")
      ;;
    *) return 1 ;;
  esac

  channel=$(sed -nE 's/^channel = "([0-9]+\.[0-9]+\.[0-9]+)"$/\1/p' rust-toolchain.toml) || return 1
  [[ -n "$channel" ]] || return 1

  # Caches can be read by PRs. Opt out if the lockfile adds a source whose contents may be private.
  awk '/^source = / && $0 != "source = \"registry+https://github.com/rust-lang/crates.io-index\"" {
    exit 1
  }' Cargo.lock || return 1

  fingerprint=$(
    git ls-files -z -- Cargo.lock rust-toolchain.toml scripts/ci-rust-cache.sh \
      ':(glob)**/Cargo.toml' ':(glob)**/.cargo/**' |
      xargs -0 sha256sum | sha256sum
  ) || return 1

  cargo_home=${CARGO_HOME:-"$HOME/.cargo"}
  rustup_home=${RUSTUP_HOME:-"$HOME/.rustup"}
  if [[ "$RUNNER_OS" == Windows ]]; then
    cargo_home=$(cygpath -am "$cargo_home") || return 1
    rustup_home=$(cygpath -am "$rustup_home") || return 1
  fi

  printf '%s\n' \
    'cacheable=true' \
    "key=bumpthis-rust-v1-$RUNNER_OS-$RUNNER_ARCH-$build-${fingerprint%% *}" \
    'paths<<RUST_CACHE_PATHS' \
    "$cargo_home/registry/index" "$cargo_home/registry/cache" "$cargo_home/registry/src" \
    "$cargo_home/git/db" "$cargo_home/git/checkouts" \
    "$rustup_home/toolchains/$channel-$host" \
    "$target_paths" \
    'RUST_CACHE_PATHS'
}

if ! cache_spec >> "$GITHUB_OUTPUT"; then
  echo 'cacheable=false' >> "$GITHUB_OUTPUT"
fi
