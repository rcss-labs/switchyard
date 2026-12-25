# 0.1.19: a timeline of all agents, tunnels, and a reader for big logs

Chosen by the owner on 2026-12-24 from the page "Switchyard: tools for engineers": numbers 62, 70 and 72. For Mac, GNOME and KDE. Built after 0.1.18 is released.

Three instruments for the owner, each its own capability: `timeline`, `tunnels`, `logs`. None of them checks, limits or holds back what an agent does.

Facts are marked **(documented)** (man pages `ssh(1)`, `ssh_config(5)`; `docs.rs/regex`), **(seen here)** for the code of Switchyard 0.1.14 and the designs of 0.1.18, **(assumed)** for what must be tested first.

## 62. A timeline of all agents

### Facts: what is kept, and since when

| What | Where | Since | How long |
|---|---|---|---|
| Every change of an agent's state, with its time | table `session_states` (seen here: `crates/store/src/history.rs` `record_state`) | Core began to record (`times_since` of `usage.history`) | not removed |
| Name, tool, repository, start and end of an agent that is gone | table `session_history` (seen here) | Core began to record (`times_since` of `usage.history`) | not removed |
| Times when Core did not run, so nothing was recorded | table `recording_gaps` (seen here) | Core began to record (`times_since` of `usage.history`) | not removed |
| Start and end of: a question to the owner, a subagent, a limit stop, circles, a pull request's states | `<data>/timeline.jsonl` (0.1.18, agent insight design) | 0.1.18 | 30 days, 20 MB |
| Step changes of plans | `<data>/plan-log.jsonl` (0.1.18, plan screen design) | 0.1.18 | 30 days, 2000 changes |

So the states are there from the day Core began to record, and the details from the day 0.1.18 was installed. 0.1.19 adds no new store. The screen says where each begins: "Details since 24 December."

- The states are `preparing`, `running`, `waiting_on_me` with a reason, `done`, `failed` (seen here: `crates/proto/src/model.rs`). `usage.history` already adds them up to worked and waited seconds (`times_ms`); the timeline uses the same code, so the two screens never disagree.

### Behaviour

- **Timeline** in the sidebar and in Cmd-K. One lane for an agent, a time axis across: the last 6 hours, 24 hours, 7 days or 30 days, or a span the owner drags. Local time.
- A lane is coloured by what the agent did: **worked** (preparing, running), **waited for you** (with the reason on hover: a question, a permission, its turn ended), **in review** (it is done or waits, and its pull request is open), **stopped by a limit**, **failed**, **ended**. Where Core did not run the lane is hatched: "not recorded", never guessed.
- Marks on a lane, from the details: subagents as thin lines under it (title on hover), a question asked and answered, a pull request opened, checks failed, merged, a tag, circles noticed, a step of its plan finished.
- At the right of a lane, for the span shown: "worked 5 h 12 min, waited for you 1 h 40 min". These are sums of recorded times, nothing else.
- Above the lanes, one strip: how many agents worked and how many waited for the owner at each moment; and one sentence: "Agents waited for you 3 h 10 min in this span; the longest was 48 min (retry-api, 14:02)."
- A click on a piece shows it exactly (from, to, reason, the step in progress when known) with "Open the agent". Agents that were removed keep their lane, greyed, with what is known.
- Sort by project, then by the first activity in the span; "only agents that waited for you" as a filter. Lanes without anything in the span are left out.
- No future, no forecast, no percentage. The right edge is now.

### Contract

Capability `timeline`.

```
timeline.get {from, to, resolution_seconds?} -> Timeline
Timeline {from, to, states_since, details_since?, gaps: [{from, to}], lanes: Lane[], at_once: [{at, working, waiting}],
          waited: {seconds, longest?: {session_id, from, seconds}}, more_lanes?}
Lane     {session_id, name?, agent?, project?, host?, removed?, pieces: [{from, to, kind, reason?}],
          marks: [{at, end?, kind, text?}], worked_seconds, waited_seconds}
```

