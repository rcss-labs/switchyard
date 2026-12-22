import Foundation
import Observation

public protocol AdminAuthenticating: Sendable {
    /// Local re-authentication (Touch ID). Throws `CoreError.cancelledByUser` when declined.
    func authenticate(reason: String) async throws
}

public protocol Notifying: Sendable {
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?)
    /// `allowsOnce` is false for an approval that can only be allowed for the whole folder: its notification has no "Allow once".
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, allowsOnce: Bool)
}

public extension Notifying {
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, allowsOnce: Bool) {
        post(kind: kind, title: title, body: body, sessionId: sessionId)
    }
}

public enum AgentGroup: String, CaseIterable, Sendable, Identifiable {
    case waitingOnMe, running, review, done, failed
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .waitingOnMe: return "Waiting on me"
        case .running: return "Running"
        case .review: return "Review"
        case .done: return "Done"
        case .failed: return "Failed"
        }
    }
    public init(_ state: SessionState) {
        switch state {
        case .waitingOnMe: self = .waitingOnMe
        case .preparing, .planning, .running: self = .running
        case .review: self = .review
        case .done: self = .done
        case .failed: self = .failed
        }
    }
}

public enum Route: Hashable, Sendable {
    case inbox
    case agent(String)
    case usage
    case machine
    case extensions
    case hosts
    case settings

    public var saved: String {
        switch self {
        case .inbox: return "inbox"
        case .agent(let id): return "agent:\(id)"
        case .usage: return "usage"
        case .machine: return "machine"
        case .extensions: return "extensions"
        case .hosts: return "hosts"
        case .settings: return "settings"
        }
    }
    public init(saved: String) {
        if saved.hasPrefix("agent:") { self = .agent(String(saved.dropFirst(6))) }
        else { self = [Route.usage, .machine, .extensions, .hosts, .settings].first { $0.saved == saved } ?? .inbox }
    }
}

/// The two lists on the Skills & Plugins screen.
public enum ToolsSection: String, CaseIterable, Identifiable, Sendable {
    case skills = "Skills & Plugins", files = "Global files"
    public var id: String { rawValue }
}

public enum AgentTab: String, CaseIterable, Identifiable, Sendable {
    case terminal, brief, plan, diff, approvals, rules, info
    public var id: String { rawValue }
    public var title: String { rawValue.capitalized }
}

public struct Toast: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public var message: String
    public var isError: Bool
}

/// Lets whoever answers first win a race.
final class OnceFlag: @unchecked Sendable {
    private let lock = NSLock()
    private var taken = false
    func take() -> Bool { lock.withLock { defer { taken = true }; return !taken } }
}

/// Everything the UI shows, kept in sync with Core: initial load after every (re)connect,
/// then pushed events.
@MainActor @Observable
public final class AppStore {
    public private(set) var connection: ConnectionState = .connecting
    public private(set) var hasLoaded = false
    private var extensionsLoad: Task<Void, Never>?
    public internal(set) var sessions: [Session] = [] { didSet { refreshMachineNames() } }
    public private(set) var approvals: [Approval] = []
    public private(set) var inbox: [SourceItem] = [] { didSet { refreshMachineNames() } }
    public private(set) var hosts: [AgentHost] = []
    public private(set) var policies: [PolicyProfile] = []
    public private(set) var credentials: [CredentialBinding] = []
    public private(set) var repos: [RepoConfig] = []
    public private(set) var settings = CoreSettings()
    public private(set) var usageToday = UsageSummary()
    public private(set) var connectors: [ConnectorStatus] = []
    /// nil until asked; false when Core answers method-not-found (an older Core).
    public private(set) var connectorsSupported: Bool?
    public var toast: Toast?
    /// nil until asked; false when Core answers method-not-found (an older Core): nothing is offered.
    public internal(set) var removeSupported: Bool?
    /// What the owner is being asked about: removing finished agents from the list.
    public internal(set) var pendingRemoval: PendingRemoval? { didSet { if pendingRemoval?.token != oldValue?.token { removalQuestion = makeRemovalQuestion() } } }
    /// The question for the open request, made once per request so a view can tell it from the next one.
    public internal(set) var removalQuestion: ConfirmationQuestion?

    // MARK: Updates
    public private(set) var updateStatus: UpdateStatus?
    /// nil until asked; false when Core answers method-not-found (an older Core): no update UI at all.
    public private(set) var updatesSupported: Bool?
    /// Which `claude` and `codex` Core uses (Claude Code first). Empty until loaded or when Core cannot say.
    public private(set) var programs: [AgentProgram] = []
    /// Nil until asked; false when Core does not know `agents.programs`.
    public private(set) var programsSupported: Bool?
    public private(set) var programsLoading = false
    /// Why the last settings save was refused; cleared by the next successful save.
    public var settingsError: String?
    /// The version "Later" was pressed for. Lasts until the app is started again.
    public private(set) var dismissedUpdateVersion: String?
    /// Set when the connection dropped while installing: the app reads as "restarting" until Core is back.
    public private(set) var restartingSince: Date?
    /// Core's version, when it is newer than this app and the owner did not start the update here.
    public private(set) var coreUpdatedTo: String?
    public private(set) var isCheckingForUpdates = false
    /// The "What's New" sheet of the banner.
    public var showUpdateNotes = false
    public let appVersion: String?
    /// Starts a new instance of the app and quits this one. Set by the app, which knows its bundle.
    public var relaunchHandler: (@MainActor () -> Void)?
    /// Brings the main window to the front, even if it was closed. Set by the app.
    public var onShowMainWindow: (@MainActor () -> Void)?
    private let relaunchRecord: (any UpdateRelaunchRecording)?
    private let restartGrace: Duration
    private var ownerStartedUpdate = false
    private var updateEvents = 0
    private var restartGraceSpent = false
    private var restartTask: Task<Void, Never>?

