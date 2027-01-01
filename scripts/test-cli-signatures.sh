#!/usr/bin/env bash
# Exercise the exact publication checks without access to the release environment.
set -euo pipefail
umask 077
scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT
tag=bumpthis-v1.2.3
mkdir "$scratch/inputs"
assets=$scratch/inputs
for target in x86_64-unknown-linux-musl aarch64-unknown-linux-musl x86_64-apple-darwin aarch64-apple-darwin x86_64-pc-windows-msvc; do
  printf '%s\n' "$target" > "$assets/bumpthis-$target.tar.gz"
done
cp crates/config/schema/bumpthis.schema.json "$assets"
(cd "$assets"; sha256sum bumpthis-*.tar.gz bumpthis.schema.json > SHA256SUMS)
minisign -G -W -s "$scratch/key" -p "$scratch/key.pub" >/dev/null
sign() {
  MINISIGN_SECRET_KEY="$(cat "$scratch/key")" bash scripts/sign-cli-release.sh sign "$tag" "$1" "$assets"
}
verify() {
  bash scripts/sign-cli-release.sh verify "$1" "$scratch/key.pub" "$assets"
}
if sign minisign.pub 2>/dev/null; then
  echo 'Accepted a mismatched release key' >&2
  exit 1
fi
! compgen -G "$assets/*.sig" >/dev/null || exit 1
sign "$scratch/key.pub"
verify "$tag"
if verify bumpthis-v1.2.4; then
  echo 'Accepted a signature from a different tag' >&2
  exit 1
fi
for sig in "$assets"/*.sig; do
  mv "$sig" "$scratch/missing"
  if verify "$tag" 2>/dev/null; then
    echo "Accepted a missing signature for $sig" >&2
    exit 1
  fi
  mv "$scratch/missing" "$sig"
done
cp "$assets/SHA256SUMS.sig" "$assets/bumpthis.schema.json.sig"
if verify "$tag" 2>/dev/null; then
  echo 'Accepted a signature from another file' >&2
  exit 1
fi
printf 'modified\n' >> "$assets/bumpthis.schema.json"
if sign "$scratch/key.pub" >/dev/null 2>&1; then
  echo 'Signed a payload that disagrees with SHA256SUMS' >&2
  exit 1
fi
