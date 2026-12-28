# 0.1.31: plain terminals, and where an agent from the Inbox works

Asked for by the owner on 2026-12-28. The owner approved the outline and left the details of the terminals to the builder; those are marked "call".

## 1. Where an agent from an Inbox item works

Today the form that sends an item to an agent offers only a repository with a new worktree, unless a template says otherwise. A Slack message may have nothing to do with any repository.

- The form gets the choice "Work in", as "New agent" has it: **Repo + worktree**, **Existing folder**, **Empty scratch folder**.
- Only the fields of the chosen place are shown and needed. A form that waits for a repository or a branch must not block the other two.
- It starts at Repo + worktree. A template sets it to its own place; the owner can change it after that.
- The item goes to the agent as its brief in all three (`source_item_id`), and the item is linked to the agent as before.
- The form for several items gets one choice for all of them. With "Existing folder" they share one folder.
- What the owner typed for another place is kept while the form is open, and is not sent.
- Core needs no change: `sessions.create` takes `source_item_id` with every `workspace`.

## 2. Plain terminals

A terminal without an AI, in a section "Terminals" of the sidebar directly below the agents.

- The section is always there, with a "+" ("New terminal"). Without terminals it says "No terminals yet."
- "+" opens one at once in the home folder. A menu beside or on it has "New terminal in folder...".
- It runs the owner's login shell on this computer (call: a host is reached with `ssh` in it).
- Its name is the last part of its folder, "Home" for the home folder, with " 2", " 3" when the name is taken. It can be renamed.
- "Close" ends the shell and what runs in it, and removes the row. It asks first when a program runs in the shell, when the app can tell; otherwise it always asks.
- When the shell ends by itself (`exit`), the row stays and offers "Start again" and "Close".
- Changing screens never restarts a terminal. It goes on while the window is closed, as agents' terminals do.
- After a restart of the app the rows are back with name and folder. The shell starts anew when the row is opened, not before (call). Quitting ends the shells, and the question before quitting counts the open ones.
- A folder that is gone: the row says so and offers the home folder. Nothing is created.

### What it is not

- Not an agent: Core does not know it, and it is in no list, count, limit, usage, timeline or notice of agents (call: kept in the app's own settings, id, name and folder only; never what was typed or shown).
- `SWITCHYARD_SESSION_ID` and other variables of an agent are never in its environment.
- No tabs, splits, or terminals on hosts in this version.

## Approaches

1. **Kept by each app (chosen).** Small, no change to Core or its contract.
2. A fourth agent kind in Core: every list, count and report would have to leave it out again.
3. Open the system's terminal: no section in Switchyard, which is what was asked for.

## Tests

Test first. For each app: the request sent for each of the three places, from one item and from several; what blocks "Start"; names of terminals; saving and loading; a missing folder; that a terminal is not among the agents. By hand on a real app: open, type, switch, close, quit, start again.
