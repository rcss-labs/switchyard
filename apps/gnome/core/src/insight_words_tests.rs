//! What the six instruments say (docs/api.md, "Instruments on agents").

use crate::state::AppState;
use crate::testing::{enable_insight, sample_data};
use crate::{account, branches, bundles, files_seen, running, toolbox};
use chrono::{TimeZone, Utc};
use switchyard_proto::*;

fn now() -> chrono::DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 12, 24, 9, 0, 0).unwrap()
}

fn state() -> AppState {
    let mut data = sample_data();
    enable_insight(&mut data);
    let mut state = AppState::default();
    for session in &data.sessions {
        state.agents.insert(session.id.clone(), session.clone());
    }
    state.settings = Some(data.settings.clone());
    state.insight.branches.show(Some(()));
    let (_, n) = state.insight.branches.begin().unwrap();
    state
        .insight
        .branches
        .take(n, &(), Ok(data.insight.branches.clone()));
    state
}

#[test]
fn a_number_that_is_not_known_is_said_so_and_never_zero() {
    let repos = branches::view(&state(), now(), branches::Sort::Agent);
    assert_eq!(repos[0].title, "infra on build-box", "by name");
    let (infra, repos) = (repos[0].clone(), &repos[1..]);
    assert_eq!(repos[0].title, "shop");
    assert!(
        repos[0].fetched.contains("as of the last fetch, 3 h ago"),
        "{}",
        repos[0].fetched
    );
    let all: Vec<String> = repos[0].rows.iter().map(|r| r.facts()).collect();
    let first = all.iter().find(|f| f.contains("4 ahead")).expect("numbers");
    for said in [
        "4 ahead, 12 behind main",
        "2 not pushed",
        "3 changed, 1 new",
    ] {
        assert!(first.contains(said), "{first}");
    }
    let second = all
        .iter()
        .find(|f| f.contains("rebase"))
        .expect("the rebase");
    assert!(second.contains("not pushed at all"), "{second}");
    assert!(
        second.contains("ahead and behind main: not known"),
        "{second}"
    );
    assert!(second.contains("same branch as"), "{second}");
    assert!(second.contains("already merged"), "{second}");
    let slow = all
        .iter()
        .find(|f| *f == "not known")
        .expect("a row that does not answer");
    assert!(!slow.contains('0'));
    assert!(infra.fetched.contains("never fetched"), "{}", infra.fetched);
    assert!(infra.fetching);
}

#[test]
fn what_needs_you_comes_first() {
    let state = state();
    let repos = branches::view(&state, now(), branches::Sort::NeedsYou);
    assert!(repos[1].rows[0].needs_you);
    assert!(!repos[1].rows.last().unwrap().needs_you);
}

#[test]
fn outside_text_is_shown_with_its_control_characters_escaped() {
    let mut state = state();
    let mut list = state.insight.branches.value.clone().unwrap();
    let shop = list.repos.iter_mut().find(|r| r.name == "shop").unwrap();
    shop.rows[0].branch = Some("a\n<b>\u{202e}".into());
    state.insight.branches.value = Some(list);
    let repos = branches::view(&state, now(), branches::Sort::Agent);
    assert!(repos[1].rows.iter().any(|r| r.branch == "a\\n<b>\\u{202e}"));
}

#[test]
fn codex_says_its_reads_are_not_known() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let mut files = data.insight.files.values().next().unwrap().clone();
    assert_eq!(
        files_seen::counts(&files)[0],
        "Read 14",
        "12 more are not sent"
    );
    assert!(
        files_seen::note(&files, files_seen::List::Read).contains("shell commands are not seen")
    );
    files.reads_known = false;
    files.tool = AgentKind::Codex;
    files.read.clear();
    assert_eq!(files_seen::counts(&files)[0], "Read: not known");
    assert!(files_seen::note(&files, files_seen::List::Read).contains("cannot see which files"));
}

