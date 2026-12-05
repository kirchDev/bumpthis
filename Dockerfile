# The SCM variant supplies Git and a POSIX shell for both target platforms.
FROM buildpack-deps:trixie-scm
# The self-contained GitLab component reads the CLI JSON with the SCM image's Python.
RUN python3 -I -c "import json, shlex"
ARG TARGETARCH
LABEL org.opencontainers.image.source="https://github.com/kirchDev/bumpthis"
COPY --chmod=0755 ${TARGETARCH}/bumpthis /usr/local/bin/bumpthis
ENV GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0=safe.directory GIT_CONFIG_VALUE_0=/repo
WORKDIR /repo
ENTRYPOINT ["bumpthis"]
