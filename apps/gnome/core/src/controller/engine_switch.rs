//! The calls of switching the engine of an agent (docs/api.md, "Switching the engine"). A Core
//! without `engine_switch` is not asked.

use super::Controller;
use crate::agent_kinds::Rows;
use crate::error::{RpcError, RpcResult};
use crate::limit_choice;
use serde_json::{json, Value};
use switchyard_proto::{
    method, AgentConversation, AgentKind, ConversationView, OnLimit, Session, SetOnLimit,
    SwitchEngine, SwitchOption, SwitchWhen, CAPABILITY_ENGINE_SWITCH,
};

/// What the app says when the Core it talks to cannot switch the engine.
const UNSUPPORTED: &str = "Update Switchyard on this computer to switch the engine.";

impl Controller {
    /// Whether the Core has the switch. Without it nothing about switching is shown or asked.
    pub fn engine_switch_supported(&self) -> bool {
        self.snapshot().has(CAPABILITY_ENGINE_SWITCH)
    }

    /// `sessions.switch_options`: each engine, once, with why it cannot be chosen.
    pub fn switch_options(
        &self,
        id: &str,
        done: impl FnOnce(RpcResult<Vec<SwitchOption>>) + Send + 'static,
    ) {
        if !self.engine_switch_supported() {
            return done(Err(RpcError::Local(UNSUPPORTED.into())));
        }
        // An engine this app does not know costs its row, not the list.
        self.request(
            method::SESSIONS_SWITCH_OPTIONS,
            json!({"id": id}),
            |answer: RpcResult<Rows<SwitchOption>>| done(answer.map(|rows| rows.0)),
        );
    }

    /// `sessions.switch_engine`. A refusal is `RpcError::SwitchRefused`; the answer is the session
    /// as it is now, and a switch that waits shows in `Session::switching`.
    pub fn switch_to(
        &self,
        id: &str,
        agent: AgentKind,
        remark: Option<String>,
        when: Option<SwitchWhen>,
        accept_gaps: bool,
        done: impl FnOnce(RpcResult<Session>) + Send + 'static,
    ) {
        if !self.engine_switch_supported() {
            return done(Err(RpcError::Local(UNSUPPORTED.into())));
        }
        let request = SwitchEngine {
            id: id.into(),
            agent,
            remark,
            when,
            accept_gaps,
        };
        match serde_json::to_value(&request) {
            Ok(params) => self.request(method::SESSIONS_SWITCH_ENGINE, params, done),
            Err(e) => done(Err(RpcError::Local(e.to_string()))),
        }
    }

    /// `sessions.switch_cancel`: ends a switch that waits.
    pub fn switch_cancel(&self, id: &str, done: impl FnOnce(RpcResult<Session>) + Send + 'static) {
        if !self.engine_switch_supported() {
            return done(Err(RpcError::Local(UNSUPPORTED.into())));
        }
        self.request(method::SESSIONS_SWITCH_CANCEL, json!({"id": id}), done);
    }

    /// `sessions.conversation`: a page of the conversation of one engine of the session.
    pub fn conversation(
        &self,
        id: &str,
        agent: AgentKind,
        from: Option<u32>,
        count: Option<u32>,
        done: impl FnOnce(RpcResult<ConversationView>) + Send + 'static,
    ) {
        if !self.engine_switch_supported() {
            return done(Err(RpcError::Local(UNSUPPORTED.into())));
        }
        let request = AgentConversation {
            id: id.into(),
            agent,
            from,
            count,
        };
        match serde_json::to_value(&request) {
            Ok(params) => self.request(method::SESSIONS_CONVERSATION, params, done),
            Err(e) => done(Err(RpcError::Local(e.to_string()))),
        }
    }

    /// The choice of Settings alone, over the settings as they are now.
    /// It is sent also when it equals what the app last read, which may be old by now.
    pub fn save_on_limit(
        &self,
        on_limit: OnLimit,
        done: impl FnOnce(RpcResult<()>) + Send + 'static,
    ) {
        if !self.engine_switch_supported() {
            return done(Err(RpcError::Local(UNSUPPORTED.into())));
        }
        let this = self.clone();
        self.inner.client.call_typed(
            method::SETTINGS_GET,
            json!({}),
            move |fresh: RpcResult<Value>| {
                if let Err(e) = fresh {
                    return done(Err(e));
                }
                let mut on_limit = json!(on_limit);
                if let Some(had) = this.inner.client.limit_order(limit_choice::SETTINGS) {
                    limit_choice::keep_unknown(&had, &mut on_limit);
                }
                let params = json!({"settings": {"on_limit": on_limit}});
                this.request(method::SETTINGS_SAVE, params, |r: RpcResult<Value>| {
                    done(r.map(|_| ()))
                });
            },
        );
    }

    /// `sessions.on_limit`: the limit switch of one agent. None goes back to the setting.
    pub fn set_on_limit(
        &self,
        id: &str,
        on_limit: Option<OnLimit>,
        done: impl FnOnce(RpcResult<Session>) + Send + 'static,
    ) {
        if !self.engine_switch_supported() {
            return done(Err(RpcError::Local(UNSUPPORTED.into())));
        }
        let request = SetOnLimit {
            id: id.into(),
            on_limit,
        };
        match serde_json::to_value(&request) {
            Ok(mut params) => {
                // An agent that follows Settings takes its choice from the order there.
                let client = &self.inner.client;
                let had = client
                    .limit_order(id)
                    .or_else(|| client.limit_order(limit_choice::SETTINGS));
                if let Some(had) = had {
                    limit_choice::keep_unknown(&had, &mut params["on_limit"]);
                }
                self.request(method::SESSIONS_ON_LIMIT, params, done)
            }
            Err(e) => done(Err(RpcError::Local(e.to_string()))),
        }
    }
}
