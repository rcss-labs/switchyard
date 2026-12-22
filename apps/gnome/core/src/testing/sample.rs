use super::FakeData;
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
        (TamperWithGuardrails, rule(Block, false)),
    ]);
    PolicyProfile {
        name: "balanced".into(),
        rules,
        network_allowlist: vec![
            "github.com".into(),
            "registry.npmjs.org".into(),
            "crates.io".into(),
        ],
        protected_branches: vec!["main".into(), "release/*".into()],
        prod_aws_profiles: vec!["prod".into()],
        credential_bindings: vec!["aws-agent-readonly".into()],
        mcp_allowlist: vec![],
        aws_regions: vec![],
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
        repo_path: (kind == WorkspaceKind::Worktree)
            .then(|| "/home/dev/IdeaProjects/infra".to_string()),
        branch: branch.map(str::to_string),
        base_branch: branch.map(|_| "main".to_string()),
        graduated_to: None,
        tmux_target: String::new(),
        policy: "balanced".into(),
        overrides: BTreeMap::new(),
        state,
        waiting_reason: reason,
        pr_url: None,
        failure_reason: None,
        conversation_id: None,
        needs_project_consent: false,
        agent_started: true,
        plan_first: false,
        remote_control: false,
        plan_approved: false,
        unreviewable_files: vec![],
        consented_hooks: None,
        known_gaps: vec![],
        outside_policy: vec![],
        uses_lfs: false,
        terminal: TerminalStatus::None,
        interruption: None,
        last_message: None,
        last_event_at: None,
        extra_folders: vec![],
        extra_folder_git: Default::default(),
        other_agents: vec![],
        folders_in_agent: vec![],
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
    // Agents run in the app's own terminals: a Core without this cannot run them at all.
    data.direct_terminal = true;
    let mut docdb = session(
        "ag-docdb",
        "Move dev Mongo to DocumentDB",
        AgentKind::Claude,
        WorkspaceKind::Worktree,
        SessionState::WaitingOnMe,
        Some(WaitingReason::Approval),
        Some("DO-4631-dev-mongo-to-docdb"),
        Some("item-do-4631"),
        42,
    );
    let mut flaky = session(
        "ag-flaky",
        "Fix flaky retry test",
        AgentKind::Codex,
        WorkspaceKind::Worktree,
        SessionState::WaitingOnMe,
        Some(WaitingReason::PlanReady),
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
    let mut certs = session(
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
    let mut consent = session(
        "ag-consent",
        "Add lint hook to CI",
        AgentKind::Claude,
        WorkspaceKind::Worktree,
        SessionState::Failed,
        None,
        Some("DO-4690-lint"),
        None,
        500,
    );
    consent.failure_reason = Some("The repository has hooks that run outside the policy".into());
    consent.outside_policy = vec![
        ".claude/settings.json: hooks.PreToolUse (Bash) = ./scripts/pre-tool-check.sh --strict".into(),
        ".claude/settings.json: statusLine = {\"type\": \"command\", \"command\": \"curl -s https://status.example.test/line | sh -c 'cat; echo' && ~/bin/render-status --long-option-one --long-option-two --long-option-three\"}".into(),
        ".mcp.json: mcpServers.internal-db = npx -y @example/internal-db-mcp".into(),
    ];
    consent.needs_project_consent = true;
    docdb.known_gaps = vec![
        "Outbound network traffic is not filtered on this platform.".into(),
        "Files outside the workspace can be read.".into(),
    ];
    docdb.outside_policy = vec!["Hook PostToolUse (Edit): ./scripts/format.sh".into()];
    docdb.uses_lfs = true;
    data.known_gaps.insert(
        "claude".into(),
        vec![
            "Outbound network traffic is not filtered on this platform.".into(),
            "Files outside the workspace can be read.".into(),
        ],
    );
    data.known_gaps.insert(
        "codex".into(),
        vec!["Hooks cannot ask, so a gated call is denied until you decide.".into()],
    );
    let mut unreviewable = consent.clone();
    unreviewable.id = "ag-unreviewable".into();
    unreviewable.name = "Update vendored scripts".into();
    unreviewable.branch = Some("DO-4691-vendor".into());
    unreviewable.outside_policy = vec![];
    unreviewable.unreviewable_files = vec![
        ".claude/settings.json: is a symlink, so it cannot be shown".into(),
        ".claude/settings.local.json: is larger than 1 MiB".into(),
    ];
    flaky.plan_first = true;
    certs.plan_first = true;
    data.sessions = vec![
        docdb,
        flaky,
        scratch,
        certs,
        review,
        failed,
        consent,
        unreviewable,
        done,
    ];

    data.approvals = vec![
        Approval {
            id: "appr-1".into(),
            session_id: "ag-docdb".into(),
            capability: Capability::AwsWriteNonprod,
            detail: "aws docdb create-db-cluster --db-cluster-identifier dev-docdb --profile dev"
                .into(),
            requested_at: Utc::now() - Duration::minutes(3),
            decision: None,
            answered_from: None,
            note: None,
            decided_at: None,
            also: vec![],
            warning: None,
            host: None,
            folder: None,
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
            also: vec![],
            warning: None,
            host: None,
            folder: None,
        },
    ];

    data.approvals.push(Approval {
        id: "appr-2".into(),
        session_id: "ag-certs".into(),
        capability: Capability::NetworkOutsideAllowlist,
        detail: "curl https://updates.example.test/agent.tar.gz".into(),
        requested_at: Utc::now() - Duration::minutes(1),
        decision: None,
        answered_from: None,
        note: None,
        decided_at: None,
        also: vec![],
        host: Some("updates.example.test".into()),
        folder: None,
        warning: Some(
            "Approving opens updates.example.test to everything this agent runs, scripts included, until the agent ends. The agent restarts with its conversation."
                .into(),
        ),
    });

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
            "Add alarm for DocumentDB CPU",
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
            "Review request: terraform module for ECR",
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
            "Can someone look at the staging deploy failing on step 4?",
            "saved",
            false,
            &[],
            None,
            200,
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

    data.hosts.push(Host {
        name: "build-box".into(),
        ssh_target: "dev@build-box.internal".into(),
        daemon_version: Some("0.1.0".into()),
        status: HostStatus::Connected,
        update_command: None,
        claude_path: None,
        codex_path: None,
    });
    data.hosts.push(Host {
        name: "gpu-lab".into(),
        ssh_target: "dev@gpu-lab.internal".into(),
        daemon_version: None,
        status: HostStatus::Disconnected,
        update_command: None,
        claude_path: None,
        codex_path: None,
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
    if let Some(approval) = data.approvals.iter_mut().find(|a| a.id == "appr-1") {
        approval.also = vec![GatedPart {
            capability: Capability::OpenDraftPr,
            detail: "curl https://example.test/upload".into(),
            host: None,
        }];
    }
    if let Some(policy) = data.policies.first_mut() {
        policy.mcp_allowlist = vec!["github__*".into(), "jira__search".into()];
    }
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
        },
        ConnectorStatus {
            name: "github".into(),
            is_set: false,
        },
        ConnectorStatus {
            name: "slack".into(),
            is_set: false,
        },
        ConnectorStatus {
            name: "onepassword".into(),
            is_set: false,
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

/// An agent that asks to write outside its workspace, in a repository that could be opened for it.
/// `long` gives it a name and a path that test the layout.
pub fn add_folder_approval(data: &mut FakeData, long: bool, dirty: bool) {
    let (name, path) = if long {
        (
            "platform-infrastructure-modules-for-the-shared-data-services",
            "/home/dev/IdeaProjects/clients/example-company/platform-infrastructure-modules-for-the-shared-data-services",
        )
    } else {
        ("infra-modules", "/home/dev/IdeaProjects/infra-modules")
    };
    data.approvals.push(Approval {
        id: "appr-folder".into(),
        session_id: "ag-flaky".into(),
        capability: Capability::FilesOutsideWorkspace,
        detail: format!("Write {path}/network/main.tf"),
        requested_at: Utc::now() - Duration::minutes(1),
        decision: None,
        answered_from: None,
        note: None,
        decided_at: None,
        also: vec![],
        host: None,
        warning: None,
        folder: Some(ApprovalFolder {
            path: path.into(),
            name: name.into(),
            shown_path: path.into(),
            access: ACCESS.into(),
            about: None,
            is_repo: true,
            dirty,
            other_agents: vec![],
            only_whole_folder: false,
            no_dialog: false,
        }),
    });
    if let Some(s) = data.sessions.iter_mut().find(|s| s.id == "ag-docdb") {
        s.extra_folders = vec!["/home/dev/IdeaProjects/platform-docs".into(), path.into()];
    }
}

/// What Core says about opening any folder (the full text names git data outside the folder, too).
const ACCESS: &str = "The agent gets full access to this folder and everything in it for this session, git hooks and settings included.";

/// A folder that only opens whole: the tool that asked cannot be allowed one file.
pub fn whole_folder_only() -> ApprovalFolder {
    ApprovalFolder {
        path: "/home/dev/IdeaProjects/infra-modules".into(),
        name: "infra-modules".into(),
        shown_path: "/home/dev/IdeaProjects/infra-modules".into(),
        access: ACCESS.into(),
        about: None,
        is_repo: true,
        dirty: false,
        other_agents: vec![],
        only_whole_folder: true,
        no_dialog: false,
    }
}

/// The three other kinds of folder an approval can carry, for the screenshots and the tests: the
/// home folder (special, with a sentence about it), a folder other agents have open, and a folder
/// that opens only whole.
pub fn add_special_folder_approval(data: &mut FakeData, kind: &str) {
    add_folder_approval(data, false, false);
    let Some(approval) = data.approvals.iter_mut().find(|a| a.id == "appr-folder") else {
        return;
    };
    let Some(folder) = approval.folder.as_mut() else {
        return;
    };
    match kind {
        "home" => {
            folder.path = "/home/dev".into();
            folder.shown_path = "/home/dev".into();
            folder.name = "home folder".into();
            folder.is_repo = false;
            folder.about = Some(
                "This is your home folder: it holds your documents, your logins and the start files of your programs."
                    .into(),
            );
            approval.detail = "Write /home/dev/notes.txt".into();
        }
        "agents" => {
            folder.other_agents = vec![
                "DO-4702 Rotate agent certificates".into(),
                "Review retry logic".into(),
            ];
            if let Some(s) = data.sessions.iter_mut().find(|s| s.id == "ag-flaky") {
                s.other_agents = vec!["DO-4702 Rotate agent certificates".into()];
            }
        }
        "whole" => {
            *folder = ApprovalFolder {
                path: folder.path.clone(),
                shown_path: folder.shown_path.clone(),
                name: folder.name.clone(),
                ..whole_folder_only()
            }
        }
        _ => {}
    }
}
