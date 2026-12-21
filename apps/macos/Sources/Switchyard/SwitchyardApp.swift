import AppKit
import SwiftUI
import SwitchyardKit

@MainActor @Observable
final class AppModel {
    let store: AppStore
    let terminals = TerminalRegistry()
    let notifier: SystemNotifier

    init() {
        let box = StoreBox()
        let notifier = SystemNotifier { action in
            Task { @MainActor in box.store?.handle(action) }
        }
        self.notifier = notifier
        let client = CoreClient(socketPath: CoreClient.defaultSocketPath())
        // Snapshot tours must not touch the real saved view. A scenario run names its own throwaway
        // defaults suite so quit-and-reopen can be checked without polluting it.
        let suite = ProcessInfo.processInfo.environment["SWITCHYARD_DEFAULTS_SUITE"].flatMap { UserDefaults(suiteName: $0) }
        let viewState: (any ViewStateStoring)? = suite.map { UserDefaultsViewStateStore(defaults: $0) }
            ?? (Snapshotter.directory != nil ? nil : UserDefaultsViewStateStore())
        store = AppStore(client: client, authenticator: TouchIDAuthenticator(), notifier: notifier, viewState: viewState)
        box.store = store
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
            guard let sessionId else { route = kind == .ssoLoginNeeded || kind == .credentialsExpiring ? .settings : .inbox; return }
            switch kind {
            case .planReady: open(agent: sessionId, tab: .plan)
            case .approvalNeeded: open(agent: sessionId, tab: .approvals)
            default: open(agent: sessionId)
            }
        }
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        NSApp.setActivationPolicy(.regular)
        NSApp.activate()
    }
    /// Quitting only detaches: the attach clients end, the agents keep running in their own sessions.
    var onTerminate: (@MainActor () -> Void)?
    func applicationWillTerminate(_ notification: Notification) { MainActor.assumeIsolated { onTerminate?() } }
    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { false }
}

@main
struct SwitchyardApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate
    @State private var model = AppModel()

    var body: some Scene {
        Window("Switchyard", id: "main") {
            RootView()
                .environment(model)
                .environment(model.store)
                .frame(minWidth: 960, minHeight: 600)
                .onAppear {
                    model.notifier.activate()
                    delegate.onTerminate = { model.terminals.detachAll() }
                }
                .task { await Snapshotter.run(model: model) }
        }
        .defaultSize(width: 1360, height: 860)
        .commands {
            CommandGroup(replacing: .newItem) {
                Button("New Agent") { model.store.showNewAgent = true }
                    .keyboardShortcut("n")
            }
        }

        MenuBarExtra {
            MenuBarView().environment(model).environment(model.store)
        } label: {
            MenuBarLabel().environment(model.store)
        }
        .menuBarExtraStyle(.window)
    }
}