#[test]
fn a_file_says_how_it_was_touched() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let mut files = data.insight.files.values().next().unwrap().clone();
    files.never_known = true;
    let read = files_seen::rows(&files, files_seen::List::Read, "/work/shop", now());
    assert!(!read[0].outside);
    assert_eq!(read[0].full, "/work/shop/src/pay.rs");
    assert!(read[1].outside && read[1].facts.contains("outside the folder"));
    assert!(read[1].facts.contains("in part") && read[1].facts.contains("Explore"));
    let changed = files_seen::rows(&files, files_seen::List::Changed, "/work/shop", now());
    assert!(
        changed[1].facts.contains("changed by a command"),
        "{}",
        changed[1].facts
    );
    let never = files_seen::rows(&files, files_seen::List::Never, "/work/shop", now());
    assert_eq!(
        never[0].tell.as_deref(),
        Some("Read src/refund.rs before you go on.")
    );
}

#[test]
fn a_tool_that_differs_says_how() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let toolbox = data.insight.toolbox.values().next().unwrap().clone();
    let rows = toolbox::tools(&toolbox);
    let marked: Vec<bool> = rows.iter().map(|r| r.mark.is_some()).collect();
    let mut first = marked.clone();
    first.sort_by_key(|m| !m);
    assert_eq!(marked, first, "what differs comes first");
    let of = |name: &str| rows.iter().find(|r| r.name == name).unwrap();
    assert_eq!(of("git").mark, None);
    assert_eq!(
        of("node").mark.as_deref(),
        Some("another version, another path")
    );
    assert_eq!(
        of("terraform").mark.as_deref(),
        Some("the agent does not find it")
    );
    assert_eq!(of("terraform").agent, "not found");
    assert!(of("helm").agent.contains("no answer in 5 seconds"));
    assert!(toolbox::path_differs(&toolbox));
    let path = toolbox::path(&toolbox);
    assert!(
        path.iter().any(|p| p.contains("only in your terminal")),
        "{path:?}"
    );
    let variables = toolbox::variables(&toolbox);
    assert_eq!(
        variables[0],
        (
            "AWS_PROFILE".to_string(),
            "from your shell \u{b7} differs from your terminal".to_string()
        )
    );
    assert_eq!(variables[2], ("HOME".to_string(), String::new()));
}

#[test]
fn a_marked_account_has_the_owners_name_and_colour() {
    let state = state();
    let account = state
        .agents
        .values()
        .find_map(|s| s.account.clone())
        .unwrap();
    let marks = account::marks(&account, state.settings.as_ref());
    assert_eq!(marks[0].words, "AWS production");
    assert_eq!(marks[0].colour, Some(ProjectColor::Pink));
    assert!(marks
        .iter()
        .any(|m| m.words == "Kubernetes staging" && m.colour.is_none()));
    let lines = account::lines(&account, state.settings.as_ref());
    let aws = lines.iter().find(|l| l.0 == "AWS").unwrap();
    assert!(
        aws.1.contains("123456789012 (production)") && aws.1.contains("ops-readonly"),
        "{}",
        aws.1
    );
    let mut expired = account.clone();
    let aws = expired.aws.as_mut().unwrap();
    aws.state = AwsState::Expired;
    aws.account = None;
    let lines = account::lines(&expired, None);
    assert!(
        lines[0]
            .1
            .contains("Not known: the login has expired. Run `aws sso login --profile ops`."),
        "{}",
        lines[0].1
    );
}

#[test]
fn what_runs_says_whose_it_is() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let rows = running::rows(&data.insight.running, now());
    assert!(rows[0].title.contains("127.0.0.1:5173") && rows[0].title.contains("node"));
    assert!(
        rows[0].facts.contains("npm > node")
            && rows[0].facts.contains("2 processes below it will go on")
    );
    assert_eq!(
        rows[0].open,
        [("Open".into(), "http://localhost:5173".into())]
    );
    assert!(rows[1]
        .title
        .contains("all addresses: reachable from the network"));
    assert!(
        rows[1].whose.contains("an agent that was removed"),
        "{}",
        rows[1].whose
    );
    assert!(
        rows[1].whose.contains("stands in the folder of"),
        "{}",
        rows[1].whose
    );
    assert!(rows[1].open.is_empty() && rows[1].address.is_some());
    assert!(rows[1].force);
    assert!(
        rows[1].whose.contains("it ended on 23 December"),
        "{}",
        rows[1].whose
    );
    let mut list = data.insight.running.clone();
    list.rows[1].session_name = Some("Old sweep".into());
    let whose = running::rows(&list, now())[1].whose.clone();
    assert!(
        whose.contains("Old sweep") && whose.contains("ended on 23 December"),
        "{whose}"
    );
    assert_eq!(running::count(2).as_deref(), Some("2 servers"));
    assert_eq!(running::count(0), None);
}

