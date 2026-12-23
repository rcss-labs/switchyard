//! Changing an item where it is shown: what the owner clicks is sent to its source once.

use super::connectors::{no_longer_accepted, service_name};
use super::inbox::{kind_name, OPEN_LIMIT};
use super::*;
use switchyard_intake::IntakeError;
use switchyard_proto::{
    ActionInput, CommentDraft, InboxAct, InboxPeople, ItemAction, SourceItem, SourceKind,
};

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
        IntakeError::RateLimited { .. } => {
            format!("{service} takes no more requests for now. Nothing was done; try later.")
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
        if item.source == SourceKind::Slack && p.action == "done" {
            let done = self
                .store
                .set_source_item_flags(&item.id, Some(true), Some(true))
                .map_err(store_err)?;
            self.publish_unseen();
            return to_value(&self.with_slack_actions(done));
        }
        let (source, token) = self.source_for(item.source).await.map_err(declined)?;
        if let Err(error) = source.act(&item, &p.action, &value).await {
            let mut answer = refusal(&item, &error, token.expose());
            if unclear(&error) {
                // What it now is says whether it arrived; it is not sent again.
                let read = self.reread(&item).await;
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
        let read = self.reread(&item).await;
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
    async fn reread(&self, item: &SourceItem) -> Result<SourceItem, String> {
        match item.source {
            SourceKind::Slack => {
                let read = self.reread_slack(item).await?;
                Ok(self.with_slack_actions(read))
            }
            _ => self.read_whole(item, OPEN_LIMIT).await,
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
