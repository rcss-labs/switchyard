import SwiftUI
import SwitchyardKit

/// "What agents should know: PROJECT" (design 34): what the owner said more than once, and the line proposed for
/// the files that agents read. Nothing is written without a click.
struct TeachSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let project: String
    @State private var showRefused = false
    /// The entries whose line is open for editing.
    @State private var editing: Set<String> = []

    private var teach: TeachModel { store.teach }

    var body: some View {
        let list = teach.list(project)
        let entries = (list?.entries ?? []).filter { showRefused || $0.state != .refused }
        VStack(alignment: .leading, spacing: 10) {
            HStack(spacing: 8) {
                Text(verbatim: "What agents should know: \(store.projectTitle(project))").font(.title3.weight(.semibold))
                    .lineLimit(1).truncationMode(.middle).accessibilityAddTraits(.isHeader)
                Spacer(minLength: 8)
                Menu {
                    Toggle("Show refused", isOn: $showRefused)
                } label: { Image(systemName: "ellipsis.circle") }
                    .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
                    .accessibilityLabel("More")
                Button("Look again") { Task { await teach.look(project) } }
                    .disabled(list?.state == .looking || store.connection != .connected)
            }
            Text("Your conversations are read on this computer. The short messages chosen go, through your own login, to the provider that already has them.")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            HStack {
                Text("You said this more than once").font(.headline)
                Spacer()
                if let list { Text("last \(list.days) days").font(.caption).foregroundStyle(.secondary) }
            }
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 10) {
                    if list?.state == .looking {
                        HStack(spacing: 6) { ProgressView().controlSize(.small); Text("Reading your conversations…") }.foregroundStyle(.secondary)
                    }
                    if list?.state == .failed, let problem = list?.problem { note(problem, "exclamationmark.triangle") }
                    if let problem = teach.problem(of: project) { note(problem, "exclamationmark.circle") }
                    ForEach(entries) { card($0) }
                    if list?.state == .idle, entries.isEmpty { Text("Nothing to suggest now.").foregroundStyle(.secondary) }
                    ForEach(Array((list?.notes ?? []).enumerated()), id: \.offset) { note($0.element, "info.circle") }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            HStack {
                if let looked = list?.lookedAt {
                    Text("Looked \(looked.formatted(.relative(presentation: .named)))").font(.caption).foregroundStyle(.secondary)
                }
                Spacer()
                Button("Close") { dismiss() }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(18)
        .frame(width: 640, height: 540)
    }

    private func note(_ text: String, _ symbol: String) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: symbol)
            Text(verbatim: text).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
        .font(.callout).foregroundStyle(.secondary)
    }

    private func card(_ entry: TeachEntry) -> some View {
        let busy = teach.isBusy(entry.id)
        let line = teach.line(entry)
        let problem = TeachModel.lineProblem(line)
        let connected = store.connection == .connected
        return VStack(alignment: .leading, spacing: 8) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: "“\(entry.said)”").fontWeight(.semibold).textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true).followingDirection(of: entry.said)
                Spacer(minLength: 8)
                Text("\(entry.conversations) agents").font(.caption).foregroundStyle(.secondary).fixedSize()
            }
            if entry.state == .open, editing.contains(entry.id) {
                TextField("The line", text: Binding(get: { teach.line(entry) }, set: { teach.setLine($0, for: entry) }))
                    .textFieldStyle(.roundedBorder).font(.body.monospaced()).labelsHidden()
                    .followingDirection(of: line)
                if let problem { Text(problem).font(.caption).foregroundStyle(.red) }
            } else {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text("+").foregroundStyle(ItemTone.good.ink)
                    Text(verbatim: line).textSelection(.enabled).fixedSize(horizontal: false, vertical: true).followingDirection(of: line)
                }
                .font(.callout.monospaced())
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 8).padding(.vertical, 5)
                .background(RoundedRectangle(cornerRadius: 6).fill(ItemTone.good.fill))
            }
            switch entry.state {
            case .open:
                HStack(spacing: 8) {
                    Button(busy ? "Adding…" : "Add to CLAUDE.md and AGENTS.md") { Task { await teach.add(entry, in: project) } }
                        .buttonStyle(SignalButtonStyle()).disabled(busy || problem != nil || !connected)
                    Button(editing.contains(entry.id) ? "Done" : "Edit") { if editing.remove(entry.id) == nil { editing.insert(entry.id) } }
                        .buttonStyle(QuietButtonStyle()).disabled(busy)
                    Button("No") { Task { await teach.refuse(entry, in: project) } }
                        .buttonStyle(QuietButtonStyle()).disabled(busy || !connected)
                }
            case .refused:
                Button("Propose again") { Task { await teach.refuse(entry, in: project, undo: true) } }
                    .buttonStyle(QuietButtonStyle()).disabled(busy || !connected)
            default:
                if let place = entry.whereItIs {
                    HStack(spacing: 8) {
                        if entry.state == .adding { ProgressView().controlSize(.small) }
                        Label { Text(verbatim: place) } icon: { Image(systemName: entry.state == .merged ? "checkmark.circle.fill" : "arrow.triangle.branch") }
                        if let url = entry.pullUrl.flatMap({ ExternalLinks.safeURL($0, source: .github, jiraBaseUrl: "") }) {
                            Button("Open") { NSWorkspace.shared.open(url) }.buttonStyle(.link)
                        }
                    }
                    .font(.callout).foregroundStyle(.secondary).textSelection(.enabled)
                    if entry.state != .merged && entry.state != .alreadyThere && entry.state != .adding {
                        Text("Agents started after the merge know this.").font(.caption).foregroundStyle(.secondary)
                    }
                }
            }
            if let problem = teach.problem(entry.id) { note(problem, "exclamationmark.circle") }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.04)))
    }
}

/// The menu line of a project, with how many entries wait.
struct TeachMenuButton: View {
    @Environment(AppStore.self) private var store
    let project: String
    var body: some View {
        let count = store.teach.count(project)
        Button("What agents should know\(count > 0 ? " (\(count))" : "")…") { Task { await store.teach.open(project) } }
    }
}
