//! Which Slack messages were marked at the last look, so that only newly marked ones come into the
//! inbox. Slack does not say when a reaction was added (`docs/slack.md`).

use super::*;
use std::collections::BTreeSet;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use switchyard_intake::slack::SlackSource;
use switchyard_intake::IntakeError;
use switchyard_proto::{Digest, DigestState, SourceItem};

#[derive(Debug, Clone, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Known {
    /// Whose marks these are, and with which emoji.
    of: String,
    messages: BTreeSet<String>,
}

/// In a file of its own: a new table would keep an older Switchyard from opening the database.
pub(super) struct SlackMarks {
    file: PathBuf,
    /// `None` before the first look.
    known: Mutex<Option<Known>>,
    /// `known` could not be written yet.
    unsaved: AtomicBool,
    /// One look at a time: an older answer must not replace what a newer one found.
    looking: tokio::sync::Mutex<()>,
}

impl SlackMarks {
    pub(super) fn load(data_dir: &Path) -> Self {
        let file = data_dir.join("slack-marks.json");
        let known = match std::fs::read(&file) {
            Ok(text) => serde_json::from_slice(&text).map_err(std::io::Error::other),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        };
        let known = known.unwrap_or_else(|e| {
            tracing::warn!("which Slack messages were marked is not known any more: {e}");
            None
        });
        Self {
            file,
            known: Mutex::new(known),
            unsaved: AtomicBool::new(false),
            looking: Default::default(),
        }
    }

    /// Whose marks are known, and with which emoji.
    fn known_of(&self) -> Option<String> {
        let known = self.known.lock().unwrap();
        known.as_ref().map(|known| known.of.clone())
    }

    fn of(&self, of: &str) -> Option<BTreeSet<String>> {
        let known = self.known.lock().unwrap();
        let known = known.as_ref().filter(|known| known.of == of)?;
        Some(known.messages.clone())
    }

    fn keep(&self, next: Known) {
        let mut known = self.known.lock().unwrap();
        if known.as_ref() == Some(&next) && !self.unsaved.load(Ordering::Relaxed) {
            return;
        }
        let new = self.file.with_extension("json.new");
        let written = serde_json::to_vec(&next)
            .map_err(std::io::Error::other)
            .and_then(|text| std::fs::write(&new, text))
            .and_then(|()| std::fs::rename(&new, &self.file));
        self.unsaved.store(written.is_err(), Ordering::Relaxed);
        if let Err(e) = written {
            tracing::warn!("cannot remember which Slack messages are marked: {e}");
        }
        *known = Some(next);
    }
}

/// What is known after a look. A message is forgotten only when the whole list was read: an old
/// one that a later look reaches again is not new.
fn after_look(
    before: Option<BTreeSet<String>>,
    mut found: BTreeSet<String>,
    whole: bool,
) -> BTreeSet<String> {
    if !whole {
        found.extend(before.unwrap_or_default());
    }
    found
}

impl Engine {
    /// Stores the messages marked since the last look. The first look only remembers what is
    /// marked. What cannot be stored is added to `errors` and tried again at the next look.
    pub(super) async fn look_at_slack(
        &self,
        source: &SlackSource,
        errors: &mut Vec<String>,
    ) -> Result<(), IntakeError> {
        let _one_at_a_time = self.slack_marks.looking.lock().await;
        let known_of = self.slack_marks.known_of();
        let marked = source.marked(known_of.as_deref()).await?;
        let before = self.slack_marks.of(&marked.of);
        let mut found = BTreeSet::new();
        let mut kept_all = true;
        for message in &marked.messages {
            let external_id = message.external_id();
            let new = before.as_ref().is_some_and(|b| !b.contains(&external_id));
            let stored = self.store.get_source_item(&message.item_id());
            // Stored by an earlier version, as a mention or without the conversation, or its link
            // could not be had.
            let outdated = matches!(&stored, Ok(Some(item))
                if item.status != "reacted" || item.detail.is_none() || item.url.is_empty());
            if new || outdated {
                let item = source.item(message).await;
                let mut kept = self.store_polled(&item);
                if new && matches!(stored, Ok(Some(_))) {
                    kept = kept.and_then(|()| self.bring_back(&item));
                }
                if let Err(e) = kept {
                    errors.push(format!("Slack: {e}"));
                    kept_all = false;
                    if new {
                        continue;
                    }
                }
            }
            found.insert(external_id);
            // At once: after a stop in the middle it would seem marked again.
            if new {
                self.slack_marks.keep(Known {
                    of: marked.of.clone(),
                    messages: after_look(before.clone(), found.clone(), false),
                });
            }
        }
        self.slack_marks.keep(Known {
            of: marked.of,
            messages: after_look(before, found, marked.whole),
        });
        // Only now: the marked ones among them are `reacted`, with their flags.
        if kept_all {
            self.forget_old_slack();
        }
        Ok(())
    }

    /// The owner marked a message again that the inbox had before.
    fn bring_back(&self, item: &SourceItem) -> Result<(), StoreError> {
        self.store.update_source_item(&item.id, |item| {
            item.dismissed = false;
            item.seen = false;
            // Put away while it waited for its summary, which may have been made all the same.
            if item.session_id.is_none() {
                if let Some(detail) = &mut item.detail {
                    let state = match digest::is_summarized(detail) {
                        true => DigestState::Ready,
                        false => DigestState::Working,
                    };
                    detail.digest.get_or_insert(Digest {
                        state,
                        problem: None,
                    });
                }
            }
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_forgotten_only_when_the_whole_list_was_read() {
        let set = |ids: &[&str]| ids.iter().map(|id| id.to_string()).collect::<BTreeSet<_>>();
        let before = Some(set(&["old", "kept"]));
        let found = set(&["kept", "new"]);
        assert_eq!(after_look(before.clone(), found.clone(), true), found);
        assert_eq!(
            after_look(before, found, false),
            set(&["old", "kept", "new"])
        );
    }
}
