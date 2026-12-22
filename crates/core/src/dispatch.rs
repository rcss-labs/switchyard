//! Turns request lines into responses: parsing, scoping, admin checks, typed dispatch.

use crate::admin::AdminTokens;
use crate::api::{Api, Scope};
use crate::bus::{EventBus, Line};
use crate::call::{Call, OPEN_TO_AGENTS};
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use switchyard_proto::{error_code, Ping, Request, Response, RpcError};
use switchyard_runner::peer::{Handler, INVALID_REQUEST};
use switchyard_runner::{is_link_method, AGENT_METHODS};
use tokio::sync::{mpsc, watch};

/// A connection as calls see it: where to push lines, and who is at the other end.
#[derive(Clone)]
pub struct Conn {
    pub id: u64,
    pub out: mpsc::Sender<Line>,
    pub kill: Arc<watch::Sender<bool>>,
    /// The process that opened the connection, as the kernel reports it.
    pub peer_pid: Option<u32>,
    /// Set when the connection has ended; calls that arrived on it may still be running.
    pub gone: Arc<AtomicBool>,
}

impl Conn {
    pub fn is_gone(&self) -> bool {
        self.gone.load(Ordering::SeqCst)
    }

    /// Pushes a notification. False when the peer cannot be told.
    pub fn notify(&self, method: &str, params: Value) -> bool {
        let line = json!({"jsonrpc": "2.0", "method": method, "params": params}).to_string();
        !self.is_gone() && self.out.try_send(line.into()).is_ok()
    }
}

pub enum Parsed {
    Request(Request),
    /// An error to send straight back.
    Reject(Response),
    /// A notification; nothing to answer.
    Ignore,
}

pub struct Dispatcher {
    api: Arc<dyn Api>,
    bus: EventBus,
    admin: AdminTokens,
    version: String,
}

fn rpc(code: i64, message: impl Into<String>) -> RpcError {
    RpcError {
        code,
        message: message.into(),
    }
}

pub fn parse_request(bytes: &[u8]) -> Parsed {
    let Ok(value) = serde_json::from_slice::<Value>(bytes) else {
        return Parsed::Reject(Response::err(None, error_code::PARSE, "parse error"));
    };
    let id = value.get("id").and_then(Value::as_u64);
    let Some(obj) = value.as_object() else {
        return Parsed::Reject(Response::err(
            None,
            INVALID_REQUEST,
            "request must be an object",
        ));
    };
    if obj.get("jsonrpc").and_then(Value::as_str) != Some("2.0")
        || !obj.get("method").is_some_and(Value::is_string)
    {
        return Parsed::Reject(Response::err(
            id,
            INVALID_REQUEST,
            "not a JSON-RPC 2.0 request",
        ));
    }
    match obj.get("id") {
        None => Parsed::Ignore,
        Some(_) if id.is_none() => Parsed::Reject(Response::err(
            None,
            INVALID_REQUEST,
            "id must be an unsigned integer",
        )),
        Some(_) => match serde_json::from_value::<Request>(value) {
            Ok(req) => Parsed::Request(req),
            Err(e) => Parsed::Reject(Response::err(id, INVALID_REQUEST, e.to_string())),
        },
    }
}

impl Dispatcher {
    pub fn new(api: Arc<dyn Api>, bus: EventBus, admin: AdminTokens, version: String) -> Self {
        Self {
            api,
            bus,
            admin,
            version,
        }
    }

    pub fn api(&self) -> &dyn Api {
        self.api.as_ref()
    }

    pub fn bus(&self) -> &EventBus {
        &self.bus
    }

    pub async fn handle(&self, scope: &Scope, conn: Option<&Conn>, req: Request) -> Response {
        match self.call(scope, conn, &req.method, req.params).await {
            Ok(result) => Response::ok(req.id, result),
            Err(e) => Response::err(Some(req.id), e.code, e.message),
        }
    }

