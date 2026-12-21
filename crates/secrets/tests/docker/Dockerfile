# Builds the secrets integration tests, then runs them on ubuntu:24.04 against a real
# gnome-keyring (Secret Service) unlocked with a throwaway password.
FROM rust:1.94-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo test -p switchyard-secrets --test real_linux_store --no-run \
 && cp "$(ls -t target/debug/deps/real_linux_store-* | grep -v '\.d$' | head -1)" /real_linux_store

FROM ubuntu:24.04
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
    dbus dbus-x11 systemd gnome-keyring libsecret-tools ca-certificates \
 && rm -rf /var/lib/apt/lists/*
COPY --from=build /real_linux_store /usr/local/bin/real_linux_store
COPY crates/secrets/tests/docker/in-container.sh /usr/local/bin/in-container.sh
RUN useradd -m tester && chmod +x /usr/local/bin/in-container.sh
USER tester
ENTRYPOINT ["dbus-run-session", "--", "/usr/local/bin/in-container.sh"]
