//! Configuration methods: policies, settings, credentials, hosts, repos, notes, connectors.

use super::sessions::valid_env_name;
use super::*;
use crate::call::{HostsAddParams, SetTokenParams};
use switchyard_intake::obsidian;
use switchyard_proto::{
    AgentKind, ConnectorStatus, CredentialBinding, CredentialKind, Host, HostStatus, RepoConfig,
    SessionState, SourceKind, LOCAL_HOST,
};
use switchyard_secrets::{Secret, SecretsError};

const CONNECTORS: [&str; 4] = ["jira", "github", "slack", "onepassword"];

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

fn source_kind(name: &str) -> Option<SourceKind> {
    match name {
        "jira" => Some(SourceKind::Jira),
        "github" => Some(SourceKind::Github),
        "slack" => Some(SourceKind::Slack),
        _ => None,
    }
}

/// For each question to one agent CLI.
const CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);

impl Engine {
    pub(crate) fn policies_save(&self, profile: PolicyProfile) -> ApiResult {
        if !valid_name(&profile.name) {
            return Err(invalid("profile name must be letters, digits and - _ . :"));
        }
        self.store
            .upsert_policy_profile(&profile)
            .map_err(store_err)?;
        to_value(&profile)
    }

    pub(crate) fn policies_delete(&self, name: &str) -> ApiResult {
        if name == "balanced" {
            return Err(conflict("the balanced profile cannot be deleted"));
        }
        let in_use = self
            .store
            .list_sessions()
            .map_err(store_err)?
            .iter()
            .any(|s| {
                s.policy == name && !matches!(s.state, SessionState::Done | SessionState::Failed)
            });
        if in_use {
            return Err(conflict("a running session uses this profile"));
        }
        self.store.delete_policy_profile(name).map_err(store_err)?;
        empty()
    }

    pub(crate) fn settings_save(
        &self,
        sent: switchyard_proto::Settings,
        keys: &[String],
    ) -> ApiResult {
        // What the request did not send stays as it is stored.
        let mut merged = serde_json::to_value(self.settings()).map_err(internal)?;
        let sent_json = serde_json::to_value(&sent).map_err(internal)?;
        if let (Some(to), Some(from)) = (merged.as_object_mut(), sent_json.as_object()) {
            for (key, value) in from.iter().filter(|(k, _)| keys.contains(k)) {
                to.insert(key.clone(), value.clone());
            }
        }
        let settings: switchyard_proto::Settings =
            serde_json::from_value(merged).map_err(internal)?;
        if settings.poll_interval_seconds < 30 {
            return Err(invalid("poll_interval_seconds must be at least 30"));
        }
        if settings.slack_mention_days > 365 {
            return Err(invalid("slack_mention_days must be 0 to 365"));
        }
        self.profile(&settings.default_policy)?;
        for (agent, path) in [
            (AgentKind::Claude, &settings.claude_path),
            (AgentKind::Codex, &settings.codex_path),
        ] {
            // An unchanged path that stopped working must not block saving something else.
            if !path.trim().is_empty() && *path != self.program_setting(agent) {
                self.check_program(path).map_err(invalid)?;
            }
        }
        let inbox_filter = |s: &switchyard_proto::Settings| {
            (
                s.slack_mention_days,
                s.slack_mentions,
                s.slack_saved,
                s.slack_reactions,
            )
        };
        let before = inbox_filter(&self.settings());
        self.store.put_settings(&settings).map_err(store_err)?;
        // The inbox shows other items now: clients are told to read it again.
        if inbox_filter(&settings) != before {
            self.publish_unseen();
        }
        to_value(&settings)
    }

    /// The value, when one is sent, is written first: a binding is only saved once it is there.
    pub(crate) async fn credentials_save(
        &self,
        mut binding: CredentialBinding,
        secret: Option<Secret>,
    ) -> ApiResult {
        // These kinds look for an item named like the binding when the reference is empty.
        let named_by_default = matches!(
            binding.kind,
            CredentialKind::Keychain
                | CredentialKind::Kwallet
                | CredentialKind::SecretService
                | CredentialKind::AwsSecretsManager
        );
        if binding.reference.trim().is_empty() {
            binding.reference.clear();
        }
        if !valid_name(&binding.name) || (binding.reference.is_empty() && !named_by_default) {
            return Err(invalid("a binding needs a valid name and a reference"));
        }
        if matches!(
            binding.kind,
            CredentialKind::AwsRole | CredentialKind::AwsSecretsManager
        ) && (binding.aws_source_profile.is_none() || binding.aws_region.is_none())
        {
            return Err(invalid(
                "an AWS binding needs aws_source_profile and aws_region",
            ));
        }
        binding.env_var = binding.env_var.filter(|v| !v.is_empty());
        if binding
            .env_var
            .as_deref()
            .is_some_and(|v| !valid_env_name(v))
        {
            return Err(invalid("not an environment variable name"));
        }
        if let Some(secret) = secret {
            let (broker, target) = (self.broker.clone(), binding.clone());
            super::blocking(self.cfg.secret_timeout, move || {
                broker.save_secret(&target, secret)
            })
            .await
            .map_err(internal)?
            // SecretsError text never contains the value.
            .map_err(|e| match e {
                SecretsError::InvalidInput(_) => invalid(e.to_string()),
                _ => rpc(error_code::CREDENTIALS_UNAVAILABLE, e.to_string()),
            })?;
        }
        self.store.upsert_credential(&binding).map_err(store_err)?;
        to_value(&binding)
    }

