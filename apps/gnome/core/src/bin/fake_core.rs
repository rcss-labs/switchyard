//! Serves sample data on a socket so the app can be run and screenshotted without a real Core.
//! usage: switchyard-fake-core SOCKET_PATH [--old-core] [--direct] [--no-connectors] [--connectors mixed|bad|connected|no-onepassword|form|replace|problems] [--connect-delay MS] [--no-connect] [--empty-inbox] [--empty] [--source-down] [--pulls failing|ready] [--search] [--later] [--insight] [--plan] [--plan-versions] [--plan-busy] [--taught] [--no-taught] [--servers sketch|none|changed|no-rdp|host|host-ok|finished]

use app_core::testing::{
    enable_copies, enable_projects, enable_questions, enable_tickets, sample_data,
    sample_suggestion, FakeCore, FakeData, FakeDocker, FakeSuggest, Insight,
};
use std::path::PathBuf;
use switchyard_proto::{
    AgentKind, AvailableUpdate, ConnectorState, DockerState, DockerStatus, ProgramSource,
    SourceKind, UpdatePhase,
};

/// A release on offer, for the update screens.
fn offered() -> AvailableUpdate {
    AvailableUpdate {
        version: "0.2.0".into(),
        notes: "## What's new\n- Updates install from inside the app\n- **Faster** inbox refresh\n- Fixes a crash when a host goes away\n\nSee [the changelog](https://github.com/rcss-labs/switchyard/blob/main/CHANGELOG.md).".into(),
        url: "https://github.com/rcss-labs/switchyard/releases/tag/v0.2.0".into(),
        published_at: Some(chrono::Utc::now()),
        size: 48_000_000,
    }
}

/// The states of the connector cards that the pictures show, the same as the Mac's.
fn connectors(data: &mut FakeData, set: &str) {
    use switchyard_proto::{ConnectorState, ConnectorState::*, ConnectorStatus, SourceKind};
    let entry = |name: &str, state: ConnectorState| {
        let (account, place) = match name {
            "jira" => ("Sam Example", "acme.atlassian.net"),
            "github" => ("sam-example", "github.com"),
            "slack" => ("sam", "Acme workspace"),
            "yumdrake" => ("Sam Example", "yum.acme.example"),
            "yumdrake_agents" => ("switchyard-agents", "yum.acme.example"),
            _ => ("service account", "3 vaults"),
        };
        ConnectorStatus {
            name: name.into(),
            is_set: state != NotSet,
            state,
            account: matches!(state, Connected | Incomplete).then(|| account.into()),
            place: (state == Connected).then(|| place.into()),
            worked_at: (state == Unreachable)
                .then(|| chrono::Utc::now() - chrono::Duration::minutes(90)),
            access: (state == Connected && name.starts_with("yumdrake"))
                .then_some(switchyard_proto::ConnectorAccess::ReadOnly),
            ..ConnectorStatus::default()
        }
    };
    let mut yumdrake = entry("yumdrake", Connected);
    let mut agents = entry("yumdrake_agents", Connected);
    let (mut jira, mut github, mut slack, mut one) = (
        entry("jira", Connected),
        entry("github", Connected),
        entry("slack", Connected),
        entry("onepassword", Connected),
    );
    match set {
        "mixed" => {
            github = entry("github", NotSet);
            slack = entry("slack", Unreachable);
            agents.access = Some(switchyard_proto::ConnectorAccess::Changes);
            agents.note = Some("Runs that agents start count as yours: they appear in your Inbox, and you may not be able to approve them.".into());
            agents.cli_missing = Some(true);
        }
        "bad" => {
            jira = entry("jira", Refused);
            jira.problem = Some("Jira no longer accepts this email and token.".into());
            github = entry("github", Unchecked);
            slack = entry("slack", Incomplete);
            slack.missing = vec!["channels:history".into(), "users:read".into()];
            yumdrake = entry("yumdrake", Refused);
            agents = entry("yumdrake_agents", NotSet);
        }
        "no-onepassword" => one = entry("onepassword", NotSet),
        "form" => {
            yumdrake = entry("yumdrake", NotSet);
            agents = entry("yumdrake_agents", NotSet);
            data.settings.yumdrake_url = String::new();
            jira = entry("jira", NotSet);
            slack = entry("slack", NotSet);
            data.settings.jira_base_url = String::new();
            data.settings.jira_email = String::new();
        }
        "replace" => {
            github = entry("github", Refused);
            github.problem = Some("GitHub no longer accepts this token.".into());
        }
        "problems" => {
            jira.problem = Some("The value 'ABX' does not exist for the field 'project'.".into());
            github = entry("github", Refused);
            github.problem = Some("GitHub no longer accepts this token.".into());
            slack = entry("slack", Incomplete);
            slack.missing = vec!["users:read".into()];
        }
        _ => {}
    }
    if set != "form" {
        data.settings.jira_base_url = "https://acme.atlassian.net".into();
        data.settings.jira_email = "sam@acme.example".into();
    }
    data.connectors = Some(vec![jira, github, slack, one, yumdrake, agents]);
    data.settings.enabled_sources = vec![
        SourceKind::Jira,
        SourceKind::Github,
        SourceKind::Slack,
        SourceKind::Yumdrake,
    ];
}

