//! The one place where a run of a routine meets its saved connections. A run that cannot have all
//! of them gets no agent: no agent is ever made without the access its prompt counts on.

use super::super::{internal, ApiResult, Engine};
use super::book::Entry;
use switchyard_proto::{Event, RoutineConnection};

impl Engine {
    /// Before an agent is made: why a connection of the run cannot be given, naming it.
    pub(super) fn routine_connections_ready(&self, entry: &Entry) -> Result<(), String> {
        let chosen = &entry.routine.connections;
        let saved = self.saved_connections().map_err(|e| e.message)?;
        // One that was deleted is named by what it was called: the book has forgotten it.
        let gone = chosen
            .iter()
            .filter(|id| !saved.iter().any(|server| server.id == **id))
            .find_map(|id| entry.gone.get(id));
        if let Some(name) = gone {
            return Err(format!("{name} is not in Settings any more."));
        }
        let problem = self.saved_servers_problem(chosen).map_err(|e| e.message)?;
        problem.map_or(Ok(()), |problem| Err(problem.text))
    }

    /// After the session of a run is stored and before its launch can be offered: takes the
    /// access from the agents of the earlier runs of the routine, and lends this one its own.
    pub(in crate::engine) fn grant_routine_connections(
        &self,
        session_id: &str,
        routine_id: &str,
        connections: &[String],
    ) -> Result<(), String> {
        self.end_routine_access(routine_id, Some(session_id))?;
        self.grant_saved_servers(session_id, connections)
            .map_err(|e| e.message)
    }

    /// Ends what the agents of this routine's runs were lent, except for `but`.
    pub(super) fn end_routine_access(
        &self,
        routine_id: &str,
        but: Option<&str>,
    ) -> Result<(), String> {
        let of_it = self.routine_sessions(routine_id)?;
        for id in of_it.iter().filter(|id| but != Some(id.as_str())) {
            self.end_saved_grants(id).map_err(|e| e.message)?;
        }
        Ok(())
    }

    /// The routine is about to have these connections: the agents of its runs lose the others.
    /// What is new among them is lent to the next run only.
    pub(super) fn narrow_routine_access(
        &self,
        routine_id: &str,
        connections: &[String],
    ) -> Result<(), String> {
        for id in self.routine_sessions(routine_id)? {
            self.narrow_saved_grants(&id, connections)
                .map_err(|e| e.message)?;
        }
        Ok(())
    }

    /// The agents of this routine's runs.
    fn routine_sessions(&self, routine_id: &str) -> Result<Vec<String>, String> {
        let sessions = self.store.list_sessions().map_err(|e| e.to_string())?;
        Ok(sessions
            .into_iter()
            .filter(|s| s.routine.as_ref().is_some_and(|r| r.id == routine_id))
            .map(|s| s.id)
            .collect())
    }

    /// A saved connection is about to be deleted: the routines that use it keep its name, to say
    /// which one they miss.
    pub(in crate::engine) async fn routines_note_removed(&self, saved_id: &str) {
        let Ok(saved) = self.saved_connections() else {
            return;
        };
        let Some(server) = saved.into_iter().find(|s| s.id == saved_id) else {
            return;
        };
        let _one = self.routines.starting.lock().await;
        let used = self.routines.book.all().into_iter();
        for mut entry in used.filter(|e| e.routine.connections.iter().any(|c| c == saved_id)) {
            entry.gone.insert(saved_id.into(), server.name.clone());
            if let Err(e) = self.routines.book.put(&entry).map_err(internal) {
                tracing::warn!("routines.json was not written: {}", e.message);
            }
            self.bus.publish(&Event::RoutinesChanged {});
        }
    }

    /// `routines.connections`: what an agent may know of the book, to propose a routine.
    pub(in crate::engine) fn routines_connections(&self) -> ApiResult {
        let named: Vec<RoutineConnection> = self
            .saved_connections()?
            .into_iter()
            .map(|server| RoutineConnection {
                id: server.id,
                name: server.name,
                kind: server.protocol,
            })
            .collect();
        super::super::to_value(&named)
    }
}
