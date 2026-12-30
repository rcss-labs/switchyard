use super::FakeData;
use crate::api_types::Credential;
use chrono::{Duration, Utc};
use switchyard_proto::*;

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
        progress: None,
        engines: Vec::new(),
        switching: None,
        on_limit: None,
        circles: None,
        circles_quiet: false,
        routine: None,
        collisions: 0,
        limit_stop: None,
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
        repo_path: (kind == WorkspaceKind::Worktree)
            .then(|| "/home/dev/IdeaProjects/infra".to_string()),
        branch: branch.map(str::to_string),
        base_branch: branch.map(|_| "main".to_string()),
        graduated_to: None,
        tmux_target: String::new(),
        state,
        waiting_reason: reason,
        pr_url: None,
        pull_needs_you: false,
        failure_reason: None,
        conversation_id: None,
        earlier_conversations: vec![],
        agent_started: true,
        remote_control: false,
        terminal: TerminalStatus::None,
        interruption: None,
        last_message: None,
        question: None,
        pinned: false,
        last_event_at: None,
        other_agents: vec![],
        opened_by: None,
        created_at: Utc::now() - Duration::minutes(age_minutes),
        ended_at: None,
        usage: TokenUsage {
            input_tokens: 182_400 - age_minutes as u64,
            output_tokens: 24_900,
            cache_read_tokens: 1_204_000,
            cache_write_tokens: 61_000,
            estimated_cost_usd: 2.37,
            unpriced_models: vec![],
        },
        copy_removed_at: Default::default(),
        files: None,
        running: 0,
        account: None,
    }
}

#[allow(clippy::too_many_arguments)]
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
            SourceKind::Aws => "https://eu-west-1.console.aws.amazon.com/cloudwatch/home".into(),
            SourceKind::Yumdrake => format!(
                "https://yum.acme.example/runs/{}",
                external.rsplit('/').next().unwrap_or_default()
            ),
        },
        title: title.into(),
        body: format!("{title}.\n\nAcceptance criteria:\n- change is applied in dev only\n- rollback documented in the PR"),
        status: status.into(),
        seen,
        dismissed: false,
        changes: changes.iter().map(|c| c.to_string()).collect(),
        session_id: session.map(str::to_string),
        updated_at: Utc::now() - Duration::minutes(age_minutes),
        detail: None,
    }
}

