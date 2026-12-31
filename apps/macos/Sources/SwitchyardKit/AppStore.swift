import Foundation
import Observation

public protocol Notifying: Sendable {
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?)
    /// A question, with its answers.
    func ask(_ notice: AskNotice)
    /// The notification of a question that ended.
    func withdraw(_ id: String)
    /// Takes a question's notification's place with what became of the answer; a click opens the agent.
    func tell(_ id: String, title: String, body: String, sessionId: String)
}

public enum AgentGroup: String, CaseIterable, Sendable, Identifiable {
    case waitingOnMe, running, review, done, failed
    public var id: String { rawValue }
    public var title: String {
        switch self {
        case .waitingOnMe: return "Waiting for you"
        case .running: return "Running"
        case .review: return "Review"
        case .done: return "Done"
        case .failed: return "Failed"
        }
    }
    public init(_ state: SessionState) {
        switch state {
        case .waitingOnMe: self = .waitingOnMe
        case .preparing, .running: self = .running
        case .review: self = .review
        case .done: self = .done
        case .failed: self = .failed
        }
    }
}

public enum Route: Hashable, Sendable {
    case questions
    case plan
    case timeline, logs
    case inbox
    case boards
    case search
    case agent(String)
    /// A plain terminal of the owner. It is not an agent.
    case terminal(String)
    case usage
    case machine
    case branches
    case extensions
    case hosts
    case routines
    case settings

    public var saved: String {
        switch self {
        case .questions: return "questions"
        case .plan: return "plan"
        case .timeline: return "timeline"
        case .logs: return "logs"
        case .inbox: return "inbox"
        case .boards: return "boards"
        case .search: return "search"
        case .agent(let id): return "agent:\(id)"
        case .terminal(let id): return "terminal:\(id)"
        case .usage: return "usage"
        case .machine: return "machine"
        case .branches: return "branches"
        case .extensions: return "extensions"
        case .hosts: return "hosts"
        case .routines: return "routines"
        case .settings: return "settings"
        }
    }
    public init(saved: String) {
        if saved.hasPrefix("agent:") { self = .agent(String(saved.dropFirst(6))) }
        else if saved.hasPrefix("terminal:") { self = .terminal(String(saved.dropFirst(9))) }
        else { self = [Route.questions, .plan, .boards, .timeline, .logs, .search, .usage, .machine, .branches, .extensions, .hosts, .routines, .settings].first { $0.saved == saved } ?? .inbox }
    }
}

/// The two lists on the Skills & Plugins screen.
public enum ToolsSection: String, CaseIterable, Identifiable, Sendable {
    case skills = "Skills & Plugins", files = "Global files"
    public var id: String { rawValue }
}

/// What can be opened in a panel over an agent's terminal.
public enum AgentPanel: String, CaseIterable, Identifiable, Sendable {
    case brief, diff, rules, info, workers, pull, files, environment, servers, bundles
    public var id: String { rawValue }
    public var title: String { self == .pull ? "Pull request" : rawValue.capitalized }
    /// The SF Symbol of its icon in the strip.
    public var symbol: String {
        switch self {
        case .brief: return "doc.text"
        case .diff: return "plus.forwardslash.minus"
        case .rules: return "list.bullet.rectangle"
        case .info: return "info.circle"
        case .workers: return "point.3.connected.trianglepath.dotted"
        case .pull: return "arrow.triangle.pull"
        case .files: return "doc.on.doc"
        case .environment: return "wrench.and.screwdriver"
        case .servers: return "server.rack"
        case .bundles: return "shippingbox"
        }
    }

    /// 440 points, 720 for a diff or the workers, and never more than the terminal area it covers. Filled, all of it.
    public static func width(for panel: AgentPanel, available: CGFloat, filled: Bool = false) -> CGFloat {
        max(0, filled ? available : min(panel == .diff || panel == .workers ? 720 : panel == .pull || panel == .environment || panel == .files || panel == .servers ? 560 : 440, available))
    }

    /// How far a card on the terminal area moves aside for the open panel. It stays put when what would be left
    /// is too narrow to read; the terminal itself never moves.
    public static func cardInset(for panel: AgentPanel?, available: CGFloat, filled: Bool = false) -> CGFloat {
        guard let panel else { return 0 }
        let covered = width(for: panel, available: available, filled: filled)
        return available - covered >= 200 ? covered : 0
    }
}

public struct Toast: Identifiable, Equatable, Sendable {
    public let id = UUID()
    public var message: String
    public var isError: Bool
    /// Offered as "Copy path".
    public var copy: String? = nil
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
    private var kindsLoad: Task<Void, Never>?
    public internal(set) var sessions: [Session] = [] { didSet { refreshMachineNames(); noteQuestionChanges(since: oldValue); noteCircleChanges(since: oldValue); withdrawAnswered() } }
    public internal(set) var inbox: [SourceItem] = [] {
        didSet {
            refreshMachineNames()
            if !inboxChecked.isEmpty { inboxChecked.formIntersection(inbox.map(\.id)) }
            holdIfTyping(oldValue)
        }
    }
    public private(set) var hosts: [AgentHost] = []
    public private(set) var credentials: [CredentialBinding] = []
    public private(set) var repos: [RepoConfig] = []
    public private(set) var settings = CoreSettings() {
        // A saved "AWS" filter would leave the list empty once AWS is no source any more.
        didSet { if inboxSource == .aws && !settings.enabledSources.contains(.aws) { inboxSource = nil } }
    }
    public private(set) var usageToday = UsageSummary()
    public private(set) var connectors: [ConnectorStatus] = [] {
        didSet { if connector(ConnectorService.aws.rawValue)?.state == .connected { aws.clearFailure() } }
    }
    /// nil until asked; false when Core answers method-not-found (an older Core).
    public private(set) var connectorsSupported: Bool?
    /// The form of a connector card, while its sheet is open.
    public private(set) var connectorForm: ConnectorFormModel?
    /// The cards whose "Check now" or "Check again" is running.
    public private(set) var checkingConnectors: Set<String> = []
    public private(set) var jqlTest: JqlTest
    /// The card the owner was sent to from the Inbox; the Sources page scrolls to it.
    public var focusedConnector: ConnectorService?
    /// Sources that are on and need the owner.
    public var sourceProblems: [SourceProblem] {
        let all = SourceProblem.all(connectors, enabled: settings.enabledSources)
        // The row with the command says it for AWS.
        return expiredAwsLogins.isEmpty ? all : all.filter { $0.service != .aws }
    }
    /// The rows above the Inbox for AWS logins that are expired.
    public var expiredAwsLogins: [AwsExpiredLogin] {
        guard aws.supported else { return [] }
        return AwsExpiredLogin.all(profiles: aws.profiles?.profiles ?? [], connector: connector(ConnectorService.aws.rawValue), enabled: settings.enabledSources)
    }
    /// Numbers the questions and changes of `connectors` and of `settings`: an answer to an older question does not
    /// overwrite a newer one. (A newer question that is still open takes nothing away.)
    @ObservationIgnored private var asked = 0
    @ObservationIgnored private var connectorsAt = 0
    @ObservationIgnored private var settingsAt = 0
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
    /// The kinds of agent Core knows, in its order. Claude Code and Codex until `agents.kinds` is read.
    public private(set) var agentKinds = AgentKinds.builtIn
    /// The last `hosts.check` of each host, by name; `local` is this computer.
    public private(set) var hostChecks: [String: HostCheck] = [:]
    /// Why a host's check failed, as Core's words; kept until the next check of that host succeeds.
    public private(set) var hostCheckErrors: [String: String] = [:]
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

