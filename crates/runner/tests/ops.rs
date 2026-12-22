//! Workspace operations against real git and a private tmux server.

use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_runner::ops::{LocalBackend, Op, OpExecutor, TmuxNew, Workspace};
use switchyard_runner::server::Executor;
use switchyard_workspace::tmux::Tmux;

fn tmux() -> Tmux {
    let name = format!("swy-ops-{}-{}", std::process::id(), rand());
    let mut t = Tmux::new(name);
    if let Some(p) = switchyard_runner::tools::locate("tmux") {
        t = t.with_binary(p.to_string_lossy());
    }
    t
}

fn rand() -> u32 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .subsec_nanos()
}

struct Fixture {
    ws: Workspace,
    executor: OpExecutor,
    tmux: Tmux,
    dir: tempfile::TempDir,
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = self.tmux.kill_server();
    }
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let tmux = tmux();
    let backend = Arc::new(LocalBackend::new(tmux.clone(), dir.path().join("home")));
    Fixture {
        ws: Workspace(backend.clone()),
        executor: OpExecutor(backend),
        tmux,
        dir,
    }
}

#[tokio::test]
async fn scratch_folders_are_created_and_discarded() {
    let f = fixture();
    let root = f.dir.path().join("scratch");
    let path =
        f.ws.init_scratch(root.to_str().unwrap(), "abc")
            .await
            .unwrap();
    assert!(std::path::Path::new(&path).join(".git").is_dir());
    f.ws.discard_scratch(root.to_str().unwrap(), &path)
        .await
        .unwrap();
    assert!(!std::path::Path::new(&path).exists());
    // Discarding something outside the scratch root is refused.
    let err =
        f.ws.discard_scratch(root.to_str().unwrap(), f.dir.path().to_str().unwrap())
            .await
            .unwrap_err();
    assert!(!err.0.is_empty());
}

#[tokio::test]
async fn files_are_only_written_inside_a_switchyard_directory() {
    let f = fixture();
    let ok = f.dir.path().join("w/.switchyard/plan.md");
    f.ws.write_file(ok.to_str().unwrap(), "# plan", 0o600)
        .await
        .unwrap();
    assert_eq!(
        f.ws.read_file(ok.to_str().unwrap())
            .await
            .unwrap()
            .as_deref(),
        Some("# plan")
    );
    assert_eq!(
        f.ws.read_file(f.dir.path().join("w/.switchyard/none").to_str().unwrap())
            .await
            .unwrap(),
        None
    );
    for bad in [
        f.dir.path().join("w/evil.txt"),
        f.dir.path().join("w/.switchyard/../evil.txt"),
        f.dir.path().join("w/.switchyard/sub/deep.txt"),
    ] {
        assert!(
            f.ws.write_file(bad.to_str().unwrap(), "x", 0o600)
                .await
                .is_err(),
            "{bad:?}"
        );
        assert!(
            f.ws.read_file(bad.to_str().unwrap()).await.is_err(),
            "{bad:?}"
        );
    }
    assert!(f
        .ws
        .write_file("relative/.switchyard/x", "x", 0o600)
        .await
        .is_err());
}

#[tokio::test]
async fn tmux_sessions_run_report_and_die() {
    let f = fixture();
    let spec = TmuxNew {
        name: "sy-t1".into(),
        cwd: f.dir.path().to_string_lossy().into(),
        env: [("SY_TEST".to_string(), "hello".to_string())].into(),
        argv: vec!["sh".into(), "-c".into(), "echo $SY_TEST; sleep 30".into()],
    };
    f.ws.tmux_new(spec).await.unwrap();
    assert!(f.ws.tmux_exists("sy-t1").await.unwrap());
    let mut screen = String::new();
    for _ in 0..50 {
        screen = f.ws.tmux_capture("sy-t1", 0).await.unwrap();
        if screen.contains("hello") {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(screen.contains("hello"), "{screen}");
    assert_eq!(
        f.ws.tmux_status("sy-t1").await.unwrap().map(|s| s.dead),
        Some(false)
    );
    assert!(f
        .ws
        .tmux_list()
        .await
        .unwrap()
        .contains(&"sy-t1".to_string()));
    f.ws.tmux_kill("sy-t1").await.unwrap();
    assert_eq!(f.ws.tmux_status("sy-t1").await.unwrap(), None);
}

#[tokio::test]
async fn the_runner_executor_runs_ops_by_name() {
    let f = fixture();
    let (name, args) = Op::Home.to_exec();
    assert_eq!(name, "home");
    let home = f.executor.execute(&name, args).await.unwrap();
    assert_eq!(home, json!(f.dir.path().join("home").to_string_lossy()));

    let err = f.executor.execute("rm_rf", json!({})).await.unwrap_err();
    assert_eq!(err.code, switchyard_proto::error_code::INVALID_PARAMS);
    let err = f
        .executor
        .execute("tmux_kill", Value::Null)
        .await
        .unwrap_err();
    assert_eq!(
        err.code,
        switchyard_proto::error_code::INVALID_PARAMS,
        "missing fields are invalid params"
    );
}

#[test]
fn ops_round_trip_through_the_exec_shape() {
    let op = Op::TmuxAnswer {
        name: "n".into(),
        decision: switchyard_proto::ApprovalDecision::Once,
        detail: Some("d".into()),
    };
    let (name, args) = op.to_exec();
    assert_eq!(name, "tmux_answer");
    assert!(args.get("op").is_none());
    match Op::from_exec(&name, args).unwrap() {
        Op::TmuxAnswer { name, detail, .. } => {
            assert_eq!(name, "n");
            assert_eq!(detail.as_deref(), Some("d"));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_origin_url_of_a_checkout_is_read_for_remote_sessions() {
    let f = fixture();
    let root = f.dir.path().join("scratch");
    let path =
        f.ws.init_scratch(root.to_str().unwrap(), "o1")
            .await
            .unwrap();
    assert_eq!(f.ws.origin_url(&path).await.unwrap(), None);
    let git = |args: &[&str]| {
        assert!(std::process::Command::new("git")
            .args(args)
            .current_dir(&path)
            .status()
            .unwrap()
            .success())
    };
    git(&["remote", "add", "origin", "https://github.com/acme/app.git"]);
    assert_eq!(
        f.ws.origin_url(&path).await.unwrap().as_deref(),
        Some("https://github.com/acme/app.git")
    );
}
