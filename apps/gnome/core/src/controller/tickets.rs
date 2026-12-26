//! Changing an item and the templates (docs/api.md, "Changing an item" and "Templates").

use super::*;
use crate::api_types::Template;
use crate::itemactions::Outgoing;
use crate::startplan::Work;

/// Core said that the change was made and the item could not be read: it is read once more.
const READ_AGAIN_AFTER: Duration = Duration::from_secs(3);

impl Controller {
    /// `inbox.act`, sent once. After an error the item is read again; nothing is sent again.
    pub fn act_item(&self, sent: &Outgoing, done: impl FnOnce(RpcResult<()>) + Send + 'static) {
        let mut params = json!({"id": sent.item, "action": sent.action});
        if let Some(value) = &sent.value {
            params["value"] = json!(value);
        }
        let (this, id) = (self.clone(), sent.item.clone());
        self.inner
            .client
            .call(method::INBOX_ACT, params, move |result| {
                let answer = result.and_then(|value| {
                    let detail_error = value
                        .get("detail_error")
                        .and_then(Value::as_str)
                        .map(str::to_string);
                    serde_json::from_value::<SourceItem>(value)
                        .map(|item| (item, detail_error))
                        .map_err(|e| RpcError::Decode(e.to_string()))
                });
                match answer {
                    Ok((item, detail_error)) => {
                        let again = detail_error.is_some();
                        this.update(|s| s.keep_acted(item, detail_error));
                        done(Ok(()));
                        if again {
                            std::thread::spawn(move || {
                                std::thread::sleep(READ_AGAIN_AFTER);
                                this.open_item(&id);
                            });
                        }
                    }
                    Err(error) => {
                        done(Err(error));
                        this.open_item(&id);
                    }
                }
            });
    }

    /// Only the answer to the last question counts, and it is asked again when a template was
    /// saved, deleted or sorted from here while it was on its way.
    pub fn load_templates(&self) {
        let (mut asked, mut changes) = (0, 0);
        self.update(|s| {
            s.templates_asked += 1;
            (asked, changes) = (s.templates_asked, s.templates_changes);
        });
        let this = self.clone();
        self.inner.client.call_typed(
            method::TEMPLATES_LIST,
            json!({}),
            move |result: RpcResult<Vec<Template>>| {
                let mut again = false;
                this.update(|s| {
                    if s.templates_asked != asked {
                        return;
                    }
                    again = s.templates_changes != changes;
                    if !again {
                        apply_remote(&mut s.templates, result);
                    }
                });
                if again {
                    this.load_templates();
                }
            },
        );
    }

    /// Starts one agent of a start of several, and marks its ticket at once.
    pub fn start_line(&self, work: &Work, done: impl FnOnce(RpcResult<Session>) + Send + 'static) {
        let this = self.clone();
        let item = work.item.clone();
        let done = move |result: RpcResult<Session>| {
            if let Ok(session) = &result {
                this.update(|s| {
                    if let Some(known) = s.inbox.iter_mut().find(|i| i.id == item) {
                        known.session_id = Some(session.id.clone());
                    }
                });
            }
            done(result);
        };
        match &work.retry {
            Some(id) => self.retry_agent(id, done),
            None => self.request(
                method::SESSIONS_CREATE,
                crate::agent_kinds::create_params(&work.request, work.agent),
                done,
            ),
        }
    }

    /// The agents as Core has them now, to see whether an unconfirmed start made one.
    pub fn sessions_now(&self, done: impl FnOnce(RpcResult<Vec<Session>>) + Send + 'static) {
        self.request(method::SESSIONS_LIST, json!({}), done);
    }

    pub fn people(
        &self,
        id: &str,
        query: &str,
        done: impl FnOnce(RpcResult<Vec<Person>>) + Send + 'static,
    ) {
        self.request(
            method::INBOX_PEOPLE,
            json!({"id": id, "query": query}),
            done,
        );
    }

    /// Core gives the agent 90 s to write it; no limit of this app's own.
    pub fn draft_comment(
        &self,
        id: &str,
        done: impl FnOnce(RpcResult<CommentDraft>) + Send + 'static,
    ) {
        self.request(method::INBOX_DRAFT_COMMENT, json!({"id": id}), done);
    }
}