/// The page "Telemetry": `off`, `ok` (on and taken) or `problem` (refused).
fn telemetry(data: &mut FakeData, set: &str) {
    app_core::testing::enable_telemetry(data);
    let Some(fake) = data.telemetry.as_mut() else {
        return;
    };
    if set == "off" {
        return;
    }
    data.settings.telemetry.on = true;
    let point = concat!(
        r#"{"asInt":"2","timeUnixNano":"1798286710000000000","attributes":[{"key":"state","#,
        r#""value":{"stringValue":"working"}},{"key":"agent","value":{"stringValue":"claude"}}]}"#,
    );
    fake.body = format!(
        r#"{{"resourceMetrics":[{{"scopeMetrics":[{{"metrics":[{{"name":"switchyard.agents","gauge":{{"dataPoints":[{}]}}}}]}}]}}]}}"#,
        [point; 40].join(",")
    );
    let tools = serde_json::json!([
        {"agent": "claude", "sends_itself": true,
         "why": "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY", "leaves": ["tokens", "cost"]},
        {"agent": "codex", "sends_itself": false, "why": "", "leaves": []},
    ]);
    fake.status = if set == "problem" {
        serde_json::json!({"state": "problem", "figures": 0, "without_names": false,
            "problem": "The collector refused the figures (404). Check the address.",
            "last_answer": "404 404 page not found", "tools": tools})
    } else {
        serde_json::json!({"state": "ok", "figures": 212, "without_names": false,
            "last_sent_at": chrono::Utc::now(), "last_answer": "200", "tools": tools})
    };
}

/// "Servers" of every agent: `sketch`, `none`, `changed`, `no-rdp`, `host` or `finished`.
fn servers(data: &mut FakeData, set: &str) {
    use app_core::testing::{changed_key_server, no_servers, sample_servers};
    app_core::testing::enable_servers(data);
    let mut list = match set {
        "none" => no_servers(),
        _ => sample_servers(),
    };
    match set {
        "changed" => {
            list.servers = vec![changed_key_server(), list.servers.remove(0)];
        }
        "no-rdp" => {
            list.rdp_program = None;
            list.servers = vec![list.servers.remove(2)];
        }
        "host" => {
            list.computer = "build-box".into();
            list.usable = false;
            list.note = Some("Update Switchyard on build-box to use servers.".into());
            list.update_command = Some("yard host add build-box dev@build-box.internal".into());
            for session in &mut data.sessions {
                session.host = "build-box".into();
            }
        }
        "host-ok" => {
            list.computer = "build-box".into();
            for session in &mut data.sessions {
                session.host = "build-box".into();
            }
        }
        "finished" => {
            list.usable = false;
            list.note = Some("This agent is finished. Its passwords are deleted.".into());
            for session in &mut data.sessions {
                session.state = switchyard_proto::SessionState::Done;
            }
        }
        _ => {}
    }
    let fake = data.servers.as_mut().expect("just made");
    for session in &data.sessions {
        fake.lists.insert(session.id.clone(), list.clone());
    }
}

