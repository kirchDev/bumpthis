#!/usr/bin/env bash
# Run only on a complete artifact directory, before allowing the publish job to stage it.
set -euo pipefail
set +x
umask 077
mode=${1:?expected sign or verify}
tag=${2:?expected CLI release tag}
key_file=${3:?expected public key}
assets=${4:?expected artifact directory}
[[ $mode == sign || $mode == verify ]]
[[ $tag =~ ^bumpthis-v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.-]+)?(\+[0-9A-Za-z.-]+)?$ ]]
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
cp "$key_file" "$tmp/minisign.pub"
if [[ $mode == sign ]]; then
  printf '%s\n' "${MINISIGN_SECRET_KEY:?missing release signing key}" >"$tmp/key"
fi
unset MINISIGN_SECRET_KEY
cd "$assets"
files=(
  bumpthis-aarch64-apple-darwin.tar.gz
  bumpthis-aarch64-unknown-linux-musl.tar.gz
  bumpthis-x86_64-apple-darwin.tar.gz
  bumpthis-x86_64-pc-windows-msvc.tar.gz
  bumpthis-x86_64-unknown-linux-musl.tar.gz
  bumpthis.schema.json
)
for file in "${files[@]}" SHA256SUMS; do
  [[ -f $file && ! -L $file ]]
done
sha256sum "${files[@]}" | LC_ALL=C sort >"$tmp/expected"
LC_ALL=C sort SHA256SUMS | cmp - "$tmp/expected"
for file in "${files[@]}" SHA256SUMS; do
  digest=$(sha256sum "$file" | cut -d ' ' -f 1)
  comment="bumpthis tag=$tag file=$file sha256=$digest"
  if [[ $mode == sign ]]; then
    minisign -S -s "$tmp/key" -m "$file" -x "$tmp/$file.sig" -t "$comment" </dev/null
    sig=$tmp/$file.sig
  else
    sig=$file.sig
  fi
  [[ -f $sig && ! -L $sig ]]
  minisign -V -q -p "$tmp/minisign.pub" -m "$file" -x "$sig"
  [[ $(sed -n 's/^trusted comment: //p' "$sig") == "$comment" ]]
done
if [[ $mode == sign ]]; then
  for file in "${files[@]}" SHA256SUMS; do
    mv -T "$tmp/$file.sig" "$file.sig"
  done
fi