#[test]
fn a_bundle_lists_what_was_left_out_and_why() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let list = data.insight.bundles.values().next().unwrap().clone();
    let card = bundles::card(&list[0]);
    let text = card
        .sections
        .iter()
        .flat_map(|s| s.1.iter())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    for said in [
        "would leave the folder",
        "../out.txt",
        "a link",
        "214 errors",
        "var/log",
        "counted in 1900 of 3000 files",
    ] {
        assert!(
            text.contains(said) || card.status.contains(said),
            "{said}: {text} {}",
            card.status
        );
    }
    assert!(card.status.contains("stopped at 2 GB"), "{}", card.status);
    assert!(!card.cancel);
    let unpacking = bundles::card(&list[1]);
    assert!(
        unpacking.cancel && unpacking.status.contains("1240 of about 3000 files"),
        "{}",
        unpacking.status
    );
    assert!(bundles::card(&list[2])
        .status
        .contains("got the file as it is"));
    assert!(bundles::card(&list[3]).status.contains("the disk is full"));
    for path in [
        "a.zip",
        "b.tar",
        "c.TAR.GZ",
        "d.tgz",
        "e.log",
        "f.gz",
        "g.7z",
        "h.tar.xz",
        "i.rar",
        "j.tbz",
        "k.txz",
        "l.bz2",
        "m.xz",
        "n.zst",
        "app.log.1",
        "app.log.2.gz",
    ] {
        assert!(bundles::is_bundle(path), "{path}");
    }
    for path in ["notes.pdf", "v1.2", "log.1", "a.log.old"] {
        assert!(!bundles::is_bundle(path), "{path}");
    }
    let tell: Vec<bool> = list.iter().map(|b| bundles::card(b).tell).collect();
    assert_eq!(tell, [true, false, true, false], "ready and as it is");
}

#[test]
fn an_archive_is_a_bundle_unless_core_is_known_to_have_none() {
    let caps = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert!(
        bundles::goes_as_bundle(&caps(&[]), "a.zip"),
        "nothing said yet"
    );
    assert!(bundles::goes_as_bundle(&caps(&["bundles"]), "a.zip"));
    assert!(!bundles::goes_as_bundle(&caps(&["attachments"]), "a.zip"));
    assert!(!bundles::goes_as_bundle(&caps(&["bundles"]), "a.pdf"));
}

#[test]
fn a_problem_line_goes_on_the_next_success_and_on_a_switch() {
    let mut insight = crate::insight::Insight::default();
    insight.show_bundles(Some("a".into()));
    insight.set_bundle_problem("a", Some("too large".into()));
    insight.show_bundles(Some("b".into()));
    assert_eq!(insight.bundle_problem("a"), None, "on a switch");
}

/// Why it did not work stays while the row does.
#[test]
fn why_stop_or_fetch_failed_stays_until_the_row_goes() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let running = data.insight.running.clone();
    let branches = data.insight.branches.clone();
    let row = running.rows[0].id.clone();
    let repo = (
        branches.repos[0].repo.clone(),
        branches.repos[0].host.clone(),
    );
    let mut insight = crate::insight::Insight::default();
    insight.set_stop_note(&row, Some("refused".into()));
    insight.fetch_problems.insert(repo.clone(), "busy".into());
    insight.running.show(Some(()));
    let (_, n) = insight.running.begin().unwrap();
    insight.running_read(n, Ok(running));
    insight.branches.show(Some(()));
    let (_, n) = insight.branches.begin().unwrap();
    insight.branches_read(n, Ok(branches));
    assert_eq!(insight.stop_note(&row), Some("refused"));
    assert!(insight.fetch_problems.contains_key(&repo));
    let (_, n) = insight.running.begin().unwrap();
    insight.running_read(n, Ok(Running::default()));
    let (_, n) = insight.branches.begin().unwrap();
    insight.branches_read(n, Ok(Branches::default()));
    assert_eq!(insight.stop_note(&row), None);
    assert!(insight.fetch_problems.is_empty());
}