    pub(crate) fn credentials_delete(&self, name: &str) -> ApiResult {
        self.store.delete_credential(name).map_err(store_err)?;
        empty()
    }

    pub(crate) fn hosts_list(&self) -> ApiResult {
        match self.links() {
            Some(links) => to_value(&links.hosts()),
            None => to_value(&self.store.list_hosts().map_err(store_err)?),
        }
    }

    /// The program paths a host is saved with. A new one is looked at on that computer, so it has
    /// to be connected; one that stays the same is not.
    async fn host_programs(
        &self,
        name: &str,
        known: Option<&Host>,
        p: &HostsAddParams,
    ) -> Result<[String; 2], RpcError> {
        let now = |stored: Option<&String>| stored.cloned().unwrap_or_default();
        let mut paths = [
            now(known.and_then(|h| h.claude_path.as_ref())),
            now(known.and_then(|h| h.codex_path.as_ref())),
        ];
        for (path, typed) in paths.iter_mut().zip([&p.claude_path, &p.codex_path]) {
            let Some(typed) = typed.as_deref().map(str::trim).filter(|t| t != path) else {
                continue;
            };
            if !typed.is_empty() {
                if known.is_none() || !self.host_connected(name) {
                    return Err(conflict(format!(
                        "{name} is not connected, so its programs cannot be checked. Choose them \
                         when it is connected"
                    )));
                }
                let answer = self.workspace(name)?.check_program(typed).await;
                answer
                    .map_err(|e| conflict(format!("{name} could not check the path: {}", e.0)))?
                    .map_err(|why| invalid(format!("on {name}: {why}")))?;
            }
            *path = typed.to_string();
        }
        Ok(paths)
    }

    pub(crate) async fn hosts_add(&self, p: HostsAddParams) -> ApiResult {
        let (name, ssh_target) = (p.name.as_str(), p.ssh_target.as_str());
        let link_key = p.link_key.as_deref();
        let links = self
            .links()
            .ok_or_else(|| internal("remote hosts are not available"))?;
        if let Some(key) = link_key {
            if !switchyard_proto::linkkey::is_valid_key(key) {
                return Err(invalid("link_key must be 64 hex digits"));
            }
        }
        if let Some(known) = self.store.get_host(name).map_err(store_err)? {
            if known.ssh_target != ssh_target {
                return Err(conflict(format!(
                    "the name {name} belongs to {}, not {ssh_target}: choose another name, or remove it first with `yard host remove {name}`",
                    known.ssh_target
                )));
            }
            let [claude_path, codex_path] = self.host_programs(name, Some(&known), &p).await?;
            let host = Host {
                claude_path: Some(claude_path),
                codex_path: Some(codex_path),
                ..known
            };
            self.store.upsert_host(&host).map_err(store_err)?;
            links.set_programs(&host);
            // The same host again is an update: its Runner was just replaced, with a new key.
            // The link reads the key file at every connect, so it fits from the next one on.
            if let Some(key) = link_key {
                links.store_key(name, key).map_err(internal)?;
            }
            if !links.hosts().iter().any(|h| h.name == name) {
                links
                    .add(name, ssh_target)
                    .map_err(|e| invalid(e.to_string()))?;
            }
            let current = links.hosts().into_iter().find(|h| h.name == name);
            let current = current.unwrap_or(host);
            self.bus.publish(&Event::HostChanged(current.clone()));
            return to_value(&current);
        }
        let [claude_path, codex_path] = self.host_programs(name, None, &p).await?;
        if let Some(key) = link_key {
            links.store_key(name, key).map_err(internal)?;
        }
        links
            .add(name, ssh_target)
            .map_err(|e| invalid(e.to_string()))?;
        let host = Host {
            name: name.into(),
            ssh_target: ssh_target.into(),
            daemon_version: None,
            status: HostStatus::Connecting,
            update_command: None,
            claude_path: Some(claude_path),
            codex_path: Some(codex_path),
        };
        self.store.upsert_host(&host).map_err(store_err)?;
        to_value(&host)
    }

