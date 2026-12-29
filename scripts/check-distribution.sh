#!/usr/bin/env bash
set -euo pipefail

scratch=$(mktemp -d "${TMPDIR:-${RUNNER_TEMP:-/tmp}}/bumpthis-distribution.XXXXXX")
trap 'rm -rf "$scratch"' EXIT

cargo package --locked --workspace --exclude bumpthis-playground --allow-dirty \
  --no-verify --target-dir "$scratch/cargo"
for crate in "$scratch"/cargo/package/*.crate; do
  test "$(wc -c < "$crate")" -lt 10000000
  tar -xzf "$crate" -C "$scratch"
done

# Resolve the internal dependencies from the packed files. Third-party crates
# still come from crates.io, as they do during an ordinary installation.
patches="$scratch/patches.toml"
printf '[patch.crates-io]\n' > "$patches"
for name in bumpthis-{config,core,forge,git,mcp}; do
  path=("$scratch/$name-"*)
  printf '%s = { path = "%s" }\n' "$name" "${path[0]}" >> "$patches"
done
cli=("$scratch"/bumpthis-[0-9]*)
version=${cli[0]##*/bumpthis-}
# The archive lockfile can already prefer newer registry releases over the patches.
cp Cargo.lock "${cli[0]}/Cargo.lock"
cargo metadata --format-version 1 --manifest-path "${cli[0]}/Cargo.toml" --config "$patches" \
  > "$scratch/resolved.json"
jq -e 'all(.packages[] | select(.name | startswith("bumpthis-")); .source == null)' \
  "$scratch/resolved.json" > /dev/null
CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_BUILD_DIR="$PWD/target" cargo install --locked --debug --path "${cli[0]}" --config "$patches" \
  --root "$scratch/install" --target-dir "$scratch/cargo"
binary="$scratch/install/bin/bumpthis"
test "$("$binary" --version)" = "bumpthis $version"

# Use the CLI built from the crate for the Linux smoke test. The other archives
# stand in for the native release builds, which run on their own runners.
mkdir "$scratch/assets" "$scratch/windows" "$scratch/local"
cp "$binary" "$scratch/windows/bumpthis.exe"
# All four Unix fixtures contain the same binary. Compress it once and keep
# independent copies so each target still has its own file and checksum.
tar -cf - -C "$(dirname "$binary")" bumpthis | gzip -1 > "$scratch/unix.tar.gz"
for target in {x86_64,aarch64}-unknown-linux-musl {x86_64,aarch64}-apple-darwin; do
  cp "$scratch/unix.tar.gz" "$scratch/assets/bumpthis-$target.tar.gz"
done
tar -cf - -C "$scratch/windows" bumpthis.exe | gzip -1 > "$scratch/assets/bumpthis-x86_64-pc-windows-msvc.tar.gz"
(cd "$scratch/assets" && shasum -a 256 bumpthis-*.tar.gz > SHA256SUMS)

node npm/pack.mjs "$version" "$scratch/assets" "$scratch/npm"
platform=$(node -p 'process.platform + "-" + process.arch')
launcher="$scratch/npm/bumpthis-$version.tgz"
native="$scratch/npm/kirchdev-bumpthis-$platform-$version.tgz"
tar -xOzf "$launcher" package/package.json | jq -e --arg version "$version" '
  .optionalDependencies == (reduce
    ("linux-x64", "linux-arm64", "darwin-x64", "darwin-arm64", "win32-x64") as $platform
    ({}; .["@kirchdev/bumpthis-" + $platform] = $version))' >/dev/null
export npm_config_cache="$scratch/npm-cache"
# Keep npm from hanging on exit (nodejs/node#64274).
export NODE_OPTIONS="${NODE_OPTIONS:+$NODE_OPTIONS }--jitless"
npm install --global --prefix "$scratch/global" --offline --ignore-scripts "$launcher" "$native"
test "$("$scratch/global/bin/bumpthis" --version)" = "bumpthis $version"
(
  cd "$scratch/local"
  npm install --offline --ignore-scripts --no-audit "$launcher" "$native"
  test "$(npx --offline --no -- bumpthis --version)" = "bumpthis $version"
)

# A corrupted archive must fail packaging before npm sees any tarballs.
printf 'corrupt\n' >> "$scratch/assets/bumpthis-x86_64-pc-windows-msvc.tar.gz"
if node npm/pack.mjs "$version" "$scratch/assets" "$scratch/corrupt" >"$scratch/corrupt.log" 2>&1; then
  echo 'Packaging accepted a corrupt archive' >&2
  exit 1
fi
grep -q 'Checksum verification failed for bumpthis-x86_64-pc-windows-msvc.tar.gz' "$scratch/corrupt.log"
test ! -d "$scratch/corrupt"
