#!/usr/bin/env bash
set -euo pipefail

fail() { echo "bumpthis action: $*" >&2; exit 1; }

install_release() {
  local directory=$1 tag=$BUMPTHIS_VERSION
  local number='(0|[1-9][0-9]*)' build='[0-9A-Za-z-]+'
  local pre="($number|[0-9A-Za-z-]*[A-Za-z-][0-9A-Za-z-]*)"
  local semver="^(bumpthis-)?v$number\\.$number\\.$number(-$pre(\\.$pre)*)?(\\+$build(\\.$build)*)?$"
  [[ $tag =~ $semver ]] || fail 'version must be an exact CLI release tag'
  local base=${BUMPTHIS_ASSET_BASE_URL:-https://github.com/kirchDev/bumpthis/releases/download}
  local host='(\[[[:xdigit:].]*:[[:xdigit:].:]*\]|[a-zA-Z0-9.-]+)'
  [[ $base =~ ^https://$host(:[0-9]+)?(/[^?#[:space:]]*)?$ ]] || fail 'invalid HTTPS asset-base-url'
  local system=${RUNNER_OS:-$(uname -s)} machine=${RUNNER_ARCH:-$(uname -m)} arch
  [[ ${system,,} == linux ]] || fail "unsupported runner $system/$machine"
  case ${machine,,} in
    x64|amd64|x86_64) arch=x86_64 ;;
    arm64|aarch64) arch=aarch64 ;;
    *) fail "unsupported runner $system/$machine" ;;
  esac
  local asset="bumpthis-$arch-unknown-linux-musl.tar.gz" expected actual member
  local -a fetch=(curl --disable --fail --silent --show-error --location --globoff --proto '=https' --proto-redir '=https')
  "${fetch[@]}" -o "$directory/SHA256SUMS" "${base%/}/$tag/SHA256SUMS"
  expected=$(awk -v asset="$asset" 'length($1)==64 && $1 ~ /^[[:xdigit:]]+$/ && ($0 == $1 "  " asset || $0 == $1 " *" asset) {print tolower($1)}' "$directory/SHA256SUMS")
  [[ $expected =~ ^[0-9a-f]{64}$ ]] || fail "expected one SHA256SUMS entry for $asset"
  "${fetch[@]}" -o "$directory/archive" "${base%/}/$tag/$asset"
  actual=$(sha256sum "$directory/archive")
  [[ ${actual%% *} == "$expected" ]] || fail "SHA256SUMS mismatch for $asset"
  member=$(tar -tzf "$directory/archive")
  [[ $member == bumpthis || $member == ./bumpthis ]] || fail "unexpected archive members"
  [[ $(tar -tvzf "$directory/archive") == -* ]] || fail "expected a regular executable"
  tar -xOzf "$directory/archive" -- "$member" > "$directory/bumpthis"
  chmod 755 "$directory/bumpthis"
}

if [[ -n ${GITHUB_OUTPUT:-} ]]; then provider=github; path_file=$GITHUB_PATH
elif [[ -n ${FORGEJO_OUTPUT:-} ]]; then provider=forgejo; path_file=$FORGEJO_PATH
else provider=gitea; path_file=$GITEA_PATH
fi
if [[ -n ${BUMPTHIS_BINARY_PATH:-} ]]; then
  [[ -z ${BUMPTHIS_VERSION:-} ]] || fail 'choose binary-path or version'
  binary=$(realpath -- "$BUMPTHIS_BINARY_PATH")
else
  directory=$(mktemp -d "$RUNNER_TEMP/bumpthis-XXXXXXXX")
  install_release "$directory"
  printf '%s\n' "$directory" >> "$path_file"
  binary=$directory/bumpthis
fi
exec "$binary" ci-run "$provider" -- "$BUMPTHIS_COMMAND"
