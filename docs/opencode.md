# OpenCode agents

Switchyard can run OpenCode as an agent, next to Claude Code and Codex. The agent runs as OpenCode does when you start it yourself: with your OpenCode configuration, your logins and your environment.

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
- **Questions.** A permission question comes to Switchyard. **Yes** allows it once. **No** refuses it, and the agent is told "The owner said no.". You can also answer in the terminal. "Always" is only in the terminal.
- **Forms.** A form is answered in the terminal.
- **Child agents.** Agents that OpenCode starts are counted. The agent's turn is not over while one of them still works or waits for you.
- **Usage and cost**, as OpenCode counts them. A model without a price shows a cost of 0.
- **Rules** from `AGENTS.md`.
- **Remote hosts**, when OpenCode 2 is installed on the host and Switchyard there is up to date.

## Not yet

- Limits of a plan
- Search of conversations
- Steps and progress
- Skills and plugins
- Remote control
- Pictures in the first message
- The workers diagram and Core's short questions

## Ask before it acts

OpenCode runs commands and edits files without asking, unless your OpenCode configuration says otherwise. To make OpenCode ask before it runs a command or changes a file, add this to your OpenCode configuration:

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

An OpenCode agent can read the provider keys OpenCode stored for you and can approve its own permission requests. This is so without Switchyard too: the agent runs as you. A permission is a question, not a wall. Do not store a key on a computer where you run an agent you do not trust.

## When Switchyard cannot see the agent

Sometimes Switchyard cannot see what an OpenCode agent does. It then shows:

> Switchyard cannot see what this agent does. It runs; answer it in its terminal.

The agent goes on. Answer it in its terminal. If the agent had a first message that Switchyard could not send, the message says so, and you type it in the terminal.

## Small things

- After you type `/new` in the screen, **Continue** opens the older conversation, not the new one.
- Right after a resume, text that you type as soon as the screen looks ready may need a second Enter.

## Memory

Each OpenCode server uses about 130 MB while idle and about 265 MB after a turn. Five agents use about 950 MB for their servers.

## Updates

Core, `yard` and the apps are updated together, on hosts too.
