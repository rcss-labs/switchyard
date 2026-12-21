//! Errors a call to Core can end in.

use switchyard_proto::error_code;
use thiserror::Error;

#[derive(Debug, Clone, PartialEq, Error)]
pub enum RpcError {
    /// No connection to Core, or it dropped before the answer arrived.
    #[error("not connected to Switchyard Core")]
    Disconnected,
    /// Core answered with a JSON-RPC error.
    #[error("{message}")]
    Rpc { code: i64, message: String },
    /// Core answered, but not with the shape the contract promises.
    #[error("unexpected answer from Core: {0}")]
    Decode(String),
    /// A local step before the call failed, for example the admin unlock.
    #[error("{0}")]
    Local(String),
}

impl RpcError {
    pub fn is_method_not_found(&self) -> bool {
        matches!(self, RpcError::Rpc { code, .. } if *code == error_code::METHOD_NOT_FOUND)
    }
    pub fn is_admin_required(&self) -> bool {
        matches!(self, RpcError::Rpc { code, .. } if *code == error_code::ADMIN_REQUIRED)
    }
    pub fn is_conflict(&self) -> bool {
        matches!(self, RpcError::Rpc { code, .. } if *code == error_code::CONFLICT)
    }
    /// Text for the user. Never contains request parameters, so it cannot leak a token.
    pub fn user_message(&self) -> String {
        match self {
            RpcError::Rpc { code, message } if *code == error_code::ADMIN_REQUIRED => {
                format!("Admin unlock needed: {message}")
            }
            RpcError::Rpc { code, .. } if *code == error_code::POLICY_DENIED => {
                "The agent's policy does not allow this".into()
            }
            RpcError::Rpc { code, message } if *code == error_code::CONFLICT => {
                format!("Already decided: {message}")
            }
            other => other.to_string(),
        }
    }
}

pub type RpcResult<T> = Result<T, RpcError>;
