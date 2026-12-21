use super::FakeData;
use crate::api_types::ConnectorStatus;
use chrono::{Duration, Utc};
use std::collections::BTreeMap;
use switchyard_proto::*;

fn rule(mode: RuleMode, approvable: bool) -> CapabilityRule {
    CapabilityRule { mode, approvable }
}

pub fn balanced() -> PolicyProfile {
    use Capability::*;
    use RuleMode::*;
    let rules = BTreeMap::from([
        (WorkspaceFiles, rule(Allow, false)),
        (LocalCommands, rule(Allow, false)),
        (FilesOutsideWorkspace, rule(Ask, true)),
        (GitPushOwnBranch, rule(Allow, false)),
        (OpenDraftPr, rule(Allow, false)),
        (MarkPrReady, rule(Ask, true)),
        (PushProtectedOrMerge, rule(Block, false)),
        (AwsRead, rule(Allow, false)),
        (AwsWriteNonprod, rule(Ask, true)),
        (AwsWriteProd, rule(Block, false)),
        (TerraformPlan, rule(Allow, false)),
        (TerraformApply, rule(Block, false)),
        (UseCredentialHelpers, rule(Allow, false)),
        (ReadRawSecrets, rule(Block, false)),
        (WriteBackComments, rule(Allow, false)),
        (NetworkOutsideAllowlist, rule(Ask, true)),
        (InstallSystemPackages, rule(Ask, true)),
    ]);
    PolicyProfile {
        name: "balanced".into(),
        rules,
        network_allowlist: vec!["github.com".into(), "registry.npmjs.org".into(), "crates.io".into()],
        protected_branches: vec!["main".into(), "release/*".into()],
        prod_aws_profiles: vec!["prod".into()],
        credential_bindings: vec!["aws-agent-readonly".into()],
    }
}

#[allow(clippy::too_many_arguments)]
fn session(
    id: &str,
    name: &str,
    agent: AgentKind,
    kind: WorkspaceKind,
    state: SessionState,
    reason: Option<WaitingReason>,
    branch: Option<&str>,
    source: Option<&str>,
    age_minutes: i64,
) -> Session {
    Session {
        id: id.into(),
        name: name.into(),
        source_item_id: source.map(str::to_string),
        agent,
        host: LOCAL_HOST.into(),
        workspace_kind: kind,
        path: match kind {
            WorkspaceKind::Scratch => format!("/home/dev/switchyard/scratch/{id}"),
            _ => format!("/home/dev/switchyard/worktrees/{id}"),
        },
        repo_path: (kind == WorkspaceKind::Worktree).then(|| "/home/dev/IdeaProjects/infra".to_string()),
        branch: branch.map(str::to_string),
        base_branch: branch.map(|_| "main".to_string()),
        graduated_to: None,
        tmux_target: format!("sy-{id}"),
        policy: "balanced".into(),
        overrides: BTreeMap::new(),
        state,
        waiting_reason: reason,
        pr_url: None,
        created_at: Utc::now() - Duration::minutes(age_minutes),
        ended_at: None,
        usage: TokenUsage {
            input_tokens: 182_400 - age_minutes as u64,
            output_tokens: 24_900,
            cache_read_tokens: 1_204_000,
            cache_write_tokens: 61_000,
            estimated_cost_usd: 2.37,
        },
    }
}

fn item(
    id: &str,
    source: SourceKind,
    external: &str,
    title: &str,
    status: &str,
    seen: bool,
    changes: &[&str],
    session: Option<&str>,
    age_minutes: i64,
) -> SourceItem {
    SourceItem {
        id: id.into(),
        source,
        external_id: external.into(),
        url: match source {
            SourceKind::Jira => format!("https://example.atlassian.net/browse/{external}"),
            SourceKind::Github => format!("https://github.com/rcss-labs/infra/pull/{}", external.trim_start_matches('#')),
            SourceKind::Slack => "https://example.slack.com/archives/C01/p1700000000".into(),
        },
        title: title.into(),
        body: format!("{title}.\n\nAcceptance criteria:\n- change is applied in dev only\n- rollback documented in the PR"),
        status: status.into(),
        seen,
        dismissed: false,
        changes: changes.iter().map(|c| c.to_string()).collect(),
        session_id: session.map(str::to_string),
        updated_at: Utc::now() - Duration::minutes(age_minutes),
    }
}

