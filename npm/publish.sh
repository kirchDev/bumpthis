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

wait_for_integrity() {
  local attempt
  for ((attempt = 0; attempt < 80; attempt++)); do
    [[ "$actual" == missing ]] || return 0
    sleep 15
    record=$(packument)
    actual=$(integrity <<< "$record")
  done
}

highest_stable() {
  jq -r --arg candidate "${1:-}" '
    def core: split("+")[0];
    [(.versions | keys[]), .["dist-tags"].latest, $candidate]
    | map(strings | select(test("^[0-9]+\\.[0-9]+\\.[0-9]+($|\\+)")))
    | max_by(core | split(".") | map(tonumber)) // ""' <<< "$record"
}

check_latest() {
  local latest highest
  latest=$(jq -r '.["dist-tags"].latest // ""' <<< "$record")
  highest=$(highest_stable)
  # npm may give the placeholder only the bootstrap tag.
  if [[ -z "$latest" && "$highest" == 0.0.0 ]]; then
    return 0
  fi
  if [[ "${latest%%+*}" != "${highest%%+*}" && -n "$highest" ]]; then
    echo "npm latest for $name is ${latest:-missing}, but the highest stable version is $highest." >&2
    echo "An owner can repair it with: npm dist-tag add $name@$highest latest" >&2
    exit 1
  fi
}

for manifest in bumpthis-{linux-x64,linux-arm64,darwin-x64,darwin-arm64,win32-x64}.json bumpthis.json; do
  name=${manifest%.json}
  if [[ "$name" != bumpthis ]]; then
    name="@kirchdev/$name"
  fi
  # npm 11 returns one array entry, npm 12 one entry keyed by package name.
  fields=$(jq -ers --arg name "$name" '
    select(length == 1) | .[0] | select(length == 1) |
    if type == "array" then .[0] else .[$name] end |
    select(.name == $name) | [.version, .filename, .integrity] |
    select(all(.[]; type == "string" and length > 0)) | @tsv' "$manifest") || {
    echo "Invalid npm pack metadata for $name" >&2
    exit 1
  }
  IFS=$'\t' read -r version tarball expected <<< "$fields"
  record=$(packument)
  actual=$(integrity <<< "$record")
  if [[ "$actual" == missing ]]; then
    check_latest
    core=${version%%+*}
    if [[ "$core" == *-* ]]; then
      tag=${core#*-}
      tag=${tag%%.*}
      [[ "$tag" != latest ]] || { echo 'Prereleases cannot use the latest tag' >&2; exit 1; }
    else
      highest=$(highest_stable "$core")
      if [[ "${highest%%+*}" == "$core" ]]; then
        tag=latest
      else
        tag=maintenance
      fi
    fi
    publish_status=0
    "$GITHUB_WORKSPACE/target/release/bumpthis" publish npm "./$tarball" --tag "$tag" --provenance --write || publish_status=$?
    record=$(packument)
    actual=$(integrity <<< "$record")
    if [[ "$actual" == missing ]]; then
      echo "Waiting for $name@$version to appear in npm"
      wait_for_integrity
    fi
    if [[ "$actual" == missing ]]; then
      echo "Timed out waiting for $name@$version in npm" >&2
      exit "$((publish_status == 0 ? 1 : publish_status))"
    fi
  fi
  if [[ "$actual" != "$expected" ]]; then
    echo "npm integrity mismatch for $name@$version" >&2
    exit 1
  fi
  check_latest
  echo "Verified $name@$version"
done
