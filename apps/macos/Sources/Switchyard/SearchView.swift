import AppKit
import SwiftUI
import SwitchyardKit

/// "Search old work": the Claude Code and Codex conversations of this computer.
struct SearchView: View {
    @Environment(AppStore.self) private var store
    @FocusState private var typing: Bool

    var body: some View {
        Group {
            if !store.search.supported {
                ContentUnavailableView("Search needs a newer Core", systemImage: "magnifyingglass")
            } else {
                // The list stays under the conversation, so that it is where it was on the way back.
                ZStack {
                    let reading = store.search.conversation != nil
                    list.opacity(reading ? 0 : 1).disabled(reading).accessibilityHidden(reading)
                    if reading { ConversationReader() }
                }
            }
        }
        .navigationTitle("Search old work")
        .task {
            store.refreshSearchIfDue()
            await store.loadSearchStatus()
        }
    }

    private var list: some View {
        @Bindable var search = store.search
        return VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 10) {
                HStack(spacing: 8) {
                    Image(systemName: "magnifyingglass").foregroundStyle(.secondary)
                    TextField("Words that were said", text: $search.words).textFieldStyle(.plain).font(.title3).focused($typing)
                    if search.searching || search.openingKey != nil { ProgressView().controlSize(.small) }
                }
                .padding(.horizontal, 12).padding(.vertical, 9)
                .background(RoundedRectangle(cornerRadius: 8).fill(.background))
                .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(typing ? Brand.signalOrange : Color.secondary.opacity(0.4), lineWidth: typing ? 1.5 : 1))
                WrapLayout(spacing: 8) {
                    Picker("Project", selection: $search.project) {
                        Text("All projects").tag(String?.none)
                        ForEach(search.projects, id: \.self) { Text(verbatim: $0).tag(String?.some($0)) }
                    }.labelsHidden()
                    Picker("Agent", selection: $search.agent) {
                        Text("Claude and Codex").tag(AgentKind?.none)
                        ForEach([AgentKind.claude, AgentKind.codex], id: \.self) { Text($0.label).tag(AgentKind?.some($0)) }
                    }.labelsHidden()
                    if !store.hosts.isEmpty {
                        Picker("Computer", selection: $search.host) {
                            Text("Any computer").tag(String?.none)
                            ForEach(AgentHost.choices(store.hosts), id: \.self) { Text(verbatim: AgentHost.label($0)).tag(String?.some($0)) }
                        }.labelsHidden()
                    }
                    Picker("Time", selection: $search.period) { ForEach(SearchPeriod.allCases) { Text($0.rawValue).tag($0) } }.labelsHidden()
                    Toggle("Also in commands and output", isOn: $search.inOutput)
                }
                .pickerStyle(.menu).fixedSize(horizontal: false, vertical: true)
            }
            .padding(16)
            Divider()
            results
            Divider()
            indexLine
        }
        .onAppear { typing = true }
        .onChange(of: store.search.conversation == nil) { _, back in if back { typing = true } }
        .onChange(of: store.search.words) { store.searchChanged() }
        .onChange(of: store.search.project) { store.searchChanged() }
        .onChange(of: store.search.agent) { store.searchChanged() }
        .onChange(of: store.search.host) { store.searchChanged() }
        .onChange(of: store.search.period) { store.searchChanged() }
        .onChange(of: store.search.inOutput) { store.searchChanged() }
    }

    @ViewBuilder private var results: some View {
        let search = store.search
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 10) {
                if let problem = search.problem { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(ItemTone.attention.ink) }
                if let found = search.results {
                    if let others = found.notSearched, !others.isEmpty {
                        Text(verbatim: "Only this computer is searched. Not searched: \(others.joined(separator: ", ")).").font(.callout).foregroundStyle(.secondary)
                    }
                    if found.hits.isEmpty, !search.searching { Text("Nothing has all of these words.").foregroundStyle(.secondary) }
                    ForEach(found.hits) { HitCard(hit: $0) }
                    if found.more == true {
                        Button("More results") { Task { await store.moreResults() } }.disabled(search.paging)
                    }
                } else if search.words.isEmpty {
                    Text("Finds what was said in Claude Code and Codex conversations on this computer, also in those started outside Switchyard.")
                        .foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            .padding(16)
            .frame(maxWidth: 860, alignment: .leading).frame(maxWidth: .infinity)
        }
        .frame(maxHeight: .infinity)
    }

    private var indexLine: some View {
        HStack(spacing: 8) {
            if let status = store.search.status {
                if status.indexing {
                    ProgressView(value: Double(status.bytesDone), total: Double(max(status.bytesTotal, 1))).frame(width: 120)
                    Text("Reading old conversations: \(status.filesDone) of \(status.filesTotal) files")
                } else {
                    Text("\(status.conversations) conversations indexed, \(Int64(clamping: status.indexBytes).formatted(.byteCount(style: .file)))")
                }
            }
            Spacer()
            DeleteIndexButton().buttonStyle(.link)
        }
        .font(.caption).foregroundStyle(.secondary).padding(.horizontal, 16).padding(.vertical, 8)
    }
}

