//! `logs.*`: a reader for big logs (docs/api.md, "Logs"). The file is read on its own computer
//! (`switchyard_runner`, `logs.rs`); Core keeps which logs are open, asks how far each is and
//! tells the apps. Nothing of a log is written or logged by Core.

use super::*;
use base64::Engine as _;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::time::{Duration, Instant};
use switchyard_proto::{
    error_code, HostStatus, LogFile, LogFilter, LogGiven, LogLines, LogNow, LogPlace, LogRef,
    LogsAt, LogsFilter, LogsGet, LogsGive, LogsLines, LogsOpen, LOCAL_HOST,
};
use switchyard_runner::logs::{PartRead, Written};
use switchyard_runner::ops::{Op, NEEDS_UPDATE};
use switchyard_workspace::logread::{asks_nothing, Logs, Refusal, Selection, NOT_OPEN, OPEN};

/// How often an open log is asked how far it is: the events come at most twice a second.
const POLL: Duration = Duration::from_millis(500);
/// How long another computer has to answer: whoever looks at its log is waiting.
const ANSWERS: Duration = Duration::from_secs(12);
/// How long a log that is opened again is waited for, before it is answered as it is.
const AGAIN: Duration = Duration::from_secs(1);

#[derive(Clone)]
struct Open {
    host: String,
    path: String,
    /// The highest generation of the file that was heard of.
    generation: u64,
    /// One at a time opens it again.
    reopening: Arc<tokio::sync::Mutex<()>>,
    used: Instant,
    /// The filter as it was asked, for a Runner that has forgotten the log.
    filter: Option<(String, LogsFilter)>,
    /// What the apps heard last.
    file: Option<LogFile>,
    found: Option<LogFilter>,
}

#[derive(Default)]
pub(super) struct State {
    /// The logs that are open on this computer.
    pub(super) reader: Arc<Logs>,
    open: Mutex<HashMap<String, Open>>,
}

pub(super) fn clear_cache(data_dir: &Path) {
    Logs::clear_cache(&data_dir.join("log-cache"));
}

fn refusal(refusal: Refusal) -> RpcError {
    match refusal {
        Refusal::Missing(why) => rpc(error_code::NOT_FOUND, why),
        Refusal::Refused(why) => invalid(why),
        Refusal::Replaced => rpc(
            error_code::LOG_REPLACED,
            "the file was replaced and read anew: ask for its lines again",
        ),
    }
}

fn old(host: &str) -> RpcError {
    conflict(format!(
        "Update Switchyard on {host}: it cannot read logs for this one."
    ))
}

fn away(host: &str) -> RpcError {
    rpc(
        error_code::CONNECTOR_UNREACHABLE,
        format!("{host} is not connected."),
    )
}

impl Engine {
    /// The computer of the log, when it can be asked.
    fn log_host(&self, host: &str) -> Result<Workspace, RpcError> {
        if host != LOCAL_HOST {
            let status = self
                .links()
                .and_then(|l| l.hosts().into_iter().find(|h| h.name == host))
                .map(|h| h.status);
            match status {
                Some(HostStatus::Connected) => {}
                Some(HostStatus::NeedsUpdate) => return Err(old(host)),
                Some(_) => return Err(away(host)),
                None => return Err(not_found("host")),
            }
        }
        self.workspace(host)
    }

    /// One operation on the computer of a log.
    async fn log_op<T: DeserializeOwned>(
        &self,
        host: &str,
        op: Op,
    ) -> Result<Result<T, Refusal>, RpcError> {
        let workspace = self.log_host(host)?;
        let asked = workspace.log(op);
        let answer = match host {
            LOCAL_HOST => asked.await,
            _ => tokio::time::timeout(ANSWERS, asked).await.map_err(|_| {
                rpc(
                    error_code::CONNECTOR_UNREACHABLE,
                    format!("{host} did not answer."),
                )
            })?,
        };
        answer.map_err(|e| {
            if e.0 == NEEDS_UPDATE {
                old(host)
            } else if host == LOCAL_HOST {
                internal(e)
            } else {
                rpc(error_code::CONNECTOR_UNREACHABLE, e.0)
            }
        })
    }

    fn log_entry(&self, id: &str) -> Result<Open, RpcError> {
        let open = self.logs.open.lock().unwrap();
        let entry = open.get(id);
        entry
            .cloned()
            .ok_or_else(|| rpc(error_code::NOT_FOUND, NOT_OPEN))
    }

    /// The owner looks at it: of the four that are open it is closed last. Its computer counts
    /// the same calls, so both close the same one.
    fn looked_at_log(&self, id: &str) {
        if let Some(entry) = self.logs.open.lock().unwrap().get_mut(id) {
            entry.used = Instant::now();
        }
    }

    /// An operation on an open log. A Runner that was started again is told to open it again.
    async fn on_log<T: DeserializeOwned>(
        &self,
        id: &str,
        op: impl Fn() -> Op,
    ) -> Result<T, RpcError> {
        let entry = self.log_entry(id)?;
        match self.log_op(&entry.host, op()).await? {
            Err(Refusal::Missing(why)) if why == NOT_OPEN => {
                self.reopen_log(id, &entry).await?;
                self.log_op(&entry.host, op()).await?.map_err(refusal)
            }
            answer => answer.map_err(refusal),
        }
    }

