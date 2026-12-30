//! Configuration methods: settings, credentials, hosts, repos, notes.

use super::creds::valid_env_name;
use super::kinds::{program_kinds, settings_path};
use super::on_limit::{tidied, OWNER_CHOOSES_ENGINE};
use super::*;
use crate::call::HostsAddParams;
use switchyard_intake::check::yumdrake_server;
use switchyard_intake::obsidian;
use switchyard_proto::{
    CredentialBinding, CredentialKind, Host, HostStatus, RepoConfig, LOCAL_HOST,
};
use switchyard_secrets::{Secret, SecretsError};

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':'))
}

/// For each question to one agent CLI.
const CHECK_LIMIT: std::time::Duration = std::time::Duration::from_secs(8);

impl Engine {
    pub(crate) fn settings_save(
        &self,
        sent: switchyard_proto::Settings,
        keys: &[String],
    ) -> ApiResult {
        // Only a change is refused: a save that leaves the order out or sends it as stored passes.
        if keys.iter().any(|key| key == "on_limit")
            && tidied(sent.on_limit.clone()) != tidied(self.settings().on_limit)
        {
            self.not_an_agent("", OWNER_CHOOSES_ENGINE)?;
        }
        // Before the merge: as JSON a number that is none becomes null.
        let amount = sent.aws.cost_min_usd;
        if keys.iter().any(|key| key == "aws") && !(amount.is_finite() && amount >= 0.0) {
            return Err(invalid("the amount is a number of US dollars, 0 or more"));
        }
        // Calendar and held notifications
        if keys.iter().any(|key| key == "calendar") && sent.calendar.before_minutes > 60 {
            return Err(invalid("the word before a meeting is at most 60 minutes"));
        }
        let guard = self.settings_lock.lock().unwrap();
        if keys.iter().any(|key| key == "telemetry") {
            let stored = self.settings().telemetry;
            if let Some(problem) = super::telemetry::settings_problem(&sent.telemetry, &stored) {
                return Err(invalid(problem));
            }
        }
        // What the request did not send stays as it is stored.
        let mut merged = serde_json::to_value(self.settings()).map_err(internal)?;
        let sent_json = serde_json::to_value(&sent).map_err(internal)?;
        if let (Some(to), Some(from)) = (merged.as_object_mut(), sent_json.as_object()) {
            for key in keys {
                // A key that is left out when empty was sent as empty.
                match from.get(key) {
                    Some(value) => to.insert(key.clone(), value.clone()),
                    None => to.remove(key),
                };
            }
        }
        let mut settings: switchyard_proto::Settings =
            serde_json::from_value(merged).map_err(internal)?;
        settings.on_limit = tidied(settings.on_limit);
        // Stored as it is asked, so that no user name or password is kept with it.
        if keys.iter().any(|key| key == "yumdrake_url") {
            settings.yumdrake_url = match settings.yumdrake_url.trim() {
                "" => String::new(),
                typed => yumdrake_server(typed).ok_or_else(|| {
                    invalid(
                        "the Yumdrake server is an address like https://yumdrake.example.com; \
                         http is only for this computer",
                    )
                })?,
            };
        }
        if settings.poll_interval_seconds < 30 {
            return Err(invalid("poll_interval_seconds must be at least 30"));
        }
        let names = &settings.toolbox_names;
        let name = |n: &String| {
            !matches!(n.as_str(), "" | "." | "..")
                && n.len() <= 64
                && n.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
        };
        if names.len() > 50 || !names.iter().all(name) {
            return Err(invalid(
                "a tool is named without a path or arguments, at most 50 of them",
            ));
        }
        for agent in program_kinds() {
            let path = settings_path(&settings, agent);
            // An unchanged path that stopped working must not block saving something else.
            if !path.trim().is_empty() && path != self.kind_setting(agent) {
                self.check_program(path).map_err(invalid)?;
            }
        }
        self.aws_keep_source(&mut settings);
        let previous = self.settings();
        // Never from the request: failures count from the moment the switch went on.
        let same_server = previous.yumdrake_url == settings.yumdrake_url;
        let since = previous.yumdrake_everyone_since.filter(|_| same_server);
        settings.yumdrake_everyone_since = settings
            .yumdrake_everyone
            .then(|| since.unwrap_or_else(|| self.now()));
        self.store.put_settings(&settings).map_err(store_err)?;
        drop(guard);
        self.settings_changed(&previous, &settings);
        self.aws_settings_saved(&previous, &settings);
        self.calendar_settings_saved(&previous, &settings);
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
        self.taught_stale();
        to_value(&binding)
    }