    public var updatePresentation: UpdatePresentation {
        UpdatePresentation(status: updateStatus, supported: updatesSupported, dismissedVersion: dismissedUpdateVersion,
                           restarting: restartingSince != nil, updatedTo: coreUpdatedTo)
    }

    public var route: Route = .inbox { didSet { persist(); routeChanged() } }
    /// Tab remembered per agent.
    public private(set) var tabs: [String: AgentTab] = [:]
    public var tab: AgentTab {
        get { if case .agent(let id) = route { return tabs[id] ?? .terminal }; return .terminal }
        set { if case .agent(let id) = route { tabs[id] = newValue; persist() } }
    }
    public var searchText = ""
    public var showNewAgent = false
    public var includeDismissed = false { didSet { persist() } }
    public var inboxSource: SourceKind? { didSet { persist() } }
    public var inboxUnseenOnly = false { didSet { persist() } }
    public var extensionFilter = ExtensionFilter() { didSet { persist() } }
    public var sidebarWidth: Double? { didSet { persist() } }
    /// Which list the Skills & Plugins screen shows.
    public var toolsSection = ToolsSection.skills { didSet { persist() } }
    public let usage: UsageModel
    public let machine: MachineModel
    public let toolFiles: ToolFilesModel
    /// What the last skills and plugins call could not read, in plain words.
    public private(set) var extensionWarnings: [String] = []
    /// Selected row on the Skills & Plugins screen.
    public var showSkillsSelection: String?
    /// Skills & Plugins sheets, held here so they can be driven and checked without clicking.
    public var showInstallSheet = false
    public var showMarketplacesSheet = false
    public var installCandidateId: String?
    public var confirmInstall = false
    public private(set) var extensions: [Extension] = []
    public private(set) var marketplaces: [Marketplace] = []
    /// nil until asked; false when Core answers method-not-found.
    public private(set) var extensionsSupported: Bool?
    /// Inbox item whose Send-to-agent sheet is open.
    public var sendItemId: String?

    // MARK: Direct terminals (docs/direct-terminal.md)

    /// Core offers launches and this app hosts the terminals (`yard run`); false for an older Core,
    /// which this app no longer works with.
    public internal(set) var directTerminal = false
    /// Names this app to Core in `terminals.register`, and in the environment of its terminals.
    public let terminalClientId: String
    /// Creates the terminal of an agent, shown or not, and starts `yard run` in it. Set by the app.
    public var startTerminal: (@MainActor (String) -> Void)?
    /// Agents whose terminal is waiting for a free place to start.
    public private(set) var queuedTerminals: Set<String> = []
    @ObservationIgnored private var starter = TerminalStartPlanner()
    @ObservationIgnored private var starterTimer: Task<Void, Never>?

    /// The agent the owner is looking at.
    public var onScreenAgent: String? { if case .agent(let id) = route { return id }; return nil }

    /// Core answered that it does not run agents in terminals. Before its answer nothing is known.
    public internal(set) var coreIsTooOld = false

