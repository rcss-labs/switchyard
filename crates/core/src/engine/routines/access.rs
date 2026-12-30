//! The one place where a run of a routine meets its saved connections.
//!
//! A stub until connections can be granted to a session: a run that names one gets no agent, and
//! so no agent is ever made without the access its prompt counts on.

use super::super::{ApiResult, Engine};

impl Engine {
    /// Before an agent is made: why a connection of the run cannot be given, naming it.
    pub(in crate::engine) fn routine_connections_ready(
        &self,
        connections: &[String],
    ) -> Result<(), String> {
        match connections.is_empty() {
            true => Ok(()),
            false => Err("Saved connections cannot be given to an agent yet.".into()),
        }
    }

    /// After the session of a run is stored and before its launch can be offered: gives it its
    /// connections and takes them from the sessions of the earlier runs of the routine.
    pub(in crate::engine) fn grant_routine_connections(
        &self,
        _session_id: &str,
        _routine_id: &str,
        _connections: &[String],
    ) -> Result<(), String> {
        Ok(())
    }

    /// `routines.connections`: none can be saved yet.
    pub(in crate::engine) fn routines_connections(&self) -> ApiResult {
        Ok(serde_json::json!([]))
    }
}
