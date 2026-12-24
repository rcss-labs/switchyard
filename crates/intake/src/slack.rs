//! Slack intake with a user token (`xoxp-`): the messages the owner marked with the trigger emoji.
//!
//! * `reactions.list` (scope `reactions:read`) finds them.
//! * `conversations.replies` and `conversations.history` (the `*:history` scopes) read what was
//!   said around one, `users.info` (`users:read`) and `conversations.info` give the names.
//! * Comment: `chat.postMessage` in the message's thread (scope `chat:write`).
//!
//! See docs/slack.md.

use crate::error::{first_read, IntakeError};
use crate::http::{percent_encode, send_checked, send_write, HttpClient, HttpRequest, RetryPolicy};
use crate::mrkdwn;
use crate::source::{ensure_kind, truncate_title, Source, Token};
use async_trait::async_trait;
use chrono::{DateTime, Local, Utc};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use switchyard_proto::model::{
    Digest, DigestState, ItemComment, ItemDetail, ItemFact, ItemSection, SourceItem, SourceKind,
};

const SERVICE: &str = "slack";
pub const DEFAULT_API_BASE: &str = "https://slack.com/api";
const MAX_PAGES: usize = 5;
/// Pages of the first look, which is to know every message that is marked already.
const FIRST_PAGES: usize = 200;
/// How many reactions to ask for at once. Slack refuses its own cursor (`invalid_cursor`) when the
/// page ended with a reaction that has a skin tone (`+1::skin-tone-2`). The same page in another
/// size ends elsewhere, so the sizes after the first are tried then; the largest gets furthest.
const PAGE_SIZES: [&str; 9] = ["200", "1000", "150", "100", "70", "40", "20", "7", "3"];
/// Messages read before a marked one that is not inside a thread.
const BEFORE: &str = "15";
/// The most messages of a thread that are kept.
const THREAD_LIMIT: usize = 200;
const THREAD_PAGES: usize = 10;

/// The names Slack gave, kept while the program runs.
#[derive(Debug, Default)]
pub struct SlackPeople(Mutex<HashMap<String, Option<String>>>);

/// What was said around a marked message.
#[derive(Debug, Clone, PartialEq)]
pub struct Conversation {
    /// `#name`, or who a direct message is with; `None` when the token may not ask.
    pub channel: Option<String>,
    /// Oldest first; the message the owner reacted to is `marked`.
    pub messages: Vec<ItemComment>,
    /// The permission the token lacks to read this kind of conversation.
    pub missing: Option<String>,
}

/// How a Slack item looks before there is a summary: who wrote when, and the conversation.
pub fn message_detail(
    channel: Option<&str>,
    messages: Vec<ItemComment>,
    missing: Option<&str>,
) -> ItemDetail {
    let fact = |label: &str, text: String| ItemFact {
        label: label.into(),
        text,
    };
    let marked = messages.iter().find(|m| m.marked);
    let mut facts = Vec::new();
    facts.extend(channel.map(|name| fact("Channel", name.to_string())));
    if let Some(marked) = marked {
        facts.push(fact("From", marked.author.clone()));
        facts.extend(marked.at.map(|at| {
            let local = at.with_timezone(&Local);
            fact("Sent", local.format("%-d %b %Y, %H:%M").to_string())
        }));
    }
    let section = ItemSection {
        title: "Original conversation".into(),
        count: (messages.len() > 1).then(|| messages.len().to_string()),
        note: missing.map(|scope| {
            format!(
                "Only the marked message is here: the Slack token lacks the permission {scope}."
            )
        }),
        comments: messages,
        ..Default::default()
    };
    ItemDetail {
        type_label: "Message".into(),
        facts,
        sections: vec![section],
        digest: Some(Digest {
            state: DigestState::Working,
            problem: None,
        }),
        fetched_at: Some(Utc::now()),
        ..Default::default()
    }
}

/// A message with the owner's trigger emoji, as Slack lists it.
pub struct MarkedMessage {
    channel: String,
    ts: String,
    message: Value,
}

impl MarkedMessage {
    pub fn external_id(&self) -> String {
        format!("{}:{}", self.channel, self.ts)
    }

    pub fn item_id(&self) -> String {
        format!("slack:{}", self.external_id())
    }
}

pub struct Marked {
    /// Whose marks these are, and with which emoji.
    pub of: String,
    pub messages: Vec<MarkedMessage>,
    /// Slack's list was read to its end.
    pub whole: bool,
}

pub struct SlackSource {
    client: Arc<dyn HttpClient>,
    api_base: String,
    token: Token,
    trigger_emoji: String,
    retry: RetryPolicy,
    people: Arc<SlackPeople>,
    unnamed: Mutex<Unnamed>,
}

/// The names that could not be had, so that one poll does not ask for them again.
#[derive(Default)]
struct Unnamed {
    ids: HashSet<String>,
    /// The token may not ask for any.
    all: bool,
}

impl SlackSource {
    pub fn new(client: Arc<dyn HttpClient>, token: Token, trigger_emoji: &str) -> Self {
        Self {
            client,
            api_base: DEFAULT_API_BASE.to_string(),
            token,
            trigger_emoji: trigger_emoji.trim_matches(':').to_string(),
            retry: RetryPolicy::default(),
            people: Arc::default(),
            unnamed: Mutex::default(),
        }
    }

