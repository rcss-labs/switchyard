//! Reading the conversation of an engine of a session in pages (`sessions.conversation`): the
//! working engine or a paused one. The Runner reads the files; this shapes the page for an app.

use super::{internal, not_found, to_value, ApiResult, Engine};
use std::path::Path;
use switchyard_conversation::Who;
use switchyard_proto::{
    kinds, AgentConversation, AgentKind, ConversationMessage, ConversationView, MessageKind,
    TextSpan, LOCAL_HOST,
};

const PAGE_COUNT: u32 = 60;
const MAX_PAGE_COUNT: u32 = 200;

fn message_kind(who: Who) -> MessageKind {
    match who {
        Who::Owner => MessageKind::Owner,
        Who::Agent => MessageKind::Agent,
        Who::Command => MessageKind::Command,
        Who::Output | Who::Missing => MessageKind::Output,
    }
}

fn plain(text: String) -> Vec<TextSpan> {
    vec![TextSpan { text, mark: false }]
}

impl Engine {
    pub(super) async fn conversation_page(&self, ask: AgentConversation) -> ApiResult {
        let session = self.session(&ask.id)?;
        let agent = ask.agent;
        let has_tab = session.engines.iter().any(|tab| tab.agent == agent);
        if agent != session.agent && !has_tab {
            return Err(not_found("engine"));
        }
        let mut conversations = session.conversations_of(agent);
        // A Claude agent's first conversation has the agent's own id.
        if agent == AgentKind::Claude && conversations.is_empty() {
            conversations.push(session.id.clone());
        }
        let key_id = conversations.last().cloned().unwrap_or_default();
        let folder = Some(session.path.as_str()).filter(|path| !path.is_empty());
        let count = ask.count.unwrap_or(PAGE_COUNT).clamp(1, MAX_PAGE_COUNT);
        let engine = switchyard_runner::handover::EngineAsk {
            agent,
            conversations,
            since: None,
        };
        let workspace = self.workspace(&session.host)?;
        let opencode = match agent {
            AgentKind::Opencode => self.opencode_for(&session.host, &workspace).await,
            _ => None,
        };
        let page = workspace
            .conversation_page(&session.id, folder, engine, ask.from, count, opencode)
            .await
            .map_err(internal)?;

        let mut messages: Vec<ConversationMessage> = page
            .entries
            .iter()
            .enumerate()
            .map(|(i, entry)| ConversationMessage {
                n: page.from + i as u32,
                kind: message_kind(entry.who),
                at: entry.at,
                text: plain(entry.text.clone()),
                cut: entry.cut,
            })
            .collect();
        let shown = page.from as u64 + page.entries.len() as u64;
        let later = shown < page.total as u64;
        // A gap is not an entry, so its `n` lies past the end of the conversation. Only the last
        // page says them: on an earlier one they would stand in the middle.
        if !later {
            messages.extend(
                page.gaps
                    .iter()
                    .enumerate()
                    .map(|(i, gap)| ConversationMessage {
                        n: page.total + i as u32,
                        kind: MessageKind::Output,
                        at: None,
                        text: plain(gap.clone()),
                        cut: false,
                    }),
            );
        }

        let folder_exists = session.host == LOCAL_HOST
            && !session.path.is_empty()
            && Path::new(&session.path).is_dir();
        let view = ConversationView {
            key: format!("{}:{key_id}", kinds::of(agent).wire),
            agent,
            title: session.name.clone(),
            project: session
                .path
                .rsplit('/')
                .next()
                .unwrap_or_default()
                .to_string(),
            folder: session.path.clone(),
            gone: session.copy_removed_at.is_some(),
            folder_exists,
            session_id: Some(session.id.clone()),
            matches: Vec::new(),
            messages,
            earlier: page.from > 0,
            later,
        };
        to_value(&view)
    }
}
