#!/usr/bin/env bash
# Runs inside the container under dbus-run-session.
set -euo pipefail

THROWAWAY_PASSWORD="throwaway-$RANDOM-$RANDOM"
unlock_keyring() {
  printf %s "$THROWAWAY_PASSWORD" | gnome-keyring-daemon --unlock --components=secrets >/dev/null
}

if [[ "${1:-}" == "scenario" ]]; then
  # Each scenario runs in its own D-Bus session (started below by the caller).
  case "$2" in
    empty-unlocked) unlock_keyring ;;
    locked)
      unlock_keyring
      printf %s v | secret-tool store --label=x service switchyard-connector account jira
      busctl --user call org.freedesktop.secrets /org/freedesktop/secrets \
        org.freedesktop.Secret.Service Lock ao 1 /org/freedesktop/secrets/collection/login
      ;;
    missing-collection) ;; # no keyring was ever created or unlocked
    *) echo "unknown scenario $2" >&2; exit 2 ;;
  esac
  SWITCHYARD_REAL_SCENARIO="$2" real_linux_store --ignored --nocapture real_secret_service_scenario
  exit 0
fi

# --unlock creates the default keyring on first use and unlocks it with the password
# read from stdin. No prompt (and no display) is needed afterwards.
unlock_keyring

echo "--- secret-tool smoke"
printf %s "smoke-value" | secret-tool store --label=smoke service smoke account a
test "$(secret-tool lookup service smoke account a)" = "smoke-value"
if secret-tool lookup service smoke account missing; then echo "unexpected hit"; exit 1; fi

echo "--- rust integration test"
SWITCHYARD_REAL_STORE_TEST=secret-service real_linux_store --ignored --nocapture real_store_round_trip_and_failure_modes

for scenario in empty-unlocked locked missing-collection; do
  echo "--- scenario: $scenario"
  # Fresh keyring state per scenario: a keyring left from the earlier run has another password.
  pkill gnome-keyring-d || true
  rm -rf "$HOME/.local/share/keyrings" "$HOME"/.cache/keyring-*
  dbus-run-session -- "$0" scenario "$scenario"
done