    pub(crate) fn credentials_delete(&self, name: &str) -> ApiResult {
        self.store.delete_credential(name).map_err(store_err)?;
        self.taught_stale();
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
    ) -> Result<[String; 3], RpcError> {
        let now = |stored: Option<&String>| stored.cloned().unwrap_or_default();
        let mut paths = [
            now(known.and_then(|h| h.claude_path.as_ref())),
            now(known.and_then(|h| h.codex_path.as_ref())),
            now(known.and_then(|h| h.opencode_path.as_ref())),
        ];
        let typed = [&p.claude_path, &p.codex_path, &p.opencode_path];
        for (path, typed) in paths.iter_mut().zip(typed) {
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
            let paths = self.host_programs(name, Some(&known), &p).await?;
            let [claude_path, codex_path, opencode_path] = paths;
            let host = Host {
                claude_path: Some(claude_path),
                codex_path: Some(codex_path),
                opencode_path: Some(opencode_path).filter(|p| !p.is_empty()),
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
        let [claude_path, codex_path, opencode_path] = self.host_programs(name, None, &p).await?;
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
            opencode_path: Some(opencode_path).filter(|p| !p.is_empty()),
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
            .any(|s| s.host == name && super::runs::is_live(s.state));
        if busy {
            return Err(conflict("sessions are still running on this host"));
        }
        self.store
            .get_host(name)
            .map_err(store_err)?
            .ok_or_else(|| not_found("host"))?;
        self.tunnels_host_removed(name).await;
        if let Some(links) = self.links() {
            links.remove(name);
        }
        self.host_clis.lock().unwrap().remove(name);
        self.store.delete_host(name).map_err(store_err)?;
        self.servers_host_changed(name);
        empty()
    }

    /// Which agent CLIs a computer has. What was found stays for the time it is not connected.
    pub(crate) async fn hosts_check(&self, name: &str) -> ApiResult {
        let found = if name == LOCAL_HOST {
            let engine = self.arc();
            let clis = tokio::task::spawn_blocking(move || {
                program_kinds()
                    .map(|agent| engine.check_cli(agent, CHECK_LIMIT))
                    .collect::<Vec<_>>()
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use switchyard_intake::FakeHttp;
    use switchyard_secrets::SystemRunner;

    fn engine(dir: &std::path::Path) -> Arc<Engine> {
        let mut cfg = CoreConfig::from_env().unwrap();
        cfg.home = dir.join("home");
        cfg.data_dir = dir.join("data");
        cfg.aws_config_file = dir.join("home/.aws/config");
        std::fs::create_dir_all(&cfg.data_dir).unwrap();
        Engine::new(
            cfg,
            Arc::new(Store::open_in_memory().unwrap()),
            Arc::new(Broker::new(Arc::new(SystemRunner))),
            Arc::new(FakeHttp::new(|_| unreachable!("nothing is asked"))),
            EventBus::new(),
        )
    }

    #[test]
    fn ping_names_calendar_and_hold() {
        let dir = tempfile::tempdir().unwrap();
        let names = crate::api::Api::capabilities(&*engine(dir.path()));
        for name in ["calendar", "hold"] {
            assert!(names.iter().any(|n| n == name), "{name}");
        }
    }

    #[tokio::test]
    async fn the_card_asks_google_at_most_once_a_minute() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let asked = || {
            let wanted = &engine.calendar.wanted;
            async {
                tokio::time::timeout(std::time::Duration::ZERO, wanted.notified())
                    .await
                    .is_ok()
            }
        };
        engine.calendar_card_opened();
        assert!(asked().await);
        engine.calendar_card_opened();
        assert!(!asked().await);
        engine.cfg.clock_ahead.fetch_add(61, Ordering::SeqCst);
        engine.calendar_card_opened();
        assert!(asked().await);
    }

    #[tokio::test]
    async fn the_word_before_is_at_most_an_hour() {
        let dir = tempfile::tempdir().unwrap();
        let engine = engine(dir.path());
        let save = |minutes| {
            let mut settings = Settings::default();
            settings.calendar.before_minutes = minutes;
            engine.settings_save(settings, &["calendar".to_string()])
        };
        for good in [0, 60] {
            save(good).unwrap();
            assert_eq!(engine.settings().calendar.before_minutes, good);
        }
        let refused = save(61).unwrap_err();
        assert_eq!(refused.code, switchyard_proto::error_code::INVALID_PARAMS);
        assert_eq!(engine.settings().calendar.before_minutes, 60);
    }
}
