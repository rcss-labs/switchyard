//! docs/api.md, "Copies", in the fake Core. Freeing only starts the job: a test moves it on.

use super::{FakeCore, FakeData};
use crate::testing::fake_core::Outcome;
use chrono::{Duration, Utc};
use serde_json::{json, Value};
use switchyard_proto::*;

#[derive(Debug, Default)]
pub struct FakeCopies {
    pub copies: Copies,
    /// `copies.restore` is refused with these words.
    pub refuse_restore: Option<String>,
    /// For pictures: `copies.stop` ends the job with one removed and one kept, and measuring again
    /// finds a new file in the second copy.
    pub stop_finishes: bool,
}

/// Invented old copies: some can go, some are kept, one was removed.
pub fn enable_copies(data: &mut FakeData) {
    let now = Utc::now();
    let ago = |days: i64| now - Duration::days(days);
    const GB: u64 = 1_000_000_000;
    let (infra, shop) = (
        "/home/dev/IdeaProjects/infra",
        "/home/dev/IdeaProjects/shop-api",
    );
    let root = "/home/dev/switchyard/worktrees";
    let copy = |id: &str, project: &str, branch: &str, gigabytes: u64| {
        let name = project.rsplit('/').next().unwrap_or_default();
        WorkCopy {
            id: id.into(),
            host: LOCAL_HOST.into(),
            project: project.into(),
            path: format!("{root}/{name}/{branch}"),
            branch: Some(branch.into()),
            kind: CopyKind::Worktree,
            session_id: None,
            session_name: None,
            bytes: (gigabytes > 0).then_some(gigabytes * GB),
            at_least: false,
            measured_at: Some(now - Duration::hours(3)),
            merged: MergedState::Merged,
            merged_at: Some(ago(9)),
            only_here: vec![],
            removable: true,
            finishes_agent: false,
        }
    };
    let reason = |kind, count, names: &[&str]| Reason {
        kind,
        count,
        names: names.iter().map(|n| n.to_string()).collect(),
    };
    let keep = |mut c: WorkCopy, only_here: Vec<Reason>| {
        c.only_here = only_here;
        c.removable = false;
        c
    };
    let a = copy("a", infra, "DO-4501-eks-addons", 14);
    let mut b = copy("b", shop, "fix-uploads", 12);
    (b.merged_at, b.finishes_agent) = (Some(ago(2)), true);
    let mut c = copy("c", infra, "DO-4631-documentdb", 11);
    (c.merged, c.merged_at) = (MergedState::NotMerged, None);
    let c = keep(c, vec![reason(ReasonKind::Commits, Some(2), &[])]);
    let d = keep(
        copy("d", shop, "PAY-311-refunds", 9),
        vec![
            reason(ReasonKind::Ignored, Some(2), &[".env", ".idea/"]),
            reason(ReasonKind::Untracked, Some(2), &["notes.md", "try.sh"]),
        ],
    );
    let mut e = copy("e", infra, "old-lint-rules", 7);
    (e.merged_at, e.at_least) = (Some(ago(31)), true);
    let mut f = copy("f", shop, "spike-cache", 5);
    (f.merged, f.merged_at) = (MergedState::Empty, None);
    let mut g = copy("g", infra, "DO-4788-share-subnets", 0);
    (g.merged, g.merged_at, g.removable) = (MergedState::Unknown, None, false);
    let mut h = keep(
        copy("h", "", "s12", 0),
        vec![reason(ReasonKind::Scratch, None, &[])],
    );
    h.path = "/home/dev/switchyard/scratch/s12".into();
    (h.branch, h.kind, h.bytes) = (None, CopyKind::Scratch, Some(GB / 4));
    (h.merged, h.merged_at) = (MergedState::Unknown, None);
    h.session_name = Some("Scratch sketch of the retry".into());
    let mut list = vec![a, b, c, d, e, f, g, h];
    // Agents of the sample that are on a row.
    // The last agent keeps out of this: its copy is the removed one.
    let others = data.sessions.len().saturating_sub(1);
    for (row, session) in [0, 1, 2, 6].into_iter().zip(&data.sessions[..others]) {
        list[row].session_id = Some(session.id.clone());
    }
    let mut copies = Copies {
        state: CopiesState::Ready,
        copies: Some(list),
        removed: vec![RemovedCopy {
            id: "r".into(),
            host: LOCAL_HOST.into(),
            project: infra.into(),
            path: format!("{root}/infra/DO-4420-rotate-keys"),
            branch: Some("DO-4420-rotate-keys".into()),
            head: "4f1c9e2".into(),
            bytes: Some(6 * GB),
            removed_at: ago(1),
            session_id: None,
            not_known: false,
        }],
        not_listed: vec!["studio: update Switchyard there".into()],
        build_names: Some(Default::default()),
        ..Default::default()
    };
    // The last agent's copy is the removed one.
    if let Some(session) = data.sessions.last_mut() {
        session.copy_removed_at = Some(ago(1));
        session.path = copies.removed[0].path.clone();
        copies.removed[0].session_id = Some(session.id.clone());
    }
    totals(&mut copies);
    data.copies = Some(FakeCopies {
        copies,
        ..Default::default()
    });
}

