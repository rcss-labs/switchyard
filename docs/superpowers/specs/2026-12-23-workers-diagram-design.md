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
- Drag moves the picture, pinch or buttons zoom it, "Fit" shows everything; it opens at a size that can be read. After the
  owner has moved or zoomed, it no longer moves by itself.
- A click on a box shows the full task and the latest steps. The panel opens as wide as Diff; a button makes it
  fill the terminal area. The terminal still never changes its size.
- Alone: one box, and "No subagents or background work yet." Unreadable or unknown logs: one plain sentence.
- With more than 18 workers the oldest finished ones without running descendants fold into one "+N finished" box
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

## Layout rules

Settled while the Mac app was built (`SwitchyardKit/WorkersLayout.swift` and its tests); GNOME and KDE follow them.
Sizes are points at zoom 1.

**Which boxes.**
- The main agent is the worker `main`. A parent that is unknown, the worker itself, or part of a loop is `main`;
  a parent may come later in the list. A repeated `id` counts once. Nothing recurses on the depth of the tree.
- Folding starts above 18 workers not counting `main`. Finished (done, failed, stopped) workers whose whole subtree
  is finished are hidden, oldest first by the list order, a larger subtree from its youngest and deepest end, in
  steps of 6 until at most 18 workers are left, so the picture moves once for six finished ones. Running and waiting work and everything above it is never hidden, even beyond 18.
- Each parent that lost children gets one "+N finished" box as its first child; N counts all that is hidden there.
  It is dashed and cannot be clicked.

**Where.**
- Every box is 208 × 66. Siblings are 16 apart, a parent and its children 32, the picture has a margin of 20.
- A subtree is a block. The child blocks of a parent go into rows, in order, each row as wide as fits in three boxes
  (656); a wider block has a row of its own. Blocks in a row are top-aligned.
- One row: centred under the parent. Two or more: left-aligned after a rail of 16 at the left edge.
- The parent stands over the middle of the first and last box of its first row, kept inside its block.

**Lines** run from the parent's lower middle to the child's upper middle, in right angles, with corners of radius 6.
The first row: down 16, along, down. Later rows: down 16, along to the middle of the rail, down to 16 above the row,
along, down. A line to a running box is 2 wide in the accent; the others are 1 wide and grey, drawn first.

**View.** Fit is the whole picture, centred sideways, at the top, never larger than 1. It opens at the fit, but never
smaller than 0.7: then the main box is centred at the top and the rest is reached by moving; "Fit" still shows all. It follows the work until the
owner moves or zooms; from then on the main box stays where it is on screen. Zoom is 0.3 (or the fit, if smaller)
to 2; a button step is × 1.25 or × 0.8. Filling the panel keeps a held picture centred.

**A box** has three lines: the job (13, bold; regular when done), model or "Background" and time (11), and what it
does now or how it stands (11: Running, Waiting for you, Done, Failed, Stopped). The time reads `40s`, `6m`,
`1h 12m`. State marks, told apart by shape: running a filled dot (a gear for a command), waiting a question mark,
done a check, failed a crossed octagon, stopped a square in a circle. Done boxes have no fill and grey text.
The accessibility label is "job, state, started by parent".

