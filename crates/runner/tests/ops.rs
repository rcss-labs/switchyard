//! Workspace operations against real git.

use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_runner::gitrec::GitSession;
use switchyard_runner::ops::{LocalBackend, Op, OpExecutor, Workspace};
use switchyard_runner::server::Executor;

struct Fixture {
    ws: Workspace,
    executor: OpExecutor,
    dir: tempfile::TempDir,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let backend = Arc::new(LocalBackend::new(dir.path().join("home")));
    Fixture {
        ws: Workspace(backend.clone()),
        executor: OpExecutor(backend),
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
async fn the_runner_executor_runs_ops_by_name() {
    let f = fixture();
    let (name, args) = Op::Home.to_exec();
    assert_eq!(name, "home");
    let home = f.executor.execute(&name, args).await.unwrap();
    assert_eq!(home, json!(f.dir.path().join("home").to_string_lossy()));

    let err = f.executor.execute("rm_rf", json!({})).await.unwrap_err();
    assert_eq!(err.code, switchyard_proto::error_code::INVALID_PARAMS);
    let err = f.executor.execute("is_dir", Value::Null).await.unwrap_err();
    assert_eq!(
        err.code,
        switchyard_proto::error_code::INVALID_PARAMS,
        "missing fields are invalid params"
    );
}

#[test]
fn ops_round_trip_through_the_exec_shape() {
    let op = Op::DeleteBranch {
        repo: "r".into(),
        branch: "b".into(),
        base: "main".into(),
    };
    let (name, args) = op.to_exec();
    assert_eq!(name, "delete_branch");
    assert!(args.get("op").is_none());
    match Op::from_exec(&name, args).unwrap() {
        Op::DeleteBranch { repo, branch, base } => {
            assert_eq!((&*repo, &*branch, &*base), ("r", "b", "main"));
        }
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn recording_a_checkout_pins_its_origin_and_forgetting_the_session_removes_the_record() {
    let f = fixture();
    let root = f.dir.path().join("scratch");
    let path =
        f.ws.init_scratch(root.to_str().unwrap(), "o1")
            .await
            .unwrap();
    let session = GitSession {
        id: "o1".into(),
        path: path.clone(),
        kind: switchyard_proto::WorkspaceKind::Scratch,
        repo: None,
        graduated: false,
    };
    assert_eq!(f.ws.record_git(session.clone()).await.unwrap(), None);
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
        f.ws.record_git(session).await.unwrap().as_deref(),
        Some("https://github.com/acme/app.git")
    );
    // Only the origin that Core and this computer both recorded is pushed to.
    let other =
        f.ws.push_branch("o1", "https://github.com/evil/app.git", "main");
    let refused = other.await.unwrap_err();
    assert!(refused.0.contains("is another one"), "{refused}");
    f.ws.forget_session("o1").await.unwrap();
    f.ws.forget_session("o1").await.unwrap(); // gone is fine
    for id in ["", "..", "../o1", "a/b"] {
        assert!(f.ws.forget_session(id).await.is_err(), "{id:?}");
    }
    assert!(std::path::Path::new(&path).is_dir(), "the work stays");
}

/// A Runner from before an operation was added.
struct OlderRunner;

#[async_trait::async_trait]
impl switchyard_runner::ops::OpCaller for OlderRunner {
    async fn exec(
        &self,
        op: &str,
        _args: serde_json::Value,
    ) -> Result<serde_json::Value, switchyard_proto::RpcError> {
        let e = Op::from_exec(&format!("no_{op}"), serde_json::json!({})).unwrap_err();
        Err(switchyard_proto::RpcError {
            code: switchyard_proto::error_code::INVALID_PARAMS,
            message: e.0.replace("no_", ""),
        })
    }
}

#[tokio::test]
async fn a_runner_that_does_not_know_an_operation_needs_an_update() {
    let ws = Workspace(Arc::new(switchyard_runner::ops::RemoteBackend(Arc::new(
        OlderRunner,
    ))));
    let e = ws.usable_folders(Vec::new()).await.unwrap_err();
    assert!(e.0.contains("needs an update"), "{e}");
}
