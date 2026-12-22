import Foundation
import SwitchyardKit

/// In-memory Core: sample data plus enough behaviour (state transitions, events, admin gate)
/// for every screen to be exercised.
public final class FakeCoreState: @unchecked Sendable {
    public static let adminToken = "fake-admin-token"

    let lock = NSLock()
    public var emit: (@Sendable (Event) -> Void)?
    public private(set) var sessions: [Session]
    public private(set) var approvals: [Approval]
    public private(set) var inbox: [SourceItem]
    public private(set) var policies: [PolicyProfile]
    public private(set) var credentials: [CredentialBinding]
    public private(set) var hosts: [AgentHost]
    public private(set) var repos: [RepoConfig]
    public private(set) var settings: CoreSettings
    private var counter = 100
    public var connectorsEnabled = true
    public var extensionsEnabled = true
    public var knownGapsEnabled = true
    /// false: `sessions.remove` answers "method not found", as an older Core does.
    public var removeEnabled = true
    /// Agents whose process is still alive: `sessions.remove` keeps them.
    public var liveAgentIds: Set<String> = []
    /// false: workspace.suggest answers "method not found", as an older Core does.
    public var suggestEnabled = true

    // MARK: Direct terminals (docs/api.md, "Direct terminal")

    /// true: `system.ping` names `direct_terminal`, and the run methods answer. Off, like a Core before it.
    public var directTerminalEnabled = false
    /// What `runs.stop_all` answered, and the clients that registered, for tests.
    public internal(set) var registeredClients: [String] = []
    public internal(set) var stopAllReasons: [String] = []
    /// The `stop_agents` of every `updates.install`.
    public internal(set) var installsStopAgents: [Bool] = []

    /// Turns the capability on and adds one agent in each state the terminal tab can be in.
    public func enableDirectTerminals() {
        let now = Date()
        let extra = [
            Session(id: "d1", name: "Asks in the terminal", agent: .claude, workspaceKind: .scratch, path: "~/switchyard/scratch/d1", state: .waitingOnMe, waitingReason: .terminal, createdAt: now.addingTimeInterval(-3600), terminal: .live, lastEventAt: now),
            Session(id: "d2", name: "Open in another window", agent: .codex, workspaceKind: .scratch, path: "~/switchyard/scratch/d2", state: .running, createdAt: now.addingTimeInterval(-3600), terminal: .elsewhere, lastEventAt: now),
            Session(id: "d3", name: "Stopped in the middle", agent: .claude, workspaceKind: .scratch, path: "~/switchyard/scratch/d3", state: .waitingOnMe, waitingReason: .interrupted, createdAt: now.addingTimeInterval(-7200),
                    interruption: Interruption(cause: .appQuit, wasWorking: true, at: now.addingTimeInterval(-600)), lastEventAt: now.addingTimeInterval(-600)),
            Session(id: "d4", name: "Left alone for days", agent: .claude, workspaceKind: .scratch, path: "~/switchyard/scratch/d4", state: .running, createdAt: now.addingTimeInterval(-9 * 86_400), terminal: .none, lastEventAt: now.addingTimeInterval(-5 * 86_400)),
        ]
        lock.withLock { directTerminalEnabled = true; sessions.append(contentsOf: extra) }
        extra.forEach { emit?(.sessionChanged($0)) }
    }

    /// Every working agent now waits for the owner.
    public func finishTheWork() {
        lock.withLock {
            for i in sessions.indices where [.running, .planning, .preparing].contains(sessions[i].state) { sessions[i].state = .waitingOnMe }
        }
    }

    // MARK: Usage history, machine load and the AI tools' files (docs/api.md)

    /// false: usage.history, machine.status and tool_files.* answer "method not found", as an older Core does.
    public var insightEnabled = true
    public enum MachineScenario: Sendable { case normal, justStarted, sparse }
    public var machineScenario = MachineScenario.normal
    /// false: no agent has worked yet, so the usage history is empty.
    public var usageSampleEnabled = true
    /// More agents in the usage history and on the machine, to see how the tables behave with many rows.
    public var extraInsightSessions = 0
    /// What Docker looks like on the sample computer; `.absent` is a Core that does not report it.
    public enum DockerScenario: Sendable { case running, empty, notInstalled, notRunning, noAccess, absent }
    public var dockerScenario = DockerScenario.running
    /// Containers that have stopped: Core does not list them any more.
    var stoppedContainers: Set<String> = []
    public func stopContainer(_ id: String) { lock.withLock { _ = stoppedContainers.insert(id) } }
    /// The parameters of the last `sessions.create`, as Core received them.
    public internal(set) var lastCreateParams: JSONValue?
    /// nil: the setting is absent, as in an older Core.
    public func setRemoteControlSetting(_ value: Bool?) { lock.withLock { settings.remoteControl = value } }
    public internal(set) var machineStatusCalls = 0
    public internal(set) var lastMachinePeriod: MachinePeriod?
    /// true: a usage.history of more than 30 days fails, to see that the screen does not depend on it.
    public var failWideUsage = false
    public internal(set) var lastUsageDays: Int?
    /// The `days` of every usage.history request, in order.
    public internal(set) var usageRequests: [Int] = []
    /// What `extensions.warnings` answers.
    public var extensionWarnings: [String] = []
    public var extensionWarningsEnabled = true
    var toolFiles: [FakeToolFile] = FakeToolFile.sample

    // MARK: Agent programs (docs/api.md, "Finding the agent programs")

