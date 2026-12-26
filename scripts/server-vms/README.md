# Test servers for SSH and RDP

Two throwaway VMs on this computer, listening on 127.0.0.1 only.

| machine | system | SSH | RDP | memory |
|---|---|---|---|---|
| linux | Ubuntu 26.04, xrdp + Xfce | 2222 | 2389 | 3 GB |
| windows | Windows 11 Pro | 2223 | 2390 | 6 GB |

Needs `/dev/kvm`, `qemu-system-x86_64`, `qemu-img`, `genisoimage`, `ssh`, `openssl`,
`python3`, `ss`, and `docker` for `verify`. No root.

```sh
./vms.sh up linux
./vms.sh --windows-iso PATH up windows   # or VMS_WINDOWS_ISO=PATH
./vms.sh verify                          # logins, exit codes, fingerprints, RDP
./vms.sh reset                           # back to the clean snapshot
./vms.sh down && ./vms.sh check-clean    # remove everything
```

`stop`, `status` and `screenshot linux|windows` are there too.

## Logins

Three users per machine: `pwuser` (password), `keyuser` (key), `phraseuser` (key with a
passphrase). Key users cannot log in over SSH with a password. RDP uses `pwuser`.
Passwords, passphrases and key paths are random for each set-up, in
`~/.cache/switchyard-test-vms/logins.txt` (mode 600). Host key and RDP certificate
fingerprints are in `fingerprints.txt` beside it.

## Windows

You bring the ISO: a multi-edition Windows 11 one that holds "Windows 11 Pro". It is opened
read-only, and `down` leaves it alone. No product key, no activation. Setup's `LabConfig`
switches skip the TPM and Secure Boot checks. Being a client Windows, it allows **one
desktop session at a time**: a second RDP login takes over or waits for the first.
The `setupadmin` account (password in the logins file) is the only administrator.
`verify` checks Windows RDP up to NLA authentication; a full desktop session was seen by hand.

## Between test runs

`./vms.sh reset windows` (or `linux`) takes seconds and undoes everything since set-up:
logged-on or disconnected sessions, a locked account, changed files. Use it before each run.

## Good to know

- The guests have no network after installation: they cannot reach this computer or the
  internet. Forwarded SSH and RDP still work.
- `reset` also sets the guest clock back to the moment of the snapshot.
- `down` removes the QEMU processes, the whole cache folder (images, disks, seeds, keys,
  passwords, sockets) and the FreeRDP container image, with its Debian base if this script
  pulled it.