    public var route: Route = .inbox { didSet { if route != oldValue { panel = nil; servers.closeEditor(); routines.left(); closeQuestion(); questions.closedByItself = nil; if route == .questions { enteredQuestions() }; if route == .plan { plan.entered() } else if oldValue == .plan { plan.left(byOwner: !routingByItself) }; leftInstruments(); branches.forgetError(); running.forgetError() }; if case .agent(let id) = route { used(id) }; persist(); routeChanged() } }
    /// The panel open over the terminal of the agent on screen. Not saved: every agent starts at its terminal.
    public private(set) var panel: AgentPanel? {
        didSet {
            guard panel != oldValue else { return }
            // What was typed into the form of a server does not wait behind another panel.
            if oldValue == .servers { servers.closeEditor() }
            // The panel and the dropdown are not open together.
            if panel != nil { closeQuestion() }
            questions.closedByItself = nil
            panelFilled = false
            if oldValue == .workers { workers.select(nil) }
            leftInstruments()
        }
    }
    /// The open panel fills the terminal area.
    public private(set) var panelFilled = false
    public let workers: WorkersModel
    public let questions = QuestionsModel()
    public let pulls = PullsModel()
    public let search = SearchModel()
    public let itemActions = ItemActions()
    public let templates = TemplatesModel()
    public let settingsDrafts = SettingsDrafts()
    /// Core has `progress`.
    public internal(set) var progressSupported = false
    public let ticketChecks = TicketChecks()
    public let teach = TeachModel()
    public internal(set) var attachmentsSupported = false
    public internal(set) var circlesSupported = false
    public let tells = TellModel()
    public let collisions = CollisionsModel()
    public let limits = LimitsModel()
    public let engineSwitch = EngineSwitchModel()
    public let aws = AwsModel()
    public let calendar = CalendarModel()
    public let boards = BoardsModel()
    public let plan = PlanModel()
    public let timeline = TimelineModel(), tunnels = TunnelsModel(), logReader = LogReaderModel()
    public let servers = ServersModel()
    public let routines = RoutinesModel()
    /// Whether the app was in front before the present event; the app sets it.
    @ObservationIgnored public var wasInFront: @MainActor () -> Bool = { true }
    /// The route changes without the owner having done anything in this app.
    @ObservationIgnored private var routingByItself = false
    public let copies = CopiesModel()
    // Instruments on agents (docs/api.md).
    public let branches = BranchesModel()
    public let seen = SeenFilesModel()
    public let toolbox = ToolboxModel()
    public let running = RunningModel()
    public let bundles = BundlesModel()
    public let accounts = AccountsModel()
    /// Core said what it can do, since this connection.
    public private(set) var instrumentsKnown = false
    /// The agents into which the words after a reset are being typed now, and the requests taken up.
    @ObservationIgnored var typingAfterLimit: Set<String> = []
    @ObservationIgnored var limitRequests: Set<String> = []
    /// The agents to which files are being copied.
    public internal(set) var attaching: Set<String> = []
    @ObservationIgnored var attachingNow: Set<String> = []
    /// Where the copies are of the files whose path could not be pasted.
    @ObservationIgnored var copiedNotPasted: [String: String] = [:]
    /// Read one by one, never observed as a whole: see `AgentProgress`.
    @ObservationIgnored private var progressByAgent: [String: AgentProgress] = [:]
    private(set) var agentsWithList: Set<String> = []
    /// The template the New agent sheet opens with, from Cmd-K.
    public var newAgentTemplate: String?
    /// The question notifications that are out, by agent.
    @ObservationIgnored var askNotices: [String: AskNotice] = [:]
    /// The dropdown of the orange bar is open, for the agent on screen.
    public internal(set) var questionOpen = false
    /// The "Finished, your turn" group of the Questions screen is open.
    public var finishedTurnsShown = false
    public var searchText = ""
    public var showNewAgent = false
    /// What the New agent sheet starts with, when it was opened with a task.
    public var newAgentTask = ""
    /// What an address brought for the New agent sheet, until the sheet takes it (see `LinkedPrompt`).
    public var newAgentLinkText: String?

    // MARK: Desktop search (docs/api.md)

    /// Core has `launcher`: the section in Settings is shown and the index is fed.
    public internal(set) var launcherSupported = false
    /// The agents, the Inbox and the settings were all read at least once.
    public private(set) var listsLoaded = false
    /// Set by the app that writes the index; nil in every other run.
    @ObservationIgnored public var searchKeeper: SearchIndexKeeper?
    @ObservationIgnored public var placeKeys = PlaceKeys()
    /// Why a switch of the search did not change.
    public internal(set) var launcherProblem: String?
    public internal(set) var launcherSaving = false
    /// The Cmd-K field is open.
    public var jumpShown = false
    /// The agent whose Finish sheet to open; taken by the screen that does it.
    public var finishRequested: String?
    /// How the sidebar groups the agents.
    public var agentGrouping = AgentGrouping.state { didSet { persist() } }
    /// The colour of a project, by the agents' `repo_path`.
    public private(set) var projectColors: [String: ProjectColor] = [:]
    /// false with a Core that knows no pins and colours: they are not offered then.
    public private(set) var projectsSupported: Bool?
    /// The agents looked at, the last first.
    public private(set) var recentAgents: [String] = [] { didSet { persist() } }
    public var includeDismissed = false { didSet { persist() } }
    public var inboxSource: SourceKind? { didSet { persist() } }
    public var inboxUnseenOnly = false { didSet { persist() } }
    /// The item whose details the Inbox shows.
    public var inboxSelection: String? {
        didSet {
            if inboxSelection != inboxSelectedByApp { inboxSelectedByApp = nil }
            if heldItem?.id != inboxSelection { heldItem = nil }
        }
    }
    @ObservationIgnored private var listsAsked = 0
    @ObservationIgnored private var listsStaleUpTo = 0
    /// The selected item after it left the list while something was typed for it: it stays on screen.
    private(set) var heldItem: SourceItem?
    public internal(set) var inboxChecked: Set<String> = []
    /// The selection that the app made by itself: the owner has not looked at it, so it is not marked seen.
    @ObservationIgnored private var inboxSelectedByApp: String?
    @ObservationIgnored public var inboxPause: @MainActor (Duration) async -> Void = { try? await Task.sleep(for: $0) }
    /// Whether the Inbox can be seen: not in a hidden, minimised or covered window. Set by the app.
    @ObservationIgnored public var inboxOnScreen: @MainActor () -> Bool = { true }
    /// Numbers the waits: a new one, or leaving the Inbox, ends the one before.
    @ObservationIgnored private var inboxWait = 0
    /// What `inbox.open` answered, by item: the list has only the short form of an item.
    private var openedDetails: [String: ItemDetail] = [:]
    public private(set) var openingItems: Set<String> = []
    /// Why the last reading of an item did not work.
    public private(set) var openErrors: [String: String] = [:]
    /// What had changed when the owner opened the item: opening marks it seen, and Core then forgets it.
    public private(set) var openedChanges: [String: [String]] = [:]
    private var openRequests: [String: Int] = [:]
    private var watchedItem: (id: String, signature: ItemSignature)?
    /// False once this Core said it cannot open items; asked again after a new connection.
    private var openSupported = true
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

    private func used(_ id: String) {
        guard recentAgents.first != id else { return }
        recentAgents = Array(([id] + recentAgents.filter { $0 != id }).prefix(12))
    }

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
        pulls.supported = caps.contains(Capabilities.pulls)
        search.supported = caps.contains(Capabilities.search)
        progressSupported = caps.contains(Capabilities.progress)
        ticketChecks.supported = caps.contains(Capabilities.ticketCheck)
        teach.supported = caps.contains(Capabilities.teach)
        attachmentsSupported = caps.contains(Capabilities.attachments)
        circlesSupported = caps.contains(Capabilities.circles)
        collisions.supported = caps.contains(Capabilities.collisions)
        if collisions.supported { Task { await collisions.load() } }
        copies.supported = caps.contains(Capabilities.copies)
        takeInstruments(caps)
        aws.supported = caps.contains(Capabilities.awsInbox)
        if aws.supported { Task { await aws.load() } }
        boards.supported = caps.contains(Capabilities.jiraBoards)
        boards.movesSupported = boards.supported && caps.contains(Capabilities.boardMoves)
        if boards.supported { Task { await boards.load() } }
        else if route == .boards { route = .inbox }
        calendar.supported = caps.contains(Capabilities.calendar)
        calendar.holdSupported = caps.contains(Capabilities.hold)
        if calendar.supported { Task { await calendar.load() } }
        if calendar.holdSupported { Task { await calendar.loadHold() } }
        limits.supported = caps.contains(Capabilities.limits)
        if limits.supported { Task { await limits.load() } }
        engineSwitch.supported = caps.contains(Capabilities.engineSwitch)
        plan.supported = caps.contains(Capabilities.plan)
        if plan.supported { Task { await plan.connected() } }
        else if route == .plan { route = .inbox }
        takeReach(caps)
        servers.savedSupported = caps.contains(Capabilities.savedServers)
        routines.supported = caps.contains(Capabilities.routines)
        if routines.supported { Task { await routines.load() } }
        else if route == .routines { route = .inbox }
        Task { await servers.savedChanged() }
        launcherSupported = caps.contains(Capabilities.launcher)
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

