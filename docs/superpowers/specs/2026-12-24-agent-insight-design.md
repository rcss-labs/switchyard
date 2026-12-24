# 0.1.15: what an agent has, sees and leaves behind

Chosen by the owner on 2026-12-24 from the page "Switchyard: tools for engineers": numbers 63, 65, 67, 68, 47 and 52. For Mac, GNOME and KDE.

Six instruments for the owner. **None of them checks, limits, approves or holds back anything an agent does**; they show, and a button does what it says on the owner's click. Each is one capability, so each can ship and be hidden on its own: `branches`, `files_seen`, `toolbox`, `running`, `bundles`, `account`.

Facts are marked **(documented)** (man pages, `git-scm.com/docs`, `docs.aws.amazon.com`, `docs.docker.com`, `code.claude.com/docs`), **(seen here)** for the code of Switchyard 0.1.14 and for tests on this computer (macOS, arm64, not as root, in a throwaway folder), **(assumed)** for what must be tested first.

## Common: the agent's environment

52 and 67 ask "what does the agent get". One building block answers both: `crates/core/src/engine/agent_env.rs` (new) makes the environment exactly as a start does (`crates/workspace/src/launch.rs` `build`, the `PATH` of "Finding the agent programs", the credentials of `creds.rs`, `AWS_CONFIG_FILE` of the session) and runs a question in it, in the agent's folder. On a host the Runner does the same (`Op::Ask`, below).

- A question is a fixed program with fixed arguments from a list in the code (`aws`, `kubectl`, `gh`, `git`, `docker`, and `NAME --version` for tools). 5 seconds each (sts 10), at most 4 at a time, output read up to 64 KB.
- **Values stay inside.** The environment goes to the question's process, as it goes to the agent. Core keeps and sends only what the parsers take out: names of variables, versions, account numbers, names of roles, contexts and logins. The raw output is dropped; it is in no log, file, notice or answer. A parser takes named fields and nothing else, so a tool that prints a token does not get it through.
- The environment is what an agent *starts* with. A command of the agent may choose another profile or context later; the screens say so once.

## 63. Branches of all agents at a glance

### Facts

- Core already reads every worktree without changing it: branch, changed and untracked files, commits on no remote, an unfinished rebase or merge (seen here: `crates/workspace/src/copies.rs` `copy_facts`, `changes`; `git --no-optional-locks` leaves the index as it is). It already compares agents of one repository every round (`crates/core/src/engine/collisions.rs` `read_worktrees`) and knows the pushed branch and the pull request (`Op::PushedBranch`, `pulls.rs`).
- `git rev-list --left-right --count A...B` gives ahead and behind (documented). The remote's state is what the last fetch saw; its time is the change time of `FETCH_HEAD`, found with `git rev-parse --git-path FETCH_HEAD` (documented).

### Behaviour

