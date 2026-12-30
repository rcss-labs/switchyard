# Jira boards

Approved by the owner on 2026-12-30. Lines marked "call" are ours and can be changed by the owner.

## Why

The owner wants to see their Jira boards in Switchyard and start an agent on a ticket by dropping it on a column. It runs beside the Inbox, whose Jira part stays exactly as it is.

## Today

- `JiraSource` (`crates/intake/src/jira.rs`) searches with the owner's JQL, reads a ticket whole (`detail`), lists its possible moves (`actions`) and moves it (`act("status")`). It uses the REST API v3 with e-mail and API token. **No board is read anywhere.**
- An agent gets a ticket through `CreateSession.source_item_id`, which must be a stored Inbox item. `inbox_list`, the unseen count and other readers use every stored item that `Engine::listed` lets through, and `listed` lets every Jira item through.
- In the Inbox the owner confirms the repository in a form; `workspace.suggest` only proposes one, with `method` and `confidence`.

## What the owner sees

- **Settings, Sources, Jira card:** "Boards", with "Choose boards...": a searchable list of the boards the login can see, with check marks. Each chosen board has "In Progress means": "Find it by itself" (default) or a status of that board.
- **A page "Jira boards"** in the sidebar below Inbox, shown when at least one board is chosen. A choice at the top switches between the boards.

```
 [ Platform board v ]   Sprint 41   read 1 min ago   [Refresh]
 +-- Send to Agent ----+-- To Do ---------+-- In Progress ----+-- Done --------+
 | Drop a ticket here  | FIX-12 Fix login  | FIX-9 Rotate keys  | FIX-3 ...       |
 | FIX-7  ! Not moved   | FIX-15 ...        |   * agent running |                |
 |   [Retry] [Remove]  |                  |                   |                |
 +---------------------+------------------+-------------------+----------------+
```

- "Send to Agent" is always first and exists only in Switchyard. It holds the tickets that are on their way or have a problem. Once the agent has started, the ticket stands in its real column with a mark of its agent; a click on the mark opens the agent (call).
- Only "Send to Agent" takes a drop. The menu of a ticket has "Send to Agent" too, for the keyboard. Moving between the real columns is not in this version.
- A card: key, title, type, priority, assignee, agent mark. A click opens the ticket in Jira.

## Sending a ticket

One at a time for each ticket. Core does it; the app may be closed meanwhile.

1. **An agent already there?** Any session whose `source_item_id` is this ticket and whose state is not `done` or `failed` (so `review` counts), from a board or the Inbox. Then answer that session; the app opens it. Nothing else happens.
2. **Repository.** `workspace.suggest` for the item. It is taken when `method` is `link` or `confidence` is `high`. Otherwise the ticket waits as `choose_repository`, and the card offers "Choose repository", prefilled with the proposal. **Jira is not touched before this is settled.**
3. **Move to In Progress** (below).
4. **Start the agent:** `sessions.create` with the item and a new worktree of the repository, everything else at its default. The brief is the one the Inbox uses: the ticket read whole, with description, rich-text fields such as acceptance criteria, and the newest 20 comments, fenced as text from outside.
5. **Watch the start.** The workspace is made after `sessions.create` has answered. When the session becomes `failed` before its agent ever started, the step `start` has failed. The session's id is stored with the send before the workspace is made.

A failed step stays on the card with its reason and "Retry", which begins again **at that step**: a ticket that was moved is not moved again. At the step `start` it first looks again for an agent of the ticket (step 1); then, when the session this send made is still there and `failed`, it retries **that session** (`sessions_retry`) and makes no second one. "Remove" takes it out of the column and changes nothing in Jira.

### Which move is "In Progress"

- The board names a status: use the available move whose target is that status. Already there: nothing to do. No such move: fail, "FIX-7 cannot go to STATUS from CURRENT."
- Not named: a ticket whose status has the category `indeterminate` is taken as in progress and is not moved. Otherwise the available moves into that category: exactly one is used; of several, the one whose target is called "In Progress" (case ignored); else fail with "Choose what In Progress means for this board" and a button to that setting.
- A move that asks for a field: fail, "Jira asks for more to move this ticket. Move it in Jira, then press Retry."
- The category is compared by its `key`, which does not depend on the language of the site.

### After a stop of Core

The step is stored before it is done. At the start: `moving` reads the ticket again and goes on if it is in progress, else it shows as a failed move. `starting` looks for a session of this ticket, stored with the send or found by its `source_item_id`, and follows it; without one it is a failed start. So no ticket is left In Progress without an agent and without a visible error.

## The Inbox stays as it is

- A ticket sent from a board needs a stored item. When there is none, Core stores one and notes its id in `board_items`. `listed` hides noted items, **before** its first arm, which lets every item with a session through. So neither list nor unseen count changes.
- When the Inbox's own search returns the ticket, the note is deleted and it is an ordinary item. An item that is there already is used as it is and not written.
- Finish, "Open in Jira" and the comment at the end work, because they use the item.

## Reading a board

Jira Software Cloud's Agile API at the same address with the same login. **Check each call against Atlassian's current documentation before building; none was tried against a real site.**

