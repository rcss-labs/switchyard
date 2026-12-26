# Google Calendar: quiet in a meeting, one summary after it

**Status.** A proposal for the owner, written on 2026-12-26. Nothing is built. Everything here is the designer's call until the owner says otherwise.

**Why.** Many agents mean many notifications. In a meeting each one disturbs and none can be answered. The calendar knows when that is; Switchyard does not.

## What the owner gets

1. **Quiet in a meeting.** While a meeting runs, Core holds every notification. The counts in the tray and on the icon go on, and the app shows everything as always.
2. **One summary after it.** When the meeting ends: one notification that says how many agents wait, finished and failed, and opens the list.
3. **A word before it.** Ten minutes before a meeting, and only when agents wait: "Sprint review in 10 minutes. 2 agents wait for you." Answered now, they work through the meeting.
4. **The next meeting above the Inbox**, how long the owner is free until then, and a button that joins the call.

**Left out, and why**

| | Why |
|---|---|
| An agent that prepares for a meeting | An invitation can come from anyone on the internet, and Google puts it in the calendar. Its text would reach an agent that runs with the owner's rights. A later design, and only for events the owner accepted. |
| Writing to the calendar (blocking time for reviews, answering invitations, a status) | The write scopes let an app change and delete events. Nothing above needs one. |
| A calendar view, sorting finished work into free time | The row says how long the owner is free. More is a second calendar app. |
| Reminders for every meeting | Google Calendar sends them. |

**Goals.** No notification during a meeting, and none lost. A calendar that cannot be read holds nothing: the failure is noise, never silence. Several Google accounts, several calendars in each. Read only, by Google's own scopes.

**Must not happen**
- Notices held on the strength of an answer older than an hour.
- An event's title, guests or text in a log, a prompt or an agent's brief.
- A token or client secret outside the key store.

## Today in the code

- **Connections.** Jira, GitHub, Slack and Yumdrake keep one token each in the key store (service `switchyard-connector`). `connectors.connect` checks before it saves; every poll updates `ConnectorStatus`; a refused login sends one `connector_refused` notice and a row above the Inbox. AWS has several profiles, a loop, a call and a card of its own. Calendar follows AWS.
- **Inbox.** A `SourceItem` is work: seen, dismissed, "Start agent". A meeting is none of that, so it is no item and no `SourceKind`, but a row above the Inbox, where connection problems are.
- **Notices.** Core publishes `notice` events from twelve places, all through `EventBus::publish`. The apps only draw them. So one gate in Core holds for all three apps.
- **Quiet hours do not exist.** No setting, no code, nothing in docs/api.md. This design builds the first hold. Quiet hours by the clock could use the same gate later; they are not part of this.

## Signing in: three approaches

Facts are from Google's pages, read on 2026-12-26 (links under "Facts").

| | What it costs |
|---|---|
| **A. The calendar's secret iCal address** | Paste one link per calendar. No Google project, no sign-in. But: the link is a password that never expires. Switchyard must work out repeated events, exceptions and time zones itself, and a mistake means silence at the wrong hour. The feed does not say whether the owner declined. A Workspace admin can switch it off. |
| **B. The owner's own OAuth client (recommended)** | Once: about ten clicks in Google Cloud, then paste a client ID and secret. Then "Add account" opens the browser. Google works out repeated events and time zones, says what the owner answered, and enforces read only. Free. But: Google shows "Google hasn't verified this app" at each sign-in, and the project must be set to "In production", or the login ends every 7 days. |
| C. One client ID shipped with Switchyard, verified by Google | One click for everyone. But reading events is a sensitive scope: Google wants a home page and a privacy policy on a domain we own, a video, and up to 10 days of review. Until then the same warning and at most 100 users for the life of the project. A desktop client's secret ships in the program; Google says it is no secret. Somebody must own that project. |

**Recommendation: B now.** It gives correct meeting times, which this feature stands on. C is the same code with a client ID built in, for when Switchyard has users who will not open Google Cloud. A can come later, also for calendars that are not Google's.

Google allows B without verification for an app that only its maker or a few people they know use. The device flow has no Calendar scopes; custom address schemes and pasted codes are no longer supported. So: the loopback flow.

**The flow.** `calendar.sign_in` makes Core listen on `127.0.0.1`, on a free port, for 5 minutes and one request, and answers the address to open. The app opens it in the owner's browser; the owner picks an account and agrees. Google sends the browser back to the loopback address. Core checks `state`, exchanges the code with PKCE (S256), reads the list of calendars and names the account by its primary calendar, so no scope for the email is needed. The refresh token goes to the key store. The browser says: "Switchyard is connected. You can close this page."

**Scopes:** `calendar.events.readonly` and `calendar.calendarlist.readonly`. Neither can change anything.

## What the owner sees

**Settings, Sources: a Calendar card**, with the states and buttons of the other cards.

