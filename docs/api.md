# Switchyard Core API

JSON-RPC 2.0 over a Unix socket, one JSON object per line. The Rust types in `crates/proto` are authoritative; the Swift and Qt clients mirror them. Fields and enum values are snake_case, times are RFC 3339 UTC, optional fields may be null or absent.

Socket: `$SWITCHYARD_SOCKET` if set, else `~/Library/Application Support/Switchyard/core.sock` (macOS) or `$XDG_RUNTIME_DIR/switchyard.sock` (Linux). Mode 0600; the daemon rejects peers with a different UID.

Request ids are unsigned integers. Requests on one connection may be answered out of order. After `events.subscribe`, the connection also receives `{"jsonrpc":"2.0","method":"event","params":<Event>}`, where Event is `{"type":"session_changed","data":{...}}`. After a reconnect, clients re-list; missed events are not replayed.

"Admin" methods need an `admin_token` param from `admin.unlock`, otherwise they fail with -32002. The client performs Touch ID / KWallet unlock first. This guards against accidental changes and agents using the socket; it is not a boundary against arbitrary code running as the same user.

| Method | Params | Result |
|---|---|---|
| `system.ping` | none | `{version}` |
| `events.subscribe` | none | `{}` |
| `admin.unlock` | none | `{admin_token, expires_at}` (5 minutes) |
| `sessions.list` | none | `Session[]` |
| `sessions.get` | `{id}` | `Session` |
| `sessions.create` | `CreateSession` | `Session` (state `preparing`; progress arrives as events) |
| `sessions.attach_command` | `{id}` | `{argv: string[]}` |
| `sessions.approve_plan` | `{id}` | `Session` |
| `sessions.request_plan_changes` | `{id, note}` | `Session` |
| `sessions.retry` | `{id}` | `Session` |
| `sessions.finish` | `{id, steps?: FinishSteps}` | `{session, warnings: string[]}` |
| `sessions.graduate` | `{id, destination?}` | `Session` |
| `sessions.discard` | `{id}` | `{}` (scratch only) |
| `sessions.link_source` | `{id, source_item_id}` | `Session` |
| `sessions.set_overrides` | `{id, overrides}` | `Session` |
| `sessions.brief`, `sessions.plan` | `{id}` | `{markdown: string or null}` |
| `sessions.diff` | `{id}` | `{base, patch}` |
| `sessions.rules` | `{id}` | `RuleFile[]`, global to folder |
| `approvals.list` | `{session_id?, pending_only?}` | `Approval[]` |
| `approvals.decide` | `DecideApproval` | `Approval` (-32005 if already decided) |
| `hook.check` | `HookCheck` | `HookVerdict` |
| `hook.event` | `HookEvent` | `{}` |
| `creds.aws` | `{session_id, binding}` | AWS `credential_process` JSON |
| `creds.git` | `{session_id, operation, input}` | `{output}` |
| `inbox.list` | `{include_dismissed?}` | `SourceItem[]` |
| `inbox.refresh` | none | `{errors: string[]}` |
| `inbox.mark_seen`, `inbox.dismiss` | `{id}` | `SourceItem` |
| `policies.list` | none | `PolicyProfile[]` |
| `policies.save` (admin) | `{profile}` | `PolicyProfile` |
| `policies.delete` (admin) | `{name}` | `{}` |
| `settings.get` | none | `Settings` |
| `settings.save` (admin) | `{settings}` | `Settings` |
| `credentials.list` | none | `CredentialBinding[]` |
| `credentials.save` (admin) | `{binding}` | `CredentialBinding` |
| `credentials.delete` (admin) | `{name}` | `{}` |
| `hosts.list` | none | `Host[]` |
| `hosts.add` (admin) | `{name, ssh_target}` | `Host` |
| `hosts.remove` (admin) | `{name}` | `{}` |
| `repos.list` | none | `RepoConfig[]` |
| `repos.save` | `{repo}` | `RepoConfig` |
| `notes.list` | `{session_id}` | `Note[]` |
| `notes.export` | `{session_id}` | `{path}` |
| `usage.summary` | `{day?: "YYYY-MM-DD"}` | `{total: TokenUsage, by_session: {id: TokenUsage}}` |

"Send to agent" is `sessions.create` with a `source_item_id`.

## Agent caller restrictions

Agents run as the same user, so they can reach the socket. Hook policy treats `yard` administration commands and direct socket access from an agent as `block`.

## Answering an approval

1. The `PreToolUse` hook calls `hook.check`. For `ask`, Core records a pending Approval, emits `approval_requested` and returns `mode: ask`; the hook tells the CLI to show its own prompt.
2. **Answered in the app:** Core records the decision and answers the prompt with tmux `send-keys`, but only after `capture-pane` confirms the prompt is still on screen.
3. **Answered in the terminal:** the following `PostToolUse` event resolves the approval as allowed. A `Stop` or `UserPromptSubmit` event with it still pending resolves it as denied.
4. If Core is unreachable the hook answers `deny`. It never fails open.
