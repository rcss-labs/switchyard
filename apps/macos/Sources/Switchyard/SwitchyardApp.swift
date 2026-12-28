import AppKit
import SwiftUI
import SwitchyardKit

@MainActor @Observable
final class AppModel {
    let store: AppStore
    let terminals: TerminalRegistry
    let plainTerminals: PlainTerminalRegistry
    let notifier: SystemNotifier
    /// Opens what Spotlight or a `switchyard://` address asks for.
    let places: PlaceOpener
    @ObservationIgnored private var searchFeed: SearchIndexFeed?

    init(store: AppStore, terminals: TerminalRegistry) {
        self.store = store
        self.terminals = terminals
        plainTerminals = PlainTerminalRegistry(store: nil)
        notifier = SystemNotifier { _ in }
        places = PlaceOpener(store: store, writer: nil)
        connectAnswers()
    }

    /// The orange bar types into these terminals, and hears from them that the owner answered there.
    private func connectAnswers() {
        store.questions.terminal = { [terminals] id in terminals.existing(id) }
        terminals.onAnswerKey = { [store] id in store.ownerPressedAnswerKey(id) }
        terminals.passesKey = { [store] isRepeat in store.placeKeys.passes(isRepeat: isRepeat) }
        terminals.dialogOpen = { [store] id in store.dialogIsOpen(id) }
        terminals.takesFiles = { [store] in store.attachmentsSupported }
        terminals.onFiles = { [store] id, content in Task { await store.give(content, to: id) } }
    }

    /// Closes every terminal, of agents and the owner's own, all at the same time.
    func endTerminals(limit: Duration = TerminalProcesses.stopLimit) async {
        async let plain: Void = plainTerminals.endAll(limit: limit)
        await terminals.endAll(limit: limit)
        await plain
    }

    init() {
        // A held letter repeats, as in Terminal.app; macOS would offer accents instead. This cannot be set
        // for the terminals alone. Never stored, and a value the owner set for all apps is stronger.
        UserDefaults.standard.register(defaults: ["ApplePressAndHoldEnabled": false])
        terminals = TerminalRegistry()
        let box = StoreBox()
        let notifier = SystemNotifier { action in
            Task { @MainActor in box.store?.handle(action) }
        }
        self.notifier = notifier
        let client = CoreClient(socketPath: CoreClient.defaultSocketPath())
        // A scenario run names its own defaults suite, so its relaunch record stays out of the real one.
        let relaunchDefaults = ProcessInfo.processInfo.environment["SWITCHYARD_DEFAULTS_SUITE"].flatMap { UserDefaults(suiteName: $0) } ?? .standard
        // Snapshot tours must not touch the real saved view. A scenario run names its own throwaway
        // defaults suite so quit-and-reopen can be checked without polluting it.
        let suite = ProcessInfo.processInfo.environment["SWITCHYARD_DEFAULTS_SUITE"].flatMap { UserDefaults(suiteName: $0) }
        // Pictures an earlier run left. Not for a tour or a scenario, which run beside the owner's app.
        if suite == nil, Snapshotter.directory == nil { AttachedFiles.emptyPasted() }
        let viewState: (any ViewStateStoring)? = suite.map { UserDefaultsViewStateStore(defaults: $0) }
            ?? (Snapshotter.directory != nil ? nil : UserDefaultsViewStateStore())
        plainTerminals = PlainTerminalRegistry(store: suite.map { UserDefaultsPlainTerminalStore(defaults: $0) }
            ?? (Snapshotter.directory != nil ? nil : UserDefaultsPlainTerminalStore()))
        store = AppStore(client: client, notifier: notifier, viewState: viewState,
                         appVersion: AppVersion.current, relaunchRecord: UserDefaultsRelaunchRecord(defaults: relaunchDefaults))
        box.store = store
        // Nil in a run with made-up agents (the fake Core, scenarios, snapshots, tests).
        let index: SpotlightIndex? = SearchIndexFeed.mayIndex(environment: ProcessInfo.processInfo.environment,
                                                              bundleId: Bundle.main.bundleIdentifier) ? SpotlightIndex() : nil
        places = PlaceOpener(store: store, writer: index)
        // Direct terminals: Core offers a launch, this app creates the terminal (shown or not) and runs `yard run`.
        connectAnswers()
        terminals.clientId = store.terminalClientId
        store.startTerminal = { [terminals] id in terminals.start(id) }
        terminals.onEnded = { [store] id in store.terminalEnded(id) }
        terminals.onLiveChange = { [store] count in LiveRuns.set(count + store.openTerminalCount > 0) }
        plainTerminals.onLiveChange = { [store, terminals] count in
            store.openTerminalCount = count
            LiveRuns.set(count + terminals.liveCount > 0)
        }
        // A click on a notification brings the app to the front first: that is not "it was in front".
        let front = FrontWatch()
        store.wasInFront = { front.wasInFront }
        store.tunnels.openPage = { NSWorkspace.shared.open($0) }
        store.relaunchHandler = { [unowned self] in AppRelauncher.relaunch(self) }
        if let index {
            let keeper = SearchIndexKeeper(writer: index)
            store.searchKeeper = keeper
            searchFeed = SearchIndexFeed(store: store, keeper: keeper)
        }
        store.start()
    }
}

