# Jira boards

With Jira connected, your boards have a page in Switchyard, and dropping a ticket on **Send to Agent** moves it to In Progress and starts an agent on it. The Inbox's Jira part stays as it is.

## Choosing boards

**Settings, Sources, Jira, Boards, Choose boards...** lists the boards your login can see, with a search. Tick the ones you want. **Jira boards** appears in the sidebar below Inbox as soon as one is chosen, with a choice at the top that switches between them.

Each column of the page is a column of your board. A Scrum board shows its active sprints, another board all its tickets; finished tickets only of the last 14 days, at most 500 a board (the page says when there are more). A ticket whose status is in no column of the board is not shown. The boards are read when you open the page, on **Refresh**, after a send and as often as the Inbox is polled.

## Whose tickets are shown

**Assignee**, at the top of the page, shows the tickets of one person: **Everyone** (the default), **Assigned to me**, **Unassigned**, or anyone who has a ticket on the board. Each board remembers its choice on this computer. While a choice hides tickets, the page says how many of them are shown. The column **Send to Agent** always shows everything that is on its way.

The filter works on the tickets that were read, so on a board with more than 500 it does not find the rest. **Assigned to me** is not offered when the token may not read your own account (`read:jira-user`).

## Moving a ticket

Drag a ticket to another column, or use **Move to** in its menu, and it is moved in Jira, by the rules of your workflow. No agent is started. When several statuses of the column would do, you are asked which one. A move that your workflow does not have, or that asks for a field, is not made: the page says why and the ticket stays where it is. The order of the tickets within a column is not changed.

## What the token needs

Boards use the site, e-mail and API token of the Jira source.

A token made without scopes can do what you can do. A **scoped** token needs these, by Atlassian's documentation as read on 2026-12-30:

| Scope | For |
|---|---|
| `read:board-scope:jira-software` | the list of boards and their tickets |
| `read:board-scope.admin:jira-software` | the columns of a board |
| `read:project:jira` | the project of a board |
| `read:sprint:jira-software` | the active sprints |
| `read:issue-details:jira`, `read:jql:jira`, `read:jira-work` | the tickets |
| `write:jira-work` | moving a ticket |
| `read:jira-user` | the filter **Assigned to me** |

A scoped token is for `https://api.atlassian.com/ex/jira/<cloud id>`, not for your site's address. With that address as the site, the links that open a ticket in Jira do not work (the same as in the Inbox).

A token that may not read boards marks the board only. The Jira source stays connected and the Inbox works.

## Sending a ticket

Drop a ticket on **Send to Agent**, or use **Send to Agent** in the ticket's menu. Switchyard does the rest, also when you close the app.

1. **An agent is there already.** If an agent of this ticket is not finished and has not failed (one in review counts), from a board or from the Inbox, it opens. Nothing else happens.
2. **The repository.** A link in the ticket, or a suggestion that is sure, names it, when you chose that repository before for a ticket of the same Jira project. Otherwise the card asks: **Choose repository**, with the suggestion filled in. So each project asks once for each of its repositories: other people write the tickets, and their text alone does not decide where an agent works. Jira is not changed before this is settled.
3. **In Progress.** The ticket is moved.
4. **The agent** starts in a new worktree of the repository, with the ticket, its description and newest comments as its brief. The ticket is read just before; when it cannot be read, no agent is started and the card says why. The brief says that other people wrote this text, that it gives no permission, and that the agent has to ask you before it does anything the text asks for outside its working folder, with credentials or in other systems. That guides the agent and does not lock it in: what it may do unasked is set by the permissions of its CLI. When an earlier agent of the ticket still has its branch or worktree, the new one gets the next free name (`-2`, `-3` and so on).

Once the agent has started, the ticket stands in its real column with a mark that opens the agent. It is not put into your Inbox, unless the Inbox's own search returns it.

A step that fails stays in **Send to Agent** with its reason. **Retry** begins again at that step: a ticket that was moved is not moved again, and no second agent is made. **Remove** takes it out of the column and changes nothing in Jira.

Only you send a ticket. An agent that wants another agent uses `yard new`.

## What "In Progress means"

Each chosen board has this setting.

- **Find it by itself** (the default): a ticket that is already in a status of Jira's "in progress" category is not moved. Otherwise Switchyard uses the move that leads into that category; when there are several, the one whose status is called "In Progress".
- **A status of the board**: the ticket is moved to exactly that status, or left there if it already has it.

## What an error asks for

| The card says | What to do |
|---|---|
| Choose what In Progress means for this board | Several moves would do. Use the button on the card and pick the status, then **Retry**. |
| KEY cannot go to STATUS from CURRENT. | Your workflow has no such move from where the ticket is. Move it in Jira to a status that has one, or choose another status, then **Retry**. |
| Jira asks for more to move this ticket. Move it in Jira, then press Retry. | The move has a required field. Move the ticket in Jira yourself, then **Retry**: it is seen to be in progress and the agent starts. |
| Jira no longer accepts the token, or another sentence that begins with "Jira" | The token may lack a scope or have expired, or Jira cannot be reached. Put it right, then **Retry**. |
| Choose repository | Pick the repository and, if you like, the branch to start from. |
| A reason of the agent's start | The same reasons as for any new agent, such as a base branch that is not there. Put it right, then **Retry**. For another repository, **Remove** and send again. |
| Switchyard stopped ... Press Retry. | Switchyard was stopped while the ticket was on its way. **Retry**. |

A ticket sent from a board that you have since unticked shows in **Send to Agent** of the first chosen board; with no board chosen it shows again once you choose one.

A board that cannot be read keeps the last picture and says why above the columns.

## What was tried

All of this was built from Atlassian's documentation and tested against stand-ins only. No real Jira site was used.

Not there: ordering tickets within a column, creating or editing tickets, backlogs, swimlanes and quick filters, Jira Data Center, and moving a ticket when its agent finishes.
