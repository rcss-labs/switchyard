#!/usr/bin/env bash
# Throwaway local VMs for testing SSH and RDP. See README.md.
set -euo pipefail
umask 077

readonly CACHE="${HOME:?}/.cache/switchyard-test-vms"
HERE="$(cd "$(dirname "$(readlink -f "${BASH_SOURCE[0]}")")" && pwd)"
readonly HERE
readonly DL="$CACHE/downloads" DISKS="$CACHE/disks" RUN="$CACHE/run" KEYS="$CACHE/keys" STATE="$CACHE/state"
readonly LOGINS="$CACHE/logins.txt" PRINTS="$CACHE/fingerprints.txt" KNOWN="$CACHE/known_hosts"

readonly UBUNTU_URL="https://cloud-images.ubuntu.com/releases/resolute/release"
readonly UBUNTU_IMG="ubuntu-26.04-server-cloudimg-amd64.img"
readonly FREERDP_BASE="debian:trixie-20251117-slim"
readonly FREERDP_IMAGE="switchyard-test-vms/freerdp:1"
readonly FREERDP_NAME="switchyard-test-vms-freerdp"

readonly MACHINES=(linux windows)
readonly USERS=(pwuser keyuser phraseuser)
declare -Ar SSH_PORT=([linux]=2222 [windows]=2223)
declare -Ar RDP_PORT=([linux]=2389 [windows]=2390)
declare -Ar MEMORY=([linux]=3072 [windows]=6144)
declare -Ar CPUS=([linux]=4 [windows]=4)

# Your own Windows 11 multi-edition ISO; only needed to install. Opened read-only, never touched.
WINDOWS_ISO="${VMS_WINDOWS_ISO:-}"

usage() {
  cat <<USAGE
Usage: vms.sh [--windows-iso PATH] <command> [linux|windows|all]

  up          download if needed, make and start the machines, wait for logins
  status      what runs, on which ports, where the logins are
  stop        shut down, keep the disks
  reset       return to the clean snapshot
  verify      prove SSH and RDP logins, record fingerprints
  screenshot  picture of one machine's screen
  down        stop and remove everything (no argument)
  check-clean exit 0 only if nothing is left (no argument)

Default machine: all. Everything lives in $CACHE
Installing Windows needs a Windows 11 ISO: --windows-iso PATH or VMS_WINDOWS_ISO.
USAGE
}

log() { printf '[vms %(%H:%M:%S)T] %s\n' -1 "$*" >&2; }
die() { log "error: $*"; exit 1; }

# ---------- processes ----------

# Prints the stored pid only if that process is still our QEMU.
vm_pid() {
  local file="$RUN/$1.pid" pid
  [[ -s $file ]] || return 1
  pid="$(<"$file")"
  [[ $pid =~ ^[0-9]+$ && -r /proc/$pid/cmdline ]] || return 1
  tr '\0' '\n' <"/proc/$pid/cmdline" 2>/dev/null | grep -xF -- "$file" >/dev/null || return 1
  printf '%s\n' "$pid"
}

running() { vm_pid "$1" >/dev/null; }

forget_vm() { rm -f -- "${RUN:?}/${1:?}.pid" "${RUN:?}/${1:?}.mon"; }

# Sends one command to the QEMU monitor and prints the answer.
monitor() {
  python3 -I -c '
import socket, sys
s = socket.socket(socket.AF_UNIX); s.settimeout(600); s.connect(sys.argv[1])
def prompt():
    data = b""
    while not data.endswith(b"(qemu) "):
        chunk = s.recv(4096)
        if not chunk: break
        data += chunk
    return data.decode(errors="replace")
prompt(); s.sendall((sys.argv[2] + "\n").encode())
if sys.argv[2] != "quit":
    out = prompt()
    print(out)
    if "Error" in out: sys.exit(1)
' "$RUN/$1.mon" "$2"
}

port_busy() { [[ -n "$(ss -Hltn "sport = :$1")" ]]; }