    public var programsEnabled = true
    /// What the owner's shell finds. Remove an entry to picture the "missing" case.
    public var installedPrograms: [AgentKind: String] = [.claude: "/Users/me/.local/bin/claude", .codex: "/opt/homebrew/bin/codex"]
    /// Paths that are executable files; `settings.save` refuses any other new path.
    public var executableFiles: Set<String> = ["/Users/me/.local/bin/claude", "/opt/homebrew/bin/codex", "/usr/local/bin/claude", "/usr/local/bin/codex"]

    private func expanded(_ path: String) -> String { path.hasPrefix("~/") ? "/Users/me/" + path.dropFirst(2) : path }

    private func checkProgramPath(_ agent: AgentKind, _ path: String, was old: String) throws {
        guard !path.isEmpty, path != old else { return }
        let full = expanded(path)
        guard full.hasPrefix("/") else { throw RPCFailure(-32602, "\(agent.rawValue)_path: \(path) is not a full path. Use a path that starts with / or ~/.") }
        guard executableFiles.contains(full) else { throw RPCFailure(-32602, "\(agent.rawValue)_path: \(path) is not an executable file.") }
    }

    func programs() -> [AgentProgram] {
        lock.withLock {
            AgentKind.allCases.map { agent in
                let set = agent == .claude ? settings.claudePath : settings.codexPath
                if !set.isEmpty {
                    let full = expanded(set)
                    return AgentProgram(agent: agent, source: .setting, path: full,
                                        problem: executableFiles.contains(full) ? nil : "\(full) is not an executable file any more.")
                }
                if let found = installedPrograms[agent] { return AgentProgram(agent: agent, source: .found, path: found) }
                return AgentProgram(agent: agent, source: .missing, path: nil,
                                    problem: "\(agent.rawValue) was not found. Install it, or choose it in Settings.")
            }
        }
    }
    public private(set) var lastRetryParams: [String: JSONValue] = [:]

    // MARK: Updates (docs/api.md, "Updates"), scripted

    /// What `updates.install` does. `.none`: nothing is on offer.
    public enum UpdateScenario: Sendable { case none, available, blocked, cancelsOnInstall }
    public var updatesEnabled = true
    /// Pause between the steps of an install (downloading 0, 25, 50, 75, 100 percent, then installing).
    public var updateStepDelay: Duration = .milliseconds(400)
    /// Called after a successful install, when the real installer would replace Core and drop the connection.
    public var onRestartCore: (@Sendable () -> Void)?
    private var scenario: UpdateScenario = .available
    private var _updateStatus = UpdateStatus(currentVersion: "0.1.0", available: FakeCoreState.offer, lastChecked: Date().addingTimeInterval(-3600))
    public var updateStatus: UpdateStatus { lock.withLock { _updateStatus } }

    static let offer = AvailableUpdate(
        version: "0.2.0",
        notes: "## What's new\n\n- Switchyard can now **update itself** from the app.\n- Approvals show what an agent is about to run.\n- Fixes for [reconnecting](https://example.com/untrusted) after a restart.\n\n## Fixes\n\n- The terminal no longer loses its place after a reconnect.\n- Plans open on the right tab.",
        url: "https://github.com/acme/switchyard/releases/tag/v0.2.0",
        publishedAt: Date().addingTimeInterval(-86_400), size: 48_500_000)

    public func setUpdateScenario(_ s: UpdateScenario) {
        let status: UpdateStatus = lock.withLock {
            scenario = s
            let current = _updateStatus.currentVersion
            switch s {
            case .none: _updateStatus = UpdateStatus(currentVersion: current, lastChecked: _updateStatus.lastChecked)
            case .available, .cancelsOnInstall: _updateStatus = UpdateStatus(currentVersion: current, available: Self.offer, lastChecked: _updateStatus.lastChecked)
            case .blocked:
                _updateStatus = UpdateStatus(currentVersion: current, available: Self.offer,
                                             blocker: "This is a developer build, so it cannot update itself. Install the release to get updates.",
                                             lastChecked: _updateStatus.lastChecked)
            }
            return _updateStatus
        }
        emit?(.updateChanged(status))
    }
    /// Replaces the status as Core would on its own (a check, progress) and tells the clients.
    public func setUpdateStatus(_ status: UpdateStatus) {
        lock.withLock { _updateStatus = status }
        emit?(.updateChanged(status))
    }
    public func setCurrentVersion(_ version: String) {
        lock.withLock { _updateStatus.currentVersion = version; _updateStatus.available = nil; _updateStatus.phase = .idle }
    }
    /// The notice Core sends when it first finds a version.
    public func announceUpdate() {
        emit?(.notice(kind: .updateAvailable, title: "Switchyard \(Self.offer.version) is available", body: "Open Switchyard to update.", sessionId: nil))
    }

    private func installUpdate(version: String) throws -> UpdateStatus {
        let started: UpdateStatus = try lock.withLock {
            guard updatesEnabled, let offer = _updateStatus.available, offer.version == version,
                  _updateStatus.phase == .idle, _updateStatus.blocker == nil else {
                throw RPCFailure(CoreError.conflictCode, "that update is not on offer, or an install is already running")
            }
            _updateStatus.phase = .downloading; _updateStatus.progress = 0; _updateStatus.error = nil
            return _updateStatus
        }
        let delay = updateStepDelay
        let cancels = lock.withLock { scenario == .cancelsOnInstall }
        Task.detached { [weak self] in
            guard let self else { return }
            for percent in [25, 50, 75, 100] {
                try? await Task.sleep(for: delay)
                var s = self.updateStatus; s.progress = percent; self.setUpdateStatus(s)
            }
            var s = self.updateStatus; s.phase = .installing; s.progress = nil; self.setUpdateStatus(s)
            try? await Task.sleep(for: delay)
            if cancels {
                s.phase = .idle
                s.error = "The password was not entered, so nothing was changed."
                self.setUpdateStatus(s)
            } else {
                self.lock.withLock { self._updateStatus = UpdateStatus(currentVersion: version, lastChecked: Date()) }
                self.onRestartCore?()
            }
        }
        return started
    }

