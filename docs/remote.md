# Remote hosts: how Core drives a Runner

Status: decided for v1, implemented as transport in `crates/runner` (`ssh`, `peer`, `link`, `server`, `bridge`) and `crates/core/src/remote.rs`. Workspace operations on the Runner (`runner.exec`) are wired in phase two.

## Decision

**Core dials out over `ssh`, and the SSH channel itself is the link.** It does not forward a Unix socket in either direction.

```
laptop                                             remote host
Core --- ssh -T host switchyard-runner bridge ---> bridge --- control.sock --- Runner daemon
 ^                                                                                  |
 |   one bidirectional JSON-RPC stream (stdin/stdout of the ssh child)              +--- agent.sock
 +--- hook.check / hook.event / creds.* come back up the same stream ------------- yard (in the agent's tmux)
```

- The Runner is a long-lived user service (systemd user unit). It listens on two private sockets (0600, in a 0700 directory, peer UID checked): `control.sock` for Core and `agent.sock` for `yard` on that host. Directory: `$SWITCHYARD_RUNNER_DIR`, else `$XDG_RUNTIME_DIR/switchyard-runner`.
- `switchyard-runner bridge` copies its stdin/stdout to `control.sock`. Core spawns `ssh ... -- <target> switchyard-runner bridge` and speaks line-delimited JSON-RPC 2.0 over the child's stdin/stdout. Both ends can send requests on this one stream (`crates/runner/src/peer.rs`).
- Agents on the remote host get `SWITCHYARD_SOCKET=<runner dir>/agent.sock`, so the same `yard hook check` and `yard creds ...` binaries work unchanged.

### Why not `ssh -L` / `-R` socket forwarding

- No need to know the remote runtime directory (it contains the remote UID) before connecting.
- No forwarded socket file on the laptop for another process to connect to, and no stale-socket cleanup after a dropped session (`StreamLocalBindUnlink`, `ExitOnForwardFailure` pitfalls).
- A reverse forward of Core's socket would expose Core's full API on the remote host. Here nothing on the laptop is reachable from the remote host except what the link handler serves.
- Link lifetime equals the ssh process lifetime, so there is no half-state between "ssh up" and "forward usable".

## SSH invocation

`ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=10 -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -o ClearAllForwardings=yes -o ForwardAgent=no -o ForwardX11=no -- <target> switchyard-runner bridge`

- **Host key checking is never disabled** and is not configurable. An unknown or changed host key makes the link fail; the stderr line from ssh is logged. The user adds the key by running `ssh <target>` once.
- `BatchMode=yes`: no password or passphrase prompts. Auth is key or agent as configured in `~/.ssh/config`.
- The target is validated (no leading `-`, only letters, digits and `.-_@:/[]%+`), passed after `--`, and the remote command is fixed words. No shell string is built from user text.

## Who may call what

1. **Runner, agent socket** (`agent.sock`): only `hook.check`, `hook.event`, `creds.aws`, `creds.git` are relayed. Everything else gets `-32003`. If there is no Core link, relayed calls fail with an error, so `yard hook check` denies (it never fails open).
2. **Core, link handler**: independent of the Runner's allowlist, every call arriving on host `H`'s link is dispatched with scope `Host(H)`:
   - methods outside the four above: `-32003`, before params are parsed;
   - calls naming a session (`session_id`) whose host is not `H`, or that does not exist: `-32001` (the same error for both, so a host cannot probe for other sessions);
   - the host identity comes from which link carried the call, never from anything the remote sends.
3. **Admin methods, event subscription and `admin.unlock`** are unreachable from a link.

A same-user process on the remote host can reach both sockets, as on the laptop (see api.md: not a boundary against arbitrary code running as the user). The limit is that it gains nothing beyond its own host's hook and credential calls, and hook policy treats `yard` administration and direct socket access from an agent as `block`.

## Control operations (Core to Runner)

JSON-RPC methods on the link:

| Method | Purpose |
|---|---|
| `runner.hello {protocol}` | Handshake. Result `{runner_version, protocol}`; protocol must be 1. |
| `runner.ping` | Application keepalive every 15 s, 10 s timeout. |
| `runner.exec {op, args}` | Run a workspace operation. Phase two maps `op` to `crates/workspace`: `create_worktree`, `remove_worktree`, `create_scratch`, `discard_scratch`, `diff`, `tmux_new_session`, `tmux_kill`, `tmux_capture`, `tmux_send_keys`, `tmux_status`, `read_rules`. |

Until integrated, the Runner answers `runner.exec` with INTERNAL "not integrated".

## Connection management

Core runs one supervisor per host (`crates/runner/src/link.rs`): connect, `runner.hello`, then keepalive; on failure reconnect with exponential backoff (1 s up to 60 s, reset after a link that lived 30 s). Status changes are published as `host_changed` events (`connecting`, `connected`, `disconnected`).

## On disconnect

- **Core side**: pending and later `runner.exec` calls fail at once with "host disconnected" or "link closed"; they are not retried automatically (operations are not idempotent). `hosts.list` shows `disconnected`. Core reconnects in the background.
- **Runner side**: the control connection closes; relayed agent calls fail with "Core is unreachable from this host". `yard hook check` therefore denies, and `yard creds aws` fails, so the AWS CLI errors out. `yard hook event` is best effort and is dropped.
- **Remote sessions keep running** in the host's tmux. Nothing is stored on the host.
- A new control connection replaces the old one (newest wins), because after a network drop the old connection can look alive for minutes and Core must be able to reconnect immediately.
- Phase two (Core orchestration) is expected to: mark approvals pending on that host as denied or expired, since the hook already gave up; move running sessions on that host to "waiting on me / credentials unavailable" once their cached credentials are about to lapse (15 minutes, design 9.4); and re-sync session state from the Runner after reconnect.

## Attaching

`sessions.attach_command` for a remote session returns an `ssh -t <target> -- tmux -L switchyard attach -t <name>` argv built by Core with the same host key rules; `yard attach` execs it. This does not use the Runner link, so attaching works even when the link is down.

## Testing without ssh

`crates/runner/tests/link.rs` runs the real daemon, real sockets and the real `bridge` subcommand behind a fake `ssh` script that checks the argv and runs the remote command locally. `crates/core/tests/remote.rs` covers host scoping end to end. Nothing in the test suite opens a network connection.