# start_vm <machine> <mode: install|run> [extra qemu args]
start_vm() {
  local m=$1 mode=$2 port net restrict=on
  shift 2
  running "$m" && return 0
  for port in "${SSH_PORT[$m]}" "${RDP_PORT[$m]}"; do
    ! port_busy "$port" || die "port $port is already in use"
  done
  # Only an installation needs the internet (apt, the OpenSSH feature). Otherwise no
  # guest can reach the host's loopback services or the network.
  [[ $mode != install ]] || restrict=off
  net="user,id=n0,restrict=$restrict"
  net+=",hostfwd=tcp:127.0.0.1:${SSH_PORT[$m]}-:22,hostfwd=tcp:127.0.0.1:${RDP_PORT[$m]}-:3389"
  local args=(-name "switchyard-test-$m" -machine q35 -enable-kvm -cpu host
    -smp "${CPUS[$m]}" -m "${MEMORY[$m]}" -display none -vga std
    -netdev "$net" -serial "file:$RUN/$m.console.log"
    -monitor "unix:$RUN/$m.mon,server=on,wait=off" -pidfile "$RUN/$m.pid" -daemonize
    -drive "file=$DISKS/$m.qcow2,if=none,id=d0,format=qcow2,discard=unmap")
  if [[ $m == linux ]]; then
    args+=(-device "virtio-blk-pci,drive=d0,bootindex=0" -device "virtio-net-pci,netdev=n0"
      -device virtio-rng-pci)
  else
    args+=(-device "ide-hd,drive=d0,bus=ide.0,bootindex=0" -device "e1000e,netdev=n0"
      -rtc base=localtime)
  fi
  forget_vm "$m"
  # 9>&- keeps the daemon from holding the script's lock.
  qemu-system-x86_64 "${args[@]}" "$@" 9>&-
}

wait_gone() {
  local m=$1 seconds=$2 i
  for ((i = 0; i < seconds; i++)); do
    running "$m" || return 0
    sleep 1
  done
  return 1
}

stop_vm() {
  local m=$1 pid
  running "$m" || { forget_vm "$m"; return 0; }
  log "$m: shutting down"
  monitor "$m" system_powerdown >/dev/null || true
  if ! wait_gone "$m" 180; then
    log "$m: no clean shutdown, stopping QEMU"
    monitor "$m" quit >/dev/null || true
    if ! wait_gone "$m" 15 && pid="$(vm_pid "$m")"; then
      kill "$pid"
      if ! wait_gone "$m" 10 && pid="$(vm_pid "$m")"; then kill -9 "$pid"; fi
      wait_gone "$m" 10 || die "$m: process $pid does not end"
    fi
  fi
  forget_vm "$m"
}

# ---------- logins ----------

new_secret() { printf '%saA1-' "$(openssl rand -base64 30 | tr -dc 'A-Za-z0-9' | cut -c1-20)"; }

# secret <name>: prints a value from the logins file.
secret() { sed -n "s|^$1=||p" "$LOGINS"; }

prepare_dirs() {
  mkdir -p "$CACHE" "$DL" "$DISKS" "$RUN" "$KEYS" "$STATE"
  chmod 700 "$CACHE"
  # ssh and ssh-keygen ask this program, so no secret is ever on a command line.
  cat >"$RUN/askpass.$$" <<'ASK'
#!/bin/sh
sed -n "s|^${VMS_SECRET}=||p" "$VMS_LOGINS"
ASK
  chmod 700 "$RUN/askpass.$$"
  mv -f "$RUN/askpass.$$" "$RUN/askpass"
}