    static func knownGaps(agent: String?) -> [String] {
        let everywhere = "Hooks, connected services (MCP) and the agent's own file tools run outside the sandbox. Only Switchyard's policy checks cover them."
        if agent == "codex" {
            return ["A script run by Codex can use Apple's `security` tool to read keychain items that trust it, such as the GitHub token saved by `gh`. Codex's sandbox can't block this; Switchyard only sees the command that starts the script.", everywhere]
        }
        return ["Apple's `security` tool is blocked, but a script can still ask macOS for keychain items directly. macOS asks you first unless the item already trusts that program.", everywhere]
    }
    public private(set) var extensions: [Extension] = []
    public private(set) var marketplaces: [Marketplace] = [
        Marketplace(agent: .claude, name: "claude-plugins-official", source: "anthropics/claude-plugins-official"),
        Marketplace(agent: .codex, name: "codex-community", source: "acme/codex-community"),
    ]
    public private(set) var availablePlugins: [AvailablePlugin] = [
        AvailablePlugin(agent: .claude, name: "superpowers", marketplace: "claude-plugins-official", description: "Planning, TDD and review workflows", version: "0.5.7", installed: true),
        AvailablePlugin(agent: .claude, name: "frontend-design", marketplace: "claude-plugins-official", description: "Guidance for distinctive UI", version: "1.2.0", runsCode: ["hooks", "mcp_servers"]),
        AvailablePlugin(agent: .claude, name: "code-review", marketplace: "claude-plugins-official", description: "Review a pull request", version: "0.9.1"),
        AvailablePlugin(agent: .codex, name: "terraform-tools", marketplace: "codex-community", description: "Terraform helpers", version: "0.3.0", runsCode: []),
    ]

    public func addExtension(_ e: Extension) { lock.withLock { extensions.append(e) } }
    public func setExtensions(_ list: [Extension]) { lock.withLock { extensions = list } }
    public var unpricedModels: [String] = []
    public private(set) var connectors: [ConnectorStatus] = [
        ConnectorStatus(name: "jira", configured: true), ConnectorStatus(name: "github", configured: false),
        ConnectorStatus(name: "slack", configured: false), ConnectorStatus(name: "op-service-account", configured: false),
    ]

    public init(sessions: [Session], approvals: [Approval], inbox: [SourceItem], policies: [PolicyProfile],
                credentials: [CredentialBinding], hosts: [AgentHost], repos: [RepoConfig], settings: CoreSettings) {
        self.sessions = sessions; self.approvals = approvals; self.inbox = inbox; self.policies = policies
        self.credentials = credentials; self.hosts = hosts; self.repos = repos; self.settings = settings
    }

    public static func empty() -> FakeCoreState {
        let state = FakeCoreState(sessions: [], approvals: [], inbox: [], policies: [balancedProfile], credentials: [],
                                  hosts: [AgentHost(name: localHostName, sshTarget: "", daemonVersion: "0.1.0", status: .connected)],
                                  repos: [], settings: CoreSettings())
        state.usageSampleEnabled = false
        state.machineScenario = .justStarted
        return state
    }

    // MARK: Mutation helpers (also used by tests to drive events)

    public func upsert(_ s: Session) {
        lock.withLock {
            if let i = sessions.firstIndex(where: { $0.id == s.id }) { sessions[i] = s } else { sessions.append(s) }
        }
        emit?(.sessionChanged(s))
    }

    public func addApproval(_ a: Approval) {
        lock.withLock { approvals.append(a) }
        emit?(.approvalRequested(a))
    }

    // MARK: RPC

