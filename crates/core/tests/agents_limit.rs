//! Agents that agents open on Core's computer: at most 10 opened in 10 minutes, and at most 20
//! that are not over. The owner, who opens from an app or a shell, is never limited.

mod common;

use common::direct::{id_of, rig, Rig};
use common::Client;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use switchyard_proto::{error_code, OpenedBy, Session, SessionState};

const TWENTY_OPEN: &str = "Agents on this computer already have 20 open agents that they opened. \
     Go on with those, or ask the owner to open one in Switchyard.";
const TEN_IN_TEN_MINUTES: &str =
    "Agents on this computer opened 10 agents in the last 10 minutes. \
     Go on without a new one, or ask the owner to open it in Switchyard.";

/// Sends one request line to Core from a process of its own: a child of a run is below it.
const SEND: &str = r#"$s=IO::Socket::UNIX->new(Peer=>$ARGV[0]) or die; print $s "$ARGV[1]\n"; alarm 20; print scalar <$s>"#;

/// Stores `count` agents that the planner agent opened, all not over.
fn store_opened_here(rig: &Rig, base: &Session, count: usize) {
    let store = rig.store();
    for n in 0..count {
        let mut opened = base.clone();
        opened.id = format!("opened-by-agent-{n}");
        opened.opened_by = Some(OpenedBy {
            agent: Some("planner".into()),
            host: "local".into(),
        });
        store.upsert_session(&opened).unwrap();
    }
}

fn opening(opener: &str) -> Value {
    json!({"opener": opener, "workspace": {"kind": "scratch"}})
}

