# Agent sandbox

Switchyard layers three controls around an agent. The PreToolUse hook (`yard hook check`) decides
what may run. The OS sandbox bounds what an allowed command can reach, which covers scripts the
agent writes and then runs. Permission deny rules cover the file tools, which run outside the
sandbox.

`claude_settings(.., paths, sandbox)` emits a `sandbox` block unless `sandbox` is false. That
parameter is the single escape hatch and is independent of the policy profile. Keys are checked
against the Claude Code sandbox docs (sandbox-setup, sandbox-reference, sandbox-troubleshooting,
settings-reference).

## What the generated settings do

| Key | Value | Why |
| --- | --- | --- |
| `enabled`, `failIfUnavailable` | true | A session never silently runs unsandboxed. |
| `allowUnsandboxedCommands` | false | No "retry outside the sandbox" escape. |
| `autoAllowBashIfSandboxed` | false | The hook stays in charge of approval. |
| `excludedCommands` | `[]` | Excluded commands run with no limits. Never list `gh`, `terraform`, `git`, `docker` or any other command that can run arbitrary code. |
| `filesystem.denyRead` | credential paths, Core data dir, Core main socket, `.env` files, container sockets | Hidden from sandboxed commands. |
| `filesystem.allowRead` | this session's agent socket | Re-opens it if it lives under the hidden data dir. |
| `filesystem.allowWrite` | the shared `.git`'s `objects`, `refs`, `logs`, and the worktree's own directory in `worktrees` | A worktree commits into the main repository. See "Git". |
| `filesystem.denyWrite` | `.claude`, `.codex`, `.switchyard`, `~/.claude`, `~/.codex`, and the git places listed under "Git" | Hooks and configuration run code outside the sandbox later. |
| `network.allowedDomains` | the profile allowlist plus `*.amazonaws.com` | Unknown hosts prompt by default. |
| `network.strictAllowlist` | always true | Unknown hosts are refused, so Claude's own "Allow host in the sandbox?" box never offers a way around Switchyard's record. Approving a host in Switchyard opens exactly that host (restart with the conversation). |

Not covered by `allowWrite`: `packed-refs` (written by `git gc`, `git branch -d`). Those commands
fail in the sandbox; run them yourself.

`permissions.deny` repeats the Read rules for the credential paths and Core's data directory and
socket, because Read, Edit and Write run outside the sandbox.

## Unix sockets

Core gets a separate restricted socket per session (credentials and hook methods only). Its path is
passed in as `SandboxPaths::agent_socket`; keep it outside the data directory if you can.

- **macOS:** `network.allowUnixSockets` lists exactly that path.
- **Linux and WSL2:** the seccomp filter blocks `socket(AF_UNIX)`, and `allowUnixSockets` is
  macOS-only. The block therefore sets `allowAllUnixSockets: true`, and the sockets that matter are
  hidden with `denyRead`: Core's main socket and data dir, `/var/run/docker.sock`,
  `/run/docker.sock`, `~/.docker/run/docker.sock`, `/run/podman/podman.sock`, Colima and Rancher
  Desktop sockets, `SSH_AUTH_SOCK`, and the folder with the sockets of all agents except the session's own one, also
  when the owner opened the home folder. Not hidden: sockets at other paths, which Switchyard cannot know.
  Hiding relies on bubblewrap masking denied paths; the owner has not confirmed it on a Linux host
  (see "What has been observed") and needs a live check (connect to the main socket from a sandboxed command, expect failure).
