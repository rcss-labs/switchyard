//! Workspace operations against real git.

use serde_json::{json, Value};
use std::sync::Arc;
use switchyard_proto::{AgentKind, WorkerState};
use switchyard_runner::ops::{LocalBackend, Op, OpExecutor, RemoteBackend, Workspace};
use switchyard_runner::server::Executor;
use switchyard_runner::workers::WorkersAsk;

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
async fn a_branch_is_pushed_to_the_origin_of_its_repository() {
    let f = fixture();
    let root = f.dir.path().join("scratch");
    let path =
        f.ws.init_scratch(root.to_str().unwrap(), "o1")
            .await
            .unwrap();
    assert_eq!(f.ws.origin_url(&path).await.unwrap(), None);
    let git = |args: &[&str]| {
        let run = std::process::Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .current_dir(&path)
            .output()
            .unwrap();
        assert!(run.status.success(), "{args:?}: {run:?}");
        String::from_utf8(run.stdout).unwrap().trim().to_string()
    };
    let origin = f.dir.path().join("origin.git");
    git(&["init", "--bare", "-q", origin.to_str().unwrap()]);
    git(&["remote", "add", "origin", origin.to_str().unwrap()]);
    git(&["checkout", "-q", "-b", "work"]);
    git(&["commit", "-q", "--allow-empty", "-m", "x"]);
    assert_eq!(
        f.ws.origin_url(&path).await.unwrap().as_deref(),
        origin.to_str()
    );
    f.ws.push_branch(&path, "work").await.unwrap();
    let there = git(&["ls-remote", "origin", "refs/heads/work"]);
    assert!(there.starts_with(&git(&["rev-parse", "HEAD"])), "{there}");
}

#[tokio::test]
async fn forgetting_a_session_leaves_its_work_alone() {
    let f = fixture();
    let root = f.dir.path().join("scratch");
    let path =
        f.ws.init_scratch(root.to_str().unwrap(), "o1")
            .await
            .unwrap();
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
            data: None,
        })
    }
}

#[tokio::test]
async fn a_runner_that_does_not_know_an_operation_needs_an_update() {
    let ws = Workspace(Arc::new(switchyard_runner::ops::RemoteBackend(Arc::new(
        OlderRunner,
    ))));
    let e = ws.origin_url("/x").await.unwrap_err();
    assert!(e.0.contains("needs an update"), "{e}");
}

#[tokio::test]
async fn an_older_runner_knows_no_workers_and_that_is_no_error() {
    let ws = Workspace(Arc::new(RemoteBackend(Arc::new(OlderRunner))));
    let ask = WorkersAsk {
        id: "s".into(),
        agent: AgentKind::Claude,
        conversations: Vec::new(),
        alive: true,
        since: None,
        name: "n".into(),
        state: WorkerState::Running,
        started_at: chrono::Utc::now(),
        ended_at: None,
    };
    let found = ws.workers(ask.clone()).await.unwrap();
    assert!(!found.supported && found.workers.is_empty());
    assert_eq!(ws.worker(ask, "main").await.unwrap(), Default::default());
}

/// A Runner that only knows the removal that does not look at ignored files.
struct OldRunner(std::sync::Mutex<Vec<String>>);

#[async_trait::async_trait]
impl switchyard_runner::ops::OpCaller for OldRunner {
    async fn exec(&self, op: &str, _: Value) -> Result<Value, switchyard_proto::RpcError> {
        self.0.lock().unwrap().push(op.to_string());
        match op {
            "remove_worktree" => Ok(json!({})),
            _ => Err(switchyard_proto::RpcError {
                code: -32602,
                message: format!("bad op {op}: unknown variant `{op}`"),
                data: None,
            }),
        }
    }
}

#[tokio::test]
async fn an_older_runner_removes_no_worktree_without_force() {
    let runner = Arc::new(OldRunner(Default::default()));
    let ws = Workspace(Arc::new(RemoteBackend(runner.clone())));
    let why = ws.remove_worktree("/r", "/w", false).await.unwrap_err();
    assert_eq!(why.0, switchyard_runner::ops::NEEDS_UPDATE);
    assert_eq!(*runner.0.lock().unwrap(), ["remove_clean_worktree"]);
}