    pub fn with_people(mut self, people: Arc<SlackPeople>) -> Self {
        self.people = people;
        self
    }

    fn authed(&self, request: HttpRequest) -> HttpRequest {
        request.header("Authorization", format!("Bearer {}", self.token.expose()))
    }

    /// Calls a Web API method and turns `ok: false` into an error.
    async fn call_get(&self, method: &str, query: &[(&str, &str)]) -> Result<Value, IntakeError> {
        let mut url = format!("{}/{method}", self.api_base);
        for (i, (key, value)) in query.iter().enumerate() {
            url.push(if i == 0 { '?' } else { '&' });
            url.push_str(&format!("{}={}", key, percent_encode(value)));
        }
        let response = send_checked(
            self.client.as_ref(),
            SERVICE,
            self.authed(HttpRequest::get(url)),
            &self.retry,
        )
        .await?;
        check_ok(response.parse_json(SERVICE)?)
    }

    async fn call_post(&self, method: &str, body: &Value) -> Result<Value, IntakeError> {
        let url = format!("{}/{method}", self.api_base);
        // Every POST of this source changes something.
        let response = send_write(
            self.client.as_ref(),
            SERVICE,
            self.authed(HttpRequest::post_json(url, body)),
            &self.retry,
        )
        .await?;
        check_ok(response.parse_json(SERVICE)?)
    }

    /// The display name of a user; `None` when Slack does not say.
    async fn user_name(&self, id: &str) -> Option<String> {
        if let Some(known) = self.people.0.lock().unwrap().get(id) {
            return known.clone();
        }
        {
            let unnamed = self.unnamed.lock().unwrap();
            if unnamed.all || unnamed.ids.contains(id) {
                return None;
            }
        }
        let name = match self.call_get("users.info", &[("user", id)]).await {
            Ok(answer) => {
                let user = &answer["user"];
                [
                    &user["profile"]["display_name"],
                    &user["profile"]["real_name"],
                    &user["real_name"],
                    &user["name"],
                ]
                .iter()
                .find_map(|v| v.as_str().map(plain_name).filter(|n| !n.is_empty()))
            }
            Err(IntakeError::Api { message, .. }) if message.starts_with("user_not") => None,
            // Not known now; the next poll asks again.
            Err(e) => {
                let mut unnamed = self.unnamed.lock().unwrap();
                if matches!(&e, IntakeError::Api { message, .. } if message.starts_with("missing_scope"))
                {
                    unnamed.all = true;
                } else {
                    unnamed.ids.insert(id.to_string());
                }
                return None;
            }
        };
        self.people
            .0
            .lock()
            .unwrap()
            .insert(id.to_string(), name.clone());
        name
    }

    /// The names of everyone these messages mention or were written by.
    async fn names_in(&self, messages: &[Value]) -> HashMap<String, String> {
        let mut ids = Vec::new();
        for message in messages {
            ids.extend(mrkdwn::user_ids(&raw_text(message)));
            ids.extend(message["user"].as_str().map(str::to_string));
        }
        let mut seen = HashSet::new();
        let mut names = HashMap::new();
        for id in ids {
            if seen.insert(id.clone()) {
                if let Some(name) = self.user_name(&id).await {
                    names.insert(id, name);
                }
            }
        }
        names
    }

    async fn channel_name(&self, channel: &str) -> Option<String> {
        let answer = self
            .call_get("conversations.info", &[("channel", channel)])
            .await
            .ok()?;
        let found = &answer["channel"];
        if found["is_im"].as_bool() == Some(true) {
            let with = found["user"].as_str()?;
            let name = self.user_name(with).await?;
            return Some(format!("Direct message with {name}"));
        }
        if found["is_mpim"].as_bool() == Some(true) {
            return Some("Group message".into());
        }
        found["name"]
            .as_str()
            .map(|name| format!("#{}", plain_name(name)))
    }

    /// The thread that `ts` belongs to or starts: its first message, the one at `keep` and the
    /// newest, at most `THREAD_LIMIT`.
    async fn thread(&self, channel: &str, ts: &str, keep: &str) -> Result<Vec<Value>, IntakeError> {
        let mut messages: Vec<Value> = Vec::new();
        let mut cursor = String::new();
        for _ in 0..THREAD_PAGES {
            let mut query = vec![("channel", channel), ("ts", ts), ("limit", "200")];
            if !cursor.is_empty() {
                query.push(("cursor", cursor.as_str()));
            }
            let answer = self.call_get("conversations.replies", &query).await?;
            // Every page may start with the parent again.
            for message in answer["messages"].as_array().into_iter().flatten() {
                if !messages.iter().any(|kept| kept["ts"] == message["ts"]) {
                    messages.push(message.clone());
                }
            }
            while messages.len() > THREAD_LIMIT {
                // The oldest reply that is not the marked one.
                let drop = if messages[1]["ts"] == keep { 2 } else { 1 };
                messages.remove(drop);
            }
            cursor = next_cursor(&answer);
            if cursor.is_empty() {
                break;
            }
        }
        Ok(messages)
    }

