# Answering an agent's question from the orange bar

**Why.** The bar says "Has a question" whenever a turn ends, also when nothing was asked, and never shows the
question. The owner cannot tell what is asked or where. (Owner, 2026-12-23; approved the same day.)

**Goal.** The bar says what the agent wants. A click opens an orange dropdown over the terminal with the question,
the answers as buttons, a text field, and "Show in terminal".
**Not a goal.** Any rule about what an agent may do. A hook gives an answer only after the owner clicked it. Nothing is
answered, refused or held back by Switchyard itself, and the terminal can always be used instead.

## What the owner sees

| Situation | `question.kind` | Bar |
|---|---|---|
| a permission | `permission` | "Wants to run a command" / "Wants to edit a file" / "Wants to use X" |
| Claude's AskUserQuestion | `choice` | the first question itself |
| a plan to approve | `plan` | "Has a plan for you" |
| the turn ended with a question | `message` | that question |
| the turn ended, nothing asked | none, `waiting_reason: question` | "Finished, your turn" |
| something Switchyard has no text for (trust dialog, login) | none, `waiting_reason: terminal` | "Asks something in its terminal" |

- The whole bar is the button, with an arrow that turns. The dropdown hangs from the bar, over the terminal, which
  keeps its size. It is as high as its content, at most 60 % of the terminal area, then it scrolls; the answers stay in view.
  It is not opened by itself. The side panel and the dropdown are not open together: opening one closes the other.
- **permission**: what it is for, the command or the file (monospace, plain text), `Yes`, `No`, text field.
  Text means "no, do this instead"; the field says so.
- **choice**: each question with its options (label, description) as buttons, several when `multi`, and a field for an own
  answer for each. One question with one choice is sent by the click; otherwise `Send` is enabled when all are answered.
- **plan**: the plan, `Yes, auto mode`, `Yes, ask me about edits`, text field for what to change.
- **message**: the end of the message with the question; `Yes`, `No` only when it can be answered with them (a rule on the
  first word of the question: do, does, did, is, are, was, should, shall, can, could, would, will, want, may); text field.
- **Finished, your turn**: the last message and the text field. Sidebar and notifications use the same words as the bar.
- Escape closes the dropdown while the keyboard is in it. Another agent, or the end of its question, closes it.
  Text that was typed and not sent stays for that question while the app runs.
- An answer belongs to the question that was on screen when the owner clicked. If another one has taken its place by the time it is sent, nothing is sent.
- The terminal gets the keyboard only when the owner closed the dropdown or gave the last answer. When it closes because the question ended elsewhere, the keyboard
  goes to the bar, so that the rest of a sentence never lands in the terminal.
- An answer that failed never opens the dropdown again. When it is closed, the bar says "The answer was not sent".
- In a text field Return sends, as in the terminal; Shift+Return makes a new line. Return in an empty field does nothing. While an input method composes, Return belongs to it.
- When more than one question is open (subagents), the oldest is shown, with "1 of 3". After an answer from the dropdown
  it stays open and shows the next one ("2 of 3"), and closes after the last. The next one's buttons and Return take effect
  only after half a second, and only for a press that began after it appeared; no text or selection is carried over. A
  question that arrives after the dropdown closed, or follows one answered in the terminal, does not open it.
- After a click the buttons are disabled until the question is gone. If it could not be delivered, the dropdown says so in a
  sentence and offers "Show in terminal".
- **Show in terminal** closes the dropdown, gives the terminal the keyboard, and scrolls: to the bottom for a dialog that is
  open; for a message, to the line where the question begins, found by its text; to the bottom when it is not found.

## Facts, tested on 2026-12-23 with Claude Code 2.1.357 and Codex 0.163.0

Claude:
- `PermissionRequest` fires for permissions, `AskUserQuestion` and `ExitPlanMode`, at once, with the whole `tool_input`,
  without `tool_use_id`. **Its dialog is shown and can be answered in the terminal while the hook still runs.**
