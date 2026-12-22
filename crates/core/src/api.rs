//! The business-logic seam. The server and dispatcher own transport, framing, admin checks and
//! host scoping; an [`Api`] implementation answers typed calls.

use crate::call::Call;
use crate::dispatch::Conn;
use async_trait::async_trait;
use serde_json::Value;
use switchyard_proto::{error_code, RpcError};

/// Who is calling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// A client on Core's own socket (GUI, `yard`, an agent on this machine).
    Local,
    /// The Runner link of one remote host. Only hook and credential calls for that host's
    /// sessions are allowed.
    Host(String),
    /// One local agent's own socket: hook and credential calls for that session only.
    Session(String),
}

#[async_trait]
pub trait Api: Send + Sync + 'static {
    /// `system.ping`, `events.subscribe` and `admin.unlock` never reach this method.
    async fn call(&self, scope: &Scope, call: Call) -> Result<Value, RpcError>;

    /// Like `call`, for the methods whose answer depends on who asks (`machine.status`): `agent`
    /// says the caller is an agent, or cannot be told from one.
    async fn call_for(&self, scope: &Scope, call: Call, _agent: bool) -> Result<Value, RpcError> {
        self.call(scope, call).await
    }

    /// Host the session runs on, or `None` if the session does not exist. Used to confine a
    /// remote caller to its own host's sessions.
    async fn session_host(&self, session_id: &str) -> Option<String>;

    /// Is the process at the other end of this connection an agent, or something one started? One
    /// that cannot be looked up counts.
    async fn is_agent(&self, conn: &Conn) -> bool;

    /// May the process at the other end of this connection speak for the agent of `session_id`?
    async fn speaks_for(&self, conn: &Conn, session_id: &str) -> bool;

    /// Calls that belong to the connection they arrive on (`runs.*`, `terminals.register`). Only
    /// connections on Core's own socket get here.
    async fn connection_call(&self, _conn: &Conn, call: Call) -> Result<Value, RpcError> {
        Err(RpcError {
            code: error_code::METHOD_NOT_FOUND,
            message: format!("unknown method {}", call.method()),
        })
    }

    /// A connection on Core's own socket ended, by itself or because Core is stopping. Calls
    /// that arrived on it may still be running.
    fn disconnected(&self, _conn: &Conn, _core_is_stopping: bool) {}

    /// The optional features `system.ping` names.
    fn capabilities(&self) -> Vec<String> {
        Vec::new()
    }

    /// Called once after the server stops accepting connections.
    async fn shutdown(&self) {}
}

/// Answers every call with an INTERNAL "not integrated" error. Used by the binary until
/// the policies, store, workspace, secrets and intake crates are wired in (phase two).
pub struct NotIntegrated;

#[async_trait]
impl Api for NotIntegrated {
    async fn call(&self, _scope: &Scope, call: Call) -> Result<Value, RpcError> {
        Err(RpcError {
            code: error_code::INTERNAL,
            message: format!("not integrated: {}", call.method()),
        })
    }

    async fn session_host(&self, _session_id: &str) -> Option<String> {
        None
    }

    async fn is_agent(&self, _conn: &Conn) -> bool {
        true
    }

    async fn speaks_for(&self, _conn: &Conn, _session_id: &str) -> bool {
        false
    }
}
