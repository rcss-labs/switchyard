# Working with agents

This guide is for the everyday use of an agent: how to start one, how to answer it, how to follow what it does and how to end it. The special guides cover the rest: [OpenCode](opencode.md), [servers](servers.md) and [remote hosts](remote.md).

## Start an agent

You have three ways to start one.

- **New agent.** Press "New agent" and fill in the sheet. Choose the workspace, then the agent kind. Press "Start agent".
- **From the Inbox.** On an item, press "Send to agent". The sheet is titled "Send to agent", and the agent starts with what the item says. Choose where it works under **Work in**, as described below. Its page keeps the link to the item, so Finish can comment back on the ticket or thread, where the source takes comments.
- **From a shell.** Run `yard new` in a terminal, or inside an agent. The main options are:
  - `--agent claude`, `codex` or `opencode`
  - `--repo PATH`, with `--branch` and `--base`, for a worktree of a repository
  - `--folder PATH`, for an existing folder as it is
  - `--scratch`, for an empty scratch folder
  - `--prompt TEXT`, for the first message, and `--name NAME`
  - `--host NAME`, for a remote host
  - `--source-item ID`, to work on an Inbox item (not from an agent on a remote host)

  `yard new --help` lists them all. If the app is closed, the agent starts when you open Switchyard. To start it without the app, run `yard attach ID` in a terminal, with the id that `yard new` printed.

The workspace is where the agent works:

- **Repo + new worktree** (`--repo`): a new git worktree of the repository, on its own branch. The branch name comes from the agent's name unless you give one.
- **Existing folder** (`--folder`): the folder as it is. No worktree is made.
- **Scratch folder** (`--scratch`): an empty folder that Switchyard makes. This is the default when you give no workspace.

The sheet of **Send to agent** offers the same three places under **Work in**. It starts at **Repo + worktree**, unless the template you pick sets another place; you can change it after that. Only the fields of the place you choose are shown. For several items there is one choice for all of them, and with **Existing folder** they share that folder. What you typed for another place stays while the sheet is open, but it is not sent.

For how Switchyard suggests the repository, see [workspaces.md](workspaces.md).

## Terminals

Below the agents in the sidebar is a section **Terminals**. A terminal there is a plain shell, not an agent: it runs your login shell on this computer, and no agent is started in it.

- **New terminal** ("+") opens one at once in your home folder. Its menu has **New terminal in folder...**.
- A terminal is named after the last part of its folder, or "Home" for the home folder. A second one with the same name is "Name 2", "Name 3" and so on. You can rename it.
- **Close** ends the shell and whatever runs in it, and removes the row. It asks first when a program is running in the shell. When the app cannot tell, it always asks.
- When the shell ends by itself, for example with `exit`, the row stays and offers **Start again** and **Close**.
- Switching screens does not restart a terminal, and it keeps running while the window is closed.
- After you restart the app, the rows are back with their names and folders. The shell starts when you open the row.
- If the folder of a terminal is gone, the row says so and offers the home folder. Nothing is created.

Terminals do not have tabs or splits, and there are no terminals on remote hosts in this version.

## Questions and permissions

An agent asks you when it needs a decision: a command to run, a file to edit, a question, or a plan to approve. You can always answer in the agent's own terminal. Switchyard adds four places:

- **The card on the agent's page.** It shows the question and its buttons.
- **The Questions page.** It lists every open question, of all agents.
- **The jump field.** Open it with Ctrl+Shift+K, or Command+K on the Mac. Type the agent's name and choose "Answer Yes to NAME", when a quick Yes is offered.
- **Notifications.** A notification for a question may carry answers. For a permission it has a Yes only under the same rule.

**When a quick Yes is offered.** For a permission, the jump field and a notification offer Yes only when it is short: one line of at most 80 characters, shown whole. An edit does not get one there. Answer any other permission on the card. A plan in a notification can have a Yes too; it means "Yes, ask me about edits".

**When the card offers no Yes.** The card shows only No, and the line "Answer Yes in the terminal." when:

- the command is longer than 16 KB, so Switchyard cannot show all of it, or
- only parts of the request are known.

Answer in the agent's terminal. No still works on the card.

**What the card shows.**

- "The agent says:" comes before the agent's own description of what it wants to do. The command or path is shown below it, so you see what runs, not only the description.
- Characters that are invisible, or that change the direction of the text, are written out as `\u{202e}`, so the command reads as it is. On KDE and GNOME the command box always reads from left to right.
- A card of an edit shows the file and how many characters are written. It does not show the new text. Yes works on the card. The agent's terminal shows the change itself.
- A card of a patch shows the patch itself.
- For a plan, Yes offers "Yes, auto mode" or "Yes, ask me about edits".

**Who may answer.**

- An answer that comes from a process of an agent is refused. On a remote host this needs Switchyard 0.1.29 or later there. Switchyard gives your answer only to the agent that asked.
- Start Switchyard from the desktop, not from an agent's terminal. An app that you start inside an agent's terminal counts as that agent, and it cannot answer.
- **This check is not a wall.** An agent runs as you, and it can do anything you can do. The check stops an agent from giving your answer through Switchyard. It does not stop an agent from doing the work itself.

## Agents that open agents

An agent can open another agent for a separate piece of work. It does this with `yard new`, and it lists its agents with `yard list`.

