//! What the fake Core does for changing items (docs/api.md).

use super::fake_core::{inbox_changed, FakeData};
use crate::api_types::Template;
use chrono::Utc;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::Duration;
use switchyard_proto::*;

#[derive(Default)]
pub struct FakeTickets {
    /// None answers method-not-found, like a Core that predates templates.
    pub templates: Option<Vec<Template>>,
    /// The next list is read now and sent this much later.
    pub late_list: Option<Duration>,
    /// What `inbox.act` fails with; nothing changes then.
    pub act_failure: Option<(i64, String)>,
    /// The change is made and answered with this `detail_error`.
    pub act_detail_error: Option<String>,
    pub act_delay: Duration,
    pub draft_failure: Option<(i64, String)>,
    pub draft_delay: Duration,
    /// Starting an agent for one of these items answers this error, once.
    pub create_failures: HashMap<String, String>,
    /// The same, but the agent is made all the same: the answer was lost.
    pub create_lost: HashMap<String, String>,
    /// How long `sessions.create` takes.
    pub create_delay: Duration,
    /// The agent of one of these items is made, and fails while it is set up, as when its
    /// worktree cannot be made.
    pub setup_failures: HashMap<String, String>,
    /// `templates.list` answers this error.
    pub list_failure: Option<String>,
    made: u32,
    /// How long `inbox.people` takes for a query.
    pub people_delays: HashMap<String, Duration>,
}

impl FakeTickets {
    pub(super) fn delay(&self, method: &str, params: &Value) -> Option<Duration> {
        match method {
            method::INBOX_ACT => Some(self.act_delay),
            method::SESSIONS_CREATE => Some(self.create_delay),
            method::INBOX_DRAFT_COMMENT => Some(self.draft_delay),
            method::INBOX_PEOPLE => params["query"]
                .as_str()
                .and_then(|q| self.people_delays.get(q).copied()),
            _ => None,
        }
    }
}

fn action(id: &str, label: &str, input: ActionInput) -> ItemAction {
    ItemAction {
        id: id.into(),
        label: label.into(),
        input,
        ..Default::default()
    }
}

fn option(value: &str, label: &str, url: Option<&str>) -> ActionOption {
    ActionOption {
        value: value.into(),
        label: label.into(),
        url: url.map(str::to_string),
    }
}

/// What each sample item offers, as Core would list it.
fn offered(item: &SourceItem) -> Vec<ItemAction> {
    use ActionInput as In;
    match item.source {
        SourceKind::Aws => vec![],
        SourceKind::Jira => {
            let mut status = action("status", "Status", In::Choice);
            status.options = vec![
                option("11", "To Do", None),
                option("21", "In Progress", None),
                option("25", "In Review", None),
                option("31", "Done", None),
                option("41", "Released", Some(&item.url)),
            ];
            let mut assign = action("assign", "Assign", In::Person);
            assign.options = vec![
                option("me", "Assign to me", None),
                option("nobody", "Nobody", None),
            ];
            vec![status, assign, action("comment", "Comment", In::Text)]
        }
        SourceKind::Github if item.url.contains("/pull/") => vec![
            action("approve", "Approve", In::OptionalText),
            action("request_changes", "Request changes", In::Text),
            action("comment", "Comment", In::Text),
        ],
        SourceKind::Github => vec![
            action("close", "Close issue", In::None),
            action("assign_me", "Assign me", In::None),
            action("comment", "Comment", In::Text),
        ],
        SourceKind::Slack => vec![
            action("reply", "Reply in thread", In::Text),
            action("done", "Done", In::None),
        ],
        // A run is only read here.
        SourceKind::Yumdrake => vec![],
    }
}

/// Gives the items of the sample their actions.
pub fn enable_tickets(data: &mut FakeData) {
    data.tickets.templates = Some(first_templates());
    for item in &mut data.inbox {
        let actions = offered(item);
        item.detail.get_or_insert_with(Default::default).actions = actions;
    }
}

