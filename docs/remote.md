# Remote hosts: how Core drives a Runner

Status: decided for v1. Core and Runner speak link protocol 2; protocol 1, which started agents in tmux, is not spoken any more. Implemented as transport in `crates/runner` (`ssh`, `peer`, `link`, `server`, `bridge`) and `crates/core/src/remote.rs`; the workspace operations are in `crates/runner/src/ops.rs`.

## Decision

**Core dials out over `ssh`, and the SSH channel itself is the link.** It does not forward a Unix socket in either direction.

```
laptop                                             remote host
Core --- ssh -T host .local/bin/switchyard-runner bridge ---> bridge --- control.sock --- Runner daemon
 ^                                                                                  |
 |   one bidirectional JSON-RPC stream (stdin/stdout of the ssh child)              +--- agent.sock
 +--- hook.check / hook.event / creds.* come back up the same stream ------------- yard (started by the agent)
```

- The Runner is a long-lived user service (systemd user unit). It listens on two private sockets (0600, in a 0700 directory, peer UID checked): `control.sock` for Core and `agent.sock` for `yard` on that host. Directory: `$SWITCHYARD_RUNNER_DIR`, else `$XDG_RUNTIME_DIR/switchyard-runner`.
- `switchyard-runner bridge` copies its stdin/stdout to `control.sock`. Core spawns `ssh ... -- <target> .local/bin/switchyard-runner bridge` and speaks line-delimited JSON-RPC 2.0 over the child's stdin/stdout. Both ends can send requests on this one stream (`crates/runner/src/peer.rs`).
- Agents on the remote host get `SWITCHYARD_SOCKET=<runner dir>/agent.sock`, so the same `yard hook check` and `yard creds ...` binaries work unchanged.

### Why not `ssh -L` / `-R` socket forwarding

- No need to know the remote runtime directory (it contains the remote UID) before connecting.
- No forwarded socket file on the laptop for another process to connect to, and no stale-socket cleanup after a dropped session (`StreamLocalBindUnlink`, `ExitOnForwardFailure` pitfalls).
- A reverse forward of Core's socket would expose Core's full API on the remote host. Here nothing on the laptop is reachable from the remote host except what the link handler serves.
- Link lifetime equals the ssh process lifetime, so there is no half-state between "ssh up" and "forward usable".

## SSH invocation

`ssh -T -o BatchMode=yes -o StrictHostKeyChecking=yes -o ConnectTimeout=10 -o ServerAliveInterval=15 -o ServerAliveCountMax=3 -o ClearAllForwardings=yes -o ForwardAgent=no -o ForwardX11=no -- <target> .local/bin/switchyard-runner bridge`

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
| `runner.hello {protocol, core_id}` | Handshake, and the first call: nothing else is served before it. `protocol` is 2; a lower one is refused (-32602). `core_id` (16 to 128 letters, digits, `-`, `_`) names the Core. Result `{runner_version, protocol, old_agents?}`; `old_agents` says why agents of an earlier version may still work on the host. |
| `runner.ping` | Application keepalive every 15 s, 10 s timeout. |
| `runner.exec {op, args}` | Run a workspace operation. The names are the variants of `Op` in `crates/runner/src/ops.rs`: worktrees, scratch folders, diff, the small files under `.switchyard/`, rules, the check of the CLIs. |

### What is looked at on the host

The sandbox files of an agent and the paths of its tool calls depend on the computer it runs on: its system, home folder, links, sockets and folders. Core therefore asks the Runner for them and never uses what its own disk or system says (`crates/runner/src/host.rs`; for its own computer Core runs the same code in-process).

| `runner.exec` op | Answer |
|---|---|
| `sandbox_files {request}` | Claude's settings or the Codex profile, made there, the opened folders that are in it, and the known gaps of that system |
| `classify_call {call}` | What one tool call needs (capability, detail, host, path), with links and `~` followed there |
| `usable_folders {folders}` | Opened folders, looked at again |
| `folder_to_offer {path}` | The folder an approval can open for a path outside the workspace: real path, repository or not, uncommitted changes, what a special folder is |
| `check_folder {path}` | One folder the owner named or approved, resolved, or why it cannot be opened |
| `agents_in {…}` | Which of the given agents already work in a folder |
| `record_git {session}` | Pins the git layout of a new workspace in the session's private folder there; answers the origin URL |
| `push_branch {session_id, url, branch}` | Pushes the session's branch to the recorded origin (below) |
| `session_git {session}` | What the sandbox may write of the recorded repository, judged at every launch |
| `diff {…}` | The diff, read from the recorded repository, never from where the agent's `.git` points |
| `release_git`, `release_left_git` | Gives the owner's repository its layout back when no agent works there; the second one after a reconnect |
| `has_codex_conversation {…}` | Whether Codex has the conversation, before it is resumed |
| `usage {sessions, zone, days}` | Token totals per day and model of these sessions, for those whose logs have changed |
| `forget_session {session_id}` | Removes the whole private folder of a session that is over |