```
 Google Calendar                                        Connected
 Client          1234…apps.googleusercontent.com     [Change]
 Accounts        dana@example.com         Connected   [Remove]
                   Dana                               [on]
                   Team                               [off]
                   Holidays                           [off]
                 dana@work.example        Sign in again  [Sign in]
                 [Add account]

 Hold notifications during meetings                   [on]
   Also events without guests                         [off]
   Also focus time                                    [off]
 Tell me before a meeting when agents wait   10 min   [on]
 Checked every 5 minutes. Read only.
```

- Without a client the card shows the steps for Google Cloud, a link and two fields. The steps are also in `docs/calendar.md`.
- Only each account's own calendar is on at first.
- Before the first sign-in the form says: "Google will say it has not verified this app. It is your own project."

**Above the Inbox**

```
 Free for 48 minutes · Sprint review at 15:00 (30 min)            [Join]
```
```
 In a meeting until 15:30: Sprint review · 3 notifications held   [Show them now]
```

- The first row is there when a meeting starts within 2 hours.
- "Show them now" ends the hold for this meeting and sends the summary.

**The notifications**

- Before: "Sprint review in 10 minutes" / "2 agents wait for you: api-retry, docs-fix. They wait until 15:30."
- After: "While you were in Sprint review" / "3 agents wait for you, 1 finished, 1 failed." A click opens "Waiting on me". With nothing held there is no summary.

## What counts as a meeting

An event of a calendar that is on, which:
- has a start and end time (no all-day event),
- is busy (`transparency` is not `transparent`) and not cancelled,
- the owner did not decline,
- has a guest besides the owner or a call link, unless "Also events without guests" is on,
- is of type `default`; `focusTime` only with its switch; `outOfOffice`, `workingLocation`, `birthday` never,
- lasts at most 4 hours. A longer one is a block, not a meeting.

An unanswered invitation counts. Meetings that touch or overlap are one hold with one summary. The hold is from start to end by the calendar; after a meeting that ends early the owner clicks "Show them now".

## Data, calls and storage

**Asking Google.** For each account, with an access token kept in memory only:
- `calendarList.list`, once an hour and when the card opens.
- `events.list` for each calendar that is on, every 5 minutes: `timeMin` now, `timeMax` in 48 hours, `singleEvents=true`, `orderBy=startTime`. Google then answers each occurrence of a repeated event by itself, moved and cancelled ones settled.
- 3 accounts with 2 calendars are 72 requests an hour; the limit is 600 a minute for a user. No charge.
- No sync tokens (not with a time window), no push (it needs an address on the internet). After sleep Core asks at once.

**Time zones.** Google answers timed events with an offset; Core keeps instants. The apps show local time. A journey changes only what the apps show.

**The same meeting twice** (invited on two accounts) is one, by `iCalUID` and start.

**Kept.** Client ID in the settings. Client secret and one refresh token for each account in the key store, service `switchyard-connector`, accounts `calendar.client` and `calendar.ACCOUNT`. Events only in memory. Held notices in `held_notices.json` in the data folder, emptied when they are sent, so a restart in a meeting loses none.

**The gate.** One place before `EventBus::publish`. A `notice` that arrives during a hold is kept, not sent. All other events pass, so the counts stay right. `meeting_summary` always passes. A hold exists only while the newest answer of that calendar is younger than 60 minutes.

**Contract (all additive)**
- `connectors.list` gains `calendar`: `connected` when at least one account works. `connectors.disconnect` removes all accounts and the client.
- `calendar.set_client {client_id, secret}`; `calendar.sign_in {}` answers `{url}`; closing the connection cancels; `calendar.accounts {}` answers `{client_id?, accounts: [{account, state, problem?, calendars: [{id, name, primary, on}]}]}`; `calendar.remove_account {account}`.
- `calendar.now {}` answers `{next?: {title, start, end, join_url?, url}, free_minutes?, hold?: {title, until, held}}`; `calendar.release {}`.
- `Settings.calendar`: `{hold, without_guests, focus_time, before_minutes (0: off), calendars: [{account, id, on}]}`.
- Event `calendar_changed {}`. Notice kinds `meeting_soon`, `meeting_summary`. Capability `calendar`.

## Safety

- **What Switchyard can read:** every event the account can see, with guests and text. It keeps title, times, call link, the owner's answer and whether there are guests, and drops the rest.
- **Nothing goes to an AI.** No event text in a brief, a prompt, a headless call or an agent's environment. The refresh token is no credential that agents get.
- **What is no barrier.** An agent runs with the owner's rights. On macOS any program of the owner can read the key store, and with it the calendar. It cannot write: Google enforces the scopes.
- **The listener** takes one request, on loopback, with the `state` it made. Another program on the computer could call it; without Google's code it gains nothing.
- **Titles in notifications** can show on a shared screen.
- **Removing an account** deletes its token here. The card says how to withdraw the permission at Google too.

