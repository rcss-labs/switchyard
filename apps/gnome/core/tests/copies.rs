//! Freeing the disk: what is offered, what is sent, and what is said afterwards.

mod common;

use app_core::copies::*;
use app_core::testing::{enable_copies, sample_data};
use app_core::RpcError;
use chrono::{Duration, Utc};
use common::*;
use switchyard_proto::*;

const GB: u64 = 1_000_000_000;

fn copy(id: &str, gigabytes: u64) -> WorkCopy {
    WorkCopy {
        id: id.into(),
        host: LOCAL_HOST.into(),
        project: "/code/infra".into(),
        path: format!("/w/{id}"),
        branch: Some(format!("feat/{id}")),
        kind: CopyKind::Worktree,
        session_id: None,
        session_name: None,
        bytes: Some(gigabytes * GB),
        at_least: false,
        measured_at: Some(Utc::now()),
        merged: MergedState::Merged,
        merged_at: None,
        only_here: vec![],
        removable: true,
        finishes_agent: false,
    }
}

fn kept(id: &str, kind: ReasonKind, count: Option<u32>) -> WorkCopy {
    WorkCopy {
        removable: false,
        merged: MergedState::NotMerged,
        only_here: vec![Reason {
            kind,
            count,
            names: vec![],
        }],
        ..copy(id, 1)
    }
}

fn copies(list: Vec<WorkCopy>) -> Copies {
    Copies {
        count: list.len() as u32,
        copies: Some(list),
        ..Default::default()
    }
}

fn disk(list: Vec<WorkCopy>) -> Disk {
    let mut disk = Disk::default();
    disk.supported = true;
    disk.take(copies(list));
    disk
}

fn ids(rows: Vec<&WorkCopy>) -> Vec<&str> {
    rows.into_iter().map(|c| c.id.as_str()).collect()
}

fn result(id: &str, state: FreeState, reason: Option<&str>) -> FreeResult {
    FreeResult {
        id: id.into(),
        state,
        removed: state == FreeState::Removed,
        reason: reason.map(str::to_string),
    }
}

fn running(current: &str, total: u32, results: Vec<FreeResult>) -> FreeJob {
    FreeJob {
        total,
        done: results.len() as u32,
        current: Some(current.into()),
        results,
        ..Default::default()
    }
}

fn job_only(job: FreeJob) -> Copies {
    Copies {
        job: Some(job),
        ..Default::default()
    }
}

#[test]
fn rows_are_largest_first_and_the_button_counts_the_removable_that_are_measured() {
    let mut unmeasured = copy("c", 0);
    unmeasured.bytes = None;
    let disk = disk(vec![
        copy("a", 2),
        kept("k", ReasonKind::Changed, Some(3)),
        copy("b", 30),
        unmeasured,
    ]);
    assert_eq!(ids(disk.rows()), ["b", "a", "k", "c"]);
    assert_eq!(
        free_label(&disk.freeable()),
        "Free 32 GB and 1 not measured"
    );
    assert_eq!(total(&disk.rows()), "33 GB in 4 copies, 1 not measured");
    let mut part = copy("p", 9);
    part.at_least = true;
    assert_eq!(size_text(&part), "more than 9 GB");
    assert_eq!(free_label(&[&part]), "Free more than 9 GB");
}

#[test]
fn a_kept_row_says_why_and_is_never_offered() {
    let now = Utc::now();
    let mut program = kept("p", ReasonKind::Agent, Some(1));
    program.merged = MergedState::Merged;
    program.merged_at = Some(now - Duration::days(9));
    assert_eq!(
        summary(&program, now),
        "merged 9 days ago \u{b7} a program is working in this folder"
    );
    let changed = kept("c", ReasonKind::Changed, Some(2));
    assert_eq!(summary(&changed, now), "not merged \u{b7} 2 files changed");
    let mut ignored = kept("i", ReasonKind::Ignored, Some(1));
    ignored.only_here[0].names = vec![".env\n\u{202e}x".into()];
    assert!(summary(&ignored, now).ends_with("1 file git ignores: .env\\n\\u{202e}x"));
    let disk = disk(vec![program, changed, ignored]);
    assert!(disk.freeable().is_empty());
}

