# A diagram of who works inside an agent

**Why.** An agent starts subagents and background work, and its terminal shows little of it. The owner
wants to see what is working, as a picture: boxes joined by lines, not a list (approved 2026-12-23).

**Goal.** A fifth icon in the strip, "Workers", opens a live diagram of the agent, its subagents, theirs,
and background commands. **Not a goal:** stopping or steering a worker. **It fails if** the picture jumps
around while work goes on, or if reading the logs slows an agent or Core down.

## Approaches

1. **A diagram from the logs the CLIs keep** (chosen). Needs nothing from the agent and also shows work that
   started before Switchyard looked. The log format is not official: a CLI update can break the diagram.
2. Hooks for the start and stop of a subagent. Official, but no command, no current step and no history, and
   every agent would run more hooks.
3. An indented list or a timeline. Rejected by the owner, who wants boxes and lines.

## What the owner sees

- One box for each worker: a state mark, the job, the model, how long it runs or ran, and what it does now.
- Lines from each worker to those it started; lines to a running box are highlighted.
- Running, done, failed and stopped look different, and not by colour alone. Done boxes fade and stay in place.
- The main agent is on top. A new box is added after its siblings, so the others keep their order.
- Drag moves the picture, pinch or buttons zoom it, "Fit" shows everything; it fits when it opens. After the
  owner has moved or zoomed, it no longer moves by itself.
- A click on a box shows the full task and the latest steps. The panel opens as wide as Diff; a button makes it
  fill the terminal area. The terminal still never changes its size.
- Alone: one box, and "No subagents or background work yet." Unreadable or unknown logs: one plain sentence.
- With more than 60 workers the oldest finished ones without running descendants fold into one "+N finished" box
  for each parent.

## Contract

`sessions.workers {id}` → `{supported: bool, workers: [Worker]}`. `supported` is false when the CLI's logs were not understood.

`Worker`: `id` (string; the main agent is `main`), `parent` (id or null for `main`), `kind`
(`main | subagent | command`), `title`, `role` (string or null), `model` (string or null), `state`
(`running | waiting | done | failed | stopped`), `started_at`, `ended_at` (RFC 3339 or null),
`activity` (one line of what it does now, or null). Ordered by start, `main` first.

`sessions.worker {id, worker}` → `{task: string or null, steps: [{at, text}]}`: the newest 30 steps, oldest first.

- A parent that is unknown becomes `main`. A worker that is not marked finished is `stopped` when the agent does
  not run. `main` is `waiting` when the agent waits for the owner.
- `title` at most 120 characters, `activity` and `text` at most 200, `task` at most 20 000.
- The app asks every 2 seconds, only while the panel is open. Core reads on the computer that has the logs, and
  only what was added since the last look.

## Order

Core and the Mac app at the same time, against this contract. GNOME and KDE after their side panel.
Everything goes into 0.1.7 (owner: no release before the panel and the diagram are in).
