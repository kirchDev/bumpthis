#!/usr/bin/env bash
set -euo pipefail

cd "$1"
export NPM_CONFIG_USERCONFIG="$PWD/user.npmrc" NPM_CONFIG_GLOBALCONFIG="$PWD/global.npmrc"
unset NODE_AUTH_TOKEN NPM_TOKEN

registry=https://registry.npmjs.org
packument() {
  curl --fail --silent --show-error --max-time 30 \
    -H 'Accept: application/vnd.npm.install-v1+json' -H 'Cache-Control: no-cache' \
    "$registry/${name//\//%2f}"
}
integrity() {
  jq -er --arg name "$name" --arg version "$version" '
    select(.name == $name) | .versions | objects |
    if has($version) then .[$version].dist.integrity | strings | select(length > 0)
    else "missing" end'
}

for manifest in bumpthis-{linux-x64,linux-arm64,darwin-x64,darwin-arm64,win32-x64}.json bumpthis.json; do
  fields=$(jq -er '.[0] | [.name, .version, .filename, .integrity] | @tsv' "$manifest")
  IFS=$'\t' read -r name version tarball expected <<< "$fields"
  record=$(packument)
  actual=$(integrity <<< "$record")
  if [[ "$actual" == missing ]]; then
    core=${version%%+*}
    if [[ "$core" == *-* ]]; then
      tag=${core#*-}
      tag=${tag%%.*}
      [[ "$tag" != latest ]] || { echo 'Prereleases cannot use the latest tag' >&2; exit 1; }
    else
      # Use an explicit tag at upload. Reruns only read existing versions,
      # and older stable uploads leave latest on the higher stable release.
      tag=$(jq -r --arg version "$core" '
        def parts: split(".") | map(tonumber);
        if any(.versions | keys[] | split("+")[0] | select(test("^[0-9]+\\.[0-9]+\\.[0-9]+$"));
               parts > ($version | parts)) then "maintenance" else "latest" end' <<< "$record")
    fi
    npm publish "./$tarball" --registry="$registry" --access public --ignore-scripts --tag "$tag"
    actual=$(packument | integrity)
  fi
  if [[ "$actual" != "$expected" ]]; then
    echo "npm integrity mismatch for $name@$version" >&2
    exit 1
  fi
  echo "Verified $name@$version"
done