    async fn around(&self, channel: &str, ts: &str) -> Result<Vec<Value>, IntakeError> {
        // For a reply this answers the reply alone, for a parent the whole thread.
        let first = self.thread(channel, ts, ts).await?;
        let marked = first.iter().find(|m| m["ts"] == ts);
        let root = marked.and_then(|m| m["thread_ts"].as_str());
        if let Some(root) = root.filter(|root| *root != ts) {
            return self.thread(channel, root, ts).await;
        }
        let history = self
            .call_get(
                "conversations.history",
                &[("channel", channel), ("latest", ts), ("limit", BEFORE)],
            )
            .await?;
        let mut messages = history["messages"].as_array().cloned().unwrap_or_default();
        messages.reverse();
        messages.retain(|m| m["ts"] != ts);
        if first.is_empty() {
            return Err(IntakeError::Api {
                service: SERVICE,
                message: "message_not_found".into(),
            });
        }
        messages.extend(first);
        Ok(messages)
    }

    /// What was said around the message of this item, with names. Without the permission to read
    /// this kind of conversation, only what the item already holds.
    pub async fn conversation(&self, item: &SourceItem) -> Result<Conversation, IntakeError> {
        let (channel, ts) = reference(item)?;
        let (raw, missing) = match self.around(channel, ts).await {
            Ok(raw) => (raw, None),
            Err(IntakeError::Api { message, .. }) if message.starts_with("missing_scope") => {
                let needed = message.split_once(": ").map(|(_, scope)| scope);
                let scope = needed.unwrap_or(match channel.chars().next() {
                    Some('D') => "im:history",
                    Some('G') => "groups:history",
                    _ => "channels:history",
                });
                (Vec::new(), Some(scope.to_string()))
            }
            Err(e) => return Err(e),
        };
        let messages = if missing.is_some() {
            let held = item.detail.iter().flat_map(|d| &d.sections);
            held.flat_map(|s| s.comments.iter().filter(|m| m.marked))
                .cloned()
                .collect()
        } else {
            let names = self.names_in(&raw).await;
            raw.iter()
                .filter(|m| {
                    !matches!(
                        m["subtype"].as_str(),
                        Some("channel_join" | "channel_leave")
                    )
                })
                .map(|m| comment_of(m, &names, m["ts"] == ts))
                .collect()
        };
        Ok(Conversation {
            channel: self.channel_name(channel).await,
            messages,
            missing,
        })
    }

    /// The messages that have the owner's trigger emoji now. The list is read to its end unless
    /// `known`, the `of` of an earlier look, is still the same.
    pub async fn marked(&self, known: Option<&str>) -> Result<Marked, IntakeError> {
        *self.unnamed.lock().unwrap() = Unnamed::default();
        let auth = self.call_get("auth.test", &[]).await?;
        let user_id = auth["user_id"]
            .as_str()
            .ok_or_else(|| IntakeError::BadResponse {
                service: SERVICE,
                message: "auth.test returned no user_id".into(),
            })?;
        let team = auth["team_id"].as_str().unwrap_or("");
        let mut marked = Marked {
            of: format!("{team}:{user_id}:{}", self.trigger_emoji),
            messages: Vec::new(),
            whole: false,
        };
        let pages = match known == Some(marked.of.as_str()) {
            true => MAX_PAGES,
            false => FIRST_PAGES,
        };
        let mut seen = HashSet::new();
        // Where the last page that was read began, to read it again in another size.
        let mut start = String::new();
        let mut cursor = String::new();
        let (mut read, mut size, mut refused) = (0, 0, 0);
        while read < pages {
            let mut query = vec![("limit", PAGE_SIZES[size]), ("full", "true")];
            if !cursor.is_empty() {
                query.push(("cursor", cursor.as_str()));
            }
            let result = match self.call_get("reactions.list", &query).await {
                Err(IntakeError::Api { message, .. })
                    if message == "invalid_cursor" && !cursor.is_empty() =>
                {
                    refused += 1;
                    if refused < PAGE_SIZES.len() {
                        size = (size + 1) % PAGE_SIZES.len();
                        cursor.clone_from(&start);
                        continue;
                    }
                    if known == Some(marked.of.as_str()) {
                        tracing::warn!("Slack refuses to go on with the list of reactions");
                        break;
                    }
                    // A first look that is not whole would make old messages look new later.
                    return Err(IntakeError::Api {
                        service: SERVICE,
                        message,
                    });
                }
                answer => answer?,
            };
            if read == 0 || cursor != start {
                read += 1;
                refused = 0;
                start.clone_from(&cursor);
            }
            for entry in result["items"].as_array().into_iter().flatten() {
                if entry["type"].as_str() != Some("message") {
                    continue;
                }
                let message = &entry["message"];
                let has_trigger = message["reactions"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|r| {
                        r["name"].as_str() == Some(self.trigger_emoji.as_str())
                            && r["users"].as_array().is_some_and(|users| {
                                users.iter().any(|u| u.as_str() == Some(user_id))
                            })
                    });
                let (Some(channel), Some(ts)) = (entry["channel"].as_str(), message["ts"].as_str())
                else {
                    continue;
                };
                if has_trigger && seen.insert(format!("{channel}:{ts}")) {
                    marked.messages.push(MarkedMessage {
                        channel: channel.to_string(),
                        ts: ts.to_string(),
                        message: message.clone(),
                    });
                }
            }
            cursor = next_cursor(&result);
            if cursor.is_empty() {
                marked.whole = true;
                break;
            }
        }
        Ok(marked)
    }

