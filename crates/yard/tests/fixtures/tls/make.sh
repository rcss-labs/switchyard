#!/usr/bin/env bash
# Makes the certificates of tests/query_tls.rs, anew, beside this script. Needs OpenSSL 3.4 or newer.
# The private keys are those of test certificates: they protect nothing.
set -euo pipefail
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

key() { # NAME KIND
    echo "Key of a TEST certificate. It protects nothing." >"$1.key"
    if [ "$2" = rsa ]; then
        openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 2>/dev/null >>"$1.key"
    else
        openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-384 >>"$1.key"
    fi
}
root() { # NAME KIND HASH [COMMON NAME]
    key "$1" "$2"
    openssl req -x509 -new -key "$1.key" "-$3" -days 36500 -subj "/CN=test root ${4:-$1}" \
        -addext basicConstraints=critical,CA:TRUE -addext keyUsage=critical,keyCertSign \
        -out "$1.pem"
}
leaf() { # NAME ROOT KIND HASH SAN VALIDITY...
    local name=$1 root=$2 kind=$3 hash=$4 san=$5
    shift 5
    key "$name" "$kind"
    openssl req -new -key "$name.key" -subj "/CN=test leaf" -out "$work/csr"
    printf 'basicConstraints=critical,CA:FALSE\nextendedKeyUsage=serverAuth\nsubjectAltName=%s\n' \
        "$san" >"$work/ext"
    openssl x509 -req -in "$work/csr" -CA "$root.pem" -CAkey "$root.key" "-$hash" \
        -set_serial "0x$(openssl rand -hex 8)" -extfile "$work/ext" "$@" -out "$name.pem" 2>/dev/null
}

names=DNS:db.test,IP:127.0.0.1,IP:::1
root rsa-root rsa sha256
root ec-root ec sha384
root other-root rsa sha256
# rsa-root renewed with a new key: the same name, another certificate.
root renewed-root rsa sha256 rsa-root
leaf rsa-leaf rsa-root rsa sha256 "$names" -days 36500
leaf ec-leaf ec-root ec sha384 "$names" -days 36500
leaf expired-leaf rsa-root ec sha256 "$names" -not_before 20200101000000Z -not_after 20200102000000Z
# What `openssl req -x509` makes by default: a self-signed certificate that says it is an authority.
key self rsa
openssl req -x509 -new -key self.key -sha256 -days 36500 -subj "/CN=db.test" \
    -addext subjectAltName=DNS:db.test -out self.pem