- `kind` of a piece: `worked`, `waited`, `review`, `limit`, `failed`, `ended`, `mixed`. `kind` of a mark: `subagent`, `question`, `pull_opened`, `checks_failed`, `merged`, `tag`, `circles`, `step`.
- `resolution_seconds` is what one pixel stands for; pieces shorter than it are joined into `mixed`, so an answer has at most 2000 pieces and 500 marks a lane, and at most 200 lanes (`more_lanes` says how many are left out; the busiest are kept). The sums are counted before joining.
- Texts are plain, 120 characters. Names of a removed agent may be null: "Not available".
- No event: a client asks again every 30 seconds while the screen is visible.
- -32602 a span over 31 days or `from` after `to`. A Core without the capability: no Timeline entry.

### Failure, hosts, limits

- A broken line of `timeline.jsonl` is skipped; a missing file means no marks and `details_since` left out.
- Agents on hosts are recorded by Core as all others; while a host is not connected its agents' states do not change in Core, and the lane shows the last one (as the list does).
- A clock change of the computer can make a piece end before it begins; such a piece is dropped and counted in a note.
- "In review" is known only for pull requests Switchyard follows.
- The table of states grows by one row for each change: about 200 a day for a busy owner, so no clean-up is built.

**Tests** `crates/store/tests/timeline.rs`: `pieces_follow_the_recorded_states`, `a_gap_of_core_is_not_counted_as_work_or_wait`, `the_sums_equal_those_of_usage_history`, `short_pieces_are_joined_and_the_sums_stay`, `a_removed_agent_keeps_its_lane`; `crates/core/tests/timeline.rs`: `marks_come_from_the_timeline_file_and_the_plan_log`, `a_broken_line_is_skipped`, `review_is_a_done_agent_with_an_open_pull_request`, `the_longest_wait_names_its_agent`, `a_span_over_31_days_is_refused`, `two_hundred_lanes_keep_the_busiest`.

## 70. Tunnels to what runs elsewhere

### Facts

- Core reaches every host through one `ssh` process to its Runner, with `BatchMode=yes`, `StrictHostKeyChecking=yes`, `ClearAllForwardings=yes`, and the target checked as a plain name (seen here: `crates/runner/src/ssh.rs` `ssh_argv`, `validate_target`). The owner's own SSH configuration decides keys, jump hosts and names.
- A master (`ssh -N -M -S SOCK`) takes a forward later: `ssh -F none -S SOCK -O forward -L 127.0.0.1:LPORT:THOST:TPORT x` adds it, and fails at once when the port cannot be bound. `-F none` reads no configuration (tried with OpenSSH 10.6 against a throwaway server).
- The owner's configuration may forward ports for the host (to their own terminal). A tunnel opens none of them: its master runs with `ClearAllForwardings=yes`, and the forward added through the socket is not cleared. So their own `ssh` is not disturbed while a tunnel is open.
- `ssh` tells nothing about traffic. Nothing about use is shown.
- Core marks processes it starts and sweeps stale ones at its start (seen here: `crates/proto/src/sweep.rs`, `procs.rs` `ProcId`).

### Behaviour

