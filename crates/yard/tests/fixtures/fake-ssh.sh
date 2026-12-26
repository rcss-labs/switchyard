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

# A jump host asks first, through an `ssh` of its own that this one runs.
if [ -f "$dir/jump-prompt" ]; then
    # The shell that waits reports the other's death itself, which `ssh` does not: it is one of
    # its own, with nowhere to report to. The other keeps our stderr.
    exec 3>&2
    sh -c 'sh -c "$1" sh "$2"; true' sh \
        'exec 2>&3; "$SSH_ASKPASS" "$(cat "$1/jump-prompt")" >"$1/jump-pipe"; echo >"$1/jump-sent"' \
        "$dir" 2>/dev/null
    echo 'Connection closed by UNKNOWN port 65535' >&2
    exit 255
fi

# The password, on the pipe that `ssh` reads.
if [ -n "$SSH_ASKPASS" ] && [ -f "$dir/prompt" ]; then
    "$SSH_ASKPASS" "$(cat "$dir/prompt")" >"$dir/pipe"
fi

# Asked again, as for `keyboard-interactive`. What follows the answer is sent to the server.
if [ -f "$dir/second-prompt" ]; then
    "$SSH_ASKPASS" "$(cat "$dir/second-prompt")" >"$dir/second-pipe"
    echo >"$dir/sent"
    echo 'u@db1.internal: Permission denied (password,keyboard-interactive).' >&2
    exit 255
fi

# The login worked: `ssh` runs the LocalCommand with its shell.
if [ -f "$dir/logs-in" ]; then
    "$SHELL" -c "$(printf '%s' "$local" | sed 's|%%|%|g')" >"$dir/local-out" 2>&1
    echo $? >"$dir/local-code"
fi

[ -f "$dir/behave" ] && . "$dir/behave"
exit 0
