//! The reader for big logs on the computer the file is on. The reading itself and its rules are
//! in `switchyard_workspace::logread`; a refusal of it is the answer of the operation.

use crate::attachments;
use crate::ops::{Op, OpError, OpResult};
use base64::Engine as _;
use serde_json::{json, Value};
use std::path::Path;
use switchyard_workspace::logread::{Cursor, Logs, Refusal, Selection};

/// A part, so that its line of the link stays below 1 MiB.
const PART: usize = 512 * 1024;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct PartRead {
    /// Base64.
    pub data: String,
    pub next: Option<Cursor>,
    pub cut: bool,
}

/// What was written into an agent's folder.
#[derive(serde::Serialize, serde::Deserialize)]
pub struct Written {
    pub bytes: u64,
    pub cut: bool,
}

/// Writes the selection among the attachments of `folder`, under `name`.
fn give(
    logs: &Logs,
    id: &str,
    selection: &Selection,
    folder: &str,
    name: &str,
) -> OpResult<Result<Written, Refusal>> {
    let (mut cursor, mut bytes) = (None, 0u64);
    loop {
        let part = match logs.part(id, selection, cursor, PART) {
            Ok(part) => part,
            Err(refusal) => return Ok(Err(refusal)),
        };
        let data = base64::engine::general_purpose::STANDARD.encode(&part.data);
        attachments::put(folder, name, bytes, &data, part.next.is_none())?;
        bytes += part.data.len() as u64;
        match part.next {
            Some(next) => cursor = Some(next),
            None => {
                return Ok(Ok(Written {
                    bytes,
                    cut: part.cut,
                }))
            }
        }
    }
}

pub(crate) fn run(logs: &Logs, cache: &Path, op: Op) -> OpResult<Value> {
    Ok(match op {
        Op::LogOpen {
            id,
            path,
            generation,
        } => json!(logs.open_at(&id, &path, cache, generation)),
        Op::LogStatus { id, filter_id } => json!(logs.now(&id, filter_id.as_deref())),
        Op::LogLines { ask } => json!(logs.lines(&ask)),
        Op::LogFilter { filter_id, ask } => json!(logs.filter(&filter_id, &ask)),
        Op::LogAt { ask } => json!(logs.at(&ask)),
        Op::LogPart {
            id,
            selection,
            cursor,
        } => json!(logs
            .part(&id, &selection, cursor, PART)
            .map(|part| PartRead {
                data: base64::engine::general_purpose::STANDARD.encode(&part.data),
                next: part.next,
                cut: part.cut,
            })),
        Op::LogGive {
            id,
            selection,
            folder,
            name,
        } => json!(give(logs, &id, &selection, &folder, &name)?),
        Op::LogClose { id } => {
            logs.close(&id);
            json!({})
        }
        _ => return Err(OpError("not an operation on a log".into())),
    })
}
