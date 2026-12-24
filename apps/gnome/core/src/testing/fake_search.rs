//! `search.*` of the fake Core, over invented conversations.

use chrono::{DateTime, Duration, Utc};
use serde_json::{json, Value};
use switchyard_proto::*;

#[derive(Debug, Clone)]
pub struct FakeConversation {
    pub key: String,
    pub agent: AgentKind,
    pub title: String,
    pub folder: String,
    pub at: DateTime<Utc>,
    pub messages: Vec<(MessageKind, String)>,
    pub gone: bool,
    pub folder_exists: bool,
    pub session_id: Option<String>,
}

impl FakeConversation {
    fn project(&self) -> String {
        self.folder.rsplit('/').next().unwrap_or_default().into()
    }
}

#[derive(Debug, Default)]
pub struct FakeSearch {
    pub conversations: Vec<FakeConversation>,
    pub not_searched: Vec<String>,
    pub status: SearchStatus,
}

/// The pieces of a text, the searched words marked. Upper case counts only for ASCII letters.
fn spans(text: &str, words: &[String]) -> Vec<TextSpan> {
    let lower = text.to_ascii_lowercase();
    let mut spans = vec![];
    let mut at = 0;
    while let Some((start, len)) = words
        .iter()
        .filter_map(|w| Some((at + lower[at..].find(&w.to_ascii_lowercase())?, w.len())))
        .min()
    {
        if start > at {
            spans.push(TextSpan {
                text: text[at..start].into(),
                mark: false,
            });
        }
        at = start + len;
        spans.push(TextSpan {
            text: text[start..at].into(),
            mark: true,
        });
    }
    if at < text.len() {
        spans.push(TextSpan {
            text: text[at..].into(),
            mark: false,
        });
    }
    spans
}

fn has(text: &str, word: &str) -> bool {
    text.to_ascii_lowercase()
        .contains(&word.to_ascii_lowercase())
}

impl FakeSearch {
    /// Three invented conversations, and a long one of 5,000 messages.
    pub fn sample() -> FakeSearch {
        use MessageKind::{Agent, Command, Owner};
        let conversation =
            |key: &str, title: &str, folder: &str, days: i64, messages: &[(MessageKind, &str)]| {
                FakeConversation {
                    key: key.into(),
                    agent: if key.starts_with("codex") {
                        AgentKind::Codex
                    } else {
                        AgentKind::Claude
                    },
                    title: title.into(),
                    folder: folder.into(),
                    at: Utc::now() - Duration::days(days),
                    messages: messages.iter().map(|(k, t)| (*k, t.to_string())).collect(),
                    gone: false,
                    folder_exists: true,
                    session_id: None,
                }
            };
        let parts = conversation(
            "claude:aa1",
            "Send large files in parts",
            "/home/u/code/shop-api",
            41,
            &[
                (Owner, "Uploads over 100 MB fail. Send large files in parts."),
                (Agent, "I will use multipart upload with parts of 8 MB."),
                (Command, "cargo test -p shop-api upload"),
                (Agent, "A part that fails is sent again, at most three times. The multipart upload is aborted after the third."),
                (Owner, "Good. Also write it in the README."),
                (Agent, "Done: the README says how multipart upload is retried."),
            ],
        );
        let mut proxy = conversation(
            "codex:bb2",
            "Timeouts behind the proxy",
            "/home/u/code/infra",
            3,
            &[
                (Owner, "The multipart upload times out behind nginx."),
                (Agent, "proxy_read_timeout is 60 s. I raised it to 300 s."),
            ],
        );
        proxy.gone = true;
        let hebrew = conversation(
            "claude:cc3",
            "תיקון העלאת קבצים",
            "/home/u/code/shop-web",
            9,
            &[
                (
                    Owner,
                    "העלאת קבצים גדולים נכשלת בדפדפן. תקן את ה־multipart.",
                ),
                (Agent, "תיקנתי את multipart: כל חלק נשלח שוב אחרי כישלון."),
            ],
        );
        let mut long = conversation(
            "claude:dd4",
            "Read a very long log",
            "/home/u/code/logs",
            60,
            &[],
        );
        long.messages = (0..5000)
            .map(|n| {
                let text = match n {
                    2500 => "Find the needle in the build logs.".to_string(),
                    2600 => format!(
                        "{}the needle is in this line\n{}",
                        "compiling a part of the shop\n".repeat(18_000),
                        "linking\n".repeat(64_000)
                    ),
                    4400 => "The needle again: the cache key was wrong.".to_string(),
                    n => format!("Step {n} of the log is read."),
                };
                (if n % 2 == 0 { Owner } else { Agent }, text)
            })
            .collect();
        FakeSearch {
            conversations: vec![parts, proxy, hebrew, long],
            not_searched: vec!["build-mini".into()],
            status: SearchStatus {
                files_done: 4,
                files_total: 4,
                conversations: 4,
                index_bytes: 48_000_000,
                ..SearchStatus::default()
            },
        }
    }

