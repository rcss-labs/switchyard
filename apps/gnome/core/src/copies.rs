//! Freeing the disk from old copies (docs/api.md, "Copies"). Nothing is removed by itself: only the
//! ids the owner saw and confirmed are asked for, and Core checks each again when its turn comes.

use crate::RpcError;
use chrono::{DateTime, Local, Utc};
use std::collections::{BTreeMap, BTreeSet};
use switchyard_proto::*;

/// What the owner was shown before freeing.
#[derive(Debug, Clone, PartialEq)]
pub struct Confirmation {
    pub rows: Vec<WorkCopy>,
    /// Rows the owner took out.
    pub excluded: BTreeSet<String>,
    pub only: Option<String>,
}

impl Confirmation {
    pub fn chosen(&self) -> Vec<&WorkCopy> {
        let rows = self.rows.iter();
        rows.filter(|c| !self.excluded.contains(&c.id)).collect()
    }

    pub fn warning(&self) -> String {
        let mut rows = self.chosen();
        if rows.is_empty() {
            rows = self.rows.iter().collect();
        }
        let mut text = "The folders are deleted, with their build files.".to_string();
        if rows.iter().any(|c| c.kind == CopyKind::Worktree) {
            text += " Branches and commits stay. A worktree can be brought back for 7 days.";
        }
        if rows.iter().any(|c| c.kind == CopyKind::Scratch) {
            text += " A scratch folder cannot be brought back.";
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RowState {
    Removing,
    Waiting,
    /// Asked for, and it is not known what became of it: neither removed nor kept.
    Unknown,
    Kept(String),
}

/// The copies as this app knows them, and what it asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Disk {
    pub supported: bool,
    /// The Disk page is on screen: only then is the list read by itself, as reading it makes
    /// Core check and measure every copy.
    pub shown: bool,
    /// A call was lost, so the list is read after the reconnect also without the page.
    pub read_owed: bool,
    /// None until the first list arrived.
    pub list: Option<Vec<WorkCopy>>,
    pub removed: Vec<RemovedCopy>,
    pub job: Option<FreeJob>,
    pub not_listed: Vec<String>,
    pub measuring: bool,
    pub error: Option<String>,
    pub notice: Option<String>,
    pub confirmation: Option<Confirmation>,
    pub restoring: BTreeSet<String>,
    /// Why bringing back did not work, by copy id or `agent:<session id>`.
    pub problems: BTreeMap<String, String>,
    pub build_names: BTreeMap<String, Vec<String>>,
    /// A job that ended before this is old news.
    pub started_at: DateTime<Utc>,
    sending: bool,
    /// Sent with `copies.build_names` and not answered yet.
    sending_names: Vec<(u64, String, BTreeSet<String>)>,
    loads: u32,
    order: Vec<String>,
    /// Asked to be freed, with no result yet.
    requested: BTreeSet<String>,
    /// Asked for, and the connection or the answer was lost.
    unknown: BTreeSet<String>,
    /// Core said they are removed, and no list has arrived since.
    gone: BTreeSet<String>,
    dismissed: Option<Vec<FreeResult>>,
    /// What a copy was called while it was listed, for the result after it is gone.
    labels: BTreeMap<String, String>,
    /// Numbers the calls and the events: an answer older than what is shown is left out.
    asked: u64,
    list_taken: u64,
    job_taken: u64,
    lost_at: u64,
}

impl Default for Disk {
    fn default() -> Disk {
        Disk {
            supported: false,
            shown: false,
            read_owed: false,
            list: None,
            removed: vec![],
            job: None,
            not_listed: vec![],
            measuring: false,
            error: None,
            notice: None,
            confirmation: None,
            restoring: BTreeSet::new(),
            problems: BTreeMap::new(),
            build_names: BTreeMap::new(),
            started_at: Utc::now(),
            sending: false,
            sending_names: vec![],
            loads: 0,
            order: vec![],
            requested: BTreeSet::new(),
            unknown: BTreeSet::new(),
            gone: BTreeSet::new(),
            dismissed: None,
            labels: BTreeMap::new(),
            asked: 0,
            list_taken: 0,
            job_taken: 0,
            lost_at: 0,
        }
    }
}

impl Disk {
    fn number(&mut self) -> u64 {
        self.asked += 1;
        self.asked
    }

    pub fn running(&self) -> bool {
        self.job.as_ref().is_some_and(|j| j.current.is_some())
    }

    pub fn loading(&self) -> bool {
        self.loads > 0
    }

    /// A `copies_changed`. True: the list has to be read again.
    pub fn take(&mut self, new: Copies) -> bool {
        let number = self.number();
        self.apply(new, number)
    }

    pub fn begin_load(&mut self) -> u64 {
        self.loads += 1;
        self.number()
    }

    pub fn loaded(&mut self, number: u64, result: Result<Copies, RpcError>) -> bool {
        self.loads = self.loads.saturating_sub(1);
        match result {
            Ok(new) => {
                self.error = None;
                self.apply(new, number)
            }
            Err(error) => {
                if number > self.list_taken {
                    self.error = Some(error.user_message());
                }
                false
            }
        }
    }

    fn apply(&mut self, new: Copies, number: u64) -> bool {
        let was_running = self.running();
        if number > self.job_taken {
            self.job_taken = number;
            self.job = new.job;
            self.removed = new.removed;
            self.measuring = new.state == CopiesState::Measuring;
            self.not_listed = new.not_listed;
            if let Some(names) = new.build_names {
                self.build_names = names;
            }
            // Also when the job is over: the list may come after its last word.
            let results = self.job.iter().flat_map(|j| &j.results);
            let removed: Vec<String> = results
                .filter(|r| r.removed)
                .map(|r| r.id.clone())
                .collect();
            self.gone.extend(removed);
            let removed = &self.removed;
            self.problems
                .retain(|key, _| key.starts_with("agent:") || removed.iter().any(|r| r.id == *key));
        }
        if let Some(copies) = new.copies {
            if number > self.list_taken {
                self.list_taken = number;
                self.error = None;
                // A list made while the job runs still holds what the job removed.
                if !self.running() {
                    self.gone.clear();
                }
                for copy in &copies {
                    self.labels.insert(copy.id.clone(), label(copy));
                }
                self.sort(&copies, new.state != CopiesState::Measuring);
                self.list = Some(copies);
                if !self.unknown.is_empty() && number > self.lost_at {
                    let unknown = std::mem::take(&mut self.unknown);
                    if self.running() {
                        self.requested = unknown;
                        self.notice = None;
                    } else {
                        self.notice = Some(
                            "The list was read again: what is listed here was on the disk then. \
                             What was removed is under Removed."
                                .into(),
                        );
                    }
                }
            }
        }
        // A job that shows up later says itself what happens.
        if !was_running && self.running() {
            self.notice = None;
        }
        if was_running && !self.running() && self.unknown.is_empty() {
            self.requested.clear();
            // Core's list still has the old facts of a copy it kept at the last moment.
            return self
                .job
                .as_ref()
                .is_some_and(|j| j.results.iter().any(|r| !r.removed));
        }
        false
    }

    /// Largest first. Places change only when there is nothing left to measure.
    fn sort(&mut self, copies: &[WorkCopy], settled: bool) {
        let mut sorted: Vec<&WorkCopy> = copies.iter().collect();
        sorted.sort_by_cached_key(|c| (std::cmp::Reverse(c.bytes), label(c), c.id.clone()));
        let sorted: Vec<String> = sorted.iter().map(|c| c.id.clone()).collect();
        if settled || self.order.is_empty() {
            self.order = sorted;
            return;
        }
        self.order.retain(|id| sorted.contains(id));
        for id in sorted {
            if !self.order.contains(&id) {
                self.order.push(id);
            }
        }
    }

    pub fn rows(&self) -> Vec<&WorkCopy> {
        let Some(list) = &self.list else {
            return vec![];
        };
        let by_id: BTreeMap<&str, &WorkCopy> = list.iter().map(|c| (c.id.as_str(), c)).collect();
        let order = self.order.iter().filter(|id| !self.gone.contains(*id));
        order
            .filter_map(|id| by_id.get(id.as_str()).copied())
            .collect()
    }

    /// The first three, and any other that something is happening to or happened to.
    pub fn shown_rows(&self, all: bool) -> Vec<&WorkCopy> {
        let rows = self.rows().into_iter().enumerate();
        rows.filter(|(at, c)| all || *at < 3 || self.row_state(&c.id).is_some())
            .map(|(_, c)| c)
            .collect()
    }

    fn is_open(&self, id: &str) -> bool {
        self.unknown.contains(id)
            || self.removed.iter().any(|r| r.id == id && r.not_known)
            || self.job.as_ref().is_some_and(|j| {
                j.results
                    .iter()
                    .any(|r| r.id == id && r.state == FreeState::NotKnown)
            })
    }

    /// The job, unless it ended before this app started.
    fn recent_job(&self) -> Option<&FreeJob> {
        let job = self.job.as_ref()?;
        let old = job.finished_at.is_some_and(|at| at < self.started_at);
        (!old).then_some(job)
    }

    /// Nothing more can be asked for.
    pub fn busy(&self) -> bool {
        self.sending || self.running() || !self.unknown.is_empty()
    }

    pub fn row_state(&self, id: &str) -> Option<RowState> {
        let job = self.job.as_ref();
        if job.and_then(|j| j.current.as_deref()) == Some(id) {
            return Some(RowState::Removing);
        }
        if self.is_open(id) {
            return Some(RowState::Unknown);
        }
        let result = job.and_then(|j| j.results.iter().find(|r| r.id == id));
        if (self.running() || self.sending) && result.is_none() && self.requested.contains(id) {
            return Some(RowState::Waiting);
        }
        let result = result.filter(|r| r.state == FreeState::Kept)?;
        let job = self.recent_job()?;
        (Some(&job.results) != self.dismissed.as_ref())
            .then(|| RowState::Kept(visible(result.reason.as_deref().unwrap_or("it was kept"))))
    }

    /// What the last job did, until it is dismissed.
    pub fn result_text(&self) -> Option<String> {
        let job = self.recent_job()?;
        if !self.unknown.is_empty()
            || job.current.is_some()
            || job.results.is_empty()
            || Some(&job.results) == self.dismissed.as_ref()
        {
            return None;
        }
        let of = |state| -> Vec<&FreeResult> {
            job.results.iter().filter(|r| r.state == state).collect()
        };
        let removed = of(FreeState::Removed).len();
        let (kept, open) = (of(FreeState::Kept), of(FreeState::NotKnown));
        let name = |r: &FreeResult| {
            let label = self.labels.get(&r.id);
            label.cloned().unwrap_or_else(|| "a copy".into())
        };
        let list = |mut names: Vec<String>, all: usize| {
            names.truncate(5);
            let mut text = names.join("; ");
            if all > 5 {
                text += &format!("; and {} more", all - 5);
            }
            text
        };
        let mut parts = vec![];
        if removed > 0 {
            parts.push(if job.freed_bytes > 0 {
                format!("Freed {}.", size(job.freed_bytes))
            } else {
                format!("Removed {}.", count(removed))
            });
        } else if open.is_empty() {
            parts.push("Nothing was removed.".into());
        }
        if !kept.is_empty() {
            let names = kept.iter().map(|r| {
                let reason = visible(r.reason.as_deref().unwrap_or("it was kept"));
                format!("{}, {}", name(r), reason.trim_end_matches('.'))
            });
            parts.push(format!(
                "{} {} kept: {}.",
                count(kept.len()),
                if kept.len() == 1 { "was" } else { "were" },
                list(names.collect(), kept.len())
            ));
        }
        if !open.is_empty() {
            parts.push(format!(
                "{}: not known yet whether {} removed ({}).",
                count(open.len()),
                if open.len() == 1 {
                    "it was"
                } else {
                    "they were"
                },
                list(open.iter().map(|r| name(r)).collect(), open.len())
            ));
        }
        let asked = job.total as usize;
        if job.stopping && asked > job.results.len() {
            parts.push(format!(
                "Stopped before the other {}.",
                asked - job.results.len()
            ));
        }
        Some(parts.join(" "))
    }

    pub fn dismiss_result(&mut self) {
        self.dismissed = self.job.as_ref().map(|j| j.results.clone());
    }

    fn removable(&self, only: Option<&str>) -> Vec<&WorkCopy> {
        let rows = self.rows().into_iter();
        rows.filter(|c| c.removable && !self.is_open(&c.id) && only.is_none_or(|id| c.id == id))
            .collect()
    }

    /// What the button frees.
    pub fn freeable(&self) -> Vec<&WorkCopy> {
        self.removable(None)
    }

    pub fn ask_free(&mut self, only: Option<&str>) {
        if self.busy() {
            return;
        }
        let rows: Vec<WorkCopy> = self.removable(only).into_iter().cloned().collect();
        if rows.is_empty() {
            return;
        }
        self.notice = None;
        self.confirmation = Some(Confirmation {
            rows,
            excluded: BTreeSet::new(),
            only: only.map(str::to_string),
        });
    }

    pub fn toggle(&mut self, id: &str) {
        if let Some(asked) = &mut self.confirmation {
            if !asked.excluded.remove(id) {
                asked.excluded.insert(id.to_string());
            }
        }
    }

    /// The list is not what the owner was shown: other copies can go, or freeing one does something
    /// else.
    pub fn confirmation_changed(&self) -> bool {
        let Some(asked) = &self.confirmation else {
            return false;
        };
        fn what<'a>(
            rows: impl Iterator<Item = &'a WorkCopy>,
        ) -> BTreeSet<(&'a str, bool, &'a str, Option<&'a str>)> {
            rows.map(|c| {
                (
                    c.id.as_str(),
                    c.finishes_agent,
                    c.path.as_str(),
                    c.branch.as_deref(),
                )
            })
            .collect()
        }
        what(asked.rows.iter()) != what(self.removable(asked.only.as_deref()).into_iter())
    }

    pub fn show_new_list(&mut self) {
        let Some(mut asked) = self.confirmation.take() else {
            return;
        };
        asked.rows = self
            .removable(asked.only.as_deref())
            .into_iter()
            .cloned()
            .collect();
        if asked.rows.is_empty() {
            self.notice = Some("Nothing of that can be freed now. The list shows why.".into());
            return;
        }
        asked
            .excluded
            .retain(|id| asked.rows.iter().any(|c| c.id == *id));
        self.confirmation = Some(asked);
    }

    pub fn cancel(&mut self) {
        self.confirmation = None;
    }

    /// The ids to send, and the number the answer is to be handed back with.
    pub fn begin_free(&mut self) -> Option<(Vec<String>, u64)> {
        if self.confirmation_changed() || self.busy() {
            return None;
        }
        let asked = self.confirmation.as_ref()?;
        let ids: Vec<String> = asked.chosen().iter().map(|c| c.id.clone()).collect();
        if ids.is_empty() {
            return None;
        }
        self.confirmation = None;
        self.sending = true;
        self.requested = ids.iter().cloned().collect();
        self.dismissed = None;
        // The results of an earlier job say nothing about this one.
        self.job = None;
        self.notice = None;
        Some((ids, self.number()))
    }

    /// The answer to `copies.free`. True: the list has to be read again.
    pub fn freed(&mut self, number: u64, result: Result<Copies, RpcError>) -> bool {
        let again = match result {
            Ok(new) => self.apply(new, number),
            // Core refused: nothing was taken up.
            Err(RpcError::Rpc { message, .. }) => {
                self.requested.clear();
                self.notice = Some(format!("Nothing was removed: {}", visible(&message)));
                true
            }
            Err(_) => {
                if !self.requested.is_empty() {
                    let ids = std::mem::take(&mut self.requested);
                    self.lost(ids);
                }
                true
            }
        };
        self.sending = false;
        again
    }

    fn lost(&mut self, ids: BTreeSet<String>) {
        // What already has a result keeps it.
        let answered: Vec<&str> = self
            .job
            .iter()
            .flat_map(|j| &j.results)
            .map(|r| r.id.as_str())
            .collect();
        let open: Vec<String> = ids
            .into_iter()
            .filter(|id| !self.gone.contains(id) && !answered.contains(&id.as_str()))
            .collect();
        self.unknown.extend(open);
        self.requested.clear();
        if let Some(job) = &mut self.job {
            job.current = None;
        }
        self.lost_at = self.asked;
        if !self.unknown.is_empty() {
            self.notice = Some(
                "Core did not answer: it is not known whether the copies were removed. The list is \
                 read again when Core answers."
                    .into(),
            );
        }
    }

    pub fn connection_lost(&mut self) {
        // Whatever is still on its way belongs to the old connection.
        let number = self.number();
        self.list_taken = number;
        self.job_taken = number;
        if !self.sending && !self.running() {
            return;
        }
        let mut ids = std::mem::take(&mut self.requested);
        if ids.is_empty() {
            ids.extend(self.job.as_ref().and_then(|j| j.current.clone()));
        }
        self.sending = false;
        self.lost(ids);
    }

    /// The number for `copies.stop`, when there is a job to stop.
    pub fn begin_stop(&mut self) -> Option<u64> {
        let job = self.job.as_ref()?;
        if job.current.is_none() || job.stopping {
            return None;
        }
        Some(self.number())
    }

    pub fn stopped(&mut self, number: u64, result: Result<Copies, RpcError>) -> bool {
        match result {
            Ok(new) => self.apply(new, number),
            Err(error) => {
                self.notice = Some(visible(&error.user_message()));
                false
            }
        }
    }

    pub fn begin_restore(&mut self, id: &str) -> Option<u64> {
        let can = !self.running() && self.removed.iter().any(|r| r.id == id && !r.not_known);
        if !can || !self.restoring.insert(id.to_string()) {
            return None;
        }
        self.problems.remove(id);
        Some(self.number())
    }

    pub fn restored(&mut self, id: &str, number: u64, result: Result<Copies, RpcError>) -> bool {
        self.restoring.remove(id);
        match result {
            Ok(new) => self.apply(new, number),
            Err(RpcError::Rpc { message, .. }) => {
                self.problems.insert(id.to_string(), visible(&message));
                false
            }
            Err(_) => {
                let text = "It is not known whether it was brought back. The list is read again.";
                self.problems.insert(id.to_string(), text.into());
                true
            }
        }
    }

    /// The entry of `removed` that holds the copy of this agent.
    pub fn removed_copy(&self, session: &Session) -> Option<&RemovedCopy> {
        self.removed.iter().find(|r| {
            r.session_id.as_deref() == Some(&session.id)
                || (r.path == session.path && r.host == session.host)
        })
    }

    /// "Bring back" on an agent's page, after the list was read if it did not have the copy: the
    /// entry to restore, or None with the reason kept for the page.
    pub fn restore_of(&mut self, session: &Session) -> Option<String> {
        let key = format!("agent:{}", session.id);
        self.problems.remove(&key);
        let problem = match self.removed_copy(session) {
            None => self
                .error
                .as_deref()
                .map(visible)
                .unwrap_or_else(|| "Switchyard cannot bring this copy back any more.".into()),
            Some(entry) if entry.not_known => "It is not known yet whether it was removed.".into(),
            Some(entry) => return Some(entry.id.clone()),
        };
        self.problems.insert(key, problem);
        None
    }

    /// Why bringing the copy of this agent back did not work.
    pub fn problem_of(&self, session: &Session) -> Option<&str> {
        let own = self.problems.get(&format!("agent:{}", session.id));
        own.or_else(|| self.problems.get(&self.removed_copy(session)?.id))
            .map(String::as_str)
    }

    /// The names to send so that `path`'s name counts as build output in `project`. Core replaces the
    /// project's list, so what it has and what is on its way are sent again with the new one.
    pub fn begin_count_as_build(
        &mut self,
        path: &str,
        project: &str,
    ) -> Option<(Vec<String>, u64)> {
        let name = build_name(path).filter(|_| !project.is_empty())?;
        let mut names: BTreeSet<String> = self
            .build_names
            .get(project)
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        for (_, of, sent) in &self.sending_names {
            if of == project {
                names.extend(sent.iter().cloned());
            }
        }
        names.insert(name);
        let number = self.number();
        self.sending_names
            .push((number, project.to_string(), names.clone()));
        Some((names.into_iter().collect(), number))
    }

    pub fn counted_as_build(&mut self, number: u64, result: Result<Copies, RpcError>) -> bool {
        self.sending_names.retain(|(n, ..)| *n != number);
        match result {
            Ok(new) => self.apply(new, number),
            Err(error) => {
                self.notice = Some(visible(&error.user_message()));
                false
            }
        }
    }
}

/// A path or a file name may hold line breaks and characters that turn text around.
pub fn visible(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '\n' => out += "\\n",
            '\r' => out += "\\r",
            '\t' => out += "\\t",
            '\u{0}'..='\u{1f}'
            | '\u{7f}'..='\u{9f}'
            | '\u{200e}'
            | '\u{200f}'
            | '\u{2028}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' => out += &format!("\\u{{{:x}}}", c as u32),
            c => out.push(c),
        }
    }
    out
}

