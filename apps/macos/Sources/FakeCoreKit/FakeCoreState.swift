import Foundation
import SwitchyardKit

/// In-memory Core: sample data plus enough behaviour (state transitions, events)
/// for every screen to be exercised.
public final class FakeCoreState: @unchecked Sendable {

    let lock = NSLock()
    public var emit: (@Sendable (Event) -> Void)?
    public private(set) var sessions: [Session]
    public private(set) var inbox: [SourceItem]
    public private(set) var dismissManyRequests: [[String]] = []
    /// When set, `inbox.dismiss_many` fails with this message.
    public var dismissManyFailure: String?
    /// False: like a Core up to 0.1.8, which has neither `inbox.open` nor `inbox.digest`.
    public var openSupported = true
    /// When set for an item, `inbox.open` answers the stored item with this `detail_error`.
    public var openProblems: [String: String] = [:]
    public var templatesSupported = true
    public internal(set) var templates: [AgentTemplate] = FakeCoreState.firstTemplates
    /// False: like a Core up to 0.1.9, which says nothing about what can be changed.
    public var actionsSupported = true
    /// Every `inbox.act` that was made.
    public internal(set) var actRequests: [FakeAct] = []
    /// What the next changes answer as `detail_error`: made, but not read back.
    public var actDetailError: String?
    /// How long the fake takes to write a comment.
    public var draftDelay: Duration = .zero
    /// How long the fake summary of a conversation takes.
    public var digestDelay: Duration = .milliseconds(300)
    public private(set) var credentials: [CredentialBinding]
    public private(set) var savedSecrets: [String?] = []
    public var credentialFailure: String?
    public private(set) var hosts: [AgentHost]
    public private(set) var repos: [RepoConfig]
    public internal(set) var settings: CoreSettings
    private var counter = 100
    /// The server each Yumdrake token was given for, as Core ties them.
    var tokenServers: [String: String] = [:]
    public var connectorsEnabled = true
    public var aws = FakeAws()
    public var calendar = FakeCalendar()
    public var boards = FakeBoards()
    public var connectEnabled = true
    public var silentConnectors = false
    public var savedSettingsKeys: [[String]] = []
    var nextList: (delay: Duration, answer: JSONValue)?
    var staleList: JSONValue?
    public var extensionsEnabled = true
    /// false: `sessions.remove` answers "method not found", as an older Core does.
    public var removeEnabled = true
    /// false: `sessions.answer` answers "method not found", as an older Core does.
    public var answersEnabled = true
    public internal(set) var answers: [FakeAnswer] = []
    public var answerFailure: RPCFailure?
    /// The agent does not come back to its prompt by itself after being told no.
    public var holdsPrompt = false
    /// The hook that was to take an answer is gone before it got it: the question stays, under the same id.
    public var answersNotHandedOut = false
    var queuedQuestions: [String: [Question]] = [:]
    /// Agents whose answers Core cannot deliver.
    var failingAnswers: Set<String> = []
    /// false: `sessions.workers` answers "method not found", as an older Core does.
    public var workersEnabled = true
    /// `pulls.*`, offered when its `enabled` is set.
    public let pulls = FakePulls()
    /// `sessions.progress`, offered when set.
    public var progressEnabled = false
    public var lists: [String: SessionProgress] = [:]
    /// `inbox.ready`, offered when set; `checks` is what it answers.
    public var readyEnabled = false
    public var checks: [String: TicketCheck] = [:]
    /// `teach.*`, offered when set.
    public var teachEnabled = false
    public var teach: [String: TeachList] = [:]
    /// The line of every `teach.add`.
    public private(set) var teachAdds: [String] = []
    /// `sessions.attach` and `attachments` of `sessions.create`, offered when set.
    public var attachmentsEnabled = false
    /// The files of every `sessions.create`.
    public private(set) var createdAttachments: [[String]] = []
    /// The bundles of every `sessions.create`.
    public private(set) var createdBundles: [[String]] = []
    /// Circles and `sessions.tell`, offered when set.
    public var circlesEnabled = false {
        didSet { if circlesEnabled { settings.noticeCircles = true } }
    }
    public var circleTries: [String: [CircleTry]] = [:]
    /// `collisions.*`, offered when set.
    public var collisionsEnabled = false
    public var collisionCards: [Collision] = []
    public var collisionNotes: [String] = []
    public var collisionDiffs: [String: CollisionDiff] = [:]
    /// `copies.*`, offered when set.
    public var copiesEnabled = false
    /// False: a Core without the desktop's search.
    public var launcherEnabled = true
    var instruments = FakeInstruments()
    public let reach = FakeReach()
    public let servers = FakeServers()
    public let routines = FakeRoutines()
    public var copies = Copies([])
    /// The params of the calls that change something, as "free a,b", "restore a", "build_names project a,b".
    public var copyCalls: [String] = []
    /// For pictures: `copies.stop` ends the job with one copy removed and one kept.
    public var copiesStopFinishes = false
    /// `copies.restore` is refused with this.
    public var restoreRefusal: String?
    /// `plan.*`, offered when set.
    public var planEnabled = false {
        didSet { if planEnabled { settings.planReports = true } }
    }
    public var plan = Plan()
    /// Whether each `plan.get` asked Core to look; true when it was left out.
    public internal(set) var planLooks: [Bool] = []
    /// The `plan.edit` calls, as their parameters.
    public var planEdits: [JSONValue] = []
    public var planSeenCount = 0
    /// `limits.get`, offered when set.
    public var limitsEnabled = false {
        didSet { if limitsEnabled { settings.continueAfterLimit = false; settings.suggestAgentByLimits = false; settings.limitNotices = true } }
    }
    public var limits = Limits()
    /// The answers to `terminal_type`, as "type_id typed" or "type_id reason".
    public var typedAnswers: [String] = []
    /// `sessions.switch_*`, `sessions.conversation` and `sessions.on_limit`, offered when set.
    /// With the switch, Settings has its limit default, as a Core with `engine_switch` has it.
    public var switchEnabled = false {
        didSet { if switchEnabled { settings.onLimit = settings.onLimit ?? OnLimit.shipped } }
    }
    /// What `sessions.switch_options` answers; nil: every engine, available, with a tab where the agent has one.
    public var switchOptionsOverride: [SwitchOption]?
    /// The gaps of a session's conversations: `sessions.switch_engine` is refused for them unless `accept_gaps` was sent.
    public var switchGaps: [String: [String]] = [:]
    /// The messages of each conversation by its "AGENT:ID" key, for `sessions.conversation`.
    public var conversationMessages: [String: [ConversationMessage]] = [:]
    /// The most messages one page holds, as a Runner cuts a page that is too long: the end is kept.
    public var conversationPageCap: Int?
    /// The parameters of every `sessions.switch_engine` call, refused or not.
    public internal(set) var switchRequests: [JSONValue] = []
    /// `search.*`, offered when its `enabled` is set.
    public let search = FakeSearch()
    /// false: pins and project colours answer "method not found", as an older Core does.
    public var projectsEnabled = true
    private var projectColors: [String: ProjectColor] = [:]
    /// The times of the made-up workers count from here, so that an answer asked again is the same.
    private let workersEpoch = Date()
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
    func addSession(_ session: Session) {
        lock.withLock { if !sessions.contains(where: { $0.id == session.id }) { sessions.append(session) } }
        emit?(.sessionChanged(session))
    }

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
            for i in sessions.indices where [.running, .preparing].contains(sessions[i].state) { sessions[i].state = .waitingOnMe }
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
    /// nil: the setting is absent, as in an older Core.
    public func setYumdrakeEveryoneSetting(_ value: Bool?) { lock.withLock { settings.yumdrakeEveryone = value } }
    /// `settings.save` refuses a change of `yumdrake_everyone` with this message.
    public var everyoneRefusal: String?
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
    /// The table `agents.kinds` answers; `kindsEnabled` false is a Core without `agent_opencode`.
    public var kindsEnabled = true
    public var kinds: [AgentKindInfo] = (try? FakeKinds.threeKinds.rows) ?? []
    /// What the owner's shell finds. Remove an entry to picture the "missing" case.
    public var installedPrograms: [AgentKind: String] = [.claude: "/Users/me/.local/bin/claude", .codex: "/opt/homebrew/bin/codex", .openCode: "/opt/homebrew/bin/opencode"]
    /// Paths that are executable files; `settings.save` refuses any other new path.
    public var executableFiles: Set<String> = ["/Users/me/.local/bin/claude", "/opt/homebrew/bin/codex", "/opt/homebrew/bin/opencode",
                                               "/usr/local/bin/claude", "/usr/local/bin/codex"]
    /// Core's words for a `hosts.check` that fails (a host that is not connected, say). Nil: the check answers.
    public var hostCheckFailure: String?

