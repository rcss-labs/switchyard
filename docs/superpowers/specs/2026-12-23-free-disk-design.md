# 0.1.14: free the disk from old copies

Chosen by the owner on 2026-12-23 from the page "Switchyard: 31 ideas": number 22. For Mac, GNOME and KDE.

The promise of the mockup: the size of every copy; the merged ones removed with one click; **work that exists only here is always kept.** This document says exactly what that means. Nothing is ever removed by itself, on a schedule or because the disk is full: only on the owner's click, and only what the list showed as removable and still is at that moment.

Facts are marked **(documented)** (`git-scm.com/docs`), **(seen here)** for the code of Switchyard up to 0.1.11 and git 2.54 on this computer, **(assumed)** for what must be tested.

## Facts

- An agent's copy is a git worktree that Core made under the worktree root (`~/switchyard/worktrees/<repository>`, or the root set for the repository), or a scratch folder under `scratch_root` with a git repository of its own (seen here: `crates/workspace/src/git.rs`).
- `sessions.remove` takes an agent off the list and leaves its folder; so copies exist that no agent on the list owns (seen here: `docs/api.md`, "Removing sessions").
- `git worktree remove` refuses a worktree with changed or untracked files, **and deletes ignored files without a word** (documented: git-worktree; tested here in a throwaway repository). An `.env` or a local database in a worktree is lost that way. So this feature checks ignored files itself. "Remove the worktree" of `sessions.finish` has the same gap today; it gets the same check with this version.
- Removing a worktree keeps its branch and every commit on it in the repository (documented). Commits are lost only from a detached HEAD, and from a scratch folder, whose repository goes with it.
- Stashes belong to the repository, not to a worktree (documented: git-stash): removing a worktree keeps them. A scratch folder's stashes go with it.
- A squash merge leaves the branch's commits outside the base branch: git alone cannot tell that it was merged. GitHub can: Core follows pull requests since 0.1.11 and knows `merged` and the merged commit (`head_sha`).
- Core already measures a folder as allocated blocks, links not followed, a file with several names once, within a time limit (seen here: `engine/machine/folder.rs`).

## What a copy is, and what is never touched

Listed are: the worktree or scratch folder of every agent Core knows, in any state; and every folder directly under a worktree root of Switchyard that git names as a worktree of a repository Core knows (`git worktree list --porcelain`), also when its agent was removed from the list.

Never listed, never measured, never removed: a folder the owner supplied ("Existing folder"), a graduated folder, the checkout of a repository itself, a folder under the roots that git does not name as a worktree, a path that reaches its place through a link, and anything outside the two roots.

## Work that exists only here

A copy is **kept** when any of these holds. Each is shown in the row in words, with a count, and "Show" lists up to 20 names.

| Reason | How it is found | Row |
|---|---|---|
| an agent runs in it | a live run of its session, or a process with the session's mark | "an agent is working here" |
| changed files | `git --no-optional-locks status --porcelain=v2 -z` | "3 files changed" |
| new files git does not know | the same, untracked | "2 new files" |
| ignored files that are not build output | `git ls-files --others --ignored --exclude-standard --directory -z`, less the build names below | "1 file git ignores: .env" |
| commits on no remote | `git rev-list --count HEAD --not --remotes`, and for a pull request merged by squash the commits after its `head_sha` | "2 commits only here" |
| HEAD on no branch, with commits no branch has | `git symbolic-ref -q HEAD` fails and `git branch --contains HEAD` is empty | "commits on no branch" |
| a rebase, merge, cherry-pick or bisect is open | the state files of the worktree's git folder | "a rebase is not finished" |
| locked, or it has submodules | `git worktree list --porcelain`; `.gitmodules` | "locked by you", "has submodules" |
| scratch: any commit, file or stash | its own repository is the only place | "everything here exists only here" |
| it cannot be read | a git command failed or ran out of time | "could not be checked" |

**Build output** is a folder or file that git ignores for its own name (the outermost ignored one on the path, by a rule that names it: not what lies in an ignored `private/` or `tmp/*`), and that holds no git repository with something of its own (a clean clone, as Terraform and Swift make them, is build output). The names: `target`, `node_modules`, `build`, `dist`, `out`, `.build`, `.next`, `.nuxt`, `.turbo`, `.gradle`, `.venv`, `venv`, `__pycache__`, `.pytest_cache`, `.mypy_cache`, `.ruff_cache`, `.tox`, `DerivedData`, `.terraform`, `coverage`, `*.pyc`, `*.o`, `.DS_Store`, and Switchyard's own `.switchyard`. Only what git ignores can be build output: a tracked or untracked `build` folder is work. The owner can add names for a project from a kept row ("Count .idea as build output here"); they are stored with the project.

**Merged** is one of: the HEAD is contained in the base branch as the remote has it (`git merge-base --is-ancestor HEAD origin/<base>`, no fetch); or the pull request Core follows for the branch is merged and the HEAD is its `head_sha` ("merged 9 days ago" is the time GitHub gives, else the date of the commit on the base branch). A branch that never got a commit of its own counts as **empty** and is treated as merged. Everything else is "not merged", also a squash merge made without GitHub or without a pull request Core knows: such a copy is kept and the row says "not known to be merged".

