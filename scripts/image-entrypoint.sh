#!/bin/sh
set -eu

if [ "$#" -gt 0 ]; then
    exec bumpthis "$@"
fi

if [ -n "${BITBUCKET_CLONE_DIR:-}" ]; then
    cd "$BITBUCKET_CLONE_DIR"
    provider=bitbucket
    command=${BUMPTHIS_COMMAND-next}
    version=${BUMPTHIS_VERSION:-}
elif [ "${CI_SYSTEM_NAME:-${CI:-}}" = woodpecker ] || [ -n "${PLUGIN_COMMAND+x}${PLUGIN_VERSION+x}" ]; then
    provider=woodpecker
    command=${PLUGIN_COMMAND-next}
    version=${PLUGIN_VERSION:-}
else
    exec bumpthis
fi

if [ -n "$version" ]; then
    version=${version#bumpthis-}
    bundled=$(bumpthis --version)
    if [ "$version" != "v${bundled#bumpthis }" ]; then
        tag=$(printf '%s' "${version#v}" | tr '+' '_')
        echo "For CLI $version, use image ghcr.io/kirchdev/bumpthis:$tag and its v-prefixed CLI version." >&2
        exit 1
    fi
fi

# Trust only this runner's checkout and retain any existing Git configuration.
index=${GIT_CONFIG_COUNT:-0}
export "GIT_CONFIG_KEY_$index=safe.directory" "GIT_CONFIG_VALUE_$index=$(pwd -P)"
export GIT_CONFIG_COUNT=$((index + 1))
exec bumpthis ci-run "$provider" -- "$command"
