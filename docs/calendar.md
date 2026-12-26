# Google Calendar and held notifications

With your Google calendars connected, Switchyard holds notifications while a meeting runs. When the meeting ends, you get one summary of what was held. The counts in the tray and on the icon keep going during the meeting.

You can also hold notifications by hand for an hour, with or without a calendar.

**Read [What Switchyard does with your calendar](#what-switchyard-does-with-your-calendar) before you connect.**

## What Switchyard does with your calendar

- It only reads. It cannot change or delete an event, answer an invitation or write a status.
- Nothing from an event goes to an AI. No title, guest or text goes into a brief, a prompt or an agent's environment.
- Events are kept in memory only.
- Titles are shown in notifications. They can show on a shared screen.
- An agent runs with your rights. It can ask Switchyard's socket for the next meeting, as the apps do. On macOS, any program of yours can read the key store, and with it the calendar. No program can write to the calendar, because Google enforces read only.
- The calendar is not a connector. It is not in the list of connections, and a meeting is not an item in the Inbox.

## Set it up

You make your own Google Cloud project and its own client. Switchyard does not come with a client of its own.

1. Go to https://console.cloud.google.com/ and make a project.
2. In that project, switch on the Google Calendar API.
3. Set up the consent screen as "External", and publish it ("In production").
4. Create a client of type "Desktop app".
5. In Switchyard, open **Settings, Sources, Google Calendar**. Paste the client ID into "Client ID" and the client secret into "Client secret".
6. Press **Add account**. Your browser opens Google. Pick an account and agree. Switchyard needs both permissions: one to see your calendars, one to see their events. If you untick one, nothing is saved.
7. Back in Switchyard, the account is listed as connected. Each of its calendars has a switch. At first only the account's own calendar is on.

The client secret is kept in the key store.

### Google's warning

Before the first sign-in the card says: "Google will say it has not verified this app. It is your own project."

Google shows this warning because the app is one you made yourself, and Google has not checked it. Google allows your own project to skip its verification when only you, or a few people you know, use it. Each sign-in shows the warning again.

### Google Workspace

If your account is a Google Workspace account, your administrator may block the app. Then Google gives its own sentence, and Switchyard shows: "Your administrator must allow this app." Your administrator must allow the app in the admin console before you can connect the account.

## Add a second account

Press **Add account** again, or **Sign in** next to an account that needs it. A second sign-in of the same account replaces its permission; the account is listed once.

Each account has its own calendars, and each calendar has its own switch.

## Settings

Under **Settings, Sources, Google Calendar**:

- **Hold notifications during meetings**: on by default. Off, meetings hold nothing. The row above the Inbox and the hold by hand still work.
- **Also events without guests**: off. A meeting with no guest and no call link does not hold notifications unless this is on.
- **Also focus time**: off. Focus time holds notifications only when this is on.
- **Tell me before a meeting when agents wait**: 10 minutes. See [Before a meeting](#before-a-meeting).

**Checked every 5 minutes. Read only.** Switchyard asks Google about each calendar that is on every 5 minutes.

## What counts as a meeting

An event holds notifications when all of these are true:

- it has a start and an end time; all-day events do not count,
- it is busy and not cancelled,
- you did not decline it; an invitation you have not answered counts,
- it has a guest besides you, or a call link, unless **Also events without guests** is on,
- it is a normal event, or focus time with **Also focus time** on,
- it lasts at most 4 hours. A longer one is a block, not a meeting.

Out of office, working location and birthday events never hold notifications. Neither do events from Gmail.

Meetings that touch or overlap are one hold with one summary. The same meeting on two accounts counts once.

The hold begins at the start of the meeting and ends at its end, as the calendar says. If a meeting ends early, press **Show them now**.

A call link is one that Google gives for the event. Switchyard looks for no link in an event's place or text, and only `https` links count.

**A stranger can hold your notifications.** Anyone can send you an invitation, and an unanswered invitation counts. An invitation at the right time is a hold. A hold ends after at most 4 hours, with its summary. To limit this, switch on Google's setting "Add invitations to my calendar: only if the sender is known" in Google Calendar's settings.

## What you see

### Before a meeting

Ten minutes before a meeting, and only when agents are waiting, you get a notification:

- "Sprint review in 10 minutes"
- "2 agents wait for you: api-retry, docs-fix. They wait until 15:30."

At most three names are shown. Answer the agents now, and they work through the meeting. A click opens the main window.

### After a meeting

When a hold ends with something held, you get one summary:

- "While you were in Sprint review"
- "3 agents wait for you, 1 finished, 1 failed. Also: GitHub is not connected any more; Update available; and 2 more."

A click opens "Waiting on me". The agents that wait are counted when the summary is made, so one you answered meanwhile does not count. After a hold by hand, or when Switchyard restarted and no longer knows the meeting's title, the summary is titled "While notifications were held". With nothing held there is no summary.

### The row above the Inbox

The row shows one of these, the first that applies:

| Shown when | Text | Button |
|---|---|---|
| A meeting is running and a hold is on | "In a meeting until 15:30: Sprint review · 3 notifications held" | "Show them now" |
| A hold is on and no meeting holds it | "Notifications are held until 16:10 · 3 held" | "Show them now" |
| An account needs you | "Google Calendar: " and then the account's sentence, for example "dana@work.example must sign in again. Its meetings hold nothing." | "Settings" |
| A meeting is running | "In a meeting until 15:30: Sprint review" | none |
| A meeting starts within 2 hours | "Free for 48 minutes · Sprint review at 15:00 (30 min)" | "Join", when the meeting has a call link |

"Show them now" ends the hold and sends the summary. The next hold begins with a meeting that starts after the click.

## Hold by hand

You do not need a calendar for this.

- In the tray menu, choose "Hold notifications for an hour".
- While a hold is on, the tray menu shows "Show held notifications (N)", where N is the number held. Choose it to end the hold and get the summary.

A hold by hand always ends: after its hour, or with the click. No hold lasts longer than 4 hours.

## Google's permission

Removing an account, or pressing **Disconnect**, deletes the account's permission in Switchyard. It does not withdraw it at Google. To withdraw the permission at Google too, go to https://myaccount.google.com/connections.

**Disconnect** removes the client, every account and every permission in Switchyard.

## When something does not work

| What happens | What you see |
|---|---|
| A Google login has ended (you withdrew it, it was unused for six months, or the project is in "Testing" and seven days have passed) | "A Google login has expired. Sign in again." The account is marked, and nothing is held for it. |
| The project is in "Testing" and a login ends within 8 days of its start | "Your Google project is in Testing, so logins end after 7 days. Set it to In production." |
| Google cannot be reached, or limits Switchyard | Switchyard waits longer each time, up to 64 seconds. After the third try the account is marked as not reachable. After 60 minutes: "The calendar could not be read since 14:05. Notifications are not held." |
| The browser never comes back | After 5 minutes: "Sign-in was not finished." Nothing is saved. |
| You agreed to one permission only, or said no | "Switchyard needs both permissions: to see your calendars and to see their events." when one was not granted, or "Sign-in was cancelled." when you said no. Nothing is saved. |
| Your Workspace administrator blocks the app | Google's own sentence, and "Your administrator must allow this app." |
| The same account is added twice | Its permission is replaced. The account is listed once. |
| Switchyard restarts during a meeting | The held notices are read from the file again, and the hold goes on or the summary is sent. |
| The key store cannot be read | The account says so. Nothing is held for it. |

## Limits

- The calendar is read every 5 minutes. Whether a hold starts or ends is decided every 30 seconds, from what Switchyard has read.
- If Switchyard has not read a calendar for 60 minutes, it stops holding notifications for it and says so.
- A hold lasts at most 4 hours. A meeting that still runs then begins a new hold, so the summary always comes.
