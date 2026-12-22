//! The usage, machine and tool-file calls of the controller, against the fake Core.
mod common;
use app_core::state::Remote;
use app_core::testing::{sample_data, FakeData, Insight};
use common::*;
use std::sync::atomic::Ordering;
use switchyard_proto::*;

#[test]
fn the_usage_history_is_asked_for_the_chosen_number_of_days() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_usage_history(7);
    wait_for_state(
        &r.controller,
        "7 days",
        |s| matches!(&s.history, Remote::Loaded(h) if (h.to - h.from).num_days() == 6),
    );
    let s = r.controller.snapshot();
    assert_eq!(s.history_days, 7);
}

#[test]
fn twice_the_days_are_asked_for_too_so_the_period_before_can_be_compared() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_usage_history(7);
    wait_for_state(
        &r.controller,
        "twice the days",
        |s| matches!(&s.history_with_before, Remote::Loaded(h) if (h.to - h.from).num_days() == 13),
    );
    let asked: Vec<i64> = r
        .core
        .data()
        .requests
        .iter()
        .filter(|(m, _)| m == "usage.history")
        .filter_map(|(_, p)| p["days"].as_i64())
        .collect();
    assert!(asked.contains(&7) && asked.contains(&14), "{asked:?}");
    // The figures of the page come from the days asked for, not from the longer answer.
    let s = r.controller.snapshot();
    assert!(matches!(&s.history, Remote::Loaded(h) if (h.to - h.from).num_days() == 6));
}

#[test]
fn at_most_366_days_are_asked_for() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_usage_history(300);
    wait_for_state(
        &r.controller,
        "capped",
        |s| matches!(&s.history_with_before, Remote::Loaded(h) if (h.to - h.from).num_days() == 365),
    );
}

#[test]
fn a_core_that_sets_remote_control_says_so_and_an_older_one_does_not() {
    let r = rig(sample_data());
    start_and_load(&r);
    assert!(r.controller.snapshot().remote_control_known);

    let mut old = sample_data();
    old.settings_without_remote_control = true;
    let r = rig(old);
    start_and_load(&r);
    let s = r.controller.snapshot();
    assert!(!s.remote_control_known);
    // Serde fills the default, so a form would start with it on: the screens must not offer it.
    assert!(s.settings.unwrap().remote_control);
}

#[test]
fn a_core_without_usage_history_is_a_plain_unsupported_not_an_error() {
    let mut data = sample_data();
    data.usage_history = Insight::Unsupported;
    let r = rig(data);
    start_and_load(&r);
    r.controller.load_usage_history(30);
    wait_for_state(&r.controller, "unsupported", |s| {
        matches!(s.history, Remote::Unsupported)
    });
    assert!(r.controller.snapshot().load_errors.is_empty());
}

#[test]
fn a_failing_usage_history_keeps_the_last_figures_and_says_why() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_usage_history(30);
    wait_for_state(&r.controller, "loaded", |s| {
        matches!(s.history, Remote::Loaded(_))
    });
    r.core.data().failing_methods.push("usage.history".into());
    r.controller.load_usage_history(30);
    wait_for_state(&r.controller, "stale", |s| {
        matches!(s.history, Remote::Stale(..))
    });
    let state = r.controller.snapshot();
    assert!(
        state.history.loaded().is_some(),
        "the last figures are kept"
    );
    assert!(state
        .history
        .stale_reason()
        .is_some_and(|why| !why.is_empty()));
    // A good answer after that clears the warning.
    r.core.data().failing_methods.clear();
    r.controller.load_usage_history(30);
    wait_for_state(&r.controller, "fresh", |s| {
        matches!(s.history, Remote::Loaded(_))
    });
}

#[test]
fn a_usage_history_that_never_loaded_and_fails_is_an_error() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.core.data().failing_methods.push("usage.history".into());
    r.controller.load_usage_history(30);
    wait_for_state(&r.controller, "failed", |s| {
        matches!(s.history, Remote::Failed(_))
    });
}

#[test]
fn one_failed_machine_poll_keeps_the_last_figures() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_machine(MachinePeriod::Hour);
    wait_for_state(&r.controller, "loaded", |s| {
        matches!(s.machine, Remote::Loaded(_))
    });
    r.core.data().failing_methods.push("machine.status".into());
    r.controller.load_machine(MachinePeriod::Hour);
    wait_for_state(&r.controller, "stale", |s| {
        matches!(s.machine, Remote::Stale(..))
    });
    assert!(r.controller.snapshot().machine.loaded().is_some());
}

#[test]
fn machine_status_is_asked_for_the_period_and_polling_replaces_it() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_machine(MachinePeriod::Day);
    wait_for_state(
        &r.controller,
        "day",
        |s| matches!(&s.machine, Remote::Loaded(m) if m.history.len() == 1440),
    );
    assert_eq!(
        r.core.last_params("machine.status").unwrap()["period"],
        "day"
    );
    r.controller.load_machine(MachinePeriod::Hour);
    wait_for_state(
        &r.controller,
        "hour",
        |s| matches!(&s.machine, Remote::Loaded(m) if m.history.len() == 360),
    );
    assert_eq!(r.controller.snapshot().machine_period, MachinePeriod::Hour);
}

#[test]
fn a_core_without_machine_status_is_unsupported() {
    let mut data = FakeData::default();
    data.machine = Insight::Unsupported;
    let r = rig(data);
    start_and_load(&r);
    r.controller.load_machine(MachinePeriod::Hour);
    wait_for_state(&r.controller, "unsupported", |s| {
        matches!(s.machine, Remote::Unsupported)
    });
}

