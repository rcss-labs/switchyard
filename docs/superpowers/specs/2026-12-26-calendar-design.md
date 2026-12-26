# Google Calendar: quiet in a meeting, one summary after it

**Status.** Written on 2026-12-26, reviewed the same day against the code, `docs/design.md`, `docs/api.md` and Google's pages. The owner decided three things, marked "owner". Everything else is the designer's or the reviewer's call, marked "our call" where the review changed or settled it. The plan is `docs/superpowers/plans/2026-12-26-calendar.md`.

**Why.** Many agents mean many notifications. In a meeting each one disturbs and none can be answered. The calendar knows when that is; Switchyard does not.

## What the owner gets

1. **Quiet in a meeting.** While a meeting runs, Core holds every notification. The counts in the tray and on the icon go on, and the app shows everything as always.
2. **One summary after it.** When the meeting ends: one notification that says how many agents wait, finished and failed, names what else came, and opens the list.
3. **A word before it.** Ten minutes before a meeting, and only when agents wait: "Sprint review in 10 minutes. 2 agents wait for you." Answered now, they work through the meeting.
4. **The next meeting above the Inbox**, how long the owner is free until then, and a button that joins the call.
5. **The same quiet by hand, without a calendar** (our call, see "The hold has a switch of its own"): "Hold notifications for an hour" in the tray menu, with the same summary at its end.

**Left out, and why**

| | Why |
|---|---|
| An agent that prepares for a meeting | An invitation can come from anyone on the internet, and Google puts it in the calendar. Its text would reach an agent that runs with the owner's rights. A later design, and only for events the owner accepted. |
| Writing to the calendar (blocking time for reviews, answering invitations, a status) | The write scopes let an app change and delete events. Nothing above needs one. |
| A calendar view, sorting finished work into free time | The row says how long the owner is free. More is a second calendar app. |
| Reminders for every meeting | Google Calendar sends them. |
| Quiet hours by the clock, a hold without an end | A hold that nothing ends is silence. Every hold here has an end that Core knows. |

**Goals.** No notification during a meeting, and none lost. A calendar that cannot be read holds nothing: the failure is noise, never silence. Several Google accounts, several calendars in each. Read only, by Google's own scopes.

**Must not happen**
- Notices held on the strength of an answer older than an hour.
- Notices held for more than 4 hours without a summary, whatever the calendar says.
- An event's title, guests or text in a log, a file, a prompt or an agent's brief.
- A token or client secret outside the key store.

## Today in the code

- **Connections.** Jira, GitHub, Slack and Yumdrake keep one token each in the key store (service `switchyard-connector`). `connectors.connect` checks before it saves; every poll updates `ConnectorStatus`; a refused login sends one `connector_refused` notice and a row above the Inbox. AWS has several profiles, a loop, a call and a card of its own.
- **Inbox.** A `SourceItem` is work: seen, dismissed, "Start agent". A meeting is none of that, so it is no item and no `SourceKind`, but a row above the Inbox, where connection problems are.
- **Notices.** Core publishes `notice` events from some twenty places in fourteen files, each through `EventBus::publish` (`crates/core/src/bus.rs`). The three apps make their notifications from these events and from nothing else (checked: `apps/gnome/app/src/notify.rs`, `apps/kde/src/app/mainwindow.cpp`, `apps/macos/Sources/Switchyard/Platform.swift`). So one gate inside `publish` holds for all three apps, and no place that sends a notice changes.
- **Quiet hours do not exist.** No setting, no code, nothing in docs/api.md. This design builds the first hold.

**Not a connector (our call).** The first draft put `calendar` into `connectors.list`. It stays out. A `ConnectorStatus` is one login; the calendar has a client and several accounts, and "connected when one account works" would hide the one that does not. A change of a connector also makes Core look again at what agents are taught (`taught_stale`), and the calendar is none of an agent's business. And `connectors.rs`, its list of names and the check of names in `call.rs` are changed by other features in progress. The card reads `calendar.accounts`; the row above the Inbox says when an account needs the owner.

## The hold has a switch of its own (our call)

The owner asked to weigh this once more. It was weighed, and it gets one, small.