- **Codex on Linux:** its own filter refuses `socket(AF_UNIX)` for every command (EPERM, local
  and remote, seen with 0.163.0), whatever the profile lists, so a Codex command reaches no
  socket at all: not the other agents' sockets, and not its own. The cost is that Switchyard's git
  and AWS logins do not work for its commands (`creds.git`, `creds.aws` need the agent's socket);
  the owner pushes and pulls outside Codex. The hooks run outside the sandbox and are not
  affected. Opening the sockets again (`dangerously_allow_all_unix_sockets`) would give every
  command every socket it can see, and a command that can write in the folder with the sockets
  could replace the agent's own, so it is not done. Core's and the Runner's check of who connects
  (`docs/api.md`) is what keeps one agent from speaking for another.

## TLS for Go tools on macOS (`gh`, `terraform`)

Go programs verify certificates through macOS's `trustd`, which the sandbox blocks by default.
Two fixes exist; the choice is `enableWeakerNetworkIsolation: true` on macOS only.

- `excludedCommands: ["gh *", "terraform *"]` removes the sandbox for those commands. Both can run
  arbitrary code (`gh alias set --shell`, extensions, terraform `local-exec` and external
  providers), so this would hand the agent an unsandboxed shell. Rejected.
- `enableWeakerNetworkIsolation` keeps the sandbox but opens the `trustd` service. The cost is a
  possible side channel for data leaving through that service. Accepted.

## Linux prerequisites (packages)

```bash
sudo apt-get install bubblewrap socat
```

Ubuntu 24.04 and later restrict unprivileged user namespaces with AppArmor
(`sysctl kernel.apparmor_restrict_unprivileged_userns` returns 1), which stops bubblewrap
(`setting up uid map: Permission denied`). With `failIfUnavailable` the session then refuses to
start, so the package should ship this profile:

```bash
sudo tee /etc/apparmor.d/bwrap > /dev/null <<'EOT'
abi <abi/4.0>,
include <tunables/global>

profile bwrap /usr/bin/bwrap flags=(unconfined) {
  userns,
  include if exists <local/bwrap>
}
EOT
sudo systemctl reload apparmor
```

The fallback is `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0`, which lifts the
restriction for every program until reboot. Debian does not restrict user namespaces by default.
Check with `/sandbox` in Claude Code, or `/status` ("Sandbox not running").

## Codex

The generated profile reaches the same bar with Codex's own filesystem table: credential paths,
Core's data dir and main socket, and container sockets are `deny`. The agent socket is
only in `network.unix_sockets`, never a `write` entry: on Linux Codex takes every `write` entry for a
folder and does not start when one is a file. It therefore has to lie outside the data directory,
which is `deny`. The git places (see "Git") are `write` and `read`.

On Linux Codex mounts something over every entry. A mount on a link (`~/.ssh` that leads into a
dotfiles folder), a second one on the same file (`/bin/pass` and `/usr/bin/pass`,
`/var/run/docker.sock` and `/run/docker.sock`) or one inside a closed folder fails, and then no
command starts. So the profile names every place by its real path, once, and leaves out what lies in
a closed folder (`mountable_places`). Closing the real path closes every link to it.

Codex on Linux runs without its shell snapshot (`features.shell_snapshot = false`). The snapshot lies in the session's private Codex home, which the sandbox closes; with `sh` (dash) as login shell every command then ended with exit code 2 and no output. Codex takes the shell from the user's account, not from `$SHELL`. What the owner misses by it: aliases, shell functions, and variables or options that only an interactive shell's file sets (`~/.bashrc`, `~/.zshrc`) are not there in Codex's commands. They were not there before either, because the closed snapshot could not be read. Codex starts a login shell for its commands, so what the login files set still counts.

Known limit there: in a folder the agent may write, Codex puts a file where an absent closed place would begin. Two such places with the same missing parent cannot both be mounted, and Codex does not start. This happens when `XDG_RUNTIME_DIR` is set to a folder below `/tmp`; systemd's `/run/user/<uid>` is not affected.

From the owner's own `~/.codex/config.toml` the profile takes four values by name, so that an agent
starts as the owner is used to: `tui.theme`, `tui.status_line`, `model` and
`model_reasoning_effort`. None of them changes the provider, the sandbox or an approval (Codex
0.163.0). Left out: themes that Codex does not ship (it would read a file), the status line items
`git-branch`, `pull-request-number` and `branch-changes` (they run `git` or `gh` outside the
sandbox), and the model when the file names another provider or a `profile`. A file that is missing,
broken or larger than 1 MiB changes nothing. An agent on another computer takes over nothing: it
starts with Codex's defaults there.

## Git

`git_places` (`crates/policies/src/gitplaces.rs`) is the one list of what a sandboxed command may
write of a repository. Both generated configurations use it. Git finds its settings and hooks
through small files that say where the repository is, so those files are read-only like the hooks
and the configuration themselves.

| Workspace | Writable in the repository | Read-only |
| --- | --- | --- |
| Its own worktree | the shared `.git`'s `objects`, `refs`, `logs`; this worktree's own directory in `worktrees` | the `.git` file; the shared `hooks`, `config`, `config.worktree`, `modules`; `commondir`, `gitdir` and `config.worktree` in the worktree's own directory. Other worktrees are not writable. |
| A repository (existing or scratch) | everything in `.git` that is not listed on the right | `hooks`, `config`, `config.worktree`, `modules`, `commondir`, `worktrees` |
| A folder without a repository of its own, also a folder inside a repository | nothing | `.git`, which can be neither made nor changed |

- A repository outside the workspace is opened only when its own `worktrees/<name>/gitdir` names the
  workspace, and it is the repository recorded when the session was made. This is checked at every
  launch and resume. If it does not hold, the repository stays closed and `known_gaps` says so.
- **Linux:** both sandboxes protect an absent file by mounting something unreadable in its place,
  and with that in the place of `commondir` no git command works. So before an agent starts, Core
  puts a `commondir` that names the repository's own `.git` (`./`) and an empty `worktrees`
  directory there, and an empty `config.worktree` when the repository uses
  `extensions.worktreeConfig`. Git, libgit2, gitoxide, JGit and dulwich read such a repository as
  before. One visible difference: `git rev-parse --git-common-dir` prints an absolute path.
  `commondir` is removed when the last agent in the repository ends. If Core stopped before it could
  do that, it does so at its next start: only a file with exactly the content Core writes, only in a
  recorded main checkout, and only when no agent process runs there. If that cannot be told, the
  file stays.
- `worktrees` and `config.worktree` stay, also when they are empty. Core does not record that it made
  them, so it cannot prove that they are not the owner's. Git ignores an empty one of either, and
  the owner's own git may start to use them at any moment. Git itself removes an empty `worktrees`
  when it removes the last worktree.
- A `commondir` that leads elsewhere is replaced in a scratch repository. In the owner's repository
  it is left alone, made read-only and named in `known_gaps`.
- **Codex** keeps a repository's own `.git` read-only by itself; on Linux a commit from the sandbox
  in a main checkout is therefore refused, while one in a linked worktree works. On Linux its
  profile leaves out absent files inside that read-only `.git`: Codex cannot mount over them, and
  then starts no command.
- An agent cannot run `git worktree add`, or `git init` in a folder without a repository. Core makes
  worktrees outside the sandbox.
- Still writable: `info/attributes`, `objects/info/alternates` and `HEAD` in a repository's own
  `.git`. They choose drivers, objects and a branch, but cannot define a program to run; that takes
  the configuration, which is read-only. Submodule repositories inside a linked worktree's own
  directory, and nested repositories in the workspace, keep their own hooks and configuration
  writable.
- Remote hosts: the same. The Runner records the layout there, judges it at every launch and gives it
  back; after a lost connection it does so when the host is connected again.
- Tests: `crates/core/tests/git_sandbox.rs` runs real git in a macOS sandbox made from the generated
  lists; with `--ignored` also in Claude's sandbox runtime and in `codex sandbox`.

## Known gaps

- Claude on macOS: Apple's `curl` rejects some sites with "unable to get local issuer certificate"
  (seen with `example.com`; `github.com` and `gnu.org` work). Reproduced with Claude 2.1.354 and a
  bare sandbox without any Switchyard setting, so approving the site does not help.
- Hooks, local MCP servers and Claude's file tools run outside the sandbox; the hook and the deny
  rules cover them.
- A command that writes a script inside the workspace and the agent later asks to run it is
  sandboxed when it runs, but code in the workspace that the user runs themselves is not.
- Git writes in a worktree can move local refs (for example `refs/heads/main`); pushes are still
  decided by the hook.
- Case: guarded names (`.git`, `.claude`, `.aws`, ...) are compared lowercased and Unicode-aware
  by the hook, and an existing ancestor is resolved to its real path first (unit tests). Claude's
  `permissions.deny` patterns ignore letter case: checked live with 2.1.353, where `Read(**/.env)`
  also refused `.ENV`.

## Secret tools, sockets and terminals (configured)

- `denyRead` / Codex `deny`: `security`, `pbpaste`, `op`, `pass`, `bw` and friends (macOS), and
  `secret-tool`, `kwallet-query`, `xclip`, `wl-paste` and friends (Linux); the session bus,
  keyring, gnupg and ssh-agent sockets under the real `XDG_RUNTIME_DIR`; `SSH_AUTH_SOCK`;
  `/Library/Keychains`; the owner's tmux socket directories (`/tmp/tmux-UID`,
  `/private/tmp/tmux-UID`, `$TMUX_TMPDIR/tmux-UID`): whoever reaches such a socket can type into a
  shell outside the sandbox. Switchyard itself does not use tmux.