#[test]
fn a_core_that_just_started_has_an_empty_machine_history() {
    let r = rig(FakeData::default());
    start_and_load(&r);
    r.controller.load_machine(MachinePeriod::Hour);
    wait_for_state(
        &r.controller,
        "empty",
        |s| matches!(&s.machine, Remote::Loaded(m) if m.history.is_empty()),
    );
}

#[test]
fn the_tool_file_list_loads_and_an_old_core_is_unsupported() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_tool_files();
    wait_for_state(
        &r.controller,
        "files",
        |s| matches!(&s.tool_files, Remote::Loaded(f) if f.len() == sample_data().tool_files.len()),
    );

    let mut data = sample_data();
    data.tool_files_supported = false;
    let old = rig(data);
    start_and_load(&old);
    old.controller.load_tool_files();
    wait_for_state(&old.controller, "unsupported", |s| {
        matches!(s.tool_files, Remote::Unsupported)
    });
}

#[test]
fn reading_a_file_gives_its_content_and_revision() {
    let r = rig(sample_data());
    start_and_load(&r);
    let content = blocking(|done| r.controller.read_tool_file("claude/CLAUDE.md", done)).unwrap();
    assert!(content.content.starts_with("# Rules for every project"));
    assert_eq!(content.revision.as_deref(), Some("rev-1"));
}

#[test]
fn saving_unlocks_once_sends_the_revision_and_updates_the_list() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.controller.load_tool_files();
    wait_for_state(&r.controller, "files", |s| {
        matches!(s.tool_files, Remote::Loaded(_))
    });
    let saved = blocking(|done| {
        r.controller
            .save_tool_file("claude/CLAUDE.md", "# New\n", Some("rev-1".into()), done)
    })
    .unwrap();
    assert_eq!(saved.revision.as_deref(), Some("rev-2"));
    assert_eq!(r.gate.calls.load(Ordering::SeqCst), 1);
    let sent = r.core.last_params("tool_files.save").unwrap();
    assert_eq!(sent["revision"], "rev-1");
    assert_eq!(sent["admin_token"], "fake-admin-token");
    wait_for_state(&r.controller, "list refreshed", |s| match &s.tool_files {
        Remote::Loaded(f) => f.iter().any(|x| x.id == "claude/CLAUDE.md" && x.size == 6),
        _ => false,
    });
    // A second save reuses the unlock.
    blocking(|done| {
        r.controller
            .save_tool_file("claude/CLAUDE.md", "# Newer\n", Some("rev-2".into()), done)
    })
    .unwrap();
    assert_eq!(r.gate.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn a_file_changed_elsewhere_is_a_conflict_and_nothing_is_written() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.core
        .data()
        .tool_files
        .iter_mut()
        .find(|f| f.file.id == "claude/CLAUDE.md")
        .unwrap()
        .revision = Some("rev-9".into());
    let result = blocking(|done| {
        r.controller
            .save_tool_file("claude/CLAUDE.md", "mine", Some("rev-1".into()), done)
    });
    let error = result.err().unwrap();
    assert!(error.is_conflict(), "{error:?}");
    let on_disk = r
        .core
        .data()
        .tool_files
        .iter()
        .find(|f| f.file.id == "claude/CLAUDE.md")
        .unwrap()
        .content
        .clone();
    assert!(on_disk.starts_with("# Rules"));
}

#[test]
fn a_cancelled_unlock_saves_nothing_and_says_so() {
    let r = rig(sample_data());
    start_and_load(&r);
    r.gate.allow.store(false, Ordering::SeqCst);
    let error = blocking(|done| {
        r.controller
            .save_tool_file("claude/CLAUDE.md", "x", Some("rev-1".into()), done)
    })
    .err()
    .unwrap();
    assert!(error.to_string().contains("cancelled"));
    assert!(r.core.last_params("tool_files.save").is_none());
}

#[test]
fn core_refuses_a_settings_file_that_does_not_parse_with_its_own_message() {
    let r = rig(sample_data());
    start_and_load(&r);
    let error = blocking(|done| {
        r.controller
            .save_tool_file("claude/settings.json", "{", Some("rev-1".into()), done)
    })
    .err()
    .unwrap();
    assert!(error.to_string().contains("not valid JSON"));
}

#[test]
fn the_warnings_about_skills_and_plugins_follow_the_list() {
    let mut data = sample_data();
    data.extension_warnings = Some(vec![
        "Codex did not answer, so its plugins were read from its settings.".into(),
    ]);
    let r = rig(data);
    start_and_load(&r);
    wait_for_state(&r.controller, "warnings", |s| {
        s.extension_warnings.len() == 1
    });
    r.core.data().extension_warnings = Some(vec![]);
    r.controller.load_extensions();
    wait_for_state(&r.controller, "cleared", |s| {
        s.extension_warnings.is_empty()
    });
}

#[test]
fn a_core_without_the_warnings_method_just_has_none() {
    let mut data = sample_data();
    data.extension_warnings = None;
    let r = rig(data);
    start_and_load(&r);
    r.controller.load_extensions();
    wait_for_state(&r.controller, "extensions", |s| !s.extensions.is_empty());
    assert!(r.controller.snapshot().extension_warnings.is_empty());
    assert!(r.controller.snapshot().load_errors.is_empty());
}
