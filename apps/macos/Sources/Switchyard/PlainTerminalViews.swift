import SwiftUI
import SwitchyardKit

/// The owner's own terminals: a shell each, started when it is first opened. Not agents, and Core does not know them.
@MainActor @Observable
final class PlainTerminalRegistry {
    let list: PlainTerminalList
    private var live: [String: AgentTerminal] = [:]
    /// The shell to run; the owner's login shell unless a test says otherwise.
    @ObservationIgnored var shell: () -> String = { PlainShell.path() }
    @ObservationIgnored var onLiveChange: (@MainActor (Int) -> Void)?

    init(store: (any PlainTerminalStoring)?) { list = PlainTerminalList(store: store) }

    func existing(_ id: String) -> AgentTerminal? { live[id] }

    /// Starts the shell when none was started yet. Nothing happens when its folder is gone: the screen says so.
    func open(_ id: String) {
        guard live[id] == nil, let saved = list.terminal(id), let folder = PlainShell.existingFolder(saved.folder) else { return }
        let shell = self.shell
        let terminal = AgentTerminal(agentId: id, program: { .shell(shell(), folder: folder) })
        terminal.view.setAccessibilityLabel("Terminal")
        terminal.onEnded = { [weak self] in self?.recount() }
        live[id] = terminal
        recount()
    }

    /// A new shell in place of one that ended.
    func startAgain(_ id: String) {
        guard let old = live[id], old.exited || old.failure != nil else { return }
        old.terminate()
        live[id] = nil
        open(id)
        recount()
    }

    /// Something besides the shell runs in it, or nobody can tell.
    func mayLoseWork(_ id: String) -> Bool {
        guard let terminal = live[id], !terminal.exited, terminal.failure == nil else { return false }
        guard let leader = terminal.processId else { return true }
        return TerminalProcesses.members(of: leader, ofAnyUser: true).count > 1
    }

    func close(_ id: String) {
        live[id]?.terminate()
        live[id] = nil
        list.remove(id)
        recount()
    }

    func endAll(limit: Duration = TerminalProcesses.stopLimit) async {
        let ending = live.values.map { terminal in Task { await terminal.end(limit: limit) } }
        live = [:]
        for task in ending { await task.value }
        recount()
    }

    private func recount() { onLiveChange?(live.values.filter { !$0.exited && $0.failure == nil }.count) }
}

/// The section under the agents.
struct TerminalsSection: View {
    @Environment(AppModel.self) private var model
    /// The sidebar's way to another screen, which asks about unsaved edits first.
    let go: (Route) -> Void

    var body: some View {
        Section {
            if model.plainTerminals.list.all.isEmpty {
                Text("No terminals yet.").font(.callout).foregroundStyle(.secondary).selectionDisabled()
            }
            ForEach(model.plainTerminals.list.all) { PlainTerminalRow(terminal: $0).tag(Route.terminal($0.id)) }
        } header: {
            HStack {
                Text("Terminals")
                Spacer()
                Menu {
                    Button("New terminal in folder…") { if let folder = pickFolder(message: "Choose the folder the terminal opens in") { add(folder) } }
                } label: { Image(systemName: "ellipsis") }
                    .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                    .help("More ways to open a terminal")
                    .accessibilityLabel("More ways to open a terminal")
                Button { add() } label: { Image(systemName: "plus") }
                    .buttonStyle(.borderless).help("New terminal in the home folder").accessibilityLabel("New terminal")
            }
        }
    }

    private func add(_ folder: String? = nil) { go(.terminal(model.plainTerminals.list.add(folder: folder).id)) }
}

private struct PlainTerminalRow: View {
    @Environment(AppModel.self) private var model
    let terminal: PlainTerminal
    @State private var renaming = false
    @State private var name = ""
    @State private var closing = false

    var body: some View {
        let live = model.plainTerminals.existing(terminal.id)
        Label {
            VStack(alignment: .leading, spacing: 1) {
                Text(terminal.name).lineLimit(1)
                if live?.exited == true { Text("Ended").font(.caption2).foregroundStyle(.secondary) }
            }
        } icon: { Image(systemName: "terminal") }
        .help(terminal.folder)
        .contextMenu {
            Button("Rename…") { name = terminal.name; renaming = true }
            Button("Close") { closing = true }
        }
        .alert("Rename terminal", isPresented: $renaming) {
            TextField("Name", text: $name)
            Button("Rename") { model.plainTerminals.list.rename(terminal.id, to: name) }
            Button("Cancel", role: .cancel) {}
        }
        .closesTerminal(terminal, asked: $closing)
    }
}

/// Closes at once when nothing but the shell runs, and asks otherwise.
private struct TerminalCloser: ViewModifier {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    let terminal: PlainTerminal
    @Binding var asked: Bool
    @State private var confirming = false

    func body(content: Content) -> some View {
        content
            .onChange(of: asked) { _, now in
                guard now else { return }
                asked = false
                if model.plainTerminals.mayLoseWork(terminal.id) { confirming = true } else { close() }
            }
            .confirmationDialog("Close “\(terminal.name)”?", isPresented: $confirming) {
                Button("Close", role: .destructive) { close() }
                Button("Cancel", role: .cancel) {}
            } message: { Text("A program may still be running in it. Closing ends it.") }
    }

    private func close() {
        if store.route == .terminal(terminal.id) { store.route = .inbox }
        model.plainTerminals.close(terminal.id)
    }
}

private extension View {
    func closesTerminal(_ terminal: PlainTerminal, asked: Binding<Bool>) -> some View { modifier(TerminalCloser(terminal: terminal, asked: asked)) }
}

/// The screen of one terminal.
struct PlainTerminalView: View {
    @Environment(AppModel.self) private var model
    let id: String

    var body: some View {
        if let terminal = model.plainTerminals.list.terminal(id) {
            PlainTerminalScreen(terminal: terminal).id(id)
        } else {
            EmptyState(title: "Terminal not found", symbol: "terminal", message: "It was closed.")
        }
    }
}

private struct PlainTerminalScreen: View {
    @Environment(AppModel.self) private var model
    let terminal: PlainTerminal
    @State private var closing = false

    var body: some View {
        let live = model.plainTerminals.existing(terminal.id)
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Text(terminal.name).font(.headline).lineLimit(1)
                Text(terminal.folder).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                Spacer()
                if live?.exited == true || live?.failure != nil {
                    Text(live?.failure ?? "The shell has ended.").font(.callout).foregroundStyle(.secondary)
                    Button("Start again") { model.plainTerminals.startAgain(terminal.id) }
                }
                Button("Close") { closing = true }
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
            Divider()
            if let live {
                TerminalHost(terminal: live, focus: !live.exited)
            } else if PlainShell.existingFolder(terminal.folder) == nil {
                PaneCard(icon: "questionmark.folder", text: "The folder \(terminal.folder) is not there.", button: "Open in the home folder") {
                    model.plainTerminals.list.setFolder(terminal.id, NSHomeDirectory())
                    model.plainTerminals.open(terminal.id)
                }
                .background(Brand.carbonBlack)
            } else {
                // Its shell was closed for a restart that did not happen, or its folder came back.
                PaneCard(icon: "terminal", text: "No shell is running.", button: "Start") { model.plainTerminals.open(terminal.id) }
                    .background(Brand.carbonBlack)
            }
        }
        .onAppear { model.plainTerminals.open(terminal.id) }
        .closesTerminal(terminal, asked: $closing)
    }
}