    func handle(method: String, params: JSONValue) throws -> JSONValue {
        func str(_ k: String) throws -> String {
            guard let v = params[k]?.stringValue else { throw RPCFailure(-32602, "missing \(k)") }
            return v
        }
        func requireAdmin() throws {
            guard params["admin_token"]?.stringValue == Self.adminToken else {
                throw RPCFailure(CoreError.adminRequiredCode, "admin unlock required")
            }
        }
        func enc<T: Encodable>(_ v: T) throws -> JSONValue { try JSONValue(encoding: v) }
        func dec<T: Decodable>(_ k: String, _ t: T.Type) throws -> T {
            guard let v = params[k] else { throw RPCFailure(-32602, "missing \(k)") }
            return try CoreJSON.decoder.decode(T.self, from: try CoreJSON.encoder.encode(v))
        }

        switch method {
        case "system.ping":
            return lock.withLock { directTerminalEnabled } ? ["version": "0.1.0-fake", "capabilities": [.string(Capabilities.directTerminal)]] : ["version": "0.1.0-fake"]
        case "terminals.register":
            guard lock.withLock({ directTerminalEnabled }) else { throw RPCFailure(-32601, "method not found: terminals.register") }
            lock.withLock { registeredClients.append(params["client_id"]?.stringValue ?? "") }
            // Core offers the launches that wait for a terminal.
            let wanted = lock.withLock { sessions.filter { $0.terminal == .wanted }.map(\.id) }
            for id in wanted { emit?(.terminalWanted(sessionId: id)) }
            return [:]
        case "runs.stop_all":
            guard lock.withLock({ directTerminalEnabled }) else { throw RPCFailure(-32601, "method not found: runs.stop_all") }
            lock.withLock { stopAllReasons.append(params["reason"]?.stringValue ?? "") }
            return ["stopped": 0, "remaining": 0]
        case "sessions.continue":
            guard lock.withLock({ directTerminalEnabled }) else { throw RPCFailure(-32601, "method not found: sessions.continue") }
            return try enc(try mutate(try str("id")) { $0.state = .running; $0.waitingReason = nil; $0.interruption = nil })
        case "admin.unlock":
            return ["admin_token": .string(Self.adminToken), "expires_at": .string(CoreJSON.formatDate(Date().addingTimeInterval(300)))]
        case "sessions.list": return try enc(lock.withLock { sessions })
        case "sessions.get": return try enc(try find(try str("id")))
        case "sessions.create": return try create(try dec("workspace", WorkspaceRequest.self), params: params)
        case "sessions.approve_plan":
            return try enc(try mutate(try str("id")) { $0.state = .running; $0.waitingReason = nil; if $0.planFirst { $0.planApproved = true } })
        case "sessions.request_plan_changes":
            let s = try mutate(try str("id")) { $0.state = .planning; $0.waitingReason = nil }
            schedulePlanReady(s.id)
            return try enc(s)
        case "sessions.retry":
            lock.withLock { lastRetryParams = { if case .object(let o) = params { return o }; return [:] }() }
            let consent = params["trust_project_hooks"] == .bool(true) || params["isolate_project"] == .bool(true)
            if params["trust_project_hooks"] == .bool(true), let s = try? find(try str("id")), !s.unreviewableFiles.isEmpty {
                throw RPCFailure(CoreError.conflictCode, "the project settings cannot be reviewed; run without them or discard")
            }
            return try enc(try mutate(try str("id")) {
                if $0.needsProjectConsent && !consent { $0.state = .failed; return }
                $0.needsProjectConsent = false; $0.failureReason = nil; $0.state = .running
            })
        case "policies.known_gaps":
            guard knownGapsEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try JSONValue(encoding: FakeCoreState.knownGaps(agent: params["agent"]?.stringValue))
        case "sessions.finish":
            let id = try str("id")
            let s = try mutate(id) { $0.state = $0.workspaceKind == .scratch ? .done : .review; if $0.state == .review { $0.prUrl = "https://github.com/acme/infra/pull/999" } }
            return try enc(FinishResult(session: s, warnings: s.workspaceKind == .scratch ? [] : ["Comment-back skipped: no source linked."]))
        case "sessions.graduate":
            let dest = params["destination"]?.stringValue ?? "~/IdeaProjects/graduated"
            return try enc(try mutate(try str("id")) { $0.workspaceKind = .worktree; $0.graduatedTo = dest; $0.path = dest; $0.repoPath = dest; $0.branch = "main" })
        case "sessions.discard":
            let id = try str("id")
            let s = try find(id)
            guard s.workspaceKind == .scratch else { throw RPCFailure(CoreError.policyDeniedCode, "only scratch agents can be discarded") }
            // Like Core: the agent ends and stays on the list as done until it is removed.
            _ = try mutate(id) { $0.state = .done; $0.waitingReason = nil; $0.endedAt = Date() }
            return [:]
        case "sessions.remove":
            guard removeEnabled else { throw RPCFailure(-32601, "unknown method sessions.remove") }
            guard case .array(let list)? = params["ids"], !list.isEmpty, list.count <= 1000 else {
                throw RPCFailure(-32602, "ids must hold 1 to 1000 session ids")
            }
            return try enc(removeSessions(list.compactMap(\.stringValue)))
        case "sessions.link_source":
            let item = try str("source_item_id")
            return try enc(try mutate(try str("id")) { $0.sourceItemId = item })
        case "sessions.set_overrides":
            let o = try dec("overrides", CapabilityMap<RuleMode>.self)
            return try enc(try mutate(try str("id")) { $0.overrides = o })
        case "sessions.brief":
            let s = try find(try str("id"))
            return s.sourceItemId == nil ? ["markdown": nil] : ["markdown": .string("# Task brief\n\nSource: \(s.sourceItemId ?? "")\n\n## Acceptance criteria\n\n- Dev workloads read from DocumentDB\n- No change to prod\n- Rollback documented\n\n## Related\n\n- `DO-4590` network peering")]
        case "sessions.plan":
            let s = try find(try str("id"))
            return s.state == .planning || s.state == .preparing ? ["markdown": nil] : ["markdown": "# Plan\n\n1. Inspect the current `mongo` module and its variables.\n2. Add a `docdb` module with the same outputs.\n3. Switch the dev stack and run `terraform plan` in TerraDuckTel.\n\n```hcl\nmodule \"docdb\" {\n  source = \"../modules/docdb\"\n}\n```\n\nRisk: connection string format differs."]
        case "sessions.diff":
            // Like the real Core: a scratch folder diffs against git's empty tree, a repo against its base branch.
            let scratch = (try? find(try str("id")))?.workspaceKind == .scratch
            return ["base": scratch ? "4b825dc642cb6eb9a060e54bf8d69288fbee4904" : "main", "patch": .string(Self.samplePatch)]
        case "sessions.rules":
            let s = try find(try str("id"))
            return try enc([
                RuleFile(scope: .global, path: "~/.claude/CLAUDE.md", agent: .claude, content: "# Global rules\n\n- Conventional commits\n- Never print secrets"),
                RuleFile(scope: .global, path: "~/.codex/AGENTS.md", agent: .codex, content: "# Global rules\n\n- Conventional commits"),
                RuleFile(scope: .repo, path: "\(s.repoPath ?? s.path)/CLAUDE.md", agent: .claude, content: "# Repo rules\n\nTerraform plan and apply run in TerraDuckTel."),
                RuleFile(scope: .repo, path: "\(s.repoPath ?? s.path)/AGENTS.md", agent: .codex, content: "# Repo rules\n\nTerraform plan runs remotely."),
            ])
        case "approvals.list":
            let sid = params["session_id"]?.stringValue
            var pendingOnly = false
            if case .bool(true)? = params["pending_only"] { pendingOnly = true }
            return try enc(lock.withLock { approvals }.filter { (sid == nil || $0.sessionId == sid) && (!pendingOnly || $0.isPending) })
        case "approvals.decide":
            let req = try CoreJSON.decoder.decode(DecideApproval.self, from: try CoreJSON.encoder.encode(params))
            if req.decision == .always { try requireAdmin2(req.adminToken) }
            return try enc(try decide(req))
        case "workspace.suggest":
            guard suggestEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try enc(try suggestion(params))
        case "inbox.list":
            var includeDismissed = false
            if case .bool(true)? = params["include_dismissed"] { includeDismissed = true }
            return try enc(lock.withLock { inbox }.filter { includeDismissed || !$0.dismissed })
        case "inbox.refresh": return ["errors": []]
        case "inbox.mark_seen": return try enc(try mutateItem(try str("id")) { $0.seen = true; $0.changes = [] })
        case "inbox.dismiss": return try enc(try mutateItem(try str("id")) { $0.dismissed = true })
        case "policies.list": return try enc(lock.withLock { policies })
        case "policies.save":
            try requireAdmin()
            let p = try dec("profile", PolicyProfile.self)
            lock.withLock { if let i = policies.firstIndex(where: { $0.name == p.name }) { policies[i] = p } else { policies.append(p) } }
            return try enc(p)
        case "policies.delete":
            try requireAdmin(); let n = try str("name")
            lock.withLock { policies.removeAll { $0.name == n } }
            return [:]
        case "settings.get": return try enc(lock.withLock { settings })
        case "settings.save":
            try requireAdmin()
            let s = try dec("settings", CoreSettings.self)
            let old = lock.withLock { settings }
            try checkProgramPath(.claude, s.claudePath, was: old.claudePath)
            try checkProgramPath(.codex, s.codexPath, was: old.codexPath)
            lock.withLock { settings = s }
            return try enc(s)
        case "agents.programs":
            guard programsEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try enc(programs())
        case "credentials.list": return try enc(lock.withLock { credentials })
        case "credentials.save":
            try requireAdmin()
            let b = try dec("binding", CredentialBinding.self)
            lock.withLock { if let i = credentials.firstIndex(where: { $0.name == b.name }) { credentials[i] = b } else { credentials.append(b) } }
            return try enc(b)
        case "credentials.delete":
            try requireAdmin(); let n = try str("name")
            lock.withLock { credentials.removeAll { $0.name == n } }
            return [:]
        case "hosts.list": return try enc(lock.withLock { hosts })
        case "hosts.add":
            try requireAdmin()
            let name = try str("name")
            var h = try lock.withLock { hosts.first { $0.name == name } }
                ?? AgentHost(name: name, sshTarget: try str("ssh_target"), daemonVersion: nil, status: .connecting, claudePath: "", codexPath: "")
            if let path = try? str("claude_path") { h.claudePath = path }
            if let path = try? str("codex_path") { h.codexPath = path }
            lock.withLock { if let i = hosts.firstIndex(where: { $0.name == name }) { hosts[i] = h } else { hosts.append(h) } }
            emit?(.hostChanged(h))
            return try enc(h)
        case "hosts.remove":
            try requireAdmin(); let n = try str("name")
            lock.withLock { hosts.removeAll { $0.name == n } }
            return [:]
        case "connectors.list":
            guard connectorsEnabled else { throw RPCFailure(-32601, "method not found: connectors.list") }
            return try enc(lock.withLock { connectors })
        case "connectors.set_token":
            guard connectorsEnabled else { throw RPCFailure(-32601, "method not found: connectors.set_token") }
            try requireAdmin()
            let n = try str("name")
            guard !(try str("token")).isEmpty else { throw RPCFailure(-32602, "empty token") }
            guard lock.withLock({ connectors.contains { $0.name == n } }) else { throw RPCFailure(CoreError.notFoundCode, "no such connector") }
            lock.withLock { if let i = connectors.firstIndex(where: { $0.name == n }) { connectors[i].configured = true } }
            return [:]
        case "extensions.list", "extensions.get", "extensions.set_enabled", "extensions.available", "extensions.install",
             "extensions.update", "extensions.remove", "marketplaces.list", "marketplaces.add", "marketplaces.remove":
            guard extensionsEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try handleExtensions(method: method, params: params, requireAdmin: requireAdmin)
        case "usage.history", "machine.status", "tool_files.list", "tool_files.read", "tool_files.save":
            guard insightEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try handleInsight(method: method, params: params, requireAdmin: requireAdmin)
        case "extensions.warnings":
            guard extensionsEnabled, extensionWarningsEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try enc(extensionWarnings)
        case "updates.status", "updates.check", "updates.install":
            guard updatesEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            if method == "updates.install" { lock.withLock { installsStopAgents.append(params["stop_agents"] == .bool(true)) }; return try enc(try installUpdate(version: try str("version"))) }
            if method == "updates.check" { lock.withLock { _updateStatus.lastChecked = Date() } }
            return try enc(updateStatus)
        case "repos.list": return try enc(lock.withLock { repos })
        case "repos.save":
            let r = try dec("repo", RepoConfig.self)
            lock.withLock { if let i = repos.firstIndex(where: { $0.path == r.path }) { repos[i] = r } else { repos.append(r) } }
            return try enc(r)
        case "notes.list":
            let sid = try str("session_id")
            return try enc([Note(id: "n1-\(sid)", sessionId: sid, kind: .decision, body: "Chose DocumentDB 5.0 for engine compatibility."),
                            Note(id: "n2-\(sid)", sessionId: sid, kind: .summary, body: "Module added, dev stack switched.", exported: true)])
        case "notes.export":
            let sid = try str("session_id")
            return ["path": .string("/Users/me/Obsidian/Switchyard/\(sid).md")]
        case "usage.summary":
            let all = lock.withLock { sessions }
            var total = TokenUsage()
            var by: [String: TokenUsage] = [:]
            for s in all { total.inputTokens += s.usage.inputTokens; total.outputTokens += s.usage.outputTokens; total.estimatedCostUsd += s.usage.estimatedCostUsd; by[s.id] = s.usage }
            return try enc(UsageSummary(total: total, bySession: by, unpricedModels: unpricedModels))
        default: throw RPCFailure(-32601, "method not found: \(method)")
        }
    }

