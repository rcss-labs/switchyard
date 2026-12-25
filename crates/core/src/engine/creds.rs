//! The credentials the owner stored in Switchyard. Every session has all of them, besides what the
//! owner's own terminal has: secrets with a variable name in its environment, AWS roles as extra
//! profiles, and `git:<host>` secrets through a git credential helper for that host. The last two
//! are read when they are used: `creds.aws` and `creds.git`.

use super::connectors::{NoLogin, YUMDRAKE_AGENTS};
use super::*;
use crate::call::{CredsAwsParams, CredsGitParams};
use std::collections::BTreeMap;
use std::path::Path;
use switchyard_intake::check::yumdrake_on_this_computer;
use switchyard_proto::{
    ConnectorState, CredentialBinding, CredentialKind, HostStatus, NoticeKind, LOCAL_HOST,
};
use switchyard_runner::ops::AwsProfile;
use switchyard_runner::programs::{sets_yumdrake, YUMDRAKE_PAIR, YUMDRAKE_VARIABLES};
use switchyard_secrets::{GitHostGrant, SecretsError};

/// The version whose Runner knows `YUMDRAKE_PAIR`.
const PAIR_BROUGHT_IN: (u32, u32, u32) = (0, 1, 20);

/// What an agent on one computer gets of the agents' Yumdrake login.
pub struct YumdrakeEnv {
    /// Both variables, or neither.
    pub vars: BTreeMap<String, String>,
    /// Why there are none.
    pub gap: Option<YumdrakeGap>,
}

/// Why agents do not get Yumdrake from Switchyard.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YumdrakeGap {
    NotSet,
    Refused,
    /// The stored credential of this name sets one of the two variables.
    OwnCredential(String),
    /// The owner's shell on this computer sets one of them.
    OwnVariable,
    /// The server is on this computer, and the agent is not.
    LoopbackServer,
    /// The computer is not connected, so what its Runner is cannot be told.
    NotConnected,
    /// The Runner there is from before it could drop the pair.
    OldRunner,
    Unreadable(String),
    /// The token was given for another server than the one set now.
    OldAddress,
}

/// `git:<host>` bindings answer git for that host.
fn git_host_of(binding: &CredentialBinding) -> Option<&str> {
    let host = binding.name.strip_prefix("git:")?;
    (binding.kind != CredentialKind::AwsRole && !host.is_empty()).then_some(host)
}

/// What makes git ask Switchyard for the hosts that a `git:<host>` credential answers for.
pub(super) fn git_helper_env(
    bindings: &[CredentialBinding],
    yard: &str,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let hosts: Vec<&str> = bindings.iter().filter_map(git_host_of).collect();
    if !hosts.is_empty() {
        let quoted = format!("'{}'", yard.replace('\'', "'\\''"));
        // Numbered after the owner's own ones where the agent starts.
        env.insert("GIT_CONFIG_COUNT".into(), hosts.len().to_string());
        for (at, host) in hosts.iter().enumerate() {
            env.insert(
                format!("GIT_CONFIG_KEY_{at}"),
                format!("credential.https://{host}.helper"),
            );
            env.insert(
                format!("GIT_CONFIG_VALUE_{at}"),
                format!("!{quoted} creds git"),
            );
        }
    }
    env
}

pub(super) fn valid_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

impl Engine {
    /// What a session's environment gets from the stored credentials. One that cannot be had is
    /// left out, and the owner is told its name and why.
    pub(crate) async fn credentials_env(
        &self,
        session: &Session,
        ws: &Workspace,
        yard: &str,
        private: &str,
    ) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        let bindings = self.store.list_credentials().unwrap_or_default();

        let mut reading = Vec::new();
        for binding in &bindings {
            let Some(var) = binding.env_var.as_deref().filter(|v| !v.is_empty()) else {
                continue;
            };
            if binding.kind == CredentialKind::AwsRole {
                continue;
            }
            if !valid_env_name(var) {
                self.credential_unavailable(
                    session,
                    &binding.name,
                    "Its environment variable has no valid name.",
                );
                continue;
            }
            let (broker, wanted) = (self.broker.clone(), binding.clone());
            let read = super::blocking(self.cfg.secret_timeout, move || broker.resolve(&wanted));
            reading.push((binding, var, tokio::spawn(read)));
        }
        for (binding, var, read) in reading {
            let failed = match read.await {
                Ok(Ok(Ok(secret))) => {
                    env.insert(var.to_string(), secret.expose().to_string());
                    continue;
                }
                Ok(Ok(Err(e))) => e.to_string(),
                Ok(Err(e)) => e.to_string(),
                Err(e) => e.to_string(),
            };
            self.credential_unavailable(session, &binding.name, &failed);
        }

