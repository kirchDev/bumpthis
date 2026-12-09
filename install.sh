#!/bin/sh
# Install bumpthis from the release archives. Run only after the whole script arrives.
set -eu

repo=kirchDev/bumpthis
origin="https://github.com/${repo}"
workflow="${repo}/.github/workflows/release.yml"
identity="https://github.com/${workflow}@refs/heads/main"

die() {
  printf 'error: %s\n' "$*" >&2
  exit 1
}

fetch() {
  curl -q --proto '=https' --proto-redir '=https' -fsSL -o "$2" "$1"
}

usage() {
  cat <<'EOF'
Install bumpthis for Linux or macOS.

  --version VERSION   CLI version or bumpthis-v tag (default: latest)
  --dir DIRECTORY     install directory (default: ~/.local/bin)
  --skip-signature    check SHA-256 without verifying build provenance
  -h, --help          show this help
EOF
}

safe_directory() {
  path=$1
  uid=$(id -u)
  while :; do
    metadata=$(LC_ALL=C ls -ldn "$path") || return 1
    owner=$(printf '%s\n' "$metadata" | awk '{print $3}')
    [ "$owner" = "$uid" ] || [ "$owner" = 0 ] || return 1
    # A sticky ancestor such as /tmp protects its owned child from renames.
    case "$(printf '%s\n' "$metadata" | cut -c6,9,10)" in
      ??[tT]) [ "$path" != "$1" ] || return 1 ;;
      w??|?w?) return 1 ;;
    esac
    [ "$path" != / ] || return 0
    path=$(dirname "$path")
  done
}

