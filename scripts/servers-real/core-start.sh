#!/usr/bin/env bash
# Switchyard's Core of scripts/servers-real.sh, inside its container. Its home, data folder,
# socket and key store are the container's own; the script gives them in the environment.
set -euo pipefail

case "${1:-}" in
  -h|--help) echo "usage: core-start.sh   (in a container of scripts/servers-real.sh only)"; exit 0 ;;
  '') ;;
  *) echo "usage: core-start.sh" >&2; exit 2 ;;
esac
[[ -f /.dockerenv || -f /run/.containerenv ]] || { echo "core-start.sh: only inside a container" >&2; exit 3; }

mkdir -p "$HOME/bin" "$SWITCHYARD_DATA_DIR" "$SWITCHYARD_AGENT_SOCKET_DIR"
ln -sf /opt/sy/secret-tool "$HOME/bin/secret-tool"
# The two other programs Core asks about a key store: it is not locked, and there is no KWallet.
printf '#!/bin/sh\necho "b false"\n' >"$HOME/bin/busctl"
printf '#!/bin/sh\nexit 1\n' >"$HOME/bin/kwallet-query"
# The agent: it stays, so that its session is running, and runs what the script gives it through a
# pipe of its session, as its own child and so below its `yard run`.
cat >"$HOME/bin/fake-agent" <<'AGENT'
#!/bin/bash
[ "$1" = --version ] && { echo "2.1.300 (Claude Code)"; exit 0; }
jobs=$HOME/jobs/$SWITCHYARD_SESSION_ID
mkdir -p "$jobs"
[ -p "$jobs/next" ] || mkfifo "$jobs/next"
while :; do bash "$jobs/next"; done
AGENT
chmod 700 "$HOME/bin/busctl" "$HOME/bin/kwallet-query" "$HOME/bin/fake-agent"
printf '[user]\n\tname = e2e\n\temail = e2e@example.invalid\n[init]\n\tdefaultBranch = main\n' >"$HOME/.gitconfig"

# Started again when the script asks for it, in the same container: the key store is in its memory.
while :; do
  /opt/sy/switchyard-core &
  echo $! >"$HOME/core.pid"
  code=0
  wait $! || code=$?
  [[ -e $HOME/restart ]] || exit "$code"
  rm "$HOME/restart"
done
