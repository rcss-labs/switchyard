# Routines

A routine is an agent that starts by itself at set times with a set prompt. It can be given [saved connections](servers.md#saved-connections), so that it reaches a server or a database while you are away.

An agent runs as you. Read [What this does not protect](#what-this-does-not-protect) before you give a routine a connection that matters.

## Make a routine

On the page **Routines**, give it:

- a **name** and a **prompt**, the first message of each run;
- a **schedule**: one or more weekdays and one or more times, or one date and time;
- an **agent**: Claude Code or Codex. A routine cannot start OpenCode;
- **where it works**;
- the **connections** it may use, from **Settings, Connections**.

A new routine is on. Nothing in the past runs: the first run is at the next time of the schedule. **Run now** starts a run at once, also of a routine that is off, and changes nothing in the schedule. You can have 100 routines.

### Where it works

- **A repository:** each run has a new worktree and branch.
- **A folder** that exists.
- **A folder of its own,** `routines/ID` below your scratch folder. It is the same for each run, so your tool asks only once whether to trust it, and the agent finds the notes of earlier runs. It stays when you delete the routine.

A routine can run on a host. With connections it runs only on the computer where Switchyard runs.

## When it runs

- Times are those of your computer, in its time zone at the moment. A time that the change to summer time skips runs at the first minute after the gap. A time that comes twice runs once.
- The terminals are in the app, so Switchyard must be open. A routine that is due while it is not says **Waits for Switchyard to open**. When you open it, it runs once, however many times it missed.
- While the run before is active, the new one is **skipped**. A run is active while its agent works or waits for you. An agent that has finished its turn and asks nothing does not hold up the next run.
- An agent that you close in the middle of its work counts as waiting. Later runs are skipped until you finish it.
- A routine that runs once is switched off after that run.

## What a run may do

The same as any agent. The permissions of your tool decide what it asks you about, and Switchyard changes none of them. If they do not allow `yard connect` or `yard query`, the run waits for you.

The agent of a run is an ordinary agent. It shows the routine's name, and it stays open until you finish or remove it.

## Connections of a run

Before a run starts, each chosen connection is looked at. No agent is made, and the run says **needs you** and names the connection, when one:

- was deleted from Settings;
- has no accepted key or certificate;
- holds back its password after a refused login;
- signs in with a password and has none saved;
- goes through a server that the routine does not also have.

Put it right and press **Run now**. A machine that cannot be reached is found by the agent, which says so.

A routine with connections and **a folder of its own** also needs you when the settings or instructions of the agent's tool in that folder are not the ones you accepted: `.claude`, `.mcp.json`, `CLAUDE.md`, `CLAUDE.local.md`, `.codex`, `.agents`, `AGENTS.md` or `AGENTS.override.md`. Such a file can start commands in the next run, and an earlier run or another agent may have written it. The run names what changed. Look at it, then press **Run now**, which accepts what you were told of. This also happens once after you choose "do not ask again" in a run, when your tool saves that in the folder. Notes in other files hold up nothing.

The agent of the run can use those connections and no other saved one. A connection that you add counts from the next run. One that you take out is taken from the agents of earlier runs at once, also in the middle of a run, and with it each database that goes through it. A connection that is open then ends within about 20 seconds.

**The access ends when the next run gets its agent,** or when you switch off or delete the routine. Switching it on again does not give it back: press **Run now** for a new agent. A next run that is skipped or needs you ends nothing, and neither does a routine that runs once and is off after its run. Until then you can go on with the last agent. The earlier agents stay open, without the connections. An agent also loses the access when it is finished or removed.

## Results

The newest 50 runs of a routine are kept, and any older one that is not over. If the file of the routines cannot be read, none runs, and Switchyard says where the file is kept.

| Result | Meaning |
|---|---|
| starting, running | The agent is being made, or works. |
| waiting | It waits for you: a question, a permission, an error, a limit of your plan, or an interruption. |
| finished | It ended its turn and asks nothing, or the agent is over. The start of its last message is shown. |
| failed | The agent could not be made, or it failed. |
| skipped | The run before was still active. |
| needs you | A connection has to be put right, or tool settings in the routine's folder changed. No agent was made. |

## Agents and routines

You can ask an agent on this computer to set up a routine. It uses:

```
yard routine list                 the routines, as JSON
yard routine connections          the saved connections: ids, names and kinds
yard routine add                  propose a new routine, as JSON on stdin
yard routine change ID            propose a change of a routine
```

`yard routine add --help` shows the form. **What an agent sends is a proposal.** It does nothing until you press **Approve**, which shows the prompt, the schedule, the place and the connections. A proposed change leaves the approved routine running as it was. The reason: a changed prompt would run with the access that you gave to the old one, and text that an agent reads could make it write one.

You get a notice for each proposal. 20 can be open at once. An agent cannot save, switch on, delete, run, approve or reject a routine.

## What this does not protect

The list of connections gives an agent access. It does not limit what the agent can do on your computer. An agent runs as you:

- it can run plain `ssh` to any machine that your own keys open, chosen or not;
- it can read your key store with your system's own tools, also the passwords of connections that it was not given;
- a program that hides that an agent started it can ask Switchyard as the app does, and so save or approve a routine, or change the saved connections;
- any agent on this computer can write into a routine's own folder or repository, and the next run reads what is there. Only changed tool settings in the folder of its own wait for you, and only with connections. Notes can still steer a run. Not looked at are what a link in the folder leads to, settings in the folders above it, settings of other programs, such as git, and what an agent that is still open writes while a run starts;
- Switchyard gives the password of a connection only to the agent that has it, but a program that leaves its own agent and pretends to be of that one is not told apart;
- with a connection, the agent can do there everything that the user on the server or database can do.

"Cannot reach what was not chosen" is true for `yard`, not for the computer. Give a routine a login that can do only what its work needs.

The passwords of saved connections stay in your key store until you delete the connection or press **Forget**.