- A card **Tunnels** on the Machine screen, and "Open here" on a row of "Left running" that is on a host (0.1.18): one click makes a tunnel to that port and opens the browser.
- **New tunnel**: the host (one of the known hosts), the target there (`127.0.0.1` at first, or any name the host can reach: a database, an internal page), its port, a name. Core picks the same local port when it is free, else the next free one; the owner may name one.
- A row: name, "127.0.0.1:15432 -> db.internal:5432 through build-box", open since when, and **Open** (for web ports), **Copy address**, **Tell an agent** (puts "NAME is reachable at 127.0.0.1:15432." into the chosen agent's message field; the owner sends it), **Close**.
- A tunnel listens on `127.0.0.1` only. Everything on this computer can use it, agents too; nothing outside it can. The card says so once.
- A tunnel is Core's, not an app's: it stays when the app closes, and ends when the owner closes it, it cannot be brought back, or Core stops. When `ssh` ends by itself Core tries again 5 times, 5 seconds apart and then twice as long each time ("reconnecting, try 2"); then the row is "lost", with what `ssh` said and "Open again". While the host's link is down nothing is tried or counted. A login that cannot work, before the tunnel was ever open, is "lost" at once. The same host and target again gives the row that is there.
- The last 20 tunnels are remembered (host, target, port, name; no secret is in them) and offered under "Earlier". None is opened by itself, also not after a restart.
- **Close ends exactly that tunnel's `ssh` process**, by pid and start time.

### Contract

Capability `tunnels`.

```
tunnels.list {} -> Tunnels
tunnels.open {host, target_host?, target_port, local_port?, name?} -> Tunnels      (at once, state `connecting`)
tunnels.close {id} / tunnels.forget {id} -> Tunnels
Tunnels {open: Tunnel[], earlier: Tunnel[], notes?}
Tunnel  {id, name?, host, target_host, target_port, local_port?, state, since?, tries?, reason?}
```

- `state`: `connecting`, `open`, `reconnecting`, `lost`, `closed`. `open` means the local port answers a connection attempt by Core, not only that `ssh` runs.
- `tunnels_changed {}` at most once a second.
- The command is built as arguments, never as a shell line. `target_host` is letters, digits, `.`, `-`, `:` and `_`, at most 253 characters, and may not begin with `-`; ports 1 to 65535. -32602 otherwise.
- Errors: -32005 the local port is taken (`data: {port}`), or 50 tunnels are open; -32012 the host is not connected; -32001 an unknown id or host.
- Options of the tunnel's `ssh`: those of the link, with `-N -M -S SOCK`, `ControlPersist=no`, `PermitLocalCommand=no`, `GatewayPorts=no`, `LogLevel=INFO` and `ForkAfterAuthentication=no`. SOCK is in a folder of Core's data that only the owner can enter (under `/tmp` when that path is too long for a socket). It needs nothing from the Runner, so **a host with an older Runner works**.
- On an `open` row `reason` may say the last connection the far end did not take, or "moved from PORT" when a port Core chose moved.
- `<data>/tunnels.json` holds `earlier`, written with `own_file.rs`.

### Failure, hosts, limits

- At its start Core ends tunnel processes left from a Core that crashed (noted with pid and start time), and removes their sockets, so a port is never held by a tunnel nobody lists.
- The host's key changed, or a password would be needed: `ssh` ends at once (`BatchMode`), and the row says its words.
- A sleep of the computer or an outage drops the connection; the tunnel comes back when the host's link does.
- Not in 0.1.19: the other direction (a host reaching a port of this computer), UDP, a tunnel between two hosts, a tunnel for an agent that runs on a host.

**Tests** `crates/core/tests/tunnels.rs` (a stand-in `ssh` through `SWITCHYARD_SSH` that binds the port it is given; no real host): `the_arguments_name_the_forward_and_never_clear_it`, `a_target_that_begins_with_a_dash_is_refused`, `the_same_local_port_is_taken_when_free_and_the_next_when_not`, `open_means_the_port_answers`, `a_named_port_that_is_taken_is_a_conflict`, `ssh_that_ends_is_tried_again_five_times_then_lost`, `close_ends_that_process_and_no_other`, `a_restart_of_core_ends_stale_tunnels_and_opens_none`, `earlier_keeps_twenty`, `the_arguments_name_the_forward_and_never_clear_it` also covers that the master carries none of the owner's forwards.

## 72. A reader for big logs

### Facts

- An agent can read a file of a few megabytes; a log of gigabytes it can only search blind. The owner's editor opens such a file slowly or not at all.
- 0.1.18 already recognises times and levels for a bundle's summary (`crates/workspace/src/bundle_summary.rs`) and gives files to an agent (`sessions.attach`, `.switchyard/attachments/`). The reader uses both.
- The `regex` library guarantees time linear in the text for every pattern, and has a size limit for a compiled pattern (documented). Its parts are already in `Cargo.lock` through other libraries (seen here: `regex-automata`, `regex-syntax`, `aho-corasick`, `memchr`); `regex` itself is one new direct dependency of the same authors.
- An answer of a Runner is one line of at most 1 MiB (seen here: `MAX_LINE_BYTES`).
- Assumed, to be measured in the first task: one pass over a file at 300 MB a second or more on this computer's disk, so 10 GB in about half a minute.

### Behaviour

- Open a log from: a file of a bundle, the Files tab, a drop on the window, or "Open a log…" with a path on this computer or a host.
- Core reads the file once, in the background at low disk priority, and the reader is usable while it does ("read 3.1 of 9.4 GB"): what is read can be scrolled and searched.
- **On top, a histogram over time**: lines in each slice, errors and warnings in their own colours. Drag across it to keep only that time; a click jumps there.
- **The lines**, in a list that holds only what is on screen: line number, time, level, text. A line that starts without a time belongs to the entry before it (a stack trace) and is indented. A JSON line shows its time, level and message; a click shows all fields.
- **Filter**: words (found anywhere, case ignored) or a pattern (the switch says "pattern"), levels as toggles, the time span. Matches come in while the file is searched, with their count; a new filter ends the old search.
- **Jump to a time.** **Follow** for a file that grows (new lines are read every 2 seconds while the reader is open).
- **Give to an agent**: the selected lines, or everything the filter matches, are written as a file into the chosen agent's attachments, and the path is pasted into its message field without Return, as an attachment is. Limits as for attachments: 25 MB; above that the button says how much it is and offers the first 25 MB. "Copy" for up to 1 MB.
- A line longer than 64 KB is cut on screen ("cut, 1.2 MB in all"); the given file holds it whole.
- Colour codes of terminals are taken out for the screen. Other control characters are shown as `\x1b`. The text is never markup.
- `.gz` of one file: unpacked into Core's cache first (at most 2 GB unpacked, removed when the reader closes and at Core's start); larger: "unpack it first".
- Times are shown as the log wrote them. The reader does not guess a time zone.