    /// The inbox item of a marked message, with its link and the names in it.
    pub async fn item(&self, marked: &MarkedMessage) -> SourceItem {
        let MarkedMessage {
            channel,
            ts,
            message,
        } = marked;
        let url = match message["permalink"].as_str() {
            Some(url) => url.to_string(),
            None => self
                .call_get(
                    "chat.getPermalink",
                    &[("channel", channel), ("message_ts", ts)],
                )
                .await
                .ok()
                .and_then(|p| p["permalink"].as_str().map(str::to_string))
                .unwrap_or_default(),
        };
        let names = self.names_in(std::slice::from_ref(message)).await;
        let comment = comment_of(message, &names, true);
        let lookup = |id: &str| names.get(id).cloned();
        let plain = mrkdwn::to_plain(&raw_text(message), &lookup);
        let title = match truncate_title(&plain, 80) {
            empty if empty.is_empty() => "Slack message".to_string(),
            title => title,
        };
        let mut item = message_item(channel, ts, &title, &comment.markdown, &url);
        item.detail = Some(message_detail(None, vec![comment], None));
        item
    }
}

#[async_trait]
impl Source for SlackSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Slack
    }

    async fn poll(&self) -> Result<Vec<SourceItem>, IntakeError> {
        let mut items = Vec::new();
        for message in &self.marked(None).await?.messages {
            items.push(self.item(message).await);
        }
        Ok(items)
    }

    async fn act(&self, item: &SourceItem, action: &str, value: &str) -> Result<(), IntakeError> {
        match action {
            "reply" if !value.trim().is_empty() => self.comment(item, value).await,
            "reply" => Err(IntakeError::Invalid("reply needs a value".into())),
            _ => Err(IntakeError::Invalid(format!("no such action: {action}"))),
        }
    }

    async fn comment(&self, item: &SourceItem, body: &str) -> Result<(), IntakeError> {
        ensure_kind(item, SourceKind::Slack)?;
        let (channel, ts) = reference(item)?;
        // A reply is addressed to the first message of a thread, which the marked one may not
        // be. When the conversation cannot be read, Slack places it by the marked one.
        let read = first_read(self.thread(channel, ts, ts)).await;
        let marked = read.ok().and_then(|messages| {
            let marked = messages.into_iter().find(|m| m["ts"] == ts)?;
            marked["thread_ts"].as_str().map(str::to_string)
        });
        let root = marked.as_deref().unwrap_or(ts);
        // Slack reads these three as the start of a mention or a link.
        let text = body
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        self.call_post(
            "chat.postMessage",
            &json!({"channel": channel, "thread_ts": root, "text": text}),
        )
        .await?;
        Ok(())
    }
}

/// Channel and time of the message an item stands for.
fn reference(item: &SourceItem) -> Result<(&str, &str), IntakeError> {
    let (channel, ts) = item.external_id.split_once(':').ok_or_else(|| {
        IntakeError::Invalid(format!(
            "not a Slack message reference: {}",
            item.external_id
        ))
    })?;
    // Items of saved notes that an earlier version made have no message.
    if channel.starts_with("todo") {
        return Err(IntakeError::Invalid(
            "saved item has no message to reply to".into(),
        ));
    }
    Ok((channel, ts))
}

fn next_cursor(answer: &Value) -> String {
    answer["response_metadata"]["next_cursor"]
        .as_str()
        .unwrap_or("")
        .to_string()
}

fn check_ok(value: Value) -> Result<Value, IntakeError> {
    if value["ok"].as_bool() == Some(true) {
        return Ok(value);
    }
    let mut message = value["error"]
        .as_str()
        .unwrap_or("unknown_error")
        .to_string();
    if message == "missing_scope" {
        let needed = value["needed"].as_str().unwrap_or("");
        let is_scope = |c: char| c.is_ascii_lowercase() || ":._,".contains(c);
        if !needed.is_empty() && needed.chars().all(is_scope) {
            message = format!("{message}: {needed}");
        }
    }
    Err(IntakeError::Api {
        service: SERVICE,
        message,
    })
}

/// A name someone chose, on one line.
fn plain_name(name: &str) -> String {
    let spaced: String = name
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    spaced.trim().chars().take(80).collect()
}