    private func expanded(_ path: String) -> String { path.hasPrefix("~/") ? "/Users/me/" + path.dropFirst(2) : path }

    private func checkProgramPath(_ agent: AgentKind, _ path: String, was old: String) throws {
        guard !path.isEmpty, path != old else { return }
        let full = expanded(path)
        guard full.hasPrefix("/") else { throw RPCFailure(-32602, "\(agent.rawValue)_path: \(path) is not a full path. Use a path that starts with / or ~/.") }
        guard executableFiles.contains(full) else { throw RPCFailure(-32602, "\(agent.rawValue)_path: \(path) is not an executable file.") }
    }

    func programs() -> [AgentProgram] {
        lock.withLock {
            (kindsEnabled ? [AgentKind.claude, AgentKind.codex, AgentKind.openCode] : [AgentKind.claude, AgentKind.codex]).map { agent in
                let set = agent == .claude ? settings.claudePath : agent == .codex ? settings.codexPath : settings.opencodePath ?? ""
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
        notes: "## What's new\n\n- Switchyard can now **update itself** from the app.\n- Faster startup.\n- Fixes for [reconnecting](https://example.com/untrusted) after a restart.\n\n## Fixes\n\n- The terminal no longer loses its place after a reconnect.\n- Plans open on the right tab.",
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
    public internal(set) var connectors: [ConnectorStatus] = [
        FakeCoreState.entry("jira", .connected), FakeCoreState.entry("github", .notSet),
        FakeCoreState.entry("slack", .notSet), FakeCoreState.entry("onepassword", .notSet),
        FakeCoreState.entry("yumdrake", .notSet), FakeCoreState.entry("yumdrake_agents", .notSet),
    ]

    public init(sessions: [Session], inbox: [SourceItem],
                credentials: [CredentialBinding], hosts: [AgentHost], repos: [RepoConfig], settings: CoreSettings) {
        self.sessions = sessions; self.inbox = inbox
        self.credentials = credentials; self.hosts = hosts; self.repos = repos; self.settings = settings
    }

    public static func empty() -> FakeCoreState {
        let state = FakeCoreState(sessions: [], inbox: [], credentials: [],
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

    // MARK: RPC

    func handle(method: String, params: JSONValue) throws -> JSONValue {
        func str(_ k: String) throws -> String {
            guard let v = params[k]?.stringValue else { throw RPCFailure(-32602, "missing \(k)") }
            return v
        }
        func enc<T: Encodable>(_ v: T) throws -> JSONValue { try JSONValue(encoding: v) }
        func dec<T: Decodable>(_ k: String, _ t: T.Type) throws -> T {
            guard let v = params[k] else { throw RPCFailure(-32602, "missing \(k)") }
            return try CoreJSON.decoder.decode(T.self, from: try CoreJSON.encoder.encode(v))
        }

        switch method {
        case _ where method.hasPrefix("pulls."):
            guard pulls.enabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            let id = try str("id")
            if method == "pulls.set_url" {
                let url = params["url"]?.stringValue
                if let url, !url.hasPrefix("https://github.com/") || !url.contains("/pull/") { throw RPCFailure(-32602, "not the address of a GitHub pull request") }
                _ = try mutate(id) { $0.prUrl = url }
            }
            return try pulls.handle(method: method, id: id, params: params) { [weak self] view in self?.emit?(.pullRequestChanged(view)) }
        case _ where method.hasPrefix("search."):
            guard search.enabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            return try search.handle(method: method, params: params) { [weak self] conversation, folder in
                let session = Session(id: "found-\(conversation.key)", name: conversation.title, agent: conversation.agent,
                                      workspaceKind: .folder, path: folder)
                self?.lock.withLock { self?.sessions.append(session) }
                self?.emit?(.sessionChanged(session))
                return session
            }
        case "system.ping":
            var capabilities: [JSONValue] = lock.withLock { directTerminalEnabled } ? [.string(Capabilities.directTerminal)] : []
            if pulls.enabled { capabilities.append(.string(Capabilities.pulls)) }
            if search.enabled { capabilities.append(.string(Capabilities.search)) }
            if copiesEnabled { capabilities.append(.string(Capabilities.copies)) }
            if launcherEnabled { capabilities.append(.string(Capabilities.launcher)) }
            capabilities += lock.withLock { instruments.offered.sorted() }.map(JSONValue.string)
            if limitsEnabled { capabilities.append(.string(Capabilities.limits)) }
            if switchEnabled { capabilities.append(.string(Capabilities.engineSwitch)) }
            if planEnabled { capabilities.append(.string(Capabilities.plan)) }
            capabilities += reach.lock.withLock { reach.offered.sorted() }.map(JSONValue.string)
            if servers.lock.withLock({ servers.offered }) { capabilities.append(.string(Capabilities.servers)) }
            if servers.lock.withLock({ servers.savedOffered }) { capabilities.append(.string(Capabilities.savedServers)) }
            if routines.offered { capabilities.append(.string(Capabilities.routines)) }
            if collisionsEnabled { capabilities.append(.string(Capabilities.collisions)) }
            if circlesEnabled { capabilities.append(.string(Capabilities.circles)) }
            if attachmentsEnabled { capabilities.append(.string(Capabilities.attachments)) }
            if teachEnabled { capabilities.append(.string(Capabilities.teach)) }
            if readyEnabled { capabilities.append(.string(Capabilities.ticketCheck)) }
            if progressEnabled { capabilities.append(.string(Capabilities.progress)) }
            if lock.withLock({ aws.offered }) { capabilities.append(.string(Capabilities.awsInbox)) }
        // Calendar and held notifications
            capabilities += lock.withLock { calendar.capabilities }.map(JSONValue.string)
            if lock.withLock({ boards.offered }) { capabilities.append(.string(Capabilities.jiraBoards)) }
            if lock.withLock({ boards.offered && boards.moves }) { capabilities.append(.string(Capabilities.boardMoves)) }
            return capabilities.isEmpty ? ["version": "0.1.0-fake"] : ["version": "0.1.0-fake", "capabilities": .array(capabilities)]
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
        case "sessions.answer":
            guard answersEnabled else { throw RPCFailure(-32601, "unknown method sessions.answer") }
            return try answer(try str("id"), params: params)
        case "sessions.pin":
            guard projectsEnabled else { throw RPCFailure(-32601, "unknown method sessions.pin") }
            guard case .bool(let pinned)? = params["pinned"] else { throw RPCFailure(-32602, "missing pinned") }
            return try enc(try mutate(try str("id")) { $0.pinned = pinned })
        case "projects.list", "projects.set_color":
            guard projectsEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            if method == "projects.set_color" {
                let path = try str("path")
                let color = try params["color"]?.stringValue.map { word in
                    guard let color = ProjectColor(rawValue: word) else { throw RPCFailure(-32602, "no such colour") }
                    return color
                }
                lock.withLock { projectColors[path] = color }
                emit?(.projectsChanged)
            }
            return try enc(lock.withLock { projectColors.map { Project(path: $0.key, color: $0.value) } })
        case "teach.list", "teach.look", "teach.add", "teach.refuse":
            guard teachEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            let project = try str("project")
            var view = lock.withLock { teach[project] ?? TeachList(project: project) }
            if method == "teach.look" { view.state = .looking; return try enc(view) }
            if method != "teach.list" {
                let id = try str("id")
                guard let i = view.entries.firstIndex(where: { $0.id == id }) else { throw RPCFailure(CoreError.notFoundCode, "no such entry") }
                if method == "teach.add" {
                    view.entries[i].line = params["line"]?.stringValue ?? view.entries[i].line
                    view.entries[i].state = .branch
                    view.entries[i].branch = "switchyard/agents-know"
                    let line = view.entries[i].line
                    lock.withLock { teachAdds.append(line) }
                } else {
                    view.entries[i].state = params["undo"] == .bool(true) ? .open : .refused
                }
                lock.withLock { teach[project] = view }
                emit?(.teachChanged(project: project, open: view.entries.filter { $0.state == .open }.count))
            }
            return try enc(view)
        case "inbox.ready":
            guard readyEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            let id = try str("id")
            return try enc(lock.withLock { checks[id] ?? TicketCheck(itemId: id, state: .working) })
        case "sessions.progress":
            guard progressEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            let id = try str("id")
            return try enc(lock.withLock { lists[id] ?? SessionProgress() })
        case "sessions.list": return try enc(lock.withLock { sessions })
        case "sessions.get": return try enc(try find(try str("id")))
        case "sessions.create":
            var files: [String] = []
            if case .array(let list)? = params["attachments"] { files = list.compactMap(\.stringValue) }
            var bundles: [String] = []
            if case .array(let list)? = params["bundles"] { bundles = list.compactMap(\.stringValue) }
            lock.withLock { createdAttachments.append(files); createdBundles.append(bundles) }
            return try create(try dec("workspace", WorkspaceRequest.self), params: params)
        case let m where Self.instrumentMethods.contains(m):
            return try handleInstrument(method: method, params: params)
        case "copies.list", "copies.free", "copies.stop", "copies.restore", "copies.build_names":
            return try handleCopies(method: method, params: params)
        case "sessions.tell", "sessions.circles", "sessions.circles_quiet", "collisions.list", "collisions.notes", "collisions.diff", "collisions.quiet", "limits.get", "terminals.typed":
            return try handleWatch(method: method, params: params)
        case "sessions.switch_options", "sessions.switch_engine", "sessions.switch_cancel", "sessions.conversation", "sessions.on_limit":
            return try handleSwitch(method: method, params: params)
        case "plan.get", "plan.seen", "plan.edit", "plan.ask":
            return try handlePlan(method: method, params: params)
        case "sessions.attach":
            guard attachmentsEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            guard case .array(let list)? = params["paths"] else { throw RPCFailure(-32602, "missing paths") }
            let names = list.compactMap(\.stringValue).map { ($0 as NSString).lastPathComponent }
            return .object([
                "files": .array(names.map { .object(["name": .string($0), "path": .string("/agent/\($0)"), "bytes": 8, "kind": "text"]) }),
                "type": .array([.object(["paste": .string(names.map { "'/agent/\($0)'" }.joined(separator: " "))])]),
            ])
        case "sessions.retry":
            lock.withLock { lastRetryParams = { if case .object(let o) = params { return o }; return [:] }() }
            return try enc(try mutate(try str("id")) { $0.failureReason = nil; $0.state = .running })
        case "sessions.finish":
            let id = try str("id")
            let s = try mutate(id) { $0.pinned = false; $0.state = $0.workspaceKind == .scratch ? .done : .review; if $0.state == .review { $0.prUrl = "https://github.com/acme/infra/pull/999" } }
            return try enc(FinishResult(session: s, warnings: s.workspaceKind == .scratch ? [] : ["Comment-back skipped: no source linked."]))
        case "sessions.graduate":
            let dest = params["destination"]?.stringValue ?? "~/IdeaProjects/graduated"
            return try enc(try mutate(try str("id")) { $0.workspaceKind = .worktree; $0.graduatedTo = dest; $0.path = dest; $0.repoPath = dest; $0.branch = "main" })
        case "sessions.discard":
            let id = try str("id")
            let s = try find(id)
            guard s.workspaceKind == .scratch else { throw RPCFailure(CoreError.conflictCode, "only scratch agents can be discarded") }
            // Like Core: the agent ends and stays on the list as done until it is removed.
            _ = try mutate(id) { $0.pinned = false; $0.state = .done; $0.waitingReason = nil; $0.endedAt = Date() }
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
        case "sessions.brief":
            let s = try find(try str("id"))
            return s.sourceItemId == nil ? ["markdown": nil] : ["markdown": .string("# Task brief\n\nSource: \(s.sourceItemId ?? "")\n\n## Acceptance criteria\n\n- Dev workloads read from DocumentDB\n- No change to prod\n- Rollback documented\n\n## Related\n\n- `DO-4590` network peering")]
        case "sessions.diff":
            // Like the real Core: a scratch folder diffs against git's empty tree, a repo against its base branch.
            let scratch = (try? find(try str("id")))?.workspaceKind == .scratch
            return ["base": scratch ? "4b825dc642cb6eb9a060e54bf8d69288fbee4904" : "main", "patch": .string(Self.samplePatch)]
        case "sessions.workers", "sessions.worker":
            guard workersEnabled else { throw RPCFailure(-32601, "unknown method \(method)") }
            let s = try find(try str("id"))
            let answer = WorkersSampleData.answer(session: s.id, state: s.state, started: s.createdAt, now: workersEpoch)
            if method == "sessions.workers" { return try enc(answer) }
            let wanted = try str("worker")
            // Like Core: a worker that is not there has no task and no steps.
            guard let worker = answer.workers.first(where: { $0.id == wanted }) else { return try enc(WorkerDetail(task: nil, steps: [])) }
            return try enc(WorkersSampleData.detail(worker: worker, now: workersEpoch))
        case "sessions.rules":
            let s = try find(try str("id"))
            return try enc([
                RuleFile(scope: .global, path: "~/.claude/CLAUDE.md", agent: .claude, content: "# Global rules\n\n- Conventional commits\n- Never print secrets"),
                RuleFile(scope: .global, path: "~/.codex/AGENTS.md", agent: .codex, content: "# Global rules\n\n- Conventional commits"),
                RuleFile(scope: .repo, path: "\(s.repoPath ?? s.path)/CLAUDE.md", agent: .claude, content: "# Repo rules\n\nTerraform plan and apply run in TerraDuckTel."),
                RuleFile(scope: .repo, path: "\(s.repoPath ?? s.path)/AGENTS.md", agent: .codex, content: "# Repo rules\n\nTerraform plan runs remotely."),
            ])
        case "workspace.suggest":
            guard suggestEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try enc(try suggestion(params))
        case "templates.list", "templates.save", "templates.delete", "templates.sort", "templates.from_session":
            return try handleTemplates(method: method, params: params)
        case "inbox.act", "inbox.people", "inbox.draft_comment":
            return try handleActions(method: method, params: params)
        case "inbox.list":
            var includeDismissed = false
            if case .bool(true)? = params["include_dismissed"] { includeDismissed = true }
            return try enc(lock.withLock { inbox }.filter { includeDismissed || !$0.dismissed }.map(listed))
        case "inbox.open":
            guard openSupported else { throw RPCFailure(-32601, "method not found: \(method)") }
            let id = try str("id")
            var opened = try mutateItem(id) { $0.seen = true; $0.changes = [] }
            if !actionsSupported { opened.detail?.actions = [] }
            var item = try enc(opened)
            if let problem = openProblems[id], case .object(var fields) = item {
                fields["detail_error"] = .string(problem)
                item = .object(fields)
            }
            return item
        case "inbox.digest": return try enc(try summarizeAgain(try str("id")))
        case "inbox.refresh": return ["errors": []]
        case "inbox.mark_seen": return try enc(listed(try mutateItem(try str("id")) { $0.seen = true; $0.changes = [] }))
        case "inbox.dismiss": return try enc(listed(try mutateItem(try str("id")) { $0.dismissed = true }))
        case "inbox.dismiss_many":
            guard case .array(let values)? = params["ids"] else { throw RPCFailure(-32602, "ids is required") }
            return ["dismissed": .number(Double(try dismissMany(values.compactMap(\.stringValue))))]
        case "settings.get": return try enc(lock.withLock { settings })
        case "settings.save":
            // Like Core: a key the request does not have keeps its stored value. Up to 0.1.2, the object is stored whole.
            guard case .object(let sent)? = params["settings"] else { throw RPCFailure(-32602, "missing settings") }
            let old = lock.withLock { settings }
            guard case .object(let stored) = try enc(old) else { throw RPCFailure(-32603, "settings") }
            let merged = JSONValue.object(connectEnabled ? stored.merging(sent) { $1 } : sent)
            let s = try CoreJSON.decoder.decode(CoreSettings.self, from: try CoreJSON.encoder.encode(merged))
            if let amount = s.aws?.costMinUsd, amount < 0 { throw RPCFailure(-32602, "cost_min_usd must be 0 or more") }
            if let everyoneRefusal, sent["yumdrake_everyone"] != nil { throw RPCFailure(-32602, everyoneRefusal) }
            try checkProgramPath(.claude, s.claudePath, was: old.claudePath)
            try checkProgramPath(.codex, s.codexPath, was: old.codexPath)
            try checkProgramPath(.openCode, s.opencodePath ?? "", was: old.opencodePath ?? "")
            lock.withLock { settings = s; savedSettingsKeys.append(Array(sent.keys)) }
            return try enc(s)
        case "agents.kinds":
            guard kindsEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try enc(["kinds": kinds])
        case "hosts.check":
            if let hostCheckFailure { throw RPCFailure(-32005, hostCheckFailure) }
            let json = #"{"host": "local", "connected": true, "clis": [{"agent": "claude", "found": true, "path": "/usr/local/bin/claude", "version": "2.1.0", "logged_in": true}, {"agent": "codex", "found": true, "path": "/usr/local/bin/codex", "version": "0.9.0"}, {"agent": "opencode", "found": true, "path": "/opt/homebrew/bin/opencode", "version": "2.6.7", "providers": ["anthropic", "openrouter"]}]}"#
            return try CoreJSON.decoder.decode(JSONValue.self, from: Data(json.utf8))
        case "agents.programs":
            guard programsEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try enc(programs())
        case "credentials.list": return try enc(lock.withLock { credentials })
        case "credentials.save":
            let b = try dec("binding", CredentialBinding.self)
            if let credentialFailure { throw RPCFailure(CoreError.conflictCode, credentialFailure) }
            lock.withLock { savedSecrets.append(params["secret"]?.stringValue) }
            lock.withLock { if let i = credentials.firstIndex(where: { $0.name == b.name }) { credentials[i] = b } else { credentials.append(b) } }
            return try enc(b)
        case "credentials.delete":
            let n = try str("name")
            lock.withLock { credentials.removeAll { $0.name == n } }
            return [:]
        case "hosts.list": return try enc(lock.withLock { hosts })
        case "hosts.add":
            let name = try str("name")
            var h = try lock.withLock { hosts.first { $0.name == name } }
                ?? AgentHost(name: name, sshTarget: try str("ssh_target"), daemonVersion: nil, status: .connecting, claudePath: "", codexPath: "")
            if let path = try? str("claude_path") { h.claudePath = path }
            if let path = try? str("codex_path") { h.codexPath = path }
            if let path = try? str("opencode_path") { h.opencodePath = path }
            lock.withLock { if let i = hosts.firstIndex(where: { $0.name == name }) { hosts[i] = h } else { hosts.append(h) } }
            emit?(.hostChanged(h))
            return try enc(h)
        case "hosts.remove":
            let n = try str("name")
            lock.withLock { hosts.removeAll { $0.name == n } }
            return [:]
        case "aws.profiles": return try handleAwsProfiles()
        case let m where m.hasPrefix("boards."): return try handleBoards(method: m, params: params)
        // Calendar and held notifications
        case let m where m.hasPrefix("calendar.") || m.hasPrefix("hold."): return try handleCalendar(method: m, params: params)
        case "connectors.list", "connectors.set_token", "connectors.connect", "connectors.check", "connectors.disconnect", "connectors.test_query":
            return try handleConnectors(method: method, params: params)
        case "extensions.list", "extensions.get", "extensions.set_enabled", "extensions.available", "extensions.install",
             "extensions.update", "extensions.remove", "marketplaces.list", "marketplaces.add", "marketplaces.remove":
            guard extensionsEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try handleExtensions(method: method, params: params)
        case "usage.history", "machine.status", "tool_files.list", "tool_files.read", "tool_files.save":
            guard insightEnabled else { throw RPCFailure(-32601, "method not found: \(method)") }
            return try handleInsight(method: method, params: params)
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
        case let m where ["timeline.", "tunnels.", "logs."].contains(where: m.hasPrefix):
            return try reach.handle(m, params)
        case let m where m.hasPrefix("saved_servers."):
            return try servers.handleSaved(m, params)
        case let m where m.hasPrefix("routines."):
            return try routines.handle(m, params)
        case let m where m.hasPrefix("servers."):
            return try servers.handle(m, params, session: try find(try str("session_id")))
        default: throw RPCFailure(-32601, "method not found: \(method)")
        }
    }

    private func handleExtensions(method: String, params: JSONValue) throws -> JSONValue {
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
            var on = false
            if case .bool(let b)? = params["enabled"] { on = b }
            let id = try str("id")
            guard lock.withLock({ extensions.first { $0.id == id }?.canToggle }) == true else { throw RPCFailure(CoreError.conflictCode, "this cannot be switched on or off") }
            return try JSONValue(encoding: try mutate(id) { $0.enabled = on })
        case "extensions.update":
            return try JSONValue(encoding: try mutate(try str("id")) { $0.version = ($0.version ?? "0.0.0") + "+1" })
        case "extensions.remove":
            let id = try str("id")
            guard lock.withLock({ extensions.first { $0.id == id }?.canRemove }) == true else { throw RPCFailure(CoreError.conflictCode, "this cannot be removed") }
            lock.withLock { extensions.removeAll { $0.id == id || $0.pluginId == id } }
            emit?(.extensionsChanged)
            return [:]
        case "extensions.available":
            let a = agent(); let q = params["query"]?.stringValue?.lowercased()
            let installedNames = Set(lock.withLock { extensions }.map(\.name))
            return try JSONValue(encoding: lock.withLock { availablePlugins }.filter { (a == nil || $0.agent == a) && (q == nil || $0.name.lowercased().contains(q!) || $0.description.lowercased().contains(q!)) }
                .map { var p = $0; p.installed = installedNames.contains(p.name); return p })
        case "extensions.install":
            let name = try str("name"); let mp = try str("marketplace")
            guard let a = agent(), lock.withLock({ availablePlugins.contains { $0.name == name && $0.marketplace == mp } }) else { throw RPCFailure(CoreError.notFoundCode, "no such plugin") }
            let e = Extension(id: "\(a.rawValue)-plugin-\(name)", kind: .plugin, agent: a, scope: .user, name: name, description: "Installed from \(mp)",
                              version: "1.0.0", source: mp, path: "~/.\(a.rawValue)/plugins/\(name)", runsCode: ["hooks"])
            lock.withLock { extensions.append(e) }
            emit?(.extensionsChanged)
            return try JSONValue(encoding: e)
        case "marketplaces.list": return try JSONValue(encoding: lock.withLock { marketplaces })
        case "marketplaces.add":
            let src = try str("source")
            let m = Marketplace(agent: agent() ?? .claude, name: (src as NSString).lastPathComponent, source: src)
            lock.withLock { marketplaces.append(m) }
            emit?(.extensionsChanged)
            return try JSONValue(encoding: m)
        default: // marketplaces.remove
            let name = try str("name"); let a = agent()
            lock.withLock { marketplaces.removeAll { $0.name == name && $0.agent == a } }
            emit?(.extensionsChanged)
            return [:]
        }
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

    func find(_ id: String) throws -> Session {
        guard let s = lock.withLock({ sessions.first { $0.id == id } }) else { throw RPCFailure(CoreError.notFoundCode, "no such agent") }
        return s
    }

    @discardableResult
    func mutate(_ id: String, _ change: (inout Session) -> Void) throws -> Session {
        let updated: Session = try lock.withLock {
            guard let i = sessions.firstIndex(where: { $0.id == id }) else { throw RPCFailure(CoreError.notFoundCode, "no such agent") }
            change(&sessions[i])
            return sessions[i]
        }
        emit?(.sessionChanged(updated))
        return updated
    }

    /// An agent starts waiting, with the notice Core sends then.
    public func startWaiting(_ id: String, asking text: String) {
        guard let session = try? mutate(id, { $0.state = .waitingOnMe; $0.waitingReason = .question }) else { return }
        emit?(.notice(kind: .waitingOnYou, title: session.name, body: text, sessionId: id))
    }

    /// A change at the source, as a poll would bring it.
    public func editInboxItem(_ id: String, _ change: (inout SourceItem) -> Void) {
        _ = try? mutateItem(id, change)
    }

    public func addInboxItem(_ item: SourceItem) {
        let unseen: UInt32 = lock.withLock {
            inbox.append(item)
            return UInt32(inbox.filter { !$0.seen && !$0.dismissed }.count)
        }
        emit?(.inboxChanged(unseen: unseen))
    }

    private func dismissMany(_ ids: [String]) throws -> Int {
        let (count, unseen): (Int, UInt32) = try lock.withLock {
            dismissManyRequests.append(ids)
            if let dismissManyFailure { throw RPCFailure(CoreError.conflictCode, dismissManyFailure) }
            var count = 0
            for i in inbox.indices where ids.contains(inbox[i].id) && !inbox[i].dismissed { inbox[i].dismissed = true; count += 1 }
            return (count, UInt32(inbox.filter { !$0.seen && !$0.dismissed }.count))
        }
        if !ids.isEmpty { emit?(.inboxChanged(unseen: unseen)) }
        return count
    }

    /// The short form of an item: of its layout only what a row shows. A Core that cannot open sends none.
    private func listed(_ item: SourceItem) -> SourceItem {
        var short = item
        short.detail = openSupported ? item.detail.map { ItemDetail(typeLabel: $0.typeLabel, chips: $0.chips, digest: $0.digest) } : nil
        return short
    }

    private func summarizeAgain(_ id: String) throws -> SourceItem {
        guard openSupported else { throw RPCFailure(-32601, "method not found: inbox.digest") }
        guard lock.withLock({ inbox.first { $0.id == id }?.source == .slack }) else { throw RPCFailure(-32602, "only a Slack item is summarized") }
        let working = try mutateItem(id) { $0.detail?.digest = Digest(.working) }
        let delay = digestDelay
        Task { [weak self] in
            try? await Task.sleep(for: delay)
            let done = InboxSamples.slack(.ready, now: Date())
            _ = try? self?.mutateItem(id) { $0.title = done.title; $0.body = done.body; $0.detail = done.detail }
        }
        return working
    }

    func mutateItem(_ id: String, _ change: (inout SourceItem) -> Void) throws -> SourceItem {
        let (item, unseen): (SourceItem, UInt32) = try lock.withLock {
            guard let i = inbox.firstIndex(where: { $0.id == id }) else { throw RPCFailure(CoreError.notFoundCode, "no such item") }
            change(&inbox[i])
            return (inbox[i], UInt32(inbox.filter { !$0.seen && !$0.dismissed }.count))
        }
        emit?(.inboxChanged(unseen: unseen))
        return item
    }

    // MARK: workspace.suggest, scripted by item or by words in the text

    static let infraRepo = RepoCandidate(path: "/Users/me/IdeaProjects/infra", name: "infra")
    static let ciToolsRepo = RepoCandidate(path: "/Users/me/IdeaProjects/ci-tools", name: "ci-tools")
    static let vendorRepo = RepoCandidate(path: "/Users/me/IdeaProjects/vendor", name: "vendor")

    /// How long Core takes over this question (to see "Finding the right repository…"); nil is no wait.
    func extraDelay(method: String, params: JSONValue) -> Duration? {
        if method == "connectors.list", let late = lock.withLock({ () -> (delay: Duration, answer: JSONValue)? in
            defer { nextList = nil }
            if let nextList { staleList = nextList.answer }
            return nextList
        }) { return late.delay }
        // A check that takes long enough to be seen.
        if method == "connectors.connect", params["token"]?.stringValue?.contains("slow") == true { return .seconds(20) }
        if method == "inbox.draft_comment" { return lock.withLock { draftDelay } }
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
                              repoPath: repo, branch: branch, baseBranch: repo == nil ? nil : "main", state: .preparing,
                              remoteControl: remote)
        lock.withLock { sessions.append(session) }
        emit?(.sessionChanged(session))
        let sid = id
        Task.detached { [weak self] in
            try? await Task.sleep(for: .seconds(1))
            _ = try? self?.mutate(sid) { $0.state = .running }
        }
        return try JSONValue(encoding: session)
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