- **For.** The gate is the new and risky part, and it is the same code with or without a calendar. A meeting that is not in the calendar, one that runs over its end, or an hour of work that must not be broken: the calendar cannot know them. The owner can use and judge the hold before, or without, making a Google Cloud project, and the hold can be tried to its end on all three apps without any Google at all.
- **Against.** KDE, GNOME and macOS each have "Do not disturb". But they drop or pile up what came; none says "3 agents wait, 1 failed" in one line. And a second switch is a second thing to explain.
- **So.** The hold is a part of its own in Core (`hold.*`, capability `hold`) and the calendar is one of the two things that start one. By hand it is one entry in the tray menu, "Hold notifications for an hour", which becomes "Show held notifications (3)" while a hold is on. It always ends: after its time (at most 4 hours; the apps offer one hour), or by the click. No setting, no schedule. It works when no calendar is connected and when "Hold notifications during meetings" is off.

## Signing in: three approaches

Facts are from Google's pages, read on 2026-12-26 (links under "Facts").

| | What it costs |
|---|---|
| **A. The calendar's secret iCal address** | Paste one link per calendar. No Google project, no sign-in. But: the link is a password that never expires. Switchyard must work out repeated events, exceptions and time zones itself, and a mistake means silence at the wrong hour. The feed does not say whether the owner declined. A Workspace admin can switch it off. |
| **B. The owner's own OAuth client (owner: chosen)** | Once: about ten clicks in Google Cloud, then paste a client ID and secret. Then "Add account" opens the browser. Google works out repeated events and time zones, says what the owner answered, and enforces read only. Free. But: Google shows "Google hasn't verified this app" at each sign-in, and the project must be set to "In production", or the login ends every 7 days. |
| C. One client ID shipped with Switchyard, verified by Google | One click for everyone. But reading events is a sensitive scope: Google wants a home page and a privacy policy on a domain we own, a video, and up to 10 days of review. Until then the same warning and at most 100 users for the life of the project. A desktop client's secret ships in the program; Google says it is no secret. Somebody must own that project. |

**B.** The owner makes their own Google Cloud project (owner). It gives correct meeting times, which this feature stands on. C is the same code with a client ID built in, for when Switchyard has users who will not open Google Cloud. A can come later, also for calendars that are not Google's.

Google allows B without verification for an app that only its maker or a few people they know use. The device flow has no Calendar scopes; custom address schemes and pasted codes are no longer supported. So: the loopback flow, which Google recommends for desktop apps on macOS and Linux.

**The flow.** `calendar.sign_in` makes Core listen on `127.0.0.1`, on a free port, for 5 minutes, and answers the address to open. The app opens it in the owner's browser; the owner picks an account and agrees. Google sends the browser back to the loopback address. Core checks `state`, exchanges the code with PKCE (S256), reads the list of calendars and names the account by its primary calendar, so no scope for the email is needed. The refresh token goes to the key store. The browser says: "Switchyard is connected. You can close this page."

Settled by the review:
- **The owner may agree to one permission only.** Google lets a user untick a scope and says the app must check what was granted. Core reads `scope` in the token answer; without both scopes it saves nothing and says "Switchyard needs both permissions: to see your calendars and to see their events."
- **A stray request does not end the sign-in.** A browser asks for `/favicon.ico`, and any program can knock on a port. Only a request to the callback path with the right `state` is taken, once; everything else gets 404 and the listener goes on. "No" at Google comes back as `error=access_denied`: "Sign-in was cancelled."
- **The address asks for `prompt=consent`**, so an account that is added a second time gets a new refresh token too. Google says installed apps always get one; `access_type` is not a parameter of this flow.
- **The secret may be empty.** Google's page calls `client_secret` optional in the exchange and "not confidential" for a desktop app; clients made in the console have one. Core sends it when it was given.

**Scopes:** `calendar.events.readonly` ("View events on all your calendars") and `calendar.calendarlist.readonly` ("See the list of Google calendars you're subscribed to"). Google's pages for `events.list` and `calendarList.list` name them as enough. Neither can change anything.

## What the owner sees

**Settings, Sources: a Calendar card**, with the look of the other cards.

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
 Checked every 5 minutes. Read only.                  [Disconnect]
```

- Without a client the card shows the steps for Google Cloud, a link and two fields. The steps are also in `docs/calendar.md`.
- Only each account's own calendar is on at first.
- Before the first sign-in the form says: "Google will say it has not verified this app. It is your own project."
- "Disconnect" removes the client, every account and every token.

**Above the Inbox**, one row, in one of these forms:

```
 Free for 48 minutes · Sprint review at 15:00 (30 min)            [Join]
```
```
 In a meeting until 15:30: Sprint review · 3 notifications held   [Show them now]
```
```
 Notifications are held until 16:10 · 3 held                      [Show them now]
```
```
 Google Calendar: dana@work.example must sign in again. Its meetings hold nothing.   [Settings]
