#!/bin/sh
# Stands in for `ssh` in tests/connect.rs. It writes down what it was given in $FAKE_SSH_DIR,
# calls the two helpers of `yard` as `ssh` does, and then does what $FAKE_SSH_DIR/behave says.
if [ "$1" = "-V" ]; then
    echo "${FAKE_SSH_VERSION:-OpenSSH_9.6p1, OpenSSL 3.0.13}" >&2
    exit 0
fi
if [ "$1" = "-G" ]; then
    echo "user ${FAKE_SSH_USER:-u}"
    echo "hostname ${FAKE_SSH_HOSTNAME:-db1.internal}"
    exit 0
fi

dir=$FAKE_SSH_DIR
printf '%s\0' "$@" >"$dir/args"
env >"$dir/env"
echo $$ >"$dir/pid"

known=
local=
for arg in "$@"; do
    case $arg in
        KnownHostsCommand=*) known=${arg#KnownHostsCommand=} ;;
        LocalCommand=*) local=${arg#LocalCommand=} ;;
    esac
done

# Run twice for a connection: to order the key types, then with the offered key.
helper() {
    eval "$(printf '%s' "$known" | sed "s|%H|'[h.example]:2222'|; s|%t|$1|; s|%K|$2|")"
}
if [ -n "$known" ]; then
    helper NONE NONE >"$dir/lines-order"
    helper ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIELajWiqnTmqoJmHWch79Clwd75crDhOHYVz2PbFWZDx \
        >"$dir/lines"
fi

# The password, on the pipe that `ssh` reads.
if [ -n "$SSH_ASKPASS" ] && [ -f "$dir/prompt" ]; then
    "$SSH_ASKPASS" "$(cat "$dir/prompt")" >"$dir/pipe"
fi

# The login worked: `ssh` runs the LocalCommand with its shell.
if [ -f "$dir/logs-in" ]; then
    "$SHELL" -c "$(printf '%s' "$local" | sed 's|%%|%|g')" >"$dir/local-out" 2>&1
    echo $? >"$dir/local-code"
fi

[ -f "$dir/behave" ] && . "$dir/behave"
exit 0
