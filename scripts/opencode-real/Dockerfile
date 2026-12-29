# The real OpenCode for scripts/opencode-real.sh. Network is needed here and nowhere else.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979

RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates curl git procps python3 tmux \
 && rm -rf /var/lib/apt/lists/*

ARG OPENCODE_VERSION=2.6.7
ARG OPENCODE_SHA256_X64=528ca8f31e1260ac12e3a1898227637fec5254fd0286f0b56dbe740b8ba87217
ARG OPENCODE_SHA256_ARM64=0dfa90d9c80b232d017b6d14432306e47ed491eb9e99efdf2a8c2b4e261ee184
# The release asset and its checksum follow the architecture of the computer the image is built on.
RUN arch="$(dpkg --print-architecture)" \
 && case "$arch" in \
      amd64) asset=linux-x64; sha="$OPENCODE_SHA256_X64" ;; \
      arm64) asset=linux-arm64; sha="$OPENCODE_SHA256_ARM64" ;; \
      *) echo "no OpenCode ${OPENCODE_VERSION} for ${arch}" >&2; exit 1 ;; \
    esac \
 && curl -fsSL -o /tmp/opencode.tar.gz \
      "https://github.com/anomalyco/opencode/releases/download/v${OPENCODE_VERSION}/opencode-${asset}.tar.gz" \
 && echo "${sha}  /tmp/opencode.tar.gz" | sha256sum -c - \
 && mkdir -p /opt/opencode \
 && tar -xzf /tmp/opencode.tar.gz -C /opt/opencode \
 && rm /tmp/opencode.tar.gz

RUN useradd --create-home --shell /bin/bash tester
USER tester
ENV PATH=/opt/opencode:/usr/local/bin:/usr/bin:/bin
WORKDIR /home/tester
# Nothing serves here until a trial starts a server, so health is the program answering.
HEALTHCHECK CMD opencode --version || exit 1
CMD ["sleep", "infinity"]
