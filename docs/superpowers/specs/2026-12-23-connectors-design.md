# Connecting Jira, GitHub, Slack and 1Password

**Why.** The token fields take a value and say "Configured", whether it works or not. Site and email are elsewhere with a
save of their own, a token with a line break is refused with a riddle, and a wrong Jira token shows an empty Inbox without
an error. (Owner, 2026-12-23: "built very poorly. Rebuild it."; design approved the same day.)

**Goal.** One card per service that says whether it really works. What belongs together is entered together and is
checked with the service before it is saved.
**Not a goal.** OAuth sign-in. Reading a saved token back.

## What the owner sees

**Settings, Sources:** a card each for Jira, GitHub and Slack. **Settings, Credentials:** the same card for 1Password.

| State | Card | Buttons |
|---|---|---|
| `not_set` | ○ Not connected | Connect… |
| `connected` | ● Connected as NAME · PLACE | Edit, Disconnect |
| `refused` | ▲ the reason, for example "GitHub no longer accepts this token." | Replace token, Disconnect |
| `incomplete` | ▲ "Connected as NAME, but it may not read SCOPES." | Replace token, Disconnect |
| `unreachable` | ▲ "Slack cannot be reached. Last worked 14:05." | Check again, Edit, Disconnect |
| `unchecked` | ○ Saved, not checked yet | Check now, Edit, Disconnect |

The state is told by shape and words, not by colour alone. The switch that turns a source on is on its card, and so are its other options
(Jira: JQL; Slack: what is shown). Connecting a source turns it on.

**The form** (a sheet; one for all services):
- Jira: Site, Email, Token. GitHub, Slack, 1Password: Token. The first empty field has the keyboard.
- Token: hidden, with a Show button for what is typed now. White space and invisible characters are left out while pasting.
- Site takes what is pasted: `https://team.atlassian.net/jira/your-work` becomes `team.atlassian.net`. A word without a dot gets `.atlassian.net`.
- A link opens the page where the token is made, and one line names the permissions it needs.
  - Jira: https://id.atlassian.com/manage-profile/security/api-tokens ("Create API token", without scopes)
  - GitHub: https://github.com/settings/tokens/new?description=Switchyard&scopes=repo
  - Slack: https://api.slack.com/apps?new_app=1&manifest_yaml=… with a manifest that holds the user scopes; then "Install to workspace" and copy the User OAuth Token
  - 1Password: https://developer.1password.com/docs/service-accounts/get-started
- **Check and save** signs in first. While it does, the button shows it and Cancel works. A refusal is shown under the field it is about,
  what was typed stays, and nothing saved before is changed. Only when the service cannot be reached is there also "Save without checking".
- Edit keeps the saved token when the token field is empty ("Leave empty to keep the present token").
- **Disconnect** asks once, deletes the token, turns the source off, and keeps site, email and JQL. Items in the Inbox stay.

**JQL:** its own field on the Jira card with **Test**: "Finds 23 tickets" or what Jira says is wrong. Empty: the default is filled in.

**Inbox:** when a source that is on is `refused`, `incomplete` or its query is wrong, a row at the top says it with a button to the card. An
empty Inbox never hides a problem.

**Values under Credentials:** Show button; line breaks at the ends are cut, nothing inside is changed (keys have lines).

## Facts, tested on 2026-12-23 with made-up tokens
- Jira `GET /rest/api/3/myself`: 401 for a wrong login. **A search with a wrong login gives 200 and no issues.** A site that does not exist: 404 with an
  HTML page. `POST /rest/api/3/search/approximate-count {jql}` gives `{"count": n}`; a wrong query gives 400 with `errorMessages`.
  A token made "with scopes" does not work on the site's own address: 401. Say so in the refusal.
- GitHub `GET /user`: 401 "Bad credentials"; `x-oauth-scopes` lists the scopes of a classic token and is missing for a fine-grained one.
- Slack `auth.test`: 200 with `{"ok":false,"error":"invalid_auth"}`; also `token_revoked`, `token_expired`, `account_inactive`, `missing_scope`.
  `x-oauth-scopes` lists the scopes. A bot token (`xoxb-`) cannot search: say that the User OAuth Token is needed.
- 1Password: `op vault list --format json` with `OP_SERVICE_ACCOUNT_TOKEN`; the place is "N vaults". `op` missing: say so, it is no refusal.

## Contract (all additive)

`connectors.list` → `[{name, is_set, state, account?, place?, problem?, missing?: string[], checked_at?, worked_at?}]`; `state` as in the table.
`connectors.connect {name, token?, site?, email?, unchecked?: bool}` → the entry of `connectors.list`.
- Checks, then saves token, site and email together, turns the source on. Without `token`: the saved one is used.
- `unchecked: true` saves without asking the service.
- -32011 refused, `data: {field: "token"|"site"|"email", reason}`; `message` is the sentence to show. Nothing is saved.
  A wrong Jira login cannot tell email from token: `field: "token"`, the sentence names both.
- -32012 the service cannot be reached; `message` says why. Nothing is saved.
- Missing permissions are no refusal: it is saved, `state: incomplete`, `missing` names them.
`connectors.check {name}` → the entry, after asking the service with the saved token.
`connectors.disconnect {name}` → the entry.
`connectors.test_query {jql}` → `{count}`, or -32011 with `field: "jql"`.
`connectors.set_token` stays for `yard connector` and older apps; it saves without a check and the state becomes `unchecked`.
Event `connectors_changed {}` when an entry changed. An app that does not know it ignores it.

- Each poll of the Inbox updates the state: a login that is refused, a service that cannot be reached, a success. One failure to reach a service
  changes a `connected` entry only after the third time in a row. A notice is sent once when a source becomes `refused`.
- `account`, `place` and the times are stored (they are no secret), so a card is right at once after a start. Tokens never appear in answers, errors, logs or `Debug`.
- The token goes only to the service it belongs to; for Jira to the site the owner typed, over https, and never along a redirect to another host.
- `settings.save` of an app that opened its settings before a connect must not put the old site or email back: the app takes them over
  after connecting, and no longer sends fields that the card owns when the owner did not change them.

Settled while Core was built:
- Cancel is closing the connection `connectors.connect` was called on, so an app makes that call on a connection of its own.
  Core then saves nothing.
- A token that is missing or empty in `connectors.connect` means the saved one; a missing `site` or `email` means the stored
  setting. Core also reduces a pasted site to its host and adds `.atlassian.net` to a word without a dot.
- A connected `jira` entry with a `problem` says that its JQL is wrong.
- `missing` is `repo` for GitHub, and for Slack `search:read`, `todos:read`, `reactions:read` for the types that are on.
  `chat:write` is not reported.
- `account` and `place` of 1Password: `service account` and `N vaults`.
- The notice has the kind `connector_refused` and `connector`, the name of the connector. `connectors_changed` follows a change of anything but the two times.
- `connectors.check` and an entry that is not `connected` turn `unreachable` at the first failure.
- `connectors.test_query` without a connected Jira: -32011 with `field` `token`, `site` or `email`.
- A change of `jira_base_url` or `jira_email` by `settings.save` makes the `jira` entry `unchecked`.
- `connectors.connect` with the saved token, when another call disconnected it during the check: -32011, `field: "token"`.
- Limit: Core cannot tell an old value in `settings.save` from a changed one. An app released before this contract sends
  every field, so one that opened its settings before a connect in another app puts the old site, email and
  `enabled_sources` back.