    pub async fn call(
        &self,
        scope: &Scope,
        conn: Option<&Conn>,
        method: &str,
        params: Value,
    ) -> Result<Value, RpcError> {
        // Scope first, before params are even parsed, so a remote caller learns nothing about
        // methods it may not use.
        let served = match scope {
            Scope::Local => true,
            Scope::Host(_) => is_link_method(method),
            Scope::Session(_) => AGENT_METHODS.contains(&method),
        };
        if !served {
            return Err(rpc(
                error_code::POLICY_DENIED,
                format!("{method} is not available to an agent"),
            ));
        }
        // Who asks comes before what is asked: every agent runs as the owner's user, so neither
        // the socket's mode nor its name says who that is.
        match scope {
            Scope::Local if !OPEN_TO_AGENTS.contains(&method) => {
                let agent = match conn {
                    Some(conn) => self.api.is_agent(conn).await,
                    None => true,
                };
                if agent {
                    return Err(rpc(
                        error_code::POLICY_DENIED,
                        format!("an agent cannot use {method}; only the owner can"),
                    ));
                }
            }
            Scope::Session(own) => {
                let its_own = match conn {
                    Some(conn) => self.api.speaks_for(conn, own).await,
                    None => false,
                };
                if !its_own {
                    return Err(rpc(
                        error_code::POLICY_DENIED,
                        "this socket serves only the agent it belongs to",
                    ));
                }
            }
            _ => {}
        }
        let call = Call::parse(method, &params)?;
        call.validate()?;

        if let (Scope::Host(host), Some(session_id)) = (scope, call.session_id()) {
            // Same error for "no such session" and "someone else's session": no existence oracle.
            match self.api.session_host(session_id).await {
                Some(h) if &h == host => {}
                _ => return Err(rpc(error_code::NOT_FOUND, "session not found")),
            }
        }

        if let Scope::Session(own) = scope {
            // Same error whether the session is missing or someone else's.
            if call.session_id() != Some(own.as_str()) {
                return Err(rpc(error_code::NOT_FOUND, "session not found"));
            }
        }

        if call.requires_admin() {
            let token = match &call {
                Call::ApprovalsDecide(d) => d.admin_token.as_deref(),
                _ => params.get("admin_token").and_then(Value::as_str),
            };
            if !token.is_some_and(|t| self.admin.verify(t)) {
                return Err(rpc(
                    error_code::ADMIN_REQUIRED,
                    "admin token required; run admin.unlock",
                ));
            }
        }

        match call {
            Call::SystemPing => Ok(json!(Ping {
                version: self.version.clone(),
                capabilities: self.api.capabilities(),
            })),
            Call::AdminUnlock => {
                let (token, expires_at) = self.admin.issue();
                Ok(json!({"admin_token": token, "expires_at": expires_at}))
            }
            Call::EventsSubscribe => {
                let conn = conn.ok_or_else(|| {
                    rpc(
                        error_code::INVALID_PARAMS,
                        "subscriptions need a connection",
                    )
                })?;
                self.bus
                    .subscribe(conn.id, conn.out.clone(), conn.kill.clone());
                Ok(json!({}))
            }
            other if *scope == Scope::Local && other.belongs_to_connection() => {
                let conn = conn.ok_or_else(|| {
                    rpc(error_code::INVALID_PARAMS, "this call needs a connection")
                })?;
                self.api.connection_call(conn, other).await
            }
            Call::MachineStatus(p) => {
                let agent = match (scope, conn) {
                    (Scope::Local, Some(conn)) => self.api.is_agent(conn).await,
                    _ => true,
                };
                self.api
                    .call_for(scope, Call::MachineStatus(p), agent)
                    .await
            }
            other => self.api.call(scope, other).await,
        }
    }
}

/// Serves calls arriving over a Runner link; the scope is fixed by whose link it is.
pub struct ScopedHandler {
    pub dispatcher: Arc<Dispatcher>,
    pub scope: Scope,
}

#[async_trait]
impl Handler for ScopedHandler {
    async fn handle(&self, method: &str, params: Value) -> Result<Value, RpcError> {
        self.dispatcher
            .call(&self.scope, None, method, params)
            .await
    }
}