#[test]
fn only_what_was_shown_and_stayed_ticked_is_sent() {
    let mut disk = disk(vec![
        copy("a", 3),
        copy("b", 2),
        kept("k", ReasonKind::Commits, Some(1)),
    ]);
    assert!(disk.begin_free().is_none(), "nothing was confirmed");
    disk.ask_free(None);
    disk.toggle("b");
    let (sent, _) = disk.begin_free().unwrap();
    assert_eq!(sent, ["a"]);
    assert!(disk.begin_free().is_none(), "asked once");
    assert!(disk.busy());
    disk.ask_free(None);
    assert!(disk.confirmation.is_none(), "not while one is on its way");
}

#[test]
fn a_list_that_changed_under_the_confirmation_is_shown_again_and_not_freed() {
    for change in 0..4 {
        let mut disk = disk(vec![copy("a", 3), copy("b", 2)]);
        disk.ask_free(None);
        let mut new = vec![copy("a", 3), copy("b", 2)];
        match change {
            0 => new[1].path = "/w/elsewhere".into(),
            1 => new[1].branch = Some("other".into()),
            2 => new[1].finishes_agent = true,
            _ => new.push(copy("c", 1)),
        }
        disk.take(copies(new));
        assert!(disk.confirmation_changed(), "change {change}");
        assert!(disk.begin_free().is_none(), "change {change}");
        disk.show_new_list();
        assert!(!disk.confirmation_changed());
        assert!(disk.begin_free().is_some());
    }
    // A size that was measured meanwhile is not a change.
    let mut disk = disk(vec![copy("a", 3)]);
    disk.ask_free(None);
    disk.take(copies(vec![copy("a", 4)]));
    assert!(!disk.confirmation_changed());
}

#[test]
fn what_was_kept_at_the_last_moment_says_why_and_an_old_job_says_nothing() {
    let mut disk = disk(vec![copy("a", 3), copy("b", 2)]);
    disk.ask_free(None);
    let (_, number) = disk.begin_free().unwrap();
    assert_eq!(disk.row_state("b"), Some(RowState::Waiting));
    let job = running("a", 2, vec![]);
    assert!(!disk.freed(number, Ok(job_only(job))));
    assert_eq!(disk.row_state("a"), Some(RowState::Removing));
    let mut over = FreeJob {
        total: 2,
        done: 2,
        freed_bytes: 3 * GB,
        finished_at: Some(Utc::now()),
        results: vec![
            result("a", FreeState::Removed, None),
            result("b", FreeState::Kept, Some("1 new file.")),
        ],
        ..Default::default()
    };
    disk.take(job_only(over.clone()));
    assert_eq!(
        disk.row_state("b"),
        Some(RowState::Kept("1 new file.".into()))
    );
    assert_eq!(ids(disk.rows()), ["b"], "the removed one is gone");
    assert_eq!(
        disk.result_text().unwrap(),
        "Freed 3 GB. 1 copy was kept: infra \u{b7} feat/b, 1 new file."
    );
    disk.dismiss_result();
    assert_eq!(disk.result_text(), None);
    over.finished_at = Some(Utc::now() - Duration::days(1));
    let mut fresh = self::disk(vec![copy("b", 2)]);
    fresh.take(job_only(over));
    assert_eq!(fresh.result_text(), None);
    assert_eq!(fresh.row_state("b"), None);
}

#[test]
fn a_lost_connection_leaves_results_and_says_the_rest_is_not_known() {
    let mut disk = disk(vec![copy("a", 3), copy("b", 2), copy("c", 1)]);
    disk.ask_free(None);
    let (_, number) = disk.begin_free().unwrap();
    disk.freed(
        number,
        Ok(job_only(running(
            "b",
            3,
            vec![result("a", FreeState::Removed, None)],
        ))),
    );
    disk.connection_lost();
    assert_eq!(disk.row_state("b"), Some(RowState::Unknown));
    assert_eq!(disk.row_state("c"), Some(RowState::Unknown));
    assert_eq!(ids(disk.rows()), ["b", "c"], "a has its result");
    assert!(disk.busy() && disk.freeable().is_empty());
    assert_eq!(disk.result_text(), None, "neither removed nor kept");
    assert!(disk.notice.as_deref().unwrap().contains("not known"));
    // The list of the new connection says what is on the disk.
    disk.take(copies(vec![copy("c", 1)]));
    assert!(!disk.busy());
    assert_eq!(ids(disk.freeable()), ["c"]);
}

