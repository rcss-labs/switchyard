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
use switchyard_proto::bundle::Bundle;
use switchyard_workspace::bundle::{self, Control, Limits};

/// Where the parts of an archive from another computer are put together.
const INCOMING: &str = "incoming";

struct Job {
    bundle: Mutex<Bundle>,
    cancel: AtomicBool,
    thread: Mutex<Option<JoinHandle<()>>>,
}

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
    });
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
        made = Some(job.bundle.lock().unwrap().path.clone());
    }
    drop_incoming(folder, id)?;
    // What the unpacking ended with counts: the archive may have been given as it is meanwhile.
    let made = made.or_else(|| path.map(str::to_string));
    match made {
        Some(path) if !path.is_empty() => bundle::remove(folder, &path).map_err(OpError),
        _ => {
            bundle::tidy(folder);
            Ok(())
        }
    }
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
        } => unpack(folder, id, source, name)?,
        Op::Bundles { folder, ids } => {
            let jobs = JOBS.lock().unwrap();
            let found: Vec<Option<Bundle>> = ids
                .into_iter()
                .map(|id| {
                    let job = jobs.get(&(folder.clone(), id))?;
                    Some(job.bundle.lock().unwrap().clone())
                })
                .collect();
            json!(found)
        }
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