- `allow` answers yes. For `AskUserQuestion`: `updatedInput` = the input plus `answers` {question: text}; free text is
  accepted; several choices joined with ", ". For `ExitPlanMode`: `updatedInput` = the input; with `updatedPermissions`
  `[{"type":"setMode","mode":"auto","destination":"session"}]` it goes on in auto mode.
- `deny` with `interrupt: true` ends as "No" in the terminal does: an `Interrupt` event, then the prompt.
- **Text in `message` of a deny is not followed: Claude says it did not come from the user.** So text is typed into the terminal.
- `No` or Escape in the terminal: the hook gets SIGTERM at once. `Yes` in the terminal: the hook is told nothing and
  runs on; `PostToolUse` comes only when the command ends.
Codex:
- **While its `PermissionRequest` hook runs, its terminal shows no dialog.** The hook must return at once, as today.
- The dialog comes only after **every** hook has ended, also the owner's own (iTerm's status hook takes 2 s and more). A key
  pressed before that is lost without a trace, and Codex goes on waiting.
- Then its dialog takes `y` for yes; Escape for no, followed by an `Interrupt` event and the prompt.

## Contract

`Session.question` (omitted when none): the oldest open question.
`{id, kind, title, text, detail?, yes_no, questions?: [{question, header, multi, options: [{label, description}]}], from?, dialog?, dialog_command?, position, count, asked_at}`
- `title`: the bar's words. `text`: what is asked, shown whole. `detail`: command, path or the like. `yes_no`: offer Yes and No.
- `from`: the kind of subagent that asks. `id` is new for every question.
- `dialog` (Codex): the terminal takes the answer only once this text is in the last lines of its screen. See "Before a key is typed".
- Texts are capped at 16 KB each, `detail` too, and marked with "…" when cut. They are plain text everywhere.

`waiting_reason` keeps its values: `terminal` while a `permission`, `choice` or `plan` is open, else `question`.
An app without `question` works as before.

| `kind` | `title` | `text` | `detail` | `yes_no` |
|---|---|---|---|---|
| `permission` | "Wants to run a command" / "Wants to edit a file" / "Wants to use X" | the call's description, else the title | the command or file path, else the input as JSON | true |
| `choice` | the first question | the first question; all are in `questions` | | false |
| `plan` | "Has a plan for you" | the plan | | false (the buttons follow from the kind) |
| `message` | the question's sentence, without Markdown marks; the terminal is searched for it | from the question's paragraph to the end of the message | | by the question's first word |

The keys of `choices` are the texts in `questions[].question`; the app joins several labels with ", "; every question
needs an answer. `count` is the questions that ended since none was open plus those that are open, `position` is those
that ended plus one: "1 of 3", then "2 of 3".

`sessions.answer {id, question_id, answer}` → `{type: Step[]}`
- `answer` is one of `{"yes":{}}`, `{"yes":{"mode":"auto"}}`, `{"no":{}}`, `{"choices":{"<question>":"<text>"}}`, `{"text":"…"}`,
  `{"in_terminal":{}}` (the owner answered there; Core only forgets the question).
- For "Finished, your turn" there is no question: `question_id` is null and only `text` is allowed.
- -32009 when that question is not open any more, -32010 when no hook waits for it, -32602 for an answer that does not
  fit the kind (`yes` for a `choice`, `text` for one too, `mode` for anything but a plan). Nothing is delivered then.
- `Step`s are what the app now types into the agent's terminal, in order: `{"key":"y"|"escape"|"enter"}`, `{"paste":"…"}`,
  `{"wait":"prompt"}` (wait until the session has `waiting_reason: question` and no `permission`, `choice` or `plan` open, at most 5 s; else stop
  and say that the text was not sent). Core decides the steps, so the three apps do not each know the CLIs.

| | Claude | Codex |
|---|---|---|
| yes, choices, plan | through the hook, no steps | `y` |
| no | through the hook with `interrupt`, no steps | `escape` |
| text to a permission or plan | as no, then `wait`, `paste`, `enter` | `escape`, `wait`, `paste`, `enter` |
| text, yes or no to a message | `paste`, `enter` | `paste`, `enter` |

