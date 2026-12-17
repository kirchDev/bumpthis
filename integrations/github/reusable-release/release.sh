#!/usr/bin/env bash
set -euo pipefail

fail() { printf 'bumpthis release: %s\n' "$1" >&2; exit 1; }

identify() {
  [[ $GITHUB_EVENT_NAME == push && $GITHUB_REF == refs/heads/?* && ${PUSH_DELETED:-false} == false ]] ||
    fail 'Expected a push to an existing branch.'

  local delay matches pr=''
  # GitHub can list the merged pull request after the push event arrives.
  for delay in 0 2 4 8 16; do
    sleep "$delay"
    matches=$(gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/commits/$GITHUB_SHA/pulls" |
      jq -ce --arg target "$target" '
        if type != "array" or length == 0 or any(.[]; type != "array") then
          error("Invalid pull request lookup result") end |
        [ .[][] | select(
          .merged_at != null and .merge_commit_sha == env.GITHUB_SHA and
          .base.ref == $target and .head.ref == ("bumpthis/release/" + $target) and
          ((.base.repo.full_name // "") | ascii_downcase) == (env.GITHUB_REPOSITORY | ascii_downcase) and
          ((.head.repo.full_name // "") | ascii_downcase) == (env.GITHUB_REPOSITORY | ascii_downcase)) ]')
    pr=$(jq -er '
      if length > 1 then error("Multiple managed pull requests merged at the pushed commit")
      elif length == 1 then
        .[0].number | if type == "number" and . > 0 and floor == . then . else error("Invalid pull request number") end
      else "" end' <<< "$matches")
    [[ -z $pr ]] || break
  done
  printf 'pr=%s\n' "$pr" >> "$GITHUB_OUTPUT"
}

outputs() {
  printf 'release-created=%s\ntag-name=%s\nversion=%s\n' "$1" "${2:-}" "${3:-}" >> "$GITHUB_OUTPUT"
}

apply() {
  local -a arguments=(--write --github-release-only "--project=$GITHUB_REPOSITORY"
    "--target=$target" "--github-app-signing=$SIGNING_IDENTITY")
  if [[ -z $MANAGED_PR ]]; then
    bumpthis release-pr "${arguments[@]}"
    outputs false
    return
  fi

  local document selected tag version draft
  document=$(bumpthis release "--pr=$MANAGED_PR" --json "${arguments[@]}")
  selected=$(jq -ce --arg component "$COMPONENT" '
    if .ok != true or .command != "release" or (.data.releases | type) != "array" then
      error("Invalid bumpthis release result") end |
    [ .data.releases[] | select($component == "" or .component == $component) ] |
    if length > 1 then error("Set the component input to select one release")
    elif length == 1 then .[0] else {} end' <<< "$document")
  if [[ $selected == '{}' ]]; then
    outputs false
    return
  fi

  tag=$(jq -er '.tag | strings | select(length > 0 and (test("[[:cntrl:]]") | not))' <<< "$selected")
  version=$(jq -er '.version | strings | select(length > 0 and (test("[[:cntrl:]]") | not))' <<< "$selected")
  # GitHub's published-release-by-tag endpoint does not include drafts.
  draft=$(gh api --paginate --slurp "repos/$GITHUB_REPOSITORY/releases?per_page=100" |
    jq -er --arg tag "$tag" '
      [ .[][] | select(.tag_name == $tag) ] |
      if length != 1 or (.[0].draft | type) != "boolean" then
        error("Expected one GitHub release for the selected tag")
      else .[0].draft | tostring end')
  case "$draft" in
    true) outputs false ;;
    false) outputs true "$tag" "$version" ;;
    *) fail 'Could not confirm the selected GitHub release.' ;;
  esac
}

target=${GITHUB_REF#refs/heads/}
case "$1" in
  identify) identify ;;
  apply) apply ;;
  *) fail 'Unknown release operation.' ;;
esac
