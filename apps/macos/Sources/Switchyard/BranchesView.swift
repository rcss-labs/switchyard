import AppKit
import SwiftUI
import SwitchyardKit

// Branches of all agents at a glance. Core never fetches by itself: "Fetch" is the owner's click.

struct BranchesView: View {
    @Environment(AppStore.self) private var store

    /// A window that cannot be seen keeps its views: they do not go on reading.
    @State private var windowVisible = false

    var body: some View {
        let model = store.branches
        TimelineView(.everyMinute) { time in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 18) {
                    if !model.supported {
                        Text("This version of Switchyard Core does not tell the branches. Update Core to use this screen.").foregroundStyle(.secondary)
                    }
                    if let error = model.error { Text(verbatim: CopyText.visible(error)).foregroundStyle(ItemTone.bad.ink) }
                    if let view = model.view, !view.isLooking {
                        if view.repos.isEmpty { Text("No agent has a folder with a branch.").foregroundStyle(.secondary) }
                        else { headings(model) }
                        ForEach(view.repos) { repo($0, now: time.date) }
                        ForEach(view.notListed, id: \.self) {
                            Text(verbatim: "Not listed: \(CopyText.visible($0)). It is not connected, or Switchyard there is too old.").font(.caption).foregroundStyle(.secondary)
                        }
                    } else if model.supported && (model.error == nil || model.view?.isLooking == true) {
                        HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Looking at the branches…").foregroundStyle(.secondary) }
                    }
                }
                .padding(16).frame(maxWidth: 1100, alignment: .leading).frame(maxWidth: .infinity)
            }
        }
        .navigationTitle("Branches")
        .background(WindowVisibility { windowVisible = $0 })
        .task(id: "\(windowVisible) \(store.connection == .connected) \(model.supported)") {
            model.watch(windowVisible)
            guard windowVisible else { return }
            // Core reads again only while somebody asks.
            while !Task.isCancelled {
                await model.load()
                try? await Task.sleep(for: .seconds(30))
            }
        }
        .onDisappear { model.watch(false) }
    }

    private static let widths: [CGFloat] = [2.2, 1.2, 1, 1, 1.6]

    private func headings(_ model: BranchesModel) -> some View {
        Columns(weights: Self.widths) {
            HStack(spacing: 10) { heading("Agent", .agent, model); heading("Branch", .branch, model) }
            heading("Against base", .base, model)
            heading("Remote", .remote, model)
            heading("Uncommitted", .changes, model)
            HStack(spacing: 10) {
                heading("Last commit", .commit, model)
                heading("Pull request", .pull, model)
                if model.column != nil { Button("What needs you first") { model.sortByNeed() }.buttonStyle(.link).font(.caption) }
            }
        }
        .padding(.horizontal, 10)
    }

    private func heading(_ title: String, _ column: BranchColumn, _ model: BranchesModel) -> some View {
        Button { model.sort(by: column) } label: {
            HStack(spacing: 2) {
                Text(title).lineLimit(1)
                if model.column == column { Image(systemName: model.reversed ? "chevron.up" : "chevron.down").imageScale(.small) }
            }
            .font(.caption.weight(.semibold)).foregroundStyle(model.column == column ? Color.primary : Color.secondary)
        }
        .buttonStyle(.plain).help("Sort by \(title.lowercased())")
    }

    private func repo(_ repo: RepoBranches, now: Date) -> some View {
        let model = store.branches
        return Panel(title: CopyText.visible(repo.name) + (repo.host.map { " · on \(CopyText.visible($0))" } ?? ""), trailing: {
            if model.isFetching(repo) { ProgressView().controlSize(.small) }
            Button("Fetch") { Task { await model.fetch(repo) } }.controlSize(.small).disabled(model.isFetching(repo))
                .help("git fetch --prune in this repository")
        }) {
            if repo.base != nil { Text(repo.fetchedLine(now: now)).font(.caption).foregroundStyle(.secondary) }
            ForEach([repo.error, model.problems[repo.id]].compactMap(\.self), id: \.self) {
                Text(verbatim: CopyText.visible($0)).font(.caption).foregroundStyle(ItemTone.bad.ink).textSelection(.enabled)
            }
            LazyVStack(alignment: .leading, spacing: 0) {
                ForEach(model.rows(repo)) { row in
                    Divider()
                    line(row, base: repo.base, now: now)
                }
            }
        }
    }

    private func name(_ id: String) -> String? { store.session(id).map { store.title(for: $0) } }

    private func line(_ row: BranchRow, base: String?, now: Date) -> some View {
        let session = store.session(row.sessionId)
        return VStack(alignment: .leading, spacing: 4) {
            Columns(weights: Self.widths) {
                VStack(alignment: .leading, spacing: 2) {
                    HStack(spacing: 5) {
                        if let session { Circle().fill(session.dotColor).frame(width: 6, height: 6) }
                        Text(verbatim: name(row.sessionId) ?? "An agent that was removed").fontWeight(.medium).lineLimit(1)
                    }
                    Text(verbatim: row.branchWords).font(.system(size: 11.5, design: .monospaced)).foregroundStyle(.secondary).lineLimit(2).truncationMode(.middle)
                }
                cell(row.baseWords(base) ?? "no base", strong: (row.behind ?? 0) > 0)
                cell(row.remoteWords, strong: (row.unpushed ?? 0) > 0 || row.remoteWords == "not pushed at all")
                cell(row.changesWords, strong: false)
                VStack(alignment: .leading, spacing: 2) {
                    if let commit = row.lastCommit {
                        Text(verbatim: CopyText.visible(commit.subject)).font(.callout).lineLimit(2)
                        Text(commit.at.formatted(.relative(presentation: .named))).font(.caption).foregroundStyle(.secondary)
                    } else {
                        Text("not known").font(.callout).foregroundStyle(.secondary)
                    }
                    if let pull = row.pull {
                        Button { open(pull, session) } label: { Text(verbatim: pull.words) }.buttonStyle(.link).font(.caption)
                    }
                }
            }
            ForEach(row.notes(name), id: \.self) { note in
                Label { Text(verbatim: note) } icon: { Image(systemName: "exclamationmark.triangle") }
                    .font(.caption).foregroundStyle(ItemTone.attention.ink)
            }
        }
        .padding(.vertical, 7)
        .contentShape(Rectangle())
        .onTapGesture { if session != nil { store.open(agent: row.sessionId) } }
        .contextMenu {
            if session != nil { Button("Open Agent") { store.open(agent: row.sessionId) } }
            if let branch = row.branch {
                Button("Copy branch name") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(branch, forType: .string) }
            }
        }
        .accessibilityAddTraits(.isButton)
    }

    private func cell(_ text: String, strong: Bool) -> some View {
        Text(verbatim: text).font(.callout).foregroundStyle(strong ? ItemTone.attention.ink : Color.primary).fixedSize(horizontal: false, vertical: true)
    }

    private func open(_ pull: BranchPull, _ session: Session?) {
        if let session, store.hasPull(session) { store.open(agent: session.id, panel: .pull) }
        else if let url = ExternalLinks.safeURL(pull.url, source: .github, jiraBaseUrl: store.settings.jiraBaseUrl) { NSWorkspace.shared.open(url) }
    }
}

/// Columns of fixed proportions, the same in the headings and in every row.
private struct Columns: Layout {
    let weights: [CGFloat]
    private let gap: CGFloat = 10

    private func widths(_ total: CGFloat) -> [CGFloat] {
        let room = max(0, total - gap * CGFloat(weights.count - 1)), sum = weights.reduce(0, +)
        return weights.map { room * $0 / sum }
    }

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) -> CGSize {
        let width = proposal.width ?? 800
        let height = zip(subviews, widths(width)).map { $0.sizeThatFits(ProposedViewSize(width: $1, height: nil)).height }.max() ?? 0
        return CGSize(width: width, height: height)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout Void) {
        var x = bounds.minX
        for (view, width) in zip(subviews, widths(bounds.width)) {
            view.place(at: CGPoint(x: x, y: bounds.minY), anchor: .topLeading, proposal: ProposedViewSize(width: width, height: nil))
            x += width + gap
        }
    }
}
