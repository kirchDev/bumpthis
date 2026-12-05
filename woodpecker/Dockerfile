# The release publisher resolves the reviewed CLI tag to its two-platform index.
ARG CLI_IMAGE_REF
FROM --platform=$BUILDPLATFORM ${CLI_IMAGE_REF} AS pin
ARG CLI_IMAGE_TAG
RUN set -eu; \
    version=$(printf '%s' "$CLI_IMAGE_TAG" | tr '_' '+'); \
    test "$(bumpthis --version)" = "bumpthis $version"; \
    printf 'v%s\n' "$version" > /bundled-cli-tag

FROM ${CLI_IMAGE_REF}
ARG CLI_RELEASE_TAG
ARG CLI_INDEX_DIGEST
ARG ADAPTER_VERSION
ARG RELEASE_COMMIT
LABEL org.opencontainers.image.title="bumpthis Woodpecker plugin" \
      org.opencontainers.image.version="${ADAPTER_VERSION}" \
      org.opencontainers.image.revision="${RELEASE_COMMIT}" \
      io.kirchdev.bumpthis.cli-index="${CLI_INDEX_DIGEST}" \
      io.kirchdev.bumpthis.cli-tag="${CLI_RELEASE_TAG}"
COPY --from=pin /bundled-cli-tag /usr/local/bin/bundled-cli-tag
COPY scripts/release_binary.py woodpecker/plugin.py /usr/local/bin/
ENTRYPOINT ["python3", "-I", "/usr/local/bin/plugin.py"]