    private func handleExtensions(method: String, params: JSONValue, requireAdmin: () throws -> Void) throws -> JSONValue {
        func str(_ k: String) throws -> String {
            guard let v = params[k]?.stringValue else { throw RPCFailure(-32602, "missing \(k)") }
            return v
        }
        func agent() -> AgentKind? { params["agent"]?.stringValue.flatMap(AgentKind.init(rawValue:)) }
        func mutate(_ id: String, _ change: (inout Extension) -> Void) throws -> Extension {
            let updated: Extension = try lock.withLock {
                guard let i = extensions.firstIndex(where: { $0.id == id }) else { throw RPCFailure(CoreError.notFoundCode, "no such extension") }
                change(&extensions[i]); return extensions[i]
            }
            emit?(.extensionsChanged)
            return updated
        }
        switch method {
        case "extensions.list":
            var wanted = agent()
            if let sid = params["session_id"]?.stringValue { wanted = try find(sid).agent }
            return try JSONValue(encoding: lock.withLock { extensions }.filter { wanted == nil || $0.agent == wanted })
        case "extensions.get":
            let id = try str("id")
            guard let e = lock.withLock({ extensions.first { $0.id == id } }) else { throw RPCFailure(CoreError.notFoundCode, "no such extension") }
            let skills = lock.withLock { extensions }.filter { $0.pluginId == e.id }
            let md = e.kind == .plugin ? "# \(e.name)\n\n\(e.description)\n\n## Provides\n\n" + skills.map { "- `\($0.name)`" }.joined(separator: "\n")
                                       : "---\nname: \(e.name)\n---\n\n# \(e.name)\n\n\(e.description)\n\n## When to use\n\n- When the task matches the description.\n\n```sh\necho hello\n```"
            let files = e.kind == .plugin ? ["README.md", "plugin.json", "hooks/hooks.json"] : ["SKILL.md", "scripts/run.sh"]
            return try JSONValue(encoding: ExtensionDetail(extension: e, markdown: md, files: files, skills: skills))
        case "extensions.set_enabled":
            try requireAdmin()
            var on = false
            if case .bool(let b)? = params["enabled"] { on = b }
            let id = try str("id")
            guard lock.withLock({ extensions.first { $0.id == id }?.canToggle }) == true else { throw RPCFailure(CoreError.policyDeniedCode, "this cannot be switched on or off") }
            return try JSONValue(encoding: try mutate(id) { $0.enabled = on })
        case "extensions.update":
            try requireAdmin()
            return try JSONValue(encoding: try mutate(try str("id")) { $0.version = ($0.version ?? "0.0.0") + "+1" })
        case "extensions.remove":
            try requireAdmin()
            let id = try str("id")
            guard lock.withLock({ extensions.first { $0.id == id }?.canRemove }) == true else { throw RPCFailure(CoreError.policyDeniedCode, "this cannot be removed") }
            lock.withLock { extensions.removeAll { $0.id == id || $0.pluginId == id } }
            emit?(.extensionsChanged)
            return [:]
        case "extensions.available":
            let a = agent(); let q = params["query"]?.stringValue?.lowercased()
            let installedNames = Set(lock.withLock { extensions }.map(\.name))
            return try JSONValue(encoding: lock.withLock { availablePlugins }.filter { (a == nil || $0.agent == a) && (q == nil || $0.name.lowercased().contains(q!) || $0.description.lowercased().contains(q!)) }
                .map { var p = $0; p.installed = installedNames.contains(p.name); return p })
        case "extensions.install":
            try requireAdmin()
            let name = try str("name"); let mp = try str("marketplace")
            guard let a = agent(), lock.withLock({ availablePlugins.contains { $0.name == name && $0.marketplace == mp } }) else { throw RPCFailure(CoreError.notFoundCode, "no such plugin") }
            let e = Extension(id: "\(a.rawValue)-plugin-\(name)", kind: .plugin, agent: a, scope: .user, name: name, description: "Installed from \(mp)",
                              version: "1.0.0", source: mp, path: "~/.\(a.rawValue)/plugins/\(name)", runsCode: ["hooks"])
            lock.withLock { extensions.append(e) }
            emit?(.extensionsChanged)
            return try JSONValue(encoding: e)
        case "marketplaces.list": return try JSONValue(encoding: lock.withLock { marketplaces })
        case "marketplaces.add":
            try requireAdmin()
            let src = try str("source")
            let m = Marketplace(agent: agent() ?? .claude, name: (src as NSString).lastPathComponent, source: src)
            lock.withLock { marketplaces.append(m) }
            emit?(.extensionsChanged)
            return try JSONValue(encoding: m)
        default: // marketplaces.remove
            try requireAdmin()
            let name = try str("name"); let a = agent()
            lock.withLock { marketplaces.removeAll { $0.name == name && $0.agent == a } }
            emit?(.extensionsChanged)
            return [:]
        }
    }