```

- The first is there when a meeting starts within 2 hours.
- "Show them now" ends the hold and sends the summary. The next hold begins with a meeting that starts after the click.

**In the tray menu:** "Hold notifications for an hour"; while a hold is on, "Show held notifications (3)".

**The notifications**

- Before: "Sprint review in 10 minutes" / "2 agents wait for you: api-retry, docs-fix. They wait until 15:30." At most three names.
- After: "While you were in Sprint review" / "3 agents wait for you, 1 finished, 1 failed. Also: GitHub is not connected any more; Update available; and 2 more." After a hold by hand, or when Core restarted and no longer knows the title: "While notifications were held". A click opens "Waiting on me". With nothing held there is no summary.
- The agents that wait are counted when the summary is made, not when their notice came: one that was answered in the app meanwhile does not count.

## What counts as a meeting

An event of a calendar that is on, which:
- has a start and end time (no all-day event),
- is busy (`transparency` is not `transparent`) and not cancelled,
- the owner did not decline (`attendees[].self` with `declined`),
- has a guest besides the owner or a call link, unless "Also events without guests" is on (focus time counts with its switch even without either),
- is of type `default`; `focusTime` only with its switch; `outOfOffice`, `workingLocation`, `birthday`, `fromGmail` and any type Core does not know never,
- lasts at most 4 hours. A longer one is a block, not a meeting.

An unanswered invitation counts (owner). Meetings that touch or overlap are one hold with one summary. The hold is from start to end by the calendar; after a meeting that ends early the owner clicks "Show them now".

A call link is `hangoutLink`, or the `uri` of a `conferenceData` entry point of type `video`; only `https`. Core never looks for links in an event's place or text.

## Data, calls and storage

**Asking Google.** For each account, with an access token kept in memory only:
- `calendarList.list`, once an hour and when the card opens.
- `events.list` for each calendar that is on, every 5 minutes: `timeMin` now, `timeMax` in 4 hours, `singleEvents=true`, `orderBy=startTime`. `timeMin` bounds the end of an event, so a meeting that runs now is in the answer. Google then answers each occurrence of a repeated event by itself, moved and cancelled ones settled.
- Both answers come in pages (`nextPageToken`); Core reads at most 10 pages, and an answer that was not read whole counts as not read.
- 3 accounts with 2 calendars are 72 requests an hour; the limit is 600 a minute for a user. No charge.
- No sync tokens (not with a time window), no push (it needs an address on the internet).
- The window was 48 hours in the first draft. 4 are enough for the row (2 hours) and the hour an answer is trusted, and less of the calendar is in memory (our call).

**When a hold begins and ends** is decided by Core's clock every 30 seconds from the events in memory, not by the next question to Google. A gap in that clock of more than 2 minutes is a sleep: Core asks Google at once.

**Time zones.** Google answers timed events with an offset; Core keeps instants. The apps show local time. A journey changes only what the apps show.

**The same meeting twice** (invited on two accounts) is one, by `iCalUID` and start: its accepted copies decide when there is one, else all, and it is no meeting when a deciding copy is declined or not busy.

**Kept.**
- `calendar.json` in the data folder: the client ID and the names of the accounts. Not in `Settings`, so that `settings.save` cannot change the client without its secret (our call).
- The key store, service `switchyard-connector`: the client secret as `calendar.client`, one refresh token for each account as `calendar.` and the first 16 hex digits of the SHA-256 of the account's name, so that no key store has to bear an `@`.
- Events only in memory.
- `held_notices.json` in the data folder, readable by the owner only: for each held notice its kind, session, title and time, never its body; and the end of a hold by hand. At most 200 notices; more are only counted. Emptied when the summary is sent, so a restart in a meeting loses none. No title of an event is in it.

**The gate.** Inside `EventBus::publish`. A `notice` that arrives during a hold is kept, not sent. All other events pass, so the counts stay right. In a meeting everything is held, failures and questions included (owner); the calendar's own notices too. The only notice that passes is the summary. A hold by the calendar exists only while the newest answer of the calendar the meeting is in is younger than 60 minutes; when a hold ends for any reason (the end of the meeting, the click, an old answer, the switch, a removed account, 4 hours), the summary is sent.

**Four hours.** A hold that has lasted 4 hours ends with its summary. If a meeting still runs, a new hold begins. So a chain of meetings, or of invitations, never keeps the owner without word for longer.

**After a restart** with held notices in the file, Core waits for the first answer of the calendar, at most 60 seconds, before it decides: a hold goes on, or the summary is sent.

**Contract (all additive)**
- `calendar.set_client {client_id, secret?}`; an empty `client_id` disconnects. `calendar.sign_in {}` answers `{url}`; closing the connection cancels, a second call replaces the first. `calendar.accounts {}` answers `{client_id?, sign_in?: {state, problem?}, accounts: [{account, state, problem?, calendars: [{id, name, primary, on}]}], checked_at?}`. `calendar.remove_account {account}`.
- `calendar.now {}` answers `{next?: {title, start, end, join_url?, url?}, free_minutes?, meeting?: {title, until}, problem?}`.
- `hold.get {}` answers `{on, reason?, until?, held}` with `reason` `meeting` or `manual`; `hold.start {minutes}` (1 to 240); `hold.release {}`.
- `Settings.calendar`: `{hold, without_guests, focus_time, before_minutes (0: off), calendars: [{account, id, on}]}`.
- Events `calendar_changed {}` and `hold_changed {}`. Notice kinds `meeting_soon` and `hold_summary`. A login that ended, and a calendar that could not be read for an hour, are `connector_refused` notices with `connector: "calendar"`. Capabilities `calendar` and `hold`.
- The calls are for the owner's apps on Core's socket; a host's link reaches none of them.

## Safety

- **What Switchyard can read:** every event the account can see, with guests and text. It keeps title, times, call link, link to the event, the owner's answer and whether there are guests, and drops the rest.
- **Nothing goes to an AI.** No event text in a brief, a prompt, a headless call or an agent's environment. The refresh token is no credential that agents get.
- **A title is a stranger's text.** Anyone can send an invitation. Core cuts a title to 80 characters and removes control characters; the apps show it as plain text and escape it where a notification server reads markup, as they do for an agent's words. "Join" opens only an `https` address that Google put in the fields named above.
- **A stranger can hold the owner's notifications** (follows from "unanswered invitations count"): an invitation at the right time is a hold. It is bounded: the row and the tray say so while it lasts, a summary comes after at most 4 hours, and nothing is lost. The remedy is Google's own setting "Add invitations to my calendar: only if the sender is known", which `docs/calendar.md` recommends.
- **What is no barrier.** An agent runs with the owner's rights. It can ask Core's socket for `calendar.now` as an app does, and on macOS any program of the owner can read the key store, and with it the calendar. It cannot write: Google enforces the scopes.
- **The listener** is on loopback, takes one callback with the `state` it made, and ends after 5 minutes. Another program on the computer could call it, and without the `state` it gains nothing. A program that sees the address, which holds the `state`, could finish the sign-in with an account of its own or end it; the card names every account, so a foreign one shows there.
- **Titles in notifications** can show on a shared screen.
- **Removing an account** deletes its token here. The card says how to withdraw the permission at Google too.

## Failures

| What happens | What the owner sees |
|---|---|
| A login ended (withdrawn, six months unused, 7 days in "Testing") | The row and one notification: "A Google login has expired. Sign in again." Nothing is held for that account. |
| The project is in "Testing" | The first time a login ends within 8 days of its start: "Your Google project is in Testing, so logins end after 7 days. Set it to In production." |
| Google cannot be reached, or limits us (403 or 429 `usageLimits`) | Core waits longer each time, up to 64 seconds; `unreachable` after the third. After 60 minutes: "The calendar could not be read since 14:05. Notifications are not held." |
| The browser never comes back | After 5 minutes: "Sign-in was not finished." Nothing is saved. |
| The owner agreed to one permission only, or said no | The sentences under "The flow". Nothing is saved. |
| A Workspace admin blocks the app | Google's own sentence, and: "Your administrator must allow this app." |
| The same account added twice | The token is replaced. One entry. |
| Core restarts in a meeting | Held notices are read from the file. |
| The key store cannot be read | The account says so; nothing is held for it. |

## Tests

All against a stand-in of Google's OAuth and Calendar API, never a real account (owner). Three stand-ins: answers given in place of the network in Core's tests; a small program on loopback for one run of the real Core from sign-in to summary (`scripts/calendar-real.sh`); and the apps' own stand-ins of Core. Core takes another address for Google only from `SWITCHYARD_GOOGLE_URL`, and only when it is `http://127.0.0.1` or `http://localhost` with a port.

