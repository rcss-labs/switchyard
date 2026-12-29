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

## Go on with another engine

An agent can go on with another engine. Claude Code, Codex and OpenCode are the three engines. Each engine has its own tab on the agent's screen. The first tab is the engine the agent started with. Going back to an engine opens its own conversation again.

This is most useful at a limit. When the plan's limit stops an agent in the middle of its work, you can go on with another engine at once. The agent keeps its name, folder, branch, ticket, pull request and plan.

**Tabs.** The tab bar sits right above the terminal. It is there even with one engine. Each engine has at most one tab, so there are at most three. Only one tab works at a time. The others are paused. You can read a paused tab, and you can continue in it.

**Going on.** Press "+" on the tab bar, and choose the engine. The agent's menu has the same choice, "Continue with another engine". "+" is not shown when every engine has a tab. An engine that is not installed, is too old or cannot run on that computer is shown disabled, with the reason.

**At a limit.** The line says so, with a button for each engine that can start:

```
Claude Code reached its limit. New at 18:40.
[Continue with Codex]  [Continue with OpenCode]
```

An engine whose own limit is known to be reached is offered last, with "New at" and the time beside its button, or "At its limit" when the time is not known. To wait, do nothing.

**While it works or asks you something.** Switchyard asks first:

> Claude Code is working. Switching stops it in the middle of its turn.

- **When it has finished** waits for the clean cutoff described under "Back to the preferred engine".
- **Switch now** stops the engine in the middle of its turn.
- **Cancel** keeps everything as it is.

An open question is closed without an answer, and the handover says so.

**The sheet.** Every switch opens a small sheet. It has an optional field, "Anything to add for Codex?", and the button "Continue with Codex". Whatever you write there goes into the first message of the new engine. Once for each engine, the sheet also says:

> The conversation of this agent is given to Codex and its provider.

**Paused tabs.** A tab that is not working shows its engine's conversation for reading. Commands and output are folded. The tab shows a bar:

> Claude Code is paused.

with the button "Continue here". When a limit stopped the engine, the bar also says "New at 18:40". You cannot type into a paused tab. "Continue here" is a switch like any other, with the same sheet and the same question.

**If the new engine does not start.** Switchyard checks first that the new engine can start on that computer. If it cannot, nothing is stopped. If it fails after that, its tab shows the failure, with "Retry". The other tabs keep "Continue here".

**What goes across.**

- The conversation of the agent is given to the new engine and to its provider. Switchyard writes the whole conversation to a history file, and the new engine starts with a first message that holds the essentials and names that file.
- Commands and subagents that the old engine left running end with it. The first message says so, and that the new engine starts again what it needs.
- The model's hidden reasoning is not carried over. It cannot be moved between engines.
- What belongs to an engine stays with it: its model choice, its permission mode, its "always allow" answers, its MCP servers and its skills.
- The name, folder, branch, ticket, pull request, plan, files, servers, notices and Finish are shared by all tabs.
- Usage and cost add up all engines. The usage screens show each engine's part under its own name.

**The history file.** Switchyard writes `.switchyard/handover-AGENT_ID.md` in the agent's folder, on the computer where the agent runs. It is made anew at each switch. It holds every message, every command with its input, and every output, in order, numbered. Git leaves it out, as it leaves out the other files there. Only your user account can read it, and agents run as you, so they can read it too.

- Text is whole where the engine's own record has it whole.
- What the record does not have is said in its place. Pictures and output that the engine itself shortened are marked.
- Subagents: their calls and results are in the file, their own conversations are not.

**If part of a conversation cannot be read.** Switchyard does not go on silently. It says what is missing:

> Not all of the conversation could be read:

followed by the list, with the buttons "Continue anyway" and "Cancel".

**Going on by itself at a limit.** Switchyard can switch the engine of an agent by itself when the plan's limit stops it. It is off as Switchyard comes. Only Claude Code and Codex report their limits to Switchyard. OpenCode does not; see "OpenCode tells no limits" below.

- **Settings.** In Settings, Agents, "Switch engine at a limit" turns it on or off. "Default priority" is the order: Claude Code, Codex, OpenCode as Switchyard comes.
- **Each agent.** The Info tab in the agent's right-hand menu has its own switch and its own order, under "Priority". It says which one applies: "From Settings" or "Set for this agent". "Set for this agent" comes with "Use the default", which takes the agent back to Settings.
- **Settings reaches agents that follow it.** An agent follows Settings, also when Settings change later, until you change something in its Info tab.
- **The order.** Every engine is in the list, the working one too. Take the tick away from an engine that is not to take over.
- **Turning it on** shows this once:

  > At a limit the conversation is given to these engines and their providers without a question.

  Under it comes the note of each ticked engine that has one. OpenCode's note is: "OpenCode runs commands and edits files without asking, unless its configuration says otherwise."
