# Remote hosts: how Core drives a Runner

Status: decided for v1. Core and Runner speak link protocol 3; the earlier ones are not spoken any more. Implemented as transport in `crates/runner` (`ssh`, `peer`, `link`, `server`, `bridge`) and `crates/core/src/remote.rs`; the workspace operations are in `crates/runner/src/ops.rs`.

## Decision

**Core dials out over `ssh`, and the SSH channel itself is the link.** It does not forward a Unix socket in either direction.

```
laptop                                             remote host
Core --- ssh -T host .local/bin/switchyard-runner bridge ---> bridge --- control.sock --- Runner daemon
 ^                                                                                  |
 |   one bidirectional JSON-RPC stream (stdin/stdout of the ssh child)              +--- agent.sock
 +--- hook.event / creds.* come back up the same stream -------------------------- yard (started by the agent)
```

- The Runner is a long-lived user service (systemd user unit). It listens on private sockets (0600, in a 0700 directory, peer UID checked): `control.sock` for Core, `agent.sock` for the agents' `yard` on that host, and `run.sock` for `yard run --host`. Directory: `$SWITCHYARD_RUNNER_DIR`, else `$XDG_RUNTIME_DIR/switchyard-runner`.
- `switchyard-runner bridge` copies its stdin/stdout to `control.sock`. Core spawns `ssh ... -- <target> .local/bin/switchyard-runner bridge` and speaks line-delimited JSON-RPC 2.0 over the child's stdin/stdout. Both ends can send requests on this one stream (`crates/runner/src/peer.rs`).
- Agents on the remote host get `SWITCHYARD_SOCKET=<runner dir>/agent.sock`, so the same `yard hook event` and `yard creds ...` work unchanged.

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

The link has a protocol of its own; it is not a second door to Core's whole API, because that would let another computer use this one.

