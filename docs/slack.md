# Slack intake: saved items and reaction scopes

Checked against docs.slack.dev (Dec 2026). Closes design open question 3.

## What is fetched

Settings choose the types (`slack_mentions`, `slack_saved`, `slack_reactions`, all on by default) and how old a mention may be (`slack_mention_days`, default 7, 0 is no limit). A type that is off makes no request; with mentions and reactions both off, `auth.test` is not called either. See "Slack items in the inbox" in api.md.

## Saved items

- `stars.list` (`stars:read`, user token) is deprecated since March 2023. It still answers but does not list new saves, so Switchyard does not use it.
- The replacement is `todos.list` (user token, scope `todos:read`, Tier 3). `status` is `pending|completed|snoozed|all` (Switchyard asks for `pending`), `limit` 1 to 50, cursor paging via `response_metadata.next_cursor`. Each todo has `id`, `title`, `status`, `date_created`, `source_type`; message-backed todos add `channel_id`, `message_ts`, `permalink`.
- Gaps: the response has a `title` only, no full message body. The method returns `feature_not_enabled` on workspaces without it and `enterprise_is_restricted` on Enterprise Grid. In those cases (and on `missing_scope`) intake skips saved items and keeps polling mentions and reactions. Todos created by hand have no message, so they are inbox items without a permalink and cannot receive a comment-back.

## Mentions

`search.messages` with query `<@USERID>` (user token, scope `search:read`, Tier 2, `page` and `count` up to 100). Slack labels it legacy and recommends the Real-time Search API (`assistant.search.context`); that API is built for app-level assistant use, so v1 stays on `search.messages`. Revisit if Slack retires it.

With a day limit the query also carries `after:YYYY-MM-DD`. Slack leaves the named day out and reads it in the user's time zone, so Switchyard names the day two days before the limit, then drops older matches by their `ts`. Results are newest first, so paging stops after a page that has only older ones.

## Trigger emoji

`reactions.list` (user token, scope `reactions:read`) lists the token owner's reactions with cursor paging. Intake keeps `message` items whose `reactions` array contains the trigger emoji with the owner among `users` (requested with `full=true`). The list gives no permalink, so `chat.getPermalink` is called for each match.

## Comment back

`chat.postMessage` with `thread_ts` (user token, scope `chat:write`), posting as the user.

## Scopes to request (user token scopes)

`search:read`, `todos:read`, `reactions:read`, `chat:write`. Add `channels:history`/`groups:history`/`im:history` only if the app later fetches whole threads.

Connecting checks the token with `auth.test`, whose `x-oauth-scopes` header lists its scopes. The entry is `incomplete` when a type that is on lacks its scope (`search:read`, `todos:read`, `reactions:read`); `chat:write` is only for comments and is not reported. A bot token (`xoxb-`) is refused: it cannot search.

## Not verified here

No live workspace was available. Response field names for `todos.list` come from the docs, not from a real call; verify with the owner's token before relying on them.
