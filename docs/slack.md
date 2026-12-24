# Slack intake

Checked against docs.slack.dev (Dec 2026).

## What is fetched

Only the messages the owner marked with the trigger emoji (setting `slack_trigger_emoji`). Mentions and saved items are not fetched.

`reactions.list` (user token, scope `reactions:read`, cursor paging with `limit` and not `count`, `full=true`) lists the owner's reactions. Intake keeps `message` items whose `reactions` hold the trigger emoji with the owner among `users`. The permalink is taken from the message, or asked with `chat.getPermalink`.

Slack does not say when a reaction was added, only when the message was sent. So Core keeps the marked messages of the last poll in `slack-marks.json` in its data folder, and only what is not among them is new. The first poll, and the first one with another account or trigger emoji, brings in nothing. That first poll reads the whole list, later ones at most 5 pages (usually 1,000 reactions of any kind); when there are more, no message is forgotten, so that an old one is not taken for new. Then a message that is marked again does not come back.

Slack refuses its own `next_cursor` with `invalid_cursor` when the page ended with a reaction that has a skin tone (seen on 2026-12-24). The page is then read again in another size, so that it ends elsewhere.

## The conversation around a marked message

- `conversations.replies` with the message's `ts` answers a thread's parent with all replies, and a reply with its `thread_ts`.
- A marked reply: the whole thread. At most 200 messages are kept: the first, the marked one and the newest.
- Otherwise: the 15 messages before it (`conversations.history` with `latest`, `limit=15`; newest first), the message, and its replies when it has any.
- Names come from `users.info` and are kept while Core runs. The channel name comes from `conversations.info`; without `channels:read`, `groups:read`, `im:read` or `mpim:read` there is none, and nothing else is missing.
- mrkdwn becomes Markdown (`&amp;` `&lt;` `&gt;` are the only escapes; `<url|label>`, `<@U>`, `<#C|name>`, `<!here>`, `<!subteam^ID>`, `<!date^...|fallback>`). Files are named, not shown.
- Without the history scope of that kind of conversation (`channels:history` public, `groups:history` private, `im:history` direct, `mpim:history` group direct) the item holds the marked message alone and names the scope.

How it is summarized: "Slack summaries" in api.md.

## Rate limits

History and replies are Tier 3 (50 or more a minute, up to about 1000 messages a call) for an app the workspace made for itself, which is what the owner installs. For apps distributed outside the Marketplace and created or installed after 2025-05-29 they are 1 call a minute with at most 15 messages. A 429 waits for `Retry-After` up to 60 seconds, as for every source.

## Comment back

`chat.postMessage` with `thread_ts` (scope `chat:write`), posting as the user.

## Scopes to request (user token scopes)

`reactions:read`, `channels:history`, `groups:history`, `im:history`, `mpim:history`, `users:read`, and `chat:write` for comments. For channel names: `channels:read`, `groups:read`, `im:read`, `mpim:read`.

Connecting checks the token with `auth.test`, whose `x-oauth-scopes` header lists its scopes. The entry is `incomplete` when `reactions:read`, one of the history scopes or `users:read` is missing. A bot token (`xoxb-`) is refused: it cannot list the owner's reactions.

## Not verified here

No live workspace was available. The fields of the `message` objects of `reactions.list` (`thread_ts`, `permalink`) and `needed` of a `missing_scope` error are not all in the method pages; verify with the owner's token.
