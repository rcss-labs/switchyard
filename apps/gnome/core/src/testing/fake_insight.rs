//! The six instruments on agents (docs/api.md, "Instruments on agents") in the fake Core. The
//! answers are the fixtures of the contract, on the agents of the sample.

use super::fake_core::{FakeData, Outcome};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use switchyard_proto::*;

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../../../../crates/core/tests/fixtures/", $name))
    };
}

#[derive(Default)]
pub struct FakeInstruments {
    /// Says the six capabilities. Off: a Core of an earlier version, which knows none of it.
    pub on: bool,
    pub branches: Branches,
    pub files: BTreeMap<String, SeenFiles>,
    pub toolbox: BTreeMap<String, Toolbox>,
    pub account: BTreeMap<String, Account>,
    pub running: Running,
    pub bundles: BTreeMap<String, Vec<Bundle>>,
}

impl FakeInstruments {
    pub(super) fn capabilities(&self) -> &'static [&'static str] {
        if !self.on {
            return &[];
        }
        &[
            CAPABILITY_BRANCHES,
            CAPABILITY_FILES_SEEN,
            CAPABILITY_TOOLBOX,
            CAPABILITY_RUNNING,
            CAPABILITY_BUNDLES,
            CAPABILITY_ACCOUNT,
        ]
    }
}

/// The fixtures, told of the first two agents of the sample; a third one that is gone.
pub fn enable_insight(data: &mut FakeData) {
    let first = data.sessions[0].id.clone();
    let second = data.sessions[1].id.clone();
    let third = data.sessions[2].id.clone();
    let named = |text: &str| {
        text.replace("s-checkout", &first)
            .replace("s-search", &second)
            .replace("s-slow", &third)
    };
    let fake = &mut data.insight;
    fake.on = true;
    fake.branches = serde_json::from_str(&named(fixture!("branches.json"))).unwrap();
    fake.running = serde_json::from_str(&named(fixture!("running.json"))).unwrap();
    let files: SeenFiles = serde_json::from_str(fixture!("files_seen.json")).unwrap();
    let toolbox: Toolbox = serde_json::from_str(fixture!("toolbox.json")).unwrap();
    let account: Account = serde_json::from_str(fixture!("account.json")).unwrap();
    let bundles: Vec<Bundle> = serde_json::from_str(fixture!("bundles.json")).unwrap();
    fake.files.insert(first.clone(), files.clone());
    fake.toolbox.insert(first.clone(), toolbox);
    fake.account.insert(first.clone(), account.clone());
    fake.bundles.insert(first.clone(), bundles);
    data.settings.account_marks = vec![AccountMark {
        kind: MarkKind::AwsAccount,
        value: "123456789012".into(),
        name: "production".into(),
        colour: ProjectColor::Pink,
    }];
    let agent = &mut data.sessions[0];
    agent.account = Some(account);
    agent.running = 2;
    agent.files = Some(SeenCounts {
        read: files.read.len() as u32,
        changed: files.changed.len() as u32,
    });
}

fn text<'a>(params: &'a Value, name: &str) -> &'a str {
    params[name].as_str().unwrap_or_default()
}

fn ok(value: impl serde::Serialize) -> Outcome {
    Ok(json!(value))
}

pub(super) fn dispatch(data: &mut FakeData, name: &str, params: &Value) -> Outcome {
    let fake = &mut data.insight;
    if !fake.on {
        return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
    }
    let session = match text(params, "session_id") {
        "" => text(params, "id").to_string(),
        id => id.to_string(),
    };
    let not_found = |what: &str| (error_code::NOT_FOUND, what.to_string());
    match name {
        method::BRANCHES_LIST => ok(&fake.branches),
        method::BRANCHES_FETCH => {
            let repo = text(params, "repo");
            let found = fake.branches.repos.iter_mut().find(|r| r.repo == repo);
            found
                .ok_or_else(|| not_found("unknown repository"))?
                .fetching = true;
            ok(&fake.branches)
        }
        method::SESSIONS_FILES => {
            let mut files = fake
                .files
                .get(&session)
                .cloned()
                .ok_or_else(|| not_found("gone"))?;
            let query = text(params, "query").to_lowercase();
            for list in [&mut files.read, &mut files.changed, &mut files.created] {
                list.retain(|f| f.path.to_lowercase().contains(&query));
            }
            files.never.retain(|p| p.to_lowercase().contains(&query));
            ok(files)
        }
        method::SESSIONS_TOOLBOX => ok(fake.toolbox.get(&session).cloned().unwrap_or_default()),
        method::AGENTS_REFRESH_PATH => ok(json!({})),
        method::SESSIONS_ACCOUNT => ok(fake
            .account
            .get(&session)
            .ok_or_else(|| not_found("gone"))?),
        method::ACCOUNTS_PREVIEW => ok(fake
            .account
            .values()
            .next()
            .ok_or_else(|| not_found("none"))?),
        method::RUNNING_LIST => ok(&fake.running),
        method::RUNNING_STOP => {
            let id = text(params, "id");
            let force = params["force"].as_bool().unwrap_or_default();
            let at = fake.running.rows.iter().position(|r| r.id == id);
            let at = at.ok_or_else(|| not_found("It already ended."))?;
            // A server that does not end when asked is offered by force.
            let stubborn = fake.running.rows[at].name == "node";
            if stubborn && !force {
                fake.running.rows[at].can_force = true;
            } else {
                fake.running.rows.remove(at);
            }
            ok(&fake.running)
        }
        method::BUNDLES_LIST => ok(fake.bundles.get(&session).cloned().unwrap_or_default()),
        method::BUNDLES_ADD | method::BUNDLES_FROM_TICKET => {
            let path = match text(params, "path") {
                "" => text(params, "attachment_id"),
                path => path,
            };
            if path.ends_with("too-large.zip") {
                return Err((error_code::INVALID_PARAMS, "too large: 3 GB".into()));
            }
            let list = fake.bundles.entry(session).or_default();
            let file = path.rsplit('/').next().unwrap_or(path);
            let bundle = Bundle {
                id: format!("new-{}", list.len()),
                name: file.to_string(),
                path: format!(".switchyard/bundles/{file}"),
                state: BundleState::Unpacking,
                reason: None,
                done: Some(1),
                total: Some(3),
                files: 1,
                bytes: 1000,
                from: None,
                to: None,
                folders: vec![],
                errors: vec![],
                largest: vec![],
                left_out: vec![],
                stopped: None,
                counted: None,
                notes: vec![],
            };
            list.push(bundle.clone());
            ok(bundle)
        }
        method::BUNDLES_CANCEL | method::BUNDLES_REMOVE => {
            let id = text(params, "id");
            let list = fake.bundles.entry(session).or_default();
            list.retain(|b| b.id != id);
            ok(list)
        }
        method::BUNDLES_TOLD => ok(BundleTold {
            steps: vec![Step::Paste(format!(
                "A log bundle is in .switchyard/bundles/{}. ",
                text(params, "id")
            ))],
        }),
        _ => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
    }
}
