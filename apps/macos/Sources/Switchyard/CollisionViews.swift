import SwiftUI
import SwitchyardKit

// Two agents, one file (design 36). It tells the owner: only Send reaches an agent, and nothing is held back.

/// One card: the file, what each agent changed in it, and what will happen at the merge.
struct CollisionCardView: View {
    @Environment(AppStore.self) private var store
    let card: Collision
    var onOpen: () -> Void = {}
    /// The agent that "Tell the second one" was clicked for.
    @State private var telling: String?
    @State private var showBoth = false

    private var second: Session? { store.session(card.second) }

    var body: some View {
        let muted = card.quiet || card.generated
        VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Image(systemName: "doc.on.doc").foregroundStyle(muted ? Color.secondary : ItemTone.attention.ink)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Two agents, one file").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    Text(verbatim: card.headline).font(.callout.weight(.semibold)).textSelection(.enabled).lineLimit(2).help(card.headline)
                }
                Spacer(minLength: 8)
                Menu {
                    Button("Never for this file in this project") { telling = nil; Task { await store.collisions.quiet(card.id, .file) } }
                } label: { Image(systemName: "ellipsis.circle") }
                    .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().accessibilityLabel("More")
            }
            ForEach(card.sides, id: \.sessionId) { side in
                HStack(spacing: 10) {
                    Button { onOpen(); store.open(agent: side.sessionId) } label: { Text(verbatim: side.name).lineLimit(1) }
                        .buttonStyle(.link).help("Open this agent")
                    Spacer(minLength: 8)
                    Text(verbatim: side.lines).monospacedDigit().lineLimit(1).help(side.lines)
                    Text(side.stateText).foregroundStyle(.secondary).frame(width: 110, alignment: .trailing)
                }
                .font(.callout)
            }
            Text(card.generated ? "A generated file: no notice is made of it." : card.quiet ? "You said this is fine." : card.verdict)
                .font(.callout).foregroundStyle(.secondary).lineLimit(2)
            ForEach(Array(card.notes.enumerated()), id: \.offset) { Text(verbatim: $0.element).font(.caption).foregroundStyle(.secondary).lineLimit(2).help($0.element) }
            // One line of buttons, however narrow the column is asked to be.
            HStack(spacing: 8) {
                Button("Show both changes") { showBoth = true }.buttonStyle(QuietButtonStyle())
                if !muted, let second { tellButton(second) }
                Spacer()
                if card.quiet {
                    Button("Undo") { Task { await store.collisions.quiet(card.id, .undo) } }.buttonStyle(QuietButtonStyle())
                } else {
                    Button("It is fine") { telling = nil; Task { await store.collisions.quiet(card.id, .pair) } }.buttonStyle(QuietButtonStyle())
                        .help("Hides this file for these two agents")
                }
            }
            .lineLimit(1)
            // Words stay with the agent they were written for, should another one become the second.
            ForEach(card.sides, id: \.sessionId) { side in
                let key = card.tellKey(to: side.sessionId)
                let opened = !muted && telling == side.sessionId
                if let receiver = store.session(side.sessionId), opened || store.tells.text(key) != "" || store.tells.wasSent(key) {
                    // A field that has shown stays: were it to go, the keyboard could go to the terminal.
                    TellField(session: receiver, key: key, prefill: opened && side.sessionId == card.second ? card.wordsForTheSecond : "", receiver: side.name)
                        .onAppear { telling = side.sessionId }
                }
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.04)))
        .opacity(muted ? 0.65 : 1)
        .sheet(isPresented: $showBoth) { CollisionDiffSheet(card: card) }
    }

    @ViewBuilder private func tellButton(_ second: Session) -> some View {
        if second.state == .waitingOnMe && second.waitingReason == .interrupted {
            Button("Continue \(second.name)") { Task { await store.continueSession(second.id) } }.buttonStyle(QuietButtonStyle()).lineLimit(1)
        } else if second.state == .done || second.state == .failed {
            Text("The second agent has ended.").font(.caption).foregroundStyle(.secondary)
        } else if telling != second.id {
            Button("Tell the second one") { telling = second.id }.buttonStyle(SignalButtonStyle(compact: true))
        }
    }
}

/// On the page of an agent: its first card, and the rest in the panel.
struct CollisionStrip: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let cards = store.collisions.cards(of: session.id)
        if let first = cards.first {
            VStack(alignment: .leading, spacing: 4) {
                CollisionCardView(card: first).id(first.id)
                if cards.count > 1 {
                    Button("\(cards.count - 1) more \(cards.count == 2 ? "file" : "files")…") { store.collisions.open(cards[1].id) }
                        .buttonStyle(.link).font(.caption)
                }
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
        }
    }
}