/// The five that Core starts with.
fn first_templates() -> Vec<Template> {
    let template = |id: &str, name: &str, color: &str, first_prompt: &str| Template {
        id: id.into(),
        name: name.into(),
        color: color.into(),
        agent: None,
        host: None,
        workspace: WorkspaceKind::Worktree,
        repo_path: None,
        base_branch: None,
        branch_pattern: None,
        first_prompt: first_prompt.into(),
        remote_control: None,
    };
    vec![
        template("review-pull-request", "Review a pull request", "blue", "Review the pull request {pull request}. Read the changed code and what it touches, run the tests, and report the problems you find, the worst first, with the file and line of each. Do not push or comment anywhere."),
        template("find-bug", "Find a bug", "pink", "Find the cause of this bug: {bug}\n\nFirst write a test that fails because of it, then fix it, and show that the test passes."),
        template("upgrade-dependencies", "Upgrade dependencies", "yellow", "Upgrade the dependencies of this repository. Read the release notes of the major versions, adapt the code, run the tests, and list what you upgraded and what you left, with the reason."),
        template("explain-repository", "Explain this repository", "purple", "Explain this repository to somebody new: what it does, how it is laid out, how to build and test it, and where to start reading. Do not change anything."),
        template("write-tests", "Write tests", "green", "Write tests for {what to test}. Test what can be observed from outside, look at the existing tests first, and run them all."),
    ]
}

