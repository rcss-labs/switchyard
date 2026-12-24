//! Which account an agent works in. Stand-in `aws`, `kubectl`, `gh` and `docker` in a home of
//! their own: the real ones are never called.

mod common;

use common::direct::{id_of, Rig};
use common::insight::{all_text, computer, home, put};
use serde_json::{json, Value};

const AWS: &str = r#"echo "$*" >> "$HOME/aws.log"
case "$1 $2" in
"configure list")
    printf 'NAME VALUE TYPE LOCATION\n'
    printf '   profile %s env AWS_PROFILE\n' "${AWS_PROFILE:-<not set>}"
    printf 'access_key ****MARKERKEYTAIL shared-credentials-file\n'
    printf '    region eu-west-1 config-file\n' ;;
"sts get-caller-identity")
    [ -f "$HOME/expired" ] && { echo 'Error loading SSO Token: Token has expired' >&2; exit 255; }
    echo '{"UserId":"AROAMARKERUSERID:s","Account":"123456789012",
           "Arn":"arn:aws:sts::123456789012:assumed-role/ops-readonly/sess-77"}' ;;
esac"#;

const KUBECTL: &str = r#"printf '{"current-context":"%s","contexts":[{"name":"x","context":{"cluster":"eu","namespace":"shop","user":"MARKERKUBEUSER"}}],"users":[{"user":{"token":"MARKERKUBETOKEN"}}]}' "$(cat "$HOME/context")""#;

const GH: &str = r#"printf '{"hosts":{"github.com":[{"active":true,"login":"sam-example","host":"github.com","token":"ghp_MARKERGHTOKEN0123456789"}]}}'"#;

const DOCKER: &str = "echo default";

const PROGRAMS: &[(&str, &str)] = &[
    ("aws", AWS),
    ("kubectl", KUBECTL),
    ("gh", GH),
    ("docker", DOCKER),
];

fn asked(rig: &Rig, what: &str) -> usize {
    let log = std::fs::read_to_string(home(rig).join("aws.log")).unwrap_or_default();
    log.lines().filter(|l| l.starts_with(what)).count()
}

async fn agent(rig: &mut Rig) -> String {
    let s = rig
        .create(json!({"kind": "scratch"}), json!({"first_prompt": "x"}))
        .await;
    id_of(&s)
}

async fn account(rig: &mut Rig, id: &str, params: Value) -> Value {
    let mut all = json!({"id": id});
    all.as_object_mut()
        .unwrap()
        .extend(params.as_object().unwrap().clone());
    rig.ok("sessions.account", all).await
}

