#!/usr/bin/env bash
# The owner's computer: a Core with its own data folder, and an ssh key made for this test.
set -euo pipefail
install -d -m 700 -o dev -g dev /home/dev/.ssh /home/dev/data /home/dev/run
install -m 600 -o dev -g dev /rr-key/id_ed25519 /home/dev/.ssh/id_ed25519
install -d -o dev -g dev /home/dev/bin
ln -sf /opt/sy/switchyard-core /home/dev/bin/switchyard-core
ln -sf /opt/sy/yard /home/dev/bin/yard
touch /tmp/core-ready
exec sleep infinity