- **Sign-in:** the address has PKCE, `state`, both scopes and `prompt=consent`; a wrong `state` and a stray request are refused and the sign-in goes on; a second callback is refused; one scope only, "no" and a cancelled one save nothing; secret and tokens are in no log, event or answer.
- **Meetings:** each rule of "What counts" at its edge; a repeated event with one occurrence moved and one cancelled; two that overlap; the same on two accounts; another time zone; a clock change; an answer in two pages.
- **The gate:** held notices come as one summary with the right counts; other events pass; "Show them now"; a hold by hand without any calendar; a restart in a hold; an old answer holds nothing; four hours; switched off, all is as today.
- **Before:** once for a meeting, only with agents that wait.
- **Failures:** every row of the table.
- **Apps:** the card in every state, the row in its four forms and the tray entry, with invented names.

**Done when** those pass, the owner has held notifications by hand for a few minutes and got the summary, and has sat through a meeting without a notification and got the summary.

## Size

Eleven tasks in five waves; see the plan. The contract goes first; then reading, accounts, the gate, the three apps and the stand-in side by side; then sign-in and the loop.

## Calls

- **Owner:** the owner's own Google Cloud project (B), and no shipped client ID. Everything is held in a meeting, also failures and questions. Unanswered invitations count.
- **Designer:** a meeting is no Inbox item. Events without guests and focus time do not count unless switched on. No agent prepares a meeting. Events are kept in memory only. The numbers: 5 minutes, 10 minutes before, 4 hours at most, 60 minutes of trust.
- **Our call (review):** the hold is a part of its own with a switch by hand. The calendar is no connector. The client ID is not a setting. Both scopes are checked. A stray request does not end the sign-in. The window is 4 hours, not 48. A hold ends after 4 hours with a summary. The summary names what else was held, and the file keeps no bodies. Titles are cut and call links are `https` from Google's fields only.

