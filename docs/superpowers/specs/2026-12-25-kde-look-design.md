# KDE app: one look, and the listed bugs fixed

Approved by the owner on 2026-12-25 from a clickable mockup with made-up data. KDE only (`apps/kde`).

## Why

On Kubuntu the app looks unfinished next to the Mac app: buttons touch borders, each page has its own header and margins, Settings aligns labels in three ways. Many failures are silent. `docs/kde-bugs.md` lists all of it.

## Goals

- The same layout as today, drawn from one set of spacings, colours and components.
- Every item of `docs/kde-bugs.md` fixed, or shown not to exist.

Not goals: new features, changes in Core or the protocol, other apps. It has failed if a function that works today is lost, or if the terminal gets less room.

## Approaches

1. **Own components on Qt templates, colours through KDE colour schemes that ship in the app (chosen).** Looks as approved, and the Breeze controls that remain take the same colours.
2. Breeze controls with corrected margins. Less work, but it stays grey and does not look as approved.
3. Kirigami Addons form cards. Good Settings, but a new package for one page and nothing for the rest.

## Decisions

- **Colours:** warm Switchyard colours, always. System, Light and Dark choose between the light and the dark set; System follows the desktop. The Plasma colour scheme is not used.
- **Spacing:** 4, 8, 12, 16, 24. Page edges 24, the sidebar 12, inside cards 16. No control sits closer than 12 to the edge of a window, pane or dialog; the terminal and the lists' scrollbars may touch.
- **Page header:** every full page: 76 high, title, one line of context, actions at the right, a line below. Filters that do not fit go in a second row.
- **Page body:** a centred column with a greatest width (760, 860 for tables); lists beside a detail use the full height.
- **Sidebar:** New agent, search, Inbox, Questions, Plan, then the agents with the room that is left, then Tools (closed at first, remembered; Timeline, Branches, Search old work, Logs, Usage, Machine, Skills & Plugins), Settings, Core's status. Tools opens by itself when the page shown is in it. Hosts is reached through Settings. Limits stays when there are figures. Grouping by state, project or computer stays, as a small button beside the first group.
- **Agent page:** the header has the name with its state, and a line with ticket, tool, computer, repository and branch. Open folder, Open PR and Finish are buttons, the rest is in the "..." menu. The icons of the panel strip have words under them. Panels keep opening over the terminal, so its columns do not change.
- **Settings:** categories at the left. One column of cards; the name and explanation of a setting at the left, its control at the right. What Core stores is saved with a bar at the bottom that appears when something changed (Discard, Save) and does not scroll away. Leaving or quitting with changes asks. Theme and other settings that apply at once keep doing so.
- **Dialogs:** 24 around, buttons at the bottom right with the same margin; labels above fields. A click outside does not close.
- **Words:** as today. "Agents" in Settings is called "Repositories", which is what it lists. Its id stays `agents`.
- Object names used by tests stay on the controls that do the same thing.

## Left to the builder

Sizes scale with the system's font. Focus rings, keyboard order and names for screen readers stay on every control. Contrast is at least 4.5:1 for text in both sets.