| For | Call |
|---|---|
| boards to choose from | `GET /rest/agile/1.0/board?startAt=&maxResults=50&name=` |
| columns and their status ids | `GET /rest/agile/1.0/board/{id}/configuration` |
| active sprints | `GET /rest/agile/1.0/board/{id}/sprint?state=active` |
| tickets of a sprint | `GET /rest/software/1.0/board/{id}/sprint/{sprintId}/issue?nextPageToken=&maxResults=` |
| tickets of a board without sprints | `GET /rest/software/1.0/board/{id}/issue?nextPageToken=&maxResults=` |
| names of the statuses | `GET /rest/api/3/status` |

- Scrum: the active sprints. Kanban, and a board that refuses the question for sprints: the board's tickets.
- Only the fields a card shows. Finished tickets only of the last 14 days (call). At most 500 tickets a board, and the page says when there are more (call).
- A ticket goes into the column that has its status id. A ticket whose status is in no column is not shown.
- Read when the page is opened, on "Refresh", after a send, and every `poll_interval_seconds` while a board is chosen. Kept in memory. A failed read keeps the old picture and says so, in the words of `failure_words`.
- A scoped API token may lack the right to read boards. A 401 or 403 of these calls marks the board, **never** the Jira connector: the Inbox may still work.

### What Atlassian's documentation says (read 2026-12-30, not tried on a real site)

Sources: [boards](https://developer.atlassian.com/cloud/jira/software/rest/api-group-board/), [sprints](https://developer.atlassian.com/cloud/jira/software/rest/api-group-sprint/), [OpenAPI](https://developer.atlassian.com/cloud/jira/software/swagger.v3.json), [platform OpenAPI](https://developer.atlassian.com/cloud/jira/platform/swagger-v3.v3.json), [CHANGE-3193](https://developer.atlassian.com/changelog/#CHANGE-3193), [API tokens](https://support.atlassian.com/atlassian-account/docs/manage-api-tokens-for-your-atlassian-account/).

- **The two issue calls under `/rest/agile` are being removed** and stop working on 30 January 2027 (410 once removed from a site). Their replacements are under `/rest/software/1.0`, so those are used. They page with `nextPageToken` (not sent with the last page) and `isLast`, have no `startAt` or `total`, and may answer fewer than `maxResults`.
- Boards and sprints page with `startAt`, `maxResults`, `isLast` (boards also `total`). Both stay. A board's project is `location.projectKey`; `type` is `scrum`, `kanban` or `simple`.
- The configuration gives a column's statuses by id only. Names and categories come from `/rest/api/3/status`; `/rest/api/3/statuses` needs administrator rights and is not used.
- A board without sprints refuses the sprint question with 400, "The board does not support sprints" ([community reports only](https://community.atlassian.com/forums/Jira-questions/how-use-rest-api-2-agile-1-0-board-for-scoped-api-token-tell-me/qaq-p/3135089); the reference says only "invalid request"). Any 400 of that call is taken so.
- Finished tickets: `jql=statusCategory != Done OR statusCategoryChangedDate >= -14d` on the issue calls.
- Moves: `transitions?expand=transitions.fields`; a field is asked for when `required` is true and `hasDefaultValue` is not.
- Scopes of a scoped token: `read:board-scope:jira-software`, `read:board-scope.admin:jira-software` (configuration), `read:project:jira`, `read:sprint:jira-software`, `read:issue-details:jira`, `read:jql:jira`, `read:jira-work`, and `write:jira-work` to move. A scoped token is for `https://api.atlassian.com/ex/jira/{cloudId}`, not the site's address; with that as base URL the links to tickets would not open (as in the Inbox today).

## Contract (additive, capability `jira_boards`)

```
Settings.jira_boards: JiraBoardChoice[]     {id, name, in_progress?: status id}

boards.available {query?}                        -> {boards: [{id, name, kind, project?}], more}
boards.list      {}                              -> BoardView[]
boards.refresh   {id}                            -> BoardView
boards.statuses  {id}                            -> [{id, name}]
boards.send      {board_id, key, repo_path?, base_branch?} -> BoardSend
boards.retry     {board_id, key}                 -> BoardSend
boards.remove    {board_id, key}                 -> {}

BoardView  {id, name, kind, sprint?, columns: [{name, status_ids, tickets: BoardTicket[]}],
            sends: BoardSend[], read_at?, problem?, more}
BoardTicket{key, title, url, status, type_label, priority?, assignee?, session_id?}
BoardSend  {key, title, step, state, problem?, session_id?, suggestion?: WorkspaceSuggestion}
            step: repository | move | start     state: running | needs_you | failed | started

event boards_changed {id}
```

- `boards.send` answers at once; what follows comes by the event. With an existing agent the answer is `started` with that `session_id`.
- `session_id` of a ticket is worked out from the sessions at each answer, so an agent from the Inbox shows too.
- Local scope only. An agent's process is refused `boards.send`, `retry` and `remove` (`not_an_agent`): it opens agents with `yard new`, within its limits.
- Tables, made with `CREATE TABLE IF NOT EXISTS` outside the migrations, so that an older Switchyard still opens the database: `board_sends (key PRIMARY KEY, board_id, data)` and `board_items (item_id PRIMARY KEY)`.

## Approaches

1. **Core reads boards and runs the send; apps draw (chosen).** One implementation for three apps, and it survives a closed app.
2. Apps call `inbox.act` and `sessions.create` one after the other: three implementations, and a closed app leaves a ticket In Progress without an agent.
3. Make boards a second Inbox source: they would fill the Inbox, which has to stay as it is.

## Not goals

Moving tickets between real columns; creating or editing tickets; backlogs, swimlanes, quick filters; Jira Data Center; moving a ticket when its agent finishes.
