# 0.1.10: change tickets, start several, templates

Chosen by the owner on 2026-12-23 from the page "Switchyard: 20 ideas": numbers 9, 11 and 12, "i want also a tool to create and edit templates in the settings". For Mac, GNOME and KDE.

## 9. Change the ticket right there

- **Actions come from Core**: `ItemDetail.actions` says what this token may do with this item, so an app shows only what works.
- Jira: status menu (`GET /issue/KEY/transitions`; one with required fields is shown as "Open in Jira"), Assign (me, nobody, search by name among assignable users), Comment. GitHub pull request: Approve, Request changes (text needed), Comment; own pull request: no review, but "Ready for review" when it is a draft. Issue: Close, Reopen, Comment, Assign me. Slack: Reply in thread, Done (puts the item away).
- Logging time (drawn in the mockup's corner) is left out: a second form for something rarely done here.
- **Draft with Claude**: writes the comment into the field from the ticket and, when an agent works on it, that agent's last message. It is never sent by itself; the owner presses the button. Headless call as for the Slack summary; Codex when that is the default agent.
- Every change happens on a click by the owner, shows "Saving…", then the item as the service returns it. On failure the old state comes back with the service's reason; typed text stays. A click sends once, also when the answer is late: after a timeout the item is read again instead of being sent again.
- Contract: `inbox.act {id, action, value?}` -> `SourceItem` with new `detail`; `inbox.people {id, query}` -> `[{id, name}]`; `inbox.draft_comment {id}` -> `{text}`. Errors: -32011 `{reason}` refused, -32012 not reachable, -32602.
- Permission: missing `chat:write` or write access is said in words at the action, not as a broken connection.

## 11. Start several tickets at once

- Selection in the Inbox list (Cmd or Shift click, Ctrl on Linux; a check box on hover; Space). With two or more selected the right side shows "N selected": Start N agents, Dismiss.
- "Start N agents" opens one sheet: a line per ticket with repository (suggested, filled in as the answers come), agent, computer, branch; a template for all; a line can be taken out. A ticket with an agent already is shown as such and left out unless chosen.
- They start together. Each line then shows its result; what failed stays in the sheet with the reason and "Try again", the others run. Two tickets for the same repository get a worktree each, and Core makes them one after the other for one repository.
- Suggestions are asked for at most two at a time, as Core allows. The owner never has to wait: a repository can be chosen by hand.

## 12. Templates

- A template: name, icon colour, agent (or the default), computer, workspace (worktree of a repository, folder, scratch), repository, base branch, branch pattern, first message with blanks in `{braces}`, Claude's remote control (default, on, off).
- **New agent** starts with the templates as cards, "Empty" first, and "Save as template" at the end of the form. A chosen one fills the form; every blank becomes a field of its own; Start needs all blanks filled. A template used from a ticket fills `{ticket}`, `{title}`, `{link}`, `{description}` and `{pull request}` by itself.
- **Settings, Templates**: a list with add, duplicate, delete (with undo) and drag to sort; an editor with all fields, the first message in a large text area, the blanks found in it shown as chips below, and a preview of the message with sample values. Unsaved edits survive a change of the page. Import and export as one JSON file.
- Also "Save as template" in the menu of a running agent (its settings and first message).
- Five are there from the start and can be changed or deleted: Review a pull request, Find a bug (failing test first), Upgrade dependencies, Explain this repository, Write tests. A deleted one does not come back with an update.
- Stored in Core: `templates.list`, `templates.save {template}`, `templates.delete {id}`, `templates.sort {ids}`, event `templates_changed`. Cmd-K finds them ("New agent: NAME").

**Review focus:** a double click on Approve; a status changed by somebody else meanwhile; a ticket text that contains `{braces}`; ten tickets for one repository; a template whose repository or computer is gone; Hebrew in a template.
