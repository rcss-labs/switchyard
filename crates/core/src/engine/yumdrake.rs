//! Failed Yumdrake runs in the Inbox, the owner's and, when wanted, everybody's: which are listed, what settles one, what an
//! agent is told of one, and which repository a job's agent works in.

use super::connectors::yumdrake_url;
use super::*;
use chrono::TimeDelta;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;
use switchyard_intake::brief;
use switchyard_intake::jira;
use switchyard_intake::yumdrake::{
    external_id, parse_external_id, settles, HandoffGap, Run, YumdrakeSource, FAILED_STATES,
};
use switchyard_intake::IntakeError;
use switchyard_proto::{SourceItem, SourceKind, LOCAL_HOST};
use switchyard_store::SETTLED;
use switchyard_workspace::expand_tilde;

/// What a later run has to share with a failed one: the job and the environment.
type Pair = (i64, String);

fn pair_of(run: &Run) -> Pair {
    (run.job_source_id, run.environment.clone())
}

/// Whether asking again now would be in vain, or only add to the server's load.
fn server_is_away(error: &IntakeError) -> bool {
    matches!(
        error,
        IntakeError::RateLimited { .. }
            | IntakeError::Unavailable { .. }
            | IntakeError::Transport(_)
    )
}

/// The later successes of the jobs and environments of `open`, the pairs they could not be
/// read for, and why.
async fn successes_for(
    source: &YumdrakeSource,
    open: &[(SourceItem, Run, bool)],
) -> (Vec<Run>, BTreeSet<Pair>, Option<IntakeError>) {
    // Each with its oldest open run: nothing before that one settles anything.
    let mut pairs: BTreeMap<Pair, i64> = BTreeMap::new();
    for (_, run, _) in open {
        let oldest = pairs.entry(pair_of(run)).or_insert(run.number);
        *oldest = run.number.min(*oldest);
    }
    let (mut runs, mut unread, mut error) = (Vec::new(), BTreeSet::new(), None);
    for (pair, oldest) in pairs {
        if error.as_ref().is_some_and(server_is_away) {
            unread.insert(pair);
            continue;
        }
        match source.successes(pair.0, &pair.1, oldest).await {
            Ok(found) => runs.extend(found),
            Err(failed) => {
                unread.insert(pair);
                error = Some(failed);
            }
        }
    }
    (runs, unread, error)
}

/// How long a failed run stays the owner's business.
const KEPT: TimeDelta = TimeDelta::days(7);
/// How long the brief waits for the run itself, when there is no handoff of it.
const RUN_WAIT: Duration = Duration::from_secs(10);

