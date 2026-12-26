import Foundation
import SwitchyardKit

extension FakeCoreState {
    /// Sample workspace used by the FakeCore executable, the screenshots and the tests.
    public static func sample(now: Date = Date(), connectors: Bool = true, extensions: Bool = true, moreCases: Bool = false, finishedCases: Bool = false) -> FakeCoreState {
        func ago(_ m: Double) -> Date { now.addingTimeInterval(-m * 60) }
        func usage(_ i: UInt64, _ o: UInt64, _ c: Double) -> TokenUsage {
            var u = TokenUsage(); u.inputTokens = i; u.outputTokens = o; u.cacheReadTokens = i * 4; u.estimatedCostUsd = c; return u
        }
        let infra = "/Users/me/IdeaProjects/infra"
        var sessions = [
            Session(id: "s1", name: "DO-4631 Move dev Mongo to DocumentDB", sourceItemId: "i1", agent: .claude,
                    workspaceKind: .worktree, path: "\(infra)-wt/DO-4631", repoPath: infra, branch: "DO-4631-dev-mongo-to-docdb",
                    baseBranch: "main", state: .waitingOnMe, waitingReason: .question, createdAt: ago(95), usage: usage(182_000, 24_000, 3.42), usesLfs: true),
            Session(id: "s2", name: "DO-4702 Rotate Jenkins agent certificates", sourceItemId: "i2", agent: .codex,
                    workspaceKind: .worktree, path: "\(infra)-wt/DO-4702", repoPath: infra, branch: "DO-4702-jenkins-agent-certs",
                    baseBranch: "main", state: .waitingOnMe, waitingReason: .terminal, createdAt: ago(30), usage: usage(40_000, 6_000, 0.61)),
            Session(id: "s3", name: "PR 212 Review retry logic", sourceItemId: "i3", agent: .claude,
                    workspaceKind: .worktree, path: "\(infra)-wt/pr-212", repoPath: infra, branch: "pr-212-retries",
                    baseBranch: "main", state: .running, createdAt: ago(12), usage: usage(61_000, 9_000, 1.05)),
            Session(id: "s4", name: "Try out a Rust CLI idea", agent: .claude, workspaceKind: .scratch,
                    path: "~/switchyard/scratch/s4", state: .running, createdAt: ago(8), usage: usage(12_000, 3_000, 0.2)),
            Session(id: "s5", name: "DO-4580 Tag untagged EBS volumes", sourceItemId: "i4", agent: .claude,
                    workspaceKind: .worktree, path: "\(infra)-wt/DO-4580", repoPath: infra, branch: "DO-4580-ebs-tags",
                    baseBranch: "main", state: .review, prUrl: "https://github.com/acme/infra/pull/198", createdAt: ago(600), usage: usage(220_000, 30_000, 4.8)),
            Session(id: "s6", name: "DO-4501 Upgrade EKS add-ons", sourceItemId: "i5", agent: .codex,
                    workspaceKind: .worktree, path: "\(infra)-wt/DO-4501", repoPath: infra, branch: "DO-4501-eks-addons",
                    baseBranch: "main", state: .done, createdAt: ago(2000), endedAt: ago(1500), usage: usage(90_000, 12_000, 1.6)),
            Session(id: "s7", name: "Fix flaky Terraform lint job", agent: .claude, workspaceKind: .folder,
                    path: "/Users/me/IdeaProjects/ci-tools", state: .failed, createdAt: ago(200), usage: usage(30_000, 2_000, 0.4),
                    failureReason: "The workspace could not be prepared: git worktree add failed because the branch ci-tools-lint-fix is already checked out in /Users/me/IdeaProjects/ci-tools-wt/lint-fix. Remove that worktree or choose another branch, then retry."),
            Session(id: "s8", name: "Add release hooks to ci-tools", agent: .claude, workspaceKind: .worktree, path: "/Users/me/IdeaProjects/ci-tools-wt/release",
                    repoPath: "/Users/me/IdeaProjects/ci-tools", branch: "release-hooks", baseBranch: "main", state: .failed, createdAt: ago(10),
                    failureReason: "Claude Code ended before it answered. Look at the terminal, then retry."),
        ]
        if finishedCases {
            sessions += [
                // A finished scratch agent: its folder may still be there, or not.
                Session(id: "s12", name: "Scratch sketch of the retry helper", agent: .claude, workspaceKind: .scratch,
                        path: "~/switchyard/scratch/s12", state: .done, createdAt: ago(900), endedAt: ago(700), usage: usage(15_000, 2_000, 0.2)),
            ]
        }
        if moreCases {
            sessions += [
                // The program was not found: the owner is sent to Settings.
                Session(id: "s11", name: "Check the module docs", agent: .codex, workspaceKind: .scratch, path: "~/switchyard/scratch/s11",
                        state: .failed, createdAt: ago(5),
                        failureReason: "codex was not found. Install it, or choose it in Settings (Agents, Programs)."),
                // Other running agents have the same folder.
                Session(id: "s15", name: "DO-4788 Share the VPC module between stacks", agent: .claude, workspaceKind: .worktree,
                        path: "\(infra)-wt/DO-4788", repoPath: infra, branch: "DO-4788-shared-vpc", baseBranch: "main",
                        state: .running, createdAt: ago(18), otherAgents: ["DO-4702 Rotate Jenkins agent certificates"]),
            ]
        }
        var inbox = [
            SourceItem(id: "i1", source: .jira, externalId: "DO-4631", url: "https://acme.atlassian.net/browse/DO-4631", title: "Move dev Mongo to DocumentDB", body: "Dev uses a self-hosted Mongo on EC2. Replace it with DocumentDB.\n\nAcceptance: dev reads from DocumentDB; prod untouched.", status: "In Progress", seen: true, sessionId: "s1", updatedAt: ago(90)),
            SourceItem(id: "i2", source: .jira, externalId: "DO-4702", url: "https://acme.atlassian.net/browse/DO-4702", title: "Rotate Jenkins agent certificates", body: "Agent images embed the CA bundle. Rebuild with the new certificates.", status: "In Progress", seen: true, sessionId: "s2", updatedAt: ago(40)),
            SourceItem(id: "i4", source: .jira, externalId: "DO-4580", url: "https://acme.atlassian.net/browse/DO-4580", title: "Tag untagged EBS volumes", body: "Cost allocation needs owner tags.", status: "In Review", seen: true, sessionId: "s5", updatedAt: ago(500)),
            SourceItem(id: "i5", source: .jira, externalId: "DO-4501", url: "https://acme.atlassian.net/browse/DO-4501", title: "Upgrade EKS add-ons", body: "Bump CoreDNS and kube-proxy.", status: "Done", seen: true, sessionId: "s6", updatedAt: ago(1500)),
            SourceItem(id: "i6", source: .jira, externalId: "DO-4755", url: "https://acme.atlassian.net/browse/DO-4755", title: "Add alarm for NAT gateway port exhaustion", body: "We were surprised by port exhaustion last week. Add a CloudWatch alarm.", status: "To Do", changes: ["status: Backlog to To Do"], updatedAt: ago(15)),
            SourceItem(id: "i7", source: .github, externalId: "acme/infra#231", url: "https://github.com/acme/infra/pull/231", title: "Bump terraform-aws-eks to 20.x", body: "Review requested. Breaking change in the node group variables.", status: "Review requested", updatedAt: ago(45)),
            SourceItem(id: "i3", source: .github, externalId: "acme/infra#212", url: "https://github.com/acme/infra/pull/212", title: "Review retry logic", body: "Adds retries to the intake poller.", status: "Open", seen: true, sessionId: "s3", updatedAt: ago(20)),
            SourceItem(id: "i8", source: .slack, externalId: "C04/1734.221", url: "https://acme.slack.com/archives/C04/p1734221", title: "Can someone look at the staging cert expiry?", body: "Marked with :robot_face: by you in #platform.", status: "Saved", updatedAt: ago(120)),
            SourceItem(id: "i9", source: .jira, externalId: "DO-4300", url: "https://acme.atlassian.net/browse/DO-4300", title: "Old: remove unused IAM users", body: "Cleanup.", status: "To Do", seen: true, dismissed: true, updatedAt: ago(3000)),
        ]
        let ticket = InboxSamples.jira(now: now), request = InboxSamples.pullRequest(now: now), summary = InboxSamples.slack(.ready, now: now)
        func lay(_ id: String, _ body: String, _ detail: ItemDetail) {
            guard let i = inbox.firstIndex(where: { $0.id == id }) else { return }
            inbox[i].body = body
            inbox[i].detail = detail
        }
        lay("i6", ticket.body, ticket.detail)
        lay("i7", request.body, request.detail)
        lay("i8", summary.body, summary.detail)
        if let i = inbox.firstIndex(where: { $0.id == "i8" }) { inbox[i].title = summary.title }
        if moreCases {
            let bug = InboxSamples.issue(now: now), working = InboxSamples.slack(.working, now: now), failed = InboxSamples.slack(.failed, now: now)
            inbox += [
                InboxSamples.yumdrake(now: now),
                InboxSamples.awsAlarm(now: now),
                InboxSamples.awsCost(now: now),
                SourceItem(id: "i10", source: .github, externalId: "acme/infra#228", url: "https://github.com/acme/infra/issues/228",
                           title: "Poller gives up after the first rate limit", body: bug.body, status: "Open", updatedAt: ago(180), detail: bug.detail),
                SourceItem(id: "i11", source: .slack, externalId: "C07/1734.902", url: "https://acme.slack.com/archives/C07/p1734902",
                           title: working.title, body: working.body, status: "Saved", updatedAt: ago(4), detail: working.detail),
                SourceItem(id: "i12", source: .slack, externalId: "C07/1734.511", url: "https://acme.slack.com/archives/C07/p1734511",
                           title: failed.title, body: failed.body, status: "Saved", updatedAt: ago(70), detail: failed.detail),
            ]
        }
        let hosts = [
            AgentHost(name: localHostName, sshTarget: "", daemonVersion: "0.1.0", status: .connected),
            AgentHost(name: "buildbox", sshTarget: "ci@buildbox.internal", daemonVersion: "0.1.0", status: .connected, claudePath: "", codexPath: ""),
            AgentHost(name: "gpu-lab", sshTarget: "dev@gpu-lab.internal", daemonVersion: nil, status: .disconnected),
        ]
        let creds = [
            CredentialBinding(name: "aws-dev-readonly", kind: .awsRole, reference: "arn:aws:iam::111111111111:role/agent-readonly", ttlSeconds: 900, awsSourceProfile: "admin", awsRegion: "eu-west-1"),
            CredentialBinding(name: "docdb-dev", kind: .awsSecretsManager, reference: "dev/docdb#password", envVar: "DOCDB_PASSWORD", awsSourceProfile: "admin", awsRegion: "eu-west-1"),
            CredentialBinding(name: "github-agent", kind: .onePassword, reference: "op://Agents/github-agent/token", ttlSeconds: 3600, envVar: "GH_TOKEN"),
        ]
        let repos = [RepoConfig(path: infra, defaultBaseBranch: "main", defaultAgent: .claude, worktreeRoot: "\(infra)-wt")]
        var settings = CoreSettings()
        settings.enabledSources = [.jira, .github, .slack]
        settings.jiraBaseUrl = "https://acme.atlassian.net"
        settings.jiraEmail = "me@acme.example"
        settings.remoteControl = true
        settings.teachOpenAgents = true
        if moreCases {
            settings.enabledSources.append(.yumdrake)
            settings.yumdrakeUrl = "https://yum.acme.example"
        }
        let state = FakeCoreState(sessions: sessions, inbox: inbox,
                                  credentials: creds, hosts: hosts, repos: repos, settings: settings)
        if moreCases {
            state.openProblems["i4"] = "Jira did not answer in 15 seconds."
            state.setConnector("yumdrake", .connected)
            state.setConnector("yumdrake_agents", .connected)
            state.offerAws(connected: true)
        }
        state.connectorsEnabled = connectors
        state.extensionsEnabled = extensions
        func skill(_ id: String, _ agent: AgentKind, _ scope: ExtensionScope, _ name: String, _ desc: String, plugin: String? = nil, toggle: Bool = true, remove: Bool = true, path: String? = nil) -> Extension {
            Extension(id: id, kind: .skill, agent: agent, scope: scope, name: name, description: desc, path: path ?? "~/.\(agent.rawValue)/skills/\(name)",
                      canToggle: toggle, canRemove: remove, pluginId: plugin)
        }
        state.setExtensions([
            Extension(id: "claude-plugin-superpowers", kind: .plugin, agent: .claude, scope: .user, name: "superpowers", description: "Planning, test-driven development and review workflows.",
                      version: "0.5.7", source: "claude-plugins-official", path: "~/.claude/plugins/superpowers", runsCode: ["hooks"]),
            Extension(id: "claude-plugin-typesafe", kind: .plugin, agent: .claude, scope: .user, name: "typesafe", description: "Typed judgments for application code.",
                      version: "0.5.7", source: "typesafe-ai", path: "~/.claude/plugins/typesafe", enabled: false, runsCode: ["mcp_servers", "hooks"]),
            skill("claude-skill-brainstorming", .claude, .plugin, "brainstorming", "Explore intent and design before building.", plugin: "claude-plugin-superpowers", toggle: false, remove: false, path: "~/.claude/plugins/superpowers/skills/brainstorming"),
            skill("claude-skill-writing-plans", .claude, .plugin, "writing-plans", "Turn a spec into an implementation plan.", plugin: "claude-plugin-superpowers", toggle: false, remove: false, path: "~/.claude/plugins/superpowers/skills/writing-plans"),
            skill("claude-skill-obsidian", .claude, .user, "obsidian-vault", "Save and find notes in the vault."),
            skill("claude-skill-run-tests", .claude, .project, "run-tests", "Run the repo's test suite the way CI does.", path: "/Users/me/IdeaProjects/infra/.claude/skills/run-tests"),
            skill("claude-skill-init", .claude, .builtin, "init", "Initialize a CLAUDE.md file.", toggle: false, remove: false, path: "(built in)"),
            skill("codex-skill-review", .codex, .user, "review-checklist", "Checklist for reviewing Terraform changes."),
            skill("codex-skill-tf", .codex, .project, "terraform-style", "House style for Terraform modules.", path: "/Users/me/IdeaProjects/infra/.codex/skills/terraform-style"),
            Extension(id: "codex-plugin-extras", kind: .plugin, agent: .codex, scope: .user, name: "codex-extras", description: "Extra tools for Codex.", version: "0.2.0",
                      source: "codex-community", path: "~/.codex/plugins/codex-extras", canToggle: false),
        ])
        state.unpricedModels = ["codex-next-preview"]
        return state
    }
}