/// The question at the start has been answered.
async fn known(rig: &mut Rig, id: &str) -> Value {
    for _ in 0..200 {
        let s = rig.ok("sessions.get", json!({"id": id})).await;
        if s["account"]["aws"]["state"].is_string() {
            return s["account"].clone();
        }
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    panic!("no account at the start");
}

#[tokio::test]
async fn sts_is_asked_once_at_the_start_and_not_again() {
    let mut rig = computer("export AWS_PROFILE=ops", PROGRAMS).await;
    put(&rig, "context", "staging");
    let ping = rig.ok("system.ping", json!({})).await;
    let capabilities = ping["capabilities"].as_array().unwrap();
    assert!(capabilities.contains(&json!("account")), "{ping}");
    let id = agent(&mut rig).await;
    let at_start = known(&mut rig, &id).await;
    assert_eq!(at_start["aws"]["account"], "123456789012", "{at_start}");
    // Nothing else is read while nobody looks.
    assert_eq!(at_start["kube"], Value::Null);
    let seen = account(&mut rig, &id, json!({})).await;
    assert_eq!(seen["aws"]["state"], "known");
    assert_eq!(seen["aws"]["account"], "123456789012");
    assert_eq!(seen["computer"], "this computer");
    account(&mut rig, &id, json!({"refresh": true})).await;
    assert_eq!(asked(&rig, "sts"), 1);
    // "Look again" asks on the click.
    account(&mut rig, &id, json!({"refresh": true, "ask_aws": true})).await;
    assert_eq!(asked(&rig, "sts"), 2);
}

#[tokio::test]
async fn sts_is_not_asked_when_the_setting_is_off() {
    let mut rig = computer("export AWS_PROFILE=ops", PROGRAMS).await;
    put(&rig, "context", "staging");
    rig.ok(
        "settings.save",
        json!({"settings": {"ask_aws_identity": false}}),
    )
    .await;
    let id = agent(&mut rig).await;
    let seen = account(&mut rig, &id, json!({})).await;
    assert_eq!(seen["aws"]["state"], "not_asked", "{seen}");
    assert_eq!(seen["aws"]["profile"], "ops");
    assert_eq!(seen["aws"]["region"], "eu-west-1");
    assert_eq!(asked(&rig, "sts"), 0);
}

#[tokio::test]
async fn sts_is_not_asked_without_any_sign_of_aws() {
    let mut rig = computer("", PROGRAMS).await;
    put(&rig, "context", "staging");
    let id = agent(&mut rig).await;
    let seen = account(&mut rig, &id, json!({"ask_aws": true})).await;
    assert_eq!(seen["aws"], Value::Null, "{seen}");
    assert_eq!(asked(&rig, ""), 0);
}

#[tokio::test]
async fn an_expired_login_is_a_state_not_an_error() {
    let mut rig = computer("export AWS_PROFILE=ops", PROGRAMS).await;
    put(&rig, "context", "staging");
    put(&rig, "expired", "");
    let id = agent(&mut rig).await;
    let at_start = known(&mut rig, &id).await;
    assert_eq!(at_start["aws"]["state"], "expired", "{at_start}");
    assert_eq!(at_start["aws"]["profile"], "ops");
}

#[tokio::test]
async fn the_role_name_is_taken_and_the_user_id_dropped() {
    let mut rig = computer("export AWS_PROFILE=ops", PROGRAMS).await;
    put(&rig, "context", "staging");
    let id = agent(&mut rig).await;
    let at_start = known(&mut rig, &id).await;
    assert_eq!(at_start["aws"]["principal"], "ops-readonly", "{at_start}");
    let all = format!("{at_start}{}", all_text(&rig.cfg.data_dir));
    assert!(!all.contains("AROAMARKERUSERID") && !all.contains("sess-77"));
}

#[tokio::test]
async fn a_printed_token_never_reaches_an_answer_or_a_file() {
    let shell = "export AWS_PROFILE=ops GH_TOKEN=ghp_MARKERGHTOKEN0123456789";
    let mut rig = computer(shell, PROGRAMS).await;
    put(&rig, "context", "staging");
    let id = agent(&mut rig).await;
    known(&mut rig, &id).await;
    let seen = account(&mut rig, &id, json!({"refresh": true})).await;
    assert_eq!(seen["github"]["login"], "sam-example", "{seen}");
    assert_eq!(seen["kube"]["namespace"], "shop");
    assert_eq!(seen["docker_context"], "default");
    let session = rig.ok("sessions.get", json!({"id": id})).await;
    let all = format!("{seen}{session}{}", all_text(&rig.cfg.data_dir));
    for secret in ["MARKERGHTOKEN", "MARKERKUBE", "MARKERKEYTAIL"] {
        assert!(!all.contains(secret), "{secret} got out");
    }
}

#[tokio::test]
async fn a_switched_kube_context_is_seen_at_the_next_read() {
    let mut rig = computer("", PROGRAMS).await;
    put(&rig, "context", "staging");
    let id = agent(&mut rig).await;
    let seen = account(&mut rig, &id, json!({})).await;
    assert_eq!(seen["kube"]["context"], "staging", "{seen}");
    put(&rig, "context", "production");
    let seen = account(&mut rig, &id, json!({"refresh": true})).await;
    assert_eq!(seen["kube"]["context"], "production");
}

#[tokio::test]
async fn a_switchyard_credential_is_named_as_the_source() {
    let mut rig = computer("", PROGRAMS).await;
    put(&rig, "context", "staging");
    for binding in [
        json!({"name": "ops-role", "kind": "aws_role", "reference": "arn:aws:iam::123456789012:role/ops", "ttl_seconds": 900,
               "aws_source_profile": "base", "aws_region": "eu-west-1"}),
        json!({"name": "git:github.com", "kind": "env", "reference": "NOWHERE",
               "ttl_seconds": 900}),
    ] {
        rig.ok("credentials.save", json!({"binding": binding}))
            .await;
    }
    let id = agent(&mut rig).await;
    let at_start = known(&mut rig, &id).await;
    assert_eq!(at_start["aws"]["profile"], "ops-role", "{at_start}");
    assert_eq!(at_start["aws"]["source"], "Switchyard credential ops-role");
    let seen = account(&mut rig, &id, json!({})).await;
    assert_eq!(
        seen["github"]["source"],
        "Switchyard credential git:github.com"
    );
}

#[tokio::test]
async fn the_preview_asks_nothing_of_aws_by_itself() {
    let mut rig = computer("export AWS_PROFILE=ops", PROGRAMS).await;
    put(&rig, "context", "staging");
    let seen = rig.ok("accounts.preview", json!({})).await;
    assert_eq!(seen["aws"]["state"], "not_asked", "{seen}");
    assert_eq!(seen["kube"]["context"], "staging");
    assert_eq!(asked(&rig, "sts"), 0);
    let seen = rig.ok("accounts.preview", json!({"ask_aws": true})).await;
    assert_eq!(seen["aws"]["account"], "123456789012");
}

#[tokio::test]
async fn an_answer_of_aws_keeps_its_own_time() {
    let mut rig = computer("export AWS_PROFILE=ops", PROGRAMS).await;
    put(&rig, "context", "staging");
    let id = agent(&mut rig).await;
    let at_start = known(&mut rig, &id).await;
    let asked_at = at_start["aws"]["asked_at"].clone();
    assert!(asked_at.is_string(), "{at_start}");
    tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    let again = account(&mut rig, &id, json!({"refresh": true})).await;
    assert_eq!(again["aws"]["asked_at"], asked_at, "{again}");
    assert_ne!(again["read_at"], at_start["read_at"]);
    let asked = account(&mut rig, &id, json!({"ask_aws": true})).await;
    assert_ne!(asked["aws"]["asked_at"], asked_at, "{asked}");
}

const HANGS: &str = "sleep 30";

#[tokio::test]
async fn the_whole_answer_ends_within_twelve_seconds() {
    let mut rig = computer(
        "export AWS_PROFILE=ops",
        &[
            ("aws", HANGS),
            ("kubectl", HANGS),
            ("gh", HANGS),
            ("docker", HANGS),
            (
                "git",
                "[ \"$1\" = config ] && sleep 30; exec /usr/bin/git \"$@\"",
            ),
        ],
    )
    .await;
    rig.ok(
        "settings.save",
        json!({"settings": {"ask_aws_identity": false}}),
    )
    .await;
    let id = agent(&mut rig).await;
    // The tools are being asked at the same time, and hang too.
    rig.ok("sessions.toolbox", json!({"id": id})).await;
    let started = std::time::Instant::now();
    let seen = account(&mut rig, &id, json!({"ask_aws": true})).await;
    assert!(started.elapsed().as_secs() < 12, "{:?}", started.elapsed());
    assert_eq!(seen["aws"]["state"], "no_answer", "{seen}");
}

#[tokio::test]
async fn a_broken_kept_account_is_said_once() {
    let mut rig = computer("export AWS_PROFILE=ops", PROGRAMS).await;
    put(&rig, "context", "staging");
    let id = agent(&mut rig).await;
    known(&mut rig, &id).await;
    rig.stop_core().await;
    let file = rig
        .cfg
        .data_dir
        .join("sessions")
        .join(&id)
        .join("account.json");
    std::fs::write(file, "not json").unwrap();
    rig.start_core().await;
    let first = account(&mut rig, &id, json!({})).await;
    assert!(first["notes"].to_string().contains("set aside"), "{first}");
    let second = account(&mut rig, &id, json!({})).await;
    assert!(!second.to_string().contains("set aside"), "{second}");
}