@MainActor private final class FrontWatch {
    private var since = ContinuousClock.now
    private var observer: (any NSObjectProtocol)?
    init() {
        observer = NotificationCenter.default.addObserver(forName: NSApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.since = .now }
        }
    }
    var wasInFront: Bool { NSApp.isActive && ContinuousClock.now - since > .seconds(1) }
}

@MainActor private final class StoreBox { weak var store: AppStore? }

extension AppStore {
    func handle(_ action: NotificationAction) {
        switch action {
        case .open(let sessionId, let kind, let connector):
            NSApp.activate()
            openFromNotice(kind: kind, sessionId: sessionId, connector: connector)
        case .answer(let notice, let reply):
            Task { await answerFromNotice(notice, reply) }
        }
    }
}

/// The client's own defaults. A scenario or snapshot run names its own throwaway suite.
enum ClientDefaults {
    static var current: UserDefaults {
        ProcessInfo.processInfo.environment["SWITCHYARD_DEFAULTS_SUITE"].flatMap { UserDefaults(suiteName: $0) } ?? .standard
    }
    static var theme: ThemePreference { ThemePreference.load(from: current) }
}

extension ThemePreference {
    /// The whole app follows: windows, sheets and the menu bar popover. The terminal takes Terminal.app's colours for it.
    @MainActor func apply() {
        NSApp.appearance = self == .system ? nil : NSAppearance(named: self == .dark ? .darkAqua : .aqua)
    }
}

/// While agents or the owner's terminals run in this app, macOS must not end it suddenly (no automatic or sudden termination), or their
/// programs would be killed without the chance to stop properly.
@MainActor
enum LiveRuns {
    private static var held = false
    static func set(_ live: Bool) {
        guard live != held else { return }
        held = live
        if live {
            ProcessInfo.processInfo.disableSuddenTermination()
            ProcessInfo.processInfo.disableAutomaticTermination("Agents are running")
        } else {
            ProcessInfo.processInfo.enableSuddenTermination()
            ProcessInfo.processInfo.enableAutomaticTermination("Agents are running")
        }
    }
}

/// Before the app: the uninstaller's one command must open no window and start no Core.
@main
enum SwitchyardMain {
    @MainActor static func main() {
        if CommandLine.arguments.contains("--clear-search-index") { SpotlightIndex.clearAndExit() }
        SwitchyardApp.main()
    }
}

struct SwitchyardApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model: AppModel
    @Environment(\.openWindow) private var openWindow

    init() {
        let model = AppModel()
        _model = State(initialValue: model)
        // Not when the window appears: the app can be asked to quit without one.
        delegate.connect(to: model)
        if BackgroundRun.isOn { Task { await Snapshotter.run(model: model) } }
    }

    var body: some Scene {
        Window("Switchyard", id: "main") {
            RootView()
                .environment(model)
                .environment(model.store)
                .frame(minWidth: 960, minHeight: 600)
                .onAppear {
                    ClientDefaults.theme.apply()
                    model.notifier.activate()
                }
                .task { await Snapshotter.run(model: model) }
        }
        .defaultLaunchBehavior(BackgroundRun.isOn ? .suppressed : .automatic)
        .defaultSize(width: 1360, height: 860)
        .commands {
            CommandGroup(after: .appInfo) {
                Button("Check for Updates…") {
                    NSApp.activate()
                    openWindow(id: "main")
                    Task { await model.store.checkForUpdates() }
                }
                .disabled(model.store.updatesSupported == false || model.store.connection != .connected || model.store.isCheckingForUpdates)
            }
            CommandGroup(replacing: .newItem) {
                Button("New Agent") { model.store.showNewAgent = true }
                    .keyboardShortcut("n")
            }
            CommandGroup(after: .sidebar) {
                GroupingPicker(store: model.store)
                Button("Jump to…") {
                    NSApp.activate()
                    openWindow(id: "main")
                    model.store.jumpShown.toggle()
                }
                .keyboardShortcut("k")
                .disabled(!model.store.hasLoaded)
                Button("Questions") {
                    NSApp.activate()
                    openWindow(id: "main")
                    model.store.route = .questions
                }
            }
        }

        MenuBarExtra(isInserted: .constant(!BackgroundRun.isOn)) {
            MenuBarView().environment(model).environment(model.store)
        } label: {
            MenuBarLabel().environment(model.store).environment(model)
        }
        .menuBarExtraStyle(.window)
    }
}
