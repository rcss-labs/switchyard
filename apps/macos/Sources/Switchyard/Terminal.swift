import AppKit
import Observation
import SwiftUI
import SwitchyardKit

/// One live terminal per agent. The view and its program are owned by the registry, not by SwiftUI,
/// so switching agents or screens never restarts a terminal; a hidden one keeps running without drawing.
@MainActor @Observable
final class AgentTerminal: AnswerTerminal {
    let agentId: String
    let view: GhosttyTerminalView
    private(set) var exitCode: Int32?
    private(set) var exited = false
    private(set) var failure: String?
    var processId: pid_t? { view.processId }

    /// What to run, asked at every start; nil when it cannot be found.
    private let program: @MainActor () -> TerminalProgram?

    /// The program ended. Core offers a new launch when the agent should run again.
    var onEnded: (@MainActor () -> Void)?

    init(agentId: String, program: @escaping @MainActor () -> TerminalProgram?) {
        self.agentId = agentId
        self.program = program
        view = GhosttyTerminalView(frame: NSRect(x: 0, y: 0, width: 800, height: 500))
        view.onExit = { [weak self] status in self?.ended(status) }
        launch()
    }

    /// Set for good when the terminal is closed. A start that was due then does not happen.
    private var closed = false

    /// Starts the program again, for a terminal whose program ended.
    func launch() {
        guard !closed else { return }
        exited = false; exitCode = nil; failure = nil
        guard let program = program() else {
            failure = "The yard command was not found in the app bundle or on PATH."
            return
        }
        if !view.start(program) { failure = "The terminal could not be started." }
    }

    /// An answer of the orange bar can be typed into it.
    var activeScreen: String { view.activeScreen }
    var canType: Bool { !exited && failure == nil && view.canType }
    func press(_ key: TerminalKey, intoDialog: Bool = true) { view.press(key, intoDialog: intoDialog) }
    func paste(_ text: String) { view.pasteAnswer(text) }
    var inputAt: Date? { view.inputAt }
    var lineClear: Bool { view.lineClear }
    var startedAt: Date? { view.startedAt }

    /// Types text into the program.
    func send(_ text: String) { view.type(text) }

    /// Closes the terminal. Returns when the program and everything it started here has ended.
    func end(limit: Duration = TerminalProcesses.stopLimit) async {
        closed = true
        view.onExit = nil
        await view.end(limit: limit)
    }

    func terminate() { Task { await end() } }

    private func ended(_ status: Int32) {
        exitCode = status
        exited = true
        onEnded?()
    }
}

@MainActor @Observable
final class TerminalRegistry {
    private var terminals: [String: AgentTerminal] = [:]
    func existing(_ id: String) -> AgentTerminal? { terminals[id] }

    // MARK: Direct terminals (docs/direct-terminal.md): started only for a launch Core offers

