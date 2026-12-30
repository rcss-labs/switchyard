# Yumdrake: failures from all users

Approved by the owner on 2026-12-30. Lines marked "call" are ours and can be changed by the owner.

## Why

The Inbox has only the failed runs that the owner started. The owner also wants to see what fails for others, when they switch it on.

## Today

- `YumdrakeSource::runs` (`crates/intake/src/yumdrake.rs`) already reads everybody's failed runs of 7 days, all pages. `look_at_yumdrake` (`crates/core/src/engine/yumdrake.rs`) keeps those with `requested_by` = the owner.
- The list of runs carries `requested_by_name`, `schedule_name` and `trigger_name` (seen in a real answer on 2026-12-30). Switchyard does not read them yet.
- An item is `HOST/USER ID/RUN NUMBER`, where USER ID is the **login's** user, not the person who ran it. So a run has one item whatever the setting is. Keep this.

## What the owner sees

- On the Yumdrake card, below "Failed runs in the Inbox", a choice of two: **Only my failures** (default) and **Failures from all users**. It is disabled while the source is off, and hidden for a Core without the setting.
- An item of somebody else: a neutral chip with the person's name in the list; "started by NAME ..." in the subtitle; "Started by: NAME, Schedule" in the facts, and the name of the schedule or trigger as a fact of its own. The owner's own items look as today, plus the schedule or trigger fact.
- Yumdrake has no "project": job and environment are in the title, as today.

## Rules

| Case | What happens |
|---|---|
| Switched on | Failures of others that **ended** at or after that moment come in. One that began before and failed after counts. |
| Switched off | Nothing new from others. What is there stays, can be opened, and is still settled when it is fixed. |
| On again | The moment is new. What failed while it was off does not come. |
| Restart, or another setting saved | The moment stays. |
| Fixed by a later run | Settled, as the owner's runs are today. |
| A newer failure | Replaces an older one only when **the same person** started both. Two runs that name nobody (`requested_by` 0) are not of the same person. |
| Already fixed when first seen | Stored as settled, never shown as news (as today). |

"Failures" are the three states of `FAILED_STATES`. Scheduled and triggered runs and restores are included.

## Contract (additive)

Two fields of `Settings`:

- `yumdrake_everyone: bool`, default false.
- `yumdrake_everyone_since: RFC 3339 time`, left out when off. **Core's own:** `settings.save` sets it to now when the switch goes from off to on, removes it when off, and otherwise keeps the stored one whatever was sent.

## Approaches

1. **A switch and a stored moment (chosen).** Small; the moment survives restarts.
2. Store everybody's runs and filter when listing: other people's data is stored without being asked for, and "from that moment" needs a moment all the same.
3. Remember the highest run number at the switch: a run that began before and fails later would be missed.

## Not goals

A Rundeck connector; choosing people, jobs or environments; notices for other people's failures beyond what the Inbox does today.