/// The text of a message; a bot's message may have it in an attachment only.
fn raw_text(message: &Value) -> String {
    match message["text"].as_str() {
        Some(text) if !text.is_empty() => text.to_string(),
        _ => message["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| a["text"].as_str().or_else(|| a["fallback"].as_str()))
            .collect::<Vec<_>>()
            .join("\n"),
    }
}

fn time_of(ts: &str) -> Option<DateTime<Utc>> {
    let seconds = ts.split('.').next()?.parse().ok()?;
    DateTime::from_timestamp(seconds, 0)
}

fn comment_of(message: &Value, names: &HashMap<String, String>, marked: bool) -> ItemComment {
    let lookup = |id: &str| names.get(id).cloned();
    let author = match message["user"].as_str() {
        Some(id) => lookup(id).unwrap_or_else(|| plain_name(id)),
        None => message["username"]
            .as_str()
            .or_else(|| message["bot_profile"]["name"].as_str())
            .map_or_else(|| "Unknown".to_string(), plain_name),
    };
    let mut markdown = mrkdwn::to_markdown(&raw_text(message), &lookup);
    for file in message["files"].as_array().into_iter().flatten() {
        let name = plain_name(file["name"].as_str().unwrap_or("attached"));
        if !markdown.is_empty() {
            markdown.push_str("\n\n");
        }
        markdown.push_str(&format!("File: {}", mrkdwn::escape(&name)));
    }
    ItemComment {
        author,
        at: message["ts"].as_str().and_then(time_of),
        markdown,
        marked,
        ..Default::default()
    }
}

fn message_item(channel: &str, ts: &str, title: &str, body: &str, permalink: &str) -> SourceItem {
    let external_id = format!("{channel}:{ts}");
    SourceItem {
        id: format!("slack:{external_id}"),
        source: SourceKind::Slack,
        url: permalink.to_string(),
        title: title.to_string(),
        body: body.to_string(),
        status: "reacted".to_string(),
        external_id,
        seen: false,
        dismissed: false,
        changes: Vec::new(),
        session_id: None,
        detail: None,
        updated_at: time_of(ts).unwrap_or_else(Utc::now),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::{FakeHttp, HttpResponse};

    const MARKED: &str = "1766405100.000300";

    fn message(ts: &str, user: &str, text: &str) -> Value {
        json!({"type": "message", "ts": ts, "user": user, "text": text})
    }

    /// One query parameter of a request.
    fn param(request: &HttpRequest, key: &str) -> String {
        let query = request.url.split_once('?').map_or("", |(_, q)| q);
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(&format!("{key}=")))
            .unwrap_or("")
            .to_string()
    }

    fn method(request: &HttpRequest) -> String {
        let path = request.url.split('?').next().unwrap();
        path.rsplit('/').next().unwrap().to_string()
    }

    fn workspace(request: &HttpRequest) -> Value {
        match method(request).as_str() {
            "auth.test" => json!({"ok": true, "user_id": "U1"}),
            "users.info" => {
                let name = match param(request, "user").as_str() {
                    "U1" => "Alex",
                    "U2" => "Dana",
                    _ => return json!({"ok": false, "error": "user_not_found"}),
                };
                json!({"ok": true, "user": {"real_name": "R", "profile": {"display_name": name}}})
            }
            "conversations.info" => json!({"ok": true, "channel": {"name": "ops-billing"}}),
            "chat.getPermalink" => {
                json!({"ok": true, "permalink": "https://example.slack.com/archives/C1/p1"})
            }
            "chat.postMessage" => json!({"ok": true}),
            _ => json!({"ok": false, "error": "unknown_method"}),
        }
    }

    fn source(
        answers: impl Fn(&HttpRequest) -> Option<Value> + Send + Sync + 'static,
    ) -> (SlackSource, Arc<FakeHttp>) {
        let fake = Arc::new(FakeHttp::new(move |request| {
            let body = answers(request).unwrap_or_else(|| workspace(request));
            HttpResponse::json(200, &body)
        }));
        let slack = SlackSource::new(fake.clone(), Token::new("xoxp-secret"), ":robot_face:");
        (slack, fake)
    }

    fn reacted(channel: &str, message: Value, emoji: &str, by: &str) -> Value {
        let mut message = message;
        message["reactions"] = json!([{"name": emoji, "users": [by], "count": 1}]);
        json!({"type": "message", "channel": channel, "message": message})
    }

    fn marked_item() -> SourceItem {
        let marked = ItemComment {
            author: "Dana".into(),
            markdown: "the stored message".into(),
            marked: true,
            ..Default::default()
        };
        let mut item = message_item("C1", MARKED, "t", "b", "");
        item.detail = Some(message_detail(None, vec![marked], None));
        item
    }

    fn texts(conversation: &Conversation) -> Vec<(&str, bool)> {
        conversation
            .messages
            .iter()
            .map(|m| (m.markdown.as_str(), m.marked))
            .collect()
    }

    fn calls(fake: &FakeHttp) -> Vec<String> {
        fake.requests()
            .iter()
            .map(method)
            .filter(|m| m.starts_with("conversations.") && m != "conversations.info")
            .collect()
    }

    #[tokio::test]
    async fn only_messages_the_owner_marked_with_the_trigger_emoji_are_items() {
        let (slack, fake) = source(|request| {
            (method(request) == "reactions.list").then(|| {
                let marked = message(MARKED, "U2", "*Please* check <@U1>\nsecond &amp; line");
                json!({"ok": true, "items": [
                    reacted("C1", marked, "robot_face", "U1"),
                    reacted("C2", message("1.1", "U2", "theirs"), "robot_face", "U2"),
                    reacted("C3", message("1.2", "U2", "eyes only"), "eyes", "U1"),
                ]})
            })
        });
        let items = slack.poll().await.unwrap();
        assert_eq!(items.len(), 1, "{items:?}");
        let item = &items[0];
        assert_eq!(item.external_id, format!("C1:{MARKED}"));
        assert_eq!(item.status, "reacted");
        assert_eq!(item.title, "Please check @Alex");
        assert_eq!(item.body, "**Please** check @Alex  \nsecond & line");
        assert_eq!(item.url, "https://example.slack.com/archives/C1/p1");
        let detail = item.detail.as_ref().unwrap();
        assert_eq!(detail.type_label, "Message");
        assert_eq!(detail.digest.as_ref().unwrap().state, DigestState::Working);
        let labels: Vec<&str> = detail.facts.iter().map(|f| f.label.as_str()).collect();
        assert_eq!(labels, ["From", "Sent"]);
        assert_eq!(detail.facts[0].text, "Dana");
        let section = &detail.sections[0];
        assert_eq!(section.title, "Original conversation");
        assert!(section.comments[0].marked && !section.collapsed);
        let asked: Vec<String> = fake.requests().iter().map(method).collect();
        assert!(!asked
            .iter()
            .any(|m| m == "search.messages" || m == "todos.list"));
        for request in fake.requests() {
            assert!(!request.url.contains("xoxp-secret"));
            assert_eq!(
                request.header_value("authorization"),
                Some("Bearer xoxp-secret")
            );
        }
    }

    #[tokio::test]
    async fn marked_messages_on_later_pages_are_items_too() {
        let (slack, _) = source(|request| {
            (method(request) == "reactions.list").then(|| {
                let cursor = param(request, "cursor");
                // Slack's cursors go with `limit`; `count` belongs to its older page numbers.
                let by_cursor =
                    !param(request, "limit").is_empty() && param(request, "count").is_empty();
                match cursor.as_str() {
                    "" => json!({"ok": true,
                        "items": [reacted("C1", message("1.1", "U2", "first"), "robot_face", "U1")],
                        "response_metadata": {"next_cursor": "bmV4dA=="}}),
                    "bmV4dA%3D%3D" if by_cursor => json!({"ok": true,
                        "items": [reacted("C1", message("1.2", "U2", "second"), "robot_face", "U1")],
                        "response_metadata": {"next_cursor": ""}}),
                    _ => json!({"ok": false, "error": "invalid_cursor"}),
                }
            })
        });
        let items = slack.poll().await.unwrap();
        let titles: Vec<&str> = items.iter().map(|i| i.title.as_str()).collect();
        assert_eq!(titles, ["first", "second"]);
    }

    /// Slack as it answers: it refuses its own cursor when the page before it ended with a
    /// reaction that has a skin tone. All reactions are on messages the owner marked.
    fn slack_with(toned: fn(usize) -> bool, total: usize) -> (SlackSource, Arc<FakeHttp>) {
        source(move |request| {
            (method(request) == "reactions.list").then(|| {
                let start: usize = param(request, "cursor").parse().unwrap_or(0);
                if start > 0 && toned(start) {
                    return json!({"ok": false, "error": "invalid_cursor"});
                }
                let limit: usize = param(request, "limit").parse().unwrap();
                let end = total.min(start + limit);
                let items: Vec<Value> = (start + 1..=end)
                    .map(|n| {
                        reacted(
                            "C1",
                            message(&format!("{n}.1"), "U2", "m"),
                            "robot_face",
                            "U1",
                        )
                    })
                    .collect();
                let next = if end < total {
                    end.to_string()
                } else {
                    String::new()
                };
                json!({"ok": true, "items": items, "response_metadata": {"next_cursor": next}})
            })
        })
    }

    #[tokio::test]
    async fn a_cursor_slack_refuses_does_not_end_the_list() {
        // The pages of the usual size all end with a skin tone.
        let (slack, _) = slack_with(|n| n % 100 == 0 && n % 1000 != 0, 2500);
        let first = slack.marked(None).await.unwrap();
        assert_eq!((first.messages.len(), first.whole), (2500, true));
        let different: HashSet<&str> = first.messages.iter().map(|m| m.ts.as_str()).collect();
        assert_eq!(different.len(), 2500);
    }

    #[tokio::test]
    async fn when_slack_refuses_every_cursor_only_a_later_look_goes_on_with_the_newest() {
        let (slack, _) = slack_with(|_| true, 2500);
        // Taken for the whole list, it would make old messages look new later.
        let error = slack.marked(None).await.err().unwrap().to_string();
        assert!(error.contains("invalid_cursor"), "{error}");
        let later = slack.marked(Some(":U1:robot_face")).await.unwrap();
        assert_eq!((later.messages.len(), later.whole), (1000, false));
    }

    #[tokio::test]
    async fn the_first_look_reads_the_whole_list_and_later_ones_five_pages() {
        let (slack, fake) = source(|request| {
            (method(request) == "reactions.list").then(|| {
                let page: u32 = param(request, "cursor").parse().unwrap_or(1);
                let text = message(&format!("{page}.1"), "U2", "m");
                let next = if page < 8 {
                    (page + 1).to_string()
                } else {
                    String::new()
                };
                json!({"ok": true, "items": [reacted("C1", text, "robot_face", "U1")],
                       "response_metadata": {"next_cursor": next}})
            })
        });
        let first = slack.marked(None).await.unwrap();
        assert_eq!((first.messages.len(), first.whole), (8, true));
        let later = slack.marked(Some(&first.of)).await.unwrap();
        assert_eq!((later.messages.len(), later.whole), (5, false));
        let asked = fake.requests();
        let asked = asked.iter().filter(|r| method(r) == "reactions.list");
        assert_eq!(asked.count(), 13);
    }

    #[tokio::test]
    async fn a_single_message_comes_with_the_fifteen_before_it() {
        let (slack, fake) = source(|request| match method(request).as_str() {
            "conversations.replies" => {
                Some(json!({"ok": true, "messages": [message(MARKED, "U2", "marked")]}))
            }
            "conversations.history" => {
                assert_eq!(param(request, "latest"), MARKED);
                assert_eq!(param(request, "limit"), "15");
                Some(json!({"ok": true, "messages": [
                    message("1766405000.000100", "U1", "newer"),
                    message("1766404000.000100", "U7", "older"),
                ]}))
            }
            _ => None,
        });
        let got = slack.conversation(&marked_item()).await.unwrap();
        assert_eq!(
            texts(&got),
            [("older", false), ("newer", false), ("marked", true)]
        );
        assert_eq!(got.channel.as_deref(), Some("#ops-billing"));
        assert_eq!(got.missing, None);
        let authors: Vec<&str> = got.messages.iter().map(|m| m.author.as_str()).collect();
        assert_eq!(authors, ["U7", "Alex", "Dana"]);
        assert_eq!(calls(&fake).len(), 2);
    }

    #[tokio::test]
    async fn a_marked_reply_comes_with_its_whole_thread() {
        let root = "1766400000.000100";
        let (slack, fake) = source(move |request| {
            (method(request) == "conversations.replies").then(|| {
                let mut marked = message(MARKED, "U2", "marked reply");
                marked["thread_ts"] = json!(root);
                if param(request, "ts") == MARKED {
                    json!({"ok": true, "messages": [marked]})
                } else {
                    json!({"ok": true, "messages": [message(root, "U1", "question"), marked]})
                }
            })
        });
        let got = slack.conversation(&marked_item()).await.unwrap();
        assert_eq!(texts(&got), [("question", false), ("marked reply", true)]);
        assert_eq!(
            calls(&fake),
            ["conversations.replies", "conversations.replies"]
        );
    }

    #[tokio::test]
    async fn a_message_with_replies_comes_with_what_was_before_and_after() {
        let (slack, _) = source(|request| match method(request).as_str() {
            "conversations.replies" => {
                let mut marked = message(MARKED, "U2", "marked");
                marked["reply_count"] = json!(1);
                marked["thread_ts"] = json!(MARKED);
                Some(json!({"ok": true, "messages": [
                    marked, message("1766406000.000100", "U1", "answer")
                ]}))
            }
            "conversations.history" => Some(json!({"ok": true, "messages": [
                message("1766405000.000100", "U1", "before")
            ]})),
            _ => None,
        });
        let got = slack.conversation(&marked_item()).await.unwrap();
        assert_eq!(
            texts(&got),
            [("before", false), ("marked", true), ("answer", false)]
        );
    }

    #[tokio::test]
    async fn a_long_thread_keeps_its_start_the_marked_message_and_the_newest() {
        let (slack, _) = source(|request| {
            (method(request) == "conversations.replies").then(|| {
                let reply = |n: u32| {
                    let ts = format!("{}.000100", 1_766_000_000 + n);
                    let mut reply = message(&ts, "U1", &format!("m{n}"));
                    reply["thread_ts"] = json!("1766000000.000100");
                    reply
                };
                if param(request, "ts") == MARKED {
                    let mut marked = message(MARKED, "U2", "marked");
                    marked["thread_ts"] = json!("1766000000.000100");
                    return json!({"ok": true, "messages": [marked]});
                }
                let mut marked = message(MARKED, "U2", "marked");
                marked["thread_ts"] = json!("1766000000.000100");
                if param(request, "cursor").is_empty() {
                    let mut messages: Vec<Value> = (0..200).map(reply).collect();
                    messages.insert(5, marked);
                    json!({"ok": true, "messages": messages,
                           "response_metadata": {"next_cursor": "next"}})
                } else {
                    json!({"ok": true, "messages": (200..400).map(reply).collect::<Vec<_>>()})
                }
            })
        });
        let got = slack.conversation(&marked_item()).await.unwrap();
        assert_eq!(got.messages.len(), 200);
        assert_eq!(got.messages[0].markdown, "m0");
        assert!(got.messages.iter().any(|m| m.marked));
        assert_eq!(got.messages[199].markdown, "m399");
    }

    #[tokio::test]
    async fn a_parent_that_comes_with_every_page_is_kept_once() {
        let (slack, _) = source(|request| {
            if method(request) == "conversations.history" {
                return Some(json!({"ok": true, "messages": []}));
            }
            (method(request) == "conversations.replies").then(|| {
                let mut parent = message(MARKED, "U2", "parent");
                parent["thread_ts"] = json!(MARKED);
                parent["reply_count"] = json!(2);
                let reply = |ts: &str| message(ts, "U1", ts);
                if param(request, "cursor").is_empty() {
                    json!({"ok": true, "messages": [parent, reply("1766500000.1")],
                           "response_metadata": {"next_cursor": "next"}})
                } else {
                    json!({"ok": true, "messages": [parent, reply("1766500001.1")]})
                }
            })
        });
        let got = slack.conversation(&marked_item()).await.unwrap();
        let parents = got.messages.iter().filter(|m| m.marked).count();
        assert_eq!((parents, got.messages.len()), (1, 3), "{got:?}");
    }

    #[tokio::test]
    async fn a_name_that_cannot_be_had_is_asked_for_once_in_a_poll() {
        for (error, asked_per_poll) in [("missing_scope", 1), ("internal_error", 2)] {
            let (slack, fake) = source(move |request| match method(request).as_str() {
                "reactions.list" => {
                    let item = |ts: &str, user: &str| {
                        let text = message(ts, user, "<@U2> hi");
                        reacted("C1", text, "robot_face", "U1")
                    };
                    Some(json!({"ok": true, "items":
                        [item("1.1", "U2"), item("1.2", "U3"), item("1.3", "U2")]}))
                }
                "users.info" => Some(json!({"ok": false, "error": error})),
                _ => None,
            });
            let asked = || {
                let requests = fake.requests();
                requests
                    .iter()
                    .filter(|r| method(r) == "users.info")
                    .count()
            };
            slack.poll().await.unwrap();
            assert_eq!(asked(), asked_per_poll, "{error}");
            slack.poll().await.unwrap();
            assert_eq!(asked(), 2 * asked_per_poll, "{error}");
        }
    }

    #[tokio::test]
    async fn without_the_history_the_message_stands_alone_and_the_permission_is_named() {
        let (slack, _) = source(|request| match method(request).as_str() {
            "conversations.replies" => {
                Some(json!({"ok": false, "error": "missing_scope", "needed": "groups:history"}))
            }
            "conversations.info" => Some(json!({"ok": false, "error": "missing_scope"})),
            _ => None,
        });
        let got = slack.conversation(&marked_item()).await.unwrap();
        assert_eq!(texts(&got), [("the stored message", true)]);
        assert_eq!(got.missing.as_deref(), Some("groups:history"));
        assert_eq!(got.channel, None);
    }

    #[tokio::test]
    async fn names_are_asked_once_and_files_are_named() {
        let (slack, fake) = source(|request| match method(request).as_str() {
            "conversations.replies" => {
                let mut marked = message(MARKED, "U2", "<@U1> see");
                marked["files"] = json!([{"name": "plan_v2.pdf"}]);
                Some(json!({"ok": true, "messages": [marked]}))
            }
            "conversations.history" => Some(json!({"ok": true, "messages": [
                message("1.2", "U2", "<@U1>"),
                {"ts": "1.1", "username": "deploybot", "text": "", "attachments": [{"fallback": "build failed"}]},
            ]})),
            "conversations.info" => {
                Some(json!({"ok": true, "channel": {"is_im": true, "user": "U2"}}))
            }
            _ => None,
        });
        let got = slack.conversation(&marked_item()).await.unwrap();
        assert_eq!(got.channel.as_deref(), Some("Direct message with Dana"));
        assert_eq!(got.messages[0].author, "deploybot");
        assert_eq!(got.messages[0].markdown, "build failed");
        assert_eq!(got.messages[2].markdown, "@Alex see\n\nFile: plan_v2.pdf");
        slack.conversation(&marked_item()).await.unwrap();
        let asked = fake
            .requests()
            .iter()
            .filter(|r| method(r) == "users.info")
            .count();
        assert_eq!(asked, 2);
    }

    #[tokio::test]
    async fn api_error_is_reported() {
        let (slack, _) = source(|_| Some(json!({"ok": false, "error": "invalid_auth"})));
        let err = slack.poll().await.unwrap_err();
        assert!(matches!(err, IntakeError::Api { message, .. } if message == "invalid_auth"));
    }

    #[tokio::test]
    async fn comment_replies_in_thread() {
        let (slack, fake) = source(|_| None);
        slack.comment(&marked_item(), "done").await.unwrap();
        let request = fake.requests().pop().unwrap();
        assert!(request.url.ends_with("/chat.postMessage"));
        let body = request.body_json().unwrap();
        assert_eq!(body["channel"], "C1");
        assert_eq!(body["thread_ts"], MARKED);
        assert_eq!(body["text"], "done");
    }

    #[tokio::test]
    async fn a_reply_goes_to_the_thread_of_a_marked_reply_and_stays_text() {
        let parent = "1766405000.000100";
        let (slack, fake) = source(move |request| {
            (method(request) == "conversations.replies").then(|| {
                json!({"ok": true, "messages": [
                    {"ts": MARKED, "thread_ts": parent, "user": "U2", "text": "x"}]})
            })
        });
        slack
            .act(&marked_item(), "reply", "a < b & <!channel>")
            .await
            .unwrap();
        let requests = fake.requests();
        let posted: Vec<_> = requests
            .iter()
            .filter(|r| r.url.ends_with("/chat.postMessage"))
            .collect();
        assert_eq!(posted.len(), 1);
        let body = posted[0].body_json().unwrap();
        assert_eq!(body["thread_ts"], parent);
        assert_eq!(body["text"], "a &lt; b &amp; &lt;!channel&gt;");
        assert!(slack.act(&marked_item(), "reply", " ").await.is_err());
    }

    #[tokio::test]
    async fn comment_on_manual_saved_item_is_rejected() {
        let (slack, fake) = source(|_| None);
        let mut item = marked_item();
        item.external_id = "todo:Tx2".into();
        assert!(slack.comment(&item, "x").await.is_err());
        assert!(fake.requests().is_empty());
    }
}