/// Decimal units, as file managers count.
pub fn size(bytes: u64) -> String {
    let (unit, name, decimals) = match bytes {
        0..=999 => return format!("{bytes} bytes"),
        1_000..=999_999 => (1e3, "KB", 0),
        1_000_000..=999_999_999 => (1e6, "MB", 1),
        1_000_000_000..=999_999_999_999 => (1e9, "GB", 2),
        _ => (1e12, "TB", 2),
    };
    let mut number = format!("{:.*}", decimals, bytes as f64 / unit);
    if number.contains('.') {
        number = number.trim_end_matches('0').trim_end_matches('.').into();
    }
    format!("{number} {name}")
}

pub fn count(copies: usize) -> String {
    if copies == 1 {
        "1 copy".into()
    } else {
        format!("{copies} copies")
    }
}

/// The measured sum, "more than" it when a size is partial, and how many have none.
fn sum(copies: &[&WorkCopy]) -> (Option<String>, usize) {
    let measured: Vec<u64> = copies.iter().filter_map(|c| c.bytes).collect();
    let missing = copies.len() - measured.len();
    let text = (!measured.is_empty()).then(|| {
        let more = copies.iter().any(|c| c.at_least && c.bytes.is_some());
        let more = if more { "more than " } else { "" };
        format!("{more}{}", size(measured.iter().sum()))
    });
    (text, missing)
}