- **You get a notice.** Switchyard tells you that an agent opened another one, and names the kind of agent.
- **The page says who opened it.** The agent's page shows "Opened by the agent NAME" when an agent opened it. It shows "Not opened in the app" when it was started outside the app, for example with `yard new` in your own shell. Then there is no notice.
- **The switch.** In Settings, "Tell agents how to open other agents" controls whether agents learn these commands. Off, the text that teaches them is not given to agents.

**The limits.** They protect you from a loop of agents that open agents.

- On this computer, agents can open at most 10 agents in 10 minutes, and at most 20 that are not over at the same time. A new one beyond these is refused, and the agent is told to go on without it or to ask you.
- From a remote host, agents can open at most 10 agents in 10 minutes, and none while that host has 20 agents that are not over. Your own agents on the host count toward these 20.
- Your own opens are never refused, and on this computer they are not counted. That means an agent you open in the app, or with `yard new` in your own shell.
- An app, or `yard new`, that is started inside an agent's terminal counts as that agent. So the limit applies to it.
- The limit is not a wall either. An agent runs as you, so it can get around the limit.

**OpenCode.** An agent cannot open an OpenCode agent. The refusal says: "An agent cannot open an OpenCode agent. Name another one with --agent, or ask the owner to open it in Switchyard." You can open an OpenCode agent yourself. [OpenCode](opencode.md) explains why.

**Hosts.** A host needs Switchyard 0.1.20 or newer before its agents can open other agents.

## Plan and Timeline

Both screens show what the agents are doing. Neither one holds an agent back.

**The Plan.**

- **All agents** shows the whole plan. "Waits for you" lists what needs you, with a count. On KDE and GNOME, "Where a step comes from" lists the sources of the steps, with a count for each.
- **One agent.** Choose an agent on the left to see only its work: "Waits for you", "Failed", "Now", "Next" and "Done".
- There, "Ask for its plan" asks the agent to state its plan, and "Open agent" opens the agent. "Show changes" shows what changed in the whole plan since you last looked.
- "Mark all as seen", or "Mark as seen" under "All agents", clears the list of changes, for all agents. The list is also cleared when you leave the Plan after you looked at "All agents". Looking at one agent does not clear it.
- Under "All agents", "Show finished" and "Show hidden" add what is finished and what you have hidden. The Mac shows "Show hidden" only when something is hidden.

**How an agent reports its plan.** An agent is told the command at its start, unless you switch off "Let agents state their plan" in Settings. An OpenCode agent that starts without a first message is not told. An agent states its whole plan with `yard plan set`, which reads JSON on stdin. Each step has an id, a title and a state: `todo`, `running`, `waiting`, `done`, `failed` or `skipped`. A step that waits for you has `"waiting_for":"you"`. Sending the plan again replaces the earlier one. Then:

- `yard plan step ID STATE`, with `--note TEXT` or `--waiting-for TEXT`, changes one step.
- `yard plan show` prints the plan that Switchyard holds for the agent.

An agent that states no plan still appears on the Plan: under its project, with a goal of its own that holds what Switchyard sees.

**The Timeline.** It shows when each agent worked.

- Choose a range: "6 hours", "24 hours", "7 days" or "30 days".
- Each agent has one bar. The bar shows when it worked, when it waited for you, and when it was idle. The legend names are: "worked", "waited for you", "finished, idle", "failed", "at a limit" and "in review".
- Long times in which nothing happened are folded.
- Choose a part of a bar to see what happened. "Open the agent" opens the agent, if it still exists.

## When something ends

**Stop.** Quitting Switchyard or installing an update stops the agents that are running. When agents are working, a dialog says so first: "NAME is working. Quitting stops it." The conversations are kept. When Switchyard starts again, each agent comes back with its conversation, and waits for you. Quitting also ends the open terminals, and the question before quitting counts them too.

- An agent that was cut off in the middle of its work shows "Continue". Press it to go on. The agent does not continue on its own.
- An agent that could not be resumed is failed. Press "Retry" to try again.

**Finish.** "Finish..." on the agent's page asks what happens to the work. The words differ a little between the apps. Each step is optional, and Settings has the defaults, under "Finishing work" ("Finish defaults" on GNOME):

- **Open a draft pull request.** This pushes the agent's branch and opens the pull request on GitHub.
- **Comment** on the ticket or thread, with a summary and the link of the pull request.
- **Remove the worktree.** A worktree with changes that are not committed, or with other work that would be lost, is kept, and you are told why. A worktree that is already gone is not mentioned. The branch stays.
- **Export** the plan, decisions and summary to Obsidian.

Press "Finish". The agent stops. With an open pull request it goes to Review, and it is done by itself once the pull request is merged or closed. Without one, or when it is already merged or closed, the agent is done at once.

**Remove from list.** An agent that is done or failed stays on the list until you press "Remove from list". This does not delete its worktree or its folder.

**Finish & discard.** A scratch agent has this instead of "Finish...". **It deletes the scratch folder with everything in it, and this cannot be undone.** To keep the work, use "Graduate to repo..." first: it moves the folder to a new repository.

**The notice "Switchyard cannot see what this agent does".** This is for OpenCode agents. Switchyard does not see the agent, so it cannot tell you what the agent is doing. The agent runs, and the notice says so.

- The notice reads "It runs; answer it in its terminal." Go to the agent's terminal and answer there.
- If the first message could not be sent, the notice says: "Your first message was not sent: type it in its terminal."
- The notice goes away when Switchyard sees the agent again, or when the agent's run ends. Wait for that, or check the terminal.
- The notice is exact only for agents that a `yard` of 0.1.30 or later started. On a remote host, update Switchyard there, or the notice may not match what the agent does.