## Failures

| What happens | What the owner sees |
|---|---|
| A login ended (withdrawn, six months unused, 7 days in "Testing") | The row and one notification: "A Google login has expired. Sign in again." Nothing is held for that account. |
| The project is in "Testing" | The first time a login ends within 8 days of its start: "Your Google project is in Testing, so logins end after 7 days. Set it to In production." |
| Google cannot be reached, or limits us (403, 429) | Core waits longer each time, up to 64 seconds; `unreachable` after the third. After 60 minutes: "The calendar could not be read since 14:05. Notifications are not held." |
| The browser never comes back | After 5 minutes: "Sign-in was not finished." Nothing is saved. |
| A Workspace admin blocks the app | Google's own sentence, and: "Your administrator must allow this app." |
| The same account added twice | The token is replaced. One entry. |
| Core restarts in a meeting | Held notices are read from the file. |

## Tests

All against a local stand-in for Google's token and Calendar addresses, never a real account.

- **Sign-in:** the address has PKCE, `state` and both scopes; a wrong `state` and a second request are refused; a cancelled one saves nothing; secret and tokens are in no log, event or answer.
- **Meetings:** each rule of "What counts" at its edge; a repeated event with one occurrence moved and one cancelled; two that overlap; the same on two accounts; another time zone; a clock change.
- **The gate:** held notices come as one summary with the right counts; other events pass; "Show them now"; a restart in a hold; an old answer holds nothing; switched off, all is as today.
- **Before:** once for a meeting, only with agents that wait.
- **Failures:** every row of the table.
- **Apps:** the card in every state and the two rows, with invented names.

**Done when** those pass and the owner has sat through a meeting without a notification and got the summary.

## Size

Eight tasks. 1 goes first; then 2 to 5 side by side; 6 to 8 side by side once 1 is merged.

1. `crates/proto` and `docs/api.md`: settings, calls, notice kinds, capability. **Shared with every other design in progress**: `model.rs`, `rpc.rs`, `docs/api.md`, `docs/design.md`.
2. `crates/intake/calendar.rs`: the two requests, reading events, "what counts".
3. `crates/secrets` and `crates/core/engine/calendar/`: client, sign-in, listener, tokens, accounts.
4. `crates/core`: the loop, `calendar.now`, the notice before.
5. `crates/core/bus.rs` and the gate: holding, the file, the summary. Shared with any design that adds notices.
6. `apps/kde`: card, rows.
7. `apps/gnome`: the same.
8. `apps/macos`: the same; `docs/calendar.md`.

The apps' settings and Inbox pages are shared with the AWS card and the macOS settings menu.

## Calls the designer made

Approach B, and no shipped client ID. A meeting is no Inbox item. The hold is new; there were no quiet hours to join. Everything is held, also failures and questions. Unanswered invitations count; events without guests and focus time do not. No agent prepares a meeting. Events are kept in memory only. The numbers: 5 minutes, 48 hours, 10 minutes before, 4 hours at most, 60 minutes of trust.

## Facts

Read on 2026-12-26:
- Desktop apps: loopback, PKCE, the client secret is not confidential: https://developers.google.com/identity/protocols/oauth2/native-app
- Why a refresh token ends; 7 days in "Testing"; 100 refresh tokens for an account and client: https://developers.google.com/identity/protocols/oauth2
- "Testing" and "In production"; 100 test users; the warning and 100 users for an unverified app: https://support.google.com/cloud/answer/15549945
- Reading events is sensitive; verification, up to 10 days; none for personal use: https://developers.google.com/identity/protocols/oauth2/production-readiness/sensitive-scope-verification and https://support.google.com/cloud/answer/13464321
- The device flow has no Calendar scope: https://developers.google.com/identity/protocols/oauth2/limited-input-device
- The scopes: https://developers.google.com/workspace/calendar/api/auth
- 600 requests a minute for a user; no charge in the Standard Tier; from 1 April 2027 charges only in the Scaled Tier: https://developers.google.com/workspace/calendar/api/guides/quota
- `events.list` and its scopes; sync tokens not with `timeMin`: https://developers.google.com/workspace/calendar/api/v3/reference/events/list
- The fields of an event: https://developers.google.com/workspace/calendar/api/v3/reference/events
- The secret address, read only, "Reset", the admin: https://support.google.com/calendar/answer/37648

## Not verified

- That a login of an unverified project "In production" lasts. Google's pages tie the 7 days to "Testing" only; they do not promise the rest.
- That the two scopes are both classed sensitive, and none restricted. Google's page names "reading events" as sensitive; the list of scopes carries no classes.
- That the ID of the primary calendar is the account's email address.
- What verification costs. No page names a fee for sensitive scopes.
- How fresh the secret iCal address is, and what it says about focus time and declined events.
- That a Workspace account may sign in to an unverified app; it depends on the admin.
