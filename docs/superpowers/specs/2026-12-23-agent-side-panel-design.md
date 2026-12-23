# Agent screen: a panel over the terminal instead of tabs

**Why.** The owner finds the row of tabs above the terminal ugly, and wants the information to appear
over the terminal from the right, without pushing it.

**Goal.** The terminal is always there at its full size. A thin strip of icons on the right opens
Brief, Diff, Rules or Info in a panel over it.

**Not a goal.** Changing what Brief, Diff and Rules show. **It fails if** opening, switching or
closing a panel resizes the terminal, or if Escape stops reaching the agent while the terminal has
the focus.

## Approaches

1. **A panel laid over the terminal, with a fixed strip beside it** (approved by the owner,
   2026-12-23). The terminal keeps its size; part of it is covered while a panel is open.
2. The system's own side panel. Rejected: it pushes the terminal.
3. Small pop-up bubbles from each icon. Rejected: too cramped for a diff.

## Behaviour

- The row of tabs is gone. The strip has four icons, with the name on hover and for screen readers,
  and marks the open one. The terminal has no icon.
- The panel slides in from the right, next to the strip. Diff is wider than the others. In a small
  window the panel is never wider than the terminal area.
- Another icon switches the panel. The same icon, the close button or a click on the terminal closes
  it. Escape closes it only while the focus is in the panel.
- Choosing another agent closes the panel. A notification and "Open terminal" also end at the
  terminal.
- The branch (or folder) and the ticket link, with "Link to ticket…", move from the old row to the
  top of Info.
- The banners above the terminal stay. While a panel is open the terminal is still visible, so a
  banner never needs an "Open terminal" button.

## Order

The Mac app first, with screenshots to the owner. GNOME and KDE follow once the owner likes it.

## Left to the builder

Widths, icons, animation (none when the system asks for reduced motion), and names in the code.