/// The notices of the sidebar: one row for each card.
struct CollisionNotices: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let cards = store.collisions.loud
        if !cards.isEmpty {
            Section("Two agents, one file") {
                ForEach(cards.prefix(3)) { card in
                    Button { store.collisions.open(card.id) } label: {
                        Label {
                            Text(verbatim: card.path).lineLimit(1).truncationMode(.middle)
                        } icon: {
                            Image(systemName: "doc.on.doc").foregroundStyle(card.lines == .collide ? ItemTone.attention.ink : Color.secondary)
                        }
                    }
                    .buttonStyle(.plain).help("\(card.headline). \(card.verdict)").selectionDisabled()
                }
                if cards.count > 3 {
                    Button("\(cards.count - 3) more…") { store.collisions.open(nil) }.buttonStyle(.link).font(.caption).selectionDisabled()
                }
            }
        }
    }
}

/// Every card, the quiet and the generated ones too.
struct CollisionPanel: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Two agents, one file").font(.title3.weight(.semibold)).accessibilityAddTraits(.isHeader)
            ScrollViewReader { scroll in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 10) {
                        ForEach(store.collisions.cards) { card in CollisionCardView(card: card, onOpen: { dismiss() }).id(card.id) }
                        if store.collisions.cards.isEmpty { Text("No two agents change the same file.").foregroundStyle(.secondary) }
                        ForEach(Array(store.collisions.notes.enumerated()), id: \.offset) { note in
                            Label { Text(verbatim: note.element) } icon: { Image(systemName: "info.circle") }.font(.caption).foregroundStyle(.secondary)
                        }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
                .onAppear { if let id = store.collisions.shown { scroll.scrollTo(id, anchor: .top) } }
            }
            HStack {
                Text("Lines that do not touch can still break each other. Agents on different computers are not compared.")
                    .font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(18)
        .frame(width: 660, height: 560)
    }
}

/// The two patches of the file next to each other, as plain text.
struct CollisionDiffSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let card: Collision
    @State private var diff: CollisionDiff?
    @State private var problem: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(verbatim: card.path).font(.title3.weight(.semibold)).lineLimit(1).truncationMode(.middle)
            if let problem { Text(verbatim: problem).foregroundStyle(.secondary) }
            HStack(alignment: .top, spacing: 10) {
                ForEach(card.sides, id: \.sessionId) { side in
                    VStack(alignment: .leading, spacing: 4) {
                        Text(verbatim: side.name).font(.callout.weight(.semibold)).lineLimit(1)
                        let patch = diff?.sides.first { $0.sessionId == side.sessionId }
                        PatchText(patch: patch?.patch ?? (diff == nil ? "" : "No patch of this agent."))
                        if patch?.cut == true { Text("Cut: only the beginning is shown.").font(.caption).foregroundStyle(.secondary) }
                    }
                    .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
            HStack { Spacer(); Button("Close") { dismiss() }.keyboardShortcut(.cancelAction) }
        }
        .padding(18)
        .frame(width: 960, height: 560)
        .task {
            do { diff = try await store.client.collisionDiff(card.id) }
            catch CoreError.rpc(_, let message) { problem = message }
            catch { problem = error.localizedDescription }
        }
    }
}

private struct PatchText: View {
    private let lines: [Substring]
    init(patch: String) { lines = patch.split(separator: "\n", omittingEmptySubsequences: false) }

    var body: some View {
        GeometryReader { area in
        ScrollView([.vertical, .horizontal]) {
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(lines.indices, id: \.self) { i in
                    let line = lines[i]
                    Text(verbatim: line.isEmpty ? " " : String(line)).fixedSize()
                        .padding(.horizontal, 6)
                        .background(line.hasPrefix("+") && !line.hasPrefix("+++") ? ItemTone.good.fill
                                    : line.hasPrefix("-") && !line.hasPrefix("---") ? ItemTone.bad.fill : .clear)
                }
            }
            .padding(.vertical, 6)
            // A short patch stays at the top left.
            .frame(minWidth: area.size.width, minHeight: area.size.height, alignment: .topLeading)
        }
        }
        .font(.caption.monospaced())
        .textSelection(.enabled)
        .background(RoundedRectangle(cornerRadius: 8).fill(Color.primary.opacity(0.04)))
    }
}