    private func requireAdmin2(_ token: String?) throws {
        guard token == Self.adminToken else { throw RPCFailure(CoreError.adminRequiredCode, "admin unlock required") }
    }

    /// What Core does for `sessions.remove`: only done or failed agents whose process is gone; files are never touched.
    private func removeSessions(_ ids: [String]) -> RemoveSessionsResult {
        var result = RemoveSessionsResult()
        var freedItems = false
        for id in ids where !result.removed.contains(id) && !result.kept.contains(where: { $0.id == id }) {
            let found = lock.withLock { sessions.first { $0.id == id } }
            guard let s = found else { result.kept.append(KeptSession(id: id, reason: "there is no such agent (it may already be removed)")); continue }
            guard s.state == .done || s.state == .failed else {
                result.kept.append(KeptSession(id: id, reason: s.state == .preparing ? "it is still being prepared" : "it has not finished yet: finish or discard it first")); continue
            }
            guard !lock.withLock({ liveAgentIds.contains(id) }) else {
                result.kept.append(KeptSession(id: id, reason: "its agent process is still running; nothing was stopped")); continue
            }
            lock.withLock {
                sessions.removeAll { $0.id == id }
                for i in inbox.indices where inbox[i].sessionId == id { inbox[i].sessionId = nil; freedItems = true }
            }
            result.removed.append(id)
            emit?(.sessionRemoved(id: id))
        }
        if freedItems { emit?(.inboxChanged(unseen: UInt32(lock.withLock { inbox.filter { !$0.seen && !$0.dismissed }.count }))) }
        return result
    }