### Contract

Capability `logs`.

```
logs.open {path, host?} -> LogFile                    (at once; `log_changed {id}` at most twice a second while reading)
logs.lines {id, from_line, count, filter_id?} -> {lines: LogLine[], first, total?}
logs.filter {id, words?, pattern?, levels?: string[], from?, to?} -> LogFilter      (`log_filter_changed {id, filter_id}`)
logs.at {id, time, filter_id?} -> {line}
logs.give {id, session_id, from_line?, to_line?, filter_id?} -> {file: AttachedFile, cut?: bool, type: Step[]}
logs.close {id} -> {}
LogFile   {id, path, host?, bytes, read_bytes, state, lines, from?, to?, format: {time?, level?, json?},
           buckets?: {start, seconds, counts: [all, errors, warnings][]}, growing?, notes?}
LogLine   {n, at?, level?, text, cut?, more?, fields?}
LogFilter {filter_id, state, matches, searched_bytes, buckets?}
```

- `state` of a file: `reading`, `ready`, `failed`; of a filter: `searching`, `ready`, `too_many` (the first 1,000,000 matches are kept). `buckets` has at most 600 slices; `seconds` is chosen for that.
- `logs.lines`: at most 500 lines and 512 KB an answer; with `filter_id`, `from_line` counts matches.
- Kept for an open log, in memory only: the place of every 256th line, the first time of each such block, and the buckets; about 3 MB for 100 million lines. At most 4 logs open; opening a fifth closes the one not looked at longest. Nothing of a log is written to Core's data except the unpacked `.gz` in the cache.
- A pattern is at most 1000 characters and is refused when it does not compile or is too large (-32602 with the library's message).
- Errors: -32001 no such file or an unknown id; -32602 not a text file (a zero byte in the first 8 KB), a folder; -32005 the Runner is too old; -32012 not connected.
- The file may be any that Core's user can read: the owner opens it. A file that shrinks or is replaced while open (a rotation) is read anew, and the reader says so.

### Failure, hosts, limits

- The reading lives in `crates/workspace/src/logread.rs`, shared by Core and the Runner: `Op::LogOpen`, `Op::LogLines`, `Op::LogFilter`, `Op::LogAt`, `Op::LogGive`, `Op::LogClose`. On a host the file is read there; only the lines on screen travel. "Give to an agent" on a host writes into that host's agent folder; giving a host's lines to an agent on another computer goes through Core, up to 25 MB.
- A Runner that restarts forgets its open logs; the reader opens the file again and keeps its place by line number.
- Not in 0.1.19: several rotated files as one log; archives (give them as a bundle first); time zones; saved filters.

**Tests** `crates/workspace/tests/logread.rs` (files written by the test, one of them sparse and larger than 4 GB): `a_line_far_into_a_big_file_is_found_by_its_number`, `a_line_without_a_time_belongs_to_the_entry_before`, `the_histogram_counts_errors_apart`, `words_are_found_whatever_their_case`, `a_pattern_too_large_is_refused`, `a_new_filter_ends_the_old_search`, `more_than_a_million_matches_keep_the_first`, `a_line_of_two_megabytes_is_cut_on_screen_and_whole_when_given`, `colour_codes_are_taken_out_and_other_control_characters_shown`, `a_file_with_a_zero_byte_is_refused`, `a_growing_file_gets_its_new_lines`, `a_replaced_file_is_read_anew`, `a_gz_is_unpacked_into_the_cache_and_removed_on_close`; `crates/core/tests/logs.rs`: `given_lines_become_an_attachment_and_a_paste_without_return`, `giving_over_25_mb_is_cut_and_says_so`, `a_fifth_log_closes_the_oldest`, `an_answer_from_a_host_stays_under_the_line_limit`.

**Review focus (all three):** a state history with a clock that jumped back; 200 agents over 30 days; a lane of an agent removed before Core kept history; a tunnel whose host needs a jump host; a local port taken between the look and the bind; Core killed with three tunnels open; a target name with a space, a `;` or a leading `-`; a 10 GB log of one line; a log with invalid UTF-8; a pattern like `(a*)*b` on a line of a megabyte; a filter that matches every line of 100 million; scrolling while the file is still read; a log on a host that disconnects; a file name with a newline.

## Open for the owner

- **A tunnel stays open when the app closes**, until you close it or Core stops, because Core holds it and a database client should not lose its connection when a window closes. The page's mockup said "closes when the app quits". Say so if you want that instead.
- **The timeline shows marks (questions, subagents, pull requests) only from the day 0.1.18 was installed**; the coloured states go back as far as Switchyard was installed. Nothing can be done about the earlier days.
- Nothing else changes what gets built.

## Tasks

**The contract first, on day one**: `crates/proto/src/{timeline,tunnels,logs}.rs`, three capabilities in `rpc.rs`, `docs/api.md` sections "Timeline", "Tunnels", "Logs", a fixture for each in `crates/core/tests/fixtures/` (the timeline's with every kind of piece and mark and a gap; the log's with a reading and a ready file and a filter). The three parts share no code and are built at the same time, in Core and in each app.

**Core:**

1. Timeline: `crates/store/src/timeline.rs` (pieces and sums from `session_states`, sharing `times_ms` with `history.rs`), `crates/core/src/engine/timeline.rs` (marks from `timeline_log.rs` and the plan log, review from `pulls.rs`, joining).
2. Tunnels: `crates/runner/src/ssh.rs` (`tunnel_argv` beside `ssh_argv`), `crates/core/src/engine/tunnels.rs`, `procs.rs`, the sweep at start in `crates/proto/src/sweep.rs`. First step: the test of the owner's own forwards with a stand-in configuration.
3. Logs: `crates/workspace/src/logread.rs` (using `bundle_summary.rs` for times and levels), `crates/core/src/engine/logs.rs`, `crates/runner/src/logs.rs`, `ops.rs`, `attach.rs` (`logs.give`). First steps: the dependency check for `regex`, and the measurement of one pass over 10 GB.

**Each app, at the same time:**

- **Mac**: `Sources/SwitchyardKit/{Timeline,Tunnels,LogReader}.swift`, `CoreAPI.swift`; `Sources/Switchyard/TimelineView.swift`, `TunnelsCard.swift` (in `MachineView.swift`), `LogReaderView.swift`, `RootView.swift`, `JumpPalette.swift`; scenarios. Tests `TimelineTests`, `TunnelsTests`, `LogReaderTests`.
- **GNOME**: `core/src/{timeline,tunnels,logs}.rs`, `api_types.rs`; `app/src/timeline.rs`, `machine.rs`, `log_reader.rs`, `sidebar.rs`. Tests `core/tests/{timeline,tunnels,logs}.rs`.
- **KDE**: `src/models/{timeline,tunnels,logreader}.*`, `client/wire.cpp`; `qml/TimelinePage.qml`, `TunnelsCard.qml`, `LogReaderPage.qml`, `Sidebar.qml`. Tests `tst_timeline.cpp`, `tst_tunnels.cpp`, `tst_logreader.cpp`.

Accepted for each app when: each part is hidden without its capability; the timeline draws the fixture with the gap hatched and no figure but recorded times; a lane's sums equal those of the usage screen for the same span; a tunnel's row changes through connecting, open, reconnecting and lost from the fake Core, and Close asks nothing more; the reader scrolls a fixture of ten million lines without holding more than the lines on screen, shows matches while the search runs, and gives a selection to an agent as a paste without Return; a log line with `<b>`, colour codes and Hebrew is shown as text; light and dark are shot for each.