#[test]
fn never_opened_that_cannot_be_told_reads_not_known() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let mut files = data.insight.files.values().next().unwrap().clone();
    files.never_known = false;
    assert_eq!(files_seen::counts(&files)[4], "Never opened: not known");
    assert!(files_seen::rows(&files, files_seen::List::Never, "/w", now()).is_empty());
    let note = files_seen::note(&files, files_seen::List::Never);
    assert!(note.contains("cannot be told"), "{note}");
    assert_eq!(note.matches("set aside").count(), 1, "{note}");
    files.never_known = true;
    assert_eq!(files_seen::counts(&files)[4], "Never opened 2");
}

#[test]
fn the_account_says_when_aws_answered() {
    let state = state();
    let account = state
        .agents
        .values()
        .find_map(|s| s.account.clone())
        .unwrap();
    let at = account.aws.as_ref().unwrap().asked_at.unwrap();
    let wanted = format!(
        "asked at {}",
        at.with_timezone(&chrono::Local).format("%H:%M")
    );
    let lines = account::lines(&account, None);
    assert!(lines[0].1.contains(&wanted), "{}", lines[0].1);
}

#[test]
fn rows_held_under_the_pointer_keep_their_place() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let list = data.insight.running.clone();
    let before = running::rows(&list, now());
    let mut after = before.clone();
    let gone = after.remove(0);
    after.reverse();
    let mut new = gone.clone();
    new.id = "new".into();
    after.insert(0, new);
    let held = running::held(&before, after);
    let ids: Vec<&str> = held.iter().map(|h| h.0.id.as_str()).collect();
    let mut wanted: Vec<&str> = before.iter().map(|r| r.id.as_str()).collect();
    wanted.push("new");
    assert_eq!(ids, wanted);
    let gone: Vec<bool> = held.iter().map(|h| h.1).collect();
    assert_eq!(gone.iter().filter(|g| **g).count(), 1);
    assert!(gone[0]);
}

#[test]
fn what_a_bundle_could_not_tell_is_said_apart() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let mut bundle = data.insight.bundles.values().next().unwrap()[0].clone();
    bundle.from = None;
    bundle.errors = vec![];
    bundle.counted = None;
    let card = bundles::card(&bundle);
    assert!(
        card.status.contains("times not recognised"),
        "{}",
        card.status
    );
    let errors = |card: &bundles::Card| {
        let section = card.sections.iter().find(|s| s.0 == "Errors and warnings");
        section.unwrap().1.join("\n")
    };
    assert_eq!(errors(&card), "no error lines");
    bundle.counted = Some(BundleCounted { done: 0, total: 40 });
    let said = errors(&bundles::card(&bundle));
    assert!(
        said.contains("not counted") && !said.contains("no error lines"),
        "{said}"
    );
}

#[test]
fn each_port_opens_at_its_address() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let mut list = data.insight.running.clone();
    let port = list.rows[0].ports[0].clone();
    let at = |address: &str, number| Port {
        address: address.into(),
        port: number,
        ..port.clone()
    };
    list.rows[0].host = None;
    list.rows[0].ports = vec![at("0.0.0.0", 80), at("192.168.1.4", 81), at("fd00::2", 82)];
    let open = running::rows(&list, now()).remove(0).open;
    let wanted = [
        ("Open :80", "http://localhost:80"),
        ("Open :81", "http://192.168.1.4:81"),
        ("Open :82", "http://[fd00::2]:82"),
    ];
    let wanted: Vec<(String, String)> = wanted.map(|(a, b)| (a.into(), b.into())).into();
    assert_eq!(open, wanted);
}

#[test]
fn a_file_opens_only_here_and_in_a_known_folder() {
    assert!(files_seen::can_open("local", "/w"));
    assert!(!files_seen::can_open("build-box", "/w"));
    assert!(!files_seen::can_open("local", ""));
}

#[test]
fn this_computer_is_not_elsewhere() {
    assert!(!crate::otherhosts::elsewhere("local"));
    assert!(!crate::otherhosts::elsewhere(""));
    assert!(crate::otherhosts::elsewhere("build-box"));
}

#[test]
fn a_saved_branches_screen_falls_back_without_its_capability() {
    use crate::viewstate::{resolve_selection, SavedSelection};
    let mut state = state();
    let saved = Some(&SavedSelection::Branches);
    state.capabilities = vec![switchyard_proto::CAPABILITY_BRANCHES.into()];
    assert_eq!(resolve_selection(saved, &state), SavedSelection::Branches);
    state.capabilities.clear();
    assert_ne!(resolve_selection(saved, &state), SavedSelection::Branches);
}