## Facts

Read on 2026-12-26:
- Desktop apps: loopback is recommended on macOS, Linux and Windows; PKCE; "Desktop apps are public clients and cannot keep secrets confidential"; `client_secret` is optional in the exchange; "refresh tokens are always returned for installed applications"; a user may grant only some scopes and "your app must verify which scopes were actually granted": https://developers.google.com/identity/protocols/oauth2/native-app
- Why a refresh token ends; 7 days in "Testing"; 100 refresh tokens for an account and client: https://developers.google.com/identity/protocols/oauth2
- "Testing" and "In production"; 100 test users; the warning and 100 users for an unverified app: https://support.google.com/cloud/answer/15549945
- Reading events is sensitive; verification, up to 10 days; none for personal use: https://developers.google.com/identity/protocols/oauth2/production-readiness/sensitive-scope-verification and https://support.google.com/cloud/answer/13464321
- The device flow has no Calendar scope: https://developers.google.com/identity/protocols/oauth2/limited-input-device
- The scopes and what they mean: https://developers.google.com/workspace/calendar/api/auth
- 600 requests a minute for a user and project, 10,000 for a project; a limit is answered with 403 or 429 `usageLimits`; the Standard Tier never produces a charge; from 1 April 2027 charges only in the Scaled Tier: https://developers.google.com/workspace/calendar/api/guides/quota
- `events.list`: its scopes; `timeMin` bounds the end and `timeMax` the start; pages of 250, at most 2500; `orderBy=startTime` only with `singleEvents`; sync tokens not with `timeMin`; deleted events are left out: https://developers.google.com/workspace/calendar/api/v3/reference/events/list
- `calendarList.list`: its scopes; pages of 100: https://developers.google.com/workspace/calendar/api/v3/reference/calendarList/list
- The fields of an event; the six types; `attendees[].self`; a `video` entry point is `http` or `https`: https://developers.google.com/workspace/calendar/api/v3/reference/events
- From 1 February 2027 "external AI agents or similar access tools" must reach Workspace data through Google's MCP servers or its command line; those that call the REST API all the same are held to the Standard Tier's limits: https://developers.google.com/workspace/guides/quota-usage-tiers. Core's reader is a plain program and gives no event to an AI; and the Standard Tier's limits are far above 72 requests an hour. So the rule changes nothing here, whichever way Google reads it.
- The secret address, read only, "Reset", the admin: https://support.google.com/calendar/answer/37648

## Not verified

No test may use a real account, so these are seen first when the owner signs in. The code bears either answer.

- That a login of an unverified project "In production" lasts. Google's pages tie the 7 days to "Testing" only; they do not promise the rest.
- That the two scopes are both classed sensitive, and none restricted. Google's page names "reading events" as sensitive; the list of scopes carries no classes.
- That the ID of the primary calendar is the account's email address. Google's page calls it "the calendar's identifier" and no more. Core shows it when it looks like an address, else the calendar's name.
- That Google's token address takes a desktop client without its secret.
- What verification costs. No page names a fee for sensitive scopes.
- How fresh the secret iCal address is, and what it says about focus time and declined events.
- That a Workspace account may sign in to an unverified app; it depends on the admin.
- What a private event of somebody else's calendar shows as its title.