fn totals(copies: &mut Copies) {
    let list = copies.copies.iter().flatten();
    copies.count = list.clone().count() as u32;
    copies.bytes = list.clone().filter_map(|c| c.bytes).sum();
    let removable = list.filter(|c| c.removable);
    copies.removable_count = removable.clone().count() as u32;
    copies.removable_bytes = removable.filter_map(|c| c.bytes).sum();
}

pub(crate) fn dispatch(
    data: &mut FakeData,
    name: &str,
    params: &Value,
    _events: &mut Vec<Event>,
) -> Outcome {
    let Some(fake) = &mut data.copies else {
        return Err((error_code::METHOD_NOT_FOUND, "method not found".into()));
    };
    let strings = |key: &str| -> Vec<String> {
        let all = params.get(key).and_then(Value::as_array);
        all.into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    };
    let text = |key: &str| params.get(key).and_then(Value::as_str).unwrap_or_default();
    let copies = &mut fake.copies;
    let conflict = |words: &str| Err((error_code::CONFLICT, words.to_string()));
    match name {
        method::COPIES_FREE => {
            if copies.job.as_ref().is_some_and(|j| j.current.is_some()) {
                return conflict("copies are being freed already");
            }
            let ids = strings("ids");
            copies.job = Some(FreeJob {
                total: ids.len() as u32,
                current: ids.first().cloned(),
                ..Default::default()
            });
        }
        method::COPIES_STOP => {
            if let Some(job) = &mut copies.job {
                job.stopping = true;
                if fake.stop_finishes {
                    let list = copies.copies.get_or_insert_with(Vec::new);
                    let mut first = list.iter().filter(|c| c.removable).map(|c| c.id.clone());
                    if let (Some(a), Some(b)) = (first.next(), first.next()) {
                        let freed = list.iter().find(|c| c.id == a).and_then(|c| c.bytes);
                        list.retain(|c| c.id != a);
                        let result = |id, removed, reason: Option<&str>| FreeResult {
                            id,
                            state: if removed {
                                FreeState::Removed
                            } else {
                                FreeState::Kept
                            },
                            removed,
                            reason: reason.map(str::to_string),
                        };
                        (job.done, job.current) = (2, None);
                        job.freed_bytes = freed.unwrap_or(0);
                        job.results =
                            vec![result(a, true, None), result(b, false, Some("1 new file"))];
                        job.finished_at = Some(Utc::now());
                    }
                }
            }
        }
        method::COPIES_RESTORE => {
            if let Some(words) = &fake.refuse_restore {
                return conflict(words);
            }
            let id = text("id");
            if !copies.removed.iter().any(|r| r.id == id) {
                return Err((error_code::NOT_FOUND, "no such removed copy".into()));
            }
            copies.removed.retain(|r| r.id != id);
        }
        method::COPIES_BUILD_NAMES => {
            let names = copies.build_names.get_or_insert_with(Default::default);
            names.insert(text("project").to_string(), strings("names"));
        }
        method::COPIES_LIST => {
            let again = params.get("measure").and_then(Value::as_bool) == Some(true);
            if let Some(list) = copies
                .copies
                .as_mut()
                .filter(|_| again && fake.stop_finishes)
            {
                if let Some(second) = list.iter_mut().filter(|c| c.removable).nth(1) {
                    (second.removable, second.finishes_agent) = (false, false);
                    second.only_here = vec![Reason {
                        kind: ReasonKind::Untracked,
                        count: Some(1),
                        names: vec!["draft.md".into()],
                    }];
                }
            }
        }
        _ => return Err((error_code::METHOD_NOT_FOUND, "method not found".into())),
    }
    totals(copies);
    Ok(json!(copies))
}

impl FakeCore {
    /// The job or the list moved on: says so to whoever listens.
    pub fn say_copies(&self, list: bool) {
        let copies = self.data().copies.as_ref().map(|c| c.copies.clone());
        if let Some(mut copies) = copies {
            if !list {
                copies.copies = None;
            }
            self.push_event(&Event::CopiesChanged(Box::new(copies)));
        }
    }
}