- Terminals: what an agent prints reaches the terminal that shows it, outside the sandbox. KDE's
  Konsole part lets printed text replace the clipboard, as Konsole itself does; Switchyard does not
  change that.

## What has been observed, and what is only configured

Observed live by the owner: Claude Code's sandbox on macOS, before the secret-tool, socket and
tmux entries were added. Nothing from this round has been run by the owner.

Observed by the agent that wrote this (one machine, macOS, local tests):
- `codex sandbox` hides bait files and Unix sockets under `/private/tmp`, including
  `.AWS/CREDENTIALS` in another case, and keeps the session's agent socket reachable. Without the
  `network.unix_sockets` table every socket stayed open.
- `/usr/bin/security` can be started inside both sandboxes despite the `denyRead` / `deny` entry
  (neither filters which programs run), but it finds nothing: with the generated settings
  `security find-generic-password` exits 44 (not found), and 0 outside the sandbox. What protects
  the login keychain is hiding `~/Library/Keychains`; denying only the tool left its items
  visible. A keychain file kept elsewhere is not hidden.
- A seatbelt profile cannot be applied around `codex sandbox`: `sandbox_apply: Operation not
  permitted`.
- `sandbox_live` (run on 2026-12-22 with `sandbox-runtime` 0.0.84 on macOS and in a
  `node:24-bookworm` container, and with `codex sandbox` on macOS; all three tests pass): bait
  credentials, Core's data and socket, the ssh-agent and tmux sockets are out of reach and the
  session's agent socket stays reachable. In the container also the session bus, the keyring
  directory, `secret-tool` and the Docker socket. These tests hand the generated file and socket
  rules to the runtime directly, not through Claude Code.

