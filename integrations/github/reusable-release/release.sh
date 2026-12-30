#!/usr/bin/env bash
set -euo pipefail

fail() { printf 'bumpthis release: %s\n' "$1" >&2; exit 1; }

identify() {
  [[ $GITHUB_EVENT_NAME == push && $GITHUB_REF == refs/heads/?* && ${PUSH_DELETED:-false} == false ]] ||
    fail 'Expected a push to an existing branch.'

  local delay pr
  # GitHub can list the merged pull request after the push event arrives.
  for delay in 2 4 8 16 0; do
    # GraphQL expands its own variables.
    # shellcheck disable=SC2016
    if pr=$(gh api graphql --hostname github.com --paginate -f owner="${GITHUB_REPOSITORY%/*}" \
      -f repo="${GITHUB_REPOSITORY#*/}" -f sha="$GITHUB_SHA" -f query='
        query($owner: String!, $repo: String!, $sha: GitObjectID!, $endCursor: String) {
          repository(owner: $owner, name: $repo) {
            object(oid: $sha) { ... on Commit {
              associatedPullRequests(first: 100, after: $endCursor) {
                nodes { number merged mergeCommit { oid } baseRefName headRefName
                  repository { nameWithOwner } headRepository { nameWithOwner } }
                pageInfo { hasNextPage endCursor }
              }
            } }
          }
        }' |
      jq -rse --arg target "$target" '
        if length == 0 or any(.[]; .errors or (.data.repository.object.associatedPullRequests.nodes | type) != "array") then
          error("Invalid pull request lookup result") end |
        [ .[].data.repository.object.associatedPullRequests.nodes[] | select(
          .merged == true and .baseRefName == $target and .headRefName == ("bumpthis/release/" + $target) and
          ((.repository.nameWithOwner // "") | ascii_downcase) == (env.GITHUB_REPOSITORY | ascii_downcase) and
          ((.headRepository.nameWithOwner // "") | ascii_downcase) == (env.GITHUB_REPOSITORY | ascii_downcase)) |
          .mergeCommit.oid as $oid |
          if ($oid | type != "string" or length != 40 or test("[^0-9a-fA-F]") or . == "0" * 40)
          then error("Invalid managed merge commit") else select(($oid | ascii_downcase) == env.GITHUB_SHA) end ] |
        if length > 1 then error("Multiple managed pull requests merged at the pushed commit")
        elif length == 1 then
          .[0].number | if type == "number" and . > 0 and floor == . then . else error("Invalid pull request number") end
        else "" end') && [[ -n $pr || $delay == 0 ]]; then
      printf 'pr=%s\n' "$pr" >> "$GITHUB_OUTPUT"
      return
    fi
    sleep "$delay"
  done
  fail 'Could not verify the managed pull request lookup. Rerun all jobs.'
}

outputs() {
  printf 'release-created=%s\ntag-name=%s\nversion=%s\ndraft-tag-name=%s\n' "$1" "${2:-}" "${3:-}" "${4:-}" >> "$GITHUB_OUTPUT"
}

apply() {
  local -a arguments=(--write --github-release-only --host=github.com "--project=$GITHUB_REPOSITORY"
    "--target=$target" "--github-app-signing=$SIGNING_IDENTITY")
  if [[ -z $MANAGED_PR ]]; then
    bumpthis release-pr "${arguments[@]}"
    outputs false
    return
  fi

  local document selected tag version draft delay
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
  # GitHub's published-release-by-tag endpoint does not include drafts, and the
  # list can omit a release for a moment after its creation.
  for delay in 2 4 8 16 0; do
    if draft=$(gh api --hostname github.com -H 'X-GitHub-Api-Version: 2026-03-10' \
      --paginate --slurp "repos/$GITHUB_REPOSITORY/releases?per_page=100" |
      jq -er --arg tag "$tag" '
        [ .[][] | select(.tag_name == $tag) ] |
        if length != 1 or (.[0].draft | type) != "boolean" then
          error("Expected one GitHub release for the selected tag")
        else .[0].draft | tostring end'); then
      break
    fi
    draft=
    sleep "$delay"
  done
  case "$draft" in
    true) outputs false "" "" "$tag" ;;
    false) outputs true "$tag" "$version" ;;
    *) fail 'Could not confirm the selected GitHub release.' ;;
  esac
}

# App signing and the corresponding publication both require github.com.
[[ ${GITHUB_SERVER_URL:-} == https://github.com && ${GH_HOST:-github.com} == github.com ]] ||
  fail 'GitHub App signing requires https://github.com and GH_HOST unset or github.com.'
target=${GITHUB_REF#refs/heads/}
case "$1" in
  identify) identify ;;
  apply) apply ;;
  *) fail 'Unknown release operation.' ;;
esac
