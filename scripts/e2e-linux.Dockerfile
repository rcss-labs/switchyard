# Runs scripts/e2e.sh on Linux with the real tools: git, tmux and python3.
FROM rust:1.94-bookworm
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends tmux git python3 \
 && rm -rf /var/lib/apt/lists/* \
 && useradd -m tester
WORKDIR /src
COPY . .
RUN chown -R tester /src
USER tester
ENV CARGO_TARGET_DIR=/home/tester/target
RUN cargo build -p switchyard-core -p yard
HEALTHCHECK NONE
CMD ["bash", "-c", "ln -sf /home/tester/target /src/target && scripts/e2e.sh --no-build"]