/// "61 GB in 23 copies".
pub fn total(copies: &[&WorkCopy]) -> String {
    let (sum, missing) = sum(copies);
    let Some(mut sum) = sum else {
        return format!("{}, not measured yet", count(copies.len()));
    };
    if let Some(rest) = sum.strip_prefix("more than ") {
        sum = format!("More than {rest}");
    }
    let mut text = format!("{sum} in {}", count(copies.len()));
    if missing > 0 {
        text += &format!(", {missing} not measured");
    }
    text
}

/// "Free 38 GB".
pub fn free_label(chosen: &[&WorkCopy]) -> String {
    match sum(chosen) {
        (None, _) => format!("Free {}", count(chosen.len())),
        (Some(sum), 0) => format!("Free {sum}"),
        (Some(sum), missing) => format!("Free {sum} and {missing} not measured"),
    }
}

pub fn finishing(chosen: &[&WorkCopy]) -> Option<String> {
    match chosen.iter().filter(|c| c.finishes_agent).count() {
        0 => None,
        1 => Some("1 agent will be finished".into()),
        n => Some(format!("{n} agents will be finished")),
    }
}

fn folder(path: &str) -> &str {
    path.trim_end_matches('/').rsplit('/').next().unwrap_or("")
}

fn on_host(label: String, host: &str) -> String {
    let label = if host == LOCAL_HOST {
        label
    } else {
        format!("{label} \u{b7} on {host}")
    };
    visible(&label)
}