pub fn sample_data() -> FakeData {
    let mut data = FakeData::default();
    // Agents run in the app's own terminals: a Core without this cannot run them at all.
    data.direct_terminal = true;
    let docdb = session(
        "ag-docdb",
        "Move dev Mongo to DocumentDB",
        AgentKind::Claude,
        WorkspaceKind::Worktree,
        SessionState::WaitingOnMe,
        Some(WaitingReason::Terminal),
        Some("DO-4631-dev-mongo-to-docdb"),
        Some("item-do-4631"),
        42,
    );
    let flaky = session(
        "ag-flaky",
        "Fix flaky retry test",
        AgentKind::Codex,
        WorkspaceKind::Worktree,
        SessionState::WaitingOnMe,
        Some(WaitingReason::Question),
        Some("gh-218-flaky-retry"),
        Some("item-gh-218"),
        25,
    );
    let scratch = session(
        "ag-scratch",
        "Untitled agent",
        AgentKind::Claude,
        WorkspaceKind::Scratch,
        SessionState::Running,
        None,
        None,
        None,
        9,
    );
    let certs = session(
        "ag-certs",
        "Rotate Jenkins agent certs",
        AgentKind::Claude,
        WorkspaceKind::Worktree,
        SessionState::Running,
        None,
        Some("DO-4702-rotate-agent-certs"),
        Some("item-do-4702"),
        130,
    );
    let mut review = session(
        "ag-review",
        "Tighten S3 bucket policy",
        AgentKind::Claude,
        WorkspaceKind::Worktree,
        SessionState::Review,
        None,
        Some("DO-4655-s3-policy"),
        Some("item-do-4655"),
        600,
    );
    review.pr_url = Some("https://github.com/rcss-labs/infra/pull/231".into());
    let done = session(
        "ag-done",
        "Bump pinned base images",
        AgentKind::Codex,
        WorkspaceKind::Worktree,
        SessionState::Done,
        None,
        Some("DO-4590-bump-images"),
        Some("item-do-4590"),
        3000,
    );
    let mut failed = session(
        "ag-failed",
        "Migrate CI cache bucket",
        AgentKind::Codex,
        WorkspaceKind::Worktree,
        SessionState::Failed,
        None,
        Some("DO-4688-ci-cache"),
        None,
        400,
    );
    failed.failure_reason = Some("Could not resume: the workspace folder no longer exists, so the branch DO-4688-ci-cache cannot be checked out again. Retry to create it from main.".into());
    data.sessions = vec![docdb, flaky, scratch, certs, review, failed, done];

    data.inbox = vec![
        item(
            "item-do-4631",
            SourceKind::Jira,
            "DO-4631",
            "Move dev Mongo to DocumentDB",
            "In Progress",
            true,
            &[],
            Some("ag-docdb"),
            50,
        ),
        item(
            "item-do-4702",
            SourceKind::Jira,
            "DO-4702",
            "Rotate Jenkins agent certs",
            "To Do",
            true,
            &[],
            Some("ag-certs"),
            140,
        ),
        item(
            "item-do-4710",
            SourceKind::Jira,
            "DO-4710",
            "Add alarm for NAT gateway port exhaustion",
            "To Do",
            false,
            &["status: Backlog to To Do"],
            None,
            12,
        ),
        item(
            "item-do-4655",
            SourceKind::Jira,
            "DO-4655",
            "Tighten S3 bucket policy",
            "In Review",
            true,
            &[],
            Some("ag-review"),
            700,
        ),
        item(
            "item-do-4590",
            SourceKind::Jira,
            "DO-4590",
            "Bump pinned base images",
            "Done",
            true,
            &[],
            Some("ag-done"),
            3100,
        ),
        item(
            "item-gh-218",
            SourceKind::Github,
            "#218",
            "Fix flaky retry test",
            "open",
            true,
            &[],
            Some("ag-flaky"),
            30,
        ),
        item(
            "item-gh-240",
            SourceKind::Github,
            "#240",
            "Bump terraform-aws-eks to 20.x",
            "review requested",
            false,
            &[],
            None,
            75,
        ),
        item(
            "item-sl-1",
            SourceKind::Slack,
            "C01/p1700",
            "Renew the staging certificate before Monday",
            "reacted",
            false,
            &[],
            None,
            200,
        ),
        item(
            "item-sl-2",
            SourceKind::Slack,
            "C01/p1701",
            "@Sam can you look? The job is cert-renew in Jenkins, the fix is probably\u{2026}",
            "reacted",
            true,
            &[],
            None,
            260,
        ),
        item(
            "item-sl-3",
            SourceKind::Slack,
            "C01/p1702",
            "@Sam can you look at the certificate job before the weekend?",
            "reacted",
            true,
            &[],
            None,
            320,
        ),
        item(
            "item-gh-231",
            SourceKind::Github,
            "#231",
            "Poller gives up after the first rate limit",
            "open",
            true,
            &[],
            None,
            410,
        ),
        item(
            "item-yd-4812",
            SourceKind::Yumdrake,
            "yum.acme.example/7/4812",
            "Deploy backends, staging",
            "failed",
            false,
            &[],
            None,
            55,
        ),
    ];
    let mut dismissed = item(
        "item-gh-old",
        SourceKind::Github,
        "#198",
        "Old dependency bump",
        "open",
        true,
        &[],
        None,
        9000,
    );
    dismissed.dismissed = true;
    data.inbox.push(dismissed);
    super::inbox_sample::lay_out(&mut data.inbox);

    data.hosts.push(Host {
        name: "build-box".into(),
        ssh_target: "dev@build-box.internal".into(),
        daemon_version: Some("0.1.0".into()),
        status: HostStatus::Connected,
        update_command: None,
        claude_path: None,
        codex_path: None,
        opencode_path: None,
    });
    data.hosts.push(Host {
        name: "gpu-lab".into(),
        ssh_target: "dev@gpu-lab.internal".into(),
        daemon_version: None,
        status: HostStatus::Disconnected,
        update_command: None,
        claude_path: None,
        codex_path: None,
        opencode_path: None,
    });

    data.settings = Settings {
        jira_base_url: "https://example.atlassian.net".into(),
        jira_email: "dev@example.com".into(),
        enabled_sources: vec![SourceKind::Jira, SourceKind::Github],
        yumdrake_url: "https://yum.acme.example".into(),
        ..Settings::default()
    };
    data.repos = vec![RepoConfig {
        path: "/home/dev/IdeaProjects/infra".into(),
        default_base_branch: "main".into(),
        default_agent: AgentKind::Claude,
        worktree_root: "/home/dev/switchyard/worktrees".into(),
    }];
    data.credentials = vec![Credential {
        name: "aws-agent-readonly".into(),
        kind: "aws_role".into(),
        reference: "arn:aws:iam::111111111111:role/agent-readonly".into(),
        ttl_seconds: 900,
        env_var: None,
        aws_source_profile: Some("admin".into()),
        aws_region: Some("eu-west-1".into()),
    }];
    data.rules = vec![
        RuleFile {
            scope: RuleScope::Global,
            path: "/home/dev/.claude/CLAUDE.md".into(),
            agent: AgentKind::Claude,
            content: "# Global rules\n\n- Conventional commits.\n- No secrets in the repo.\n"
                .into(),
        },
        RuleFile {
            scope: RuleScope::Repo,
            path: "/home/dev/IdeaProjects/infra/CLAUDE.md".into(),
            agent: AgentKind::Claude,
            content: "# infra\n\nTerraform runs in TerraDuckTel, never locally.\n".into(),
        },
        RuleFile {
            scope: RuleScope::Repo,
            path: "/home/dev/IdeaProjects/infra/AGENTS.md".into(),
            agent: AgentKind::Codex,
            content: "# infra\n\nTerraform runs in TerraDuckTel, never locally.\n".into(),
        },
    ];
    data.briefs.insert(
        "ag-docdb".into(),
        "# DO-4631 Move dev Mongo to DocumentDB\n\nSource: Jira DO-4631\n\n## Acceptance criteria\n- dev cluster is DocumentDB 5.0\n- connection string stored in Secrets Manager\n- rollback documented\n".into(),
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
    let ext = |id: &str,
               kind,
               agent,
               scope,
               name: &str,
               desc: &str,
               plugin: Option<&str>,
               runs: &[&str],
               toggle: bool| Extension {
        id: id.into(),
        kind,
        agent,
        scope,
        name: name.into(),
        description: desc.into(),
        version: Some("1.2.0".into()),
        source: Some("anthropic-skills".into()),
        path: format!("/home/dev/.claude/{id}"),
        enabled: true,
        can_toggle: toggle,
        can_remove: toggle,
        plugin_id: plugin.map(str::to_string),
        runs_code: runs.iter().map(|s| s.to_string()).collect(),
    };
    data.extensions = vec![
        ext(
            "plugin:code-review",
            ExtensionKind::Plugin,
            AgentKind::Claude,
            ExtensionScope::User,
            "code-review",
            "Review a pull request for correctness bugs",
            None,
            &["hooks"],
            true,
        ),
        ext(
            "skill:code-review:review",
            ExtensionKind::Skill,
            AgentKind::Claude,
            ExtensionScope::Plugin,
            "review",
            "Run a code review of the current diff",
            Some("plugin:code-review"),
            &[],
            false,
        ),
        ext(
            "plugin:github-tools",
            ExtensionKind::Plugin,
            AgentKind::Claude,
            ExtensionScope::User,
            "github-tools",
            "GitHub MCP server for issues and pull requests",
            None,
            &["mcp_servers", "hooks"],
            true,
        ),
        ext(
            "skill:terraform-style",
            ExtensionKind::Skill,
            AgentKind::Claude,
            ExtensionScope::Project,
            "terraform-style",
            "Naming and layout rules for Terraform modules",
            None,
            &[],
            true,
        ),
        ext(
            "skill:release-notes",
            ExtensionKind::Skill,
            AgentKind::Codex,
            ExtensionScope::User,
            "release-notes",
            "Draft release notes from merged pull requests",
            None,
            &[],
            true,
        ),
        ext(
            "skill:builtin-plan",
            ExtensionKind::Skill,
            AgentKind::Claude,
            ExtensionScope::Builtin,
            "plan",
            "Write a plan before changing code",
            None,
            &[],
            false,
        ),
    ];
    data.marketplaces = vec![Marketplace {
        agent: AgentKind::Claude,
        name: "anthropic-skills".into(),
        source: "github.com/anthropics/skills".into(),
    }];
    data.available = vec![
        AvailablePlugin {
            agent: AgentKind::Claude,
            name: "frontend-design".into(),
            marketplace: "anthropic-skills".into(),
            description: "Guidance for distinctive UI design".into(),
            version: Some("0.4.0".into()),
            installed: false,
            runs_code: None,
        },
        AvailablePlugin {
            agent: AgentKind::Claude,
            name: "deploy-helper".into(),
            marketplace: "anthropic-skills".into(),
            description: "Deploy checks with a pre-push hook".into(),
            version: Some("2.0.1".into()),
            installed: false,
            runs_code: Some(vec!["hooks".into()]),
        },
        AvailablePlugin {
            agent: AgentKind::Claude,
            name: "markdown-tips".into(),
            marketplace: "anthropic-skills".into(),
            description: "Writing tips, text only".into(),
            version: Some("0.1.0".into()),
            installed: false,
            runs_code: Some(vec![]),
        },
        AvailablePlugin {
            agent: AgentKind::Claude,
            name: "code-review".into(),
            marketplace: "anthropic-skills".into(),
            description: "Review a pull request".into(),
            version: Some("1.2.0".into()),
            installed: true,
            runs_code: Some(vec!["hooks".into()]),
        },
    ];
    data.extensions_by_session.insert(
        "ag-docdb".into(),
        vec![
            "plugin:code-review".into(),
            "skill:code-review:review".into(),
            "skill:terraform-style".into(),
            "skill:builtin-plan".into(),
        ],
    );
    data.connectors = Some(vec![
        ConnectorStatus {
            name: "jira".into(),
            is_set: true,
            state: ConnectorState::Connected,
            account: Some("Sam Example".into()),
            place: Some("acme.atlassian.net".into()),
            ..ConnectorStatus::default()
        },
        ConnectorStatus {
            name: "github".into(),
            is_set: false,
            state: ConnectorState::NotSet,
            ..ConnectorStatus::default()
        },
        ConnectorStatus {
            name: "slack".into(),
            is_set: false,
            state: ConnectorState::NotSet,
            ..ConnectorStatus::default()
        },
        ConnectorStatus {
            name: "onepassword".into(),
            is_set: false,
            state: ConnectorState::NotSet,
            ..ConnectorStatus::default()
        },
        ConnectorStatus {
            name: "yumdrake".into(),
            is_set: true,
            state: ConnectorState::Connected,
            account: Some("Sam Example".into()),
            place: Some("yum.acme.example".into()),
            access: Some(ConnectorAccess::ReadOnly),
            ..ConnectorStatus::default()
        },
        ConnectorStatus {
            name: "yumdrake_agents".into(),
            is_set: false,
            state: ConnectorState::NotSet,
            ..ConnectorStatus::default()
        },
    ]);
    data.unpriced_models = Some(vec![]);
    data.usage_history = super::Insight::Sample;
    data.machine = super::Insight::Sample;
    data.docker = super::FakeDocker::Sample;
    data.tool_files = super::sample_tool_files();
    data.usage_by_session = data
        .sessions
        .iter()
        .map(|s| (s.id.clone(), s.usage.clone()))
        .collect();
    data
}

/// What the fake answers to `workspace.suggest`, for the states the screens show.
pub fn sample_suggestion(kind: &str) -> Option<WorkspaceSuggestion> {
    let repo = |name: &str| RepoCandidate {
        path: format!("/home/dev/IdeaProjects/{name}"),
        name: name.into(),
    };
    let base = WorkspaceSuggestion {
        primary: Some(repo("infra")),
        also: vec![repo("infra-modules"), repo("platform-docs")],
        confidence: SuggestConfidence::High,
        reason: "The ticket moves the dev Mongo cluster, which the infra repository defines."
            .into(),
        method: SuggestMethod::Agent,
        problem: None,
    };
    match kind {
        "found" | "looking" => Some(base),
        "unsure" => Some(WorkspaceSuggestion {
            confidence: SuggestConfidence::Low,
            reason: "The text mentions a cluster but no repository.".into(),
            ..base
        }),
        "problem" => Some(WorkspaceSuggestion {
            primary: None,
            also: vec![],
            confidence: SuggestConfidence::None,
            reason: String::new(),
            method: SuggestMethod::None,
            problem: Some("Claude Code did not answer in 25 seconds.".into()),
        }),
        _ => None,
    }
}

/// Agents of several projects, two of them pinned and two projects coloured, for the pictures of the
/// sidebar (`switchyard-fake-core --projects`).
pub fn enable_projects(data: &mut FakeData) {
    const ROOT: &str = "/home/dev/IdeaProjects";
    for session in &mut data.sessions {
        let project = match session.id.as_str() {
            "ag-flaky" | "ag-done" => "ci-tools",
            "ag-review" => "site",
            "ag-failed" => "data-pipeline-with-a-very-long-name-that-has-to-be-cut",
            "ag-scratch" => continue,
            _ => "infra",
        };
        session.repo_path = Some(format!("{ROOT}/{project}"));
        session.pinned = matches!(session.id.as_str(), "ag-certs" | "ag-review");
    }
    data.project_colors = [
        (format!("{ROOT}/infra"), ProjectColor::Blue),
        (format!("{ROOT}/ci-tools"), ProjectColor::Purple),
        (format!("{ROOT}/site"), ProjectColor::Green),
    ]
    .into();
}