- **Branches** in the sidebar and in Cmd-K: one row for an agent with a folder, grouped by repository.
- A row: agent and its state; branch (or "no branch, at 3f2a91c"); against the base (the repository's default branch as the last fetch saw it): "4 ahead, 12 behind"; against its own remote branch: "2 not pushed" or "not pushed at all"; "3 changed, 1 new" for uncommitted work; an unfinished rebase or merge in words; the last commit's first line and age; the pull request with its state.
- Above each repository: "Remote as of the last fetch, 3 hours ago." Core never fetches. **Fetch** is a button for a repository; it runs `git fetch --prune` there on the click and reads again.
- Two agents on one branch, or a branch that another agent's pull request already merged, are said in the row. Sort by repository, then "needs you" (behind, not pushed, unfinished) first; a click on a heading sorts by it.
- A click opens the agent; "Copy branch name"; the pull request opens its panel.

### Contract

```
branches.list {} -> Branches
branches.fetch {repo, host?} -> Branches            (at once; the result as an event)
Branches  {repos: [{repo, host?, name, base?, fetched_at?, fetching?, error?, rows: BranchRow[]}], not_listed?: string[]}
BranchRow {session_id, branch?, head?, ahead?, behind?, unpushed?, has_remote, changed?, untracked?,
           in_progress?, last_commit?: {subject, at}, same_branch_as?: string[], merged_by?, pull?: {number, state, url}}
```

- Read when asked and then every 30 seconds while a client keeps asking; nothing is read while nobody looks. `branches_changed {}` at most once in 2 seconds.
- Numbers that cannot be told are left out and shown as "not known", never as 0. Texts are plain, 200 characters.
- Errors: -32005 a fetch already runs or the host is not connected; -32001 an unknown repository.

### Hosts, limits

Runner `Op::BranchFacts {path, base}` and `Op::Fetch {repo}`; an older Runner puts its host in `not_listed` ("update Switchyard on HOST"). 50 agents: one git call set a worktree, 8 at a time, 5 seconds each; a worktree that does not answer is "not known". Scratch folders have no base: only branch and changes.

**Tests** `crates/workspace/tests/branch_facts.rs`: `ahead_and_behind_against_the_fetched_base`, `a_branch_without_remote_is_not_pushed_at_all`, `a_detached_head_names_its_commit`, `looking_leaves_the_index_byte_identical`; `crates/core/tests/branches.rs`: `two_agents_on_one_branch_name_each_other`, `nothing_is_read_while_nobody_asks`, `fetch_runs_only_when_called`, `an_older_runner_is_not_listed`.

## 65. Which files it read, and which it never opened

### Facts

- Claude Code's hooks report every tool call with its input: `Read {file_path, offset?, limit?}`, `Edit`, `MultiEdit`, `Write`, `NotebookEdit`, `Grep`, `Glob`; a subagent's calls carry `agent_id` (documented: hooks). Core already takes the path out for the activity line and for circles (seen here: `progress.rs`, `circles.rs`).
- Codex changes files with `apply_patch`, which names its paths, and reads through shell commands (seen here: its hook events, field names only). **Reads of Codex are not known**, and neither is what any agent reads with `cat`, `rg` or a script.
- What changed on disk is known for every agent, whoever did it: `Op::ChangedLines`, `Op::FolderMark` (seen here).

### Behaviour

- A tab **Files** on the agent's page, with a search box and four lists:
  - **Read**: path, how often, "in part" when only ranges were read, first and last time, by which subagent.
  - **Changed** and **Created**: from the tool calls, joined with what git sees. A file that git sees changed and no tool call names is marked "changed by a command".
  - **Changed without reading**: changed through a tool before any read of it in this session.
  - **Never opened**, which needs a set to compare with. Three, chosen above the list: "files next to those it worked on" (tracked files of the folders it read or changed in; the default), "files you gave it" (attachments, bundles, and paths in its first message that exist), "the whole repository" (`git ls-files`, with the search box).
- The search box answers "did it open X?" for any path or part of one.
- For Codex the Read list is replaced by one sentence: "Codex reads through shell commands; Switchyard cannot see which files." Changed, Created and "changed by a command" work.
- One sentence under every list of Claude Code: "Reads through shell commands are not seen."
- A click opens the file in the owner's editor (as the pull request panel does); "Copy path". **Tell the agent** on a row of "Never opened" puts "Read PATH before you go on." into the message field; the owner sends it or not.

### Contract

```
sessions.files {id, against?: "near" | "given" | "all", query?} -> SeenFiles
SeenFiles {tool, reads_known, since?, read: SeenFile[], changed: SeenFile[], created: SeenFile[],
           unread_changed: string[], never: string[], never_total, more?: {read?, changed?, created?, never?}}
SeenFile  {path, times, partial?, first_at?, last_at?, workers?: string[], by_command?}
Session.files?  {read, changed}                    (counts, for the row)
```

- Kept in `<data>/sessions/<id>/files.json` (on a host by the Runner), written with `own_file.rs`, removed with the session. Paths only, relative to the folder; at most 5000, the oldest reads dropped first and `more` says so. Each list is sent up to 500, `never` up to 500 with `never_total`.
- A path outside the agent's folder is kept as it is, shown greyed under "outside the folder".
- Paths are plain text; one with control characters is shown escaped.

### Hosts, limits

The Runner already passes hook events on; an older Runner has no `files.json` there, so Core keeps the list itself from the events it gets (the default for all hosts; no new op but `Op::TrackedFiles {path, under}` for "never opened"). Search tools (`Grep`, `Glob`) do not count as opening. A session continued after 0.1.15 starts its list then; earlier reads are not known and the tab says since when it counts.

**Tests** `crates/core/tests/files_seen.rs`: `a_read_is_counted_with_its_worker`, `a_ranged_read_is_partial_until_a_whole_one`, `a_change_before_any_read_is_unread_changed`, `a_change_git_sees_and_no_tool_names_is_by_command`, `codex_says_reads_are_not_known`, `never_opened_near_lists_siblings_only`, `five_thousand_paths_drop_the_oldest_reads`, `the_list_survives_a_restart`.

## 67. What the agent sees: tools and versions

### Facts

- Core is started by launchd or systemd and asks the owner's shell once for the `PATH`; every agent gets that kept answer (seen here: `docs/api.md` "Finding the agent programs", `crates/runner/src/programs.rs`). So an agent can differ from the owner's terminal: the answer is old, the terminal's folder loads something (direnv, a version manager's file), or the host is another computer.
- Version managers decide by folder (documented for asdf, mise, nvm, pyenv, rbenv); so the question must run in the agent's folder.