pub fn sample_data() -> FakeData {
    let mut data = FakeData::default();
    let docdb = session(
        "ag-docdb", "Move dev Mongo to DocumentDB", AgentKind::Claude, WorkspaceKind::Worktree,
        SessionState::WaitingOnMe, Some(WaitingReason::Approval),
        Some("DO-4631-dev-mongo-to-docdb"), Some("item-do-4631"), 42,
    );
    let flaky = session(
        "ag-flaky", "Fix flaky retry test", AgentKind::Codex, WorkspaceKind::Worktree,
        SessionState::WaitingOnMe, Some(WaitingReason::PlanReady),
        Some("gh-218-flaky-retry"), Some("item-gh-218"), 25,
    );
    let scratch = session(
        "ag-scratch", "Untitled agent", AgentKind::Claude, WorkspaceKind::Scratch,
        SessionState::Running, None, None, None, 9,
    );
    let certs = session(
        "ag-certs", "Rotate Jenkins agent certs", AgentKind::Claude, WorkspaceKind::Worktree,
        SessionState::Running, None, Some("DO-4702-rotate-agent-certs"), Some("item-do-4702"), 130,
    );
    let mut review = session(
        "ag-review", "Tighten S3 bucket policy", AgentKind::Claude, WorkspaceKind::Worktree,
        SessionState::Review, None, Some("DO-4655-s3-policy"), Some("item-do-4655"), 600,
    );
    review.pr_url = Some("https://github.com/rcss-labs/infra/pull/231".into());
    let done = session(
        "ag-done", "Bump pinned base images", AgentKind::Codex, WorkspaceKind::Worktree,
        SessionState::Done, None, Some("DO-4590-bump-images"), Some("item-do-4590"), 3000,
    );
    data.sessions = vec![docdb, flaky, scratch, certs, review, done];

    data.approvals = vec![
        Approval {
            id: "appr-1".into(),
            session_id: "ag-docdb".into(),
            capability: Capability::AwsWriteNonprod,
            detail: "aws docdb create-db-cluster --db-cluster-identifier dev-docdb --profile dev".into(),
            requested_at: Utc::now() - Duration::minutes(3),
            decision: None, answered_from: None, note: None, decided_at: None,
        },
        Approval {
            id: "appr-0".into(),
            session_id: "ag-docdb".into(),
            capability: Capability::NetworkOutsideAllowlist,
            detail: "curl https://docs.aws.amazon.com/documentdb/".into(),
            requested_at: Utc::now() - Duration::minutes(30),
            decision: Some(ApprovalDecision::Once),
            answered_from: Some(AnsweredFrom::Terminal),
            note: None,
            decided_at: Some(Utc::now() - Duration::minutes(29)),
        },
    ];

    data.inbox = vec![
        item("item-do-4631", SourceKind::Jira, "DO-4631", "Move dev Mongo to DocumentDB", "In Progress", true, &[], Some("ag-docdb"), 50),
        item("item-do-4702", SourceKind::Jira, "DO-4702", "Rotate Jenkins agent certs", "To Do", true, &[], Some("ag-certs"), 140),
        item("item-do-4710", SourceKind::Jira, "DO-4710", "Add alarm for DocumentDB CPU", "To Do", false, &["status: Backlog to To Do"], None, 12),
        item("item-do-4655", SourceKind::Jira, "DO-4655", "Tighten S3 bucket policy", "In Review", true, &[], Some("ag-review"), 700),
        item("item-do-4590", SourceKind::Jira, "DO-4590", "Bump pinned base images", "Done", true, &[], Some("ag-done"), 3100),
        item("item-gh-218", SourceKind::Github, "#218", "Fix flaky retry test", "open", true, &[], Some("ag-flaky"), 30),
        item("item-gh-240", SourceKind::Github, "#240", "Review request: terraform module for ECR", "review requested", false, &[], None, 75),
        item("item-sl-1", SourceKind::Slack, "C01/p1700", "Can someone look at the staging deploy failing on step 4?", "saved", false, &[], None, 200),
    ];
    let mut dismissed = item("item-gh-old", SourceKind::Github, "#198", "Old dependency bump", "open", true, &[], None, 9000);
    dismissed.dismissed = true;
    data.inbox.push(dismissed);

    data.hosts.push(Host {
        name: "build-box".into(),
        ssh_target: "dev@build-box.internal".into(),
        daemon_version: Some("0.1.0".into()),
        status: HostStatus::Connected,
    });
    data.hosts.push(Host {
        name: "gpu-lab".into(),
        ssh_target: "dev@gpu-lab.internal".into(),
        daemon_version: None,
        status: HostStatus::Disconnected,
    });

    data.settings = Settings {
        jira_base_url: "https://example.atlassian.net".into(),
        jira_email: "dev@example.com".into(),
        enabled_sources: vec![SourceKind::Jira, SourceKind::Github],
        ..Settings::default()
    };
    data.policies = vec![balanced()];
    data.repos = vec![RepoConfig {
        path: "/home/dev/IdeaProjects/infra".into(),
        default_base_branch: "main".into(),
        default_agent: AgentKind::Claude,
        default_policy: "balanced".into(),
        worktree_root: "/home/dev/switchyard/worktrees".into(),
    }];
    data.credentials = vec![CredentialBinding {
        name: "aws-agent-readonly".into(),
        kind: CredentialKind::AwsRole,
        reference: "arn:aws:iam::111111111111:role/agent-readonly".into(),
        ttl_seconds: 900,
        visibility: CredentialVisibility::HelperOnly,
        env_var: None,
        aws_source_profile: Some("admin".into()),
        aws_region: Some("eu-west-1".into()),
    }];
    data.rules = vec![
        RuleFile { scope: RuleScope::Global, path: "/home/dev/.claude/CLAUDE.md".into(), agent: AgentKind::Claude,
            content: "# Global rules\n\n- Conventional commits.\n- No secrets in the repo.\n".into() },
        RuleFile { scope: RuleScope::Repo, path: "/home/dev/IdeaProjects/infra/CLAUDE.md".into(), agent: AgentKind::Claude,
            content: "# infra\n\nTerraform runs in TerraDuckTel, never locally.\n".into() },
        RuleFile { scope: RuleScope::Repo, path: "/home/dev/IdeaProjects/infra/AGENTS.md".into(), agent: AgentKind::Codex,
            content: "# infra\n\nTerraform runs in TerraDuckTel, never locally.\n".into() },
    ];
    data.briefs.insert(
        "ag-docdb".into(),
        "# DO-4631 Move dev Mongo to DocumentDB\n\nSource: Jira DO-4631\n\n## Acceptance criteria\n- dev cluster is DocumentDB 5.0\n- connection string stored in Secrets Manager\n- rollback documented\n".into(),
    );
    data.plans.insert(
        "ag-flaky".into(),
        "# Plan\n\n1. Reproduce the failure with `cargo test retry -- --nocapture`.\n2. Replace the sleep with a paused clock.\n3. Run the suite ten times.\n".into(),
    );
    data.diffs.insert(
        "ag-docdb".into(),
        "diff --git a/dev/docdb.tf b/dev/docdb.tf\nnew file mode 100644\n--- /dev/null\n+++ b/dev/docdb.tf\n@@ -0,0 +1,6 @@\n+resource \"aws_docdb_cluster\" \"dev\" {\n+  cluster_identifier = \"dev-docdb\"\n+  engine             = \"docdb\"\n+  engine_version     = \"5.0.0\"\n+  master_username    = \"admin\"\n+}\n".into(),
    );
    data.notes = vec![Note {
        id: "note-1".into(),
        session_id: "ag-docdb".into(),
        kind: NoteKind::Decision,
        body: "Chose DocumentDB 5.0 over 4.0 for the dev cluster.".into(),
        exported: false,
        created_at: Utc::now() - Duration::minutes(20),
    }];
    data.connectors = Some(vec![
        ConnectorStatus { name: "jira".into(), configured: true },
        ConnectorStatus { name: "github".into(), configured: false },
        ConnectorStatus { name: "slack".into(), configured: false },
        ConnectorStatus { name: "op-service-account".into(), configured: false },
    ]);
    data.unpriced_models = Some(vec![]);
    data.usage_by_session = data
        .sessions
        .iter()
        .map(|s| (s.id.clone(), s.usage.clone()))
        .collect();
    data
}