pub fn label(copy: &WorkCopy) -> String {
    let text = if copy.kind == CopyKind::Scratch || copy.project.is_empty() {
        let name = copy.session_name.as_deref().filter(|n| !n.is_empty());
        format!(
            "{} \u{b7} scratch folder",
            name.unwrap_or_else(|| folder(&copy.path))
        )
    } else {
        let branch = copy.branch.as_deref().unwrap_or_else(|| folder(&copy.path));
        format!("{} \u{b7} {branch}", folder(&copy.project))
    };
    on_host(text, &copy.host)
}

pub fn removed_label(copy: &RemovedCopy) -> String {
    let branch = copy.branch.as_deref().unwrap_or_else(|| folder(&copy.path));
    on_host(
        format!("{} \u{b7} {branch}", folder(&copy.project)),
        &copy.host,
    )
}

/// Why a copy is kept.
pub fn reason_words(reason: &Reason) -> String {
    use ReasonKind::*;
    let n = reason.count.unwrap_or(0);
    let many = |one: &str, more: &str| {
        if n == 1 {
            format!("1 {one}")
        } else {
            format!("{n} {more}")
        }
    };
    match reason.kind {
        // With a count it is not one of Switchyard's agents but a program that stands in the folder.
        Agent if reason.count.is_none() => "an agent is working here".into(),
        Agent => "a program is working in this folder".into(),
        Changed => many("file changed", "files changed"),
        Untracked => many("new file", "new files"),
        Ignored => {
            let mut text = many("file git ignores", "files git ignores");
            if !reason.names.is_empty() {
                let names: Vec<String> = reason.names.iter().map(|n| visible(n)).collect();
                text += &format!(": {}", names.join(", "));
            }
            text
        }
        Commits => many("commit only here", "commits only here"),
        NoBranch => "commits on no branch".into(),
        InProgress => {
            let what = reason.names.first().map(String::as_str);
            format!("a {} is not finished", visible(what.unwrap_or("rebase")))
        }
        Locked => "locked by you".into(),
        Submodules => "has submodules".into(),
        Scratch => "everything here exists only here".into(),
        Unreadable => "could not be checked".into(),
    }
}