#[test]
fn an_unanswered_request_is_unknown_and_a_refused_one_removed_nothing() {
    let mut disk = disk(vec![copy("a", 3)]);
    disk.ask_free(None);
    let (_, number) = disk.begin_free().unwrap();
    assert!(disk.freed(number, Err(RpcError::TimedOut)));
    assert_eq!(disk.row_state("a"), Some(RowState::Unknown));
    let mut refused = self::disk(vec![copy("a", 3)]);
    refused.ask_free(None);
    let (_, number) = refused.begin_free().unwrap();
    let error = RpcError::Rpc {
        code: -32005,
        message: "a job is running".into(),
    };
    assert!(refused.freed(number, Err(error)));
    assert_eq!(refused.row_state("a"), None);
    assert_eq!(
        refused.notice.as_deref(),
        Some("Nothing was removed: a job is running")
    );
}

#[test]
fn a_removal_core_does_not_know_about_yet_has_no_way_back() {
    let entry = |id: &str, not_known| RemovedCopy {
        id: id.into(),
        host: LOCAL_HOST.into(),
        project: "/code/infra".into(),
        path: format!("/w/{id}"),
        branch: None,
        head: "abc".into(),
        bytes: None,
        removed_at: Utc::now(),
        session_id: None,
        not_known,
    };
    let mut disk = disk(vec![]);
    disk.take(Copies {
        removed: vec![entry("x", true), entry("y", false)],
        ..copies(vec![])
    });
    assert!(disk.begin_restore("x").is_none());
    assert!(disk.begin_restore("y").is_some());
    assert!(disk.begin_restore("y").is_none(), "asked once");
}

#[test]
fn a_scratch_folder_cannot_come_back_and_the_confirmation_says_so() {
    let mut scratch = copy("s", 1);
    scratch.kind = CopyKind::Scratch;
    scratch.session_name = Some("Try it".into());
    assert_eq!(label(&scratch), "Try it \u{b7} scratch folder");
    let mut finishes = copy("a", 1);
    finishes.finishes_agent = true;
    let mut disk = disk(vec![scratch, finishes]);
    disk.ask_free(None);
    let asked = disk.confirmation.clone().unwrap();
    assert!(asked
        .warning()
        .contains("A scratch folder cannot be brought back."));
    assert_eq!(
        finishing(&asked.chosen()).as_deref(),
        Some("1 agent will be finished")
    );
    // Only one asked for: only it.
    disk.cancel();
    disk.ask_free(Some("a"));
    let (sent, _) = disk.begin_free().unwrap();
    assert_eq!(sent, ["a"]);
}

#[test]
fn three_rows_show_and_any_other_that_has_something_to_say() {
    let mut disk = disk((1..=6).map(|n| copy(&n.to_string(), 10 - n)).collect());
    assert_eq!(ids(disk.shown_rows(false)), ["1", "2", "3"]);
    assert_eq!(disk.shown_rows(true).len(), 6);
    disk.ask_free(Some("5"));
    disk.begin_free().unwrap();
    assert_eq!(ids(disk.shown_rows(false)), ["1", "2", "3", "5"]);
}

#[test]
fn outside_text_is_made_visible() {
    assert_eq!(visible("a\nb\u{202e}c\td"), "a\\nb\\u{202e}c\\td");
    assert_eq!(build_name("web/.idea/").as_deref(), Some(".idea"));
    assert_eq!(build_name(&"x".repeat(200)), None, "Core cut it");
}

fn disk_of(rig: &Rig) -> Disk {
    rig.controller.snapshot().disk
}

fn started() -> Rig {
    let mut data = sample_data();
    enable_copies(&mut data);
    let rig = rig(data);
    start_and_load(&rig);
    rig.controller.show_disk(true);
    wait_until("the list of copies", || disk_of(&rig).list.is_some());
    rig
}

#[test]
fn the_ticked_ids_go_to_core_once_and_the_job_is_followed() {
    let rig = started();
    rig.controller.edit_disk(|d| d.ask_free(None));
    rig.controller.edit_disk(|d| d.toggle("e"));
    rig.controller.free_copies();
    rig.controller.free_copies();
    wait_until("the job", || disk_of(&rig).running());
    assert_eq!(
        rig.core.last_params("copies.free"),
        Some(serde_json::json!({"ids": ["a", "b", "f"]}))
    );
    let sent = rig.core.methods_called();
    assert_eq!(sent.iter().filter(|m| *m == "copies.free").count(), 1);
    rig.controller.stop_freeing();
    wait_until("stopping", || disk_of(&rig).job.is_some_and(|j| j.stopping));
    rig.core.kick_clients();
    wait_until("the list to be read again", || {
        rig.controller.snapshot().disk.notice.is_some()
    });
}