    pub(crate) async fn hosts_remove(&self, name: &str, drop_agents: bool) -> ApiResult {
        if drop_agents {
            self.store
                .get_host(name)
                .map_err(store_err)?
                .ok_or_else(|| not_found("host"))?;
            if self.host_connected(name) {
                return Err(conflict(
                    "this host is connected: finish or discard its agents instead; \
                     dropping them is only for a host that does not come back",
                ));
            }
            self.drop_agents_of(name).await;
        }
        let busy = self
            .store
            .list_sessions()
            .map_err(store_err)?
            .iter()
            .any(|s| {
                s.host == name
                    && matches!(
                        s.state,
                        SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
                    )
            });
        if busy {
            return Err(conflict("sessions are still running on this host"));
        }
        self.store
            .get_host(name)
            .map_err(store_err)?
            .ok_or_else(|| not_found("host"))?;
        if let Some(links) = self.links() {
            links.remove(name);
        }
        self.host_clis.lock().unwrap().remove(name);
        self.store.delete_host(name).map_err(store_err)?;
        empty()
    }

    /// Which agent CLIs a computer has. What was found stays for the time it is not connected.
    pub(crate) async fn hosts_check(&self, name: &str) -> ApiResult {
        let found = if name == LOCAL_HOST {
            let engine = self.arc();
            let clis = tokio::task::spawn_blocking(move || {
                [AgentKind::Claude, AgentKind::Codex]
                    .map(|agent| engine.check_cli(agent, CHECK_LIMIT))
                    .to_vec()
            })
            .await
            .map_err(internal)?;
            Some(clis)
        } else {
            let known = self
                .links()
                .is_some_and(|l| l.hosts().iter().any(|h| h.name == name));
            if !known {
                return Err(not_found("host"));
            }
            match self.host_connected(name) {
                true => self.check_clis_on(name).await.ok(),
                false => None,
            }
        };
        let connected = name == LOCAL_HOST || self.host_connected(name);
        let mut last = self.host_clis.lock().unwrap();
        if let Some(clis) = found {
            last.insert(name.to_string(), clis);
        }
        to_value(&switchyard_proto::HostCheck {
            host: name.to_string(),
            connected,
            clis: last.get(name).cloned().unwrap_or_default(),
        })
    }

    pub(crate) fn repos_save(&self, repo: RepoConfig) -> ApiResult {
        if repo.path.trim().is_empty() {
            return Err(invalid("repo path is required"));
        }
        self.profile(&repo.default_policy)?;
        self.store.upsert_repo(&repo).map_err(store_err)?;
        to_value(&repo)
    }

    pub(crate) fn notes_export(&self, session_id: &str) -> ApiResult {
        let session = self.session(session_id)?;
        let notes = self.store.list_notes(session_id).map_err(store_err)?;
        let source = session
            .source_item_id
            .as_deref()
            .and_then(|s| self.store.get_source_item(s).ok().flatten());
        let dir = self.settings().obsidian_export_dir;
        let path = obsidian::export(
            std::path::Path::new(&dir),
            &session,
            &notes,
            source.as_ref(),
        )
        .map_err(|e| invalid(e.to_string()))?;
        for mut n in notes {
            n.exported = true;
            let _ = self.store.upsert_note(&n);
        }
        Ok(json!({"path": path.to_string_lossy()}))
    }

    pub(crate) async fn connectors_list(&self) -> ApiResult {
        let broker = self.broker.clone();
        let list = super::blocking(self.cfg.secret_timeout, move || {
            CONNECTORS
                .iter()
                .map(|name| {
                    let is_set = match source_kind(name) {
                        Some(kind) => broker.connector_token(kind),
                        None => broker.op_service_account_token(),
                    }
                    .ok()
                    .flatten()
                    .is_some();
                    ConnectorStatus {
                        name: (*name).into(),
                        is_set,
                    }
                })
                .collect::<Vec<_>>()
        })
        .await
        .map_err(internal)?;
        to_value(&list)
    }

    pub(crate) async fn connectors_set_token(&self, p: SetTokenParams) -> ApiResult {
        let broker = self.broker.clone();
        let name = p.name.clone();
        let secret = Secret::new(p.token);
        let result = super::blocking(self.cfg.secret_timeout, move || match source_kind(&name) {
            Some(kind) => broker.set_connector_token(kind, secret),
            None => broker.set_op_service_account_token(secret),
        })
        .await
        .map_err(internal)?;
        // SecretsError text never contains the token.
        result.map_err(|e| rpc(error_code::CREDENTIALS_UNAVAILABLE, e.to_string()))?;
        empty()
    }
}
