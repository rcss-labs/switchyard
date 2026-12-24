//! What an agent is given, kept while Core runs, so that a question about it is asked with the
//! same environment. In memory only: it holds secrets.

use super::*;
use std::collections::BTreeMap;
use switchyard_proto::{AgentKind, CredentialKind, LOCAL_HOST};
use switchyard_runner::ask::AskEnv;

type Env = BTreeMap<String, String>;

#[derive(Default)]
pub(crate) struct AgentEnvs(Mutex<HashMap<String, Given>>);

#[derive(Clone, Default)]
struct Given {
    /// What Switchyard added to the owner's environment.
    added: Env,
    /// All of it, known for an agent of this computer.
    whole: Option<Env>,
}

/// An agent's environment, and which parts of it are Switchyard's.
pub(crate) struct Environment {
    pub env: AskEnv,
    /// By the name of a variable that Switchyard adds.
    pub sources: BTreeMap<String, String>,
    /// The AWS profiles it gets from Switchyard.
    pub roles: Vec<String>,
}

impl AgentEnvs {
    /// An agent was offered its launch with this.
    pub(super) fn started(&self, session_id: &str, added: Env, whole: Option<Env>) {
        let given = Given { added, whole };
        self.lock().insert(session_id.to_string(), given);
    }

    pub(super) fn forget(&self, session_id: &str) {
        self.lock().remove(session_id);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Given>> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Engine {
    /// The hosts that a `git:<host>` credential answers for.
    pub(crate) fn git_credential_hosts(&self) -> Vec<String> {
        let bindings = self.store.list_credentials().unwrap_or_default();
        bindings
            .iter()
            .filter(|b| b.kind != CredentialKind::AwsRole)
            .filter_map(|b| b.name.strip_prefix("git:"))
            .map(str::to_string)
            .collect()
    }

    /// The environment of this agent: what it was started with, or, after a restart of Core,
    /// what it would be started with now.
    pub(crate) async fn agent_environment(
        &self,
        session: &Session,
        ws: &Workspace,
    ) -> Result<Environment, String> {
        let kept = self.agent_envs.lock().get(&session.id).cloned();
        let given = match kept {
            Some(given) => given,
            None => {
                let local = session.host == LOCAL_HOST;
                let yard = match local {
                    true => self.cfg.yard_binary.to_string_lossy().into_owned(),
                    false => ws.yard_path().await.map_err(|e| e.0)?,
                };
                let socket = match local {
                    true => self.cfg.socket_path.to_string_lossy().into_owned(),
                    false => ws.agent_socket().await.map_err(|e| e.0)?,
                };
                let private = self.private_dir(session, ws).await?;
                let mut added = self.credentials_env(session, ws, &yard, &private).await;
                added.insert("SWITCHYARD_SOCKET".into(), socket);
                added.insert("SWITCHYARD_SESSION_ID".into(), session.id.clone());
                let given = Given { added, whole: None };
                self.agent_envs
                    .lock()
                    .insert(session.id.clone(), given.clone());
                given
            }
        };
        let bindings = self.store.list_credentials().unwrap_or_default();
        let sources = given
            .added
            .keys()
            .map(|name| {
                let of = bindings
                    .iter()
                    .find(|b| b.env_var.as_deref() == Some(name.as_str()));
                let source = match of {
                    Some(binding) => format!("credential {}", binding.name),
                    None => "from Switchyard".into(),
                };
                (name.clone(), source)
            })
            .collect();
        let roles = match given.added.contains_key("AWS_CONFIG_FILE") {
            true => bindings
                .iter()
                .filter(|b| b.kind == CredentialKind::AwsRole)
                .map(|b| b.name.clone())
                .collect(),
            false => Vec::new(),
        };
        let program = match session.agent {
            AgentKind::Claude => self.cfg.claude_executable.clone(),
            AgentKind::Codex => self.cfg.codex_executable.clone(),
        }
        .unwrap_or_else(|| super::programs::name(session.agent).into());
        Ok(Environment {
            env: AskEnv {
                whole: given.whole,
                added: given.added,
                program: Some(program),
            },
            sources,
            roles,
        })
    }
}