**Removable** = merged or empty, and none of the reasons above, and its agent is done or failed, or has no live program and its pull request is merged, or is gone from the list.

## Behaviour

- **Settings, Disk** and Cmd-K "Free disk space": the card "Old copies of the code" with "61 GB in 23 copies" and "14 are merged and have no changes". Rows, largest first: project and branch, "merged 9 days ago · nothing unsaved" or "not merged · 2 commits only here", the size. Three rows and "Show 20 more". A kept row is greyed with its reason; a click on a row with an agent opens the agent.
- At the foot: "Kept: everything with work that exists only here" and **Free 38 GB**. The button names what it removes: a confirmation lists the copies, their sum, and "2 agents will be finished" for agents that still wait with a merged pull request. Single rows can be taken out there, or freed alone from their own menu.
- Freeing runs in the background, one copy after the other, with the row showing "Removing…", then gone. "Stop" ends it after the present copy.
- **Every rule is checked again for each copy at the moment it is removed.** A copy that changed since the list was made is kept, and the result says why. Then: the build output is deleted first, then `git worktree remove` without force, which refuses on its own if anything is left. The branch stays. An empty scratch folder is deleted as "Finish & discard" does.
- The result: "Freed 37.2 GB. 1 copy was kept: shop-api · fix-uploads, 1 new file."
- **Undo.** The card's "Removed" list holds what was removed in the last 7 days. "Bring back" makes the worktree again at the same path on the same branch (`git worktree add`): the source is back, the build files are not, they are built again. What cannot be brought back is exactly what the rule let go: build output, and an empty scratch folder. An agent that was finished by freeing stays finished; "Continue" of 0.1.11 works once the folder is back.
- An agent whose copy was removed keeps its row, conversation and usage; its page says "Its copy was removed on DATE" with "Bring back".

## Sizes, without slowing the computer

- One folder at a time, on one thread at the lowest disk priority of the system (macOS: the throttled I/O policy for the thread; Linux: the idle I/O class), as allocated blocks.
- At most 60 seconds for a copy; then the row shows "more than 9 GB" (what was counted so far) and is finished in a later round.
- A size is kept with its time and measured again when it is older than a day and the folder's agent did something since, or on "Measure again". Opening the card shows the kept sizes at once ("measured 3 h ago") and fills in the rest.
- Nothing is measured while the card was not opened for 7 days; nothing at all before its first opening.
- Files that share their blocks (APFS copies) are counted for each copy, so a sum can be larger than what is freed. The result of freeing therefore states what the disk gained (free space before and after), when no other large change happened meanwhile, else the sum.

## Contract

Capability `copies`.

```
copies.list {measure?} -> Copies
Copies  {state, count, bytes, removable_count, removable_bytes, copies: Copy[],
         removed: RemovedCopy[], job?: FreeJob, not_listed?: string[]}
Copy    {id, host, project, path, branch?, kind, session_id?, session_name?, bytes?, at_least?,
         measured_at?, merged, merged_at?, only_here: Reason[], removable, finishes_agent}
Reason  {kind, count?, names?: string[]}
copies.free {ids: string[]} -> Copies              (at once; the rest as events)
FreeJob {total, done, current?, freed_bytes, results: [{id, removed, reason?}], stopping}
copies.stop {} -> Copies
copies.restore {id} -> Copies
RemovedCopy {id, project, path, branch, head, bytes, removed_at, session_id?}
copies.build_names {project, names: string[]} -> Copies
```

- `state`: `measuring`, `ready`. `kind`: `worktree`, `scratch`. `merged`: `merged`, `empty`, `not_merged`, `unknown`. `Reason.kind`: `agent`, `changed`, `untracked`, `ignored`, `commits`, `no_branch`, `in_progress`, `locked`, `submodules`, `scratch`, `unreadable`. `names` are plain text, at most 20, each cut at 200 characters.
- `bytes` is null until measured; `at_least` is set when the time ran out. The sums count what is measured.
- `copies_changed` (`Copies` without `copies` when only the job moved) at most once a second.
- Errors: -32005 a job is running; `copies.restore` when the path is taken or the branch is gone (the message says which); -32001 an unknown id; -32602 more than 1000 ids or a build name with `/`.
- An id that is not removable is not an error: it is in `results` with its reason.
- Stored in `<data>/copies.json`: sizes, the removed list, the build names of projects. Nothing in the database; an older version ignores the file.
- `Session.copy_removed_at` (omitted when not) for the agent's page.
- `sessions.finish` with "remove the worktree" now applies the ignored-file rule and answers the warning "worktree kept: 1 file git ignores: .env".
- Without the capability an app shows no card.

## Failure

- A git command that fails or passes its time limit makes the copy `unreadable`: kept.
- Deleting the build output is cut off (Core stopped, the disk failed): the copy is whole apart from build files and is still a valid worktree; the next list shows it as before, smaller.
- `git worktree remove` refuses: kept, with git's own words. Nothing is forced, ever: no `--force`, no `rm` of a worktree's folder.
- A repository whose checkout is gone: its worktrees cannot be checked and are listed as `unreadable`.

