# The publisher resolves the verified CLI release to its multi-architecture index.
ARG CLI_IMAGE_REF
FROM --platform=$BUILDPLATFORM ${CLI_IMAGE_REF} AS pin
ARG CLI_IMAGE_TAG
ARG CLI_RELEASE_TAG
RUN set -eu; \
    python3 -I -c 'import json, shlex, tarfile, urllib.request'; \
    version=$(printf '%s' "$CLI_IMAGE_TAG" | tr '_' '+'); \
    test "$(bumpthis --version)" = "bumpthis $version"; \
    test "$CLI_RELEASE_TAG" = "v$version"; \
    printf '%s\n' "$CLI_RELEASE_TAG" > /bundled-cli-tag

FROM ${CLI_IMAGE_REF}
ARG ADAPTER_VERSION
ARG RELEASE_COMMIT
ARG CLI_RELEASE_TAG
ARG CLI_INDEX_DIGEST
LABEL org.opencontainers.image.title="bumpthis Bitbucket Pipelines pipe" \
      org.opencontainers.image.version="${ADAPTER_VERSION}" \
      org.opencontainers.image.revision="${RELEASE_COMMIT}" \
      io.kirchdev.bumpthis.cli-tag="${CLI_RELEASE_TAG}" \
      io.kirchdev.bumpthis.cli-index="${CLI_INDEX_DIGEST}"
COPY --from=pin /bundled-cli-tag /usr/local/bin/bundled-cli-tag
COPY bitbucket/pipe.py scripts/release_binary.py /usr/local/bin/
ENTRYPOINT ["python3", "-I", "/usr/local/bin/pipe.py"]