fn merged_words(copy: &WorkCopy, now: DateTime<Utc>) -> String {
    match copy.merged {
        MergedState::Merged => {
            let day = |at: DateTime<Utc>| at.with_timezone(&Local).date_naive();
            match copy.merged_at.map(|at| (day(now) - day(at)).num_days()) {
                None => "merged".into(),
                Some(..=0) => "merged today".into(),
                Some(1) => "merged yesterday".into(),
                Some(days) => format!("merged {days} days ago"),
            }
        }
        MergedState::Empty => "no commits of its own".into(),
        MergedState::NotMerged => "not merged".into(),
        MergedState::Unknown => "not known to be merged".into(),
    }
}

/// The line under a row: how far the branch is, and why the copy is kept or can go.
pub fn summary(copy: &WorkCopy, now: DateTime<Utc>) -> String {
    let mut parts = vec![];
    if copy.kind != CopyKind::Scratch {
        parts.push(merged_words(copy, now));
    }
    if copy.removable {
        parts.push("nothing unsaved".into());
        if copy.finishes_agent {
            parts.push("its agent will be finished".into());
        }
    } else if !copy.only_here.is_empty() {
        parts.extend(copy.only_here.iter().map(reason_words));
    } else if matches!(copy.merged, MergedState::Merged | MergedState::Empty) {
        parts.push("its agent has not finished".into());
    } else {
        return "not known to be merged".into();
    }
    parts.join(" \u{b7} ")
}

pub fn size_text(copy: &WorkCopy) -> String {
    match copy.bytes {
        None => "not measured".into(),
        Some(bytes) if copy.at_least => format!("more than {}", size(bytes)),
        Some(bytes) => size(bytes),
    }
}

/// The name of an ignored path as `copies.build_names` takes it; None when it cannot be sent as one
/// (a name Core cut at 200).
pub fn build_name(path: &str) -> Option<String> {
    let name = folder(path);
    (!name.is_empty() && path.chars().count() < 200).then(|| name.to_string())
}
