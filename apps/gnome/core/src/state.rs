//! Everything the UI shows, kept in one place and updated from list results and pushed events.
//! No GTK and no I/O: the controller feeds it, the views read snapshots of it.

use std::collections::BTreeMap;
use switchyard_proto::*;

#[derive(Debug, Clone, PartialEq)]
pub enum Connection {
    Connecting,
    Connected { version: String },
    Disconnected { error: String },
}

/// Which list a load error belongs to, so a screen can say what failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Area {
    Agents,
    Approvals,
    Inbox,
    Hosts,
    Settings,
    Policies,
    Repos,
    Credentials,
    Connectors,
    Usage,
    Extensions,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Connectors {
    /// Not asked yet.
    Unknown,
    /// Core predates `connectors.list`; the UI explains instead of offering token entry.
    Unsupported,
    Loaded(Vec<ConnectorStatus>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    pub connection: Connection,
    pub agents: BTreeMap<String, Session>,
    pub approvals: Vec<Approval>,
    /// Other gated parts of the same command, by approval id. Allowing the approval allows all of them.
    pub approval_also: BTreeMap<String, Vec<crate::api_types::AlsoPart>>,
    /// Policy fields proto does not know yet (`mcp_allowlist`), by profile name, kept for saving.
    pub policy_extras: BTreeMap<String, serde_json::Map<String, serde_json::Value>>,
    pub inbox: Vec<SourceItem>,
    pub hosts: Vec<Host>,
    pub settings: Option<Settings>,
    pub policies: Vec<PolicyProfile>,
    pub repos: Vec<RepoConfig>,
    pub credentials: Vec<CredentialBinding>,
    pub connectors: Connectors,
    pub usage: Option<UsageSummary>,
    pub extensions: Vec<Extension>,
    pub marketplaces: Vec<Marketplace>,
    /// Core predates the skills and plugins methods: the page explains instead of listing.
    pub extensions_unsupported: bool,
    pub load_errors: BTreeMap<Area, String>,
    /// Bumped whenever a list is replaced, so a screen can tell a first load from "still empty".
    pub loaded_once: bool,
}

/// Something worth a native notification, produced while applying an event.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub kind: NoticeKind,
    pub title: String,
    pub body: String,
    pub session_id: Option<String>,
    /// Set for approval requests, so the notification can carry Allow / Deny buttons.
    pub approval_id: Option<String>,
}

impl Default for AppState {
    fn default() -> Self {
        AppState {
            connection: Connection::Connecting,
            agents: BTreeMap::new(),
            approvals: vec![],
            approval_also: BTreeMap::new(),
            policy_extras: BTreeMap::new(),
            inbox: vec![],
            hosts: vec![],
            settings: None,
            policies: vec![],
            repos: vec![],
            credentials: vec![],
            connectors: Connectors::Unknown,
            usage: None,
            extensions: vec![],
            marketplaces: vec![],
            extensions_unsupported: false,
            load_errors: BTreeMap::new(),
            loaded_once: false,
        }
    }
}

impl AppState {
    pub fn is_connected(&self) -> bool {
        matches!(self.connection, Connection::Connected { .. })
    }

    pub fn set_agents(&mut self, sessions: Vec<Session>) {
        self.agents = sessions.into_iter().map(|s| (s.id.clone(), s)).collect();
    }

    pub fn pending_approvals(&self) -> impl Iterator<Item = &Approval> {
        self.approvals.iter().filter(|a| a.decision.is_none())
    }

    pub fn pending_for<'a>(&'a self, session_id: &'a str) -> impl Iterator<Item = &'a Approval> {
        self.pending_approvals()
            .filter(move |a| a.session_id == session_id)
    }

    /// Agents waiting on me, which is what the tray and the sidebar count.
    pub fn waiting_count(&self) -> usize {
        self.agents
            .values()
            .filter(|s| s.state == SessionState::WaitingOnMe)
            .count()
    }

    pub fn inbox_unseen(&self) -> usize {
        self.inbox
            .iter()
            .filter(|i| !i.seen && !i.dismissed)
            .count()
    }

    pub fn upsert_approval(&mut self, approval: Approval) {
        match self.approvals.iter_mut().find(|a| a.id == approval.id) {
            Some(existing) => *existing = approval,
            None => self.approvals.push(approval),
        }
    }

    pub fn upsert_host(&mut self, host: Host) {
        match self.hosts.iter_mut().find(|h| h.name == host.name) {
            Some(existing) => *existing = host,
            None => self.hosts.push(host),
        }
    }