/// The card and the row of the calendar, with times from now on.
fn calendar(data: &mut FakeData, set: &str) {
    app_core::testing::enable_calendar(data);
    let Some(calendar) = &mut data.calendar else {
        return;
    };
    let now = chrono::Utc::now();
    let after = |minutes| now + chrono::Duration::minutes(minutes);
    if let Some(next) = &mut calendar.now.next {
        next.start = after(48);
        next.end = after(78);
    }
    if let Some(meeting) = &mut calendar.now.meeting {
        meeting.until = after(18);
    }
    calendar.hold.until = Some(after(18));
    calendar.accounts.sign_in = None;
    match set {
        "none" => {
            calendar.accounts = Default::default();
            calendar.now = Default::default();
            calendar.hold = Default::default();
        }
        "failed" => {
            calendar.accounts.sign_in = Some(switchyard_proto::SignInState {
                state: switchyard_proto::SignInStep::Failed,
                problem: Some(
                    "Switchyard needs both permissions: to see your calendars and to see \
                     their events."
                        .into(),
                ),
            });
        }
        "long" => {
            let long = "platform-observability-and-release-coordination";
            let account = &mut calendar.accounts.accounts[0];
            account.account = format!("{long}@example.com");
            account.calendars[1].name = format!("Team of {long}");
            let title = "Quarterly planning of the platform group, with every team lead";
            if let Some(meeting) = &mut calendar.now.meeting {
                meeting.title = title.into();
            }
        }
        "meeting-none" => calendar.hold.held = 0,
        "manual" => {
            calendar.hold.reason = Some(switchyard_proto::HoldReason::Manual);
            calendar.hold.until = Some(after(60));
        }
        "problem" => calendar.hold = Default::default(),
        "running" | "next" | "soon" => {
            calendar.hold = Default::default();
            calendar.now.problem = None;
            if set != "running" {
                calendar.now.meeting = None;
            }
            if let (true, Some(next)) = (set == "soon", &mut calendar.now.next) {
                next.start = after(0);
                next.join_url = None;
            }
        }
        // "accounts", "meeting": the fixtures as they are.
        _ => {}
    }
}