    /// Names this client to Core; set before the first `start`.
    @ObservationIgnored var clientId = ""
    /// Where `yard` is; the app bundle's or the PATH's unless a test says otherwise.
    @ObservationIgnored var locateYard: () -> String? = { YardLocator.locate() }
    /// The owner pressed Enter, `y` or a digit in an agent's terminal.
    @ObservationIgnored var onAnswerKey: (@MainActor (String) -> Void)?
    @ObservationIgnored var passesKey: (@MainActor (_ isRepeat: Bool) -> Bool)?
    @ObservationIgnored var dialogOpen: (@MainActor (String) -> Bool)?
    /// Files and pictures dropped or pasted on an agent's terminal, when Core can take them.
    @ObservationIgnored var takesFiles: (@MainActor () -> Bool)?
    @ObservationIgnored var onFiles: (@MainActor (String, PasteContent) -> Void)?
    /// A direct terminal's program ended: the agent may be offered again.
    @ObservationIgnored var onEnded: (@MainActor (String) -> Void)?
    /// Called when the number of live direct terminals changes (the app must not be killed suddenly while any runs).
    @ObservationIgnored var onLiveChange: (@MainActor (Int) -> Void)?
    @ObservationIgnored private(set) var liveCount = 0 { didSet { if liveCount != oldValue { onLiveChange?(liveCount) } } }
    private func recount() { liveCount = terminals.values.filter { !$0.exited }.count }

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
        let t = AgentTerminal(agentId: id, program: { locate().map { .run(session: id, yard: $0, clientId: clientId, takeOver: takeOver) } })
        t.view.onAnswerKey = { [weak self] in self?.onAnswerKey?(id) }
        t.view.passesKey = { [weak self] isRepeat in self?.passesKey?(isRepeat) ?? true }
        t.view.dialogOpen = { [weak self] in self?.dialogOpen?(id) == true }
        t.view.takesFiles = { [weak self] in self?.takesFiles?() == true }
        t.view.onFiles = { [weak self] content in self?.onFiles?(id, content) }
        t.onEnded = { [weak self, weak t] in
            self?.recount()
            guard let self, self.terminals[id] === t else { return }
            self.onEnded?(id)
        }
        terminals[id] = t
        recount()
    }

    /// Closes every terminal, all at the same time.
    func endAll(limit: Duration = TerminalProcesses.stopLimit) async {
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
    var wantsKeyboard = false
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

/// Whether the agent in front had a terminal on screen before: one that replaces it is not the owner's opening.
final class HostedTerminal {
    private var agent: String?
    fileprivate var had = false

    func show(_ agent: String) {
        guard agent != self.agent else { return }
        self.agent = agent
        had = false
    }
}

/// Hosts an already-running terminal view. Updating swaps which terminal is shown; the previous
/// one is only detached, never closed.
struct TerminalHost: NSViewRepresentable {
    let terminal: AgentTerminal
    let focus: Bool
    var covered = false
    var hosted: HostedTerminal?

    func makeNSView(context: Context) -> TerminalContainerView {
        TerminalContainerView()
    }

    func updateNSView(_ container: TerminalContainerView, context: Context) {
        let opened = container.hosted !== terminal.view
        container.hosted = terminal.view
        container.wantsKeyboard = focus
        terminal.view.covered = covered
        let replaced = opened && hosted?.had == true
        hosted?.had = true
        container.layoutSubtreeIfNeeded()
        guard focus else { return }
        DispatchQueue.main.async { Self.takeKeyboard(terminal.view, evenFromText: opened && !replaced) }
        // The sidebar takes the keyboard itself a moment after a click or when the window appears.
        if opened {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.25) { [weak container] in
                if container?.wantsKeyboard == true { Self.takeKeyboard(terminal.view, evenFromText: false) }
            }
        }
    }

    /// Opening an agent moves the keyboard to its terminal. Afterwards a field the owner types in keeps it.
    private static func takeKeyboard(_ view: NSView, evenFromText: Bool) {
        guard let window = view.window, window.firstResponder !== view, evenFromText || !(window.firstResponder is NSText) else { return }
        window.makeFirstResponder(view)
    }
}

/// The terminal plus an overlay for the case where it could not be started.
struct TerminalPane: View {
    /// Optional: a terminal is also shown without the app's store.
    @Environment(AppStore.self) private var store: AppStore?
    let terminal: AgentTerminal
    let session: Session
    var takesKeyboard = true
    /// Something lies over it: it takes no files.
    var covered = false
    var hosted: HostedTerminal?
    var body: some View {
        ZStack {
            TerminalHost(terminal: terminal, focus: takesKeyboard, covered: covered, hosted: hosted)
            if store?.attaching.contains(session.id) == true { copying }
            if let failure = terminal.failure { notice(icon: "exclamationmark.triangle", title: "Cannot open the agent terminal", detail: failure, action: nil) }
        }
    }

    private var copying: some View {
        HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Copying…").font(.callout).foregroundStyle(Brand.offWhite) }
            .padding(.horizontal, 12).padding(.vertical, 8)
            .background(Capsule().fill(Brand.graphite))
            .frame(maxHeight: .infinity, alignment: .bottom).padding(.bottom, 14)
            .allowsHitTesting(false)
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