#[test]
fn quitting_names_a_bundle_that_was_not_told() {
    use crate::terminalhost::{quit_dialog, QuitReason};
    let mut state = state();
    let mut data = sample_data();
    enable_insight(&mut data);
    let (session, list) = data.insight.bundles.iter().next().unwrap();
    state.insight.bundle_event(session, list[0].clone());
    state.insight.tell_later(session, &list[0].id);
    for agent in state.agents.values_mut() {
        agent.state = switchyard_proto::SessionState::Done;
    }
    let dialog = quit_dialog(&state, QuitReason::Quit, 0).expect("it asks");
    assert!(dialog.body.contains("support-bundle"), "{}", dialog.body);
    assert!(dialog.body.contains("Tell the agent"), "{}", dialog.body);
    state.insight.told(session, &list[0].id);
    assert_eq!(quit_dialog(&state, QuitReason::Quit, 0), None);
    // Nothing could be typed: it is not tried again by itself, and a quit still names it.
    state.insight.hold_back(session, &list[0].id);
    assert!(state.insight.take_ready(session, false).is_empty());
    let dialog = quit_dialog(&state, QuitReason::Quit, 0).expect("it asks");
    assert!(dialog.body.contains("support-bundle"), "{}", dialog.body);
}

/// Core answers at once after its start, with nothing read yet.
#[test]
fn nothing_read_yet_is_not_no_branch() {
    let mut state = state();
    let empty = |reading| Branches {
        reading,
        ..Branches::default()
    };
    state.insight.branches.value = Some(empty(true));
    assert_eq!(
        branches::nothing(&state),
        Some("Reading the branches\u{2026}")
    );
    state.insight.branches.value = Some(empty(false));
    assert_eq!(branches::nothing(&state), Some("No agent has a branch."));
    state.insight.branches.value = None;
    assert_eq!(
        branches::nothing(&state),
        Some("Reading the branches\u{2026}")
    );
    state.insight.branches.error = Some("no".into());
    assert_eq!(branches::nothing(&state), None);
}

#[test]
fn a_failed_bundle_has_no_path_to_copy() {
    let mut data = sample_data();
    enable_insight(&mut data);
    let mut bundle = data.insight.bundles.values().next().unwrap()[3].clone();
    bundle.path = String::new();
    assert!(bundles::card(&bundle).path.is_empty());
}

#[test]
fn a_computer_that_has_not_answered_is_said() {
    let list = Running {
        not_listed: vec!["old-box".into()],
        notes: vec!["build-box has not answered.".into()],
        ..Running::default()
    };
    assert_eq!(
        running::not_listed(&list),
        [
            "Not listed: old-box. Update Switchyard there.",
            "build-box has not answered."
        ]
    );
}

#[test]
fn a_port_on_a_host_can_be_opened_here_and_a_bundles_files_can_be_read() {
    let mut data = crate::testing::sample_data();
    crate::testing::enable_insight(&mut data);
    let mut list = data.insight.running.clone();
    list.rows[0].host = Some("build-box".into());
    list.rows[0].ports[0].address = "0.0.0.0".into();
    let port = list.rows[0].ports[0].port;
    let rows = running::rows(&list, now());
    assert_eq!(rows[0].here, Some(("build-box".into(), None, port)));
    list.rows[0].host = None;
    assert_eq!(running::rows(&list, now())[0].here, None);

    let bundle: Bundle = serde_json::from_value(serde_json::json!({
        "id": "b1", "name": "logs.tgz", "path": "/w/.switchyard/bundles/logs", "state": "ready",
        "files": 2, "bytes": 10,
        "errors": [{"path": "var/log/api.log", "errors": 2, "warnings": 0}],
        "largest": [{"path": "var/log/api.log", "bytes": 9}, {"path": "etc/api.conf", "bytes": 1}]
    }))
    .unwrap();
    assert_eq!(
        bundles::card(&bundle).read,
        vec![
            (
                "var/log/api.log".into(),
                "/w/.switchyard/bundles/logs/var/log/api.log".into()
            ),
            (
                "etc/api.conf".into(),
                "/w/.switchyard/bundles/logs/etc/api.conf".into()
            ),
        ] as Vec<(String, String)>
    );
}
