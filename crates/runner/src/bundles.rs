//! Log bundles on the computer of the agent. An unpacking takes longer than an operation may: it
//! runs on a thread of its own, and Core asks how far it is. The unpacking itself and its rules
//! are in `switchyard_workspace::bundle`.

use crate::ops::{Op, OpError, OpResult, Workspace};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use switchyard_proto::bundle::{Bundle, BundleState};
use switchyard_workspace::bundle::{self, Control, Limits};

/// Where the parts of an archive from another computer are put together.
const INCOMING: &str = "incoming";

struct Job {
    bundle: Mutex<Bundle>,
    cancel: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
    /// When Core was first told how it ended.
    told: Mutex<Option<Instant>>,
}

/// How long a job stays after its end was told, for an answer that was lost.
const KEEP: Duration = Duration::from_secs(600);

/// By the agent's folder and the bundle's id.
type Jobs = HashMap<(String, String), Arc<Job>>;

static JOBS: LazyLock<Mutex<Jobs>> = LazyLock::new(Mutex::default);

fn incoming(folder: &str, id: &str) -> PathBuf {
    Path::new(folder)
        .join(".switchyard")
        .join(INCOMING)
        .join(id)
}

fn drop_incoming(folder: &str, id: &str) -> OpResult<()> {
    crate::attachments::remove_in(folder, INCOMING, &[id.to_string()])
}

fn unpack(folder: String, id: String, source: Option<String>, name: String) -> OpResult<Value> {
    let uploaded = source.is_none();
    let source = source.map_or_else(|| incoming(&folder, &id), PathBuf::from);
    let reserved = bundle::reserve(&folder, &source, &name);
    // What was uploaded is held open from here on, or was refused.
    if uploaded {
        drop_incoming(&folder, &id)?;
    }
    let reserved = match reserved {
        Ok(reserved) => reserved,
        Err(reason) => return Ok(json!({ "refused": reason })),
    };
    let first = reserved.bundle(&id);
    let job = Arc::new(Job {
        bundle: Mutex::new(first.clone()),
        cancel: AtomicBool::new(false),
        thread: Mutex::new(None),
        told: Mutex::new(None),
    });
    reserved.mark(&id).map_err(OpError)?;
    JOBS.lock()
        .unwrap()
        .insert((folder, id.clone()), job.clone());
    let theirs = job.clone();
    let thread = std::thread::Builder::new()
        .name("bundle".into())
        .spawn(move || {
            let report = |b: &Bundle| *theirs.bundle.lock().unwrap() = b.clone();
            let control = Control {
                cancel: &theirs.cancel,
                report: &report,
            };
            bundle::run(reserved, &id, Limits::default(), control);
        })?;
    *job.thread.lock().unwrap() = Some(thread);
    Ok(json!({ "bundle": first }))
}

/// Cancels the unpacking, waits for it to end, and removes what the bundle has at `path`, which
/// is relative to the agent's folder.
fn remove(folder: &str, id: &str, path: Option<&str>) -> OpResult<()> {
    let job = JOBS
        .lock()
        .unwrap()
        .remove(&(folder.to_string(), id.to_string()));
    let mut made = None;
    if let Some(job) = job {
        job.cancel.store(true, Ordering::SeqCst);
        if let Some(thread) = job.thread.lock().unwrap().take() {
            let _ = thread.join();
        }
        let ended = job.bundle.lock().unwrap().clone();
        // One that failed left nothing, and its name may be another's by now.
        made = Some(match ended.state {
            BundleState::Failed | BundleState::Cancelled => String::new(),
            _ => ended.path,
        });
    }
    drop_incoming(folder, id)?;
    bundle::remove_unfinished(folder, id).map_err(OpError)?;
    // What the unpacking ended with counts: the archive may have been given as it is meanwhile.
    let made = made.or_else(|| path.map(str::to_string));
    match made {
        Some(path) if !path.is_empty() => bundle::remove(folder, &path).map_err(OpError),
        _ => Ok(()),
    }
}

/// Forgets the jobs whose end was told this long ago. What was never told stays.
fn forget(after: Duration) {
    JOBS.lock().unwrap().retain(|_, job| {
        !job.told
            .lock()
            .unwrap()
            .is_some_and(|t| t.elapsed() >= after)
    });
}