main() {
  dir="${HOME}/.local/bin"
  version=latest
  skip_signature=false
  while [ "$#" -gt 0 ]; do
    case "$1" in
      --dir|--version)
        [ "$#" -ge 2 ] && [ -n "$2" ] || die "$1 needs a value."
        case "$1" in --dir) dir=$2 ;; --version) version=$2 ;; esac
        shift 2 ;;
      --skip-signature) skip_signature=true; shift ;;
      -h|--help) usage; return ;;
      *) die "unknown option: $1 (see --help)." ;;
    esac
  done

  os=$(uname -s)
  arch=$(uname -m)
  case "$os" in
    Linux) target=unknown-linux-musl ;;
    Darwin)
      target=apple-darwin
      if [ "$arch" = x86_64 ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || true)" = 1 ]; then
        arch=arm64
      fi ;;
    *) die "no install script for $os. See https://bumpthis.dev/getting-started/installation." ;;
  esac
  case "$arch" in
    x86_64|amd64) arch=x86_64 ;;
    aarch64|arm64) arch=aarch64 ;;
    *) die "no release archive for $arch." ;;
  esac
  archive="bumpthis-${arch}-${target}.tar.gz"

  command -v curl >/dev/null 2>&1 || die 'curl is required.'
  if command -v sha256sum >/dev/null 2>&1; then
    hash() { sha256sum "$1"; }
  elif command -v shasum >/dev/null 2>&1; then
    hash() { shasum -a 256 "$1"; }
  else
    die 'sha256sum or shasum is required.'
  fi

  if [ "$skip_signature" = true ]; then
    verifier=none
  elif command -v cosign >/dev/null 2>&1 && command -v jq >/dev/null 2>&1; then
    verifier=cosign
  elif command -v gh >/dev/null 2>&1 && gh attestation verify --help >/dev/null 2>&1; then
    verifier=gh
  else
    die 'install cosign and jq or a GitHub CLI with attestation support. Use --skip-signature to check SHA-256 alone.'
  fi

  tmp=$(mktemp -d "${TMPDIR:-/tmp}/bumpthis.XXXXXX")
  stage=
  trap 'rm -rf "$tmp"; if [ -n "$stage" ]; then rm -rf "$stage"; fi' EXIT
  trap 'exit 1' HUP INT TERM

  if [ "$version" = latest ]; then
    fetch "https://api.github.com/repos/${repo}/releases/latest" "$tmp/latest.json" ||
      die 'could not look up the latest CLI release.'
    tag=$(sed -n 's/.*"tag_name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$tmp/latest.json")
    case "$tag" in bumpthis-v*) version=${tag#bumpthis-v} ;; *) die 'latest release has no CLI tag.' ;; esac
  else
    version=${version#bumpthis-}
    version=${version#v}
  fi
  if [ "$(printf '%s\n' "$version" | wc -l)" -ne 1 ] ||
    ! printf '%s\n' "$version" | LC_ALL=C grep -Eq '^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?(\+[0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*)?$'; then
    die "invalid CLI version: $version."
  fi
  tag="bumpthis-v${version}"
  release="${origin}/releases/download/${tag}"

  fetch "$release/$archive" "$tmp/$archive" || die "could not download $archive from $tag."
  fetch "$release/SHA256SUMS" "$tmp/SHA256SUMS" || die "could not download SHA256SUMS from $tag."
  expected=$(awk -v file="$archive" '$2 == file || $2 == "*" file { print $1 }' "$tmp/SHA256SUMS")
  digest=$(hash "$tmp/$archive") || die "could not hash $archive."
  digest=${digest%% *}
  [ "$expected" = "$digest" ] || die "SHA-256 mismatch for $archive."

  case "$verifier" in
    cosign)
      statement="$tmp/$archive.intoto.json"
      bundle="$tmp/$archive.sigstore.json"
      if ! fetch "$release/$archive.intoto.json" "$statement" ||
        ! fetch "$release/$archive.sigstore.json" "$bundle"; then
        die "could not download Sigstore provenance for $archive."
      fi
      cosign verify-blob --bundle "$bundle" --certificate-identity "$identity" \
        --certificate-oidc-issuer https://token.actions.githubusercontent.com "$statement" ||
        die "could not verify the provenance signature for $archive."
      jq -e --arg tag "$tag" --arg archive "$archive" --arg digest "$digest" '
        .predicateType == "https://slsa.dev/provenance/v1"
        and .predicate.buildDefinition.externalParameters.tag == $tag
        and any(.subject[]; .name == $archive and .digest.sha256 == $digest)
      ' "$statement" >/dev/null || die "signed provenance does not match $tag and $archive."
      ;;
    gh)
      commit=$(gh api "repos/$repo/commits/$tag" --jq .sha) || die "could not look up the commit for $tag."
      printf '%s\n' "$commit" | grep -Eq '^[0-9a-f]{40}$' || die "could not read the commit for $tag."
      gh attestation verify "$tmp/$archive" --repo "$repo" --signer-workflow "$workflow" \
        --source-digest "$commit" --deny-self-hosted-runners ||
        die "GitHub attestation verification failed. Try cosign and jq for releases with Sigstore bundles."
      ;;
    none) printf 'warning: only SHA-256 was checked (--skip-signature).\n' >&2 ;;
  esac

  case "$dir" in /*) ;; *) dir="$PWD/$dir" ;; esac
  (umask 022; mkdir -p "$dir") || die "could not create $dir."
  dir=$(cd "$dir" && pwd -P) || die 'could not resolve the install directory.'
  if [ ! -w "$dir" ] || ! safe_directory "$dir"; then
    die 'choose an install directory that other users cannot modify.'
  fi
  [ ! -d "$dir/bumpthis" ] || die "$dir/bumpthis is a directory."
  stage=$(mktemp -d "$dir/.bumpthis.XXXXXX")
  tar -xOzf "$tmp/$archive" bumpthis >"$stage/bumpthis" || die "could not unpack $archive."
  chmod 755 "$stage/bumpthis"
  installed_version=$("$stage/bumpthis" --version) || die "$archive does not run on this machine."
  [ "$installed_version" = "bumpthis $version" ] || die "$archive reports $installed_version, expected bumpthis $version."
  mv -f "$stage/bumpthis" "$dir/bumpthis"
  printf 'Installed %s at %s/bumpthis\n' "$installed_version" "$dir"
  case ":$PATH:" in
    *":$dir:"*) ;;
    *) printf 'Add %s to PATH to run bumpthis by name.\n' "$dir" ;;
  esac
}

main "$@"