impl Engine {
    /// Says of each item whether the Inbox shows it: what a session works on always, but for a
    /// ticket of Jira that is done or cancelled. The settings are read once, for a whole list.
    pub(super) fn listed(&self) -> impl Fn(&SourceItem) -> bool + '_ {
        let settings = self.settings();
        // What only a board put in the store is not the Inbox's, also with an agent.
        let of_a_board = self.store.board_items().unwrap_or_default();
        // Without the source, or for another login, nothing could settle a run.
        let login = yumdrake_url(&settings)
            .zip(self.yumdrake_user())
            .filter(|_| settings.enabled_sources.contains(&SourceKind::Yumdrake));
        let on = settings.enabled_sources.contains(&SourceKind::Aws);
        let aws = on.then(|| self.aws_listable(&settings));
        move |item| match item.source {
            _ if of_a_board.contains(&item.id) => false,
            SourceKind::Jira if jira::is_over(item) => false,
            _ if item.session_id.is_some() => true,
            // Of Slack, only what the owner marked.
            SourceKind::Slack => item.status == "reacted",
            SourceKind::Yumdrake => {
                let of_login = login.as_ref().is_some_and(|(server, user)| {
                    parse_external_id(&item.external_id).is_some_and(|(_, _, number)| {
                        external_id(server, *user, number) == item.external_id
                    })
                });
                of_login && item.status != SETTLED && !self.aged(item.updated_at)
            }
            SourceKind::Jira | SourceKind::Github => true,
            SourceKind::Aws => {
                item.status != SETTLED && aws.as_ref().is_some_and(|aws| aws.shows(item))
            }
        }
    }

    fn aged(&self, at: DateTime<Utc>) -> bool {
        self.now() - at > KEPT
    }

    /// Stores the owner's failed runs, those of others that ended since the owner asked for
    /// them, and settles those a later run leaves nothing to do about.
    /// A settled one is never stored as failed again, though every poll still returns it.
    pub(super) async fn look_at_yumdrake(
        &self,
        source: &YumdrakeSource,
    ) -> Result<(), IntakeError> {
        let _one_at_a_time = self.yumdrake_looking.lock().await;
        let owner = source.user_id();
        if owner <= 0 {
            return Ok(());
        }
        let failed = source.runs(&FAILED_STATES).await?;
        // Read after the runs: what the owner chose meanwhile counts.
        let since = self.settings().yumdrake_everyone_since;
        let mut taken: Vec<Run> = Vec::new();
        // The runs that may still be open, each with whether it is stored.
        let mut open: Vec<(SourceItem, Run, bool)> = Vec::new();
        for run in &failed {
            let item = source.item(run);
            let stored = self.store.get_source_item(&item.id);
            let wanted = run.requested_by == owner || since.is_some_and(|at| run.ended() >= at);
            if !wanted && matches!(stored, Ok(None)) {
                continue;
            }
            taken.push(run.clone());
            match stored {
                Ok(Some(old)) if old.status == SETTLED => {}
                // Dismissed: nothing is left to find out.
                Ok(Some(old)) if old.dismissed => self.keep_run(&item, run),
                Ok(old) => open.push((item, run.clone(), old.is_some())),
                Err(e) => tracing::warn!("a Yumdrake run is left as it is: {e}"),
            }
        }
        self.gone_from_the_poll(source, &failed, &mut open).await;
        if open.is_empty() {
            return Ok(());
        }
        let (succeeded, unread, error) = successes_for(source, &open).await;
        for (mut item, run, stored) in open {
            // Without the successes of its job and environment a run stays as it is.
            let covered = !unread.contains(&pair_of(&run)) && {
                // A failure that is not taken replaces none: both would be lost.
                let mut later = taken.iter().chain(&succeeded);
                later.any(|later| settles(later, &run, run.requested_by))
            };
            match (covered, stored) {
                (false, _) => self.keep_run(&item, &run),
                (true, true) => self.settle_run(&item.id),
                // Kept as seen, so that a later poll does not bring it as news.
                (true, false) => {
                    item.status = SETTLED.into();
                    item.seen = true;
                    self.keep_run(&item, &run);
                }
            }
        }
        error.map_or(Ok(()), Err)
    }

    /// Reads the open items the poll no longer returns: a run that needed reconciliation may
    /// have ended since.
    async fn gone_from_the_poll(
        &self,
        source: &YumdrakeSource,
        polled: &[Run],
        open: &mut Vec<(SourceItem, Run, bool)>,
    ) {
        let items = self.store.list_source_items().unwrap_or_default();
        for item in items {
            let done = item.source != SourceKind::Yumdrake
                || item.status == SETTLED
                || item.dismissed
                || self.aged(item.updated_at);
            let Some(number) = source.number_of(&item).filter(|_| !done) else {
                continue;
            };
            if polled.iter().any(|run| run.number == number) {
                continue;
            }
            // Without an answer the item stays.
            let run = match source.run(number).await {
                Ok(run) => run,
                // Deleted there. Only Yumdrake's own 404 has a reason; a gateway's says nothing.
                Err(IntakeError::Refused { status: 404, .. }) => {
                    self.settle_run(&item.id);
                    continue;
                }
                Err(error) if server_is_away(&error) => break,
                Err(_) => continue,
            };
            if run.number != number {
                continue;
            }
            if matches!(run.state.as_str(), "succeeded" | "cancelled") || self.aged(run.created_at)
            {
                self.settle_run(&item.id);
            } else {
                open.push((source.item(&run), run, true));
            }
        }
    }

    fn keep_run(&self, item: &SourceItem, run: &Run) {
        let kept = self
            .store
            .upsert_source_item(item)
            .and_then(|kept| self.store.remember_item_job(&kept.id, &run.job_id));
        if let Err(e) = kept {
            tracing::warn!("a Yumdrake run cannot be stored: {e}");
        }
    }

    fn settle_run(&self, id: &str) {
        if let Err(e) = self.store.settle_source_item(id) {
            tracing::warn!("a Yumdrake run cannot be settled: {e}");
        }
    }

    /// The brief of an agent on a run: what Yumdrake hands to an AI, and without that only
    /// names, versions and states.
    pub(super) async fn yumdrake_brief(&self, item: &SourceItem) -> String {
        let unknown = HandoffGap::Failed("not connected".into());
        let Ok((source, _)) = self.yumdrake_source().await else {
            return brief::render_yumdrake(item, None, Err(&unknown));
        };
        // The number of another server's run would name a run of this one.
        let Some(number) = source.number_of(item) else {
            return brief::render_yumdrake(item, None, Err(&unknown));
        };
        match source.handoff(number).await {
            Ok(prompt) => brief::render_yumdrake(item, None, Ok(&prompt)),
            Err(gap) => {
                let run = tokio::time::timeout(RUN_WAIT, source.run(number)).await;
                let run = run.ok().and_then(Result::ok);
                let run = run.filter(|run| run.number == number);
                brief::render_yumdrake(item, run.as_ref(), Err(&gap))
            }
        }
    }

    /// The server and job of a Yumdrake item: what a repository is remembered for.
    fn job_of_item(&self, item: &SourceItem) -> Option<(String, String)> {
        if item.source != SourceKind::Yumdrake {
            return None;
        }
        let (server, _, _) = parse_external_id(&item.external_id)?;
        let job = self.store.item_job(&item.id).ok().flatten()?;
        Some((server, job))
    }

    /// An agent started in a worktree for this run, so its job's code is there.
    pub(super) fn remember_repository(&self, item: &SourceItem, host: &str, path: &str) {
        // Suggestions are of this computer's repositories.
        let Some((server, job)) = self.job_of_item(item).filter(|_| host == LOCAL_HOST) else {
            return;
        };
        if let Err(e) = self.store.remember_job_repo(&server, &job, path) {
            tracing::warn!("the repository of a Yumdrake job cannot be remembered: {e}");
        }
    }

    /// The repository remembered for the job of this item, while it is there.
    pub(super) fn remembered_repository(&self, item: &SourceItem) -> Option<PathBuf> {
        let (server, job) = self.job_of_item(item)?;
        let path = self.store.job_repo(&server, &job).ok().flatten()?;
        let there = expand_tilde(&path, &self.cfg.home).join(".git").exists();
        there.then(|| PathBuf::from(path))
    }
}
