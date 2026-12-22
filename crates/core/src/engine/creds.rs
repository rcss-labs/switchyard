//! `creds.aws` and `creds.git`. Every call re-checks that the session is live, the binding is
//! granted by its policy and `use_credential_helpers` is allowed.

use super::sessions::git_host_of;
use super::*;
use crate::call::{CredsAwsParams, CredsGitParams};
use switchyard_proto::{CredentialKind, NoticeKind, SessionState, WaitingReason};
use switchyard_secrets::{GitHostGrant, SecretsError};

impl Engine {
    /// Session, profile and the bindings its policy grants, or the error to return.
    fn credential_context(&self, session_id: &str) -> Result<(Session, PolicyProfile), RpcError> {
        let session = self.session(session_id)?;
        if !matches!(
            session.state,
            SessionState::Planning | SessionState::Running | SessionState::WaitingOnMe
        ) {
            return Err(rpc(
                error_code::CREDENTIALS_UNAVAILABLE,
                "session is not running",
            ));
        }
        let profile = self.profile(&session.policy)?;
        if !self.helpers_allowed(&session, &profile) {
            return Err(rpc(
                error_code::POLICY_DENIED,
                "credential helpers are not allowed for this session",
            ));
        }
        Ok((session, profile))
    }

    pub(crate) async fn creds_aws(&self, _scope: &Scope, p: CredsAwsParams) -> ApiResult {
        let (session, profile) = self.credential_context(&p.session_id)?;
        if !profile.credential_bindings.contains(&p.binding) {
            return Err(rpc(
                error_code::POLICY_DENIED,
                "binding is not granted by this session's policy",
            ));
        }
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
                self.credentials_ok(&session);
                serde_json::from_str(&creds.to_process_json()).map_err(internal)
            }
            Err(e) => Err(self.credentials_failed(&session, e)),
        }
    }

    pub(crate) async fn creds_git(&self, p: CredsGitParams) -> ApiResult {
        let (session, profile) = self.credential_context(&p.session_id)?;
        let grants: Vec<GitHostGrant> = profile
            .credential_bindings
            .iter()
            .filter_map(|name| {
                let host = git_host_of(name)?;
                let binding = self.store.get_credential(name).ok().flatten()?;
                (binding.kind != CredentialKind::AwsRole).then(|| GitHostGrant {
                    host: host.to_string(),
                    username: "x-access-token".into(),
                    binding,
                })
            })
            .collect();
        // Only this session's grants may answer, so the broker is built per call.
        let broker = self.broker.scoped_to_git_hosts(grants);
        let (operation, input) = (p.operation, p.input);
        let result = super::blocking(self.cfg.secret_timeout, move || {
            broker.git_credential(&operation, &input)
        })
        .await
        .map_err(internal)?;
        match result {
            Ok(output) => Ok(json!({"output": output})),
            Err(e) => Err(self.credentials_failed(&session, e)),
        }
    }

    fn credentials_ok(&self, session: &Session) {
        if session.state == SessionState::WaitingOnMe
            && session.waiting_reason == Some(WaitingReason::CredentialsUnavailable)
        {
            let resumed = self.active_state(session);
            let _ = self.update_session(&session.id, |s| {
                s.state = resumed;
                s.waiting_reason = None;
                true
            });
        }
    }

    /// Messages from the secrets crate never contain secret values, so they may be returned.
    fn credentials_failed(&self, session: &Session, error: SecretsError) -> RpcError {
        if matches!(error, SecretsError::SsoExpired) {
            if let Ok(s) = self.update_session(&session.id, |s| {
                if s.state == SessionState::Running {
                    s.state = SessionState::WaitingOnMe;
                    s.waiting_reason = Some(WaitingReason::CredentialsUnavailable);
                    true
                } else {
                    false
                }
            }) {
                self.notice(
                    NoticeKind::SsoLoginNeeded,
                    &s,
                    "AWS login needed",
                    "Run `aws sso login` to continue.",
                );
            }
        }
        rpc(error_code::CREDENTIALS_UNAVAILABLE, error.to_string())
    }
}