- Claude without a waiting hook (older Runner, hook timed out, Core restarted): `sessions.answer` gives -32010 for yes, no and
  choices; the dropdown then offers only "Show in terminal".
- `paste` is a bracketed paste: a line break in the text does not send it.
- The app that has the agent's terminal types. With the terminal elsewhere, steps cannot be carried out: the text field and
  Codex's buttons are disabled, with the reason.

**Before a key is typed (Codex).** With `question.dialog` the app first waits until the last five lines of the screen that are not empty hold
that text, compared by letters and digits only, in any case, joined over line ends. Only then it calls `sessions.answer`.
- Codex can ask for several commands at once; it shows one dialog after the other, in the order in which the hooks end, which need not be
  Core's (tested with 0.163.0). Its dialog has the command in a line that starts with `$ `. So for a command Core sends
  `dialog_command`, its first line. The dialog has a header, "Would you like to run the following
  command?" or, for an edit, "Would you like to make the following edits?". A long command can push the header and the `$ ` line off the screen (tested).
  - The header is the last line on the screen that begins with "Would you like to". If there is one: with `dialog_command` it must hold "run the following
    command", without it (an edit, another tool) it must not. If there is none, this rule says nothing.
  - With `dialog_command`: take the last line that starts with `$ `, below the header if there is one. What follows on that line must be the beginning of
    `dialog_command` (never more than it), and that line joined with the ones below it must begin with `dialog_command` (its first 120 characters). Compared
    without white space, but with every other character: `rm -rf build` is not `rm -rf build/cache`, and `./tmp` is not `/tmp`. If a header is on the screen and no such line, it does not
    fit; if neither is there, only "esc to cancel" counts.
  If it does not fit, it is the dialog of another question: go on waiting. The same goes for `in_terminal`.
- While it waits the dropdown shows that it is sending. The question stays open in Core, so the bar stays too.
- After 15 s without it nothing is sent, and the dropdown says: "The question has not appeared in the terminal yet. Nothing was sent." The typed text is kept.
- If the question ends meanwhile, or the owner leaves for another agent, nothing is sent.
- A key press of the owner counts as `in_terminal` only while that text is on the screen.
- The next question follows the same rule. Claude needs none of this: its hook takes the answer at once, also while other hooks run.

**The waiting hook (Claude only).** `yard hook event` delivers the event as today, then, for a `PermissionRequest` of Claude,
asks `hook.answer {session_id, question_id}` (the id is in the answer of `hook.event`) again and again (each call at most 20 s) until there is an answer, the
question is gone, or Core does not know the call; then it prints the answer or nothing and ends with 0. The hook's own timeout
is 24 hours. A Core that restarts or is away: nothing is printed, the terminal still has the dialog. SIGTERM: Core is told the question is over
(`hook.answer` with `over: true`). `hook.answer` answers `{}` (ask again), `{"gone": true}` or `{"output": …}` (what the hook prints). A held call ends when its connection
or the host's link closes: then no hook waits, and an accepted answer that was not yet handed out brings the question back.

**A question is over** when: it was answered; its hook got SIGTERM; `PostToolUse` or `PostToolUseFailure` of the same
agent with the same `tool_name` and `tool_input` came (without the `answers` Claude adds to `AskUserQuestion`; the end of
a call that was allowed from the app ends no other one); `UserPromptSubmit`, `Stop`, `StopFailure`, `Interrupt`, `SessionEnd` or the run's end came (for the main agent: all; with an
`agent_id`: that agent's); or the app said `in_terminal`. The session runs again when no question is open.
The app says `in_terminal` when, with a `permission` or `plan` open, the owner presses Enter, `y` or a digit in that terminal.

**A question in a message.** The last paragraph that is not a code block or a list of options after it: its last sentence that ends with "?"; within the
last 600 characters of the message. It can miss one or be wrong; the dropdown shows the message's end either way.

## Known limits
- A draft in the agent's prompt is sent together with a text from the dropdown.
- Codex's own multiple-choice questions reach no hook: "Asks something in its terminal" at most.