    /// Applies a pushed event. Returns a notification when the event deserves one.
    pub fn apply_event(&mut self, event: Event) -> Option<Notice> {
        match event {
            Event::SessionChanged(session) => {
                self.agents.insert(session.id.clone(), session);
                None
            }
            Event::SessionRemoved { id } => {
                self.agents.remove(&id);
                self.approvals.retain(|a| a.session_id != id);
                None
            }
            Event::ApprovalRequested(approval) => {
                let notice = Notice {
                    kind: NoticeKind::ApprovalNeeded,
                    title: "Approval needed".into(),
                    body: format!(
                        "{}: {}",
                        crate::viewmodel::capability_label(approval.capability),
                        approval.detail
                    ),
                    session_id: Some(approval.session_id.clone()),
                    approval_id: Some(approval.id.clone()),
                };
                self.upsert_approval(approval);
                Some(notice)
            }
            Event::ApprovalDecided(approval) => {
                self.upsert_approval(approval);
                None
            }
            // The controller re-lists the inbox and the extensions.
            Event::InboxChanged { .. } | Event::ExtensionsChanged {} => None,
            Event::HostChanged(host) => {
                self.upsert_host(host);
                None
            }
            Event::Notice {
                kind,
                title,
                body,
                session_id,
            } => Some(Notice {
                kind,
                title,
                body,
                session_id,
                approval_id: None,
            }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::sample_data;

    fn first_session(state: SessionState) -> Session {
        let mut s = sample_data().sessions.remove(0);
        s.state = state;
        s
    }

    fn approval(id: &str, session: &str) -> Approval {
        Approval {
            id: id.into(),
            session_id: session.into(),
            capability: Capability::TerraformApply,
            detail: "terraform apply".into(),
            requested_at: chrono::Utc::now(),
            decision: None,
            answered_from: None,
            note: None,
            decided_at: None,
        }
    }

    #[test]
    fn session_changed_inserts_then_replaces() {
        let mut state = AppState::default();
        let mut s = first_session(SessionState::Running);
        state.apply_event(Event::SessionChanged(s.clone()));
        s.state = SessionState::WaitingOnMe;
        state.apply_event(Event::SessionChanged(s.clone()));
        assert_eq!(state.agents.len(), 1);
        assert_eq!(state.agents[&s.id].state, SessionState::WaitingOnMe);
        assert_eq!(state.waiting_count(), 1);
    }

    #[test]
    fn session_removed_drops_the_agent_and_its_approvals() {
        let mut state = AppState::default();
        let s = first_session(SessionState::Running);
        state.apply_event(Event::SessionChanged(s.clone()));
        state.apply_event(Event::ApprovalRequested(approval("a1", &s.id)));
        state.apply_event(Event::SessionRemoved { id: s.id.clone() });
        assert!(state.agents.is_empty());
        assert!(state.approvals.is_empty());
    }

    #[test]
    fn approval_request_makes_a_notice_carrying_the_approval_id() {
        let mut state = AppState::default();
        let notice = state
            .apply_event(Event::ApprovalRequested(approval("a1", "s1")))
            .expect("notice");
        assert_eq!(notice.kind, NoticeKind::ApprovalNeeded);
        assert_eq!(notice.approval_id.as_deref(), Some("a1"));
        assert_eq!(notice.session_id.as_deref(), Some("s1"));
        assert_eq!(state.pending_approvals().count(), 1);
    }

    #[test]
    fn a_decision_resolves_the_pending_approval_in_place() {
        let mut state = AppState::default();
        state.apply_event(Event::ApprovalRequested(approval("a1", "s1")));
        let mut decided = approval("a1", "s1");
        decided.decision = Some(ApprovalDecision::Once);
        state.apply_event(Event::ApprovalDecided(decided));
        assert_eq!(state.approvals.len(), 1);
        assert_eq!(state.pending_approvals().count(), 0);
    }

    #[test]
    fn core_notices_pass_through() {
        let mut state = AppState::default();
        let notice = state
            .apply_event(Event::Notice {
                kind: NoticeKind::AgentFinished,
                title: "Done".into(),
                body: "x".into(),
                session_id: Some("s1".into()),
            })
            .unwrap();
        assert_eq!(notice.kind, NoticeKind::AgentFinished);
        assert!(notice.approval_id.is_none());
    }

    #[test]
    fn host_changes_update_by_name() {
        let mut state = AppState::default();
        let mut host = Host {
            name: "dev".into(),
            ssh_target: "me@dev".into(),
            daemon_version: None,
            status: HostStatus::Connecting,
        };
        state.apply_event(Event::HostChanged(host.clone()));
        host.status = HostStatus::Connected;
        state.apply_event(Event::HostChanged(host));
        assert_eq!(state.hosts.len(), 1);
        assert_eq!(state.hosts[0].status, HostStatus::Connected);
    }

    #[test]
    fn inbox_unseen_ignores_seen_and_dismissed_items() {
        let mut state = AppState {
            inbox: sample_data().inbox,
            ..AppState::default()
        };
        let before = state.inbox_unseen();
        assert!(before > 0);
        let unseen = state
            .inbox
            .iter()
            .position(|i| !i.seen && !i.dismissed)
            .unwrap();
        state.inbox[unseen].dismissed = true;
        assert_eq!(state.inbox_unseen(), before - 1);
        let another = state
            .inbox
            .iter()
            .position(|i| !i.seen && !i.dismissed)
            .unwrap();
        state.inbox[another].seen = true;
        assert_eq!(state.inbox_unseen(), before - 2);
    }
}
