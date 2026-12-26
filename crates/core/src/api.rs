//! The business-logic seam. The server and dispatcher own transport, framing and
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
    /// The Runner link of one remote host. It carries the hook, credential and run calls
    /// of that host's sessions.
    Host(String),
}

#[async_trait]
pub trait Api: Send + Sync + 'static {
    /// `system.ping` and `events.subscribe` never reach this method.
    async fn call(&self, scope: &Scope, call: Call) -> Result<Value, RpcError>;

    /// Host the session runs on, or `None` if the session does not exist. Used to confine a
    /// remote caller to its own host's sessions.
    async fn session_host(&self, session_id: &str) -> Option<String>;

    /// Calls that belong to the connection they arrive on (`runs.*`, `terminals.register`). Only
    /// connections on Core's own socket get here.
    async fn connection_call(&self, _conn: &Conn, call: Call) -> Result<Value, RpcError> {
        Err(RpcError {
            code: error_code::METHOD_NOT_FOUND,
            message: format!("unknown method {}", call.method()),
            data: None,
        })
    }

    /// A connection on Core's own socket ended, by itself or because Core is stopping. Calls
    /// that arrived on it may still be running.
    fn disconnected(&self, _conn: &Conn, _core_is_stopping: bool) {}

    /// The link to a host says something new: its status or the version there.
    fn host_changed(&self, _name: &str) {}

    /// The optional features `system.ping` names.
    fn capabilities(&self) -> Vec<String> {
        Vec::new()
    }

    /// Called once after the server stops accepting connections.
    async fn shutdown(&self) {}
}
