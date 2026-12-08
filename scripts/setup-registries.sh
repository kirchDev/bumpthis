#!/usr/bin/env bash
set -euo pipefail

case "${1:-}" in
  cargo|npm|npm-trust) ;;
  *) echo "Usage: bash scripts/setup-registries.sh {cargo|npm|npm-trust}" >&2; exit 2 ;;
esac

scratch=$(mktemp -d)
trap 'rm -rf "$scratch"' EXIT

placeholder_visible() {
  local status
  status=$(curl --silent --show-error --max-time 30 --header 'Cache-Control: no-cache' \
    --output "$scratch/record" --write-out '%{http_code}' "$url") || return
  case "$status" in
    200) jq -rs "$version_filter" "$scratch/record" ;;
    404) echo false ;;
    *) echo "Registry lookup failed for $package (HTTP $status)" >&2; return 1 ;;
  esac
}

wait_for_placeholder() {
  local attempt attempts=${1:-80}
  for ((attempt = 0; attempt < attempts; attempt++)); do
    [[ "$visible" != true ]] || return 0
    sleep "$delay"
    # A short registry outage must not end the wait.
    visible=$(placeholder_visible) || visible=false
  done
  if [[ "$visible" != true ]]; then
    echo "Timed out waiting for $package@0.0.0. Rerun this step when it is visible." >&2
    return 1
  fi
}

# An interrupted run may have uploaded a version that is not visible yet. Publishing it again
# fails, so look for it for one minute before passing on the error.
after_publish() {
  local status=$1
  if [[ "$status" == 130 || "$status" == 143 ]]; then exit "$status"; fi
  visible=$(placeholder_visible) || visible=false
  if [[ "$status" == 0 ]]; then
    wait_for_placeholder
  elif [[ "$visible" != true ]]; then
    echo "Publishing $package failed. Checking for one minute whether an earlier upload appears." >&2
    if ! wait_for_placeholder "$((60 / delay))" 2>/dev/null; then
      echo "$package@0.0.0 is not in the registry. Resolve the error above, then rerun this step." >&2
      exit "$status"
    fi
  fi
}

if [[ "$1" == cargo ]]; then
  version_filter='any(.[]; .vers == "0.0.0")'
  delay=5
  for package in bumpthis-core bumpthis-git bumpthis-config bumpthis-forge bumpthis-mcp bumpthis; do
    url="https://index.crates.io/bu/mp/$package"
    visible=$(placeholder_visible)
    if [[ "$visible" != true ]]; then
      status=0
      cargo publish --locked --registry crates-io --package "$package" || status=$?
      after_publish "$status"
    fi
    echo "Visible: $package@0.0.0"
  done
  exit
fi

registry=https://registry.npmjs.org
version_filter='.[0].versions | has("0.0.0")'
delay=15
owner=$(npm whoami --registry "$registry")
echo "Signed in to npm as $owner"
mkdir "$scratch/package"
for package in @kirchdev/bumpthis-{linux-x64,linux-arm64,darwin-x64,darwin-arm64,win32-x64} bumpthis; do
  url="$registry/${package//\//%2f}"
  visible=$(placeholder_visible)
  if [[ "$1" == npm ]]; then
    if [[ "$visible" != true ]]; then
      jq -n --arg name "$package" '{name: $name, version: "0.0.0", license: "MIT",
        repository: {type: "git", url: "git+https://github.com/kirchDev/bumpthis.git"}}' > "$scratch/package/package.json"
      status=0
      npm publish "$scratch/package" --registry "$registry" --access public --ignore-scripts --tag bootstrap || status=$?
      after_publish "$status"
    fi
    echo "Visible: $package@0.0.0"
  else
    wait_for_placeholder
    publishers=$(npm trust list "$package" --registry "$registry" --json)
    configured=$(jq -rs 'any(flatten[];
      .type == "github" and ((.repository // "") | ascii_downcase) == "kirchdev/bumpthis"
      and .file == "release.yml" and .environment == "release"
      and (.permissions // [] | index("createPackage")) != null)' <<< "$publishers")
    if [[ "$configured" != true ]]; then
      npm trust github "$package" --registry "$registry" --repo kirchDev/bumpthis \
        --file release.yml --environment release --allow-publish
    fi
    echo "Trusted publisher configured for $package"
  fi
done
