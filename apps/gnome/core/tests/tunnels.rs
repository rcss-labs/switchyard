//! Tunnels: what a row says and does, and when the list is read.

mod common;

use app_core::testing::{sample_data, sample_tools, FakeData};
use app_core::tunnels;
use chrono::{DateTime, FixedOffset};
use common::*;
use serde_json::json;
use std::time::Duration;
use switchyard_proto::Event;

const FIXTURE: &str = include_str!("../../../../crates/core/tests/fixtures/tunnels.json");

fn read() -> tunnels::Read {
    tunnels::read(serde_json::from_str(FIXTURE).unwrap()).unwrap()
}

fn now() -> DateTime<FixedOffset> {
    DateTime::parse_from_rfc3339("2026-12-24T09:42:00+02:00").unwrap()
}

#[test]
fn a_row_says_where_it_leads_and_how_it_is() {
    let t = read();
    let db = &t.open[0];
    assert_eq!(tunnels::name(db), "orders db");
    assert_eq!(
        tunnels::route(db),
        "127.0.0.1:15432 \u{2192} db.internal:5432 through build-box"
    );
    assert_eq!(t.state_words(db, now()), "open since 09:40");
    assert_eq!(t.state_words(&t.open[1], now()), "connecting");
    assert_eq!(
        t.state_words(&t.open[2], now()),
        "reconnecting, try 2 of 5 \u{b7} Connection reset by peer"
    );
    assert_eq!(
        t.state_words(&t.open[3], now()),
        "lost \u{b7} ssh: connect to host gpu-box port 22: Operation timed out"
    );
    assert_eq!(
        tunnels::name(&t.open[1]),
        "127.0.0.1:3000 through build-box"
    );
}

#[test]
fn open_is_for_web_ports_and_the_agent_is_told_the_address() {
    let t = read();
    assert_eq!(tunnels::web_url(&t.open[0]), None, "a database");
    assert_eq!(tunnels::web_url(&t.open[1]), None, "not open yet");
    let mut web = t.open[1].clone();
    web.state = switchyard_proto::tunnels::TunnelState::Open;
    assert_eq!(
        tunnels::web_url(&web).as_deref(),
        Some("http://127.0.0.1:3000/")
    );
    web.target_port = 443;
    web.local_port = Some(8443);
    assert_eq!(
        tunnels::web_url(&web).as_deref(),
        Some("https://127.0.0.1:8443/")
    );
    assert_eq!(
        tunnels::address(&t.open[0]).as_deref(),
        Some("127.0.0.1:15432")
    );
    assert_eq!(
        tunnels::telling(&t.open[0]).as_deref(),
        Some("orders db is reachable at 127.0.0.1:15432.")
    );
}

#[test]
fn a_new_tunnel_is_checked_as_core_checks_it() {
    let open = tunnels::check("build-box", " db.internal ", "5432", "", "orders").unwrap();
    assert_eq!(open.target_host.as_deref(), Some("db.internal"));
    assert_eq!((open.target_port, open.local_port), (5432, None));
    assert_eq!(open.name.as_deref(), Some("orders"));
    let at = tunnels::check("build-box", "", "80", "8080", "").unwrap();
    assert_eq!(
        (at.target_host, at.local_port, at.name),
        (None, Some(8080), None)
    );
    for (host, target, port, local) in [
        ("", "x", "1", ""),
        ("h", "-oProxy", "1", ""),
        ("h", "a b", "1", ""),
        ("h", "a;b", "1", ""),
        ("h", "x", "0", ""),
        ("h", "x", "65536", ""),
        ("h", "x", "", ""),
        ("h", "x", "1", "abc"),
    ] {
        assert!(
            tunnels::check(host, target, port, local, "").is_err(),
            "{host} {target} {port} {local}"
        );
    }
}

#[test]
fn a_state_of_a_later_core_is_shown_by_its_word() {
    let t = tunnels::read(json!({"open": [{"id": "t", "host": "h", "target_host": "x",
        "target_port": 1, "state": "half_open"}], "earlier": []}))
    .unwrap();
    assert_eq!(t.state_words(&t.open[0], now()), "half open");
}

fn data() -> FakeData {
    let mut data = sample_data();
    sample_tools(&mut data);
    data
}

fn lists(r: &Rig) -> usize {
    let called = r.core.methods_called();
    called.iter().filter(|m| *m == "tunnels.list").count()
}

#[test]
fn the_list_is_read_at_the_connection_and_after_a_change_but_not_while_away() {
    let r = rig(data());
    start_and_load(&r);
    wait_for_state(&r.controller, "tunnels", |s| s.tunnels.is_some());
    let before = lists(&r);
    r.core.push_event(&Event::TunnelsChanged {});
    wait_until("read again", || lists(&r) == before + 1);
    r.controller.set_away(true);
    r.core.push_event(&Event::TunnelsChanged {});
    std::thread::sleep(Duration::from_millis(150));
    assert_eq!(lists(&r), before + 1);
    r.controller.set_away(false);
    wait_until("read on return", || lists(&r) == before + 2);
}

#[test]
fn an_older_core_has_no_tunnels() {
    let r = rig(sample_data());
    start_and_load(&r);
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(lists(&r), 0);
    assert!(!tunnels::supported(&r.controller.snapshot().capabilities));
}

#[test]
fn an_open_row_says_why_and_a_try_without_a_number_says_whom_it_waits_for() {
    let mut value: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    value["open"][0]["reason"] = "db.internal:5432 refused the connection at 14:02".into();
    value["open"][2].as_object_mut().unwrap().remove("tries");
    value["open"][2].as_object_mut().unwrap().remove("reason");
    let t = tunnels::read(value).unwrap();
    assert_eq!(
        t.state_words(&t.open[0], now()),
        "open since 09:40 \u{b7} db.internal:5432 refused the connection at 14:02"
    );
    let host = t.open[2].host.clone();
    assert_eq!(
        t.state_words(&t.open[2], now()),
        format!("waits for the connection to {host}")
    );
}

#[test]
fn a_tunnel_is_found_by_host_and_target() {
    let t = read();
    let found = tunnels::find(&t, "build-box", None, 0);
    assert!(found.is_none());
    let db = tunnels::find(&t, "build-box", Some("db.internal"), 5432).unwrap();
    assert_eq!(db.id, t.open[0].id);
}

#[test]
fn a_name_has_at_most_a_hundred_characters() {
    let long = "a".repeat(101);
    assert!(tunnels::check("build-box", "", "80", "", &long).is_err());
    assert!(tunnels::check("build-box", "", "80", "", &"a".repeat(100)).is_ok());
}

#[test]
fn a_typed_ssh_host_is_checked() {
    for host in ["me@box.example", "ssh://me@box:2222", "build-box"] {
        assert!(tunnels::check(host, "", "80", "", "").is_ok(), "{host}");
    }
    for host in ["-oProxyCommand=x", "a b", "box;reboot", "$(x)"] {
        let why = tunnels::check(host, "", "80", "", "").unwrap_err();
        assert!(why.contains("SSH host"), "{host}: {why}");
    }
}
