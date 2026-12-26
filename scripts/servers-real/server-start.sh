#!/usr/bin/env bash
# The sshd of scripts/servers-real.sh, inside its container, as root.
set -euo pipefail

usage() {
  echo "usage: server-start.sh start [jump]|swap|restore   (in a container of scripts/servers-real.sh only)"
}
dir=/etc/ssh/sy

# Puts one of the two host keys in place; a running sshd reads it again.
host_key() { # first|second
  cp "$dir/$1" "$dir/host"
  cp "$dir/$1.pub" "$dir/host.pub"
  [[ ! -f /run/sshd-sy.pid ]] || kill -HUP "$(cat /run/sshd-sy.pid)"
}

case "${1:-}" in
  -h|--help) usage; exit 0 ;;
  swap) host_key second; exit 0 ;;
  restore) host_key first; exit 0 ;;
  start) ;;
  *) usage >&2; exit 2 ;;
esac
[[ -f /.dockerenv || -f /run/.containerenv ]] || { echo "server-start.sh: only inside a container" >&2; exit 3; }

# Their passwords and keys are given from outside, for this run.
for user in pw kbd both slow key keyp hop hopw; do
  useradd -m -s /bin/bash "$user"
done

mkdir -p "$dir"
ssh-keygen -q -t ed25519 -N '' -C first -f "$dir/first"
ssh-keygen -q -t ed25519 -N '' -C second -f "$dir/second"
host_key first
# `slow` stands for a login that never finishes: PAM has its password and does not answer for a
# while. Each time is a line in /run/sy-slow.
cat >"$dir/slow.sh" <<'S'
#!/bin/sh
[ "$PAM_USER" != slow ] || { echo asked >>/run/sy-slow; sleep 20; }
S
chmod 755 "$dir/slow.sh"
sed -i "1i auth optional pam_exec.so quiet $dir/slow.sh" /etc/pam.d/sshd
# The jump host has no banner, so that a banner seen through it can only be the server's.
banner="$dir/banner"
echo "a banner of the test server" >"$banner"
[[ ${2:-} != jump ]] || banner=none

# PerSourcePenalties is off so that a second wrong login is seen in the log and not merely shut
# out: the test counts logins. Every user is asked by password alone, except `kbd`, asked only
# through PAM (keyboard-interactive), and `both`, offered the two ways, as sshd's own defaults do.
cat >"$dir/sshd_config" <<C
Port 22
HostKey $dir/host
PidFile /run/sshd-sy.pid
LogLevel VERBOSE
UsePAM yes
PasswordAuthentication yes
KbdInteractiveAuthentication no
PubkeyAuthentication yes
PermitRootLogin no
Banner $banner
PrintMotd no
PerSourcePenalties no
MaxStartups 100
Subsystem sftp internal-sftp
Match User kbd
  PasswordAuthentication no
  KbdInteractiveAuthentication yes
Match User both
  KbdInteractiveAuthentication yes
C
exec /usr/sbin/sshd -D -e -f "$dir/sshd_config"
