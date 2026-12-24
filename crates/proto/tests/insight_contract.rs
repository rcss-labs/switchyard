//! The fixtures that the apps run their fake Core with are exactly what these types say.

use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use switchyard_proto::*;

fn same<T: DeserializeOwned + Serialize>(text: &str) -> T {
    let written: Value = serde_json::from_str(text).unwrap();
    let typed: T = serde_json::from_value(written.clone()).unwrap();
    assert_eq!(serde_json::to_value(&typed).unwrap(), written);
    typed
}

macro_rules! fixture {
    ($name:literal) => {
        include_str!(concat!("../../core/tests/fixtures/", $name))
    };
}

#[test]
fn the_fixtures_are_what_the_types_say() {
    same::<Branches>(fixture!("branches.json"));
    same::<SeenFiles>(fixture!("files_seen.json"));
    same::<Toolbox>(fixture!("toolbox.json"));
    same::<Running>(fixture!("running.json"));
    let bundles = same::<Vec<Bundle>>(fixture!("bundles.json"));
    assert!(bundles.iter().any(|b| b.state == BundleState::GivenAsIs));
    same::<Account>(fixture!("account.json"));
}

#[test]
fn the_timeline_tunnel_and_log_fixtures_are_what_the_types_say() {
    let timeline = same::<Timeline>(fixture!("timeline.json"));
    assert!(!timeline.gaps.is_empty());
    let kinds: Vec<PieceKind> = timeline
        .lanes
        .iter()
        .flat_map(|lane| lane.pieces.iter().map(|piece| piece.kind))
        .collect();
    use PieceKind::*;
    for kind in [
        Worked, Waited, YourTurn, Review, Limit, Failed, Ended, Mixed,
    ] {
        assert!(kinds.contains(&kind), "{kind:?}");
    }
    let marks: Vec<LaneMarkKind> = timeline
        .lanes
        .iter()
        .flat_map(|lane| lane.marks.iter().map(|mark| mark.kind))
        .collect();
    use LaneMarkKind::{ChecksFailed, Circles, Merged, PullOpened, Question, Step, Subagent, Tag};
    for kind in [
        Subagent,
        Question,
        PullOpened,
        ChecksFailed,
        Merged,
        Tag,
        Circles,
        Step,
    ] {
        assert!(marks.contains(&kind), "{kind:?}");
    }
    same::<Tunnels>(fixture!("tunnels.json"));
    let files = same::<Vec<LogFile>>(fixture!("log_files.json"));
    assert!(files.iter().any(|f| f.state == LogState::Reading));
    assert!(files.iter().any(|f| f.state == LogState::Ready));
    same::<LogFilter>(fixture!("log_filter.json"));
    same::<LogLines>(fixture!("log_lines.json"));
    let now = same::<LogNow>(fixture!("log_get.json"));
    assert!(now.filter.is_some());
    let events = same::<Vec<Event>>(fixture!("log_events.json"));
    assert!(matches!(events[0], Event::LogChanged { .. }));
    assert!(matches!(events[1], Event::LogFilterChanged { .. }));
}

#[test]
fn old_stored_settings_load_with_the_aws_question_on() {
    let old: Settings = serde_json::from_value(json!({"poll_interval_seconds": 60})).unwrap();
    assert!(old.ask_aws_identity);
    assert!(old.toolbox_names.is_empty() && old.account_marks.is_empty());
}
