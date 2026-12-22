import AppKit
import Observation
import SwiftTerm
import SwiftUI
import SwitchyardKit

/// One live terminal per agent, running `yard attach <id>`. The view and its process are owned
/// by the registry, not by SwiftUI, so switching agents or tabs never restarts a terminal.
@MainActor @Observable
final class AgentTerminal: NSObject, LocalProcessTerminalViewDelegate {
    let agentId: String
    let view: LocalProcessTerminalView
    private(set) var exitCode: Int32?
    private(set) var exited = false
    private(set) var failure: String?

    /// Tests give each terminal its own yard instead of sharing the environment variable.
    private let yardOverride: String?

    init(agentId: String, yardOverride: String? = nil) {
        self.agentId = agentId
        self.yardOverride = yardOverride
        view = LocalProcessTerminalView(frame: NSRect(x: 0, y: 0, width: 800, height: 500))
        super.init()
        view.processDelegate = self
        // The terminal stays dark whatever the theme is: its scroller and selection follow this too.
        view.appearance = NSAppearance(named: .darkAqua)
        view.nativeBackgroundColor = Brand.nsCarbon
        view.nativeForegroundColor = Brand.nsOffWhite
        view.caretColor = Brand.nsOrange
        view.font = NSFont.monospacedSystemFont(ofSize: 13, weight: .regular)
        view.setAccessibilityLabel("Agent terminal")
        launch()
    }

    private var launchedAt = Date.distantPast
    private var quickExits = 0

    func launch() {
        launchedAt = Date()
        exited = false; exitCode = nil; failure = nil
        guard let yard = yardOverride ?? YardLocator.locate() else {
            failure = "The yard command was not found in the app bundle or on PATH."
            return
        }
        var environment = ProcessInfo.processInfo.environment
        environment["TERM"] = "xterm-256color"
        environment["COLORTERM"] = "truecolor"
        environment["SWITCHYARD_SOCKET"] = CoreClient.defaultSocketPath()
        view.startProcess(executable: yard, args: ["attach", agentId],
                          environment: environment.map { "\($0.key)=\($0.value)" }, execName: "yard")
    }

    private var restartDeadline = Date.distantPast

    /// The agent is about to be replaced by a restarted one in a new tmux session (approving a
    /// network approval does this). For the next while, whenever the attach ends it attaches again.
    func expectRestart() {
        restartDeadline = Date().addingTimeInterval(30)
        if exited { Task { try? await Task.sleep(for: .seconds(1)); self.relaunchIfDetached() } }
    }

    /// Attaches again if the attach command had ended, for example because it ran before Core had
    /// started the agent's tmux session. A live terminal is left alone.
    func relaunchIfDetached() { if exited { launch() } }

    func terminate() { if !exited && failure == nil { view.terminate() } }

    nonisolated func sizeChanged(source: LocalProcessTerminalView, newCols: Int, newRows: Int) {}
    nonisolated func setTerminalTitle(source: LocalProcessTerminalView, title: String) {}
    nonisolated func hostCurrentDirectoryUpdate(source: TerminalView, directory: String?) {}
    nonisolated func processTerminated(source: TerminalView, exitCode: Int32?) {
        Task { @MainActor in
            self.exitCode = exitCode
            self.exited = true
            // Core creates an agent before its tmux session exists, so an attach that fails at once
            // is tried again a few times instead of leaving the owner on "Terminal detached".
            if Date() < self.restartDeadline {
                try? await Task.sleep(for: .seconds(1))
                self.relaunchIfDetached()
            } else if exitCode != 0, Date().timeIntervalSince(self.launchedAt) < 5, self.quickExits < 6 {
                self.quickExits += 1
                try? await Task.sleep(for: .seconds(1))
                self.relaunchIfDetached()
            } else if Date().timeIntervalSince(self.launchedAt) >= 5 {
                self.quickExits = 0
            }
        }
    }
    nonisolated func processFailedToStart(source: TerminalView, error: LocalProcessError) {
        Task { @MainActor in
            self.failure = "Could not start yard: \(error)"
        }
    }
}

@MainActor
final class TerminalRegistry {
    private var terminals: [String: AgentTerminal] = [:]

    func existing(_ id: String) -> AgentTerminal? { terminals[id] }

    func terminal(for id: String) -> AgentTerminal {
        if let t = terminals[id] { return t }
        let t = AgentTerminal(agentId: id)
        terminals[id] = t
        return t
    }

    /// Ends every attach client. Agents live in their own sessions, so this never ends an agent.
    func detachAll() { terminals.values.forEach { $0.terminate() } }

    /// Ends the attach client of agents that no longer exist. The agents themselves live in tmux.
    func prune(keeping ids: Set<String>) {
        for (id, t) in terminals where !ids.contains(id) {
            t.terminate()
            terminals[id] = nil
        }
    }
}

/// Keeps the hosted terminal exactly the size of its area, including when the area is resized
/// from zero (autoresizing masks cannot grow a view that started with no size).
final class TerminalContainerView: NSView {
    var hosted: NSView? {
        didSet {
            guard hosted !== oldValue else { return }
            oldValue?.removeFromSuperview()
            if let hosted {
                hosted.autoresizingMask = []
                addSubview(hosted)
                needsLayout = true
            }
        }
    }
    override func layout() {
        super.layout()
        hosted?.frame = bounds
    }
}

/// Hosts an already-running terminal view. Updating swaps which terminal is shown; the previous
/// one is only detached, never closed.
struct TerminalHost: NSViewRepresentable {
    let terminal: AgentTerminal
    let focus: Bool

    func makeNSView(context: Context) -> TerminalContainerView {
        let container = TerminalContainerView()
        container.wantsLayer = true
        container.appearance = NSAppearance(named: .darkAqua)
        container.layer?.backgroundColor = Brand.nsCarbon.cgColor
        return container
    }

    func updateNSView(_ container: TerminalContainerView, context: Context) {
        container.hosted = terminal.view
        container.layoutSubtreeIfNeeded()
        if focus {
            DispatchQueue.main.async { terminal.view.window?.makeFirstResponder(terminal.view) }
        }
    }
}

/// The terminal plus an overlay for the cases where there is nothing to attach to.
struct TerminalPane: View {
    let terminal: AgentTerminal
    let session: Session

    var body: some View {
        ZStack {
            TerminalHost(terminal: terminal, focus: true)
            if let failure = terminal.failure {
                notice(icon: "exclamationmark.triangle", title: "Cannot open the agent terminal", detail: failure, action: nil)
            } else if terminal.exited {
                notice(icon: "bolt.slash", title: "Terminal detached",
                       detail: "The attach command exited (status \(terminal.exitCode.map(String.init) ?? "unknown")). The agent keeps running in its own session; reattach to continue.",
                       action: ("Reattach", { terminal.launch() }))
            }
        }
        .background(Brand.carbonBlack)
    }

    private func notice(icon: String, title: String, detail: String, action: (String, () -> Void)?) -> some View {
        VStack(spacing: 10) {
            Image(systemName: icon).font(.largeTitle).foregroundStyle(Brand.signalOrange)
            Text(title).font(.headline).foregroundStyle(Brand.offWhite)
            Text(detail).font(.callout).foregroundStyle(Brand.offWhite.opacity(0.75)).multilineTextAlignment(.center).frame(maxWidth: 420)
            if let action { Button(action.0, action: action.1).buttonStyle(SignalButtonStyle()) }
        }
        .padding(24)
        .background(RoundedRectangle(cornerRadius: 10).fill(Brand.graphite))
    }
}
