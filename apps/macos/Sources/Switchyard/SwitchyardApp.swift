import AppKit
import SwiftUI
import SwitchyardKit

@MainActor @Observable
final class AppModel {
    let store: AppStore
    let terminals: TerminalRegistry
    let notifier: SystemNotifier

    init(store: AppStore, terminals: TerminalRegistry) {
        self.store = store
        self.terminals = terminals
        notifier = SystemNotifier { _ in }
    }

    init() {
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
        let viewState: (any ViewStateStoring)? = suite.map { UserDefaultsViewStateStore(defaults: $0) }
            ?? (Snapshotter.directory != nil ? nil : UserDefaultsViewStateStore())
        store = AppStore(client: client, authenticator: TouchIDAuthenticator(), notifier: notifier, viewState: viewState,
                         appVersion: AppVersion.current, relaunchRecord: UserDefaultsRelaunchRecord(defaults: relaunchDefaults))
        box.store = store
        // Direct terminals: Core offers a launch, this app creates the terminal (shown or not) and runs `yard run`.
        terminals.clientId = store.terminalClientId
        store.startTerminal = { [terminals] id in terminals.start(id) }
        terminals.onEnded = { [store] id in store.terminalEnded(id) }
        terminals.onLiveChange = { count in LiveRuns.set(count > 0) }
        store.confirmQuit = { QuitDialog.ask($0) }
        store.relaunchHandler = { AppRelauncher.relaunch() }
        store.onAgentRestart = { [terminals] id in terminals.existing(id)?.expectRestart() }
        store.start()
    }
}

@MainActor private final class StoreBox { weak var store: AppStore? }

