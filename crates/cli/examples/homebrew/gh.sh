#!/bin/sh
set -eu

case "$1 $2" in
  'release view') cat "$(dirname "$0")/release.json" 2>/dev/null || echo '{"isDraft":false,"isPrerelease":false}' ;;
  'api repos/kirchDev/homebrew-tap/contents/Formula/bumpthis.rb?ref=main')
    test "$3 $4 $5 $6" = '--hostname github.com -H X-GitHub-Api-Version: 2026-03-10'
    cat "$(dirname "$0")/tap.json" ;;
  'release download')
    shift 3
    while [ "$#" -gt 0 ]; do
      case "$1" in
        --repo) shift 2 ;;
        --dir) dir=$2; shift 2 ;;
        --pattern) printf abc > "$dir/$2"; shift 2 ;;
        *) exit 1 ;;
      esac
    done ;;
  'attestation verify')
    test -f "$3"
    test "$4 $5" = '--repo kirchDev/bumpthis'
    test "$6 $7" = '--cert-identity https://github.com/kirchDev/bumpthis/.github/workflows/release.yml@refs/heads/main'
    test "$8 $9" = '--source-digest trusted-commit'
    test "${3##*/}" != "$(cat "$(dirname "$0")/invalid-archive" 2>/dev/null || true)" ;;
  *) exit 1 ;;
esac
