# The remote computer for scripts/remote-real.sh: a real sshd, git, the sandbox packages and the
# real Claude Code and Codex at the versions the design was verified with. Nothing of the owner
# is in it: the only key is made by the test and mounted at run time.
FROM node:22-bookworm-slim
ARG CLAUDE_VERSION=2.1.355
ARG CODEX_VERSION=0.163.0
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    openssh-server openssh-client git python3 python3-pyte bubblewrap socat procps ripgrep curl ca-certificates tini less \
 && rm -rf /var/lib/apt/lists/* \
 && npm install -g --no-audit --no-fund \
    "@anthropic-ai/claude-code@${CLAUDE_VERSION}" "@openai/codex@${CODEX_VERSION}" \
 && useradd -m -s /bin/bash dev \
 && passwd -l dev \
 && mkdir -p /run/sshd
HEALTHCHECK NONE
ENTRYPOINT ["tini", "--"]