- **Core decides.** Rules, overrides, grants, approvals and the verdict stay in Core. The Runner gets the rules of the session with each call and stores nothing.
- **One question per tool call.** `hook.check` comes up the link, Core asks `classify_call` once, and answers: two round trips instead of one, so each checked tool call costs one more round trip of the ssh connection (30 ms on a link with 30 ms). The text a file tool writes is left out of the question.
- **No answer means no.** When the link is down, the Runner fails or does not know the operation, the call is blocked with the reason, and a launch fails with it. A Runner that does not know an operation is reported as needing an update.
- **Usage.** The Runner reads the logs of Claude Code and Codex and sends totals; nothing that was said leaves the host. `days` holds the instants at which the days of Core's time zone begin, so days are cut as on Core's computer. An answer holds all days of a session and replaces what is recorded: nothing is counted twice after a reconnect, a resume or a Runner restart, and what was used while the link was down is in the next answer. Core asks every connected host once a minute, asks about an agent that is over once more, and again before it is removed; if that last question fails, the agent is kept with the reason.
- **Draft pull request at finish.** The Runner pushes the branch, fast-forward only, with hooks and the repository's own settings off, using only the git access its user has there without a terminal: an ssh key that needs no passphrase, or a credential helper in the global git config. The credentials that Core hands to agents (`creds.git`) are not used, and no token goes to the host. Core then opens the pull request on this computer with the owner's `gh`. The repository is the origin URL recorded when the session was made: the Runner refuses another one than it recorded itself, only `github.com/<owner>/<name>` counts, and what the agent changes in the git config later is never read. A push that fails is a warning with git's own words, and no pull request is opened. A Runner without the operation is reported as needing an update.
- **An agent cannot answer for the Runner.** The answers travel only on the link (`control.sock`, which needs the link key and is hidden from the sandbox); the agents' sockets serve none of this, and the Runner's folder and `~/.local/share/switchyard` are closed to agents.

## Connection management

Core runs one supervisor per host (`crates/runner/src/link.rs`): connect, `runner.hello`, then keepalive; on failure reconnect with exponential backoff (1 s up to 60 s, reset after a link that lived 30 s). Status changes are published as `host_changed` events (`connecting`, `connected`, `disconnected`).

## On disconnect

- **Core side**: pending and later `runner.exec` calls fail at once with "host disconnected" or "link closed"; they are not retried automatically (operations are not idempotent). `hosts.list` shows `disconnected`. Core reconnects in the background.
- **Runner side**: the control connection closes; relayed agent calls fail with "Core is unreachable from this host". `yard hook check` therefore denies, and `yard creds aws` fails, so the AWS CLI errors out. `yard hook event` is best effort and is dropped.
- **Remote agents** are stopped when the link has been down for 60 s, and are offered again when it is back ("Launches and runs"). Nothing is stored on the host.
- A new control connection replaces the old one (newest wins), because after a network drop the old connection can look alive for minutes and Core must be able to reconnect immediately.
- Phase two (Core orchestration) is expected to: mark approvals pending on that host as denied or expired, since the hook already gave up; move running sessions on that host to "waiting on me / credentials unavailable" once their cached credentials are about to lapse (15 minutes, design 9.4); and re-sync session state from the Runner after reconnect.

## Attaching

`sessions.attach_command` returns `[<yard>, "run", <id>]` for every session. `yard run` gets the ssh command from Core (`runs.claim`), so a remote agent can only be started while the link is up.

## Testing without ssh

`crates/runner/tests/link.rs` runs the real daemon, real sockets and the real `bridge` subcommand behind a fake `ssh` script that checks the argv and runs the remote command locally. `crates/core/tests/remote.rs` covers host scoping end to end. Nothing in the test suite opens a network connection.


## Launches and runs