# make_logins <machine>: random passwords and keys, once per set-up.
make_logins() {
  local m=$1 u entry
  (
    flock 8
    [[ -f $LOGINS ]] || : >"$LOGINS"
    chmod 600 "$LOGINS"
    ! grep -q "^$m\.ssh_port=" "$LOGINS" || exit 0
    entry="$(
      printf '%s.host=127.0.0.1\n%s.ssh_port=%s\n%s.rdp_port=%s\n' \
        "$m" "$m" "${SSH_PORT[$m]}" "$m" "${RDP_PORT[$m]}"
      for u in "${USERS[@]}"; do printf '%s.%s.password=%s\n' "$m" "$u" "$(new_secret)"; done
      [[ $m != windows ]] || printf '%s.setupadmin.password=%s\n' "$m" "$(new_secret)"
      printf '%s.phraseuser.passphrase=%s\n' "$m" "$(new_secret)"
      printf '%s.keyuser.key=%s\n' "$m" "$KEYS/$m-keyuser"
      printf '%s.phraseuser.key=%s\n' "$m" "$KEYS/$m-phraseuser"
    )"
    printf '%s\n' "$entry" >>"$LOGINS"
  ) 8>"$STATE/logins.lock"
  [[ -f $KEYS/$m-keyuser && -f $KEYS/$m-phraseuser ]] && return 0
  rm -f -- "${KEYS:?}/${m:?}-keyuser"{,.pub} "${KEYS:?}/${m:?}-phraseuser"{,.pub}
  ssh-keygen -q -t ed25519 -N '' -C "$m-keyuser" -f "$KEYS/$m-keyuser"
  VMS_SECRET="$m.phraseuser.passphrase" VMS_LOGINS="$LOGINS" SSH_ASKPASS="$RUN/askpass" \
    SSH_ASKPASS_REQUIRE=force ssh-keygen -q -t ed25519 -C "$m-phraseuser" -f "$KEYS/$m-phraseuser" </dev/null
}

# vm_ssh <machine> <user> <command>: logs in the way that user is meant to.
vm_ssh() {
  local m=$1 u=$2
  shift 2
  local opts=(-F /dev/null -o "UserKnownHostsFile=$KNOWN" -o GlobalKnownHostsFile=/dev/null
    -o StrictHostKeyChecking=accept-new -o ConnectTimeout=10 -o LogLevel=ERROR
    -o IdentityAgent=none -o IdentitiesOnly=yes -o NumberOfPasswordPrompts=1 -p "${SSH_PORT[$m]}")
  local name="$m.$u.password"
  case $u in
    pwuser) opts+=(-o PreferredAuthentications=password -o PubkeyAuthentication=no) ;;
    keyuser) opts+=(-o PreferredAuthentications=publickey -i "$KEYS/$m-$u" -o BatchMode=yes) ;;
    phraseuser)
      opts+=(-o PreferredAuthentications=publickey -i "$KEYS/$m-$u")
      name="$m.$u.passphrase"
      ;;
  esac
  VMS_SECRET="$name" VMS_LOGINS="$LOGINS" SSH_ASKPASS="$RUN/askpass" SSH_ASKPASS_REQUIRE=force \
    timeout 60 ssh "${opts[@]}" "$u@127.0.0.1" "$@" </dev/null
}

ready_command() {
  if [[ $1 == linux ]]; then
    echo 'test -f /var/lib/switchyard-ready && systemctl is-active --quiet xrdp'
  else
    echo 'if (Test-Path C:\switchyard-ready) { exit 0 } else { exit 1 }'
  fi
}

rdp_certificate() { python3 -I "$HERE/rdpcert.py" "${RDP_PORT[$1]}"; }

# Waits until every user really logs in.
wait_login() {
  local m=$1 seconds=$2 deadline u
  deadline=$((SECONDS + seconds))
  log "$m: waiting for logins"
  until vm_ssh "$m" pwuser "$(ready_command "$m")" >/dev/null 2>&1; do
    running "$m" || die "$m: QEMU ended while waiting (see $RUN/$m.console.log)"
    ((SECONDS < deadline)) || die "$m: no login after ${seconds}s (look: vms.sh screenshot $m)"
    sleep 5
  done
  for u in "${USERS[@]}"; do
    vm_ssh "$m" "$u" 'exit 0' || die "$m: $u cannot log in"
  done
  until rdp_certificate "$m" >/dev/null 2>&1; do
    ((SECONDS < deadline)) || die "$m: RDP does not answer"
    sleep 5
  done
  log "$m: all logins and RDP answer"
}

# ---------- downloads and installation media ----------