## Hosts

Copies on another computer are checked, measured and removed there by its Runner (`Op::CopyFacts`, `Op::CopySize`, `Op::RemoveCopy`, `Op::RestoreCopy`), with the same rules in the same code. A host that is not connected, or whose Runner is older, is named in `not_listed` ("builder: update Switchyard there") and nothing of it is shown or removed. Whether a pull request is merged is known by Core and sent with the question.

## Limits

- A copy is kept more often than strictly needed: any ignored file with an unknown name, any squash merge Core did not see, any submodule. That is the intended side to err on; the row says why, and the owner can finish such an agent by hand.
- Only the base branch as last fetched is known; nothing is fetched. A merge made a minute ago may not be seen yet.
- "On a remote" means a remote-tracking branch has the commit. A branch that was pushed, never merged and deleted on the remote still looks pushed until the owner prunes; such a copy is "not merged" and kept anyway, and its local branch stays in every case.
- Build output of a kept copy is not removed on its own: that would be a second feature ("Remove only the build files"), not in what was approved.
- Sizes are of the moment they were measured.

**Review focus:** an `.env` and a `local.sqlite` that git ignores; a `build` folder that is tracked; a worktree whose path holds spaces, a newline or Hebrew; a link under the root that points at the home folder; a worktree with a rebase half done; a detached HEAD; an agent that starts in the copy between the list and the click; two apps pressing "Free" at once; Core stopped in the middle of a 12 GB `node_modules`; a pull request merged by squash with one more commit made here afterwards; "Bring back" when the branch was deleted meanwhile; a scratch folder with one stash and no files; 300 copies; a copy on a disk that was unplugged; the index of every repository byte for byte the same after a list.

## Open for the owner

Nothing needs an answer. Decided here, to be overruled if wanted: branches are never deleted; an agent that still waits with a merged pull request is finished by freeing its copy, and the confirmation says so.

## Tasks

**Core first:**

1. `crates/proto/src/model.rs`, `rpc.rs`, `docs/api.md`: the types and methods above, capability `copies`. Accepted when old fixtures still parse.
2. Rules: `crates/workspace/src/copies.rs` (`copy_facts`, `is_build_output`, `merged_state`), `git.rs`. Tests in the crate: `an_ignored_env_file_keeps_the_copy`, `ignored_build_folders_do_not`, `a_tracked_build_folder_is_work`, `commits_on_no_remote_are_counted`, `a_squash_merge_is_merged_only_at_its_head_commit`, `a_detached_head_with_own_commits_is_kept`, `an_open_rebase_is_kept`, `a_folder_that_git_does_not_name_is_not_a_copy`, `a_link_out_of_the_root_is_not_followed`, `facts_leave_every_index_byte_for_byte`.
3. Sizes: `crates/core/src/engine/machine/folder.rs` (the count so far when time runs out; low disk priority), `crates/core/src/engine/copies.rs`. Tests `crates/core/tests/copies.rs`: `sizes_are_kept_and_measured_again_after_a_day_of_work`, `a_copy_over_its_time_shows_at_least`, `nothing_is_measured_before_the_card_was_opened`.
4. Freeing and undo: `crates/core/src/engine/copies.rs`, `sessions.rs` (the same rule for "remove the worktree"), `crates/runner/src/ops.rs`. Tests `crates/core/tests/copies.rs`: `free_removes_only_what_is_still_removable`, `a_file_made_after_the_list_keeps_the_copy`, `the_branch_stays`, `a_waiting_agent_with_a_merged_pull_request_is_finished`, `a_running_agent_is_never_touched`, `stop_ends_after_the_present_copy`, `bring_back_makes_the_worktree_again`, `finish_keeps_a_worktree_with_an_ignored_file`; `direct_remote.rs`: `copies_of_a_host_are_checked_there`, `an_older_runner_is_named_and_left_alone`.

**Then each app**, the three at the same time, hidden without the capability:

- **Mac**: `Sources/SwitchyardKit/Copies.swift`, `CoreAPI.swift`; `Sources/Switchyard/CopiesView.swift`, `SettingsView.swift`, `JumpPalette.swift`, `AgentView.swift`. Tests `CopiesTests` (`sumsCountOnlyWhatIsMeasured`, `aKeptRowSaysWhy`, `theConfirmationNamesAgentsThatWillBeFinished`).
- **GNOME**: `core/src/copies.rs`, `api_types.rs`; `app/src/copies.rs`, `settings.rs`, `agent.rs`. Tests `core/tests/copies.rs`.
- **KDE**: `src/models/copies.*`, `client/wire.cpp`; `qml/CopiesPane.qml`, `SettingsPage.qml`, `AgentPage.qml`. Tests `tst_copies.cpp`.

Accepted for each app when: the button's figure is the sum of the removable rows that are measured; a kept row cannot be chosen; the confirmation shows every path; a row that was kept at the last moment says why; "Bring back" is offered for 7 days; names of files are shown as plain text; the screens are shot in light and dark.