fn refused(answer: &Value) -> (i64, String) {
    let error = &answer["error"];
    let code = error["code"].as_i64().unwrap_or_else(|| panic!("{answer}"));
    (code, error["message"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn agents_here_open_at_most_10_agents_in_10_minutes() {
    let mut rig = rig().await;
    let opener = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let said = (error_code::CONFLICT, TEN_IN_TEN_MINUTES.to_string());
    let socket = rig.cfg.socket_path.clone();
    // All at once: none of them may pass the count together with another.
    let calls: Vec<_> = (0..16)
        .map(|_| {
            let socket = socket.clone();
            let asked = opening(&opener);
            tokio::spawn(async move {
                let mut client = Client::connect(&socket).await;
                client.call(1, "agents.open", asked).await
            })
        })
        .collect();
    let mut taken = 0;
    for call in calls {
        let answer = call.await.unwrap();
        match answer.get("error") {
            None => taken += 1,
            Some(_) => assert_eq!(refused(&answer), said),
        }
    }
    assert_eq!(taken, 10, "agents that agents opened here");
    assert_eq!(rig.store().list_sessions().unwrap().len(), 11);

    // A refused call does not count: after these the ten of the start still age out.
    for _ in 0..6 {
        let answer = rig.client.call(1, "agents.open", opening(&opener)).await;
        assert_eq!(refused(&answer), said, "the 11th");
    }
    let clock = rig.cfg.clock_ahead.clone();
    clock.fetch_add(601, Ordering::SeqCst);
    let answer = rig.client.call(1, "agents.open", opening(&opener)).await;
    assert!(answer.get("error").is_none(), "after ten minutes: {answer}");
}

#[tokio::test]
async fn agents_here_have_at_most_20_open_agents() {
    let mut rig = rig().await;
    let opener = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    let store = rig.store();
    let base: Session = serde_json::from_value(rig.session(&opener).await).unwrap();
    for n in 0..20 {
        let mut opened = base.clone();
        opened.id = format!("opened-by-agent-{n}");
        opened.opened_by = Some(OpenedBy {
            agent: Some("planner".into()),
            host: "local".into(),
        });
        store.upsert_session(&opened).unwrap();
    }
    let answer = rig.client.call(1, "agents.open", opening(&opener)).await;
    assert_eq!(
        refused(&answer),
        (error_code::CONFLICT, TWENTY_OPEN.to_string()),
        "the 21st"
    );

    let mut one = store.get_session("opened-by-agent-0").unwrap().unwrap();
    one.state = SessionState::Done;
    store.upsert_session(&one).unwrap();
    let answer = rig.client.call(1, "agents.open", opening(&opener)).await;
    assert!(answer.get("error").is_none(), "one is over: {answer}");
}

#[tokio::test]
async fn a_retry_by_an_agent_counts_toward_the_twenty() {
    let mut rig = rig().await;
    let opener = id_of(
        &rig.scratch(json!({"agent": "claude", "name": "planner"}))
            .await,
    );
    let base: Session = serde_json::from_value(rig.session(&opener).await).unwrap();
    store_opened_here(&rig, &base, 20);
    let mut failed = base.clone();
    failed.id = "failed-by-agent".into();
    failed.state = SessionState::Failed;
    failed.opened_by = Some(OpenedBy {
        agent: Some("planner".into()),
        host: "local".into(),
    });
    rig.store().upsert_session(&failed).unwrap();

    // The test process is the planner's run, so its child is a process of that agent.
    let _run = rig.yard(&opener).await;
    let request = json!({"jsonrpc": "2.0", "id": 1, "method": "sessions.retry",
        "params": {"id": "failed-by-agent"}});
    let mut perl = std::process::Command::new("perl");
    perl.args(["-MIO::Socket::UNIX", "-e", SEND])
        .arg(&rig.cfg.socket_path)
        .arg(request.to_string());
    let said = tokio::task::spawn_blocking(move || perl.output().unwrap())
        .await
        .unwrap();
    let answer: Value = serde_json::from_slice(&said.stdout).unwrap();
    assert_eq!(
        refused(&answer),
        (error_code::CONFLICT, TWENTY_OPEN.to_string()),
        "the retry by an agent"
    );

    // The owner is not held to the twenty: its retry is not refused for it.
    let answer = rig
        .client
        .call(1, "sessions.retry", json!({"id": "failed-by-agent"}))
        .await;
    let said = answer["error"]["message"].as_str().unwrap_or_default();
    assert_ne!(said, TWENTY_OPEN, "the owner's retry: {answer}");
}

#[tokio::test]
async fn the_owners_openings_do_not_use_up_the_ten_of_agents() {
    let mut rig = rig().await;
    let opener = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    for _ in 0..10 {
        rig.ok(
            "sessions.create",
            json!({"workspace": {"kind": "scratch"}, "name": "t"}),
        )
        .await;
    }
    for _ in 0..10 {
        let answer = rig.client.call(1, "agents.open", opening(&opener)).await;
        assert!(
            answer.get("error").is_none(),
            "an agent after the owner: {answer}"
        );
    }
}

#[tokio::test]
async fn the_owner_is_never_limited_by_the_agents_limit() {
    let mut rig = rig().await;
    let opener = id_of(&rig.scratch(json!({"agent": "claude"})).await);
    for _ in 0..10 {
        rig.ok("agents.open", opening(&opener)).await;
    }
    for _ in 0..25 {
        let answer = rig
            .client
            .call(
                1,
                "sessions.create",
                json!({"workspace": {"kind": "scratch"}, "name": "t"}),
            )
            .await;
        assert!(
            answer.get("error").is_none(),
            "the owner was refused: {answer}"
        );
    }
}

#[tokio::test]
async fn the_owner_opening_from_a_shell_that_kept_a_finished_agents_id_is_not_limited() {
    let mut rig = rig().await;
    let opener = id_of(
        &rig.scratch(json!({"agent": "claude", "name": "planner"}))
            .await,
    );
    let store = rig.store();
    let mut finished = store.get_session(&opener).unwrap().unwrap();
    finished.state = SessionState::Done;
    store.upsert_session(&finished).unwrap();
    for _ in 0..11 {
        let answer = rig.client.call(1, "agents.open", opening(&opener)).await;
        assert!(
            answer.get("error").is_none(),
            "an opening of the owner: {answer}"
        );
    }
    let opened: Vec<Session> = rig
        .store()
        .list_sessions()
        .unwrap()
        .into_iter()
        .filter(|s| s.id != opener)
        .collect();
    assert_eq!(opened.len(), 11);
    for session in opened {
        assert_eq!(
            session.opened_by,
            Some(OpenedBy {
                agent: None,
                host: "local".into()
            }),
            "{}",
            session.id
        );
    }
}