        let mut profiles = Vec::new();
        for role in bindings
            .iter()
            .filter(|b| b.kind == CredentialKind::AwsRole)
        {
            let text = switchyard_secrets::aws_config_file(
                std::slice::from_ref(role),
                Path::new(yard),
                &session.id,
            );
            match text {
                Ok(text) => profiles.push(AwsProfile {
                    name: role.name.clone(),
                    text,
                }),
                Err(e) => self.credential_unavailable(session, &role.name, &e.to_string()),
            }
        }
        if !profiles.is_empty() {
            let names: Vec<String> = profiles.iter().map(|p| p.name.clone()).collect();
            let path = format!("{private}/aws-config");
            match ws.write_aws_config(&path, profiles).await {
                Ok(left_out) => {
                    for name in &left_out {
                        self.credential_unavailable(
                            session,
                            name,
                            "Your own AWS configuration has a profile of this name, which is used.",
                        );
                    }
                    if left_out.len() < names.len() {
                        env.insert("AWS_CONFIG_FILE".into(), path);
                    }
                }
                Err(e) => {
                    for name in &names {
                        self.credential_unavailable(session, name, &e.0);
                    }
                }
            }
        }

        let yumdrake = self.yumdrake_env(&session.host).await;
        if let Some(YumdrakeGap::Unreadable(why)) = &yumdrake.gap {
            self.credential_unavailable(session, "Yumdrake", why);
        }
        if !yumdrake.vars.is_empty() {
            env.extend(yumdrake.vars);
            env.insert(YUMDRAKE_PAIR.into(), "1".into());
        }