/// The states of the AWS card. `expired` is the contract's fixture, with one login expired.
fn aws(data: &mut FakeData, set: &str) {
    app_core::testing::enable_aws(data);
    let Some(answer) = &mut data.aws else { return };
    if set == "expired" {
        return;
    }
    if set == "three" {
        for at in [0, 1, 3] {
            let profile = &mut answer.profiles[at];
            profile.on = true;
            profile.problem = Some("The SSO login is expired.".into());
            profile.command = Some(format!("aws sso login --profile {}", profile.name));
        }
        return;
    }
    if set == "noanswer" {
        data.failing_methods.push("aws.profiles".into());
        return;
    }
    if set == "long" {
        let like = answer.profiles[0].clone();
        answer.profiles = (1..=12)
            .map(|i| {
                let mut profile = like.clone();
                profile.name = format!("platform-observability-production-readonly-{i:02}");
                profile.account_id = format!("{:012}", 111111111111u64 + i);
                profile.on = true;
                profile.problem = None;
                profile.command = None;
                profile.same_as = None;
                profile
            })
            .collect();
        return;
    }
    for profile in &mut answer.profiles {
        profile.problem = None;
        profile.command = None;
    }
    if set == "connected" {
        return;
    }
    // Not connected: nothing of AWS is in the Inbox, and no tag is set yet.
    if set == "none" {
        answer.profiles.clear();
        answer.regions = vec!["us-east-1".into()];
        answer.cost_per_month_usd = 0.0;
    }
    answer.next_cost_check = None;
    data.settings.aws.tag_key = String::new();
    data.settings
        .enabled_sources
        .retain(|s| *s != SourceKind::Aws);
    data.inbox.retain(|i| i.source != SourceKind::Aws);
    for entry in data.connectors.iter_mut().flatten() {
        if entry.name == "aws" {
            entry.is_set = false;
            entry.state = ConnectorState::NotSet;
        }
    }
}

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next().filter(|a| !a.starts_with('-')) else {
        eprintln!("usage: switchyard-fake-core SOCKET_PATH [--no-connectors] [--empty] [--unpriced MODEL] [--deleted-agents] [--fail METHOD] [--no-updates] [--no-insight] [--warnings] [--no-claude | --no-programs] [--program-failure] [--update | --update-downloading | --update-failed | --update-blocked] [--suggest found|looking|unsure|problem] [--docker none|not-installed|not-running|no-access|empty] [--no-remote-control] [--no-workers] [--questions] [--no-answers] [--projects] [--aws connected|expired|off|none|three|long|noanswer] [--calendar none|accounts|failed|long|meeting|meeting-none|manual|problem|running|next|soon] [--servers sketch|none|changed|no-rdp|host|host-ok|finished] [--telemetry off|ok|problem]");
        std::process::exit(2);
    };
    let flags: Vec<String> = args.collect();
    let mut data = if flags.iter().any(|f| f == "--empty") {
        let mut empty = FakeData::default();
        empty.connectors = Some(vec![]);
        empty
    } else {
        sample_data()
    };
    if flags.iter().any(|f| f == "--direct") {
        // One agent waits for its terminal, two are open in another
        // window, one was interrupted.
        for s in data.sessions.iter_mut() {
            match s.id.as_str() {
                "ag-scratch" => s.terminal = switchyard_proto::TerminalStatus::Wanted,
                "ag-docdb" | "ag-certs" => s.terminal = switchyard_proto::TerminalStatus::Live,
                "ag-flaky" => {
                    s.state = switchyard_proto::SessionState::WaitingOnMe;
                    s.waiting_reason = Some(switchyard_proto::WaitingReason::Interrupted);
                }
                _ => {}
            }
        }
    }
    if flags.iter().any(|f| f == "--old-core") {
        // A Core without the direct terminal: the app can only tell the owner to update it.
        data.direct_terminal = false;
    }
    let value_of = |flag: &str| {
        let at = flags.iter().position(|f| f == flag)?;
        flags.get(at + 1).map(String::as_str)
    };
    // The kinds of agents as a Core with OpenCode says them; `--default-agent WORD` picks one.
    if flags.iter().any(|f| f == "--kinds") {
        app_core::testing::enable_kinds(&mut data);
        data.kinds.default_agent = value_of("--default-agent").map(str::to_string);
    }
    if let Some(set) = value_of("--telemetry") {
        telemetry(&mut data, set);
    }
    if let Some(set) = value_of("--servers") {
        servers(&mut data, set);
    }
    if let Some(set) = value_of("--connectors") {
        connectors(&mut data, set);
    }
    // The pull request of one agent: `failing` or `ready`.
    if let Some(kind) = value_of("--pulls") {
        for s in data.sessions.iter_mut().filter(|s| s.id == "ag-docdb") {
            s.pr_url = Some("https://github.com/acme/shop-api/pull/415".into());
        }
        data.pulls = Some(app_core::testing::FakePulls::sample(
            "ag-docdb",
            kind != "ready",
        ));
    }
    // One agent goes in circles, two change one file, one stopped at a limit.
    if flags.iter().any(|f| f == "--watch") {
        let mut watch = app_core::testing::FakeWatch::sample("ag-docdb", "ag-certs");
        watch.limits.suggested_agent = Some(switchyard_proto::AgentKind::Codex);
        data.settings.suggest_agent_by_limits = true;
        // The cards name the agents as the sidebar does.
        for card in &mut watch.collisions {
            for side in &mut card.sides {
                if let Some(s) = data.sessions.iter().find(|s| s.id == side.session_id) {
                    side.name = s.name.clone();
                }
            }
        }
        data.watch = Some(watch);
        let now = chrono::Utc::now();
        for s in data.sessions.iter_mut() {
            match s.id.as_str() {
                "ag-docdb" => {
                    s.circles = Some(switchyard_proto::Circles {
                        since: now - chrono::Duration::minutes(23),
                        kind: switchyard_proto::CircleKind::SameError,
                        tries: 6,
                        calls: None,
                        sample: Some("test upload::retry ... FAILED".into()),
                        command: Some("cargo test upload".into()),
                        changed_after_try: Some(4),
                    });
                }
                "ag-flaky" => {
                    s.limit_stop = Some(switchyard_proto::LimitStop {
                        agent: switchyard_proto::AgentKind::Claude,
                        window: Some(switchyard_proto::LimitWindowId::FiveHours),
                        resets_at: Some(now + chrono::Duration::hours(2)),
                        continued: 0,
                    });
                }
                _ => {}
            }
        }
    }
    // Switching the engine: ag-flaky stopped at its limit, with the other engines offered there, and
    // with --switch-waiting ag-docdb is a switch that waits for the end of its turn.
    if flags.iter().any(|f| f == "--switch") {
        app_core::testing::enable_engine_switch(&mut data);
        let now = chrono::Utc::now();
        if let Some(switch) = data.switch.as_mut() {
            switch.limits = vec![
                (
                    switchyard_proto::AgentKind::Codex,
                    Some(now + chrono::Duration::hours(2)),
                ),
                (switchyard_proto::AgentKind::Opencode, None),
            ];
        }
        if let Some(s) = data.sessions.iter_mut().find(|s| s.id == "ag-flaky") {
            s.agent = switchyard_proto::AgentKind::Claude;
            s.state = switchyard_proto::SessionState::WaitingOnMe;
            s.waiting_reason = Some(switchyard_proto::WaitingReason::Terminal);
            s.question = None;
            s.limit_stop = Some(switchyard_proto::LimitStop {
                agent: switchyard_proto::AgentKind::Claude,
                window: Some(switchyard_proto::LimitWindowId::FiveHours),
                resets_at: Some(now + chrono::Duration::hours(2)),
                continued: 0,
            });
        }
        if flags.iter().any(|f| f == "--switch-waiting") {
            if let Some(s) = data.sessions.iter_mut().find(|s| s.id == "ag-docdb") {
                s.switching = Some(switchyard_proto::Switching {
                    to: switchyard_proto::AgentKind::Codex,
                    phase: switchyard_proto::SwitchPhase::Finishing,
                    gaps: vec![],
                    by_itself: false,
                });
            }
        }
    }
    // Progress, the ticket check, what agents should know and attachments.
    if let Some(set) = value_of("--aws") {
        aws(&mut data, set);
    }
    // Calendar and held notifications
    if let Some(set) = value_of("--calendar") {
        calendar(&mut data, set);
    }
    if flags.iter().any(|f| f == "--later") {
        app_core::testing::sample_later(&mut data);
    }
    // Branches, files, environment, what was left running, bundles and accounts.
    if flags.iter().any(|f| f == "--insight") {
        app_core::testing::enable_insight(&mut data);
    }
    // The plan screen, from the fixtures of the contract.
    if flags.iter().any(|f| f == "--plan") {
        app_core::testing::sample_plan(&mut data, false);
    }
    if flags.iter().any(|f| f == "--plan-busy") {
        app_core::testing::busy_plan(&mut data);
    }
    if flags.iter().any(|f| f == "--plan-versions") {
        app_core::testing::sample_plan(&mut data, true);
    }
    // What agents are told: all of its parts, or nothing.
    if flags.iter().any(|f| f == "--taught") {
        if let Some(plan) = data.plan.as_mut() {
            plan.taught_text = concat!(
                "State your plan: run `yard plan set` and give it the goals and their steps.\n\n",
                "Other agents: when you are asked to, open one with `yard new`; `yard list` shows them.\n\n",
                "Yumdrake: read a failed run with the yumdrake CLI before you change anything.",
            )
            .into();
        }
    }
    if flags.iter().any(|f| f == "--no-taught") {
        if let Some(plan) = data.plan.as_mut() {
            plan.taught_text.clear();
        }
    }
    // Timeline, tunnels and the log reader.
    if flags.iter().any(|f| f == "--tools") {
        app_core::testing::sample_tools(&mut data);
    }
    // Invented conversations to search.
    if flags.iter().any(|f| f == "--search") {
        data.search = Some(app_core::testing::FakeSearch::sample());
    }
    if let Some(ms) = value_of("--connect-delay").and_then(|v| v.parse().ok()) {
        data.connect_delay = std::time::Duration::from_millis(ms);
    }
    if flags.iter().any(|f| f == "--no-connect") {
        data.connect_supported = false;
    }
    // The sources of these items do not answer when they are opened.
    if flags.iter().any(|f| f == "--source-down") {
        for item in &data.inbox {
            data.open_errors.insert(
                item.id.clone(),
                "The source did not answer in 15 seconds. This is what was read before.".into(),
            );
        }
    }
    if flags.iter().any(|f| f == "--empty-inbox") {
        data.inbox.clear();
    }
    if flags.iter().any(|f| f == "--no-connectors") {
        data.connectors = None;
    }
    if flags.iter().any(|f| f == "--deleted-agents") {
        data.deleted_agents = true;
    }
    if let Some(pos) = flags.iter().position(|f| f == "--unpriced") {
        if let Some(model) = flags.get(pos + 1) {
            data.unpriced_models = Some(vec![model.clone()]);
        }
    }
    // Docker as Core reports it: nothing at all, or one of its states.
    if let Some(pos) = flags.iter().position(|f| f == "--docker") {
        data.docker = match flags.get(pos + 1).map(String::as_str) {
            Some("none") => FakeDocker::Absent,
            Some("not-installed") => FakeDocker::State(DockerState::NotInstalled),
            Some("not-running") => FakeDocker::State(DockerState::NotRunning),
            Some("no-access") => FakeDocker::State(DockerState::NoAccess),
            Some("empty") => FakeDocker::Fixed(DockerStatus {
                state: DockerState::Running,
                name: Some("Docker Engine".into()),
                version: Some("29.1.3".into()),
                images_bytes: Some(1_200_000_000),
                volumes_bytes: Some(0),
                containers: vec![],
            }),
            _ => FakeDocker::Sample,
        };
    }
    // A Core that predates the setting `remote_control`.
    if flags.iter().any(|f| f == "--no-remote-control") {
        data.settings_without_remote_control = true;
    }
    if flags.iter().any(|f| f == "--no-insight") {
        data.usage_history = Insight::Unsupported;
        data.machine = Insight::Unsupported;
        data.tool_files_supported = false;
    }
    if flags.iter().any(|f| f == "--warnings") {
        data.extension_warnings = Some(vec![
            "Codex did not answer, so its plugins were read from its settings. Something may be out of date.".into(),
        ]);
    }
    if flags.iter().any(|f| f == "--no-extensions") {
        data.extensions_supported = false;
    }
    if let Some(pos) = flags.iter().position(|f| f == "--fail") {
        if let Some(method) = flags.get(pos + 1) {
            data.failing_methods.push(method.clone());
        }
    }
    if let Some(pos) = flags.iter().position(|f| f == "--fail-after-first") {
        if let Some(method) = flags.get(pos + 1) {
            data.failing_after_first.push(method.clone());
        }
    }
    // One agent for each thing the orange dropdown can show.
    if flags.iter().any(|f| f == "--questions") {
        enable_questions(&mut data);
    }
    // `--asking id,id`: of the sample's questions only these agents wait, asked in this order.
    if let Some(ids) = flags
        .iter()
        .position(|f| f == "--asking")
        .and_then(|at| flags.get(at + 1))
    {
        keep_asking(&mut data, ids);
    }
    // Old copies of the code, to free.
    if flags.iter().any(|f| f == "--copies") {
        enable_copies(&mut data);
        if let Some(copies) = data.copies.as_mut() {
            copies.stop_finishes = true;
        }
    }
    // Several projects, with pins and colours.
    if flags.iter().any(|f| f == "--projects") {
        enable_projects(&mut data);
    }
    if flags.iter().any(|f| f == "--no-answers") {
        data.answers_supported = false;
    }
    if flags.iter().any(|f| f == "--no-workers") {
        data.workers_supported = false;
    }
    if flags.iter().any(|f| f == "--no-programs") {
        data.programs = None;
    }
    if flags.iter().any(|f| f == "--no-claude") {
        for p in data.programs.iter_mut().flatten() {
            if p.agent == AgentKind::Claude {
                p.source = ProgramSource::Missing;
                p.path = None;
                p.problem = Some("Not found. Install it or choose it here.".into());
            }
        }
    }
    if flags.iter().any(|f| f == "--program-failure") {
        for s in data.sessions.iter_mut().filter(|s| s.id == "ag-failed") {
            s.failure_reason =
                Some("claude was not found. Install it, or choose it in Settings.".into());
        }
    }
    if let Some(pos) = flags.iter().position(|f| f == "--suggest") {
        let kind = flags.get(pos + 1).map(String::as_str).unwrap_or("found");
        if let Some(answer) = sample_suggestion(kind) {
            data.suggest = FakeSuggest::Answer(answer);
        }
        if kind == "looking" {
            // Long enough for a screenshot of the field while it is still looking.
            data.suggest_delay = std::time::Duration::from_secs(600);
        }
    }
    if flags.iter().any(|f| f == "--no-updates") {
        data.update.supported = false;
    }
    let status = &mut data.update.status;
    if flags.iter().any(|f| f == "--update") {
        status.available = Some(offered());
    }
    if flags.iter().any(|f| f == "--update-downloading") {
        status.available = Some(offered());
        status.phase = UpdatePhase::Downloading;
        status.progress = Some(42);
    }
    if flags.iter().any(|f| f == "--update-failed") {
        status.available = Some(offered());
        status.error = Some("The password prompt was cancelled.".into());
    }
    if flags.iter().any(|f| f == "--update-blocked") {
        status.available = Some(offered());
        status.blocker = Some(
            "This copy of Switchyard was not installed from a package, so it cannot update itself."
                .into(),
        );
    }
    // Items can be changed, unless the screen is one of an older Core.
    if !flags.iter().any(|f| f == "--no-tickets") {
        enable_tickets(&mut data);
    }
    let core = FakeCore::start(&PathBuf::from(&path), data);
    eprintln!("fake core listening on {}", core.path().display());
    loop {
        std::thread::sleep(std::time::Duration::from_secs(3600));
    }
}

fn keep_asking(data: &mut FakeData, ids: &str) {
    let ids: Vec<&str> = ids.split(',').collect();
    for session in &mut data.sessions {
        let at = ids.iter().position(|id| *id == session.id);
        match (at, &mut session.question) {
            (Some(at), Some(question)) => {
                let before = 40 - at as i64 * 8;
                question.asked_at = chrono::Utc::now() - chrono::Duration::minutes(before);
            }
            (Some(_), None) => {}
            (None, _) => {
                if session.state == switchyard_proto::SessionState::WaitingOnMe {
                    session.state = switchyard_proto::SessionState::Running;
                    session.waiting_reason = None;
                    session.question = None;
                }
            }
        }
    }
}
