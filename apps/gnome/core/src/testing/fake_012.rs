//! What the fake Core does for progress, the ticket check, what agents should know and
//! attachments (docs/api.md, 0.1.12).

use super::fake_core::FakeData;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::time::Duration;
use switchyard_proto::*;

#[derive(Default)]
pub struct FakeLater {
    /// Says the four capabilities. Off: a Core of an earlier version, which knows none of it.
    pub on: bool,
    /// What `sessions.progress` answers, by agent.
    pub progress: BTreeMap<String, SessionProgress>,
    /// What `inbox.ready` answers, by item.
    pub checks: BTreeMap<String, TicketCheck>,
    /// What `teach.*` answers, by project.
    pub teach: BTreeMap<String, TeachView>,
    pub teach_failure: Option<(i64, String)>,
    /// `sessions.attach` fails with this.
    pub attach_failure: Option<(i64, String)>,
    /// The next answer of one of these methods is read now and sent this much later.
    pub late: HashMap<String, Duration>,
}

impl FakeLater {
    pub(super) fn capabilities(&self) -> &'static [&'static str] {
        if !self.on {
            return &[];
        }
        &[
            CAPABILITY_PROGRESS,
            CAPABILITY_TICKET_CHECK,
            CAPABILITY_TEACH,
            CAPABILITY_ATTACHMENTS,
        ]
    }
}

fn param<'a>(params: &'a Value, name: &str) -> &'a str {
    params[name].as_str().unwrap_or_default()
}

pub(super) fn dispatch(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Result<Value, (i64, String)> {
    let missing = || (error_code::NOT_FOUND, "not found".to_string());
    if !data.later.on {
        return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
    }
    match name {
        method::SESSIONS_PROGRESS => Ok(json!(data
            .later
            .progress
            .get(param(params, "id"))
            .cloned()
            .unwrap_or_default())),
        method::INBOX_READY => {
            let check = data.later.checks.get(param(params, "id"));
            check.map(|c| json!(c)).ok_or_else(missing)
        }
        method::SESSIONS_ATTACH => {
            if let Some(failure) = data.later.attach_failure.clone() {
                return Err(failure);
            }
            let paths: Vec<String> =
                serde_json::from_value(params["paths"].clone()).unwrap_or_default();
            let files: Vec<AttachedFile> = paths
                .iter()
                .map(|path| {
                    let name = path.rsplit('/').next().unwrap_or(path).to_string();
                    AttachedFile {
                        path: format!("/work/.switchyard/attachments/{name}"),
                        name,
                        bytes: 1,
                        kind: AttachmentKind::Other,
                    }
                })
                .collect();
            let typed: Vec<String> = files.iter().map(|f| format!("'{}'", f.path)).collect();
            Ok(json!(Attached {
                files,
                steps: vec![Step::Paste(typed.join(" "))],
            }))
        }
        _ => {
            if let Some(failure) = data.later.teach_failure.clone() {
                return Err(failure);
            }
            let project = param(params, "project").to_string();
            let view = data.later.teach.get_mut(&project).ok_or_else(missing)?;
            match name {
                method::TEACH_LOOK => {
                    view.state = TeachState::Looking;
                    view.looked_at = Some(Utc::now());
                }
                method::TEACH_ADD | method::TEACH_REFUSE => {
                    let id = param(params, "id");
                    let entry = view.entries.iter_mut().find(|e| e.id == id);
                    let entry = entry.ok_or_else(missing)?;
                    if name == method::TEACH_ADD {
                        entry.state = TeachEntryState::Branch;
                        entry.branch = Some("switchyard/agents-know".into());
                        if let Some(line) = params["line"].as_str() {
                            entry.line = line.to_string();
                        }
                    } else if params["undo"].as_bool() == Some(true) {
                        entry.state = TeachEntryState::Open;
                    } else {
                        entry.state = TeachEntryState::Refused;
                    }
                }
                _ => {}
            }
            let view = view.clone();
            if name != method::TEACH_LIST {
                let open = view
                    .entries
                    .iter()
                    .filter(|e| e.state == TeachEntryState::Open)
                    .count() as u32;
                events.push(Event::TeachChanged { project, open });
            }
            Ok(json!(view))
        }
    }
}
