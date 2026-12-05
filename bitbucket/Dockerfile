# The pipe release selects an immutable CLI image tag at build time.
ARG CLI_IMAGE_TAG
FROM ghcr.io/kirchdev/bumpthis:${CLI_IMAGE_TAG}
ARG CLI_IMAGE_TAG
COPY scripts/bitbucket-pipe.py scripts/release_binary.py /usr/local/bin/
RUN set -eu; \
    version=$(printf '%s' "$CLI_IMAGE_TAG" | tr '_' '+'); \
    test "$(bumpthis --version)" = "bumpthis $version"; \
    printf 'v%s\n' "$version" > /usr/local/bin/bundled-cli-tag
ENTRYPOINT ["python3", "-I", "/usr/local/bin/bitbucket-pipe.py"]