fn templates(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Result<Value, (i64, String)> {
    let missing = || (error_code::METHOD_NOT_FOUND, "method not found".to_string());
    let invalid = |what: &str| (error_code::INVALID_PARAMS, what.to_string());
    if data.tickets.templates.is_none() {
        return Err(missing());
    }
    if name == method::TEMPLATES_FROM_SESSION {
        let id = text(params, "id").ok_or_else(|| invalid("missing id"))?;
        let session = data
            .sessions
            .iter()
            .find(|s| s.id == id)
            .ok_or((error_code::NOT_FOUND, "agent not found".to_string()))?;
        return Ok(json!(Template {
            id: String::new(),
            name: session.name.chars().take(100).collect(),
            color: "grey".into(),
            agent: Some(crate::agent_kinds::kind_of(session)),
            host: Some(session.host.clone()).filter(|h| h != LOCAL_HOST),
            workspace: session.workspace_kind,
            repo_path: session.repo_path.clone(),
            base_branch: session.base_branch.clone(),
            branch_pattern: None,
            first_prompt: format!("Continue the work on {}.", session.name),
            remote_control: None,
        }));
    }
    if let Some(reason) = &data.tickets.list_failure {
        if name == method::TEMPLATES_LIST {
            return Err((-32000, reason.clone()));
        }
    }
    let list = data.tickets.templates.get_or_insert_with(Vec::new);
    let answer = match name {
        method::TEMPLATES_LIST => return Ok(json!(list)),
        method::TEMPLATES_SAVE => {
            let mut template: Template = serde_json::from_value(params["template"].clone())
                .map_err(|e| invalid(&e.to_string()))?;
            if !(1..=100).contains(&template.name.chars().count()) {
                return Err(invalid("a template needs a name of 1 to 100 characters"));
            }
            if template.id.is_empty() {
                data.tickets.made += 1;
                template.id = format!("template-{}", data.tickets.made);
            }
            match list.iter_mut().find(|t| t.id == template.id) {
                Some(known) => *known = template.clone(),
                None => list.push(template.clone()),
            }
            json!(template)
        }
        method::TEMPLATES_DELETE => {
            let id = text(params, "id").ok_or_else(|| invalid("missing id"))?;
            list.retain(|t| t.id != id);
            json!({})
        }
        _ => {
            let ids: Vec<String> = serde_json::from_value(params["ids"].clone())
                .map_err(|e| invalid(&e.to_string()))?;
            list.sort_by_key(|t| ids.iter().position(|i| *i == t.id).unwrap_or(ids.len()));
            json!(list)
        }
    };
    events.push(Event::TemplatesChanged {});
    Ok(answer)
}

const PEOPLE: [(&str, &str); 4] = [
    ("u-dana", "Dana Levi"),
    ("u-noa", "Noa Cohen"),
    ("u-sam", "Sam Example"),
    ("u-omer", "Omer Hazan"),
];

fn text(params: &Value, key: &str) -> Option<String> {
    params.get(key).and_then(Value::as_str).map(str::to_string)
}

pub(super) fn dispatch(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Result<Value, (i64, String)> {
    if name.starts_with("templates.") {
        return templates(data, name, params, events);
    }
    let invalid = |what: &str| (error_code::INVALID_PARAMS, what.to_string());
    let id = text(params, "id").ok_or_else(|| invalid("missing id"))?;
    let at = data
        .inbox
        .iter()
        .position(|i| i.id == id)
        .ok_or((error_code::NOT_FOUND, "item not found".to_string()))?;
    match name {
        method::INBOX_PEOPLE => {
            let query = text(params, "query").unwrap_or_default().to_lowercase();
            let found: Vec<Person> = PEOPLE
                .iter()
                .filter(|(_, name)| name.to_lowercase().contains(&query))
                .map(|(id, name)| Person {
                    id: id.to_string(),
                    name: name.to_string(),
                })
                .collect();
            Ok(json!(found))
        }
        method::INBOX_DRAFT_COMMENT => match data.tickets.draft_failure.clone() {
            Some(failure) => Err(failure),
            None => Ok(
                json!({"text": "I looked into it and have a plan. Next I will add the change and report here when it is applied."}),
            ),
        },
        _ => {
            let wanted = text(params, "action").ok_or_else(|| invalid("missing action"))?;
            let item = &mut data.inbox[at];
            let actions = item.detail.as_ref().map(|d| d.actions.clone());
            let offered = actions
                .unwrap_or_default()
                .into_iter()
                .find(|a| a.id == wanted)
                .ok_or_else(|| invalid("the action does not fit this item"))?;
            if let Some(reason) = offered.blocked.clone() {
                return Err((error_code::CONNECTOR_REFUSED, reason));
            }
            if let Some(failure) = data.tickets.act_failure.clone() {
                return Err(failure);
            }
            apply(item, &offered, text(params, "value"));
            let mut answer = json!(item);
            if let Some(why) = &data.tickets.act_detail_error {
                answer["detail_error"] = json!(why);
            }
            events.push(inbox_changed(data));
            Ok(answer)
        }
    }
}

fn apply(item: &mut SourceItem, action: &ItemAction, value: Option<String>) {
    let url = item.url.clone();
    let source = item.source;
    let Some(detail) = item.detail.as_mut() else {
        return;
    };
    let chip = |detail: &mut ItemDetail, text: &str, tone: Tone| {
        let chip = ItemChip {
            text: text.into(),
            tone,
        };
        match detail.chips.first_mut() {
            Some(first) => *first = chip,
            None => detail.chips.push(chip),
        }
    };
    let say = |detail: &mut ItemDetail, markdown: String| {
        let title = match source {
            SourceKind::Slack => "Original conversation",
            _ if url.contains("/pull/") => "Reviews and comments",
            _ => "Comments",
        };
        let comment = ItemComment {
            author: "Sam Example".into(),
            at: Some(Utc::now()),
            markdown,
            ..Default::default()
        };
        match detail.sections.iter_mut().find(|s| s.title == title) {
            Some(section) => section.comments.push(comment),
            None => detail.sections.push(ItemSection {
                title: title.into(),
                comments: vec![comment],
                ..Default::default()
            }),
        }
    };
    let assign = |detail: &mut ItemDetail, who: &str| {
        if let Some(fact) = detail
            .facts
            .iter_mut()
            .find(|f| f.label.starts_with("Assignee"))
        {
            fact.text = who.into();
        }
    };
    match action.id.as_str() {
        "status" => {
            let chosen = action
                .options
                .iter()
                .find(|o| Some(&o.value) == value.as_ref());
            if let Some(chosen) = chosen {
                item.status = chosen.label.clone();
                let tone = match chosen.label.as_str() {
                    "Done" => Tone::Good,
                    _ => Tone::Info,
                };
                chip(detail, &chosen.label, tone);
            }
        }
        "assign" => {
            let who = match value.as_deref() {
                Some("me") => "Sam Example",
                Some("nobody") => "Unassigned",
                other => PEOPLE
                    .iter()
                    .find(|(id, _)| Some(*id) == other)
                    .map_or("Unassigned", |(_, name)| name),
            };
            assign(detail, who);
        }
        "comment" | "reply" => say(detail, value.unwrap_or_default()),
        "approve" => {
            chip(detail, "Approved", Tone::Good);
            say(detail, value.unwrap_or_default());
        }
        "request_changes" => {
            chip(detail, "Changes requested", Tone::Bad);
            say(detail, value.unwrap_or_default());
        }
        "close" => {
            chip(detail, "Closed", Tone::Good);
            if let Some(close) = detail.actions.iter_mut().find(|a| a.id == "close") {
                close.id = "reopen".into();
                close.label = "Reopen".into();
            }
        }
        "reopen" => {
            chip(detail, "Open", Tone::Info);
            if let Some(reopen) = detail.actions.iter_mut().find(|a| a.id == "reopen") {
                reopen.id = "close".into();
                reopen.label = "Close issue".into();
            }
        }
        "assign_me" => assign(detail, "sam-example"),
        "done" => item.dismissed = true,
        _ => {}
    }
}
