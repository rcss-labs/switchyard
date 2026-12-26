#!/usr/bin/env bash
# The certificates of one run of scripts/databases-real.sh. Nothing of them outlives the run.
set -euo pipefail

usage() {
  cat <<U
usage: make-certs.sh FOLDER

Makes in FOLDER, which has to be empty:
  ca-rsa, ca-p384, ca-other   three authorities (RSA 2048, ECDSA P-384, and one nobody is given)
  postgres      signed by ca-rsa    for the name postgres
  postgres14    signed by ca-p384   for the name postgres14
  mongo         signed by ca-rsa    for the name mongo
  mongo-open    signed by ca-rsa    for the name mongo-open
  wrong-name    signed by ca-rsa    for another name
  other         signed by ca-other  for the name postgres
  changed       signed by ca-rsa    for the name postgres, another key than postgres'
  selfsigned     signed by itself   for the name postgres, marked as no authority
  selfsigned-ca  signed by itself   for the name postgres, marked as an authority, as
                                    \`openssl req -x509\` makes one by default
each as NAME.crt and NAME.key, and keyfile for MongoDB's replica set.
Exit codes: 0 made, 1 openssl failed, 2 usage.
U
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  '') usage >&2; exit 2 ;;
esac
[[ $# -eq 1 && -d $1 && -z $(ls -A "$1") ]] || { usage >&2; exit 2; }
cd "$1"
umask 077

# openssl talks much on stderr also when all is well; it is shown only when it fails.
quietly() {
  local said
  said="$("$@" 2>&1)" || { echo "make-certs: $said" >&2; exit 1; }
}

authority() { # name, key options...
  local name=$1
  shift
  quietly openssl req -x509 -newkey "$@" -nodes -days 2 -subj "/CN=sy test $name" \
    -addext basicConstraints=critical,CA:TRUE -addext keyUsage=critical,keyCertSign,cRLSign \
    -keyout "$name.key" -out "$name.crt"
}

# localhost: MongoDB's first user can only be made from the server's own computer.
leaf() { # name, authority, DNS name, key options...
  local name=$1 ca=$2 dns=$3
  shift 3
  quietly openssl req -newkey "$@" -nodes -subj "/CN=$dns" -keyout "$name.key" -out "$name.csr"
  printf '%s\n' "subjectAltName=DNS:$dns,DNS:localhost" basicConstraints=CA:FALSE \
    extendedKeyUsage=serverAuth,clientAuth keyUsage=digitalSignature,keyEncipherment >"$name.ext"
  quietly openssl x509 -req -in "$name.csr" -CA "$ca.crt" -CAkey "$ca.key" -CAcreateserial -days 2 \
    -extfile "$name.ext" -out "$name.crt"
  rm "$name.csr" "$name.ext"
}

p384=(ec -pkeyopt ec_paramgen_curve:secp384r1)
authority ca-rsa rsa:2048
authority ca-p384 "${p384[@]}"
authority ca-other rsa:2048
leaf postgres ca-rsa postgres rsa:2048
leaf postgres14 ca-p384 postgres14 "${p384[@]}"
leaf mongo ca-rsa mongo rsa:2048
leaf mongo-open ca-rsa mongo-open rsa:2048
leaf wrong-name ca-rsa elsewhere rsa:2048
leaf other ca-other postgres rsa:2048
leaf changed ca-rsa postgres rsa:2048
self_signed() { # name, CA:TRUE or CA:FALSE
  quietly openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=postgres" \
    -addext "subjectAltName=DNS:postgres" -addext "basicConstraints=critical,$2" -keyout "$1.key" -out "$1.crt"
}
self_signed selfsigned CA:FALSE
self_signed selfsigned-ca CA:TRUE
openssl rand -base64 48 >keyfile
