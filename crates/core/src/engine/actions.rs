//! Changing an item where it is shown: what the owner clicks is sent to its source once.

use super::connectors::{no_longer_accepted, service_name};
use super::inbox::{kind_name, OPEN_LIMIT};
use super::*;
use std::time::Duration;
use switchyard_intake::error::in_words;
use switchyard_intake::IntakeError;
use switchyard_proto::{
    ActionInput, CommentDraft, InboxAct, InboxPeople, ItemAction, SourceItem, SourceKind,
};
use switchyard_secrets::Secret;
use tokio::time::{timeout_at, Instant};

/// Apps give up after about half a minute, so a change is over before that: this long for the
/// change itself, and until `ALL` for reading the item after it.
const CHANGE: Duration = Duration::from_secs(16);
const ALL: Duration = Duration::from_secs(22);

/// Keeps a second change of an item from starting while one is under way.
pub(super) struct Acting<'a> {
    engine: &'a Engine,
    id: String,
}

impl Drop for Acting<'_> {
    fn drop(&mut self) {
        self.engine.acting.lock().unwrap().remove(&self.id);
    }
}

/// A refusal the owner can read, from the source or from Core.
fn declined(reason: impl Into<String>) -> RpcError {
    let reason = reason.into();
    RpcError {
        code: error_code::CONNECTOR_REFUSED,
        data: Some(json!({ "reason": reason })),
        message: reason,
    }
}

/// Whether nobody can say if the source did what was asked.
fn unclear(error: &IntakeError) -> bool {
    matches!(
        error,
        IntakeError::Transport(_)
            | IntakeError::Unavailable { .. }
            | IntakeError::BadResponse { .. }
            | IntakeError::Status {
                status: 500..=599,
                ..
            }
            | IntakeError::Refused {
                status: 500..=599,
                ..
            }
    )
}

/// The error of a call to a source, without the token.
fn refusal(item: &SourceItem, error: &IntakeError, token: &str) -> RpcError {
    let name = kind_name(item.source);
    let service = service_name(name);
    let words = match error {
        IntakeError::Invalid(words) => return invalid(words.clone()),
        IntakeError::NotSent(why) => return nothing_sent(item, why, token),
        error if unclear(error) => {
            return rpc(
                error_code::CONNECTOR_UNREACHABLE,
                format!("{service} gave no clear answer."),
            )
        }
        IntakeError::Login { .. }
        | IntakeError::Status { status: 401, .. }
        | IntakeError::Refused { status: 401, .. } => no_longer_accepted(name),
        IntakeError::Declined(words) => words.clone(),
        IntakeError::Api { message, .. } => match message.strip_prefix("missing_scope: ") {
            Some(scope) => lacks_scope(scope),
            None => format!("{service} refused: {message}"),
        },
        IntakeError::RateLimited { retry_after, .. } => {
            format!("Nothing was sent; try again in {}.", in_words(retry_after))
        }
        IntakeError::Refused { reason, .. } => format!("{service} refused: {reason}"),
        IntakeError::Status {
            status: 403 | 404, ..
        } => format!("{service} does not let this token do that."),
        error => format!("{service}: {error}"),
    };
    match token {
        "" => declined(words),
        token => declined(words.replace(token, "[token]")),
    }
}

/// What was to be read first was not, so there is nothing to be in doubt about.
fn nothing_sent(item: &SourceItem, why: &IntakeError, token: &str) -> RpcError {
    let service = service_name(kind_name(item.source));
    match why {
        IntakeError::RateLimited { .. } => refusal(item, why, token),
        _ => rpc(
            error_code::CONNECTOR_UNREACHABLE,
            format!("{service} cannot be reached. Nothing was sent."),
        ),
    }
}

fn lacks_scope(scope: &str) -> String {
    format!(
        "The Slack token lacks the permission {scope}. Add it to the Slack app and connect again."
    )
}

impl Engine {
    fn item(&self, id: &str) -> Result<SourceItem, RpcError> {
        self.store
            .get_source_item(id)
            .map_err(store_err)?
            .ok_or_else(|| not_found("inbox item"))
    }