    fn saw_generation(&self, id: &str, generation: u64) {
        if let Some(entry) = self.logs.open.lock().unwrap().get_mut(id) {
            entry.generation = entry.generation.max(generation);
        }
    }

    async fn reopen_log(&self, id: &str, entry: &Open) -> Result<(), RpcError> {
        let _one = entry.reopening.lock().await;
        let status = || Op::LogStatus {
            id: id.into(),
            filter_id: None,
        };
        // Another caller may have opened it while this one waited.
        match self.log_op::<LogNow>(&entry.host, status()).await? {
            Err(Refusal::Missing(why)) if why == NOT_OPEN => {}
            answer => return answer.map(|_| ()).map_err(refusal),
        }
        // The file may have changed meanwhile: it counts as read anew.
        let known = self.log_entry(id)?.generation;
        let open = Op::LogOpen {
            id: id.into(),
            path: entry.path.clone(),
            generation: known + 1,
        };
        self.log_op::<LogFile>(&entry.host, open)
            .await?
            .map_err(refusal)?;
        self.saw_generation(id, known + 1);
        // A small file is read before it is answered; a big one is answered as it is read.
        let read = async {
            while let Ok(Ok(now)) = self.log_op::<LogNow>(&entry.host, status()).await {
                if now.file.state != switchyard_proto::LogState::Reading {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let _ = tokio::time::timeout(AGAIN, read).await;
        if let Some((filter_id, ask)) = &entry.filter {
            let filter = Op::LogFilter {
                filter_id: filter_id.clone(),
                ask: ask.clone(),
            };
            // A file that cannot be read now refuses it; its state says why.
            let _ = self.log_op::<LogFilter>(&entry.host, filter).await?;
        }
        Ok(())
    }

    /// Asks how far the log is and tells the apps what is new, until it is closed.
    async fn follow_log(&self, id: String) {
        loop {
            tokio::time::sleep(POLL).await;
            let Some(entry) = self.logs.open.lock().unwrap().get(&id).cloned() else {
                return;
            };
            let filter_id = entry.filter.as_ref().map(|f| f.0.clone());
            let status = Op::LogStatus {
                id: id.clone(),
                filter_id,
            };
            let now = match self.log_op::<LogNow>(&entry.host, status).await {
                Ok(Ok(now)) => now,
                Ok(Err(Refusal::Missing(_))) => {
                    let _ = self.reopen_log(&id, &entry).await;
                    continue;
                }
                // The host is away for now.
                _ => continue,
            };
            let mut file = now.file;
            file.host = (entry.host != LOCAL_HOST).then(|| entry.host.clone());
            let mut events = Vec::new();
            self.saw_generation(&id, file.generation);
            if let Some(known) = self.logs.open.lock().unwrap().get_mut(&id) {
                if known.file.as_ref() != Some(&file) {
                    known.file = Some(file.clone());
                    events.push(Event::LogChanged {
                        file: Box::new(file),
                    });
                }
                // Not the answer of a filter that was replaced while this one was asked for.
                let asked = known.filter.as_ref().map(|f| f.0.as_str());
                if let Some(filter) = now.filter {
                    if asked == Some(filter.filter_id.as_str())
                        && known.found.as_ref() != Some(&filter)
                    {
                        known.found = Some(filter.clone());
                        events.push(Event::LogFilterChanged {
                            id: id.clone(),
                            filter: Box::new(filter),
                        });
                    }
                }
            }
            for event in events {
                self.bus.publish(&event);
            }
        }
    }

    /// Tells its computer, without making the caller wait for one that does not answer.
    fn close_log(&self, id: String, host: String) {
        let engine = self.arc();
        tokio::spawn(async move {
            // A computer that is away forgets it with its next start, or when more are opened.
            let _ = engine.log_op::<Value>(&host, Op::LogClose { id }).await;
        });
    }

    pub(super) async fn logs_open(&self, p: LogsOpen) -> ApiResult {
        let host = p.host.unwrap_or_else(|| LOCAL_HOST.into());
        let id = uuid::Uuid::new_v4().to_string();
        let open = Op::LogOpen {
            id: id.clone(),
            path: p.path.clone(),
            generation: 1,
        };
        let mut file: LogFile = self.log_op(&host, open).await?.map_err(refusal)?;
        file.host = (host != LOCAL_HOST).then(|| host.clone());
        let closed: Vec<(String, Open)> = {
            let mut open = self.logs.open.lock().unwrap();
            let mut closed = Vec::new();
            while open.len() >= OPEN {
                let oldest = open
                    .iter()
                    .min_by_key(|(_, entry)| entry.used)
                    .map(|(id, _)| id.clone());
                let Some(oldest) = oldest.and_then(|id| open.remove_entry(&id)) else {
                    break;
                };
                closed.push(oldest);
            }
            open.insert(
                id.clone(),
                Open {
                    host,
                    path: p.path,
                    generation: file.generation,
                    reopening: Default::default(),
                    used: Instant::now(),
                    filter: None,
                    file: Some(file.clone()),
                    found: None,
                },
            );
            closed
        };
        for (id, entry) in closed {
            self.close_log(id, entry.host);
        }
        let engine = self.arc();
        tokio::spawn(async move { engine.follow_log(id).await });
        to_value(&file)
    }

    pub(super) async fn logs_get(&self, p: LogsGet) -> ApiResult {
        let host = self.log_entry(&p.id)?.host;
        let mut now: LogNow = self
            .on_log(&p.id, || Op::LogStatus {
                id: p.id.clone(),
                filter_id: p.filter_id.clone(),
            })
            .await?;
        now.file.host = (host != LOCAL_HOST).then_some(host);
        self.saw_generation(&p.id, now.file.generation);
        to_value(&now)
    }

    pub(super) async fn logs_lines(&self, p: LogsLines) -> ApiResult {
        self.looked_at_log(&p.id);
        let lines: LogLines = self
            .on_log(&p.id, || Op::LogLines { ask: p.clone() })
            .await?;
        self.saw_generation(&p.id, lines.generation);
        to_value(&lines)
    }

    pub(super) async fn logs_filter(&self, p: LogsFilter) -> ApiResult {
        self.looked_at_log(&p.id);
        let filter_id = uuid::Uuid::new_v4().to_string();
        let found: LogFilter = self
            .on_log(&p.id, || Op::LogFilter {
                filter_id: filter_id.clone(),
                ask: p.clone(),
            })
            .await?;
        if let Some(entry) = self.logs.open.lock().unwrap().get_mut(&p.id) {
            // A filter of nothing only ends the one before: there is nothing to follow.
            entry.filter = (!asks_nothing(&p)).then_some((filter_id, p));
            entry.found = Some(found.clone());
        }
        to_value(&found)
    }

    pub(super) async fn logs_at(&self, p: LogsAt) -> ApiResult {
        self.looked_at_log(&p.id);
        let place: LogPlace = self.on_log(&p.id, || Op::LogAt { ask: p.clone() }).await?;
        to_value(&place)
    }

    pub(super) async fn logs_close(&self, p: LogRef) -> ApiResult {
        let entry = self.logs.open.lock().unwrap().remove(&p.id);
        if let Some(entry) = entry {
            self.close_log(p.id, entry.host);
        }
        Ok(json!({}))
    }

    pub(super) async fn logs_give(&self, p: LogsGive) -> ApiResult {
        self.looked_at_log(&p.id);
        let entry = self.log_entry(&p.id)?;
        // A log that its computer has forgotten is opened again first.
        let _: LogNow = self
            .on_log(&p.id, || Op::LogStatus {
                id: p.id.clone(),
                filter_id: None,
            })
            .await?;
        let selection = Selection {
            from_line: p.from_line,
            to_line: p.to_line,
            filter_id: p.filter_id.clone(),
            generation: p.generation,
        };
        let name = given_name(&entry.path, &selection);
        let (file, cut, steps) = self
            .attach_made(&p.session_id, &name, |session, agent, name| async move {
                if session.host == entry.host {
                    let give = Op::LogGive {
                        id: p.id.clone(),
                        selection,
                        folder: session.path,
                        name,
                    };
                    let written: Written =
                        self.log_op(&entry.host, give).await?.map_err(refusal)?;
                    return Ok((written.bytes, written.cut));
                }
                // From one computer to another, through Core.
                let (mut cursor, mut bytes) = (None, 0u64);
                loop {
                    let ask = Op::LogPart {
                        id: p.id.clone(),
                        selection: selection.clone(),
                        cursor,
                    };
                    let part: PartRead = self.log_op(&entry.host, ask).await?.map_err(refusal)?;
                    let length = base64::engine::general_purpose::STANDARD
                        .decode(&part.data)
                        .map_err(internal)?
                        .len() as u64;
                    let last = part.next.is_none();
                    agent
                        .put_attachment(&session.path, &name, bytes, part.data, last)
                        .await
                        .map_err(|e| conflict(e.0))?;
                    bytes += length;
                    match part.next {
                        Some(next) => cursor = Some(next),
                        None => return Ok((bytes, part.cut)),
                    }
                }
            })
            .await?;
        to_value(&LogGiven { file, cut, steps })
    }
}

/// What the given file is called: after the log, and after what of it was taken.
fn given_name(path: &str, selection: &Selection) -> String {
    let name = Path::new(path).file_name().unwrap_or_default();
    let name = name.to_string_lossy();
    let name = name.strip_suffix(".gz").unwrap_or(&name);
    let (stem, extension) = match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => (stem, extension),
        _ => (name, "log"),
    };
    let what = match (selection.from_line, selection.to_line) {
        (Some(from), Some(to)) => format!("lines-{from}-{to}"),
        (Some(from), None) => format!("lines-from-{from}"),
        (None, Some(to)) => format!("lines-to-{to}"),
        (None, None) if selection.filter_id.is_some() => "filtered".into(),
        (None, None) => "lines".into(),
    };
    format!("{stem}-{what}.{extension}")
}