download_linux() {
  local want
  [[ ! -f $DL/$UBUNTU_IMG.verified ]] || return 0
  curl -fsS --proto '=https' -o "$DL/SHA256SUMS" "$UBUNTU_URL/SHA256SUMS"
  want="$(awk -v f="*$UBUNTU_IMG" '$2 == f {print $1}' "$DL/SHA256SUMS")"
  [[ -n $want ]] || die "no checksum published for $UBUNTU_IMG"
  log "linux: downloading $UBUNTU_IMG"
  curl -fsS --proto '=https' --retry 3 -o "$DL/$UBUNTU_IMG" "$UBUNTU_URL/$UBUNTU_IMG"
  printf '%s  %s\n' "$want" "$DL/$UBUNTU_IMG" | sha256sum --check --quiet ||
    die "checksum of $UBUNTU_IMG does not match"
  touch "$DL/$UBUNTU_IMG.verified"
}

make_linux_media() {
  local seed="$RUN/linux-seed" u
  rm -rf -- "${RUN:?}/linux-seed"
  mkdir -p "$seed"
  printf 'instance-id: %s\nlocal-hostname: test-linux\n' "$(openssl rand -hex 8)" >"$seed/meta-data"
  {
    cat <<'YAML'
#cloud-config
ssh_pwauth: true
users:
YAML
    for u in "${USERS[@]}"; do
      printf '  - name: %s\n    shell: /bin/bash\n    lock_passwd: false\n' "$u"
      printf "    passwd: '%s'\n" "$(secret "linux.$u.password" | openssl passwd -6 -stdin)"
      [[ $u == pwuser ]] ||
        printf '    ssh_authorized_keys:\n      - %s\n' "$(<"$KEYS/linux-$u.pub")"
    done
    cat <<'YAML'
package_update: true
packages: [xrdp, xorgxrdp, xfce4, xfce4-terminal, dbus-x11]
write_files:
  - path: /etc/ssh/sshd_config.d/10-switchyard.conf
    content: |
      PasswordAuthentication yes
      Match User keyuser,phraseuser
        PasswordAuthentication no
        KbdInteractiveAuthentication no
runcmd:
  - [sh, -c, 'echo startxfce4 > /home/pwuser/.xsession && chown pwuser:pwuser /home/pwuser/.xsession']
  - [adduser, xrdp, ssl-cert]
  - [systemctl, set-default, multi-user.target]
  - [systemctl, disable, --now, apt-daily.timer, apt-daily-upgrade.timer]
  - [sh, -c, 'systemctl disable --now unattended-upgrades || true']
  - [systemctl, mask, systemd-networkd-wait-online.service]
  - [systemctl, enable, xrdp]
  - [systemctl, restart, ssh, xrdp]
  - [sh, -c, 'dpkg -s xrdp xorgxrdp xfce4 >/dev/null && touch /etc/cloud/cloud-init.disabled /var/lib/switchyard-ready']
YAML
  } >"$seed/user-data"
  genisoimage -quiet -output "$RUN/linux-seed.iso" -volid cidata -joliet -rock "$seed/user-data" "$seed/meta-data"
  rm -rf -- "${RUN:?}/linux-seed"
  cp "$DL/$UBUNTU_IMG" "$DISKS/linux.qcow2"
  qemu-img resize -q "$DISKS/linux.qcow2" 20G
}

make_windows_media() {
  local seed="$RUN/windows-seed" u admin line
  rm -rf -- "${RUN:?}/windows-seed"
  mkdir -p "$seed"
  admin="$(secret windows.setupadmin.password)"
  while IFS= read -r line; do
    printf '%s\n' "${line//@ADMIN_PASSWORD@/$admin}"
  done <"$HERE/windows/autounattend.xml" >"$seed/autounattend.xml"
  cp "$HERE/windows/setup.ps1" "$seed/setup.ps1"
  for u in "${USERS[@]}"; do
    printf '%s:%s\n' "$u" "$(secret "windows.$u.password")" >>"$seed/users.txt"
    [[ $u == pwuser ]] || cp "$KEYS/windows-$u.pub" "$seed/$u.pub"
  done
  genisoimage -quiet -output "$RUN/windows-seed.iso" -volid SEED -joliet -rock "$seed"
  rm -rf -- "${RUN:?}/windows-seed"
  qemu-img create -q -f qcow2 "$DISKS/windows.qcow2" 64G
}

