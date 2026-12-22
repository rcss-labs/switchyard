//! `extensions.*` and `marketplaces.*`: skills and plugins through the agent CLIs' own commands.

use super::*;
use crate::call::ExtensionsListParams;
use serde::Serialize;
use switchyard_extensions::{Extensions, ExtensionsError, ListFilter};
use switchyard_proto::AgentKind;

fn map_error(e: ExtensionsError) -> RpcError {
    match e {
        ExtensionsError::Invalid(m) => invalid(m),
        ExtensionsError::NotFound(m) => rpc(error_code::NOT_FOUND, m),
        ExtensionsError::Unsupported(m) => conflict(m),
        other => internal(other),
    }
}

impl Engine {
    /// The CLIs as they are found now, with the owner's `PATH` for what they start.
    fn extensions_now(&self) -> Extensions {
        let program = |agent| {
            self.program(agent)
                .path
                .unwrap_or_else(|| super::programs::name(agent).into())
        };
        (*self.extensions)
            .clone()
            .with_executables(program(AgentKind::Claude), program(AgentKind::Codex))
            .with_path(self.cfg.programs.path())
    }

    /// Runs a blocking extensions call (it starts CLIs and reads files) off the async threads.
    pub(crate) async fn extensions_call<T, F>(&self, f: F) -> ApiResult
    where
        T: Serialize + Send + 'static,
        F: FnOnce(&Extensions) -> Result<T, ExtensionsError> + Send + 'static,
    {
        let engine = self.arc();
        let value = tokio::task::spawn_blocking(move || f(&engine.extensions_now()))
            .await
            .map_err(internal)?
            .map_err(map_error)?;
        to_value(&value)
    }

    /// Like `extensions_call`, then tells clients to re-list.
    pub(crate) async fn extensions_change<T, F>(&self, f: F) -> ApiResult
    where
        T: Serialize + Send + 'static,
        F: FnOnce(&Extensions) -> Result<T, ExtensionsError> + Send + 'static,
    {
        let result = self.extensions_call(f).await?;
        self.bus.publish(&Event::ExtensionsChanged {});
        Ok(result)
    }

    pub(crate) async fn extensions_warnings(&self) -> ApiResult {
        to_value(&self.extensions.last_warnings())
    }

    pub(crate) async fn extensions_list(&self, p: ExtensionsListParams) -> ApiResult {
        // With a session, list what that agent sees: its own CLI and its workspace's skills.
        let (agent, repo) = match &p.session_id {
            Some(id) => {
                let s = self.session(id)?;
                if s.host != switchyard_proto::LOCAL_HOST {
                    return Err(conflict(
                        "extensions of a remote host's agent are not listed",
                    ));
                }
                (
                    Some(p.agent.unwrap_or(s.agent)),
                    (!s.path.is_empty()).then_some(s.path),
                )
            }
            None => (p.agent, p.repo_path),
        };
        let filter = ListFilter {
            agent,
            kind: None,
            repo_path: repo.map(std::path::PathBuf::from),
        };
        self.extensions_call(move |x| x.list(&filter)).await
    }
}