    private func detectDirectTerminal() async {
        guard let caps = try? await client.capabilities() else {
            Task { [weak self] in
                try? await Task.sleep(for: .seconds(2))
                // After a lost connection the next one asks.
                if self?.connection == .connected { await self?.detectDirectTerminal() }
            }
            return
        }
        directTerminal = caps.contains(Capabilities.directTerminal)
        coreIsTooOld = !directTerminal
        guard directTerminal, !isRestarting else { return }
        try? await client.registerTerminal(clientId: terminalClientId, onScreen: onScreenAgent)
        starterTimer?.cancel()
        starterTimer = Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(1))
                guard let self, !self.starter.isIdle else { continue }
                self.pumpTerminalStarts()
            }
        }
    }

    private func routeChanged() {
        guard directTerminal, !isRestarting, !restoring else { return }
        let shown = onScreenAgent
        Task { try? await client.registerTerminal(clientId: terminalClientId, onScreen: shown) }
        pumpTerminalStarts()
    }

    private func pumpTerminalStarts() {
        guard directTerminal, !isRestarting else { return }
        let go = starter.next(now: Date(), session: { [self] id in session(id).map { var s = $0; s.lastEventAt = lastActivity(of: id); return s } }, onScreen: onScreenAgent)
        for id in go { startTerminal?(id) }
        if starter.queued != queuedTerminals { queuedTerminals = starter.queued }
    }

    /// "Start" of an agent that was left asleep. Core offers nothing for it; `yard run` asks for its launch.
    public func wakeTerminal(_ id: String) {
        guard directTerminal, !isRestarting else { return }
        starter.wake(id)
        startTerminal?(id)
        pumpTerminalStarts()
    }

    /// The terminal of this agent is gone (it ended, or the agent was removed): Core may offer it again.
    public func terminalEnded(_ id: String) {
        starter.ended(id)
        pumpTerminalStarts()
    }

    /// The agents whose work a quit or an update interrupts. Wherever its terminal is: Core stops every run.
    public var workingAgents: [Session] {
        guard directTerminal else { return [] }
        return sessions.filter { [.running, .planning, .preparing].contains($0.state) }
    }

    /// What to ask before the app goes away; nil when nothing would be lost.
    public func quitQuestion(reason: QuitReason) -> QuitQuestion? {
        let working = workingAgents
        return working.isEmpty ? nil : QuitQuestion(reason: reason, agents: working.map { title(for: $0) })
    }

    /// The question on screen before working agents are stopped (quit, update), if any. Shown by the window as a sheet.
    public private(set) var pendingStop: ConfirmationQuestion?
    @ObservationIgnored private var stopAnswer: CheckedContinuation<Bool, Never>?

    /// Asks once when working agents would be stopped: true when nothing is lost or the owner pressed the confirming
    /// button. Cancel is false, and so is a question that was taken away or that no window could show in 5 seconds.
    public func askToStop(for reason: QuitReason) async -> Bool {
        guard let question = quitQuestion(reason: reason) else { return true }
        stopAnswer?.resume(returning: false); stopAnswer = nil
        onShowMainWindow?()
        return await withCheckedContinuation { continuation in
            stopAnswer = continuation
            var asked: ConfirmationQuestion?
            // A question that a newer one replaced has had its answer.
            let finish = { [weak self] (go: Bool) in
                if let self, let asked, self.pendingStop === asked { self.finishStopQuestion(go) }
                asked = nil
            }
            let new = ConfirmationQuestion(title: question.title, message: question.message, buttons: [
                ConfirmationButton(title: "Cancel", role: .cancel) { finish(false) },
                ConfirmationButton(title: question.confirmTitle) { finish(true) },
            ], onClosed: { finish(false) })
            asked = new
            pendingStop = new
            Task { try? await Task.sleep(for: .seconds(5)); if !new.isShown { new.resolve(.closedByCode) } }
        }
    }

    private func finishStopQuestion(_ go: Bool) {
        pendingStop = nil
        stopAnswer?.resume(returning: go); stopAnswer = nil
    }

    /// Stops every agent run correctly and waits at most `limit`. False when Core did not finish in time.
    @discardableResult
    public func stopAllRuns(reason: StopReason, limit: Duration = .seconds(10)) async -> Bool {
        guard directTerminal else { return true }
        let client = self.client
        // The call may outlive the limit (a request is not cancelled by waiting less), so whoever answers first wins.
        return await withCheckedContinuation { (continuation: CheckedContinuation<Bool, Never>) in
            let once = OnceFlag()
            Task { let done = ((try? await client.stopAllRuns(reason: reason))?.remaining ?? 1) == 0; if once.take() { continuation.resume(returning: done) } }
            Task { try? await Task.sleep(for: limit); if once.take() { continuation.resume(returning: false) } }
        }
    }

    /// "Continue" of an agent that was stopped in the middle of its work.
    public func continueSession(_ id: String) async { apply(await run { try await client.continueSession(id) }) }

    public let client: CoreClient
    private let authenticator: any AdminAuthenticating
    private let notifier: any Notifying
    private var grant: AdminGrant?
    private var tasks: [Task<Void, Never>] = []
    private var toastTask: Task<Void, Never>?

    private let viewStateStore: (any ViewStateStoring)?
    private var restoring = false
    private var routeNeedsCheck = false

    public init(client: CoreClient, authenticator: any AdminAuthenticating, notifier: any Notifying, viewState: (any ViewStateStoring)? = nil,
                appVersion: String? = nil, relaunchRecord: (any UpdateRelaunchRecording)? = nil, restartGrace: Duration = .seconds(90),
                terminalClientId: String = UUID().uuidString) {
        self.terminalClientId = terminalClientId
        self.appVersion = appVersion
        self.relaunchRecord = relaunchRecord
        self.restartGrace = restartGrace
        self.client = client
        self.usage = UsageModel(client: client)
        self.machine = MachineModel(client: client)
        self.toolFiles = ToolFilesModel(client: client)
        self.authenticator = authenticator
        self.notifier = notifier
        self.viewStateStore = viewState
        usage.changed = { [unowned self] in persist() }
        machine.changed = { [unowned self] in persist() }
        toolFiles.runAdmin = { [unowned self] reason, operation in try await withAdmin(reason: reason, operation) }
        if let saved = viewState?.load() { apply(saved) }
    }

    private func apply(_ s: ViewState) {
        restoring = true
        route = Route(saved: s.route)
        tabs = s.tabs.compactMapValues(AgentTab.init(rawValue:))
        inboxSource = s.inboxSource.flatMap(SourceKind.init(rawValue:))
        inboxUnseenOnly = s.inboxUnseenOnly
        includeDismissed = s.includeDismissed
        var f = ExtensionFilter()
        f.agent = s.extensionAgent.flatMap(AgentKind.init(rawValue:))
        f.kind = s.extensionKind.flatMap(ExtensionKind.init(rawValue:))
        f.scope = s.extensionScope.flatMap(ExtensionScope.init(rawValue:))
        f.text = s.extensionText
        extensionFilter = f
        sidebarWidth = s.sidebarWidth
        usage.days = s.usageDays ?? usage.days
        usage.metric = s.usageMetric.flatMap(UsageMetric.init(rawValue:)) ?? usage.metric
        usage.grouping = s.usageGrouping.flatMap(UsageGrouping.init(rawValue:)) ?? usage.grouping
        if let column = s.usageSortColumn.flatMap(UsageColumn.init(rawValue:)) { usage.sort = UsageSort(column: column, ascending: s.usageSortAscending ?? false) }
        machine.period = s.machinePeriod.flatMap(MachinePeriod.init(rawValue:)) ?? machine.period
        toolsSection = s.toolsSection.flatMap(ToolsSection.init(rawValue:)) ?? toolsSection
        restoring = false
        if case .agent = route { routeNeedsCheck = true }
    }

    private func persist() {
        guard !restoring, let store = viewStateStore else { return }
        var s = ViewState()
        s.route = route.saved
        s.tabs = tabs.mapValues(\.rawValue)
        s.inboxSource = inboxSource?.rawValue
        s.inboxUnseenOnly = inboxUnseenOnly
        s.includeDismissed = includeDismissed
        s.extensionAgent = extensionFilter.agent?.rawValue
        s.extensionKind = extensionFilter.kind?.rawValue
        s.extensionScope = extensionFilter.scope?.rawValue
        s.extensionText = extensionFilter.text
        s.sidebarWidth = sidebarWidth
        s.usageDays = usage.days
        s.usageMetric = usage.metric.rawValue
        s.usageGrouping = usage.grouping.rawValue
        s.usageSortColumn = usage.sort.column.rawValue
        s.usageSortAscending = usage.sort.ascending
        s.machinePeriod = machine.period.rawValue
        s.toolsSection = toolsSection.rawValue
        store.save(s)
    }

    /// After the first load: if the restored agent no longer exists, show the first one waiting on me.
    private func reconcileRoute() {
        guard routeNeedsCheck else { return }
        routeNeedsCheck = false
        if case .agent(let id) = route, session(id) == nil {
            route = sessions.first { $0.state == .waitingOnMe }.map { .agent($0.id) } ?? .inbox
        }
    }

    /// The Machine screen names a session as the sidebar does.
    public func refreshMachineNames() {
        machine.updateSessions(Dictionary(sessions.map { ($0.id, MachineSessionInfo(name: title(for: $0), state: $0.state)) }, uniquingKeysWith: { a, _ in a }))
    }

    public var socketPath: String { client.socketPath }

    public func start() {
        guard tasks.isEmpty else { return }
        let client = self.client
        tasks.append(Task { [weak self] in
            for await state in client.states {
                guard let self else { return }
                self.connection = state
                if state == .connected { self.endRestartWait(); await self.reloadAll() }
                else { self.beginRestartWaitIfInstalling() }
            }
        })
        tasks.append(Task { [weak self] in
            for await event in client.events { self?.apply(event) }
        })
        tasks.append(Task { [weak self] in
            while !Task.isCancelled {
                try? await Task.sleep(for: .seconds(60))
                await self?.refreshUsage()
            }
        })
        Task { await client.start() }
    }

    public func stop() {
        tasks.forEach { $0.cancel() }
        tasks = []
        Task { [client] in await client.stop() }
    }

    public func retryConnection() {
        Task { await client.reconnectNow() }
    }

    // MARK: Derived

    public var unseenCount: Int { inbox.filter { !$0.seen && !$0.dismissed }.count }
    public var waitingCount: Int { sessions.filter { $0.state == .waitingOnMe }.count }
    public var pendingApprovals: [Approval] { approvals.filter(\.isPending) }

    public func session(_ id: String) -> Session? { sessions.first { $0.id == id } }
    public func pendingApprovals(for sessionId: String) -> [Approval] { pendingApprovals.filter { $0.sessionId == sessionId } }
    public func sourceItem(_ id: String?) -> SourceItem? { id.flatMap { id in inbox.first { $0.id == id } } }
    public func policy(named name: String) -> PolicyProfile? { policies.first { $0.name == name } }

    public func agents(in group: AgentGroup) -> [Session] {
        sessions.filter { AgentGroup($0.state) == group && matchesSearch($0) }
    }

    public func matchesSearch(_ s: Session) -> Bool {
        let q = searchText.trimmingCharacters(in: .whitespaces).lowercased()
        if q.isEmpty { return true }
        let item = sourceItem(s.sourceItemId)
        return [s.name, s.branch ?? "", item?.externalId ?? "", s.id].contains { $0.lowercased().contains(q) }
    }

    public func matchesSearch(_ i: SourceItem) -> Bool {
        let q = searchText.trimmingCharacters(in: .whitespaces).lowercased()
        return q.isEmpty || [i.title, i.externalId, i.body].contains { $0.lowercased().contains(q) }
    }

    /// Short label for an agent: the ticket key when sourced, else the id.
    public func key(for s: Session) -> String { sourceItem(s.sourceItemId)?.externalId ?? AgentKey.fallback(forId: s.id) }

    /// The agent's name without a leading copy of its key.
    public func title(for s: Session) -> String { AgentTitle.display(name: s.name, key: key(for: s)) }

    // MARK: Loading and events

    public func reloadAll() async {
        async let s = try? client.listSessions()
        async let a = try? client.listApprovals()
        async let i = try? client.listInbox(includeDismissed: includeDismissed)
        async let h = try? client.listHosts()
        async let p = try? client.listPolicies()
        async let c = try? client.listCredentials()
        async let r = try? client.listRepos()
        async let st = try? client.getSettings()
        let (sv, av, iv, hv, pv, cv, rv, stv) = await (s, a, i, h, p, c, r, st)
        if let sv { sessions = sv }
        if let av { approvals = av }
        if let iv { inbox = iv }
        if let hv { hosts = hv }
        if let pv { policies = pv }
        if let cv { credentials = cv }
        if let rv { repos = rv }
        if let stv { settings = stv }
        await reloadConnectors()
        await reloadUpdates()
        await probeRemoveSupport()
        await detectDirectTerminal()
        hasLoaded = true
        reconcileRoute()
        // On its own: Core starts the claude and codex programs for these lists, which can take long.
        extensionsLoad?.cancel()
        extensionsLoad = Task { [weak self] in await self?.reloadExtensions() }
        await refreshUsage()
    }

    public func reloadExtensions() async {
        do {
            extensions = try await client.listExtensions()
            marketplaces = try await client.listMarketplaces()
            extensionsSupported = true
            extensionWarnings = (try? await client.extensionWarnings()) ?? []
        } catch let e as CoreError where e.isMethodNotFound {
            extensions = []; marketplaces = []; extensionWarnings = []
            extensionsSupported = false
        } catch {}
    }

    private static let restartNote = "Running agents pick this up after a restart."

    private func extensionChanged(_ what: String) {
        showToast("\(what). \(Self.restartNote)", isError: false)
    }

    public func setExtensionEnabled(_ e: Extension, enabled: Bool) async -> Bool {
        let updated = await run { try await withAdmin(reason: "\(enabled ? "Turn on" : "Turn off") \(e.name)") { try await client.setExtensionEnabled(e.id, enabled: enabled, adminToken: $0) } }
        guard let updated else { return false }
        if let i = extensions.firstIndex(where: { $0.id == updated.id }) { extensions[i] = updated }
        extensionChanged("\(e.name) turned \(enabled ? "on" : "off")")
        return true
    }
    public func installPlugin(_ p: AvailablePlugin) async -> Bool {
        let installed = await run { try await withAdmin(reason: "Install \(p.name)") { try await client.installPlugin(agent: p.agent, name: p.name, marketplace: p.marketplace, adminToken: $0) } }
        guard installed != nil else { return false }
        await reloadExtensions()
        extensionChanged("\(p.name) installed")
        return true
    }
    public func updateExtension(_ e: Extension) async -> Bool {
        let updated = await run { try await withAdmin(reason: "Update \(e.name)") { try await client.updateExtension(e.id, adminToken: $0) } }
        guard let updated else { return false }
        if let i = extensions.firstIndex(where: { $0.id == updated.id }) { extensions[i] = updated }
        extensionChanged("\(e.name) updated")
        return true
    }
    public func removeExtension(_ e: Extension) async -> Bool {
        let ok: Void? = await run { try await withAdmin(reason: "Remove \(e.name)") { try await client.removeExtension(e.id, adminToken: $0) } }
        guard ok != nil else { return false }
        await reloadExtensions()
        extensionChanged("\(e.name) removed")
        return true
    }
    public func addMarketplace(agent: AgentKind, source: String) async -> Bool {
        let m = await run { try await withAdmin(reason: "Add marketplace \(source)") { try await client.addMarketplace(agent: agent, source: source, adminToken: $0) } }
        guard m != nil else { return false }
        await reloadExtensions()
        return true
    }
    public func removeMarketplace(_ m: Marketplace) async -> Bool {
        let ok: Void? = await run { try await withAdmin(reason: "Remove marketplace \(m.name)") { try await client.removeMarketplace(agent: m.agent, name: m.name, adminToken: $0) } }
        guard ok != nil else { return false }
        await reloadExtensions()
        return true
    }

    // MARK: Updates

    public func reloadUpdates() async {
        do {
            updateStatus = try await client.updateStatus()
            updatesSupported = true
            evaluateAppVersion()
        } catch let e as CoreError where e.isMethodNotFound {
            updateStatus = nil
            updatesSupported = false
        } catch {}
    }

    /// After a (re)connect: if Core is newer than this app, the app's files were replaced too.
    /// The app that started the update restarts itself, once per version; any other offers a button.
    private func evaluateAppVersion() {
        guard let appVersion, let core = updateStatus?.currentVersion, AppVersion.isNewer(core, than: appVersion) else {
            coreUpdatedTo = nil
            if updateStatus?.phase == .idle { ownerStartedUpdate = false }
            return
        }
        if ownerStartedUpdate, relaunchRecord?.lastRelaunchedVersion() != core {
            ownerStartedUpdate = false
            coreUpdatedTo = nil
            relaunch(for: core)
        } else {
            coreUpdatedTo = core
        }
    }

    /// The app is being replaced by the new version. From here on it takes no agent from Core: the new app does.
    public private(set) var isRestarting = false

    private func relaunch(for version: String) {
        guard !isRestarting, let relaunchHandler else { return }
        relaunchRecord?.recordRelaunch(version: version)
        persist()  // the open tabs are restored by the new instance
        isRestarting = true
        relaunchHandler()
    }

    /// Stops what still runs here before the new app starts. The owner agreed to it with the update or the restart.
    public func stopForRestart() async { await stopAllRuns(reason: .update) }

    /// The owner keeps editing, or the new app could not be started: this one goes on, and offers the restart.
    public func restartDidNotHappen() {
        guard isRestarting else { return }
        isRestarting = false
        coreUpdatedTo = updateStatus?.currentVersion
        // Its terminals were closed; Core offers the agents again to a client that registers.
        starter = TerminalStartPlanner()
        Task { await detectDirectTerminal() }
    }

    /// "Restart Switchyard" after Core was updated by someone else. Agents may be working, so the owner is asked.
    public func restartApp() {
        guard let core = coreUpdatedTo ?? updateStatus?.currentVersion else { return }
        guard quitQuestion(reason: .update) != nil else { relaunch(for: core); return }
        Task { if await askToStop(for: .update) { relaunch(for: core) } }
    }

    private func beginRestartWaitIfInstalling() {
        guard updateStatus?.phase == .installing, restartingSince == nil, !restartGraceSpent else { return }
        restartingSince = Date()
        let grace = restartGrace
        restartTask = Task { [weak self] in
            try? await Task.sleep(for: grace)
            guard !Task.isCancelled else { return }
            self?.restartGraceSpent = true
            self?.restartingSince = nil
        }
    }

    private func endRestartWait() {
        restartTask?.cancel()
        restartTask = nil
        restartingSince = nil
        restartGraceSpent = false
    }

    public func checkForUpdates() async {
        guard updatesSupported != false else { return }
        isCheckingForUpdates = true
        defer { isCheckingForUpdates = false }
        do {
            updateStatus = try await client.checkForUpdates()
            updatesSupported = true
        } catch let e as CoreError where e.isMethodNotFound {
            updatesSupported = false; updateStatus = nil
        } catch { showToast(error.localizedDescription, isError: true) }
    }

    /// "Update Now" and "Try Again": Core downloads and installs; progress arrives as `update_changed`.
    public func installUpdate() async {
        guard let version = updateStatus?.available?.version else { return }
        // The agents stop and come back with their conversation, so the owner is asked once. Core stops them when
        // the download is there, and offers them again when the install fails.
        guard await askToStop(for: .update) else { return }
        ownerStartedUpdate = true
        let eventsBefore = updateEvents
        do {
            let answer = try await client.installUpdate(version: version, stopAgents: directTerminal)
            // Events that arrived while the call was in flight are newer than its answer.
            if updateEvents == eventsBefore { updateStatus = answer }
        } catch let e as CoreError where e.isMethodNotFound {
            ownerStartedUpdate = false
            updatesSupported = false; updateStatus = nil
        } catch {
            ownerStartedUpdate = false
            if case CoreError.rpc(_, let reason) = error { showToast("The update was not installed: \(reason)", isError: true) }
            else { showToast(error.localizedDescription, isError: true) }
            await reloadUpdates()
        }
    }

    /// "Later": hides the banner until the app is started again or a newer version appears.
    public func dismissUpdate() {
        dismissedUpdateVersion = updateStatus?.available?.version
    }

    /// For snapshots and previews only: shows a status without asking Core.
    public func previewUpdate(_ status: UpdateStatus?, restarting: Bool = false, updatedTo: String? = nil) {
        updatesSupported = true
        updateStatus = status
        restartingSince = restarting ? Date() : nil
        coreUpdatedTo = updatedTo
    }

    public func reloadConnectors() async {
        do {
            connectors = try await client.listConnectors()
            connectorsSupported = true
        } catch let e as CoreError where e.isMethodNotFound {
            connectors = []
            connectorsSupported = false
        } catch {}
    }

    public func refreshUsage() async {
        if let u = try? await client.usageSummary() { usageToday = u }
    }

    public func reloadInbox() async {
        if let iv = try? await client.listInbox(includeDismissed: includeDismissed) { inbox = iv }
    }

    func apply(_ event: Event) {
        switch event {
        case .sessionChanged(let s):
            upsert(s)
            if directTerminal { starter.sawEvent(s, now: Date()); pumpTerminalStarts() }
        case .terminalWanted(let id):
            guard directTerminal else { return }
            starter.want(id)
            pumpTerminalStarts()
        case .sessionRemoved(let id):
            if directTerminal { terminalEnded(id) }
            dropFromList([id])
        case .approvalRequested(let a), .approvalDecided(let a): upsert(a)
        case .inboxChanged: Task { await reloadInbox() }
        case .extensionsChanged: Task { await reloadExtensions() }
        case .hostChanged(let h):
            if let i = hosts.firstIndex(where: { $0.name == h.name }) { hosts[i] = h } else { hosts.append(h) }
        case .updateChanged(let status):
            if updatesSupported != false { updatesSupported = true; updateStatus = status; updateEvents += 1 }
        case .notice(let kind, let title, let body, let sessionId):
            let wholeFolderOnly = kind == .approvalNeeded
                && sessionId.flatMap { pendingApprovals(for: $0).first }.map { !ApprovalChoices($0).allowsOnce } == true
            notifier.post(kind: kind, title: title, body: body, sessionId: sessionId, allowsOnce: !wholeFolderOnly)
        }
    }

    private func upsert(_ s: Session) {
        if let i = sessions.firstIndex(where: { $0.id == s.id }) {
            // Every hook event of a working agent moves its last activity. Nothing shown depends on it, and a
            // change of `sessions` redraws the readers of every agent, so it goes to a side table.
            activity[s.id] = (s.lastEventAt, s.lastMessage)
            if sessions[i].ignoringActivity == s.ignoringActivity { return }
            sessions[i] = s
        } else { sessions.append(s); activity[s.id] = (s.lastEventAt, s.lastMessage) }
    }

    /// When the agent last did anything, and what it said, without being observed (see `upsert`).
    @ObservationIgnored private var activity: [String: (at: Date?, message: String?)] = [:]
    public func lastActivity(of id: String) -> Date? { activity[id]?.at ?? session(id)?.lastEventAt }
    private func upsert(_ a: Approval) {
        if let i = approvals.firstIndex(where: { $0.id == a.id }) {
            approvals[i] = a
        } else { approvals.append(a) }
    }

    /// Answers the first pending approval of an agent from a notification button. An approval with a
    /// warning is never approved from a notification, which cannot show the warning, and neither is one
    /// that can only be allowed for the whole folder: the app opens on it instead. Returns whether the approval was answered.
    @discardableResult
    public func answerFromNotification(sessionId: String, decision: ApprovalDecision) async -> Bool {
        guard let approval = pendingApprovals(for: sessionId).first else { return false }
        if approval.warning != nil && decision != .deny {
            open(agent: sessionId, tab: .approvals)
            return false
        }
        // The tool that asked cannot be allowed one file: only the app, which shows the folder, can allow it.
        if decision != .deny && !ApprovalChoices(approval).allowsOnce {
            open(agent: sessionId, tab: .approvals)
            return false
        }
        await self.decide(approvalId: approval.id, decision: decision)
        return true
    }

    // MARK: Navigation

    /// Without a tab, the agent opens on the tab it was last left on.
    public func open(agent id: String, tab: AgentTab? = nil) {
        route = .agent(id)
        if let tab { self.tab = tab }
    }

    // MARK: Errors and admin

    public func showToast(_ message: String, isError: Bool) {
        let t = Toast(message: message, isError: isError)
        toast = t
        toastTask?.cancel()
        toastTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(5))
            if self?.toast?.id == t.id { self?.toast = nil }
        }
    }

    /// Runs an operation; failures become a toast (a cancelled unlock stays silent).
    @discardableResult
    public func run<T>(_ operation: () async throws -> T) async -> T? {
        do { return try await operation() }
        catch CoreError.cancelledByUser { return nil }
        catch { showToast(error.localizedDescription, isError: true); return nil }
    }

    public func withAdmin<T>(reason: String, _ operation: (String) async throws -> T) async throws -> T {
        func token() async throws -> String {
            if let g = grant, g.expiresAt.timeIntervalSinceNow > 15 { return g.adminToken }
            try await authenticator.authenticate(reason: reason)
            let g = try await client.adminUnlock()
            grant = g
            return g.adminToken
        }
        do { return try await operation(try await token()) }
        catch let e as CoreError where e.isAdminRequired {
            grant = nil
            return try await operation(try await token())
        }
    }

    // MARK: Actions

    public func decide(approvalId: String, decision: ApprovalDecision, note: String? = nil, openFolder: Bool = false) async {
        await run {
            let updated: Approval
            if decision == .always {
                updated = try await withAdmin(reason: "Always allow this action in the policy profile") { token in
                    try await client.decide(DecideApproval(id: approvalId, decision: decision, note: note, adminToken: token))
                }
            } else {
                updated = try await client.decide(DecideApproval(id: approvalId, decision: decision, note: note, openFolder: openFolder))
            }
            upsert(updated)
        }
    }

    public func decide(approvalId: String, choice: ApprovalChoices.Choice, note: String? = nil) async {
        await decide(approvalId: approvalId, decision: choice.decision, note: note, openFolder: choice.openFolder)
    }

    /// nil until asked; false when Core does not know `workspace.suggest` (an older Core): no suggestion, no message.
    public private(set) var suggestSupported: Bool?

    /// Which repository the work needs, or nil when Core cannot say. Never an error message.
    public func suggestWorkspace(sourceItemId: String?, text: String?, agent: AgentKind?) async -> WorkspaceSuggestion? {
        guard suggestSupported != false else { return nil }
        do {
            let answer = try await client.suggestWorkspace(sourceItemId: sourceItemId, text: text, agent: agent)
            suggestSupported = true
            return answer
        } catch let e as CoreError where e.isMethodNotFound {
            suggestSupported = false
            return nil
        } catch {
            return nil   // a suggestion is only a help; creating the agent does not depend on it
        }
    }

    /// A suggester for one sheet. `fill` receives a repository the owner has not chosen themselves.
    public func makeSuggester(fill: @escaping @MainActor (RepoCandidate) -> Void) -> WorkspaceSuggester {
        WorkspaceSuggester(ask: { [weak self] item, text, agent in await self?.suggestWorkspace(sourceItemId: item, text: text, agent: agent) }, fill: fill)
    }

    @discardableResult
    public func createAgent(_ request: CreateSession) async -> Session? {
        let created = await run { try await client.createSession(request) }
        if let created {
            upsert(created)
            open(agent: created.id)
        }
        return created
    }

    private func apply(_ s: Session?) { if let s { upsert(s) } }

    public func approvePlan(_ id: String) async { apply(await run { try await client.approvePlan(id) }) }
    public func requestPlanChanges(_ id: String, note: String) async { apply(await run { try await client.requestPlanChanges(id, note: note) }) }
    public func retry(_ id: String, trustProjectHooks: Bool = false, isolateProject: Bool = false) async {
        apply(await run { try await client.retrySession(id, trustProjectHooks: trustProjectHooks, isolateProject: isolateProject) })
    }

    /// Gaps shown before an agent starts; empty when Core can't say.
    public func knownGaps(agent: AgentKind, host: String?) async -> [String] {
        (try? await client.knownGaps(agent: agent, host: host)) ?? []
    }
    public func setOverrides(_ id: String, _ overrides: CapabilityMap<RuleMode>) async { apply(await run { try await client.setOverrides(id, overrides: overrides) }) }
    public func linkSource(_ id: String, itemId: String) async { apply(await run { try await client.linkSource(id, sourceItemId: itemId) }) }
    public func graduate(_ id: String, destination: String?) async -> Bool {
        let s = await run { try await client.graduateSession(id, destination: destination) }
        apply(s); return s != nil
    }
    /// The agent ends but stays on the list as done, as Core has it; removing it is a separate step.
    public func discard(_ id: String) async -> Bool {
        let done: Void? = await run { try await client.discardSession(id) }
        if done != nil, let s = try? await client.getSession(id) { upsert(s) }
        return done != nil
    }
    public func finish(_ id: String, steps: FinishSteps) async -> FinishResult? {
        let r = await run { try await client.finishSession(id, steps: steps) }
        if let r { upsert(r.session) }
        return r
    }

    public func markSeen(_ item: SourceItem) async {
        guard !item.seen else { return }
        if let updated = await run({ try await client.markSeen(item.id) }), let i = inbox.firstIndex(where: { $0.id == item.id }) { inbox[i] = updated }
    }
    public func dismiss(_ item: SourceItem) async {
        guard let updated = await run({ try await client.dismissItem(item.id) }) else { return }
        if includeDismissed, let i = inbox.firstIndex(where: { $0.id == item.id }) { inbox[i] = updated }
        else { inbox.removeAll { $0.id == item.id } }
    }
    /// Returns per-source errors from the refresh.
    public func refreshInbox() async -> [String] {
        let errors = await run { try await client.refreshInbox() } ?? []
        await reloadInbox()
        return errors
    }

    public func savePolicy(_ profile: PolicyProfile) async -> Bool {
        let saved = await run { try await withAdmin(reason: "Change policy profile \(profile.name)") { try await client.savePolicy(profile, adminToken: $0) } }
        guard let saved else { return false }
        if let i = policies.firstIndex(where: { $0.name == saved.name }) { policies[i] = saved } else { policies.append(saved) }
        return true
    }
    public func deletePolicy(_ name: String) async {
        let ok: Void? = await run { try await withAdmin(reason: "Delete policy profile \(name)") { try await client.deletePolicy(name, adminToken: $0) } }
        if ok != nil { policies.removeAll { $0.name == name } }
    }
    public func saveSettings(_ new: CoreSettings) async -> Bool {
        var refusal: String?
        let saved = await run {
            do { return try await withAdmin(reason: "Change Switchyard settings") { try await client.saveSettings(new, adminToken: $0) } }
            catch CoreError.cancelledByUser { throw CoreError.cancelledByUser }
            catch { refusal = error.localizedDescription; throw error }
        }
        if let saved {
            settings = saved
            settingsError = nil
            Task { await loadPrograms() }   // the answer can take seconds; the save is already done
        } else if let refusal {
            settingsError = refusal
        }
        return saved != nil
    }

    public func loadPrograms() async {
        programsLoading = true
        defer { programsLoading = false }
        do {
            programs = try await client.agentPrograms()
            programsSupported = true
        } catch let e as CoreError where e.isMethodNotFound {
            programs = []; programsSupported = false
        } catch {
            programs = []   // not worth a message: the status line is only a help
        }
    }
    public func saveCredential(_ b: CredentialBinding) async -> Bool {
        let saved = await run { try await withAdmin(reason: "Change credential binding \(b.name)") { try await client.saveCredential(b, adminToken: $0) } }
        guard let saved else { return false }
        if let i = credentials.firstIndex(where: { $0.name == saved.name }) { credentials[i] = saved } else { credentials.append(saved) }
        return true
    }
    public func deleteCredential(_ name: String) async {
        let ok: Void? = await run { try await withAdmin(reason: "Delete credential binding \(name)") { try await client.deleteCredential(name, adminToken: $0) } }
        if ok != nil { credentials.removeAll { $0.name == name } }
    }
    public func addHost(name: String, sshTarget: String) async -> Bool {
        let h = await run { try await withAdmin(reason: "Add host \(name)") { try await client.addHost(name: name, sshTarget: sshTarget, adminToken: $0) } }
        guard let h else { return false }
        if !hosts.contains(where: { $0.name == h.name }) { hosts.append(h) }
        return true
    }
    public func saveHostPrograms(_ host: AgentHost) async -> Bool {
        let h = await run { try await withAdmin(reason: "Change the programs of \(host.name)") { try await client.saveHostPrograms(host, adminToken: $0) } }
        guard let h else { return false }
        if let i = hosts.firstIndex(where: { $0.name == h.name }) { hosts[i] = h }
        return true
    }
    public func removeHost(_ name: String) async {
        let ok: Void? = await run { try await withAdmin(reason: "Remove host \(name)") { try await client.removeHost(name, adminToken: $0) } }
        if ok != nil { hosts.removeAll { $0.name == name } }
    }
    /// Saves a connector token after Touch ID. The token is passed straight to Core and not stored.
    public func setConnectorToken(_ name: String, token: String) async -> Bool {
        let ok: Void? = await run { try await withAdmin(reason: "Set the \(name) token") { try await client.setConnectorToken(name, token: token, adminToken: $0) } }
        if ok != nil { await reloadConnectors() }
        return ok != nil
    }
    public func connector(_ name: String) -> ConnectorStatus? { connectors.first { $0.name == name } }

    public func saveRepo(_ repo: RepoConfig) async -> Bool {
        let saved = await run { try await client.saveRepo(repo) }
        guard let saved else { return false }
        if let i = repos.firstIndex(where: { $0.path == saved.path }) { repos[i] = saved } else { repos.append(saved) }
        return true
    }
}