    private func leftInstruments() {
        seen.leave()
        toolbox.forgetProblems()
        accounts.forgetProblems()
        bundles.forgetProblems()
    }

    private func takeInstruments(_ caps: some Collection<String>) {
        branches.supported = caps.contains(Capabilities.branches)
        seen.supported = caps.contains(Capabilities.filesSeen)
        toolbox.supported = caps.contains(Capabilities.toolbox)
        running.supported = caps.contains(Capabilities.running)
        bundles.supported = caps.contains(Capabilities.bundles)
        accounts.supported = caps.contains(Capabilities.account)
        instrumentsKnown = true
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
        return sessions.filter { [.running, .preparing].contains($0.state) }
    }

    /// Plain terminals with a live shell, told by the app: Core does not know them.
    public var openTerminalCount = 0

    /// What to ask before the app goes away; nil when nothing would be lost.
    public func quitQuestion(reason: QuitReason) -> QuitQuestion? {
        let working = workingAgents
        guard !working.isEmpty || openTerminalCount > 0 else { return nil }
        return QuitQuestion(reason: reason, agents: working.map { title(for: $0) }, terminals: openTerminalCount)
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
    let notifier: any Notifying
    private var tasks: [Task<Void, Never>] = []
    private var toastTask: Task<Void, Never>?

    private let viewStateStore: (any ViewStateStoring)?
    private var restoring = false
    private var routeNeedsCheck = false

    public init(client: CoreClient, notifier: any Notifying, viewState: (any ViewStateStoring)? = nil,
                appVersion: String? = nil, relaunchRecord: (any UpdateRelaunchRecording)? = nil, restartGrace: Duration = .seconds(90),
                terminalClientId: String = UUID().uuidString) {
        self.terminalClientId = terminalClientId
        jqlTest = JqlTest(client: client)
        self.appVersion = appVersion
        self.relaunchRecord = relaunchRecord
        self.restartGrace = restartGrace
        self.client = client
        self.usage = UsageModel(client: client)
        self.machine = MachineModel(client: client)
        self.workers = WorkersModel(client: client)
        self.toolFiles = ToolFilesModel(client: client)
        self.notifier = notifier
        self.viewStateStore = viewState
        usage.changed = { [unowned self] in persist() }
        machine.changed = { [unowned self] in persist() }
        bundles.changed = { [unowned self] in persist() }
        plan.changed = { [unowned self] in persist() }
        engineSwitch.changed = { [unowned self] in persist() }
        boards.changed = { [unowned self] in persist() }
        if let saved = viewState?.load() { apply(saved) }
        itemActions.store = self
        templates.store = self
        ticketChecks.store = self
        teach.store = self
        tells.store = self
        collisions.store = self
        limits.store = self
        engineSwitch.store = self
        aws.attach(self)
        calendar.attach(self)
        boards.store = self
        plan.store = self
        timeline.store = self
        tunnels.store = self
        servers.store = self
        routines.store = self
        logReader.store = self
        copies.store = self
        branches.store = self
        seen.store = self
        toolbox.store = self
        running.store = self
        bundles.store = self
        accounts.store = self
    }

    private func apply(_ s: ViewState) {
        restoring = true
        route = Route(saved: s.route)
        inboxSource = s.inboxSource.flatMap(SourceKind.init(rawValue:))
        plan.wanted = s.planAgent
        inboxUnseenOnly = s.inboxUnseenOnly
        includeDismissed = s.includeDismissed
        var f = ExtensionFilter()
        f.agent = s.extensionAgent.flatMap(AgentKind.init(rawValue:))
        f.kind = s.extensionKind.flatMap(ExtensionKind.init(rawValue:))
        f.scope = s.extensionScope.flatMap(ExtensionScope.init(rawValue:))
        f.text = s.extensionText
        extensionFilter = f
        sidebarWidth = s.sidebarWidth
        recentAgents = s.recentAgents ?? []
        agentGrouping = s.agentGrouping.flatMap(AgentGrouping.init(rawValue:)) ?? .state
        usage.days = s.usageDays ?? usage.days
        usage.metric = s.usageMetric.flatMap(UsageMetric.init(rawValue:)) ?? usage.metric
        usage.grouping = s.usageGrouping.flatMap(UsageGrouping.init(rawValue:)) ?? usage.grouping
        if let column = s.usageSortColumn.flatMap(UsageColumn.init(rawValue:)) { usage.sort = UsageSort(column: column, ascending: s.usageSortAscending ?? false) }
        machine.period = s.machinePeriod.flatMap(MachinePeriod.init(rawValue:)) ?? machine.period
        toolsSection = s.toolsSection.flatMap(ToolsSection.init(rawValue:)) ?? toolsSection
        bundles.restore(toTell: s.bundlesToTell ?? [], untold: s.bundlesUntold ?? [])
        engineSwitch.restore(toldEngines: s.enginesTold ?? [])
        boards.restore(assignees: s.boardAssignees ?? [:])
        restoring = false
        if case .agent = route { routeNeedsCheck = true }
    }

    private func persist() {
        guard !restoring, let store = viewStateStore else { return }
        var s = ViewState()
        s.route = route.saved
        s.inboxSource = inboxSource?.rawValue
        s.planAgent = plan.wanted
        s.inboxUnseenOnly = inboxUnseenOnly
        s.includeDismissed = includeDismissed
        s.extensionAgent = extensionFilter.agent?.rawValue
        s.extensionKind = extensionFilter.kind?.rawValue
        s.extensionScope = extensionFilter.scope?.rawValue
        s.extensionText = extensionFilter.text
        s.sidebarWidth = sidebarWidth
        s.recentAgents = recentAgents
        s.agentGrouping = agentGrouping.rawValue
        s.usageDays = usage.days
        s.usageMetric = usage.metric.rawValue
        s.usageGrouping = usage.grouping.rawValue
        s.usageSortColumn = usage.sort.column.rawValue
        s.usageSortAscending = usage.sort.ascending
        s.machinePeriod = machine.period.rawValue
        s.toolsSection = toolsSection.rawValue
        (s.bundlesToTell, s.bundlesUntold) = bundles.owed
        s.enginesTold = engineSwitch.toldEngines
        s.boardAssignees = boards.savedAssignees
        store.save(s)
    }

    /// After the first load: if the restored agent no longer exists, show the first one waiting on me.
    private func reconcileRoute() {
        guard routeNeedsCheck else { return }
        routeNeedsCheck = false
        if case .agent(let id) = route, session(id) == nil {
            // One that asks before one that only finished its turn.
            route = waitingSessions.first.map { .agent($0.id) } ?? .inbox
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
                if state == .connected { self.openSupported = true; self.endRestartWait(); await self.reloadAll() }
                else { self.instrumentsKnown = false; self.copies.connectionLost(); self.beginRestartWaitIfInstalling() }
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
    /// The number on the Dock and in the menu bar: what Questions lists, so never a finished turn.
    public var waitingCount: Int { openQuestions.count }

    /// Every agent waiting for the owner, the finished ones below those that ask.
    public var waitingSessions: [Session] { askingFirst(sessions.filter { $0.state == .waitingOnMe }) }
    private func askingFirst(_ list: [Session]) -> [Session] {
        list.filter { !$0.isFinishedTurn } + list.filter(\.isFinishedTurn)
    }

    public func session(_ id: String) -> Session? { sessions.first { $0.id == id } }
    /// What is typed or attached in an open sheet, one sentence by sheet.
    @ObservationIgnored private var sheetWork: [UUID: String] = [:]
    /// nil: nothing of this sheet would be lost.
    public func keepTyped(_ sentence: String?, of sheet: UUID) { sheetWork[sheet] = sentence }
    /// An open sheet holds something typed or attached.
    public var hasTypedSheet: Bool { !sheetWork.isEmpty }

    /// What quitting would lose, one sentence each.
    public var unsavedWork: [String] {
        var out: [String] = []
        if toolFiles.isDirty, let title = toolFiles.current?.file.title { out.append("\(title) is not saved.") }
        for row in templates.rows where row.unsaved && row.template != AgentTemplate(name: "", firstPrompt: "") {
            out.append(row.template.name.isEmpty ? "A new template is not saved." : "The template “\(row.template.name)” is not saved.")
        }
        if itemActions.hasTypedText { out.append("A comment you typed is not sent.") }
        if ticketChecks.typed.contains(where: { sourceItem($0) != nil }) { out.append("A question for a ticket is not sent.") }
        if tells.hasTyped { out.append("Words for an agent are not sent.") }
        if teach.hasTypedLines { out.append("A line for your agents is not added.") }
        out += Set(sheetWork.values).sorted()
        return out
    }

    public func sourceItem(_ id: String?) -> SourceItem? {
        id.flatMap { id in inbox.first { $0.id == id } ?? (heldItem?.id == id ? heldItem : nil) }
    }

    public func agents(in group: AgentGroup) -> [Session] {
        let found = sessions.filter { AgentGroup($0.state) == group && matchesSearch($0) }
        return group == .waitingOnMe ? askingFirst(found) : found
    }

    public func matchesSearch(_ s: Session) -> Bool {
        let q = searchText.trimmingCharacters(in: .whitespaces).lowercased()
        if q.isEmpty { return true }
        let item = sourceItem(s.sourceItemId)
        return [s.name, s.branch ?? "", item?.externalId ?? "", item?.readableId ?? "", s.id].contains { $0.lowercased().contains(q) }
    }

    public func matchesSearch(_ i: SourceItem) -> Bool {
        let q = searchText.trimmingCharacters(in: .whitespaces).lowercased()
        return q.isEmpty || [i.title, i.externalId, i.readableId, i.body].contains { $0.lowercased().contains(q) }
    }

    /// The items the inbox page lists: its source and unseen filters and the search applied.
    public var shownInbox: [SourceItem] { inbox.filter(isListed) }
    /// The sources the Inbox filters by. A Core from before Yumdrake lists no such login, and has no runs.
    public var filterSources: [SourceKind] {
        settings.enabledSources.filter { $0 != .yumdrake || knowsYumdrake }
    }
    private var knowsYumdrake: Bool { connector(ConnectorService.yumdrake.rawValue) != nil }
    /// What an Inbox with no source on says, and one with nothing in it. They name what this Core has.
    public var noSourcesWords: String {
        if !knowsYumdrake && !aws.supported { return "Turn on Jira, GitHub or Slack in Settings and the items assigned to you will show up here." }
        let names = ["Jira", "GitHub", "Slack"] + (knowsYumdrake ? ["Yumdrake"] : []) + (aws.supported ? ["AWS"] : [])
        let what = ["assigned tickets", "review requests", "marked Slack messages"]
            + (knowsYumdrake ? [yumdrakeWords(own: "your failed runs", everyone: "failed runs")] : []) + (aws.supported ? ["alarms", "unusual costs"] : [])
        return "Enable \(Self.joined(names, "or")) in Settings to see \(Self.joined(what, "and")) here."
    }
    public var emptyInboxWords: String {
        let what = ["New tickets", "pull requests", "marked Slack messages"]
            + (knowsYumdrake ? [yumdrakeWords(own: "your failed Yumdrake runs", everyone: "failed Yumdrake runs")] : []) + (aws.supported ? ["AWS alarms and unusual costs"] : [])
        return "\(Self.joined(what, "and")) appear here after the next poll (every \(settings.pollIntervalSeconds) seconds)."
    }
    /// The Yumdrake words name whose runs are listed: only the owner's, or those of everybody once the setting is on.
    private func yumdrakeWords(own: String, everyone: String) -> String {
        settings.yumdrakeEveryone == true ? everyone : own
    }
    /// "a, b and c"
    private static func joined(_ words: [String], _ last: String) -> String {
        "\(words.dropLast().joined(separator: ", ")) \(last) \(words.last ?? "")"
    }
    private func isListed(_ item: SourceItem) -> Bool {
        (inboxSource == nil || item.source == inboxSource) && (!inboxUnseenOnly || !item.seen) && matchesSearch(item)
    }

    /// "Dismiss all". The ids are taken now, so an item that arrives while the question is open is not dismissed.
    /// `nil` when nothing shown can be dismissed.
    public func dismissAllQuestion() -> ConfirmationQuestion? {
        dismissQuestion(shownInbox.filter { !$0.dismissed }.map(\.id))
    }

    /// The same question for items that were picked.
    public func dismissQuestion(_ ids: [String]) -> ConfirmationQuestion? {
        let ids = ids.filter { sourceItem($0)?.dismissed == false }
        guard !ids.isEmpty else { return nil }
        return ConfirmationQuestion(
            title: "Dismiss \(ids.count) \(ids.count == 1 ? "item" : "items")?",
            message: "Only the items shown now are dismissed. You can still see them with Show dismissed.",
            buttons: [
                // Destructive: Return does not press it, Escape cancels.
                ConfirmationButton(title: "Dismiss", role: .destructive) { [weak self] in Task { await self?.dismissAll(ids) } },
                ConfirmationButton(title: "Cancel", role: .cancel) {},
            ])
    }

    /// Short label for an agent: the ticket key when sourced, else the id.
    public func key(for s: Session) -> String { sourceItem(s.sourceItemId)?.readableId ?? AgentKey.fallback(forId: s.id) }

    /// The agent's name without a leading copy of its key.
    public func title(for s: Session) -> String {
        let item = sourceItem(s.sourceItemId)
        // A run's `external_id` names server and user, which no agent is called after.
        // An alarm may be named "alarm-…": its name is never cut.
        let key = item.map { $0.source == .yumdrake ? $0.readableId : $0.source == .aws ? "" : $0.externalId }
        return AgentTitle.display(name: s.name, key: key ?? AgentKey.fallback(forId: s.id))
    }

    // MARK: Loading and events

    public func reloadAll() async {
        async let s = try? client.listSessions()
        async let i = try? client.listInbox(includeDismissed: includeDismissed)
        async let h = try? client.listHosts()
        async let c = try? client.listCredentials()
        async let r = try? client.listRepos()
        async let st = try? client.getSettings()
        let (sv, iv, hv, cv, rv, stv) = await (s, i, h, c, r, st)
        if let sv { sessions = sv; sv.forEach { noteProgress($0) } }
        if let iv { inbox = iv }
        if let hv { hosts = hv }
        if let cv { credentials = cv }
        if let rv { repos = rv }
        if let stv { settings = stv }
        if sv != nil && iv != nil && stv != nil { listsLoaded = true }
        await reloadProjects()
        await templates.reload()
        ticketChecks.reset()
        teach.reload()
        await reloadConnectors()
        await reloadUpdates()
        await probeRemoveSupport()
        await probeAnswerSupport()
        await detectDirectTerminal()
        kindsLoad?.cancel()
        kindsLoad = Task { [weak self] in await self?.loadAgentKinds() }
        hasLoaded = true
        reconcileRoute()
        // On its own: Core starts the claude and codex programs for these lists, which can take long.
        extensionsLoad?.cancel()
        extensionsLoad = Task { [weak self] in await self?.reloadExtensions() }
        await refreshUsage()
    }

    public func reloadProjects() async {
        do { take(try await client.listProjects()) }
        catch let e as CoreError where e.isMethodNotFound { projectsSupported = false; projectColors = [:] }
        catch {}
    }

    private func take(_ projects: [Project]) {
        projectsSupported = true
        projectColors = Dictionary(projects.compactMap { p in p.color.map { (p.path, $0) } }, uniquingKeysWith: { a, _ in a })
    }

    public func setColor(_ color: ProjectColor?, project path: String) async {
        if let projects = await run({ try await client.setProjectColor(path, color) }) { take(projects) }
    }

    public func setPinned(_ id: String, _ pinned: Bool) async {
        apply(await run { try await client.pinSession(id, pinned) })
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
        let updated = await run { try await client.setExtensionEnabled(e.id, enabled: enabled) }
        guard let updated else { return false }
        if let i = extensions.firstIndex(where: { $0.id == updated.id }) { extensions[i] = updated }
        extensionChanged("\(e.name) turned \(enabled ? "on" : "off")")
        return true
    }
    public func installPlugin(_ p: AvailablePlugin) async -> Bool {
        let installed = await run { try await client.installPlugin(agent: p.agent, name: p.name, marketplace: p.marketplace) }
        guard installed != nil else { return false }
        await reloadExtensions()
        extensionChanged("\(p.name) installed")
        return true
    }
    public func updateExtension(_ e: Extension) async -> Bool {
        let updated = await run { try await client.updateExtension(e.id) }
        guard let updated else { return false }
        if let i = extensions.firstIndex(where: { $0.id == updated.id }) { extensions[i] = updated }
        extensionChanged("\(e.name) updated")
        return true
    }
    public func removeExtension(_ e: Extension) async -> Bool {
        let ok: Void? = await run { try await client.removeExtension(e.id) }
        guard ok != nil else { return false }
        await reloadExtensions()
        extensionChanged("\(e.name) removed")
        return true
    }
    public func addMarketplace(agent: AgentKind, source: String) async -> Bool {
        let m = await run { try await client.addMarketplace(agent: agent, source: source) }
        guard m != nil else { return false }
        await reloadExtensions()
        return true
    }
    public func removeMarketplace(_ m: Marketplace) async -> Bool {
        let ok: Void? = await run { try await client.removeMarketplace(agent: m.agent, name: m.name) }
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
        persist()  // the open screen is restored by the new instance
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

    /// For snapshots and previews only: shows these cards without asking Core.
    public func previewConnectors(_ list: [ConnectorStatus]) {
        asked += 1
        connectorsAt = asked
        connectors = list
        connectorsSupported = true
        dropUnknownFilter()
    }

    public func reloadConnectors() async {
        asked += 1
        let mine = asked
        do {
            let list = try await client.listConnectors()
            guard mine > connectorsAt else { return }
            connectorsAt = mine
            connectors = list
            connectorsSupported = true
            dropUnknownFilter()
        } catch let e as CoreError where e.isMethodNotFound {
            guard mine > connectorsAt else { return }
            connectorsAt = mine
            connectors = []
            connectorsSupported = false
            dropUnknownFilter()
        } catch {}
    }

    /// A saved "Yumdrake" filter would leave the list of a Core without it empty. Only for a list that was read.
    private func dropUnknownFilter() {
        if inboxSource == .yumdrake && !knowsYumdrake { inboxSource = nil }
    }

    public func reloadSettings() async {
        asked += 1
        let mine = asked
        guard let new = try? await client.getSettings(), mine > settingsAt else { return }
        settingsAt = mine
        settings = new
    }

    public func refreshUsage() async {
        if let u = try? await client.usageSummary() { usageToday = u }
    }

    public func reloadInbox() async {
        listsAsked += 1
        let mine = listsAsked
        // Answers can overtake each other, and one asked for before a dismissal would bring the item back.
        if let iv = try? await client.listInbox(includeDismissed: includeDismissed), mine > listsStaleUpTo {
            listsStaleUpTo = mine
            inbox = iv; followSummaries(); readAgainIfChanged()
        }
    }

    func apply(_ event: Event) {
        switch event {
        case .sessionChanged(let s):
            if let question = s.question { questions.published(s.id, question.id) }
            upsert(s)
            if directTerminal { starter.sawEvent(s, now: Date()); pumpTerminalStarts() }
        case .terminalWanted(let id):
            guard directTerminal else { return }
            starter.want(id)
            pumpTerminalStarts()
        case .sessionRemoved(let id):
            boards.sessionChanged(session(id), nil)
            if pulls.supported { withdrawPullNotices(id, all: true) }
            if directTerminal { terminalEnded(id) }
            dropFromList([id])
            bundles.forget(id)
            servers.forget(id)
        case .inboxChanged: Task { await reloadInbox() }
        case .extensionsChanged: Task { await reloadExtensions() }
        case .projectsChanged: Task { await reloadProjects() }
        case .pullRequestChanged(let view):
            pulls.take(view)
            withdrawPullNotices(view.sessionId)
        case .searchIndexChanged(let status): searchIndexChanged(status)
        case .templatesChanged: Task { await templates.reload() }
        case .copiesChanged(let new): copies.take(new)
        case .collisionsChanged: Task { await collisions.load() }
        case .planChanged: Task { await plan.load() }
        case .tunnelsChanged: Task { await tunnels.changed() }
        case .serversChanged(let id): Task { await servers.changed(id) }
        case .savedServersChanged: Task { await servers.savedChanged() }
        case .routinesChanged: Task { await routines.load() }
        case .logChanged(let file): logReader.take(file)
        case .logFilterChanged(let id, let filter): logReader.take(filter, of: id)
        case .limitsChanged(let new): limits.take(new)
        case .branchesChanged: branches.changed()
        case .runningChanged: running.changed()
        case .toolboxChanged(let id): toolbox.changed(id)
        case .bundleChanged(let id, let bundle): bundles.take(id, bundle)
        case .terminalType(let request): typeAfterLimit(request)
        case .ticketCheckChanged(let check): ticketChecks.take(check)
        case .teachChanged(let project, let open): teach.changed(project, open: open)
        case .connectorsChanged: Task { await reloadConnectors(); await reloadSettings(); await aws.load() }
        case .boardsChanged: Task { await boards.load() }
        case .calendarChanged: Task { await calendar.load() }
        case .holdChanged: Task { await calendar.loadHold() }
        case .hostChanged(let h):
            if let i = hosts.firstIndex(where: { $0.name == h.name }) { hosts[i] = h } else { hosts.append(h) }
        case .updateChanged(let status):
            if updatesSupported != false { updatesSupported = true; updateStatus = status; updateEvents += 1 }
        case .notice(let kind, let title, let body, let sessionId, let connector, let questionId):
            if let sessionId, questions.supported, kind == .waitingOnYou || kind == .agentFinished {
                Task { await postAsk(sessionId: sessionId, questionId: questionId, kind: kind, title: title, body: body) }
            } else {
                notifier.post(kind: kind, title: title, body: body, sessionId: sessionId, connector: connector)
            }
        }
    }

    /// A session asked for by its id.
    func take(_ s: Session) { upsert(s) }

    /// The agent made for an item: the item has it at once, before the list says so.
    func took(_ session: Session, for item: String) {
        upsert(session)
        if let i = inbox.firstIndex(where: { $0.id == item }) { inbox[i].sessionId = session.id }
        listsStaleUpTo = listsAsked
        inboxChecked.remove(item)
    }

    public func progress(of id: String) -> AgentProgress {
        if let known = progressByAgent[id] { return known }
        let new = AgentProgress(session(id)?.progress)
        progressByAgent[id] = new
        return new
    }

    private func noteProgress(_ s: Session) {
        let box = progress(of: s.id)
        if box.now != s.progress { box.now = s.progress }
        let has = s.progress?.hasList == true
        if has != agentsWithList.contains(s.id) {
            if has { agentsWithList.insert(s.id) } else { agentsWithList.remove(s.id) }
        }
    }

    func upsert(_ s: Session) {
        noteProgress(s)
        boards.sessionChanged(session(s.id), s)
        if let i = sessions.firstIndex(where: { $0.id == s.id }) {
            // Every hook event of a working agent moves its last activity. Nothing shown depends on it, and a
            // change of `sessions` redraws the readers of every agent, so it goes to a side table.
            activity[s.id] = (s.lastEventAt, s.lastMessage)
            if sessions[i].ignoringActivity == s.ignoringActivity { return }
            sessions[i] = s
            questionEnded(s.id)
        } else { sessions.append(s); activity[s.id] = (s.lastEventAt, s.lastMessage) }
    }

    /// When the agent last did anything, and what it said, without being observed (see `upsert`).
    @ObservationIgnored private var activity: [String: (at: Date?, message: String?)] = [:]
    public func lastActivity(of id: String) -> Date? { activity[id]?.at ?? session(id)?.lastEventAt }
    /// The last thing the agent said, without being observed (see `upsert`).
    public func lastMessage(of id: String) -> String? { activity[id].map(\.message) ?? session(id)?.lastMessage }
    // MARK: Navigation

    /// Shows an agent: its terminal, with `panel` over it when one is asked for.
    public func open(agent id: String, panel: AgentPanel? = nil) {
        route = .agent(id)
        self.panel = panel
    }

    /// The icon of a panel: opens it, switches to it, or closes the one it opened.
    public func toggle(_ panel: AgentPanel) {
        guard onScreenAgent != nil else { return }
        self.panel = self.panel == panel ? nil : panel
    }

    public func closePanel() { panel = nil }
    public func toggleFill() { if panel != nil { panelFilled.toggle() } }

    // MARK: The Inbox's selection

    func selectByApp(_ id: String?) {
        inboxSelectedByApp = id
        inboxSelection = id
    }

    public func selectInboxItemIfNone() {
        if sourceItem(inboxSelection) == nil { selectByApp((shownInbox.first { !$0.seen } ?? shownInbox.first)?.id) }
    }

    /// The picked rows that are on screen. Two or more of them take the place of the item.
    public var pickedItems: [SourceItem] { inboxChecked.isEmpty ? [] : shownInbox.filter { inboxChecked.contains($0.id) } }
    public var picksSeveral: Bool { pickedItems.count >= 2 }

    /// The item left the list and is only on screen for what is typed for it.
    public func isHeld(_ id: String) -> Bool { heldItem?.id == id && !inbox.contains { $0.id == id } }

    /// Typed, on its way, or being drafted: the app does not take the selection away from it.
    private func hasUnsent(_ id: String) -> Bool {
        !itemActions.text(id).trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || itemActions.sending[id] != nil || itemActions.drafting.contains(id)
            || ticketChecks.typed.contains(id) || ticketChecks.isSending(id)
    }

    private func holdIfTyping(_ before: [SourceItem]) {
        guard let id = inboxSelection, hasUnsent(id), !inbox.contains(where: { $0.id == id }),
              let item = before.first(where: { $0.id == id }) else { return }
        heldItem = item
    }

    /// Before items leave the list: when the selected one is among them, its neighbour takes the selection,
    /// as a selection of the app's own. It is listed here even when "Unseen only" no longer would.
    func moveOn(from gone: Set<String>) -> (from: String, to: String?)? {
        guard !includeDismissed, let id = inboxSelection, gone.contains(id), !hasUnsent(id) else { return nil }
        let list = inbox.filter { $0.id == id || (!gone.contains($0.id) && isListed($0)) }
        guard let at = list.firstIndex(where: { $0.id == id }) else { return nil }
        let neighbour = (list.dropFirst(at + 1).first ?? list.prefix(at).last)?.id
        selectByApp(neighbour)
        return (id, neighbour)
    }

    /// What was to leave stays after all.
    func comeBack(_ move: (from: String, to: String?)?) {
        if let move, inboxSelection == move.to { inboxSelection = move.from }
    }

    public func ownerClickedSelection() {
        guard !picksSeveral else { return }
        if let id = inboxSelection, id == inboxSelectedByApp { chooseInboxItem(id) }
    }

    /// Reads the selected item whole, which marks it seen. One that the app selected waits until it has stayed
    /// there, so that dismissing one after another reads none in between.
    public func showSelectedItem() async {
        inboxWait += 1
        guard !picksSeveral else { return closeItem() }
        guard let id = inboxSelection else { return }
        if id == inboxSelectedByApp {
            closeItem()
            guard await stayedSelected(id) else { return }
            inboxSelectedByApp = nil
        }
        await openItem(id)
    }

    /// True after 1.5 s in a row on screen; false once it was chosen, left or replaced.
    private func stayedSelected(_ id: String) async -> Bool {
        let wait = inboxWait, step = Duration.milliseconds(100)
        var onScreen = Duration.zero
        while onScreen < .milliseconds(1500) {
            await inboxPause(step)
            guard wait == inboxWait, id == inboxSelectedByApp else { return false }
            onScreen = inboxOnScreen() ? onScreen + step : .zero
        }
        return true
    }

    /// The owner picks an item, also by a click on the one that the app had selected.
    public func chooseInboxItem(_ id: String) {
        let untouched = id == inboxSelectedByApp
        inboxSelectedByApp = nil
        inboxChecked = []
        inboxSelection = id
        // The selection does not change then, so nothing else reads it.
        if untouched { Task { await openItem(id) } }
    }

    /// What a click on a notification shows.
    public func openFromNotice(kind: NoticeKind, sessionId: String?, connector: String? = nil, defaults: UserDefaults = .standard) {
        routingByItself = !wasInFront()
        defer { routingByItself = false }
        // Calendar and held notifications. Before a meeting the window is enough.
        if kind == .meetingSoon {}
        else if kind == .holdSummary { route = questions.supported ? .questions : .inbox }
        else if kind == .connectorRefused && connector == Capabilities.calendar { openSettings(.sources, in: defaults) }
        else if kind == .connectorRefused {
            focusedConnector = connector.flatMap(ConnectorService.init(rawValue:)) ?? sourceProblems.first?.service
            route = .settings
        }
        else if let sessionId, [.pullRequestChecks, .pullRequestReview, .pullRequestReady, .pullRequestMerged].contains(kind) {
            open(agent: sessionId, panel: .pull)
        }
        else if kind == .routineProposed, routines.supported { route = .routines; routines.showProposal(from: sessionId) }
        else if let sessionId, kind == .serverNeedsYou, servers.supported {
            open(agent: sessionId, panel: .servers)
        }
        else if let sessionId {
            open(agent: sessionId)
            if kind == .waitingOnYou, !questionOpen { toggleQuestion() }
        }
        else if kind != .updateAvailable { route = kind == .credentialUnavailable ? .settings : .inbox }
        onShowMainWindow?()
    }

    // MARK: Errors

    public func showToast(_ message: String, isError: Bool, copy: String? = nil) {
        let t = Toast(message: message, isError: isError, copy: copy)
        toast = t
        toastTask?.cancel()
        toastTask = Task { [weak self] in
            try? await Task.sleep(for: .seconds(copy == nil ? 5 : 20))
            if self?.toast?.id == t.id { self?.toast = nil }
        }
    }

    /// Runs an operation; failures become a toast (a cancellation stays silent).
    @discardableResult
    public func run<T>(_ operation: () async throws -> T) async -> T? {
        do { return try await operation() }
        catch CoreError.cancelledByUser { return nil }
        catch { showToast(error.localizedDescription, isError: true); return nil }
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

    public func retry(_ id: String) async { apply(await run { try await client.retrySession(id) }) }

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

    /// The item as the detail shows it: what the list says now, with everything that was read of it.
    public func shownItem(_ id: String?) -> SourceItem? {
        guard var item = sourceItem(id) else { return nil }
        if let detail = openedDetails[item.id] { item.detail = detail }
        return item
    }

    /// The owner looks at this item: it is read whole. What is there already stays on screen meanwhile.
    public func openItem(_ id: String) async {
        guard let item = sourceItem(id) else { return }
        // What had changed is shown for as long as the owner stays with the item.
        if !item.changes.isEmpty || watchedItem?.id != id { openedChanges[id] = item.changes.isEmpty ? nil : item.changes }
        watchedItem = (id, ItemSignature(item))
        setSeen(id)
        guard openSupported else { return await markSeenOnly(item) }
        await read(item)
    }

    /// Reads an item without saying that the owner looks at it, after a change of it that failed.
    func readAgain(_ id: String) async {
        guard openSupported, let item = sourceItem(id) else { return }
        await read(item)
    }

    private func read(_ item: SourceItem) async {
        let id = item.id
        let request = (openRequests[id] ?? 0) + 1
        openRequests[id] = request
        openingItems.insert(id)
        do {
            let answer = try await client.openItem(id)
            // A later request for this item has the newer answer.
            guard openRequests[id] == request else { return }
            openErrors[id] = answer.detailError
            keep(answer.item)
        } catch let e as CoreError where e.isMethodNotFound {
            openSupported = false
            await markSeenOnly(item)
        } catch {
            guard openRequests[id] == request else { return }
            openErrors[id] = error.localizedDescription
        }
        openingItems.remove(id)
    }

    /// An item as its service returned it after a change.
    func applyActed(_ answer: OpenedItem) {
        let id = answer.item.id
        // An item that was asked for before the change must not come back over it.
        openRequests[id] = (openRequests[id] ?? 0) + 1
        openingItems.remove(id)
        openErrors[id] = answer.detailError
        keep(answer.item)
        listsStaleUpTo = listsAsked
        if watchedItem?.id == id { watchedItem = (id, ItemSignature(answer.item)) }
        if answer.item.dismissed, !includeDismissed { inbox.removeAll { $0.id == id } }
        // The change was made but the item could not be read: read once more, so that chip and menu are right.
        if answer.detailError != nil {
            Task { [weak self] in
                await self?.inboxPause(.seconds(3))
                await self?.readAgain(id)
            }
        }
    }

    /// The detail of no item is on screen.
    public func closeItem() {
        watchedItem = nil
        inboxWait += 1
    }

    /// Has a Slack conversation read and summarized again.
    public func retrySummary(_ id: String) async {
        openErrors[id] = nil
        openedDetails[id]?.digest = Digest(.working)
        do {
            let answer = try await client.digestItem(id)
            keep(answer)
            if watchedItem?.id == id { watchedItem = (id, ItemSignature(answer)) }
        } catch {
            openErrors[id] = error.localizedDescription
        }
    }

    /// Puts an answer about one item in its place. It never brings back an item that left the list.
    private func keep(_ answer: SourceItem) {
        guard let i = inbox.firstIndex(where: { $0.id == answer.id }) else {
            // The one that is only held for what is typed for it.
            if heldItem?.id == answer.id {
                heldItem = answer
                if let detail = answer.detail, !detail.sections.isEmpty || !detail.actions.isEmpty { openedDetails[answer.id] = detail }
            }
            return
        }
        var item = answer
        item.dismissed = item.dismissed || inbox[i].dismissed
        // The short form of the answer has no sections: what was read before is not thrown away for it.
        if let detail = item.detail, !detail.sections.isEmpty || !detail.actions.isEmpty || openedDetails[item.id] == nil { openedDetails[item.id] = detail }
        inbox[i] = item
    }

    private func setSeen(_ id: String) {
        guard let i = inbox.firstIndex(where: { $0.id == id }), !inbox[i].seen else { return }
        inbox[i].seen = true
    }

    /// For a Core that cannot open an item.
    private func markSeenOnly(_ item: SourceItem) async {
        openingItems.remove(item.id)
        guard !item.seen else { return }
        if let updated = await run({ try await client.markSeen(item.id) }), let i = inbox.firstIndex(where: { $0.id == item.id }) { inbox[i] = updated }
    }

    /// The list knows where a summary stands. What was read of an item earlier must not say otherwise.
    private func followSummaries() {
        for item in inbox {
            guard let digest = item.detail?.digest, openedDetails[item.id] != nil else { continue }
            openedDetails[item.id]?.digest = digest
        }
    }

    /// The item on screen is read again when the list says that it changed, for example when its summary is ready.
    private func readAgainIfChanged() {
        guard let watched = watchedItem, let item = sourceItem(watched.id), ItemSignature(item) != watched.signature else { return }
        Task { await openItem(watched.id) }
    }

    public func markSeen(_ item: SourceItem) async {
        guard !item.seen else { return }
        if let updated = await run({ try await client.markSeen(item.id) }), let i = inbox.firstIndex(where: { $0.id == item.id }) { inbox[i] = updated }
    }
    public func dismiss(_ item: SourceItem) async {
        let move = moveOn(from: [item.id])
        guard let updated = await run({ try await client.dismissItem(item.id) }) else { return comeBack(move) }
        if includeDismissed, let i = inbox.firstIndex(where: { $0.id == item.id }) { inbox[i] = updated }
        else { inbox.removeAll { $0.id == item.id } }
        listsStaleUpTo = listsAsked
        if heldItem?.id == item.id { heldItem?.dismissed = true }
    }
    public func dismissAll(_ ids: [String]) async {
        let move = moveOn(from: Set(ids))
        guard await run({ try await client.dismissItems(ids) }) != nil else { return comeBack(move) }
        inboxChecked.subtract(ids)
        listsStaleUpTo = listsAsked
        await reloadInbox()
        if let held = heldItem, ids.contains(held.id) { heldItem?.dismissed = true }
    }
    /// Returns per-source errors from the refresh.
    public func refreshInbox() async -> [String] {
        let errors = await run { try await client.refreshInbox() } ?? []
        await reloadInbox()
        return errors
    }

    /// Saves what the draft changes, and only that (see `CoreSettings.changes`).
    public func saveSettings(_ new: CoreSettings) async -> Bool {
        var draft = new
        draft.jiraJql = ConnectorInput.jql(draft.jiraJql)
        // Core cannot tell an old value from a changed one, and an event can be late: the changes go on top of
        // what is stored now.
        let stored: CoreSettings
        do { stored = try await client.getSettings() } catch {
            // Settings from before the read would put back what another app changed: nothing is sent.
            settingsError = error.localizedDescription
            return false
        }
        var changes = draft.rebased(from: settings, onto: stored).changes(from: stored)
        // The calendar card saves `calendar` itself, from what is stored then.
        changes["calendar"] = nil
        guard !changes.isEmpty else {
            asked += 1
            settingsAt = asked
            settings = stored
            settingsError = nil
            return true
        }
        return await send(changes)
    }

    /// `settings.save` with these keys.
    func send(_ changes: [String: JSONValue]) async -> Bool {
        var refusal: String?
        let awsBefore = settings.aws
        let saved = await run {
            do {
                return try await hasConnect() ? client.saveSettings(changes: changes) : client.saveSettingsWhole(changes: changes)
            }
            catch { refusal = error.localizedDescription; throw error }
        }
        if let saved {
            asked += 1
            settingsAt = asked
            settings = saved
            settingsError = nil
            Task { await loadPrograms() }   // the answer can take seconds; the save is already done
            if changes["aws"] != nil, let new = saved.aws { aws.keep(saved: new, over: awsBefore ?? AwsSettings()) }
            Task { await aws.load() }
        } else if let refusal {
            settingsError = refusal
        }
        return saved != nil
    }

    /// Keeps the table it has when Core cannot say (an older Core): Claude Code and Codex. Another failure is tried
    /// again after 5 s, at most three times, while the connection lasts.
    public func loadAgentKinds(retriesLeft: Int = 3) async {
        do {
            let table = try await client.agentKinds()
            if !table.rows.isEmpty { agentKinds = table }
        } catch let e as CoreError where e.isMethodNotFound {
        } catch {
            guard retriesLeft > 0 else { return }
            try? await Task.sleep(for: .seconds(5))
            guard connection == .connected else { return }
            await loadAgentKinds(retriesLeft: retriesLeft - 1)
        }
    }

    /// Asks the host's programs again. Returns Core's words when the check failed (they are kept for the sheet), else nil.
    @discardableResult
    public func checkHost(_ name: String) async -> String? {
        do {
            hostChecks[name] = try await client.hostCheck(name)
            hostCheckErrors[name] = nil
            return nil
        } catch {
            let words = error.localizedDescription
            hostCheckErrors[name] = words
            return words
        }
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
    /// The refusal to show in the form, or nil when it was saved.
    public func saveCredential(_ form: CredentialForm) async -> String? {
        do {
            let saved = try await client.saveCredential(form.toSave, secret: form.secretToSend)
            if let i = credentials.firstIndex(where: { $0.name == saved.name }) { credentials[i] = saved } else { credentials.append(saved) }
            showToast("Agents get it when they are started or resumed.", isError: false)
            return nil
        } catch { return error.localizedDescription }
    }
    public func deleteCredential(_ name: String) async {
        let ok: Void? = await run { try await client.deleteCredential(name) }
        if ok != nil { credentials.removeAll { $0.name == name } }
    }
    public func addHost(name: String, sshTarget: String) async -> Bool {
        let h = await run { try await client.addHost(name: name, sshTarget: sshTarget) }
        guard let h else { return false }
        if !hosts.contains(where: { $0.name == h.name }) { hosts.append(h) }
        return true
    }
    public func saveHostPrograms(_ host: AgentHost) async -> Bool {
        let h = await run { try await client.saveHostPrograms(host) }
        guard let h else { return false }
        if let i = hosts.firstIndex(where: { $0.name == h.name }) { hosts[i] = h }
        return true
    }
    public func removeHost(_ name: String) async {
        let ok: Void? = await run { try await client.removeHost(name) }
        if ok != nil { hosts.removeAll { $0.name == name } }
    }
    /// The token is passed straight to Core and not stored.
    public func setConnectorToken(_ name: String, token: String) async -> Bool {
        let ok: Void? = await run { try await client.setConnectorToken(name, token: token) }
        if ok != nil { await reloadConnectors() }
        return ok != nil
    }
    public func connector(_ name: String) -> ConnectorStatus? { connectors.first { $0.name == name } }
    // MARK: Connector cards

    public func openConnectorForm(_ service: ConnectorService) {
        closeConnectorForm()
        let status = connector(service.rawValue)
        let saved = status?.configured == true
        let mode: ConnectorForm.Mode = !saved ? .connect : status?.state == .refused || status?.state == .incomplete ? .replace : .edit
        var form = ConnectorForm(service, mode: mode, hasSavedToken: saved, checks: status == nil || status?.state != nil)
        if service.isYumdrake { form = yumdrakeForm(service, checks: form.checks) }
        if service == .jira {
            form.site = ConnectorInput.site(settings.jiraBaseUrl)
            form.email = settings.jiraEmail
        }
        connectorForm = ConnectorFormModel(form, store: self)
    }

    /// One form for the two logins: it needs to know about both. Title and mode are the clicked one's.
    private func yumdrakeForm(_ pressed: ConnectorService, checks: Bool) -> ConnectorForm {
        let mine = connector(ConnectorService.yumdrake.rawValue), agents = connector(ConnectorService.yumdrakeAgents.rawValue)
        let clicked = pressed == .yumdrake ? mine : agents
        let mode: ConnectorForm.Mode = clicked?.configured != true ? .connect : clicked?.state == .refused || clicked?.state == .incomplete ? .replace : .edit
        var broken: Set<ConnectorField> = []
        if mine?.state == .refused { broken.insert(.token) }
        if agents?.state == .refused { broken.insert(.agentsToken) }
        var unsent: Set<ConnectorField> = []
        for (status, field) in [(mine, ConnectorField.token), (agents, .agentsToken)]
        where status?.state == .unchecked && status?.problem?.isEmpty == false { unsent.insert(field) }
        var form = ConnectorForm(pressed, mode: mode, hasSavedToken: mine?.configured == true, hasSavedAgentsToken: agents?.configured == true,
                                 broken: broken, unsent: unsent, savedSite: settings.yumdrakeUrl, checks: checks)
        form.site = settings.yumdrakeUrl
        return form
    }

    public func closeConnectorForm() {
        connectorForm?.close()
        connectorForm = nil
    }

    /// A current Core refuses a call without parameters, an older one does not know the method: asking changes nothing.
    private func hasConnect() async throws -> Bool {
        do { try await client.call("connectors.connect", params: [:]) }
        catch let e as CoreError where e.isMethodNotFound { return false }
        catch CoreError.rpc {}
        return true
    }

    /// `connectors.connect`; with a Core that does not have it, the calls there were before.
    func sendConnect(_ request: ConnectorRequest) async throws -> ConnectorStatus {
        do { return try await client.connectService(request) }
        catch let e as CoreError where e.isMethodNotFound {
            try Task.checkCancellation()
            if let token = request.token { try await client.setConnectorToken(request.name, token: token) }
            var new = try await client.getSettings()
            let before = new
            if let site = request.site { new.jiraBaseUrl = "https://\(site)" }
            if let email = request.email { new.jiraEmail = email }
            if let source = ConnectorService(rawValue: request.name)?.source, !new.enabledSources.contains(source) { new.enabledSources.append(source) }
            let changes = new.changes(from: before)
            if !changes.isEmpty { _ = try await client.saveSettingsWhole(changes: changes) }
            guard let entry = try await client.listConnectors().first(where: { $0.name == request.name }) else { throw e }
            return entry
        }
    }

    /// Core's answer after a change: the card shows it, and the site, email and switches it saved are taken over.
    func tookConnector(_ entry: ConnectorStatus) async {
        apply(entry)
        // The two Yumdrake logins share an address: a call about one can change the other.
        if ConnectorService(rawValue: entry.name)?.isYumdrake == true { await reloadConnectors() }
        await reloadSettings()
    }

    private func apply(_ entry: ConnectorStatus) {
        asked += 1
        connectorsAt = asked
        if let i = connectors.firstIndex(where: { $0.name == entry.name }) { connectors[i] = entry } else { connectors.append(entry) }
    }

    public func checkConnector(_ service: ConnectorService) async {
        let name = service.rawValue
        guard checkingConnectors.insert(name).inserted else { return }
        defer { checkingConnectors.remove(name) }
        if let entry = await run({ try await client.checkService(name) }) { apply(entry) }
    }

    /// Asked once before a token is deleted.
    public func disconnectQuestion(_ service: ConnectorService) -> ConfirmationQuestion {
        let message: String
        switch service {
        case .jira: message = "The token is deleted and Jira is turned off. Site, email and JQL are kept. Items in the Inbox stay."
        case .github, .slack: message = "The token is deleted and \(service.title) is turned off. Items in the Inbox stay."
        case .yumdrake: message = "Your token is deleted and failed runs leave the Inbox. Agents keep their own login."
        case .yumdrakeAgents: message = "The agents' token is deleted. Agents that are started or resumed from now on do not get it. The Inbox stays."
        case .onepassword: message = "The token is deleted."
        case .aws: message = "AWS is turned off. Nothing is deleted, and your AWS configuration is not changed."
        }
        let title: String
        switch service {
        case .yumdrake: title = "Disconnect Yumdrake (Inbox)?"
        case .yumdrakeAgents: title = "Disconnect Yumdrake (Agents)?"
        case .jira, .github, .slack, .onepassword, .aws: title = "Disconnect \(service.title)?"
        }
        return ConfirmationQuestion(title: title, message: message, buttons: [
            ConfirmationButton(title: "Disconnect", role: .destructive) { [weak self] in Task { await self?.disconnectConnector(service) } },
            ConfirmationButton(title: "Cancel", role: .cancel) {},
        ])
    }

    public func disconnectConnector(_ service: ConnectorService) async {
        guard let entry = await run({ try await client.disconnectService(service.rawValue) }) else { return }
        await tookConnector(entry)
    }

    public func saveRepo(_ repo: RepoConfig) async -> Bool {
        let saved = await run { try await client.saveRepo(repo) }
        guard let saved else { return false }
        if let i = repos.firstIndex(where: { $0.path == saved.path }) { repos[i] = saved } else { repos.append(saved) }
        return true
    }
}

/// What of an item in the list says that its details are out of date. Seeing it is no such change.
private struct ItemSignature: Equatable {
    var updatedAt: Date
    var title: String
    var body: String
    var status: String
    var chips: [ItemChip]
    var digest: Digest?
    init(_ item: SourceItem) {
        updatedAt = item.updatedAt; title = item.title; body = item.body; status = item.status
        chips = item.detail?.chips ?? []; digest = item.detail?.digest
    }
}

extension AppStore {
    /// The timeline, tunnels and the log reader. Also after a new connection: what was missed is read again.
    func takeReach(_ caps: [String]) {
        timeline.supported = caps.contains(Capabilities.timeline)
        tunnels.supported = caps.contains(Capabilities.tunnels)
        servers.supported = caps.contains(Capabilities.servers)
        logReader.supported = caps.contains(Capabilities.logs)
        if !timeline.supported, route == .timeline { route = .inbox }
        if !logReader.supported, route == .logs { route = .inbox }
        if tunnels.supported { Task { await tunnels.changed() } }
        if logReader.supported { Task { await logReader.refresh() } }
    }
}