        env.extend(git_helper_env(&bindings, yard));
        env
    }

    /// The name of a stored credential that sets one of the Yumdrake variables, and which one.
    pub(super) fn own_yumdrake_credential(&self) -> Option<(String, String)> {
        let bindings = self.store.list_credentials().unwrap_or_default();
        bindings.into_iter().find_map(|b| {
            let var = b.env_var.filter(|_| b.kind != CredentialKind::AwsRole)?;
            YUMDRAKE_VARIABLES
                .contains(&var.as_str())
                .then_some((b.name, var))
        })
    }

    /// Whether a computer's Runner answers, if only to say that it needs an update.
    fn host_is_reached(&self, host: &str) -> bool {
        let hosts = self.links().map(|l| l.hosts()).unwrap_or_default();
        hosts.iter().any(|h| {
            h.name == host && matches!(h.status, HostStatus::Connected | HostStatus::NeedsUpdate)
        })
    }

    async fn owners_shell_sets_yumdrake(&self) -> bool {
        let programs = self.cfg.programs.clone();
        // A shell that cannot be asked here is asked again where the agent starts.
        tokio::task::spawn_blocking(move || sets_yumdrake(&programs.environment()))
            .await
            .unwrap_or(false)
    }

    /// The Yumdrake variables for an agent on `host`, from the agents' login alone. What the
    /// shell of another computer sets is seen by the Runner there, which then drops both.
    pub async fn yumdrake_env(&self, host: &str) -> YumdrakeEnv {
        match self.yumdrake_pair(host).await {
            Ok(vars) => YumdrakeEnv { vars, gap: None },
            Err(gap) => YumdrakeEnv {
                vars: BTreeMap::new(),
                gap: Some(gap),
            },
        }
    }

    async fn yumdrake_pair(&self, host: &str) -> Result<BTreeMap<String, String>, YumdrakeGap> {
        if let Some((name, _)) = self.own_yumdrake_credential() {
            return Err(YumdrakeGap::OwnCredential(name));
        }
        // Without a server the key store is not read: who never set Yumdrake up hears nothing
        // of it.
        if self.settings().yumdrake_url.trim().is_empty() {
            return Err(YumdrakeGap::NotSet);
        }
        let login = self
            .yumdrake_login(YUMDRAKE_AGENTS)
            .await
            .map_err(|lacks| match lacks {
                NoLogin::Server | NoLogin::Token => YumdrakeGap::NotSet,
                NoLogin::OtherServer | NoLogin::SavedWithoutServer => YumdrakeGap::OldAddress,
                NoLogin::Unreadable(why) => YumdrakeGap::Unreadable(why),
            })?;
        // A token that could not be checked is handed out: only a refusal takes it away.
        if login.state == ConnectorState::Refused {
            return Err(YumdrakeGap::Refused);
        }
        if host != LOCAL_HOST && yumdrake_on_this_computer(&login.server) {
            return Err(YumdrakeGap::LoopbackServer);
        }
        // A computer that is not connected has no Runner to ask the version of.
        if host != LOCAL_HOST && !self.host_is_reached(host) {
            return Err(YumdrakeGap::NotConnected);
        }
        // It would pass the marker on, and give the pair over a variable of the owner's there.
        if !self.runner_is_new_enough(host, PAIR_BROUGHT_IN) {
            return Err(YumdrakeGap::OldRunner);
        }
        if host == LOCAL_HOST && self.owners_shell_sets_yumdrake().await {
            return Err(YumdrakeGap::OwnVariable);
        }
        let values = [login.server, login.token.expose().to_string()];
        Ok(YUMDRAKE_VARIABLES
            .map(str::to_string)
            .into_iter()
            .zip(values)
            .collect())
    }

    fn running_session(&self, session_id: &str) -> Result<Session, RpcError> {
        let session = self.session(session_id)?;
        if !super::runs::is_live(session.state) {
            return Err(rpc(
                error_code::CREDENTIALS_UNAVAILABLE,
                "session is not running",
            ));
        }
        Ok(session)
    }

    pub(crate) async fn creds_aws(&self, p: CredsAwsParams) -> ApiResult {
        let session = self.running_session(&p.session_id)?;
        let binding = self
            .store
            .get_credential(&p.binding)
            .map_err(store_err)?
            .filter(|b| b.kind == CredentialKind::AwsRole)
            .ok_or_else(|| not_found("binding"))?;
        let (broker, id, user) = (
            self.broker.clone(),
            session.id.clone(),
            self.cfg.user.clone(),
        );
        let result = super::blocking(self.cfg.secret_timeout, move || {
            broker.aws_credentials(&binding, &id, &user)
        })
        .await
        .map_err(internal)?;
        match result {
            Ok(creds) => {
                self.credential_works(&session, &p.binding);
                serde_json::from_str(&creds.to_process_json()).map_err(internal)
            }
            Err(e) => Err(self.credential_failed(&session, &p.binding, e)),
        }
    }

    pub(crate) async fn creds_git(&self, p: CredsGitParams) -> ApiResult {
        let session = self.running_session(&p.session_id)?;
        let bindings = self.store.list_credentials().map_err(store_err)?;
        let grants: Vec<GitHostGrant> = bindings
            .into_iter()
            .filter_map(|binding| {
                Some(GitHostGrant {
                    host: git_host_of(&binding)?.to_string(),
                    username: "x-access-token".into(),
                    binding,
                })
            })
            .collect();
        let asked = p.input.lines().find_map(|l| l.strip_prefix("host="));
        let name = format!("git:{}", asked.unwrap_or_default().trim());
        let broker = self.broker.scoped_to_git_hosts(grants);
        let (operation, input) = (p.operation, p.input);
        let result = super::blocking(self.cfg.secret_timeout, move || {
            broker.git_credential(&operation, &input)
        })
        .await
        .map_err(internal)?;
        match result {
            Ok(output) => {
                self.credential_works(&session, &name);
                Ok(json!({"output": output}))
            }
            Err(e) => Err(self.credential_failed(&session, &name, e)),
        }
    }

    fn credential_works(&self, session: &Session, name: &str) {
        let key = (session.id.clone(), name.to_string());
        self.told_credentials.lock().unwrap().remove(&key);
    }

    /// Messages from the secrets crate never contain secret values, so they may be shown.
    fn credential_failed(&self, session: &Session, name: &str, error: SecretsError) -> RpcError {
        let key = (session.id.clone(), name.to_string());
        // An agent may try again and again: said once, until it works.
        if self.told_credentials.lock().unwrap().insert(key) {
            let why = match &error {
                SecretsError::SsoExpired => "Run `aws sso login` to continue.".to_string(),
                other => other.to_string(),
            };
            self.credential_unavailable(session, name, &why);
        }
        rpc(error_code::CREDENTIALS_UNAVAILABLE, error.to_string())
    }

    fn credential_unavailable(&self, session: &Session, name: &str, why: &str) {
        self.bus.publish(&Event::Notice {
            kind: NoticeKind::CredentialUnavailable,
            title: format!("The credential {name} is not available"),
            body: why.to_string(),
            session_id: Some(session.id.clone()),
            connector: None,
            question_id: None,
        });
    }
}
