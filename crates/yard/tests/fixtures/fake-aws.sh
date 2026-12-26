#!/bin/sh
# Stands in for `aws` in tests/query_aws.rs. The test's HOME says what it answers: `role` for
# the profile's `sso_role_name`, and `behave` for the token. Every call writes its
# arguments, one a line and `;;` at its end, to `args`, and its variables to `env`.
for arg in "$@"; do printf '%s\n' "$arg"; done >>"$HOME/args"
echo ';;' >>"$HOME/args"
env >>"$HOME/env"

if [ "$1 $2" = "configure get" ]; then
    if [ -f "$HOME/broken-config" ]; then
        echo "Unable to parse config file" >&2
        exit 255
    fi
    [ -f "$HOME/role" ] || exit 1
    cat "$HOME/role"
    exit 0
fi

case $(cat "$HOME/behave" 2>/dev/null) in
    expired)
        echo "Error when retrieving token from sso: Token has expired and refresh failed" >&2
        exit 255
        ;;
    fail)
        echo "An error occurred (AccessDenied): marker-of-stderr" >&2
        exit 254
        ;;
    slow)
        sleep 60 &
        echo "$$ $!" >"$HOME/running"
        wait
        ;;
    nothing) exit 0 ;;
    huge) head -c 20000 /dev/zero | tr '\0' a ;;
    two-lines) printf 'one\ntwo\n' ;;
    *)
        echo x >>"$HOME/asked"
        echo "db.example:5432/?Action=connect&X-Amz-Signature=sig$(wc -l <"$HOME/asked" | tr -d ' ')"
        ;;
esac
