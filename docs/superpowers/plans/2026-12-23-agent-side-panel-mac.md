# Agent side panel (Mac app) Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: superpowers:executing-plans. Steps use checkboxes.

**Goal:** Brief, Diff, Rules and Info open in a panel over a terminal that never changes size.

**Architecture:** `AppStore` holds which panel is open (or none) instead of a tab per agent. `AgentView`
always shows the terminal, with a fixed strip beside it and the panel as an overlay.

**Tech Stack:** Swift 6, SwiftUI, Swift Testing. **Spec:** `docs/superpowers/specs/2026-12-23-agent-side-panel-design.md`

## Global Constraints

- Opening, switching or closing a panel never changes the terminal's frame.
- Escape reaches the agent whenever the terminal has the focus.
- No animation when the system asks for reduced motion. Every icon has a tooltip and an accessibility label.
- Strip 40 pt; panel 440 pt; Diff 720 pt; never wider than the terminal area.
- What Brief, Diff and Rules show does not change. No GNOME or KDE change in this plan.

## Review Focus

- An agent without a terminal (interrupted, failed, scratch): strip and panels work, the card's button stays usable.
- A narrow window: the panel is clamped, and its close button stays visible.
- Text selection and scrolling inside a panel do not close it.
- A notification for the agent already on screen closes the panel.
- State saved by an earlier version with remembered tabs still loads.

### Task 1: Which panel is open

**Files:** `apps/macos/Sources/SwitchyardKit/AppStore.swift`; tests `WaitingTests.swift`,
`ExtensionsAndViewStateTests.swift` in `apps/macos/Tests/SwitchyardKitTests`.

**Produces:** `enum AgentPanel: String, CaseIterable, Identifiable, Sendable { case brief, diff, rules, info }`
with `title: String` and `symbol: String` (SF Symbol); on `AppStore`: `private(set) var panel: AgentPanel?`,
`func toggle(_ panel: AgentPanel)`, `func closePanel()`, `func open(agent id: String, panel: AgentPanel? = nil)`.
`AgentTab`, `tab`, `tabs` and their saved form go.

- [ ] Write failing tests: `togglingOpensSwitchesAndCloses` (nil → diff → rules → nil);
  `anotherAgentStartsAtItsTerminal` (panel is nil after a route change to another agent or screen);
  `aNoticeEndsAtTheTerminal` (panel open on s3, `openFromNotice(.waitingOnYou, "s3")` → nil);
  `viewStateOfAnEarlierVersionStillLoads` (saved state with remembered tabs: the other fields load).
  Replace the old assertions on tabs.
- [ ] Run `swift test --filter` for them; they fail for the missing names. Implement. They pass. Commit.

### Task 2: Strip, panel and terminal

**Files:** create `apps/macos/Sources/Switchyard/AgentPanel.swift` (`AgentPanelStrip`, `AgentPanelOverlay`);
modify `AgentView.swift` (no `TabRow`; `LinkTicketSheet` stays), `AgentTabs.swift` (top of Info: branch or folder,
ticket link, "Link to ticket…", without repeating a row Info already has), `MenuBar.swift`, `Snapshot.swift`,
`DirectTerminalPane.swift` (comments).

**Produces:** `static func width(for: AgentPanel, available: CGFloat) -> CGFloat`, in SwitchyardKit so it is tested.

- [ ] Failing test `aPanelIsNeverWiderThanTheTerminalArea` (440 and 720 with room; 300 when 300 is available). Implement; pass.
- [ ] Layout: terminal and strip side by side; the panel is an overlay on the terminal's area, trailing. Closing by the
  same icon, the close button, Escape with the focus in the panel, or a click on the terminal area. That click still
  reaches the terminal; the wheel over the uncovered part keeps scrolling the terminal. Closing gives the terminal the focus.
- [ ] The banner no longer has "Open terminal", and always treats the terminal as shown.
- [ ] Snapshot steps for each panel; a check in the snapshot run that the terminal's size is the same with every panel
  open and closed. Look at each picture, light and dark, at a normal and a narrow width.
- [ ] Update `docs/` where it describes the tabs. Run the whole Mac app suite. Commit.