extension AppStore {
    func handle(_ action: NotificationAction) {
        switch action {
        case .decide(let sessionId, let decision):
            Task {
                let answered = await answerFromNotification(sessionId: sessionId, decision: decision)
                if !answered { NSApp.activate() }
            }
        case .open(let sessionId, let kind):
            NSApp.activate()
            if kind == .updateAvailable { onShowMainWindow?(); return }
            guard let sessionId else { route = kind == .ssoLoginNeeded || kind == .credentialsExpiring ? .settings : .inbox; return }
            switch kind {
            case .planReady: open(agent: sessionId, tab: .plan)
            case .approvalNeeded: open(agent: sessionId, tab: .approvals)
            default: open(agent: sessionId)
            }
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

/// The one question asked before the app goes away (Cmd+Q, the menu bar's Quit, a restart for an update,
/// logging out) while a global file has edits that are not saved. Closing the window does not quit the app
/// and keeps the edits in memory, so it needs no question.
@MainActor
enum UnsavedEdits {
    /// The name of the file with unsaved edits, if any. Set when the window appears.
    static var fileName: (() -> String?)?
    /// The owner already agreed to lose the edits for the restart in progress, so quitting does not ask again.
    static var discardAgreed = false

    /// True when the app may go away now: nothing is unsaved, or the owner chose to discard.
    static func mayQuit(verb: String, gerund: String) -> Bool {
        if discardAgreed { return true }
        guard let name = fileName?() else { return true }
        let alert = NSAlert()
        alert.messageText = "\(verb) with unsaved changes?"
        alert.informativeText = "\(name) has edits that are not saved. \(gerund) now loses them."
        alert.addButton(withTitle: "Keep Editing")
        alert.addButton(withTitle: "\(verb) and Discard")
        return alert.runModal() == .alertSecondButtonReturn
    }
}

/// Starts a second instance of this app bundle and quits the running one. The new instance restores
/// the open tabs; agents keep running in Core. Does nothing when not running from a .app bundle.
@MainActor
enum AppRelauncher {
    static func relaunch() {
        let url = Bundle.main.bundleURL
        guard url.pathExtension == "app" else { return }
        // Asked before the new instance starts, so keeping the edits does not leave two copies running.
        guard UnsavedEdits.mayQuit(verb: "Restart", gerund: "Restarting") else { return }
        UnsavedEdits.discardAgreed = true
        let configuration = NSWorkspace.OpenConfiguration()
        configuration.createsNewApplicationInstance = true
        NSWorkspace.shared.openApplication(at: url, configuration: configuration) { app, _ in
            // Quit only once the new instance exists, so a failed start leaves the app running.
            guard app != nil else { DispatchQueue.main.async { UnsavedEdits.discardAgreed = false }; return }
            DispatchQueue.main.async { NSApp.terminate(nil) }
        }
    }
}

/// While agents run in this app, macOS must not end it suddenly (no automatic or sudden termination), or their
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

/// The one question before working agents are stopped (Cmd+Q, the menu bar, an update): Cancel or go on.
@MainActor
enum QuitDialog {
    static func ask(_ question: QuitQuestion) -> Bool {
        let alert = NSAlert()
        alert.messageText = question.title
        alert.informativeText = question.message
        let go = alert.addButton(withTitle: question.confirmTitle)
        let cancel = alert.addButton(withTitle: "Cancel")
        cancel.keyEquivalent = "\u{1b}"
        _ = go
        return alert.runModal() == .alertFirstButtonReturn
    }
}

/// Why macOS asks the app to quit. Logout, restart and shutdown cannot wait for an answer.
enum QuitCause {
    case owner, system
    @MainActor static var current: QuitCause {
        guard let why = NSAppleEventManager.shared().currentAppleEvent?.attributeDescriptor(forKeyword: AEKeyword(kAEQuitReason))?.enumCodeValue else { return .owner }
        let system: [OSType] = [OSType(kAEShutDown), OSType(kAERestart), OSType(kAEReallyLogOut)]
        return system.contains(why) ? .system : .owner
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
    }
    /// Closes the terminals before the app goes away, so that their programs can end properly.
    var onTerminate: (@MainActor (QuitCause) async -> Void)?
    /// Asks, once, when agents are working: the question and whether the owner agreed.
    var mayStopAgents: (@MainActor () -> Bool)?
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        MainActor.assumeIsolated {
            let cause = QuitCause.current
            // Logout and shutdown cannot wait for an answer: nothing is asked, the agents are stopped correctly.
            if cause == .owner {
                guard UnsavedEdits.mayQuit(verb: "Quit", gerund: "Quitting") else { return .terminateCancel }
                guard mayStopAgents?() ?? true else { return .terminateCancel }
            }
            guard let onTerminate else { return .terminateNow }
            Task { @MainActor in
                await onTerminate(cause)
                sender.reply(toApplicationShouldTerminate: true)
            }
            return .terminateLater
        }
    }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
}

@main
struct SwitchyardApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()
    @Environment(\.openWindow) private var openWindow

    var body: some Scene {
        Window("Switchyard", id: "main") {
            RootView()
                .environment(model)
                .environment(model.store)
                .frame(minWidth: 960, minHeight: 600)
                .onAppear {
                    ClientDefaults.theme.apply()
                    model.notifier.activate()
                    delegate.mayStopAgents = { model.store.mayStopAgents(for: .quit) }
                    // Agents first stop the way their CLI expects (Core waits at most 10 s), then the terminals close.
                    // At logout and shutdown the whole wait is shorter than the 20 s the system gives.
                    delegate.onTerminate = { cause in
                        await model.store.stopAllRuns(reason: .appQuit, limit: cause == .system ? .seconds(8) : .seconds(10))
                        await model.terminals.endAll(limit: cause == .system ? .seconds(2) : .seconds(5))
                    }
                    UnsavedEdits.fileName = { model.store.toolFiles.isDirty ? model.store.toolFiles.current?.file.title : nil }
                }
                .task { await Snapshotter.run(model: model) }
        }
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
        }

        MenuBarExtra {
            MenuBarView().environment(model).environment(model.store)
        } label: {
            MenuBarLabel().environment(model.store).environment(model)
        }
        .menuBarExtraStyle(.window)
    }
}