    /// For tests: takes a session out without any event.
    public func removeForTest(_ id: String) { lock.withLock { sessions.removeAll { $0.id == id } } }

    private func find(_ id: String) throws -> Session {
        guard let s = lock.withLock({ sessions.first { $0.id == id } }) else { throw RPCFailure(CoreError.notFoundCode, "no such agent") }
        return s
    }

    private func mutate(_ id: String, _ change: (inout Session) -> Void) throws -> Session {
        let updated: Session = try lock.withLock {
            guard let i = sessions.firstIndex(where: { $0.id == id }) else { throw RPCFailure(CoreError.notFoundCode, "no such agent") }
            change(&sessions[i])
            return sessions[i]
        }
        emit?(.sessionChanged(updated))
        return updated
    }

    private func mutateItem(_ id: String, _ change: (inout SourceItem) -> Void) throws -> SourceItem {
        let (item, unseen): (SourceItem, UInt32) = try lock.withLock {
            guard let i = inbox.firstIndex(where: { $0.id == id }) else { throw RPCFailure(CoreError.notFoundCode, "no such item") }
            change(&inbox[i])
            return (inbox[i], UInt32(inbox.filter { !$0.seen && !$0.dismissed }.count))
        }
        emit?(.inboxChanged(unseen: unseen))
        return item
    }

    private func decide(_ req: DecideApproval) throws -> Approval {
        let (approval, sessionId, stillPending): (Approval, String, Bool) = try lock.withLock {
            guard let i = approvals.firstIndex(where: { $0.id == req.id }) else { throw RPCFailure(CoreError.notFoundCode, "no such approval") }
            guard approvals[i].isPending else { throw RPCFailure(CoreError.conflictCode, "already decided") }
            if req.openFolder {
                guard req.decision == .session, approvals[i].folder != nil else {
                    throw RPCFailure(-32602, "open_folder needs decision session and an approval that has a folder")
                }
            }
            approvals[i].decision = req.decision
            approvals[i].answeredFrom = req.answeredFrom
            approvals[i].note = req.note
            approvals[i].decidedAt = Date()
            let sid = approvals[i].sessionId
            if req.openFolder, let folder = approvals[i].folder, let k = sessions.firstIndex(where: { $0.id == sid }),
               !sessions[k].extraFolders.contains(folder.path) {
                sessions[k].extraFolders.append(folder.path)
            }
            return (approvals[i], sid, approvals.contains { $0.sessionId == sid && $0.isPending })
        }
        if req.openFolder, let s = lock.withLock({ sessions.first { $0.id == sessionId } }) { emit?(.sessionChanged(s)) }
        emit?(.approvalDecided(approval))
        if !stillPending { _ = try? mutate(sessionId) { $0.state = .running; $0.waitingReason = nil } }
        return approval
    }

    // MARK: workspace.suggest, scripted by item or by words in the text

    static func strings(_ v: JSONValue?) -> [String] {
        guard case .array(let items)? = v else { return [] }
        return items.compactMap { $0.stringValue }
    }

    static let infraRepo = RepoCandidate(path: "/Users/me/IdeaProjects/infra", name: "infra")
    static let ciToolsRepo = RepoCandidate(path: "/Users/me/IdeaProjects/ci-tools", name: "ci-tools")
    static let vendorRepo = RepoCandidate(path: "/Users/me/IdeaProjects/vendor", name: "vendor")

    /// How long Core takes over this question (to see "Finding the right repository…"); nil is no wait.
    func extraDelay(method: String, params: JSONValue) -> Duration? {
        guard method == "workspace.suggest" else { return nil }
        if params["source_item_id"]?.stringValue == "i8" { return .seconds(20) }
        if params["text"]?.stringValue?.lowercased().contains("slow") == true { return .seconds(20) }
        return nil
    }

