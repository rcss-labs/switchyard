//! Turns request lines into responses: parsing, scoping, admin checks, typed dispatch.

use crate::admin::AdminTokens;
use crate::api::{Api, Scope};
use crate::bus::{EventBus, Line};
use crate::call::Call;
use async_trait::async_trait;
use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_proto::{error_code, Request, Response, RpcError};
use switchyard_runner::peer::{Handler, INVALID_REQUEST};
use switchyard_runner::AGENT_METHODS;
use tokio::sync::{mpsc, watch};

/// What a connection offers to the dispatcher for `events.subscribe`.
pub struct Conn {
    pub id: u64,
    pub out: mpsc::Sender<Line>,
    pub kill: Arc<watch::Sender<bool>>,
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
        if matches!(scope, Scope::Host(_) | Scope::Session(_)) && !AGENT_METHODS.contains(&method) {
            return Err(rpc(
                error_code::POLICY_DENIED,
                format!("{method} is not available to an agent"),
            ));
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
            Call::SystemPing => Ok(json!({"version": self.version})),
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
