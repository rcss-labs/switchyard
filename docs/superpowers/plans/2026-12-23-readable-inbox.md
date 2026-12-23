# Readable Inbox: plan

Spec: `docs/superpowers/specs/2026-12-23-readable-inbox-design.md`. Every task: failing test first, focused tests, commit. Tasks 1 and 2 share `crates/core/src/engine/inbox.rs`; task 1 owns the file, task 2 adds `engine/digest.rs`.

- [ ] **1. Jira, GitHub, `inbox.open`, storage, brief.** Files: `crates/intake/src/{adf,markdown,jira,github,source,brief}.rs`, `crates/store/src/lib.rs`, `crates/core/src/engine/{inbox,sessions}.rs`, `docs/api.md`. New `Source::detail(&self, item: &SourceItem) -> Result<SourceItem, IntakeError>`. Tests: every ADF node of the spec, nested lists and tables, Markdown signs in text; HTML in GitHub text with code blocks untouched; layout of a full and of an almost empty ticket and pull request; missing permission for checks; source down gives the stored item and `detail_error`; upgrade does not make items unseen, a real edit does; `inbox.list` is slim; the brief has comments.
- [ ] **2. Slack and the summary.** Files: `crates/intake/src/{slack,mrkdwn}.rs`, `crates/core/src/engine/{digest,suggest,connectors,admin}.rs`, `docs/slack.md`. The headless run of `suggest.rs` becomes a shared function with schema, prompt, model and time limit as parameters. Tests: thread, single message, message with replies, missing history permission; names and links in mrkdwn; summary ready, failed, tried again, cut off by a restart; invented links dropped; dismissed not summarized; old mentions and saved items deleted, linked ones kept; permissions in `connectors.list`.
- [ ] **3. Mac.** `apps/macos`: models, `InboxDetail` from `ItemDetail`, `MarkdownView` with everything in "Markdown", list row, Slack settings, fake Core with a rich sample of every source. Pictures go to the owner before tasks 4 and 5 are finished.
- [ ] **4. GNOME**, **5. KDE**: the same.
- [ ] **6.** Join, review, one pull request, version 0.1.9.

**Review focus:** a very long ticket or table in a narrow window; Hebrew; an item that changes while it is open; a Core older than the app; a summary that arrives after the item was dismissed.