    private func suggestion(_ params: JSONValue) throws -> WorkspaceSuggestion {
        let found = { (primary: RepoCandidate, also: [RepoCandidate], reason: String) in
            WorkspaceSuggestion(primary: primary, also: also, confidence: .high, reason: reason, method: .agent)
        }
        if let id = params["source_item_id"]?.stringValue {
            guard lock.withLock({ inbox.contains { $0.id == id } }) else { throw RPCFailure(CoreError.notFoundCode, "no such inbox item") }
            switch id {
            case "i6": return found(Self.infraRepo, [Self.ciToolsRepo, Self.vendorRepo], "It adds a CloudWatch alarm, and infra holds the monitoring Terraform. The alarm's notifications are wired in ci-tools.")
            case "i3": return WorkspaceSuggestion(primary: Self.infraRepo, confidence: .high, reason: "The pull request link is on acme/infra.", method: .link)
            case "i7": return WorkspaceSuggestion(primary: Self.infraRepo, also: [Self.ciToolsRepo], confidence: .low, reason: "It could be either.", method: .agent)
            case "i8": return WorkspaceSuggestion(primary: nil, confidence: .none, reason: "", method: .none, problem: "Claude Code did not answer in 25 seconds.")
            default: return WorkspaceSuggestion(primary: nil, confidence: .none, reason: "", method: .none)
            }
        }
        let text = params["text"]?.stringValue?.lowercased() ?? ""
        if text.contains("unsure") { return WorkspaceSuggestion(primary: Self.infraRepo, also: [Self.ciToolsRepo], confidence: .low, reason: "It could be either.", method: .agent) }
        if text.contains("slow") { return WorkspaceSuggestion(primary: nil, confidence: .none, reason: "", method: .none, problem: "Claude Code did not answer in 25 seconds.") }
        if text.contains("ci-tools") { return found(Self.ciToolsRepo, [], "The text names ci-tools.") }
        if text.contains("infra") { return found(Self.infraRepo, [Self.ciToolsRepo, Self.vendorRepo], "The text names infra.") }
        return WorkspaceSuggestion(primary: nil, confidence: .none, reason: "", method: .none)
    }

    private func create(_ ws: WorkspaceRequest, params: JSONValue) throws -> JSONValue {
        let n = lock.withLock { counter += 1; return counter }
        let id = UUID().uuidString.lowercased()
        let name = params["name"]?.stringValue ?? "Untitled agent"
        var kind = WorkspaceKind.scratch
        var path = "~/switchyard/scratch/\(id)"
        var repo: String?
        var branch: String?
        switch ws {
        case .worktree(let r, let b, _): kind = .worktree; repo = r; branch = b ?? "scratch/2026-12-21-\(n)"; path = "\(r)/../worktrees/\(branch!)"
        case .folder(let p): kind = .folder; path = p
        case .scratch: break
        }
        let agent = params["agent"]?.stringValue.flatMap(AgentKind.init(rawValue:)) ?? .claude
        lock.withLock { lastCreateParams = params }
        // Claude only; absent means the setting. Codex ignores it.
        var remote = false
        if agent == .claude { remote = lock.withLock { if case .bool(let b)? = params["remote_control"] { return b }; return settings.remoteControl ?? false } }
        let session = Session(id: id, name: name, sourceItemId: params["source_item_id"]?.stringValue, agent: agent,
                              host: params["host"]?.stringValue ?? localHostName, workspaceKind: kind, path: path,
                              repoPath: repo, branch: branch, baseBranch: repo == nil ? nil : "main", policy: params["policy"]?.stringValue ?? "balanced", state: .preparing,
                              remoteControl: remote, extraFolders: Self.strings(params["extra_folders"]))
        lock.withLock { sessions.append(session) }
        emit?(.sessionChanged(session))
        var planFirst = false
        if case .bool(true)? = params["plan_first"] { planFirst = true }
        let sid = id
        Task.detached { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            if planFirst {
                _ = try? self?.mutate(sid) { $0.state = .planning }
                self?.schedulePlanReady(sid)
            } else {
                _ = try? self?.mutate(sid) { $0.state = .running }
            }
        }
        return try JSONValue(encoding: session)
    }

    private func schedulePlanReady(_ id: String) {
        Task.detached { [weak self] in
            try? await Task.sleep(for: .seconds(2))
            _ = try? self?.mutate(id) { $0.state = .waitingOnMe; $0.waitingReason = .planReady }
            self?.emit?(.notice(kind: .planReady, title: "Plan ready", body: "An agent has a plan for review.", sessionId: id))
        }
    }

    static let samplePatch = """
    diff --git a/modules/docdb/main.tf b/modules/docdb/main.tf
    new file mode 100644
    --- /dev/null
    +++ b/modules/docdb/main.tf
    @@ -0,0 +1,6 @@
    +resource "aws_docdb_cluster" "this" {
    +  cluster_identifier = var.name
    +  engine             = "docdb"
    +  master_username    = var.username
    +  storage_encrypted  = true
    +}
    diff --git a/envs/dev/main.tf b/envs/dev/main.tf
    --- a/envs/dev/main.tf
    +++ b/envs/dev/main.tf
    @@ -10,7 +10,7 @@ locals {
       region = "eu-west-1"
     }

    -module "mongo" {
    -  source = "../../modules/mongo"
    +module "docdb" {
    +  source = "../../modules/docdb"
     }
    """.split(separator: "\n", omittingEmptySubsequences: false).map { $0.hasPrefix("    ") ? String($0.dropFirst(4)) : String($0) }.joined(separator: "\n")
}