### Behaviour

- A tab **Environment** on the agent's page (shared with 52, which is its first card).
- **Tools**: a table of name, where it is found, version, for the agent and for "your terminal" (the owner's shell asked now, as a login shell, in the same folder). A row that differs is marked: other version, other path, "the agent does not find it", "only the agent finds it".
- The list: `git`, `gh`, `node`, `npm`, `pnpm`, `yarn`, `python3`, `pip3`, `uv`, `cargo`, `rustc`, `go`, `java`, `mvn`, `gradle`, `ruby`, `docker`, `kubectl`, `helm`, `terraform`, `aws`, `gcloud`, `az`, `jq`, `rg`, `make`, the agent's own program, and names the owner adds in Settings (a name, no path, no arguments). A tool that is not found is listed only when it differs.
- The version is the first line of `NAME --version` (`go version`, `java -version`), cut at 100 characters. This runs the owner's own programs; it happens when the tab is opened or "Look again" is pressed, never by itself, and is kept for 10 minutes.
- **`PATH`**, entry by entry, both sides, the difference marked.
- **Variables**: the names the agent gets, sorted, each with where it comes from when Core knows ("from your shell", "from Switchyard", "credential NAME") and "differs from your terminal" or "only the agent has it". **Never a value**, not even cut or hashed; the comparison happens in Core's memory.
- **Use my terminal's PATH from now** appears when they differ: Core asks the shell again and keeps the new answer for later starts. A running agent keeps what it has; the screen says so.

### Contract

```
sessions.toolbox {id, refresh?} -> Toolbox          (at once with what is kept; `toolbox_changed {session_id}` when read)
Toolbox {state, read_at?, tools: [{name, agent?: Found, terminal?: Found, differs?}], path: {agent: string[], terminal: string[]},
         variables: [{name, source?, differs?, only_agent?}], notes?}
Found   {path, version?, problem?}
settings: toolbox_names: string[]                   (at most 50, [A-Za-z0-9._+-] only)
agents.refresh_path {host?} -> {}
```

- `state`: `reading`, `ready`, `not_known` (a host that is not connected, a Runner too old).
- -32602 for a name with a `/` or a space.

### Hosts, limits

`Op::Ask {session, kind}` on the Runner; "your terminal" on a host is a login shell there. An agent that ended shows the last answer with its time. A tool whose `--version` hangs is "no answer in 5 seconds". Shell functions and aliases of the owner are not tools and are not found on either side.

**Tests** `crates/core/tests/toolbox.rs` (stand-in programs in a temporary `PATH`): `a_tool_found_elsewhere_for_the_agent_differs`, `a_tool_the_agent_lacks_is_listed`, `versions_are_asked_in_the_agents_folder`, `a_hanging_tool_is_no_answer`, `no_value_of_a_variable_is_in_any_answer_log_or_file` (a marked value in the environment, then the data folder, the log and every answer are searched for it), `an_added_name_with_a_slash_is_refused`.

## 68. Ports and servers that agents left running

### Facts

- Every process an agent starts carries `SWITCHYARD_SESSION_ID` in its environment, and Core can read the environment of the owner's own processes without root on both systems; this is how it finds what to end with a session (seen here: `crates/proto/src/sweep.rs` `processes_of_session`, `marker_value`, `Identity` with the start time; `crates/workspace/src/copies.rs` `environment_of`, `folder_of`). The mark survives the agent: a server whose agent ended, and whose parent is now process 1, still has it.
- A process that cleared its environment, or that another service started (launchd, systemd, the Docker daemon), has no mark. Its folder is a second sign (`folder_of`).
- Listening sockets, without root, of the owner's own processes:
  - macOS: `proc_pidinfo(PROC_PIDLISTFDS)` and `proc_pidfdinfo(PROC_PIDFDSOCKETINFO)` of libproc, which `lsof` uses. Seen here: `lsof -nP -a -p PID -iTCP -sTCP:LISTEN -Fpcn` named the port of an own process, not as root. Assumed: the libproc calls give the same without starting a program; if not, `/usr/sbin/lsof` with `-F` is the fallback.
  - Linux: `/proc/net/tcp` and `tcp6` list listening sockets with inode and user; `/proc/PID/fd/*` of an own process names `socket:[inode]` (documented: proc(5)).
- Containers and their published ports are already read from Docker's local socket, with the relation to an agent's folder (seen here: `crates/core/src/engine/machine/docker`). Docker ends one with `POST /containers/{id}/stop` (documented). Until now Core only reads from Docker.
- `ProcId` (pid with start time) and `end(wait)` exist so that a signal never reaches another process that got the same pid (seen here: `crates/core/src/engine/procs.rs`).

### Behaviour

- A card **Left running** on the Machine screen, and a count on an agent's row ("2 servers").
- A row is one listening process: port and address ("127.0.0.1:5173", or "all addresses: reachable from the network", as a fact), program name, the chain of what started it ("npm > node"), since when, memory, and whose it is: the agent's name and state, "an agent that ended on DATE" or "an agent that was removed". Found by its folder only: "stands in the folder of AGENT" in grey.
- Processes of an agent that **ended** are listed even without a port ("3 processes of an agent that ended"), because nobody expects them.
- Containers with the relation `own_folder` are rows too, with their published ports.
- **Open** (`http://localhost:PORT` in the browser; on this computer only in 0.1.15; a host's row offers "Copy address", and a tunnel in 0.1.16). **Stop**.
- **Stop ends exactly the row.** For a process: the one process the owner clicked, identified by pid and start time and looked at again at that moment; TERM, and after 5 seconds the row offers "Stop by force" (KILL) if it is still there. Not its parent, not its children: the row says "2 processes below it will go on" when there are any, and they then appear as rows of their own if they stay. For a container: Docker's stop for that container id. Nothing is ever stopped by itself, on a schedule or when an agent ends.
- A row that is gone when clicked says "It already ended."
- Command lines are not shown or sent: they can hold secrets (as for containers today). The program's name and folder are.

### Contract

```
running.list {} -> Running
running.stop {id, force?} -> Running
Running {rows: RunningRow[], not_listed?: string[]}
RunningRow {id, host?, kind, name, chain?: string[], ports: [{port, address, open_to_network?}], folder?, since?,
            memory_bytes?, session_id?, session_name?, session_state?, ended_at?, by: "mark" | "folder" | "container",
            below?, can_force?, container?: {name, image}}
Session.running?   (count of rows with ports; left out when 0)
```

- `kind`: `process`, `container`. `id` holds host, pid and start time, or the container's id; Core finds the row again by it and refuses a pid whose start time changed (-32001 "It already ended.").
- Read every 10 seconds while a client asks, and once a minute otherwise for the count on the rows. TCP only.
- Errors: -32001 gone; -32005 the signal was refused by the system (another user's process), with the system's words; -32012 the host is not connected.
- `docs/api.md` "Containers" changes one sentence: Core changes a container only for `running.stop`, on the owner's click.

### Hosts, limits

`Op::Running` and `Op::StopRunning {pid, start, force}` on the Runner, which is Linux. Docker on a host is not read (as the Machine screen today); its containers are not listed, and the card says so. Not found: a process without the mark outside the agent's folder; ports of other users' processes (a root-owned proxy: the container row has the port); UDP and Unix sockets. An older Runner: its host in `not_listed`.

**Tests** `crates/core/tests/running.rs` (a stand-in server started with the mark in a temporary HOME): `a_listening_process_with_the_mark_is_a_row_with_its_port`, `it_stays_listed_after_its_agent_ended`, `a_process_in_the_folder_without_the_mark_is_by_folder`, `stop_ends_that_process_and_not_its_child`, `stop_refuses_a_pid_that_was_given_to_another_process`, `force_is_offered_only_after_the_first_stop`, `no_command_line_is_in_any_answer`, `a_container_row_is_stopped_through_docker` (stand-in socket). Both systems run them in CI; the macOS libproc assumption is the first thing the task tests.

## 47. Give the agent a log bundle

### Facts

- Attachments exist: files are copied into `.switchyard/attachments/` of the agent's folder, which git does not see; the first message or a paste names them; on a host they go through the link in pieces (seen here: `crates/core/src/engine/attach.rs`, `crates/runner/src/attachments.rs`, `Op::PutAttachment`, `crates/workspace/src/safeio.rs` for writing below a folder without following links).
- An archive is data from outside. Seen here, with hostile archives in a throwaway folder: the system's `tar` made a link `l -> /etc` from an archive, and `unzip` wrote entries named `../out.txt` and `/abs.txt` under changed names. So Core never calls `tar` or `unzip`; it reads archives itself and decides for every entry.
- Core has no archive code yet. New dependencies: `zip`, `tar`, `flate2` (assumed fit: all three are widely used and maintained; to be confirmed with the TypeSafe check of maintenance, security and supply chain before they are added, and pinned in `Cargo.lock`). No `xz`, `bzip2` or `zstd` in 0.1.15: each is one more dependency with C code.
- Jira gives an attachment's bytes with `GET /rest/api/3/attachment/content/{id}` (documented); the connector already knows a ticket's attachments (seen here: `crates/intake/src/jira.rs`).

### Behaviour

- Drop a `.zip`, `.tar`, `.tar.gz` or `.tgz` on a new agent's sheet or on a running agent, or press "Give its bundle" on a Jira ticket's attachment. A plain `.log` or `.gz` of one file goes the same way.
- Core unpacks it into `.switchyard/bundles/NAME/` of the agent's folder and writes `SUMMARY.md` there. The agent is told, as for attachments (the end of the first message, or a paste without Return): the folder, the number of files, the time span and the summary's path.
- The app shows the same summary in a card: folders with file counts and sizes (two levels), the time span of the logs, lines that say error and warning by file (the ten highest), the ten largest files, and **what was left out and why**.
- Progress while it unpacks ("1,240 of about 3,000 files"), with "Cancel", which removes what was written.
- "Remove" on a bundle deletes its folder. Bundles are counted in the agent's folder size; "Free the disk" treats `.switchyard` as before.

**Rules for every entry** (the archive is never trusted, its header sizes neither):

| What | Rule |
|---|---|
| Name | Split at `/` and `\`. An absolute name, a drive letter, a `..` part, an empty or `.` part: left out, counted as "would leave the folder". |
| Kind | Only regular files and folders. Symbolic and hard links, devices, pipes, sockets: left out, counted as "a link" or "not a file". |
| Writing | With `safeio.rs` below the opened bundle folder, never following a link, `create_new` only. Modes 0600 and 0700; never executable, no owner, no times from the archive. |
| Characters | Control characters become `_`; a part is cut at 200 bytes at a character border; names that differ only in case or Unicode form get "-2" (as attachments). Depth at most 32. |
| Size | Bytes are counted while written. One file 1 GB, the bundle 2 GB, 20,000 entries. At a limit the unpacking stops, keeps what is there, and says "stopped at 2 GB: 412 entries were not unpacked". |
| Inside | A `.gz` of one file is unpacked beside it (within the same limits). An archive inside an archive is kept as a file and listed as "an archive inside, not unpacked". |
| Disk | Before it starts: at least the archive's size and 1 GB free, else refused with the figures. |

- Why larger than attachments (25 MB a file, 200 MB an agent): a support bundle is often several hundred megabytes, and text compresses ten times and more. 2 GB and 20,000 entries bound the worst case of a bomb to a known cost.
- The archive itself may be 1 GB on this computer and is not kept. For a host it goes through the link up to 200 MB; above that the sheet says "Copy it to HOST and give its path there", and the Runner unpacks a path on its own computer.
- The summary reads at most the first and last 64 KB of a file for the time span, and counts error lines only in text files, at low disk priority (`with_low_disk_priority`), at most 60 seconds; then it says "counted in 1,900 of 3,000 files".
- Time is recognised in: ISO 8601, syslog ("Dec 24 09:14:02"), the common log format, epoch seconds and milliseconds at the start of a line. A level is a word `ERROR`, `FATAL`, `CRITICAL`, `WARN`, `WARNING` in any case, or a JSON field `level` or `severity`. Not recognised: said, not guessed.
- Nothing is searched for secrets; the card says once "The agent can read everything in this bundle."
- Names from the archive are plain text everywhere, also in `SUMMARY.md` (in code spans, backticks escaped).

### Contract

```
CreateSession.bundles?: string[]
bundles.add {session_id, path, on_host?: bool} -> Bundle            (at once; the rest as `bundle_changed {session_id, bundle}`)
bundles.from_ticket {session_id, item_id, attachment_id} -> Bundle
bundles.list {session_id} -> Bundle[]
bundles.cancel {session_id, id} / bundles.remove {session_id, id} -> Bundle[]
bundles.told {session_id, id} -> {type: Step[]}                     (the paste for a running agent)
Bundle {id, name, path, state, reason?, done?, total?, files, bytes, from?, to?, folders: [{path, files, bytes}],
        errors: [{path, errors, warnings}], largest: [{path, bytes}], left_out: [{reason, count, names: string[]}],
        stopped?: string, counted?: {done, total}, notes?}
```

- `state`: `unpacking`, `counting`, `ready`, `failed`, `cancelled`, `given_as_is` (with `reason`). `left_out.reason`: `leaves_folder`, `link`, `not_a_file`, `too_deep`, `over_limit`, `archive_inside`, `unreadable`. `names` at most 20, cut at 200.
- Errors: -32602 with `{path, reason}` (not a file, too large, not enough disk); -32005 the agent is over, has no folder yet, or its Runner is too old; -32012 not connected; -32011 the Jira connector.
- A start with `bundles` waits for the unpacking (the first message needs the paths); a bundle that fails does not stop the start: the agent starts without it and the notice says why.
- A damaged archive: what was read stays, `state: ready` with `stopped: "the archive is damaged after entry 812"`.
- **What Core cannot unpack is not refused**: a password, another format (`.7z`, `.tar.xz`, `.tar.zst`, `.bz2`), an archive damaged from the start. The file is given to the agent as it is, as an attachment, and the bundle is `state: given_as_is` with a `reason` for the card, in a sentence.

### Hosts, limits

The unpacking lives in `crates/workspace/src/bundle.rs`, so Core and the Runner share it; `Op::PutBundlePart`, `Op::UnpackBundle {session, path}`, `Op::Bundles`, `Op::RemoveBundle`. A password-protected zip is given as it is (below). Binary files are unpacked and not counted for errors.

**Tests** `crates/workspace/tests/bundle.rs` (archives built in the test): `an_entry_with_dot_dot_is_left_out_and_nothing_is_written_outside`, `an_absolute_name_is_left_out`, `a_backslash_path_is_treated_as_a_path`, `a_symbolic_link_and_what_goes_through_it_are_left_out`, `a_hard_link_and_a_device_are_left_out`, `a_bomb_stops_at_the_size_limit_whatever_its_header_says`, `too_many_entries_stop_at_the_count`, `names_that_differ_in_case_get_a_number`, `control_characters_in_a_name_are_replaced`, `nothing_unpacked_is_executable`, `a_gz_of_one_file_is_unpacked_and_an_inner_zip_is_not`, `a_damaged_archive_keeps_what_was_read`, `cancel_removes_what_was_written`, `the_time_span_is_found_in_four_formats`, `error_lines_are_counted_by_file`; `crates/core/tests/bundles.rs`: `a_new_agent_is_told_the_folder_and_the_summary`, `a_running_agent_gets_a_paste_without_return`, `a_failed_bundle_does_not_stop_the_start`, `a_host_bundle_goes_in_parts`.

## 52. See which account an agent works in

### Facts

- An agent gets the owner's own logins and, added to them, the credentials stored in Switchyard: AWS roles as profiles in a configuration file Core writes for the session, others as variables, `git:<host>` through a credential helper (seen here: `docs/api.md` "Credentials", `creds.rs`).
- `aws sts get-caller-identity` returns `Account`, `Arn` and `UserId`, needs no permission, costs nothing and is written to the account's CloudTrail like any call (documented). It is a network call and it uses the credentials: with a role of Switchyard it assumes that role once.
- `aws configure list` names the profile, the region and where each comes from, without a network call; it prints the last four characters of the keys, which the parser never takes (documented).
- `kubectl config view --minify -o json` gives the current context, its cluster and namespace from the file, without a network call (documented). The file is shared: an agent that switches the context switches it for every terminal that uses that file.
- `gh auth status` names the login per host; it asks GitHub and prints a masked token (documented). Assumed: `gh auth status --json hosts` exists in the installed version; else the login is parsed from the text, and the token line is never taken.

### Behaviour

- A line of small marks at the top of the agent's page and in the tooltip of its row, and the first card of the **Environment** tab with the details:
  - **AWS**: account number (and the name the owner gave it), the role or user name from the ARN, region, profile, "from Switchyard credential NAME" or "from your own login".
  - **Kubernetes**: context, cluster, namespace.
  - **GitHub**: login and host; "token from Switchyard credential NAME" when `git:<host>` answers for the remote.
  - **Git**: `user.name` and `user.email` as the folder resolves them.
  - **Docker**: the current context. **Computer**: this one, or the host.
- A part the agent has nothing for is left out. "Not known: the login has expired. Run `aws sso login --profile X`." is a state, said as such.
- **The one question to AWS.** `sts get-caller-identity` is sent once when an agent starts or is continued, only when its environment names AWS at all (a profile, keys, or a credential of kind `aws_role`), with 10 seconds at most, never repeated by itself. "Look again" sends it once more on the click. The setting **Ask AWS which account an agent has** switches it off (on at first); off, the card shows profile and region and "account not asked". Everything else is read from files.
- The local parts are read again when the tab is opened and every 60 seconds while it is shown, so a switched context is seen.
- **Before the start**: the new agent's sheet shows the same line for the chosen repository and computer ("This agent will work as …"), without the AWS question; a button "Ask AWS" sends it.
- **Names and colours**: in Settings the owner can give an account number, a context or a login a name and a colour ("production", red). It changes how the mark looks, in every app, and nothing else.
- Under the card, once: "This is what the agent starts with. A command may choose another profile or context."

### Contract

```
Session.account?  Account
sessions.account {id, refresh?: bool, ask_aws?: bool} -> Account
accounts.preview {repo?, host?, ask_aws?: bool} -> Account
Account {read_at, aws?: {state, account?, principal?, region?, profile?, source?}, kube?: {context, cluster?, namespace?},
         github?: {login, host, source?}, git?: {name?, email?}, docker_context?, computer, notes?}
settings: ask_aws_identity: bool (true), account_marks: [{kind, value, name, colour}]
```

- `aws.state`: `known`, `not_asked`, `expired`, `no_credentials`, `no_answer`, `no_tool`. `principal` is the last part of the ARN (the role or user name) without the session name; the `UserId` is dropped.
- `session_changed` carries it. Kept in `<data>/sessions/<id>/account.json`: these fields only.
- `account_marks.kind`: `aws_account`, `kube_context`, `github_login`; `colour` is one of the project colours.

### Hosts, limits

`Op::Ask {session, kind: "account"}` on the Runner, with the environment the agent gets there. An older Runner: `computer` only, and a note. Not covered in 0.1.15: Google Cloud, Azure, Terraform workspaces (the tool list of 67 shows their versions). What a command does with `--profile` or `AWS_PROFILE=` inside the agent is not seen.

**Tests** `crates/core/tests/account.rs` (stand-in `aws`, `kubectl`, `gh` in a temporary `PATH` and HOME; the real ones and the owner's account are never called): `sts_is_asked_once_at_the_start_and_not_again`, `sts_is_not_asked_when_the_setting_is_off`, `sts_is_not_asked_without_any_sign_of_aws`, `an_expired_login_is_a_state_not_an_error`, `the_role_name_is_taken_and_the_user_id_dropped`, `a_printed_token_never_reaches_an_answer_or_a_file`, `a_switched_kube_context_is_seen_at_the_next_read`, `a_switchyard_credential_is_named_as_the_source`, `the_preview_asks_nothing_of_aws_by_itself`.

## Kept from now for the timeline of 0.1.16

State changes of every agent are already recorded with their time (seen here: table `session_states`, `crates/store/src/history.rs`), and the plan's log keeps step changes for 30 days (`plan-log.jsonl`, plan screen design). 0.1.15 adds one small file so that the timeline is not empty on its first day: `<data>/timeline.jsonl`, a line for the start and end of a question to the owner, of a subagent, of a limit stop, of circles and of a pull request's states: `{at, session_id, kind, end?, text?}`, text of 120 characters, 30 days, at most 20 MB, older lines dropped at Core's start. No table; an older version ignores it. Test `crates/core/tests/timeline_log.rs`: `a_question_writes_its_start_and_end`, `lines_older_than_thirty_days_are_dropped`, `a_broken_line_is_skipped`.

## Failure, for all six

- A question that fails or runs out of time is a state of that part ("no answer", "not known"), never an error of the page and never a reason to hold an agent.
- A broken own file is kept as `NAME.broken` and begun anew; the page says so once.
- Without a capability an app shows nothing of that part. A newer app with an older Core shows the tabs it has.

**Review focus:** a marked secret in the environment, then every answer, event, log line and file searched for it; a tool that prints a token in `--version`; a server whose pid is reused between list and Stop; Stop on a process of another user; a row for a process on a host that disconnects; a zip with 100,000 empty entries, with a 4 GB entry that declares 1 KB, with a name of 5000 bytes, with two names that differ in Unicode form, with a link to `/` followed by a file below it; a tar with a hard link to a file outside; a bundle dropped twice; `Cancel` in the middle; a bundle for an agent whose folder is on a full disk; an agent on a detached head; a repository without a remote; a worktree in the middle of a rebase; 50 agents with the Branches screen open; a path with a newline in "Files"; an AWS profile whose SSO login asks in a browser (the question must not open one: `AWS_PAGER` empty, no terminal, and `aws` is run so that a login prompt fails rather than waits).

## Open for the owner

- **Stop for containers.** Until now Switchyard only read from Docker. Decided here: "Stop" on a container of an agent's folder stops that container, on your click only. Without it, the card would list containers it cannot stop.
- **The AWS question is on at first**, sent once at each start of an agent that has AWS in its environment; it appears in that account's CloudTrail. One switch turns it off.
- **Limits of a bundle**: 2 GB unpacked, 20,000 files, 1 GB the archive (200 MB to a host through the link). Say so if your bundles are larger.
- **Archive formats**: zip, tar, tar.gz. `.tar.xz`, `.tar.zst`, `.7z` and `.bz2` are not unpacked in 0.1.15 (each needs one more library); such a file is given to the agent as it is.

## Tasks

**The contract first, on day one**: one file of types for each in `crates/proto/src/` (`branches.rs`, `files_seen.rs`, `toolbox.rs`, `running.rs`, `bundle.rs`, `account.rs`), the six capabilities in `rpc.rs`, `docs/api.md` six sections, and a fixture for each in `crates/core/tests/fixtures/`. With these the apps start against their fake Core; the six parts of Core are independent of each other and can be built at the same time.

**Core** (each with the tests named in its section):

1. `agent_env.rs`, `Op::Ask` (`crates/runner/src/ask.rs`): needed by 67 and 52, so first.
2. Branches: `crates/workspace/src/branch_facts.rs`, `crates/core/src/engine/branches.rs`, `ops.rs`.
3. Files: `crates/core/src/engine/files_seen.rs`, hooked where `progress.rs` and `circles.rs` take tool calls (`hooks.rs`).
4. Toolbox: `crates/core/src/engine/toolbox.rs`, `crates/runner/src/programs.rs` (`refresh_path`).
5. Running: `crates/proto/src/listen.rs` (macOS, Linux), `crates/core/src/engine/running.rs`, `procs.rs`, `machine/docker` (stop), `ops.rs`. First step: the libproc test on macOS.
6. Bundles: `crates/workspace/src/bundle.rs`, `bundle_summary.rs`, `crates/core/src/engine/bundles.rs`, `crates/runner/src/bundles.rs`, `crates/intake/src/jira.rs` (attachment bytes). First step: the dependency check.
7. Account: `crates/core/src/engine/account.rs`, `runs.rs` (the question at a start), settings.
8. `timeline.jsonl`: `crates/core/src/engine/timeline_log.rs`.

**Each app, at the same time**, one worker for the screens (Branches, Left running), one for the agent's tabs (Files, Environment with account and tools) and the bundle drop:

- **Mac**: `Sources/SwitchyardKit/Insight*.swift` models, `CoreAPI.swift`; `Sources/Switchyard/BranchesView.swift`, `MachineView.swift` (card), `AgentTabs.swift`, `FilesTab.swift`, `EnvironmentTab.swift`, `AccountMarks.swift`, `AttachmentViews.swift` (bundle drop and card), `SettingsView.swift`; scenarios `ScenarioInsight.swift`. Tests in `Tests/SwitchyardKitTests`: `BranchesTests`, `SeenFilesTests`, `ToolboxTests`, `RunningTests`, `BundleTests`, `AccountTests`.
- **GNOME**: `core/src/{branches,files_seen,toolbox,running,bundles,account}.rs`, `api_types.rs`; `app/src/branches.rs`, `machine.rs`, `agent.rs` (tabs), `files_tab.rs`, `environment_tab.rs`, `settings.rs`. Tests `core/tests/insight.rs`.
- **KDE**: `src/models/{branches,seenfiles,toolbox,running,bundles,account}.*`, `client/wire.cpp`; `qml/BranchesPage.qml`, `MachinePage.qml`, `AgentPage.qml`, `FilesTab.qml`, `EnvironmentTab.qml`, `StartSheet.qml`, `SettingsPage.qml`. Tests `tst_insight.cpp`.

Accepted for each app when: every part is hidden without its capability; a number that is not known reads "not known", never 0; no value of a variable can be reached anywhere, also not by copy; Stop asks nothing more and the row shows "It already ended." when it has; the bundle card lists what was left out with its reason; the account line shows the owner's name and colour for a marked account in the row, the page and the sheet; a file name, a branch name and an archive entry with `<b>`, a newline and Hebrew are shown as text; light and dark are shot for each screen and tab.