1. **Runner, `agent.sock`**, one for all agents of the host: `hook.event`, `hook.answer`, `hook.status_line`, `plan.report`, `plan.step`, `plan.show`, `creds.aws`, `creds.git`, `agents.open`, `agents.list`, `servers.list`, `servers.secret`, `servers.host_key` and `servers.result` are relayed to Core. The other `servers.*` methods are the owner's and are unknown there; the Runner neither keeps nor logs the secret that passes through. A `hook.answer` is held while the owner has not answered; such calls have a limit of their own (256) and hold nothing else up. From 0.1.29 on, the Runner refuses a `hook.answer` (-32014) from a process that is neither the session's run nor below it, when it knows that run; a Runner before 0.1.29 relays it unchecked. `sessions.answer` is not among these methods. `servers.secret` is one of these calls too: when the program that asked is gone, both ends give it up. A Runner that does not know it refuses, and the question is then answered in the terminal. Any other method is unknown there (-32601). Without a Core link the calls fail; `yard hook event` then says nothing and the agent goes on.
2. **Core, link handler**: a call that arrives on host `H`'s link is about `H`:
   - besides those above, `runs.started`, `runs.exited` and `runs.adopt` are served; any other method is unknown (-32601), `sessions.create` and `sessions.list` among them;
   - a session whose host is not `H`, or that does not exist, is -32001; for `agents.*` that session is the `opener`;
   - `agents.open` makes the new agent on `H` and `agents.list` lists the agents of `H` only. Another host, `source_item_id`, `attachments` and `bundles` (which name things of Core's computer) are -32602. The owner gets a notice of each agent opened;
   - over a link, `agents.*` needs an `opener` that is running (else -32005), as credentials do;
   - over a link, `agents.open` is refused (-32005) while the host has 20 agents that are not over, or after 10 were opened from it in the last 10 minutes;
   - which host it is comes from the link that carried the call, never from anything the remote sends.
3. **Core's own computer**: an agent here that opens agents is limited the same way. A call of its process to `sessions.create` or `search.continue` counts as `agents.open` by that agent. Ten agents may be opened in 10 minutes, and 20 may be open at once; the next is refused with -32005 before anything is made. The 20 count every agent that agents on this computer opened, also one that runs on a host. The owner is never limited: what the apps or the owner's shell open is neither counted nor refused.

## Control operations (Core to Runner)

JSON-RPC methods on the link:

| Method | Purpose |
|---|---|
| `runner.hello {protocol, core_id}` | Handshake, and the first call: nothing else is served before it. `protocol` is 3; a lower one is refused (-32602). `core_id` (16 to 128 letters, digits, `-`, `_`) names the Core. Result `{runner_version, protocol, old_agents?}`; `old_agents` says why agents of an earlier version may still work on the host. |
| `runner.ping` | Application keepalive every 15 s, 10 s timeout. |
| `runner.exec {op, args}` | Run a workspace operation. The names are the variants of `Op` in `crates/runner/src/ops.rs`: worktrees, scratch folders, diff, the small files under `.switchyard/`, rules, the check of the CLIs. |

### What is looked at on the host

An agent's folders, programs and logs are on the computer it runs on. Core asks the Runner for them and never uses what its own disk says (for its own computer Core runs the same code in-process).

| `runner.exec` op | Answer |
|---|---|
| `diff {path, base}` | The diff of a workspace |
| `origin_url {path}` | The URL of the repository's `origin`, for the pull request at finish |
| `push_branch {path, branch}` | Pushes the branch to `origin` (below) |
| `find_codex_conversation {session_id, id}` | Where Codex has the conversation, before it is resumed: in the owner's Codex home there, or in the one that an older version made for the session |
| `write_aws_config {path, profiles}` | Writes the host's own AWS configuration and these profiles after it; answers the names the owner already uses |
| `usage {sessions, zone, days}` | Token totals per day and model of these sessions, for those whose logs have changed |
| `workers {ask}`, `worker {ask, worker}` | The agent's subagents and background commands from the CLI's logs there, and one of them in detail (`docs/api.md`, "Workers"). `ask` says what Core knows of the agent. A Runner without these counts as logs that are not understood; the link protocol is unchanged, so no host has to be added again. |
| `takes_yumdrake` | Whether an agent started there can use Core's Yumdrake login: the `yumdrake` command is on its `PATH` and the owner's shell there sets neither `YUMDRAKE_SERVER` nor `YUMDRAKE_TOKEN`. Asked before a launch that carries the login, to decide whether the agent is told of the command. A Runner without the op counts as no. |
| `forget_session {session_id}` | Removes the whole private folder of a session that is over |
| `server_check {session_id, name}` | For "Try" of a server (`docs/api.md`, "Servers"): starts `yard connect NAME --check` there with the owner's shell environment, `SWITCHYARD_SOCKET` (the agent socket) and `SWITCHYARD_SESSION_ID`, and answers its exit code; `yard` reports to Core itself. A check that has not ended after 30 s is ended and answered with an error. A Runner without the op is reported as needing an update. |

- **Yumdrake.** A launch carries `YUMDRAKE_SERVER` and `YUMDRAKE_TOKEN` with the mark `SWITCHYARD_YUMDRAKE_PAIR`; the Runner removes the mark, and the pair with it when the owner's shell there sets either. No agent sees the mark. With a server on `localhost` Core sends neither: there the address is another computer.
- **The Runner stores nothing.** When the link is down or the Runner fails, a launch fails with the reason. A Runner that does not know an operation is reported as needing an update.
- **Usage.** The Runner reads the logs of Claude Code and Codex and sends totals; for the usage, nothing that was said leaves the host. `days` holds the instants at which the days of Core's time zone begin, so days are cut as on Core's computer. An answer holds all days of a session and replaces what is recorded: nothing is counted twice after a reconnect, a resume or a Runner restart, and what was used while the link was down is in the next answer. Core asks every connected host once a minute, asks about an agent that is over once more, and again before it is removed; if that last question fails, the agent is kept with the reason.
- **Switching the engine.** The host needs a Runner of 0.1.33 or later. The history file is written on the host. The first message for the new engine, and the pages of a paused tab that you open, carry text of the conversation over the link to Core and the app (`docs/api.md`, "Switching the engine").
- **Draft pull request at finish.** The Runner runs `git push` to the repository's `origin` as it would run in a terminal there, with the git access and the hooks its user has; there is no terminal, so git cannot ask for anything. The credentials that Core hands to agents (`creds.git`) are not used. Core then opens the pull request on this computer with the owner's `gh`; only `github.com/<owner>/<name>` counts. A push that fails is a warning with git's own words, and no pull request is opened.

## Connection management

Core runs one supervisor per host (`crates/runner/src/link.rs`): connect, `runner.hello`, then keepalive; on failure reconnect with exponential backoff (1 s up to 60 s, reset after a link that lived 30 s). Status changes are published as `host_changed` events (`connecting`, `connected`, `disconnected`).

## On disconnect

- **Core side**: pending and later `runner.exec` calls fail at once with "host disconnected" or "link closed"; they are not retried automatically (operations are not idempotent). `hosts.list` shows `disconnected`. Core reconnects in the background.
- **Runner side**: the control connection closes; relayed agent calls fail with "Core is unreachable from this host". `yard creds aws` fails, so the AWS CLI errors out. `yard hook event` is best effort and is dropped.
- **Remote agents** are stopped when the link has been down for 60 s, and are offered again when it is back ("Launches and runs"). Nothing is stored on the host.
- A new control connection replaces the old one (newest wins), because after a network drop the old connection can look alive for minutes and Core must be able to reconnect immediately.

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
| `runner.exec {op: "check_clis", claude?, codex?, opencode?}` | Core to Runner | With the chosen paths, when there are any. Claude Code, then Codex: `[{agent, found, path?, version?, logged_in?, problem?}]`. `opencode` is answered last, and only when sent: its path, or `""` to look it up; its entry also has `providers?` (the names of the connected providers) and `too_old?`. Core adds `host` and `connected` and answers `hosts.check`. |
| `runner.exec {op: "help_names_flag", agent, executable?, flag}` | Core to Runner | Runs `<agent> --help` (3 s limit) and answers true or false, or null when that cannot be told. Core asks it before each Claude start, to leave `--remote-control` out for a Claude Code that does not know it. A Runner without the op counts as null. |

**Rules.**

- **One offer, once, 30 s.** Held in memory only, dropped when claimed, expired, replaced, or the link or the Core changes. The same offer repeated is answered again without extending the time. An older generation, or another launch with an already used generation, is refused (-32005). A newer generation replaces an unclaimed offer. Errors never repeat the launch: it holds secrets.
- **Claiming.** `run.sock` (0600, in the Runner directory) serves the four `runs.*` methods. A claim is refused (-32005) when Core is not connected.
- **A new launch stops the old run first.** At claim time the session's old run is sent `stop` and waited for (its stop plan plus 3 s), then its leftovers are swept, then the launch is handed out. While a process of the session is still there after SIGKILL (stuck in the system), the claim is refused (-32005), the offer stays and `yard run` tries again. If the old run does not end in that time the claim is refused (-32005) and the offer stays. A run whose `yard run` connection vanished is not waited for: it is swept.
- **Reports are scoped.** A connection can report only the run it holds: another run id or session id is -32001, and so is a run the Runner does not know. `runs.exited` is relayed only after the leftovers are swept, and when the Runner itself told the run to stop because of the link, with `cause: connection`.
- **Link lost for 60 s.** Every run is sent `stop`. A link that comes back later does not undo it; runs that are not stopping are announced again with `runs.adopt` and a run Core refuses is stopped. Reports that could not be sent wait (at most 256) and are sent when the link is back.
- **Two Cores.** One Core holds a host at a time. Another `core_id` is refused with -32005 ("another Core is connected to this host") while the first has been heard within 45 s. When it takes over a silent one, the old Core's offers are dropped and its runs are stopped: runs are never inherited and never reported to the other Core. The same `core_id` reconnecting replaces its own old link at once.
- **Older Core, newer Runner.** Refused in `runner.hello` with the advice to update Switchyard on the computer.
- **Newer Core, older Runner.** The Runner answers its older protocol; the link reports `needs_update` and sends nothing to it.
- **Agents of an older Runner.** At its start, before it serves Core, the Runner ends the agents that an older one left in `tmux -L switchyard`: only the windows in which a process uses an agent socket of this Runner, SIGTERM first. The server itself is ended when nothing else is in it. When it cannot be sure that they ended, it says why in the answer to `runner.hello`; Core then holds the sessions that such an agent worked for, with that reason, until the owner presses Continue.
- **Leftover sweep.** When a run ends, when the link (re)connects, and at start (15 s after the first connection, or after 60 s with no Core), processes that carry the session's marker and belong to no live run are ended. The sweep is `switchyard_proto::sweep`; it is refused for anything that is not a session id.
