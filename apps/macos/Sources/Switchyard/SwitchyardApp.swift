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
        let viewState: (any ViewStateStoring)? = suite.map { UserDefaultsViewStateStore(defaults: $0) }
            ?? (Snapshotter.directory != nil ? nil : UserDefaultsViewStateStore())
        store = AppStore(client: client, authenticator: TouchIDAuthenticator(), notifier: notifier, viewState: viewState,
                         appVersion: AppVersion.current, relaunchRecord: UserDefaultsRelaunchRecord(defaults: relaunchDefaults))
        box.store = store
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

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
    }
    /// Closes the terminals before the app goes away, so that their programs can end properly.
    var onTerminate: (@MainActor () async -> Void)?
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        MainActor.assumeIsolated {
            guard UnsavedEdits.mayQuit(verb: "Quit", gerund: "Quitting") else { return .terminateCancel }
            guard let onTerminate else { return .terminateNow }
            Task { @MainActor in
                await onTerminate()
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
                    delegate.onTerminate = { await model.terminals.endAll() }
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
