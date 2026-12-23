# 0.1.11: follow the pull request, search old work

Chosen by the owner on 2026-12-23 from the page "Switchyard: 20 ideas": numbers 17 and 18. For Mac, GNOME and KDE.

## 17. Follow the pull request to the end

- The strip at the right of an agent gets "Pull request" as soon as one is known: `Session.pr_url`, a pull request the agent opened itself (found by the pushed branch of the worktree), or one the owner pastes.
- The panel: title, state (draft, open, merged, closed), branch, merge state (ready, conflicts, behind, review missing), checks (failed first, with time taken), review comments that are not resolved, grouped by file.
- A failed check of GitHub Actions opens to the part of its log around the error (the last 200 lines of the failed step at most); other checks show their text and link.
- "Send to agent" on a check, on a comment, on a selection or on all: writes one message with what failed, file, line, log part, and sends it to this agent's terminal as the question bar does. An agent that ended is continued first.
- Asked every 30 s while the panel is open or checks run, else every 5 minutes; stops when merged or closed. ETags keep it cheap.
- Notice when checks fail, when a review arrives, and when it is ready to merge or was merged; each once per commit.
- Buttons: Ready for review, Merge (method as the repository allows; a click and the confirmation of what is merged into what), Open in GitHub. After a merge: "Finish agent".
- An agent on another computer works the same; Core asks GitHub, not the host.

## 18. Search everything agents ever did

- "Search old work" in the sidebar and in Cmd-K. Words, all must occur; filters: project, Claude or Codex, computer, time. Results: conversation title or first message, date, project, two lines around the match with the words marked; the newest of equal matches first.
- Searched: the conversations of Claude Code (`~/.claude/projects`) and Codex (`~/.codex/sessions`) on this computer, also those started outside Switchyard: what the owner wrote and what the agent answered, not tool output, unless "Also in commands and output" is on.
- Index: SQLite FTS5 in Switchyard's data folder, readable by the owner only, filled in the background at low priority, then only what changed. Deleting it in Settings is one button; it is rebuilt. Files of the tools are read, never changed.
- A result opens the conversation as readable text at the match, with a jump to the next one. "Continue from here" starts an agent in the same folder with that conversation (`claude --resume`, `codex resume`); when the folder is gone it says so and offers another. Open "Agent" when Switchyard still has it.
- Text of a conversation that the tool has deleted since stays findable only as far as the index holds it; it is marked "The original is gone" and can be read, not continued.
- Hosts: this computer first; other computers only when they are cheap to ask, else said in the panel as not searched.

**Review focus:** 5 GB of old conversations; Hebrew words; a log line of 20 MB; a file being written while it is read; pull requests from forks; a repository without GitHub Actions; a token that may not read logs.