/// On the search screen and in Settings.
struct DeleteIndexButton: View {
    @Environment(AppStore.self) private var store
    @State private var asking = false

    var body: some View {
        Button("Delete the index…") { asking = true }
            .confirmation(isPresented: $asking, title: "Delete the search index?",
                          message: "It is built again from the conversations on this computer, which are not changed. Until then, search finds less.") {
                [ConfirmationButton(title: "Delete and build again", role: .destructive) { Task { await store.rebuildSearchIndex() } },
                 ConfirmationButton(title: "Cancel", role: .cancel) {}]
            }
    }
}

/// The text of a line or of a message, the searched words marked.
func marked(_ spans: [TextSpan]) -> AttributedString {
    spans.reduce(into: AttributedString()) { all, span in
        var part = AttributedString(span.text)
        if span.mark == true {
            part.backgroundColor = Brand.signalOrange.opacity(0.35)
            part.inlinePresentationIntent = .stronglyEmphasized
        }
        all += part
    }
}

private struct HitCard: View {
    @Environment(AppStore.self) private var store
    let hit: SearchHit

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: hit.title).font(.headline).lineLimit(2).followingDirection(of: hit.title)
                Text(verbatim: "\(hit.at.formatted(.dateTime.day().month().year())) · \(hit.project) · \(hit.agent.label)")
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1).fixedSize()
            }
            ForEach(Array(hit.lines.enumerated()), id: \.offset) { _, line in
                Text(marked(line)).font(.callout).foregroundStyle(.secondary).lineLimit(2)
                    .followingDirection(of: line.map(\.text).joined())
            }
            HStack(spacing: 8) {
                Button("Read conversation") { Task { await store.readConversation(hit.key, at: hit.message) } }
                ContinueButtons(key: hit.key, sessionId: hit.sessionId, gone: hit.gone == true, folderExists: hit.folderExists == true, folder: hit.folder)
            }
            .controlSize(.small)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 8).fill(.quaternary.opacity(0.6)))
    }
}

/// Open the agent that has it, continue it, or why neither.
private struct ContinueButtons: View {
    @Environment(AppStore.self) private var store
    let key: String
    let sessionId: String?
    let gone: Bool
    let folderExists: Bool
    let folder: String

    var body: some View {
        if let sessionId {
            Button("Open agent") { store.open(agent: sessionId) }
        } else if gone {
            Text("The original is gone").font(.caption).foregroundStyle(.secondary)
        } else if folderExists {
            Button("Continue from here") { Task { await store.continueConversation(key) } }.disabled(store.search.continuing)
        } else {
            Text("Its folder is gone").font(.caption).foregroundStyle(.secondary).help(folder)
            Button("Continue in another folder…") { choose() }.disabled(store.search.continuing)
        }
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.canChooseFiles = false
        panel.canChooseDirectories = true
        panel.message = "\(folder) is gone. Choose the folder to continue in."
        panel.prompt = "Continue here"
        if panel.runModal() == .OK, let url = panel.url { Task { await store.continueConversation(key, folder: url.path) } }
    }
}