pub(crate) fn run(op: Op) -> OpResult<Value> {
    Ok(match op {
        Op::PutBundlePart {
            folder,
            id,
            offset,
            data,
            last,
        } => {
            crate::attachments::put_in(&folder, INCOMING, &id, offset, &data, last)?;
            json!({})
        }
        Op::UnpackBundle {
            folder,
            id,
            source,
            name,
        } => {
            forget(KEEP);
            unpack(folder, id, source, name)?
        }
        Op::Bundles { folder, ids } => {
            let jobs = JOBS.lock().unwrap();
            let found: Vec<Option<Bundle>> = ids
                .into_iter()
                .map(|id| {
                    let job = jobs.get(&(folder.clone(), id))?;
                    let bundle = job.bundle.lock().unwrap().clone();
                    if !matches!(bundle.state, BundleState::Unpacking | BundleState::Counting) {
                        job.told.lock().unwrap().get_or_insert_with(Instant::now);
                    }
                    Some(bundle)
                })
                .collect();
            json!(found)
        }
        Op::BundleFolders { folder } => json!(bundle::folders(&folder)),
        Op::RemoveBundle { folder, id, path } => {
            remove(&folder, &id, path.as_deref())?;
            json!({})
        }
        _ => return Err(OpError("not an operation on bundles".into())),
    })
}

impl Workspace {
    pub async fn put_bundle_part(
        &self,
        folder: &str,
        id: &str,
        offset: u64,
        data: String,
        last: bool,
    ) -> OpResult<()> {
        self.typed::<Value>(Op::PutBundlePart {
            folder: folder.into(),
            id: id.into(),
            offset,
            data,
            last,
        })
        .await
        .map(|_| ())
    }

    /// The bundle as it begins, or why the archive is refused.
    pub async fn unpack_bundle(
        &self,
        folder: &str,
        id: &str,
        source: Option<String>,
        name: &str,
    ) -> OpResult<Result<Bundle, String>> {
        #[derive(serde::Deserialize)]
        #[serde(rename_all = "snake_case")]
        enum Answer {
            Bundle(Box<Bundle>),
            Refused(String),
        }
        let op = Op::UnpackBundle {
            folder: folder.into(),
            id: id.into(),
            source,
            name: name.into(),
        };
        Ok(match self.typed(op).await? {
            Answer::Bundle(bundle) => Ok(*bundle),
            Answer::Refused(reason) => Err(reason),
        })
    }

    /// `None` for one whose unpacking this Runner knows nothing of.
    pub async fn bundle(&self, folder: &str, id: &str) -> OpResult<Option<Bundle>> {
        let op = Op::Bundles {
            folder: folder.into(),
            ids: vec![id.into()],
        };
        let found: Vec<Option<Bundle>> = self.typed(op).await?;
        Ok(found.into_iter().next().flatten())
    }

    /// The folders of bundles of an agent: name, files and bytes of each.
    pub async fn bundle_folders(&self, folder: &str) -> OpResult<Vec<(String, u64, u64)>> {
        self.typed(Op::BundleFolders {
            folder: folder.into(),
        })
        .await
    }

    pub async fn remove_bundle(
        &self,
        folder: &str,
        id: &str,
        path: Option<String>,
    ) -> OpResult<()> {
        let op = Op::RemoveBundle {
            folder: folder.into(),
            id: id.into(),
            path,
        };
        self.typed::<Value>(op).await.map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_job_that_ended_and_was_told_is_forgotten() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().to_str().unwrap().to_string();
        let source = dir.path().join("a.log");
        std::fs::write(&source, "x").unwrap();
        let source = source.to_str().unwrap().to_string();
        unpack(folder.clone(), "j1".into(), Some(source), "a.log".into()).unwrap();
        let ask = || {
            let op = Op::Bundles {
                folder: folder.clone(),
                ids: vec!["j1".into()],
            };
            run(op).unwrap()
        };
        // Not before its end was told: a Core that was away still asks.
        std::thread::sleep(std::time::Duration::from_millis(300));
        forget(std::time::Duration::ZERO);
        assert_eq!(ask()[0]["state"], "ready");
        forget(std::time::Duration::from_secs(600));
        assert_eq!(ask()[0]["state"], "ready");
        forget(std::time::Duration::ZERO);
        assert!(ask()[0].is_null());
        assert!(dir.path().join(".switchyard/bundles/a.log/a.log").is_file());
    }
}