Not run by anyone: Claude's Linux sandbox on a real desktop, whether
a sandboxed script on Linux can add a skill in a subfolder, and the `[xX]` permission patterns.

## Codex on macOS: keychain tools (evidence)

From the 0.163.0 binary's embedded seatbelt profile: `(deny default)` is followed by
`(allow process-exec)` and `(allow process-fork)` with no path filter, and `com.apple.SecurityServer`
is in the `mach-lookup` allowlist (it is needed for TLS). The permission-profile TOML only offers
filesystem entries, network and Unix sockets; it cannot narrow process execution or Mach
services. A filesystem `deny` of the binary (literal, glob or its directory) did not stop
`/usr/bin/security` from running, but it finds no item because `~/Library/Keychains` is denied
(`sandbox_live`). An outer seatbelt profile cannot be put around Codex because
macOS refuses to apply a second one. The one design left is to run Codex with its own sandbox off
inside an outer profile that Switchyard generates (as Claude's `srt` does); that moves every
filesystem and network rule out of Codex and still leaves in-process Security framework calls, so it
was not built. `known_gaps(agent, platform)` in the policies API returns the text to show when a
session starts.

## What actually stops a script from pushing to main

Short answer: today, only the host. The hook judges the command line it is shown. A script the
agent runs (`sh build.sh`, `python tool.py`, `make`) can call `git push origin HEAD:main`, or
`curl` the GitHub API, and the hook never sees that inner command. Inside the sandbox the network is
scoped by host (`github.com` is allowed, so it passes) and by nothing finer: no repository, no
branch. The credentials come from the git credential helper (the keychain helper on macOS, a
stored token on Linux), which the sandbox does not hide from git; only direct reads of the token
files are denied. So with the agent's normal git credentials, a script can push to a protected branch.

Exact push forms the hook allows without asking (everything else asks and says why): plain
`git push [known harmless flags] [origin] [<own-branch>]` from the workspace's own checkout, with the
origin URL Core recorded (`Context.origin_url`), a statically known non-protected destination, no
environment assignment or export before it, no `-c`, `--git-dir`, `--work-tree` or `-C` outside the
checkout, and no repository config that rewrites URLs or refspecs. The owner's own git config
(includes, `includeIf`, continuation lines, `insteadOf`) is read properly and does not cause asks;
only the repository's agent-writable config does. Forced pushes, push options, other remotes, URLs,
`ext::`, `rebase --exec`, `bisect run`, `--upload-pack`, `submodule`, and fetches from anywhere but
origin also ask.

What would actually stop it, none of which Switchyard can do from the hook:
- Server-side branch protection on `main` (and other protected branches). This is the real guard.
- A repository-scoped, short-lived token or a deploy key for the agent identity, without write
  access to protected branches, handed out by a Switchyard credential helper instead of the
  owner's keychain login.
- Removing the owner's own git credentials from the agent's reach (credential helper outside the
  sandbox, per-session helper with a branch-scoped token).
- A pre-push hook installed by the owner outside the workspace (`core.hooksPath` set by Core, not
  writable by the sandbox) that refuses protected branches. Not built.

## Network hosts that are open

The sandbox allows only `profile.network_allowlist` plus, for a profile with AWS credential
bindings, `sts.amazonaws.com`, `iam.amazonaws.com` and `*.<region>.amazonaws.com` for each region in
`profile.aws_regions`. Bindings carry no region, so the regions come from the profile; with none, only
the two global endpoints open and regional AWS calls fail until regions are listed (the safe default).
`*.amazonaws.com` is never opened: it covers every account's S3 buckets, API Gateway and EC2 hosts.

Open by default (the balanced profile): `github.com`, `api.github.com`, `raw.githubusercontent.com`,
`objects.githubusercontent.com` (not `*.githubusercontent.com`, which includes gist and user-uploaded
content), the npm, PyPI, crates.io and Go proxy hosts. These stay open and are exfiltration channels
by nature: a script can put data in a GitHub API call with the agent's credentials, in a package-
registry URL path, or in a request to a regional AWS host it has bindings for. Host scope is all the
sandbox can enforce.

## Another repository inside the workspace

Git picks the nearest directory that has `.git`, or that itself holds `HEAD`, `objects` and `refs`
(a bare repository). The hook treats such a directory as a different repository, guards its files like
`.git`, and allows a push only when git's directory belongs to the workspace's own checkout. A push
also asks if an earlier command in the same line could have created, cloned, copied, linked or
unpacked a repository (`git init/clone/worktree/submodule`, `cp`, `mv`, `ln`, `tar`, `curl`...) and
git would run anywhere but the workspace root. A script can still do any of this out of sight.

## Pinned Claude settings (and what cannot be pinned)

`--settings` outranks a repository's `.claude/settings*.json` for single values and ranks below
managed settings; lists and objects merge across files (official docs). The generated file pins:
`disableAllHooks: false` (live: a repository's `true` switched our hook off until pinned),
`defaultMode: auto`, `disableBypassPermissionsMode`, `enableAllProjectMcpServers`,
`sandbox.enabled/failIfUnavailable/allowUnsandboxedCommands/autoAllowBashIfSandboxed/
enableWeakerNestedSandbox`, and `statusLine`, `fileSuggestion`, `otelHeadersHelper` set to a no-op
command (they run a command from any file). When the owner's own user settings have a `statusLine`,
that value is pinned instead, read at every launch.

Claude sessions start in auto mode, and the owner can switch with Shift+Tab. Live (Claude 2.1.357,
macOS): in auto mode a PreToolUse `ask` still shows the dialog and fires `PermissionRequest`, so
Switchyard's approvals keep working. Claude's own questions may be answered by its classifier instead
of the owner. Plan-first sessions still start in plan mode.

The owner's own status line runs outside the sandbox, as in their terminal, and in the agent's current
folder. When agents work on untrusted code, it should not run git or programs from the current folder.
A project cannot supply or change the `statusLine` command.

Cannot be pinned (`UNPINNABLE_CLAUDE_KEYS`): `hooks` (a repository's hooks run too), `permissions.allow`
and `additionalDirectories`, `sandbox.excludedCommands`, `sandbox.network.allowedDomains` and
`allowUnixSockets`, `sandbox.filesystem.allowRead/allowWrite`, `enabledMcpjsonServers`, `enabledPlugins`,
`extraKnownMarketplaces`, `env`; `apiKeyHelper`, `awsAuthRefresh` and `awsCredentialExport` run a command
from any file but a no-op would break the owner's login; `sandbox.network.strictAllowlist` is read only
from user or managed settings, so `--settings` may not set it. The docs say project `allow` rules wait
for workspace trust while `deny` and `ask` apply at once; an untrusted folder in a test may therefore
hide a weakness that a trusted one has (unproven for the sandbox keys).

## Dotfiles links in `~/.claude` and `~/.codex`

The sandbox rules name `~/.claude` and `~/.codex`, but a sandbox and the file tools see the real path. When the owner keeps these in a
dotfiles repository and links them, the lexical name protects nothing. At every launch and resume
(and at every hook check) the two directories are resolved on the computer the agent runs on (by the Runner on a remote host) if they are links, and so are
their guarded sub-folders (`hooks`, `skills`, `agents`, `commands`, `plugins`; Codex: `skills`,
`prompts`, `rules`, `hooks`) and the entries inside those that are links, one level (`policies::protected_link_targets`). Each real
target is added next to `~/.claude` to Claude's `sandbox.filesystem.denyWrite`, written as `"<real>" = "read"` in
Codex's profile, and the hook guardrail treats it like the lexical location, for file tools and
shell commands. Only the targets are protected, never the rest of the repository. A target that holds
the workspace is left out (it would deny the workspace), but the existing settings files and guarded folders inside a linked directory stay denied one by one; a link that leads nowhere is ignored.
Tested with temporary homes only; not run against a live sandbox.

## Extra directories from the owner's own Claude settings

`permissions.additionalDirectories` in `~/.claude/settings.json` (and `settings.local.json`, and the
workspace's `.claude/settings*.json`) makes a folder a working directory in every session, which
`blockWritesOutsideWorkingDirectories` then no longer covers, and it cannot be unset from `--settings`
(it is a list). Core passes those folders in `SandboxPaths::with_extra_dirs`. Also read, because they
grant the same thing: `permissions.allow` entries like `Edit(<dir>/**)` or `Write(<dir>/**)` and
`sandbox.filesystem.allowWrite`. Each folder is added to `sandbox.filesystem.denyWrite` and to
`permissions.deny` as `Edit(//<dir>/**)` (that rule covers Write and MultiEdit), unless it contains the
workspace or the profile's `files_outside_workspace` mode is `allow`. Reading stays possible: only writes
are denied. Codex does not read Claude's settings, so nothing is generated for it.

Write, Edit, MultiEdit and NotebookEdit outside the workspace raise an approval that can only open the
whole folder (`only_whole_folder`): Claude refuses the one file whatever is answered
(`blockWritesOutsideWorkingDirectories`). The same holds for every shell command of Claude and Codex,
also while a folder is open: the hook could allow the one file, but the sandbox around the command
still refuses the write. See "Folders the owner opened for a session".

## Skills, plugins and the rest of the repository-settings family

`disableSkillShellExecution: true` is pinned. Live (Claude 2.1.354): a repository skill with
`allowed-tools: Bash` and an inline !`command` ran that command as the skill loaded, with no
PreToolUse hook and outside the working folder; with the pin it is refused ("shell command execution
disabled by policy"). The pin also turns off inline shell in the owner's own skills during Switchyard
sessions; `known_gaps` says so in plain words. Hooks written in skill and agent frontmatter, and in
plugins, are the same family: they run commands without the sandbox, and are gated only by the
project consent the workspace layer asks for before a repository's `.claude` configuration is used.

Also pinned (single values): `defaultShell: bash`, `sandbox.network.allowLocalBinding: false`, and on
macOS `allowAllUnixSockets: false`. Remaining after checking the official settings index (all "any
file", so a repository can set them, and none can be pinned from `--settings` because they are lists,
objects, or would break the owner's setup): `hooks`, `enabledPlugins`, `extraKnownMarketplaces`,
`env`, `permissions.allow`, `permissions.additionalDirectories`, `sandbox.excludedCommands`,
`sandbox.network.allowedDomains`, `sandbox.filesystem.allowRead/allowWrite`, `sandbox.ignoreViolations`,
`sandbox.network.httpProxyPort/socksProxyPort`, `agent`, `worktree.symlinkDirectories`, and the helpers
`apiKeyHelper`, `awsAuthRefresh`, `awsCredentialExport`, `gcpAuthRefresh`. User-or-managed-only keys
(`customHeadersHelper`, `processWrapper`, `pluginConfigs`, `sshHostCommands`, `sandbox.ripgrep`, `autoMode`)
are not read from a repository file.

**No new skills while a session runs.** Claude loads new and changed skills, agents and commands
from a running session, and hooks in their frontmatter run outside the sandbox, while consent is
only asked at the start. So the agent may not write below `.claude/skills`, `.claude/agents` or
`.claude/commands` at any depth: the policy check blocks it (owner approval does not lift it), and
`Edit(**/.claude/...)` deny rules cover the file tools and, on macOS, the Bash sandbox. Live
(Claude 2.1.354, macOS): a script and the Write tool were both refused, in the workspace root and in
a subfolder. **Linux: not verified.** Its sandbox may not honour patterns, so a script there might
still create a `.claude` folder in a subfolder; the workspace root is denied by path.

A skill folder with `.claude-plugin` is a plugin with its own hooks and servers. It counts as
unreviewable: run without the project's settings, or discard.

## Folders the owner opened for a session

**`/` opens everything.** When the owner opens the whole computer ("Allow all folders" in the new agent forms sends it), the generated files carry no path denial at all, and the hook refuses no path: not in the workspace, and not in Switchyard's own data. Such an agent can approve its own requests. The exceptions below are for every other folder.

`SandboxPaths::with_opened_folders` takes the folders of `Session.extra_folders` (not `extra_dirs`, which are folders to protect). An opened folder is writable with everything in it. The lists above that protect places (logins, `~/.claude`, `~/.codex`, link targets, the owner's other folders) leave out what lies in an opened folder; the session's own workspace and Switchyard's own places (`with_own_places`, from `Engine::own_places`) stay closed also there. Core builds the list at every launch and resume from folders that still resolve to themselves.

**An agent can change git hooks and git settings in an opened folder, and your own git then runs them, outside any sandbox.** Core's own git calls do not: they use the hardened view.

Git data outside the folder: a linked worktree gets its repository's `objects`, `refs`, `logs` and its own `worktrees/<name>` directory, a submodule its git directory. Only when that side names this folder in turn and is the one recorded when the folder was opened; else nothing outside opens and `known_gaps` says so.

- **Claude:** `allowWrite` gets the folder and the git data outside it. `denyWrite` beats `allowWrite`, so an entry of `denyWrite` that holds an opened folder is replaced by its other children, as they are at the launch. In `denyRead` it stays and the folder is added to `allowRead`. A `permissions.deny` rule for such a place is left out, and the hook decides there. `--add-dir` / `additionalDirectories` is **not** used: besides file access it makes Claude load that folder's `.claude/skills`, `commands` and `agents` (with live reload) and the `enabledPlugins` and `extraKnownMarketplaces` of its settings (docs: "Additional directories grant file access, not configuration"), which would run code from a repository the owner never reviewed. No allow rule is written to the settings either: a static rule would skip the re-check on every call (a folder that became a link, the plan gate). The sandbox keys are the documented ones and the tests read the generated file.
- **Claude's file tools: what changes for a session with an opened folder.** With `blockWritesOutsideWorkingDirectories` Claude refuses Write, Edit, MultiEdit and NotebookEdit outside the workspace whatever the hook answers, `allow` included, and shows no dialog. The lock has no exception for one folder that would open all of it: listed as a working directory, a folder keeps its `.claude` and `.mcp.json` closed to the shell and its settings files to every tool (Claude Code 2.1.355). So the lock is **left out while a session has an opened folder**, and is back at the next launch without one. In such a session only the PreToolUse hook stands between the file tools and the rest of the disk (Claude's sandbox covers shell commands, not these tools). It refuses or asks for every place that is not open, and `onFailure: "block"` refuses when it is missing, does not answer in time, or Core is gone. Shell commands stay in the sandbox as before.
- **Remote Control (Claude).** The CLI itself, not a command, talks to claude.ai, so the sandbox's network rules do not apply to it, and nothing in the generated settings or the agent's environment switches it off. A message from claude.ai reaches the same Claude process: the same PreToolUse and PermissionRequest hooks, deny rules, plan gate and `permissions` pins apply, and Core's decisions come from hook events and its own state, never from where the input was typed. Claude's own dialog (above) can then be answered from claude.ai as well as in the terminal, by the same owner. An agent cannot change it: the setting lives in the owner's `~/.claude.json` (hidden and not writable for it), `sessions.create` and `settings.save` are not served on an agent's socket, and a nested `claude` is asked about.
- **Claude's own questions.** Claude asks before it writes what it calls protected (`.git`, `.vscode`, `.idea`, `.husky`, `.claude`, `.mcp.json`, `.bashrc`, ...), even when the PreToolUse hook says `allow`. The `PermissionRequest` hook (`yard hook permission`) otherwise waits for the owner; Core answers it with yes at once when `hook.check` has just allowed this very call and everything it writes really lies in an opened folder and not in the workspace or one of Switchyard's own places. That yes counts for one call. When Core does not answer, the call is denied. A call whose places cannot all be told, such as `cp` from the workspace, keeps the question.
- **Codex:** `"<folder>" = "write"`, and the same for the git data outside it, before the `:workspace_roots` sub-table. Codex keeps `.git`, `.codex` and `.agents` of every writable folder read-only unless they are named, so each opened folder has a `write` entry for them as well (not where one is a link: that would open the place it leads to). A `deny` or `read` entry that holds an opened folder is replaced by its other children. No `[projects]` trust entry is written, so Codex loads no `.codex` configuration from there. While the plan is not approved the read-only profile carries no opened folder.
- **A folder above Switchyard's own places** (the home folder) opens without them. Claude's sandbox and Codex on macOS also refuse to rename the folders that hold a closed place. Codex on Linux does not: after a rename the next command would find the place under a name that its profile does not close (seen with 0.163.0). So the Codex profile lists every folder between the opened one and an own place as `write`: on Linux each is then a mount, which cannot be renamed, and everything in it stays as open as before.
- **Codex on Linux** cannot mount anything inside a closed folder, and then starts no command. A `deny` inside a denied folder is therefore left out there; for a link that leads out of it, the place it leads to is closed (`mountable_places`). For an absent denied place it puts a file where the place would begin, so nobody can make that folder and two commands at a time stop each other: in an opened folder such an entry is left out too, except for Switchyard's own places. The Runner's folder (`~/.local/state/switchyard-runner`) is missing on a computer that was never a host; there such a file can stay behind, and an agent whose profile closes the sockets below it was seen not to start ("Not a directory"). So the folder is made (0700) before a Codex profile when an opened folder holds it, and also in the place of an empty file of this user at exactly that path; nothing else is replaced. If it cannot be made, the opened folder stays closed and `known_gaps` says so.
- **Codex's own question** before commands it calls dangerous (`rm -rf ...`) stays, also in an opened folder. The owner answers it in the terminal: Core does not answer that hook by itself, because the same yes would let a command run without the sandbox.
