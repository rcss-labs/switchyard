# Find agents from the desktop's search

You can find an agent from the search of your desktop: KRunner on KDE and the overview on GNOME. On the Mac, an address opens an agent, and Switchyard also hands its agents to Spotlight (see below). Type an agent's name, its ticket key, its project or its branch. Press Return and Switchyard opens on that agent.

The search only opens things. It never answers a question, never starts an agent and never sends what you typed. Switchyard does that, once you are in the app.

**On the Mac, count on the addresses only.** Switchyard writes the names of your agents into the Mac's search index, and the Mac accepts them. Whether Spotlight's window then shows them has not been checked yet, and there is a report that macOS 27 does not.

## What to type

**KDE (KRunner).** Results appear after two letters. You see the name and ticket key of an agent, its state in one word and its project:

```
 Switchyard
 DO-4631 dev mongo to docdb                      asks · infra
 login-fix                                    running · webshop
 Questions                                        2 agents wait
```

**GNOME (overview).** The same two parts show: the agents, then "Questions" below the name. GNOME shows three agents for each app.

**Mac (Spotlight).** What Switchyard hands to Spotlight is the name with its ticket key, and below it the project and the branch. There is no state. A state would be out of date as soon as the app closes. The app says which agent is asking, once it is open.

Each search shows at most six lines. Agents that wait for you come first, then the latest.

## The words "agent" and "yard"

On KDE and GNOME, Switchyard offers more after one of two words. On the Mac the address `switchyard://new?text=TEXT` opens the form instead.

- **After "agent":** `agent fix the login` offers **New agent: fix the login**. Return opens the New agent form with that text as the first prompt. Nothing starts until you press **Start** in the form.
- **After "yard":** `yard` alone lists **Questions**, **New agent** and **Open Switchyard**.

Without one of these words, the search does not offer "New agent". That keeps it out of your way on every search.

Return on an agent opens it. If that agent is asking you something, it opens at the question, as a notification does.

**Questions** appears below the agents whenever an agent that you found, or any agent after "yard", is waiting. It shows how many agents wait.

## Two switches

The settings are in Switchyard, under **Settings**, **General**, in the section **Desktop search**:

- **Find agents from the desktop's search** is on by default. A name can be a ticket's title that somebody else wrote, so it can show other people's words. Turn it off and the names, ticket keys, projects and branches of your agents stop showing. The search then offers only **New agent**, **Questions** (without a count) and **Open Switchyard**.
- **Also Inbox items** is off by default. Turn it on to find items from the Inbox by their titles. These are the titles of tickets and messages from other people.

To switch off the whole search of the desktop, use its own settings:

- KDE: **System Settings**, **Search**, **Plasma Search**.
- GNOME: **Settings**, **Search**.
- Mac: **System Settings**, **Spotlight**.

On the Mac, the first switch has one more line: the names are stored in this Mac's search index. Apple says that Apple Intelligence and Siri can use what is in it. Switching the first switch off removes every name from the index. The Mac confirms the removal before the switch shows off.

## Work while the app is closed

| | App open | App closed |
|---|---|---|
| KDE and GNOME | Everything. Return brings the running window to that agent. | Everything. Return starts the app on that agent. The agents come back then, as they do at every start. |
| Mac | Addresses open a place in the running window. | An address starts the app on its place. The search index stays as it was when the app closed. |

If Switchyard Core is stopped, the search shows one line after "yard": **Switchyard Core is not running**. Return on it shows the app's window. On the Mac the index still answers, even with Core stopped.

The search never starts Switchyard Core or an agent.

## Addresses on the Mac

On the Mac, Switchyard has addresses that open a place in the app. You can use them in a link or in a script.

| Address | What it opens |
|---|---|
| `switchyard://agent/ID` | The agent with that ID. |
| `switchyard://ask/ID` | The agent with that ID, at its question. |
| `switchyard://item/ID` | The Inbox, with that item selected when that does not open it. The item is not opened, not marked as seen and not checked. |
| `switchyard://new?text=TEXT` | The New agent form, with the text as the first prompt. Write spaces as `%20`. |
| `switchyard://questions` | The list of questions. |

An address does not start an agent and does not answer anything. A web page can open the New agent form with text in it. The app says above that text: **Filled in from a link. Read it before you start.** You still press **Start** yourself.

A small script, as an example. It opens an agent by its ID:

```sh
open "switchyard://agent/ID"    # replace ID with the agent's ID
```

Addresses exist only on the Mac. On Linux the search does that job, so there is no address there.

## What the search never does

- It never answers a question, for example "Yes" to an agent that asks. "Answer Yes to NAME" from the search is not built.
- It never finishes, stops or starts an agent.
- It never sends what you typed, and it never changes a setting. One thing to know: Return on an Inbox item in KRunner or GNOME opens it as a click does. Switchyard marks it as seen and reads it from its service, and if the ticket check is on, an AI checks it.
- It never shows the text of a question, a command, a brief, or the body of a ticket.
- It never searches old conversations. For those, use the search inside the app.
- It never puts the words you typed on a command line where other users of the computer can read them.

## When it does not answer

- If Switchyard does not answer within 300 milliseconds, the search shows no results from Switchyard for that keystroke. Type again.
- If the agent you pick has been removed, the app opens and says: **That agent is not there any more.** On the Mac, its entry is deleted from the index.
- If the Mac cannot clear the index after you switch names off, the switch stays on and the app says: **Could not clear the search index. Try again.**

## After the first install

The desktop may not see the search at once.

- On KDE, restart KRunner with `kquitapp6 krunner`, or log out and log in again.
- On GNOME, log out and log in again.

On the Mac, the uninstaller clears the names from the search index before it removes the app.

For how this was decided, see [the search section of the design](design.md#127-desktop-search).