# cdrom <drive id> <file> <ide bus> <boot index>: the QEMU arguments, one per line.
# QEMU splits -drive values at commas, so a comma in the path is doubled.
cdrom() {
  printf '%s\n' -drive "file=${2//,/,,},if=none,id=$1,media=cdrom,readonly=on" \
    -device "ide-cd,drive=$1,bus=ide.$3,bootindex=$4"
}

install_vm() {
  local m=$1 i media=() more=()
  if [[ $m == windows ]]; then
    [[ -f $WINDOWS_ISO && -r $WINDOWS_ISO ]] ||
      die "windows: give a Windows 11 ISO with --windows-iso PATH or VMS_WINDOWS_ISO"
  fi
  stop_vm "$m"
  rm -f -- "${DISKS:?}/${m:?}.qcow2" "${STATE:?}/${m:?}.ready"
  if [[ -f $KNOWN ]]; then
    ssh-keygen -R "[127.0.0.1]:${SSH_PORT[$m]}" -f "$KNOWN" >/dev/null 2>&1 || true
    rm -f -- "${CACHE:?}/known_hosts.old"
  fi
  make_logins "$m"
  if [[ $m == linux ]]; then
    download_linux
    make_linux_media
    mapfile -t media < <(cdrom cd0 "$RUN/linux-seed.iso" 1 1)
    log "$m: installing"
    start_vm linux install "${media[@]}"
    wait_login linux 1800
  else
    make_windows_media
    mapfile -t media < <(cdrom cd0 "$(readlink -f "$WINDOWS_ISO")" 1 1)
    mapfile -t more < <(cdrom cd1 "$RUN/windows-seed.iso" 2 2)
    log "$m: installing"
    start_vm windows install "${media[@]}" "${more[@]}"
    # The DVD may ask for a key press before it boots.
    for ((i = 0; i < 15; i++)); do
      sleep 1
      monitor windows 'sendkey ret' >/dev/null || true
    done
    wait_login windows 3600
  fi
  # Restart without the installation media, then take the snapshot that reset uses.
  stop_vm "$m"
  rm -f -- "${RUN:?}/${m:?}-seed.iso"
  start_vm "$m" run
  wait_login "$m" 600
  log "$m: letting the system settle before the snapshot"
  sleep 60
  monitor "$m" 'savevm clean' >/dev/null || die "$m: snapshot failed"
  touch "$STATE/$m.ready"
}

# ---------- commands ----------

record_fingerprints() {
  local m=$1 host_keys cert
  host_keys="$(ssh-keygen -F "[127.0.0.1]:${SSH_PORT[$m]}" -f "$KNOWN" | grep -v '^#' |
    ssh-keygen -lf - | awk -v m="$m" '{print m, "ssh-host-key", $(NF-2), $(NF-1), $NF}')"
  cert="$(rdp_certificate "$m")"
  (
    flock 8
    [[ ! -f $PRINTS ]] || sed -i "/^$m /d" "$PRINTS"
    printf '%s\n%s rdp-certificate %s\n' "$host_keys" "$m" "$cert" >>"$PRINTS"
  ) 8>"$STATE/prints.lock"
}

up_one() {
  local m=$1
  if [[ -f $STATE/$m.ready && -f $DISKS/$m.qcow2 ]]; then
    start_vm "$m" run
    wait_login "$m" 600
  else
    install_vm "$m"
  fi
  record_fingerprints "$m"
}

reset_one() {
  local m=$1
  [[ -f $STATE/$m.ready ]] || die "$m: not set up, run up first"
  if running "$m"; then
    monitor "$m" 'loadvm clean' >/dev/null || die "$m: could not load the snapshot"
  else
    start_vm "$m" run -loadvm clean
  fi
  wait_login "$m" 300
}

cmd_status() {
  local m
  for m in "${MACHINES[@]}"; do
    if running "$m"; then
      echo "$m: running (pid $(vm_pid "$m")), ssh 127.0.0.1:${SSH_PORT[$m]}, rdp 127.0.0.1:${RDP_PORT[$m]}"
    elif [[ -f $STATE/$m.ready ]]; then
      echo "$m: stopped, disk kept"
    else
      echo "$m: not set up"
    fi
  done
  [[ ! -f $LOGINS ]] || echo "logins: $LOGINS"
  [[ ! -f $PRINTS ]] || echo "fingerprints: $PRINTS"
}

