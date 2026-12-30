//! `routines.*` and `saved_servers.*` of the fake Core, with invented routines. It stands in for
//! Core: nothing runs by itself.

use super::fake_core::{FakeData, Outcome};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use switchyard_proto::*;

#[derive(Debug, Default)]
pub struct FakeRoutines {
    pub offers_routines: bool,
    pub offers_saved: bool,
    pub list: Vec<Routine>,
    pub runs: BTreeMap<String, Vec<RoutineRun>>,
    /// What the next `routines.save` is refused with.
    pub refuse_save: Option<String>,
    /// What the next `routines.run_now` is refused with, as a conflict.
    pub refuse_run: Option<String>,
    /// How `routines.list` writes the time of every proposal, where a test wants Core's own text.
    pub at_text: Option<String>,
    /// What `routines.problem` says. `Some(None)`: nothing is wrong. `None`: an older Core
    /// without the method.
    pub problem: Option<Option<String>>,
    /// The `at` of the last yes or no, as it came.
    pub answered_at: Option<String>,
}

pub const PROPOSED_AT: &str = "2027-01-02T10:00:00.123456789Z";

/// An approved routine that is on, in a folder of its own.
pub fn routine(id: &str, name: &str) -> Routine {
    Routine {
        id: id.into(),
        name: name.into(),
        prompt: "Look at FIX-1.".into(),
        schedule: RoutineSchedule::Weekly {
            days: vec![Weekday::Mon, Weekday::Fri],
            times: vec!["09:00".into()],
        },
        agent: Some(AgentKind::Claude),
        host: None,
        workspace: RoutineWorkspace::Own,
        connections: vec![],
        remote_control: None,
        enabled: true,
        approved: true,
        next_run: Some(chrono::Utc::now() + chrono::Duration::days(1)),
        waits_for_app: false,
        last_run: None,
        proposal: None,
    }
}

/// Core says both capabilities; the saved connections are `db1`, `orders` through it and `events`.
pub fn enable_routines(data: &mut FakeData) {
    if data.servers.is_none() {
        data.servers = Some(super::FakeServers::default());
    }
    if let Some(servers) = data.servers.as_mut() {
        servers.databases = true;
        servers
            .lists
            .insert(SAVED_OWNER.into(), super::database_servers());
    }
    data.routines = Some(FakeRoutines {
        offers_routines: true,
        offers_saved: true,
        ..Default::default()
    });
}

fn unknown() -> (i64, String) {
    (error_code::NOT_FOUND, "routine not found".into())
}

pub(super) fn answer(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    events: &mut Vec<Event>,
) -> Option<Outcome> {
    if let Some(rest) = name.strip_prefix("saved_servers.") {
        data.routines.as_ref().filter(|r| r.offers_saved)?;
        let mut params = params.clone();
        params["session_id"] = SAVED_OWNER.into();
        let mut said = Vec::new();
        let outcome =
            super::fake_servers::answer(data, &format!("servers.{rest}"), &params, &mut said)?;
        if !said.is_empty() {
            events.push(Event::SavedServersChanged {});
        }
        return Some(outcome);
    }
    if !name.starts_with("routines.") {
        return None;
    }
    let fake = data.routines.as_mut().filter(|r| r.offers_routines)?;
    Some(fake.answer(name, params, events))
}

impl FakeRoutines {
    fn answer(&mut self, name: &str, params: &Value, events: &mut Vec<Event>) -> Outcome {
        let id = params["id"].as_str().unwrap_or_default().to_string();
        match name {
            METHOD_ROUTINES_LIST => {
                let mut list = json!(self.list);
                if let Some(at) = &self.at_text {
                    for routine in list.as_array_mut().into_iter().flatten() {
                        if routine["proposal"].is_object() {
                            routine["proposal"]["at"] = json!(at);
                        }
                    }
                }
                return Ok(list);
            }
            "routines.problem" => {
                return match &self.problem {
                    Some(Some(problem)) => Ok(json!({ "problem": problem })),
                    Some(None) => Ok(json!({})),
                    None => Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
                }
            }
            METHOD_ROUTINES_RUNS => {
                return Ok(json!(self.runs.get(&id).cloned().unwrap_or_default()))
            }
            METHOD_ROUTINES_SAVE => {
                if let Some(sentence) = self.refuse_save.take() {
                    return Err((error_code::INVALID_PARAMS, sentence));
                }
                events.push(Event::RoutinesChanged {});
                return Ok(json!({}));
            }
            _ => {}
        }
        let at = self
            .list
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(unknown)?;
        match name {
            METHOD_ROUTINES_ENABLE => self.list[at].enabled = params["on"] == true,
            METHOD_ROUTINES_RUN_NOW => {
                if let Some(sentence) = self.refuse_run.take() {
                    return Err((error_code::CONFLICT, sentence));
                }
            }
            METHOD_ROUTINES_DELETE => {
                self.list.remove(at);
            }
            METHOD_ROUTINES_APPROVE | METHOD_ROUTINES_REJECT => {
                self.answered_at = params["at"].as_str().map(String::from);
                let kept = &mut self.list[at];
                let asked = serde_json::from_value(params["at"].clone()).ok();
                if kept.proposal.as_ref().map(|p| p.at) != asked {
                    let sentence = "The proposal has changed.";
                    return Err((error_code::CONFLICT, sentence.into()));
                }
                let proposal = kept.proposal.take();
                if name == METHOD_ROUTINES_APPROVE {
                    if let Some(new) = proposal.map(|p| p.routine) {
                        kept.name = new.name;
                        kept.prompt = new.prompt;
                        kept.schedule = new.schedule;
                        kept.connections = new.connections;
                        kept.approved = true;
                    }
                } else if !kept.approved {
                    self.list.remove(at);
                }
            }
            _ => return Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
        }
        events.push(Event::RoutinesChanged {});
        Ok(json!({}))
    }
}
