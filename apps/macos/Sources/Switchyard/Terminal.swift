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
    var isDirect: Bool { direct }

    /// What to run, asked at every start; nil when it cannot be found.
    private let program: @MainActor () -> TerminalProgram?

    /// `yard run` in this terminal: no tmux-era attach again after it ends. Core offers a new launch when the agent should run again.
    private let direct: Bool
    /// The program ended (direct terminals only).
    var onEnded: (@MainActor () -> Void)?

    init(agentId: String, program: (@MainActor () -> TerminalProgram?)? = nil, direct: Bool = false) {
        self.agentId = agentId
        self.direct = direct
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
        if direct { onEnded?(); return }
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

@MainActor @Observable
final class TerminalRegistry {
    private var terminals: [String: AgentTerminal] = [:]
    @ObservationIgnored private let program: (@MainActor (String) -> TerminalProgram?)?

    /// `program` says what the terminal of an agent runs; `yard attach` without it.
    init(program: (@MainActor (String) -> TerminalProgram?)? = nil) { self.program = program }

    func existing(_ id: String) -> AgentTerminal? { terminals[id] }

    // MARK: Direct terminals (docs/direct-terminal.md): started only for a launch Core offers

    /// Names this client to Core; set before the first `start`.
    @ObservationIgnored var clientId = ""
    /// Where `yard` is; the app bundle's or the PATH's unless a test says otherwise.
    @ObservationIgnored var locateYard: () -> String? = { YardLocator.locate() }
    /// A direct terminal's program ended: the agent may be offered again.
    @ObservationIgnored var onEnded: (@MainActor (String) -> Void)?
    /// Called when the number of live direct terminals changes (the app must not be killed suddenly while any runs).
    @ObservationIgnored var onLiveChange: (@MainActor (Int) -> Void)?
    @ObservationIgnored private(set) var liveCount = 0 { didSet { if liveCount != oldValue { onLiveChange?(liveCount) } } }
    private func recount() { liveCount = terminals.values.filter { $0.isDirect && !$0.exited }.count }

    /// Creates the terminal of an agent, shown or not, and runs `yard run` in it. A running one is left alone
    /// unless `takeOver`, which closes it first and claims the run again.
    func start(_ id: String, takeOver: Bool = false) {
        if let old = terminals[id], !old.exited {
            guard takeOver else { return }
            terminals[id] = nil
            Task { await old.end(); create(id, takeOver: true) }
            return
        }
        create(id, takeOver: takeOver)
    }

    private func create(_ id: String, takeOver: Bool) {
        let clientId = self.clientId, locate = locateYard
        let t = AgentTerminal(agentId: id, program: { locate().map { .run(session: id, yard: $0, clientId: clientId, takeOver: takeOver) } }, direct: true)
        t.onEnded = { [weak self, weak t] in
            self?.recount()
            guard let self, self.terminals[id] === t else { return }
            self.onEnded?(id)
        }
        terminals[id] = t
        recount()
    }

    func terminal(for id: String) -> AgentTerminal {
        if let t = terminals[id] { return t }
        let t: AgentTerminal
        if let program { t = AgentTerminal(agentId: id, program: { program(id) }) } else { t = AgentTerminal(agentId: id) }
        terminals[id] = t
        return t
    }

    /// Closes every terminal, all at the same time.
    func endAll(limit: Duration = .seconds(5)) async {
        let ending = terminals.values.map { terminal in Task { await terminal.end(limit: limit) } }
        terminals = [:]
        for task in ending { await task.value }
        recount()
    }

    /// Closes the terminals of agents that no longer exist.
    func prune(keeping ids: Set<String>) {
        for (id, t) in terminals where !ids.contains(id) {
            t.terminate()
            terminals[id] = nil
        }
        recount()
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
    /// `yard run` in the app: an ended run just shows its last output, and there is no tmux to reattach.
    var direct = false

    var body: some View {
        ZStack {
            TerminalHost(terminal: terminal, focus: true)
            if direct {
                if let failure = terminal.failure { notice(icon: "exclamationmark.triangle", title: "Cannot open the agent terminal", detail: failure, action: nil) }
            } else if let failure = terminal.failure {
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