- **Which engine.** The first ticked engine in the order that is not the working one, and that can start on that computer. It must not be known to be signed out, nor known to be at its own limit. An engine that stopped at a limit is skipped until its reset has passed. Without a known reset, it is skipped for 5 hours.
- **When.** Only when a limit stopped the agent. Not for another error, and not for a warning that a limit is near.
- **None is left.** The agent waits. The notice says that no engine is left, which engine is new first, and when. The first ticked engine whose limit is over takes the agent, and that can be the engine that stopped. It is told to continue.
- **Many agents** that stop at one limit switch one after the other, 20 seconds apart. Before each switch, the limit of the next engine is checked again.
- **Typed text.** Switchyard does not switch while there is text at the prompt that you have not sent. It asks the app that has the terminal. If the app does not answer within 30 seconds, the text counts as there.
- **It does not switch** when part of the conversation cannot be read, or when the app has no terminal for the agent. The buttons on the limit line stay, and the notice says why.
- **When you turn it on** for an agent that already waits at a limit, that agent switches at once. A stop from before Switchyard or Core restarted is left to you, so that opening the app does not move many agents.
- **The new engine does not start.** Switchyard tries the next engine in the order, each once. When none starts, the agent goes back to the engine that stopped, as an interrupted agent with the buttons. The notice names the reasons. A question of the new engine before it begins, such as whether to trust the folder or a login, is not a failure. You get a notice that the question is in its terminal, and nothing else is tried.
- **What counts as a limit.** Each engine's limit is kept for each computer, not for each agent. So one agent's limit stop also counts for the others.

**Back to the preferred engine.** When the limit of an engine higher in the order is over, the agent goes back to it. This happens also when the engine the agent has now still has room. For example, Claude Code is first and stops at its limit. Codex takes over. Claude Code's limit is new at 18:40, so the agent goes back to Claude Code then.

- Only an agent that Switchyard moved by itself goes back by itself. An engine that you chose by hand, or that started the agent, stays until its next limit. "Stay with Codex", in step 2 below, works the same way.
- **The clean cutoff.** Nothing is stopped in the middle of a turn.
  1. When the reset has passed, Switchyard tells the working engine to finish the task it is on and to start no new one. It asks the engine to wait for the commands it left running in the background, or to say that they still run. It asks for a short account of what is done and what is left.
  2. The agent shows "Codex is finishing its task, then Claude Code goes on." with "Switch now" and "Stay with Codex".
  3. When the turn is over, the switch happens. For Claude Code, Switchyard also waits for the subagents it knows of. Commands still running in the background are ended with the engine, and the handover says so. The closing words of the engine are in the handover, word for word.
  4. The preferred engine is told to go on with what is left. When nothing is left, it is told to wait for you.
- **No time limit.** A long turn is waited for. An open question waits for your answer, also one at the end of a message. If the working engine reaches its own limit meanwhile, the agent moves at once.
- **An agent that is idle.** When the reset passes and the turn is already over, the agent moves within seconds. Nothing is sent to the preferred engine. Its conversation is opened and waits for you, so that idle agents do not use up the new limit.
- **Knowing the reset.** Switchyard takes the reset time from Claude Code's log, or waits up to 10 seconds for the status line. A reset time that is learned later still counts. When no reset time is known, a limit counts as over 5 hours after the stop.
- **When a limit counts as over.** The latest known reset has passed, and no newer figure shows a full window. If the engine is at its limit after all, it stops again, and Switchyard chooses the order again.
- **Text at the prompt** holds both the telling and the switch back until it is sent.
- The notice reads: "FIX-214 is back with Claude Code: its limit is over."

**OpenCode tells no limits.** Switchyard cannot tell a limit from another error in OpenCode. So nothing goes on by itself from OpenCode. The Info tab says so when OpenCode is ticked and is not the last:

> OpenCode tells no limits: nothing goes on by itself from it at its own limit.

**Agents on other computers.** The switch works for agents on a remote host when the host runs Switchyard 0.1.33 or newer. On an older host, the switch shows: "Update Switchyard on this computer to switch the engine."

**Which conversation counts.** After you type `/clear` or `/new` in a program, Switchyard follows the new conversation, and Continue opens the newest one. The older one is kept.

**There is no command for it.** The switch is made in the app. Nothing in the `yard` command line switches an engine in this version.

**Codex.** After `/fork`, Switchyard follows the fork, and a switch gives the turns from before the fork too. A `/new` or `/clear` in Codex in which you wrote nothing yet is not known to Switchyard: a restart opens the conversation before it.

**Tried and not tried.** Tried with the real programs: `/clear` in Claude Code, `/new`, `/clear` and `/fork` in Codex 0.163.0, and a switch from OpenCode 2.6.7 and back. A switch at a real limit has not been tried with real accounts, nor whether OpenCode takes a message while it is in the middle of a turn.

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
- An agent that is stopped at a limit, and that you end with `/exit`, is marked as interrupted, not done. So you can still go on with another engine. See [Go on with another engine](#go-on-with-another-engine).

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