#[test]
fn a_change_of_the_list_is_heard_and_a_copy_comes_back() {
    let rig = started();
    let last = rig.core.data().sessions.last().unwrap().id.clone();
    rig.controller.restore_copy_of(&last);
    wait_until("the copy to be back", || disk_of(&rig).removed.is_empty());
    assert_eq!(
        rig.core.last_params("copies.restore"),
        Some(serde_json::json!({"id": "r"}))
    );
    rig.core
        .data()
        .copies
        .as_mut()
        .unwrap()
        .copies
        .copies
        .as_mut()
        .unwrap()
        .retain(|c| c.id == "a");
    rig.core.say_copies(true);
    wait_until("the event", || disk_of(&rig).rows().len() == 1);
}

#[test]
fn a_name_counted_as_build_output_is_added_to_the_projects_names() {
    let rig = started();
    let infra = "/home/dev/IdeaProjects/infra";
    rig.controller.count_as_build("web/dist/", infra);
    rig.controller.count_as_build(".idea/", infra);
    wait_until("both names", || {
        disk_of(&rig).build_names.get(infra).map(Vec::len) == Some(2)
    });
    assert_eq!(
        rig.core.last_params("copies.build_names"),
        Some(serde_json::json!({"project": infra, "names": [".idea", "dist"]}))
    );
}

#[test]
fn an_older_core_is_not_asked() {
    let rig = rig(sample_data());
    start_and_load(&rig);
    assert!(!disk_of(&rig).supported);
    assert!(!rig.core.methods_called().iter().any(|m| m == "copies.list"));
}

fn lists(rig: &Rig) -> usize {
    let methods = rig.core.methods_called();
    methods.iter().filter(|m| *m == "copies.list").count()
}

fn pause() {
    std::thread::sleep(std::time::Duration::from_millis(400));
}

fn reconnect(rig: &Rig) {
    let pings = |rig: &Rig| {
        let methods = rig.core.methods_called();
        methods.iter().filter(|m| *m == "system.ping").count()
    };
    let before = pings(rig);
    rig.core.kick_clients();
    wait_until("a new connection", || pings(rig) > before);
    pause();
}

#[test]
fn the_list_is_read_when_the_page_is_shown_and_not_on_connect() {
    let mut data = sample_data();
    enable_copies(&mut data);
    let rig = rig(data);
    start_and_load(&rig);
    pause();
    assert_eq!(lists(&rig), 0, "Core would measure every copy");
    rig.controller.show_disk(true);
    wait_until("the list", || disk_of(&rig).list.is_some());
    assert_eq!(lists(&rig), 1);
    reconnect(&rig);
    wait_until("read again while shown", || lists(&rig) == 2);
    rig.controller.show_disk(false);
    reconnect(&rig);
    assert_eq!(lists(&rig), 2, "nobody looks");
    // A job another app started, ending with something kept.
    let job = running("a", 1, vec![]);
    rig.core.data().copies.as_mut().unwrap().copies.job = Some(job);
    rig.core.say_copies(false);
    let mut over = running("a", 1, vec![result("a", FreeState::Kept, None)]);
    over.current = None;
    rig.core.data().copies.as_mut().unwrap().copies.job = Some(over);
    rig.core.say_copies(false);
    pause();
    assert_eq!(lists(&rig), 2);
    rig.controller.show_disk(true);
    wait_until("hours later it is read anew", || lists(&rig) == 3);
}

#[test]
fn a_lost_bring_back_of_an_agents_page_is_read_after_the_reconnect() {
    let mut data = sample_data();
    enable_copies(&mut data);
    data.silent.push("copies.restore".into());
    let last = data.sessions.last().unwrap().id.clone();
    let rig = rig(data);
    start_and_load(&rig);
    rig.controller.restore_copy_of(&last);
    wait_until("it to be asked back", || {
        rig.core
            .methods_called()
            .iter()
            .any(|m| m == "copies.restore")
    });
    let before = lists(&rig);
    reconnect(&rig);
    wait_until("the list to be read", || lists(&rig) == before + 1);
    reconnect(&rig);
    assert_eq!(lists(&rig), before + 1, "once");
}

#[test]
fn a_failed_read_reaches_the_agents_page_as_plain_text() {
    let mut disk = disk(vec![]);
    let number = disk.begin_load();
    let error = RpcError::Rpc {
        code: -32005,
        message: "a\n\u{202e}b".into(),
    };
    disk.loaded(number, Err(error));
    let session = sample_data().sessions.remove(0);
    assert_eq!(disk.restore_of(&session), None);
    assert_eq!(
        disk.problem_of(&session),
        Some("Already decided: a\\n\\u{202e}b")
    );
}
