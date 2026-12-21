#!/usr/bin/env bash
# Runs inside the container under dbus-run-session.
set -euo pipefail

THROWAWAY_PASSWORD="throwaway-$RANDOM-$RANDOM"
# --unlock creates the default keyring on first use and unlocks it with the password
# read from stdin. No prompt (and no display) is needed afterwards.
printf %s "$THROWAWAY_PASSWORD" | gnome-keyring-daemon --unlock --components=secrets >/dev/null

echo "--- secret-tool smoke"
printf %s "smoke-value" | secret-tool store --label=smoke service smoke account a
test "$(secret-tool lookup service smoke account a)" = "smoke-value"
if secret-tool lookup service smoke account missing; then echo "unexpected hit"; exit 1; fi

echo "--- rust integration test"
SWITCHYARD_REAL_STORE_TEST=secret-service real_linux_store --ignored --nocapture