    pub(super) fn answer(
        &mut self,
        method_name: &str,
        params: &Value,
        sessions: &mut Vec<Session>,
        events: &mut Vec<Event>,
    ) -> Result<Value, (i64, String)> {
        let decode = |e: serde_json::Error| (error_code::INVALID_PARAMS, e.to_string());
        let conflict = |why: String| Err((error_code::CONFLICT, why));
        let missing = || (error_code::NOT_FOUND, "no such conversation".to_string());
        match method_name {
            method::SEARCH_QUERY => {
                let query: SearchQuery = serde_json::from_value(params.clone()).map_err(decode)?;
                let words: Vec<String> = query.words.split_whitespace().map(Into::into).collect();
                if words.len() > 64 {
                    return Err((error_code::INVALID_PARAMS, "more than 64 words".into()));
                }
                let mut hits: Vec<SearchHit> = self
                    .conversations
                    .iter()
                    .filter(|c| query.project.as_ref().is_none_or(|p| *p == c.project()))
                    .filter(|c| query.agent.is_none_or(|a| a == c.agent))
                    .filter(|c| query.since.is_none_or(|since| c.at >= since))
                    .filter(|c| {
                        words
                            .iter()
                            .all(|w| c.messages.iter().any(|m| has(&m.1, w)))
                    })
                    .filter_map(|c| {
                        let n = c
                            .messages
                            .iter()
                            .position(|m| words.iter().any(|w| has(&m.1, w)))?;
                        let lines = c.messages[n..]
                            .iter()
                            .take(2)
                            .map(|m| spans(&m.1.chars().take(200).collect::<String>(), &words))
                            .collect();
                        Some(SearchHit {
                            key: c.key.clone(),
                            agent: c.agent,
                            host: "local".into(),
                            title: c.title.clone(),
                            project: c.project(),
                            folder: c.folder.clone(),
                            at: c.at,
                            message: n as u32,
                            lines,
                            gone: c.gone,
                            folder_exists: c.folder_exists,
                            session_id: c.session_id.clone(),
                        })
                    })
                    .collect();
                hits.sort_by(|a, b| b.at.cmp(&a.at));
                let limit = query.limit.unwrap_or(50) as usize;
                let offset = (query.offset as usize).min(hits.len());
                let more = hits.len() > offset + limit;
                let hits = hits.into_iter().skip(offset).take(limit).collect();
                Ok(json!(SearchResults {
                    hits,
                    more,
                    not_searched: self.not_searched.clone(),
                    status: self.status.clone(),
                }))
            }
            method::SEARCH_CONVERSATION => {
                let asked: SearchConversation =
                    serde_json::from_value(params.clone()).map_err(decode)?;
                let words: Vec<String> = asked.words.split_whitespace().map(Into::into).collect();
                let c = self
                    .conversations
                    .iter()
                    .find(|c| c.key == asked.key)
                    .ok_or_else(missing)?;
                let total = c.messages.len();
                let count = asked.count.unwrap_or(60) as usize;
                let start = match asked.around {
                    Some(around) => (around as usize)
                        .saturating_sub(count / 2)
                        .min(total.saturating_sub(count)),
                    None => (asked.from.unwrap_or(0) as usize).min(total),
                };
                let end = total.min(start + count);
                Ok(json!(ConversationView {
                    key: c.key.clone(),
                    agent: c.agent,
                    title: c.title.clone(),
                    project: c.project(),
                    folder: c.folder.clone(),
                    gone: c.gone,
                    folder_exists: c.folder_exists,
                    session_id: c.session_id.clone(),
                    matches: (0..total)
                        .filter(|&n| words.iter().any(|w| has(&c.messages[n].1, w)))
                        .map(|n| n as u32)
                        .collect(),
                    messages: (start..end)
                        .map(|n| ConversationMessage {
                            n: n as u32,
                            kind: c.messages[n].0,
                            at: None,
                            text: spans(&c.messages[n].1, &words),
                            cut: false,
                        })
                        .collect(),
                    earlier: start > 0,
                    later: end < total,
                }))
            }
            method::SEARCH_CONTINUE => {
                let asked: SearchContinue =
                    serde_json::from_value(params.clone()).map_err(decode)?;
                let c = self
                    .conversations
                    .iter_mut()
                    .find(|c| c.key == asked.key)
                    .ok_or_else(missing)?;
                if c.session_id.is_some() {
                    return conflict(
                        "an agent of Switchyard has this conversation: open it".into(),
                    );
                }
                if c.gone {
                    return conflict("the original is gone, so it cannot be continued".into());
                }
                if asked.folder.is_none() && !c.folder_exists {
                    return conflict(format!("the folder {} is gone; choose another", c.folder));
                }
                let mut session = sessions
                    .first()
                    .cloned()
                    .ok_or((error_code::NOT_FOUND, "no sample agent".into()))?;
                session.id = format!("continued-{}", c.key.replace(':', "-"));
                session.name = c.title.clone();
                session.agent = c.agent;
                session.path = asked.folder.unwrap_or_else(|| c.folder.clone());
                session.state = SessionState::Running;
                session.waiting_reason = None;
                session.question = None;
                session.source_item_id = None;
                session.pr_url = None;
                c.session_id = Some(session.id.clone());
                sessions.push(session.clone());
                events.push(Event::SessionChanged(session.clone()));
                Ok(json!(session))
            }
            method::SEARCH_STATUS => {
                let mut status = self.status.clone();
                status.projects = self.conversations.iter().map(|c| c.project()).collect();
                status.projects.sort();
                status.projects.dedup();
                Ok(json!(status))
            }
            method::SEARCH_REBUILD => {
                // As Core: it answers with the emptied index, and says later that it reads.
                self.status.indexing = false;
                self.status.files_done = 0;
                self.status.conversations = 0;
                let emptied = self.status.clone();
                events.push(Event::SearchIndexChanged(emptied.clone()));
                self.status.indexing = true;
                events.push(Event::SearchIndexChanged(self.status.clone()));
                Ok(json!(emptied))
            }
            _ => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        }
    }
}
