# OpenCode agents

Switchyard can run OpenCode as an agent, next to Claude Code and Codex. The agent runs with your own OpenCode configuration, your logins and your environment. One thing differs from starting OpenCode yourself: [a repository's own OpenCode settings do not load](#a-repositorys-own-settings).

Switchyard needs **OpenCode 2**. It was tried with OpenCode 2.6.7.

## Set it up

1. **Install OpenCode 2** on the computer where the agent runs. For a remote host, install it on that host too. OpenCode 1 does not work with Switchyard. The check in **Settings, Agents** shows this message for it:

   > This is OpenCode 1. Switchyard needs OpenCode 2.

   If the program is not where Switchyard looks, set its path in **Settings, Agents**.

2. **Sign in to a provider** in OpenCode, in your own terminal:

   ```sh
   opencode auth login
   ```

   Switchyard never does this. It never reads a provider's key and never writes OpenCode's configuration. Settings shows only the names of the stored logins. If it says "No stored login. Providers in your OpenCode configuration are not listed.", that can be fine, for example when you use a local model.

3. **Choose a model** in your OpenCode configuration. See [Without a model of your own](#without-a-model-of-your-own).
4. Start an agent with **New agent** and choose OpenCode.

## How it runs

When an OpenCode agent starts, `yard run` starts a private OpenCode server on the computer, listening on loopback only (`127.0.0.1`). The server has a password that is made new for each run. The password is kept only in the environment of the server and of the screen. It is never written to a file, a log or a command line.

Then `yard run` shows OpenCode's usual screen in the terminal.

## What works

- **Start, the first message and continuing.** A later start opens the same OpenCode conversation.
- **State.** Switchyard shows whether the agent works or waits for you.
- **Questions.** A permission question comes to Switchyard. **Yes** allows it once. **No** refuses it, and the agent is told "The owner said no.". You can also answer in the terminal. "Always" is only in the terminal. Switchyard offers **Yes** only for a command it shows whole. Sometimes it knows only parts of a command: after a lost connection, when the agent was opened again while it asked, or when the command is more than 16 KB. It then says so and offers no Yes: answer Yes in the terminal.
- **Quick Yes.** A notification and the jump field offer **Yes** only for a short command: one line of at most 80 characters, shown whole. For anything else, answer on the card.
- **Wants permission.** When OpenCode asks on its own, the card says "Wants permission: NAME" and names what it is about. For example, a call that reaches a folder outside the project gives "Wants permission: external_directory" and names the folder. Such a question has no quick Yes.
- **At most 16 at a time.** Switchyard asks you about at most 16 permissions of one OpenCode agent at once. The others follow as you answer.
- **Follow-up messages.** A message to an OpenCode agent is sent once. When Switchyard cannot tell whether it arrived, it tells you: "Your last message may not have reached the agent. Look at the conversation before you send it again."
- **Forms.** A form is answered in the terminal.
- **Child agents.** Agents that OpenCode starts are counted. The agent's turn is not over while one of them still works or waits for you.
- **Usage and cost**, as OpenCode counts them. A model without a price shows a cost of 0.
- **Rules** from `AGENTS.md`, your own and those of the repository and the folders above it.
- **Remote hosts**, when OpenCode 2 is installed on the host and Switchyard there is 0.1.28 or newer. A host checks who may answer from 0.1.29 on; see [Keys](#keys).
- **Going on with another engine.** An OpenCode agent can go on with Claude Code or Codex, and the other way round. Use "+" on the tab bar, or "Continue with another engine" in the agent's menu. Switchyard reads the OpenCode conversation through OpenCode's own server, and the new engine gets it. Tried with OpenCode 2.6.7. See [Go on with another engine](agents.md#go-on-with-another-engine).

## Limits

OpenCode tells no limits: nothing goes on by itself from it at its own limit. An OpenCode agent gets no limit line. To go on with another engine, choose it by hand.

## Not yet

- Search of conversations
- Steps and progress
- Skills and plugins
- Remote control
- Being opened by another agent, see [Opened by an agent](#opened-by-an-agent)
- Pictures in the first message
- The workers diagram and Core's short questions

## A repository's own settings

OpenCode started by hand loads what a repository brings along, without a question: its `opencode.json` and its `.opencode` folder, with permissions, plugins, MCP servers, commands and skills. Under Switchyard these do not load, not in a worktree or a subfolder either. Your own configuration in `~/.config/opencode` loads as always.

The rules still arrive: Switchyard hands OpenCode the `AGENTS.md` files of the folder and of the folders above it, up to your home folder, or up to the root of the repository when the folder is not under your home. Where a folder has no `AGENTS.md`, its `CLAUDE.md` is used, unless `OPENCODE_DISABLE_CLAUDE_CODE` or `OPENCODE_DISABLE_CLAUDE_CODE_PROMPT` is set. A file of more than 512 KB is left out. Switchyard looks for them when the agent starts: a file made later counts from the next start on.

If you want a repository's plugin, MCP server or permission rule, put it into your own configuration. If you set `OPENCODE_CONFIG_CONTENT` yourself, Switchyard adds the rules to it. It can do so only when the text is JSON without comments.

## Opened by an agent

An agent can open other agents with `yard new`, but not an OpenCode agent, because OpenCode asks nothing by default. It is told to name another kind or to ask you. This also holds when OpenCode is the default agent of the repository or of Switchyard.

The same holds when a process of an agent uses `yard new` or the API.

This closes the usual ways and is not a wall: an agent runs as you and can do what you can do.

The page of an agent says how it was opened. **Opened by the agent NAME** means another agent opened it. **Not opened in the app** means it was started outside the app, for example with `yard new` in your own shell. Switchyard sends no notice for that.

The agents that agents open have limits, see [Agents that open agents](agents.md#agents-that-open-agents).

## Ask before it acts

OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise. Switchyard says so on the page of every OpenCode agent, however the agent was started, and `yard new` says so when it starts one. To make OpenCode ask before it runs a command or changes a file, add this to your OpenCode configuration:

```jsonc
{
  "permissions": [
    { "action": "shell", "resource": "*", "effect": "ask" },
    { "action": "edit", "resource": "*", "effect": "ask" }
  ]
}
```

## Without a model of your own

If your OpenCode configuration does not set a model, OpenCode may use its own hosted model, and your text goes there. Switchyard says so once for each agent, with this message:

> This turn went to OpenCode's hosted model, not your configured one.

It does not stop the turn. To use your own model, set `model` in your OpenCode configuration, with the provider and the model's id:

```jsonc
{
  "model": "provider/model-id"
}
```

## Keys

An OpenCode agent can read the provider keys OpenCode stored for you, and it can approve its own permission requests at OpenCode's own server. This is so without Switchyard too: the agent runs as you. A permission is a question, not a wall. Do not store a key on a computer where you run an agent you do not trust.

Switchyard itself refuses an answer that comes from a process of an agent, from 0.1.29 on; on a host, when Switchyard there is 0.1.29 or newer. It cannot refuse every program that runs as you.

## When Switchyard cannot see the agent

Sometimes Switchyard cannot see what an OpenCode agent does. It then shows:

> Switchyard cannot see what this agent does. It runs; answer it in its terminal.

The message goes when Switchyard sees the agent again, or when its run ends. It is exact only for agents that a `yard` of 0.1.30 or newer started; see [Updates](#updates).

The agent goes on. Answer it in its terminal. If the agent had a first message that Switchyard could not send, the message says so, and you type it in the terminal.

## Small things

- On a Mac, **Stop** ends what an OpenCode agent started, its server too. A program that leaves the program that started it within half a second can still go on running after **Stop**.
- After you type `/new` in the screen, Switchyard follows the new conversation, and **Continue** opens it. The older conversation is kept. A `/new` typed while Switchyard is not running is not heard.
- Right after a resume, text that you type as soon as the screen looks ready may need a second Enter.

## Memory

Each OpenCode server uses about 130 MB while idle and about 265 MB after a turn. Five agents use about 950 MB for their servers.

A busy agent stays light: an event of more than 1 MB is left out, and Switchyard reads the next one.

## Updates

Core, `yard` and the apps are updated together, on hosts too. For OpenCode, the versions that matter are:

- A host starts an OpenCode agent only when its Switchyard is 0.1.28 or newer.
- A host checks who may answer a question only from 0.1.29 on.
- "Switchyard cannot see what this agent does" is exact only for agents that a `yard` of 0.1.30 or newer started.

Before you go back to an older version, finish your OpenCode agents first. An older version does not know them.