/// A conversation as readable text, at a match.
private struct ConversationReader: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if let view = store.search.conversation {
            VStack(spacing: 0) {
                header(view)
                Divider()
                ScrollViewReader { proxy in
                    ScrollView {
                        LazyVStack(alignment: .leading, spacing: 12) {
                            if view.earlier == true { Button("Earlier") { Task { await store.loadEarlier() } } }
                            ForEach(view.messages) { MessageRow(message: $0, current: current(view) == $0.n, engine: view.agent.label).id($0.n) }
                            if view.later == true { Button("Later") { Task { await store.loadLater() } } }
                        }
                        .padding(16)
                        .frame(maxWidth: 860, alignment: .leading).frame(maxWidth: .infinity)
                    }
                    .onChange(of: store.search.scroll.count, initial: true) { show(proxy) }
                    .onChange(of: view.messages.first?.n) { old, new in
                        // Earlier messages came in above: the one that was on top stays there.
                        if let old, let new, new < old, view.messages.contains(where: { $0.n == old }) { proxy.scrollTo(old, anchor: .top) }
                    }
                }
            }
            .background(Color(nsColor: .textBackgroundColor))
        }
    }

    private func current(_ view: ConversationView) -> UInt32? {
        guard let match = store.search.match, let matches = view.matches, matches.indices.contains(match) else { return nil }
        return matches[match]
    }

    private func show(_ proxy: ScrollViewProxy) {
        let n = store.search.scroll.n
        Task {
            // The rows of a new page are there after this turn.
            await Task.yield()
            proxy.scrollTo(n, anchor: .center)
        }
    }

    private func header(_ view: ConversationView) -> some View {
        let matches = view.matches ?? [], match = store.search.match
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Button("Results", systemImage: "chevron.left") { store.closeConversation() }.keyboardShortcut(.cancelAction)
                Spacer()
                if let match {
                    Text("Match \(match + 1) of \(matches.count)").font(.callout.monospacedDigit()).foregroundStyle(.secondary)
                    Button("Previous match", systemImage: "chevron.up") { Task { await store.stepMatch(-1) } }
                        .labelStyle(.iconOnly).disabled(match == 0).keyboardShortcut("g", modifiers: [.command, .shift])
                    Button("Next match", systemImage: "chevron.down") { Task { await store.stepMatch(1) } }
                        .labelStyle(.iconOnly).disabled(match + 1 >= matches.count).keyboardShortcut("g", modifiers: .command)
                }
                ContinueButtons(key: view.key, sessionId: view.sessionId, gone: view.gone == true, folderExists: view.folderExists == true, folder: view.folder)
            }
            Text(verbatim: view.title).font(.title3.weight(.semibold)).lineLimit(2).followingDirection(of: view.title)
            Text(verbatim: "\(view.agent.label) · \(view.folder)").font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                .lineLimit(1).truncationMode(.middle).textSelection(.enabled)
            if let problem = store.search.problem { Label(problem, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(ItemTone.attention.ink) }
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
    }
}

struct MessageRow: View {
    let message: ConversationMessage
    let current: Bool
    /// Who the agent's own messages are from.
    let engine: String
    /// For a command or output that is folded to its first line until it is opened.
    var open: Binding<Bool>? = nil

    var body: some View {
        let shown = open?.wrappedValue == false ? EngineSwitchModel.firstLine(message.text) : message.text
        let plain = shown.map(\.text).joined()
        let machine = message.kind == .command || message.kind == .output
        VStack(alignment: .leading, spacing: 4) {
            if let open {
                Button { open.wrappedValue.toggle() } label: {
                    HStack(spacing: 6) {
                        Image(systemName: open.wrappedValue ? "chevron.down" : "chevron.right").font(.caption2).foregroundStyle(.secondary)
                        head
                    }
                    .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("\(who): \(EngineSwitchModel.firstLine(message.text).map(\.text).joined())")
                .accessibilityValue(open.wrappedValue ? "Open" : "Folded")
            } else {
                HStack(spacing: 6) { head }
            }
            Text(marked(shown))
                .font(machine ? .system(size: 11, design: .monospaced) : .body)
                .textSelection(.enabled)
                .lineLimit(open?.wrappedValue == false ? 1 : nil)
                .fixedSize(horizontal: false, vertical: true)
                .followingDirection(of: machine ? "" : plain)
            if message.cut == true { Text("The rest of this message is not kept in the index.").font(.caption).foregroundStyle(.secondary) }
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 8).fill(message.kind == .owner ? Color.secondary.opacity(0.12) : .clear))
        .overlay(RoundedRectangle(cornerRadius: 8).strokeBorder(current ? Brand.signalOrange : .clear, lineWidth: 1.5))
    }

    @ViewBuilder private var head: some View {
        Text(who).font(.caption.weight(.semibold)).foregroundStyle(message.kind == .owner ? Brand.signalOrange : .secondary)
        if let at = message.at { Text(at.formatted(date: .abbreviated, time: .shortened)).font(.caption2).foregroundStyle(.secondary) }
    }

    private var who: String {
        switch message.kind {
        case .owner: "You"
        case .agent: engine
        case .command: "Command"
        case .output: "Output"
        }
    }
}
