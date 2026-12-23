# An Inbox that can be read

Approved by the owner on 2026-12-23 (layouts for Jira, GitHub and Slack, and that marked Slack conversations go to Claude or Codex for a summary).

**Why.** A Jira ticket was one block of text: "It doesn't look like the Jira ticket. You don't understand anything from it." Slack listed every message that mentions the owner. GitHub was "simply throwing words and text".

**Goal.** An item in the Inbox looks like the ticket, pull request or conversation it is. Slack holds only what the owner marked. **Not a goal:** editing tickets, writing comments, showing pictures.

## Approaches

1. **Core describes the item, the apps draw it (chosen).** Labels, facts and sections in one shape for every source (`ItemDetail`). Three apps stay the same and a new source needs no app work.
2. One layout per source in every app: nine views to keep equal.
3. The source's own web page in a view: needs a browser login in the app, and agents get nothing from it.

## Contract

Types in `crates/proto/src/model.rs`: `SourceItem.detail: ItemDetail?` with `type_label`, `subtitle?`, `chips[]`, `facts[]`, `sections[]` (each with `markdown`, `links[]` or `comments[]`, plus `count?`, `collapsed`, `note?`), `digest?`, `fetched_at?`. An empty section is not sent. An app skips what it does not know.

| Method | |
|---|---|
| `inbox.open {id}` -> `SourceItem` | Marks it seen, reads it whole from its source (limit 15 s), stores and answers it. When the source does not answer: the stored item, and `detail_error` next to it in words. Slack: the stored item, nothing is fetched. |
| `inbox.digest {id}` -> `SourceItem` | Slack only: `digest.state` becomes `working`, conversation and summary are made again. Answers at once; another source is -32602. |

- `inbox.list` leaves `detail` out except `type_label`, `chips` and `digest`, so a list stays small. `inbox_changed` follows when a summary is ready or failed; an open app then reads the item again.
- An app shows what it has at once (title, status, `body` as Markdown) and replaces it when `inbox.open` answers; the scroll position stays. An old Core answers -32601: then `inbox.mark_seen` and today's fields.
- `body` is Markdown for all three sources. Rewording by this update (plain text to Markdown, Slack titles) must not mark old items as changed or unseen.

## Markdown

Core sends no HTML. What an app must draw: headings 1 to 6, paragraphs, line breaks, bold, italic, strike, inline code, code blocks, links, nested bullet, numbered and task lists, tables, quotes, rules. Pictures are links with their name. Links open only after a click and only http, https and mailto, as today. Right-to-left text (Hebrew) is aligned by its own direction, paragraph by paragraph.

## Jira

`inbox.open` reads `GET /rest/api/3/issue/KEY` (`expand=names,schema`, only the needed fields). The list poll also asks for issue type and priority.

- Type; chips: status (tone by `statusCategory`: new neutral, indeterminate info, done good), priority, sprint (the active one; field found by its schema `com.pyxis.greenhopper.jira:gh-sprint`), labels.
- Facts: Assignee, Reporter, Parent, Due, Components, Fix version, Created, Updated. Only those that are set.
- Sections: Description; every custom text field that is filled and has formatted text (acceptance criteria and the like) under its own name; Subtasks (`2/5`); Linked issues (`blocks`, key, title, status); Attachments (name, size, link); Comments (the last 20, oldest first, `note` when there are more).
- ADF to Markdown covers: paragraph, heading, lists, taskList, decisionList, codeBlock with language, blockquote, panel (quote with a bold "Info", "Warning"...), rule, table, expand, mention, emoji, date, status, inlineCard, blockCard, media (name or "picture"), and all marks. Unknown nodes keep their text. Text that looks like Markdown is escaped.

## GitHub

- Pull request: subtitle "LOGIN wants to merge HEAD into BASE"; chips: why it is in the Inbox (review requested: attention; checks failing: bad), Draft, review decision, labels; facts: Changes ("6 files, +120 -34"), Milestone, Updated. Sections: Checks (failed first, then running; `count` "7/8 passed"; passed ones are only counted), Description, Reviews and comments (reviews with a decision chip, comments on lines with file and line, plain comments; by time; the last 30, `note` for more).
- Issue: chips state, labels; facts Assignees, Milestone, Opened by; Description; Comments.
- HTML in descriptions: comments are dropped, `<details>` becomes its bold summary and its text, `<br>`, `<b>`, `<i>`, `<code>`, `<a>`, `<img>`, lists and headings become Markdown, every other tag is dropped and its text stays. Code blocks are left as they are.
- A part that cannot be read (no permission) is left out with a `note`; the rest is shown.

## Slack

- Only messages the owner marked with the trigger emoji (`reactions.list`). Mentions, saved items and their four settings are gone; stored items of these types are deleted unless a session works on them. The trigger emoji stays a setting.
- **Conversation.** Message in a thread: the whole thread, at most 200. Otherwise the 15 messages before it, and its replies when it has any. Names from `users.info` (kept for the run), channel name from `conversations.info` when the token may; otherwise no name. mrkdwn becomes Markdown, `<@U1>` a name. Files are named.
- **Summary.** Headless Claude Code or Codex (the owner's default agent; the other when it is not installed), no tools, same runner as `workspace.suggest`, 90 s, at most two at a time. Claude uses `sonnet`. Asked for: `title` (what this is about, at most 90 characters), `asked` (what the owner should do), `context` (what happened before, decisions, open points), `links` (tickets, pull requests and pages named in it; only ones that are really in the conversation are kept). In the language of the conversation.
- **Item.** Title from the summary; chips none; facts Channel, From, Sent; sections What is asked, Context, Links, Original conversation (`collapsed`, the marked message `marked`). `body` is the summary as Markdown.
- **While it is made** the item is listed at once with the message as title and "Summarizing". **When it fails** the message and the conversation are shown, open, with the reason and "Try again".
- Made once per message, kept over a restart; work that a restart cut off starts again. A dismissed item or one with a session is not summarized by itself. Newest first.
- **Permissions**: `reactions:read`, `channels:history`, `groups:history`, `im:history`, `mpim:history`, `users:read` make the card `incomplete` when they are missing. Without the history of that kind of channel, the item shows the message alone and names the missing permission.

## What an agent gets

The brief holds title, link, facts and all sections as Markdown, comments and the original conversation included. When the item was never opened it is read first, at most 10 s; without an answer the agent starts with what is there.

## Look (all apps)

Top: source and type, number, "Open in ..." on the right. Title large. Chips in one wrapping row, coloured by tone (attention orange, good green, bad red, info blue, neutral grey). Facts in quiet label and text pairs, wrapping. Buttons. Then the sections with real headings, clear space between them, text at most about 760 points wide. Comments: name bold, time quiet, text below, thin line between. The marked Slack message has an orange edge. In the list: number, type, status chip coloured, title at most two lines, one quiet line of text without Markdown signs.
