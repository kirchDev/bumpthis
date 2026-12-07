#!/bin/sh
# A GitHub fixture for the temporary repository beside this executable.
set -eu
root=${0%/bin/curl}
while [ "$#" -gt 0 ]; do
  case "$1" in
    --request) method=$2; shift ;;
    --url) url=$2; shift ;;
  esac
  shift
done
payload=$(cat)
pull() {
  sha=$(git -C "$root" rev-parse refs/heads/bumpthis/release/main)
  if [ -f "$root/lag-from" ] && [ "$sha" != "$(cat "$root/lag-from")" ]; then
    reads=$(cat "$root/stale-reads")
    if [ "$reads" -gt 0 ]; then
      sha=$(cat "$root/lag-from")
      echo $((reads - 1)) > "$root/stale-reads"
    fi
  fi
  title='chore: release main'
  if [ -f "$root/edited-title" ]; then
    title='Hand-edited release'
    rm "$root/edited-title"
  fi
  printf '{"number":17,"title":"%s","body":"Managed by bumpthis for main.","state":"%s","head":{"ref":"bumpthis/release/main","sha":"%s","repo":{"full_name":"org/repo"}},"base":{"ref":"main"}}' "$title" "$1" "$sha"
}
case "$method $url" in
  'POST https://api.github.com/graphql') printf '{"data":{"viewer":{"login":"release-bot"}}}' ;;
  'GET https://api.github.com/repos/org/repo') printf '{"permissions":{"push":true}}' ;;
  'GET '*'/issues/17/comments?'*) if [ -f "$root/comments.json" ]; then cat "$root/comments.json"; else printf '[]'; fi ;;
  'POST '*'/issues/17/comments') echo "$payload" >> "$root/replies"; printf '{}' ;;
  'GET '*'/issues/17') if [ -f "$root/labels.json" ]; then cat "$root/labels.json"; else printf '{"labels":[]}'; fi ;;
  'GET '*'/collaborators/writer/permission') printf '{"permission":"write"}' ;;
  'GET '*'/collaborators/unknown/permission') printf '{}\n403'; exit 0 ;;
  'GET '*'/collaborators/reader/permission') printf '{"permission":"read"}' ;;
  'GET '*'/pulls?'*)
    printf '['
    if [ -f "$root/creates" ] && [ ! -f "$root/closed" ]; then pull open; fi
    printf ']' ;;
  'POST '*'/pulls')
    if [ -e "$root/fail-create" ]; then
      mv "$root/fail-create" "$root/interrupted"
      printf '{}\n503'
      exit 0
    fi
    echo create >> "$root/creates"; pull open ;;
  'PATCH '*'/pulls/17') case "$payload" in *closed*) touch "$root/closed"; pull closed ;; *) exit 1 ;; esac ;;
  *) exit 1 ;;
esac
printf '\n200'