Design: `docs/direct-terminal.md`, sections 2 and 7. The Runner starts no CLI. It holds launches for the `yard run --host` that ssh starts, and relays what that process reports.

| Method | Direction | Purpose |
|---|---|---|
| `offer_launch {session_id, generation, launch}` | Core to Runner | Offers the launch (`kind: local`, absolute or findable `argv[0]`). Answered `{expires_in_ms}`. |
| `runs.claim {session_id}` | `yard run --host` to `run.sock` | Takes the offer once; the answer is the `Launch`. |
| `runs.started`, `runs.exited`, `runs.adopt` | `yard run --host` to `run.sock`, relayed to Core | The Runner checks them against the run that connection holds and passes them up the link. |
| `stop {}` | Runner to `yard run --host` | A notification on its connection: run the stop sequence, then report `runs.exited`. |
| `runner.exec {op: "check_program", path}` | Core to Runner | The path the owner chose for `claude` or `codex` there, resolved (`{"Ok": path}`), or why it cannot run (`{"Err": reason}`). Asked when it is saved and before every start. |
| `runner.exec {op: "check_clis", claude?, codex?}` | Core to Runner | With the chosen paths, when there are any. Claude Code, then Codex: `[{agent, found, path?, version?, logged_in?, problem?}]`. Core adds `host` and `connected` and answers `hosts.check`. |
| `runner.exec {op: "help_names_flag", agent, executable?, flag}` | Core to Runner | Runs `<agent> --help` (3 s limit) and answers true or false, or null when that cannot be told. Core asks it before each Claude start, to leave `--remote-control` out for a Claude Code that does not know it. A Runner without the op counts as null. |

**Rules.**

- **One offer, once, 30 s.** Held in memory only, dropped when claimed, expired, replaced, or the link or the Core changes. The same offer repeated is answered again without extending the time. An older generation, or another launch with an already used generation, is refused (-32005). A newer generation replaces an unclaimed offer. Errors never repeat the launch: it holds secrets.
- **Claiming.** `run.sock` (0600, in the Runner directory) serves only the four `runs.*` methods; the agent sockets answer -32003 to them. A claim is refused (-32003) when the caller, or a process above it, is the CLI of a live run or shares its process group, or (Linux) carries `SWITCHYARD_SESSION_ID`, or when the caller cannot be read. A claim is refused (-32005) when Core is not connected.
- **A new launch stops the old run first.** At claim time the session's old run is sent `stop` and waited for (its stop plan plus 3 s), then its leftovers are swept, then the launch is handed out. While a process of the session is still there after SIGKILL (stuck in the system), the claim is refused (-32005), the offer stays and `yard run` tries again. If the old run does not end in that time the claim is refused (-32005) and the offer stays. A run whose `yard run` connection vanished is not waited for: it is swept.
- **Reports are scoped.** A connection can report only the run it holds: another run id or session id is -32001, and so is a run the Runner does not know. `runs.exited` is relayed only after the leftovers are swept, and when the Runner itself told the run to stop because of the link, with `cause: connection`.
- **Link lost for 60 s.** Every run is sent `stop`. A link that comes back later does not undo it; runs that are not stopping are announced again with `runs.adopt` and a run Core refuses is stopped. Reports that could not be sent wait (at most 256) and are sent when the link is back.
- **Two Cores.** One Core holds a host at a time. Another `core_id` is refused with -32005 ("another Core is connected to this host") while the first has been heard within 45 s. When it takes over a silent one, the old Core's offers are dropped and its runs are stopped: runs are never inherited and never reported to the other Core. The same `core_id` reconnecting replaces its own old link at once.
- **Older Core, newer Runner.** Refused in `runner.hello` with the advice to update Switchyard on the computer.
- **Newer Core, older Runner.** The Runner answers protocol 1; the link reports `needs_update` and sends nothing to it.
- **Agents of an older Runner.** At its start, before it serves Core, the Runner ends the agents that an older one left in `tmux -L switchyard`: only the windows in which a process uses an agent socket of this Runner, SIGTERM first. The server itself is ended when nothing else is in it. When it cannot be sure that they ended, it says why in the answer to `runner.hello`; Core then holds the sessions that such an agent worked for, with that reason, until the owner presses Continue.
- **Leftover sweep.** When a run ends, when the link (re)connects, and at start (15 s after the first connection, or after 60 s with no Core), processes that carry the session's marker and belong to no live run are ended. The sweep is `switchyard_proto::sweep`; it is refused for anything that is not a session id.