# ---------- RDP client container ----------

freerdp_image() {
  ! docker image inspect "$FREERDP_IMAGE" >/dev/null 2>&1 || return 0
  (
    flock 8
    ! docker image inspect "$FREERDP_IMAGE" >/dev/null 2>&1 || exit 0
    if ! docker image inspect "$FREERDP_BASE" >/dev/null 2>&1; then
      touch "$STATE/pulled-base"
      docker pull -q "$FREERDP_BASE" >/dev/null
    fi
    log "building the FreeRDP client container"
    docker rm -f "$FREERDP_NAME" >/dev/null 2>&1 || true
    # A committed container, not a docker build: that leaves no build cache behind.
    docker run --name "$FREERDP_NAME" "$FREERDP_BASE" sh -c \
      'apt-get update -qq && DEBIAN_FRONTEND=noninteractive apt-get install -yqq --no-install-recommends freerdp3-x11 xvfb xauth >/dev/null'
    docker commit "$FREERDP_NAME" "$FREERDP_IMAGE" >/dev/null
    docker rm "$FREERDP_NAME" >/dev/null
  ) 8>"$STATE/docker.lock"
}

# rdp_client <machine> <shell command reading FreeRDP arguments on stdin> [more arguments]
# FreeRDP takes no other argument beside /args-from, so all of them go through stdin.
rdp_client() {
  local m=$1 script=$2
  shift 2
  {
    (($# == 0)) || printf '%s\n' "$@"
    printf '/v:127.0.0.1:%s\n/u:pwuser\n/cert:ignore\n' "${RDP_PORT[$m]}"
    printf '/p:%s\n' "$(secret "$m.pwuser.password")"
  } | docker run --rm -i --name "$FREERDP_NAME" --network host "$FREERDP_IMAGE" sh -c "$script"
}

verify_one() {
  local m=$1 u code
  running "$m" || die "$m: not running"
  for u in "${USERS[@]}"; do
    vm_ssh "$m" "$u" 'exit 0' || die "$m: $u cannot log in"
    echo "$m ssh $u: login ok"
  done
  code=0
  vm_ssh "$m" keyuser 'exit 7' || code=$?
  echo "$m ssh 'exit 7': exit code $code"
  [[ $code == 7 ]] || die "$m: wrong exit code"
  if [[ $m == windows ]]; then
    # shellcheck disable=SC2016
    echo "$m powershell: $(vm_ssh windows pwuser \
      '"$env:COMPUTERNAME, PowerShell $($PSVersionTable.PSVersion), build $([Environment]::OSVersion.Version)"' | tr -d '\r')"
  fi
  record_fingerprints "$m"
  grep "^$m " "$PRINTS"
  freerdp_image
  if [[ $m == windows ]]; then
    code=0
    # With NLA the credentials are checked before any desktop exists.
    rdp_client windows 'xfreerdp3 /args-from:stdin' +auth-only >"$RUN/rdp-windows.log" 2>&1 || code=$?
    echo "windows rdp NLA authentication: client exit code $code"
    [[ $code == 0 ]] || die "windows: RDP login refused, see $RUN/rdp-windows.log"
  else
    # xrdp has no NLA, so only a whole session proves the password.
    rdp_session linux
  fi
}

# A whole RDP login on Linux: connect, then look for the desktop session from inside.
# Windows is left at NLA authentication: a session was seen there by hand (query user
# showed rdp-tcp Active), but an automated check after an earlier, disconnected session
# did not see it become active again.
rdp_session() {
  local m=$1 i client found=1
  rdp_client "$m" 'cat >/tmp/a; xvfb-run -a sh -c "timeout 60 xfreerdp3 /args-from:stdin </tmp/a"' \
    >"$RUN/rdp-$m-session.log" 2>&1 &
  client=$!
  for ((i = 0; i < 25; i++)); do
    sleep 2
    if vm_ssh "$m" pwuser 'pgrep -u pwuser -x xfce4-session >/dev/null' >/dev/null 2>&1; then
      found=0
      break
    fi
  done
  wait "$client" || true
  [[ $found == 0 ]] || die "$m: no desktop session after RDP login, see $RUN/rdp-$m-session.log"
  echo "$m rdp: logged in, a desktop session ran for pwuser"
  vm_ssh "$m" pwuser 'pkill -u pwuser -x xfce4-session' >/dev/null 2>&1 || true
}

# ---------- removal ----------

cmd_down() {
  local m
  for m in "${MACHINES[@]}"; do
    if running "$m"; then
      # The disk is about to be deleted: no need to wait for the guest.
      monitor "$m" quit >/dev/null || true
      wait_gone "$m" 15 || stop_vm "$m"
    fi
  done
  if command -v docker >/dev/null; then
    docker rm -f "$FREERDP_NAME" >/dev/null 2>&1 || true
    if docker image inspect "$FREERDP_IMAGE" >/dev/null 2>&1; then docker rmi "$FREERDP_IMAGE" >/dev/null; fi
    if [[ -f $STATE/pulled-base ]] && docker image inspect "$FREERDP_BASE" >/dev/null 2>&1; then
      docker rmi "$FREERDP_BASE" >/dev/null
    fi
  fi
  rm -rf -- "${HOME:?}/.cache/switchyard-test-vms"
  log "removed"
}

cmd_check_clean() {
  local left=0 m port proc
  found() { echo "left: $*"; left=1; }
  [[ ! -e $CACHE ]] || found "folder $CACHE"
  # Only lists processes that mention the folder; nothing is stopped from here.
  for proc in /proc/[0-9]*; do
    if [[ $(readlink "$proc/exe" 2>/dev/null) == */qemu-system-* ]] &&
      grep -qF -- "$CACHE/" "$proc/cmdline" 2>/dev/null; then
      found "process ${proc#/proc/} (QEMU of these machines)"
    fi
  done
  for m in "${MACHINES[@]}"; do
    for port in "${SSH_PORT[$m]}" "${RDP_PORT[$m]}"; do
      ! port_busy "$port" || found "listening port $port"
    done
  done
  if command -v docker >/dev/null; then
    ! docker ps -a --format '{{.Names}}' | grep -x "$FREERDP_NAME" >/dev/null || found "container $FREERDP_NAME"
    ! docker image inspect "$FREERDP_IMAGE" >/dev/null 2>&1 || found "image $FREERDP_IMAGE"
    if [[ -f $STATE/pulled-base ]] && docker image inspect "$FREERDP_BASE" >/dev/null 2>&1; then
      found "image $FREERDP_BASE"
    fi
  fi
  ((left != 0)) || echo "clean: nothing left"
  return "$left"
}

main() {
  if [[ ${1:-} == --windows-iso ]]; then
    [[ $# -ge 2 ]] || { usage >&2; exit 2; }
    WINDOWS_ISO=$2
    shift 2
  fi
  local cmd=${1:-} target=${2:-all} m
  local targets=()
  case $target in
    all) targets=("${MACHINES[@]}") ;;
    linux | windows) targets=("$target") ;;
    *) usage >&2; exit 2 ;;
  esac
  case $cmd in
    up | stop | reset | verify)
      prepare_dirs
      # One lock per machine: the two can be set up side by side.
      for m in "${targets[@]}"; do
        (
          flock -n 9 || die "$m: another vms.sh is working on it"
          case $cmd in
            up) up_one "$m" ;;
            stop) stop_vm "$m" ;;
            reset) reset_one "$m" ;;
            verify) verify_one "$m" ;;
          esac
        ) 9>"$STATE/$m.lock"
      done
      ;;
    screenshot)
      [[ $target != all ]] || { usage >&2; exit 2; }
      monitor "$target" "screendump $RUN/$target.png -f png" >/dev/null
      echo "$RUN/$target.png"
      ;;
    status) cmd_status ;;
    down) [[ $# == 1 ]] || { usage >&2; exit 2; }; cmd_down ;;
    check-clean) cmd_check_clean ;;
    -h | --help | help) usage ;;
    *) usage >&2; exit 2 ;;
  esac
}

main "$@"
exit
