//! Switching the engine of an agent: the tabs of its engines, the switch itself and the limit order.

use crate::{AgentKind, Session};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::ops::Not;

/// An engine of an agent that has a tab: its conversations, and when a switch paused it. The
/// entry of the working engine keeps only `agent`, `by_itself` and `told_until`; its other values are the
/// session's own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineTab {
    pub agent: AgentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub earlier_conversations: Vec<String>,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub agent_started: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit_resets_at: Option<DateTime<Utc>>,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub by_itself: bool,
    /// Up to where this engine knows the conversation, by the clock of the agent's computer. A
    /// way back tells it what was said after this.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told_until: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchPhase {
    Finishing,
    Stopping,
    Reading,
    /// A conversation could not be read in full and the owner is asked.
    Asks,
    Starting,
}

/// A switch of the engine that is under way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Switching {
    pub to: AgentKind,
    pub phase: SwitchPhase,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gaps: Vec<String>,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub by_itself: bool,
}

/// One engine in the order of the limit switch, and whether it is used there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EngineChoice {
    pub agent: AgentKind,
    #[serde(rename = "use", default)]
    pub used: bool,
}

/// Switching at a limit: whether it is on, and the order of the engines.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct OnLimit {
    #[serde(default)]
    pub on: bool,
    #[serde(deserialize_with = "known_engine_choices")]
    pub order: Vec<EngineChoice>,
}

/// Reads the entries that this build knows. An entry of a newer Core (an engine it does not
/// name) is left out alone: the list and the thing that holds it are still read.
fn known_entries<'de, D, T>(wire: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: serde::de::DeserializeOwned,
{
    let values = Vec::<serde_json::Value>::deserialize(wire)?;
    Ok(values
        .into_iter()
        .filter_map(|value| serde_json::from_value(value).ok())
        .collect())
}

pub(crate) fn known_engine_tabs<'de, D>(wire: D) -> Result<Vec<EngineTab>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    known_entries(wire)
}

fn known_engine_choices<'de, D>(wire: D) -> Result<Vec<EngineChoice>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    known_entries(wire)
}

/// A switch in a phase that this build does not know is no switch.
pub(crate) fn known_switching<'de, D>(wire: D) -> Result<Option<Switching>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Option::<serde_json::Value>::deserialize(wire)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

impl Default for OnLimit {
    fn default() -> Self {
        Self {
            on: false,
            order: AgentKind::ALL
                .iter()
                .map(|&agent| EngineChoice { agent, used: true })
                .collect(),
        }
    }
}

/// One engine that a switch can go to, as `sessions.switch_options` shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchOption {
    pub agent: AgentKind,
    #[serde(default)]
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub warning: Option<String>,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub has_tab: bool,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub limit_reached: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<DateTime<Utc>>,
}

/// When `sessions.switch_engine` switches: after the running turn, or now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchWhen {
    Finished,
    Now,
}

/// `sessions.switch_engine`. The remark is the owner's text: its contents stay out of `Debug`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SwitchEngine {
    pub id: String,
    pub agent: AgentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remark: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<SwitchWhen>,
    #[serde(default, skip_serializing_if = "Not::not")]
    pub accept_gaps: bool,
}

impl std::fmt::Debug for SwitchEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SwitchEngine")
            .field("id", &self.id)
            .field("agent", &self.agent)
            .field("remark_bytes", &self.remark.as_ref().map(String::len))
            .field("when", &self.when)
            .field("accept_gaps", &self.accept_gaps)
            .finish()
    }
}

/// `sessions.conversation`: a page of one engine's conversation of the session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConversation {
    pub id: String,
    pub agent: AgentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u32>,
}

/// `sessions.on_limit`: without `on_limit` the session goes back to the setting.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetOnLimit {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_limit: Option<OnLimit>,
}

impl Session {
    /// The conversations of an engine of this agent: the earlier ones first, then the current one.
    pub fn conversations_of(&self, agent: AgentKind) -> Vec<String> {
        let (earlier, current) = if agent == self.agent {
            (&self.earlier_conversations, self.conversation_id.as_ref())
        } else {
            match self.engines.iter().find(|tab| tab.agent == agent) {
                Some(tab) => (&tab.earlier_conversations, tab.conversation_id.as_ref()),
                None => return Vec::new(),
            }
        };
        earlier.iter().cloned().chain(current.cloned()).collect()
    }