    fn acting(&self, id: &str) -> Result<Acting<'_>, RpcError> {
        if !self.acting.lock().unwrap().insert(id.to_string()) {
            return Err(declined("A change of this item is still being sent."));
        }
        Ok(Acting {
            engine: self,
            id: id.to_string(),
        })
    }

    /// What can be done to a Slack item. It is told on the way out: nothing is read for it.
    pub(super) fn with_slack_actions(&self, mut item: SourceItem) -> SourceItem {
        if item.source != SourceKind::Slack {
            return item;
        }
        let action = |id: &str, label: &str, input, blocked| ItemAction {
            id: id.into(),
            label: label.into(),
            input,
            blocked,
            ..Default::default()
        };
        let blocked = self
            .token_lacks("slack", "chat:write")
            .then(|| lacks_scope("chat:write"));
        if let Some(detail) = &mut item.detail {
            detail.actions = vec![
                action("reply", "Reply in thread", ActionInput::Text, blocked),
                action("done", "Done", ActionInput::None, None),
            ];
        }
        item
    }

    pub(super) async fn inbox_act(&self, p: InboxAct) -> ApiResult {
        let item = self.item(&p.id)?;
        let value = p.value.filter(|v| !v.trim().is_empty()).unwrap_or_default();
        let _acting = self.acting(&item.id)?;
        if p.asks {
            self.may_ask(&item, &p.action)?;
        }
        if item.source == SourceKind::Slack && p.action == "done" {
            let done = self
                .store
                .set_source_item_flags(&item.id, Some(true), Some(true))
                .map_err(store_err)?;
            self.aws_seen(&item.id);
            self.publish_unseen();
            return to_value(&self.with_slack_actions(done));
        }
        let started = Instant::now();
        let changed = timeout_at(started + CHANGE, async {
            let (source, token) = self.source_for(item.source).await.map_err(declined)?;
            let sent = source.act(&item, &p.action, &value).await;
            Ok::<_, RpcError>((sent, token))
        });
        let (sent, token) = match changed.await {
            Ok(changed) => changed?,
            Err(_) => {
                let error = IntakeError::Transport("no answer in time".into());
                (Err(error), Secret::new(String::new()))
            }
        };
        let until = started + ALL;
        if let Err(error) = sent {
            let mut answer = refusal(&item, &error, token.expose());
            // A refusal may come of what somebody else did meanwhile.
            if matches!(error, IntakeError::Declined(_)) {
                let _ = self.reread(&item, until).await;
                self.publish_unseen();
            }
            if unclear(&error) {
                // What it now is says whether it arrived; it is not sent again.
                let read = self.reread(&item, until).await;
                self.publish_unseen();
                let name = service_name(kind_name(item.source));
                answer.message = match read {
                    Ok(_) => format!(
                        "{name} gave no clear answer. The item was read again: look at it before \
                         you try again."
                    ),
                    Err(_) => format!(
                        "{name} gave no clear answer. Look at it there before you try again."
                    ),
                };
            }
            return Err(answer);
        }
        let read = self.reread(&item, until).await;
        if p.asks {
            let now = read
                .as_ref()
                .map_or(item.updated_at, |read| read.updated_at);
            self.note_asked(&item.id, now, read.is_ok());
        }
        // Other apps show the item too.
        self.publish_unseen();
        match read {
            Ok(read) => to_value(&read),
            // The change was made; only what it looks like now is not known.
            Err(words) => {
                let mut answer = to_value(&self.with_slack_actions(item))?;
                answer["detail_error"] = words.into();
                Ok(answer)
            }
        }
    }

    /// The item as its source has it now.
    async fn reread(&self, item: &SourceItem, until: Instant) -> Result<SourceItem, String> {
        let limit = OPEN_LIMIT.min(until.saturating_duration_since(Instant::now()));
        match item.source {
            SourceKind::Slack => {
                let read = tokio::time::timeout(limit, self.reread_slack(item))
                    .await
                    .map_err(|_| "Slack did not answer in time")??;
                Ok(self.with_slack_actions(read))
            }
            _ => self.read_whole(item, limit).await,
        }
    }

    pub(super) async fn inbox_people(&self, p: InboxPeople) -> ApiResult {
        let item = self.item(&p.id)?;
        let (source, token) = self.source_for(item.source).await.map_err(declined)?;
        let found = source.people(&item, &p.query).await;
        to_value(&found.map_err(|e| refusal(&item, &e, token.expose()))?)
    }

    pub(super) async fn inbox_draft_comment(&self, id: &str) -> ApiResult {
        let item = self.item(id)?;
        // What a run says may not be sent to an AI (docs/superpowers/specs/2026-12-25-yumdrake-design.md).
        if item.source == SourceKind::Yumdrake {
            return Err(declined("A Yumdrake run takes no comments."));
        }
        // Nor may what AWS says, before an agent starts.
        if item.source == SourceKind::Aws {
            return Err(declined("An AWS item takes no comments."));
        }
        let item = self.item_for_brief(item).await;
        let agent_said = item
            .session_id
            .as_ref()
            .and_then(|id| self.store.get_session(id).ok().flatten())
            .and_then(|session| session.last_message);
        let text = self
            .draft(&item, agent_said.as_deref())
            .await
            .map_err(|why| rpc(error_code::CONNECTOR_UNREACHABLE, why))?;
        to_value(&CommentDraft { text })
    }
}
