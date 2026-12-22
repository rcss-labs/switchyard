import AppKit
import Observation
import SwiftUI
import SwitchyardKit

/// One live terminal per agent. The view and its program are owned by the registry, not by SwiftUI,
/// so switching agents or tabs never restarts a terminal; a hidden one keeps running without drawing.
@MainActor @Observable
final class AgentTerminal {
    let agentId: String
    let view: GhosttyTerminalView
    private(set) var exitCode: Int32?
    private(set) var exited = false
    private(set) var failure: String?
    var processId: pid_t? { view.processId }

    /// What to run, asked at every start; nil when it cannot be found.
    private let program: @MainActor () -> TerminalProgram?

    init(agentId: String, program: (@MainActor () -> TerminalProgram?)? = nil) {
        self.agentId = agentId
        self.program = program ?? { YardLocator.locate().map { .attach(to: agentId, yard: $0) } }
        view = GhosttyTerminalView(frame: NSRect(x: 0, y: 0, width: 800, height: 500))
        view.onExit = { [weak self] status in self?.ended(status) }
        launch()
    }

    private var launchedAt = Date.distantPast
    private var quickExits = 0

    /// Set for good when the terminal is closed. A start that was due then does not happen.
    private var closed = false

    func launch() {
        guard !closed else { return }
        launchedAt = Date()
        exited = false; exitCode = nil; failure = nil
        guard let program = program() else {
            failure = "The yard command was not found in the app bundle or on PATH."
            return
        }
        if !view.start(program) { failure = "The terminal could not be started." }
    }

    /// Types text into the program.
    func send(_ text: String) { view.type(text) }

    private var restartDeadline = Date.distantPast

    /// The agent is about to be replaced by a restarted one in a new tmux session (approving a
    /// network approval does this). For the next while, whenever the attach ends it attaches again.
    func expectRestart() {
        restartDeadline = Date().addingTimeInterval(30)
        if exited { relaunchInASecond() }
    }

    /// Attaches again if the attach command had ended, for example because it ran before Core had
    /// started the agent's tmux session. A live terminal is left alone.
    func relaunchIfDetached() { if exited { launch() } }

    /// Closes the terminal. Returns when the program and everything it started here has ended.
    func end(limit: Duration = .seconds(5)) async {
        closed = true
        view.onExit = nil
        await view.end(limit: limit)
    }

    func terminate() { Task { await end() } }

    private func ended(_ status: Int32) {
        exitCode = status
        exited = true
        // Core creates an agent before its tmux session exists, so an attach that fails at once
        // is tried again a few times instead of leaving the owner on "Terminal detached".
        if Date() < restartDeadline {
            relaunchInASecond()
        } else if status != 0, Date().timeIntervalSince(launchedAt) < 5, quickExits < 6 {
            quickExits += 1
            relaunchInASecond()
        } else if Date().timeIntervalSince(launchedAt) >= 5 {
            quickExits = 0
        }
    }

    private func relaunchInASecond() {
        Task { try? await Task.sleep(for: .seconds(1)); self.relaunchIfDetached() }
    }
}

@MainActor
final class TerminalRegistry {
    private var terminals: [String: AgentTerminal] = [:]
    private let program: (@MainActor (String) -> TerminalProgram?)?

    /// `program` says what the terminal of an agent runs; `yard attach` without it.
    init(program: (@MainActor (String) -> TerminalProgram?)? = nil) { self.program = program }

    func existing(_ id: String) -> AgentTerminal? { terminals[id] }

    func terminal(for id: String) -> AgentTerminal {
        if let t = terminals[id] { return t }
        let t: AgentTerminal
        if let program { t = AgentTerminal(agentId: id, program: { program(id) }) } else { t = AgentTerminal(agentId: id) }
        terminals[id] = t
        return t
    }

    /// Closes every terminal, all at the same time.
    func endAll() async {
        let ending = terminals.values.map { terminal in Task { await terminal.end() } }
        terminals = [:]
        for task in ending { await task.value }
    }

    /// Closes the terminals of agents that no longer exist.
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
        TerminalContainerView()
    }

    func updateNSView(_ container: TerminalContainerView, context: Context) {
        let opened = container.hosted !== terminal.view
        container.hosted = terminal.view
        container.layoutSubtreeIfNeeded()
        guard focus else { return }
        DispatchQueue.main.async { Self.takeKeyboard(terminal.view, evenFromText: opened) }
        // The sidebar takes the keyboard itself a moment after a click or when the window appears.
        if opened { DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { Self.takeKeyboard(terminal.view, evenFromText: false) } }
    }

    /// Opening an agent moves the keyboard to its terminal. Afterwards a field the owner types in keeps it.
    private static func takeKeyboard(_ view: NSView, evenFromText: Bool) {
        guard let window = view.window, window.firstResponder !== view, evenFromText || !(window.firstResponder is NSText) else { return }
        window.makeFirstResponder(view)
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
