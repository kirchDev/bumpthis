# Select the immutable CLI image tag independently of the Woodpecker plugin tag.
ARG CLI_IMAGE_TAG
FROM ghcr.io/kirchdev/bumpthis:${CLI_IMAGE_TAG}
ARG CLI_IMAGE_TAG
ARG PLUGIN_VERSION
LABEL org.opencontainers.image.title="bumpthis Woodpecker plugin" \
      org.opencontainers.image.version="${PLUGIN_VERSION}"
COPY scripts/release_binary.py woodpecker/plugin.py /usr/local/bin/
RUN set -eu; \
    test -n "$PLUGIN_VERSION"; \
    version=$(printf '%s' "$CLI_IMAGE_TAG" | tr '_' '+'); \
    test "$(bumpthis --version)" = "bumpthis $version"; \
    printf 'v%s\n' "$version" > /usr/local/bin/bundled-cli-tag
ENTRYPOINT ["python3", "-I", "/usr/local/bin/plugin.py"]