    /// The conversations of every engine of the session, with the engine of each.
    pub fn all_conversations(&self) -> Vec<(AgentKind, String)> {
        let mut agents = vec![self.agent];
        agents.extend(
            self.engines
                .iter()
                .map(|tab| tab.agent)
                .filter(|&agent| agent != self.agent),
        );
        agents
            .into_iter()
            .flat_map(|agent| {
                self.conversations_of(agent)
                    .into_iter()
                    .map(move |id| (agent, id))
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use crate::{AgentKind, EngineChoice, OnLimit, Session, Settings, SwitchOption, SwitchPhase};
    use serde_json::{json, Value};

    fn session_json(extra: Value) -> Session {
        let mut value = json!({
            "id": "s1",
            "name": "FIX-1",
            "agent": "codex",
            "host": "local",
            "workspace_kind": "scratch",
            "path": "/work/fix",
            "tmux_target": "switchyard:s1",
            "state": "running",
            "created_at": "2026-12-28T10:00:00Z"
        });
        value
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_session_without_tabs_has_none_on_the_wire() {
        let session = session_json(json!({"conversation_id": "c1"}));
        let wire = serde_json::to_value(&session).unwrap();
        for key in ["engines", "switching", "on_limit"] {
            assert!(wire.get(key).is_none(), "{key} is on the wire");
        }
    }

    #[test]
    fn a_session_from_before_reads_as_one_engine() {
        let session = session_json(json!({"conversation_id": "c1"}));
        assert!(session.engines.is_empty());
        assert!(session.switching.is_none());
        assert!(session.on_limit.is_none());
        assert_eq!(session.conversations_of(AgentKind::Codex), vec!["c1"]);
    }

    #[test]
    fn settings_from_before_are_off_in_the_shipped_order() {
        let settings: Settings = serde_json::from_value(json!({})).unwrap();
        assert!(!settings.on_limit.on);
        let order: Vec<(AgentKind, bool)> = settings
            .on_limit
            .order
            .iter()
            .map(|choice| (choice.agent, choice.used))
            .collect();
        assert_eq!(
            order,
            vec![
                (AgentKind::Claude, true),
                (AgentKind::Codex, true),
                (AgentKind::Opencode, true),
            ]
        );
    }

    #[test]
    fn an_unknown_engine_costs_only_its_entry() {
        let session = session_json(json!({
            "engines": [
                {"agent": "claude", "conversation_id": "b"},
                {"agent": "gemini", "conversation_id": "x"},
                {"agent": "opencode", "conversation_id": "o"}
            ],
            "on_limit": {"on": true, "order": [{"agent": "gemini", "use": true}]}
        }));
        let agents: Vec<AgentKind> = session.engines.iter().map(|tab| tab.agent).collect();
        assert_eq!(agents, vec![AgentKind::Claude, AgentKind::Opencode]);
        let session_limit = session
            .on_limit
            .expect("the session keeps its limit switch");
        assert!(session_limit.on);
        assert!(session_limit.order.is_empty());

        for on in [false, true] {
            let settings: Settings = serde_json::from_value(json!({
                "poll_interval_seconds": 30,
                "on_limit": {"on": on, "order": [
                    {"agent": "gemini", "use": true},
                    {"agent": "codex", "use": true}
                ]}
            }))
            .unwrap();
            assert_eq!(settings.on_limit.on, on);
            assert_eq!(
                settings.on_limit.order,
                vec![EngineChoice {
                    agent: AgentKind::Codex,
                    used: true
                }]
            );
            assert_eq!(settings.poll_interval_seconds, 30);
        }
    }

    #[test]
    fn an_unknown_phase_is_no_switch() {
        let session = session_json(json!({"switching": {"to": "claude", "phase": "sleeping"}}));
        assert!(session.switching.is_none());
        assert_eq!(session.id, "s1");
        let known = session_json(json!({"switching": {"to": "claude", "phase": "asks"}}));
        assert_eq!(known.switching.map(|s| s.phase), Some(SwitchPhase::Asks));
    }

    #[test]
    fn what_is_off_is_said() {
        let on_limit = serde_json::to_value(OnLimit::default()).unwrap();
        assert_eq!(on_limit["on"], json!(false));
        let unticked = EngineChoice {
            agent: AgentKind::Codex,
            used: false,
        };
        assert_eq!(serde_json::to_value(unticked).unwrap()["use"], json!(false));
        let unavailable = SwitchOption {
            agent: AgentKind::Opencode,
            available: false,
            reason: None,
            warning: None,
            has_tab: false,
            limit_reached: false,
            resets_at: None,
        };
        assert_eq!(
            serde_json::to_value(unavailable).unwrap()["available"],
            json!(false)
        );
    }

    #[test]
    fn conversations_of_a_paused_engine_are_found() {
        let session = session_json(json!({
            "agent": "codex",
            "conversation_id": "c1",
            "engines": [
                {"agent": "claude", "conversation_id": "b", "earlier_conversations": ["a"],
                 "paused_at": "2026-12-28T11:00:00Z"},
                {"agent": "codex", "by_itself": false}
            ]
        }));
        assert_eq!(session.conversations_of(AgentKind::Claude), vec!["a", "b"]);
        assert_eq!(session.conversations_of(AgentKind::Codex), vec!["c1"]);
        let all = session.all_conversations();
        assert_eq!(all.len(), 3);
        for expected in [
            (AgentKind::Claude, "a"),
            (AgentKind::Claude, "b"),
            (AgentKind::Codex, "c1"),
        ] {
            assert!(
                all.contains(&(expected.0, expected.1.to_string())),
                "{expected:?} is missing"
            );
        }
    }
}
