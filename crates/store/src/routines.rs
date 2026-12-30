//! The runs of routines. The routines themselves are in a file of Core's.

use super::*;
use switchyard_proto::RoutineRun;

impl Store {
    pub fn put_routine_run(&self, run: &RoutineRun) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let data = replacement(&tx, "routine_runs", "id", &run.id, run)?;
        tx.execute(
            "INSERT INTO routine_runs (id, routine_id, at, data) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(id) DO UPDATE SET data = excluded.data",
            params![run.id, run.routine_id, timestamp(run.at), data],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn routine_run(&self, id: &str) -> Result<Option<RoutineRun>> {
        get_doc(&self.conn(), "routine_runs", "id", id)
    }

    /// The newest first.
    pub fn routine_runs(&self, routine_id: &str) -> Result<Vec<RoutineRun>> {
        list_docs(
            &self.conn(),
            "routine_runs",
            "id",
            "WHERE routine_id = ?1 ORDER BY at DESC, rowid DESC",
            [routine_id],
        )
    }

    /// Those of every routine.
    pub fn all_routine_runs(&self) -> Result<Vec<RoutineRun>> {
        list_docs(&self.conn(), "routine_runs", "id", "ORDER BY at", [])
    }

    /// Keeps the newest `keep` runs of a routine, and every run that is not over: without its
    /// row the next run would not know that an agent still works or waits.
    pub fn trim_routine_runs(&self, routine_id: &str, keep: usize) -> Result<()> {
        self.conn().execute(
            "DELETE FROM routine_runs WHERE routine_id = ?1 AND id NOT IN (
                SELECT id FROM routine_runs WHERE routine_id = ?1
                ORDER BY at DESC, rowid DESC LIMIT ?2)
             AND json_extract(data, '$.state') NOT IN ('starting', 'running', 'waiting')",
            params![routine_id, keep as i64],
        )?;
        Ok(())
    }

    pub fn delete_routine_runs(&self, routine_id: &str) -> Result<()> {
        self.conn().execute(
            "DELETE FROM routine_runs WHERE routine_id = ?1",
            [routine_id],
        )?;
        Ok(())
    }
}
