import AppKit
import SwiftUI
import SwitchyardKit

extension CheckState {
    var color: Color {
        switch self {
        case .failed: ItemTone.bad.ink
        case .running: ItemTone.attention.ink
        case .passed: ItemTone.good.ink
        case .queued, .skipped: .secondary
        }
    }
}

/// The pull request of an agent, over its terminal: what it waits for, and what can be sent back to the agent.
struct PullTab: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var method: MergeMethod?
    /// Of the commit and method that were shown when Merge was clicked.
    @State private var merging: (method: MergeMethod, pull: PullRequest)?

    /// The field for another address is open.
    @State private var changing = false
    @State private var address = ""

    private var pulls: PullsModel { store.pulls }

    var body: some View {
        let view = pulls.views[session.id]
        VStack(spacing: 0) {
            if let pull = view?.pull {
                ScrollView {
                    // Lazy, and every check and comment a row of its own: there may be a thousand.
                    LazyVStack(alignment: .leading, spacing: 8) {
                        header(pull)
                        if changing { addressField }
                        if let problem = view?.problem { warning(problem) }
                        ForEach(pull.notes ?? [], id: \.self) { warning($0) }
                        checks(pull)
                        comments(pull)
                    }
                    .padding(16)
                    .frame(maxWidth: 860, alignment: .leading).frame(maxWidth: .infinity)
                }
                Divider()
                footer(pull)
            } else if let problem = view?.problem ?? pulls.notes[session.id] {
                VStack(alignment: .leading, spacing: 10) {
                    warning(problem)
                    HStack {
                        Button("Try again") { Task { await store.loadPull(session.id, refresh: true) } }
                        addressMenu
                    }
                    if changing { addressField }
                }
                .padding(16).frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
            } else if view != nil {
                Text("No pull request is known for this agent.").foregroundStyle(.secondary).padding(16).frame(maxHeight: .infinity, alignment: .top)
            } else {
                ProgressView().controlSize(.small).padding(24).frame(maxHeight: .infinity, alignment: .top)
            }
        }
        // Only while this panel is there, and not for a window nobody sees: Core takes each call for an open panel.
        .task(id: session.id) {
            await store.watchPull(session.id) { !NSApp.isHidden && NSApp.windows.contains { $0.canBecomeMain && $0.isVisible && !$0.isMiniaturized } }
        }
        .confirmation(isPresented: Binding(get: { merging != nil }, set: { if !$0 { merging = nil } }),
                      title: merging.map { "Merge \($0.pull.branch) into \($0.pull.baseBranch)?" } ?? "",
                      message: merging.map { "\($0.pull.repo) #\($0.pull.number): \($0.pull.title). \($0.method.label)." } ?? "") {
            guard let merging else { return [] }
            let id = session.id
            return [ConfirmationButton(title: "Merge") { Task { await store.mergePull(id, method: merging.method, headSha: merging.pull.headSha) } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }

    private func warning(_ text: String) -> some View {
        Label(text, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(ItemTone.attention.ink)
            .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
    }

    // MARK: Another pull request

    private var addressMenu: some View {
        Menu {
            Button("Follow another…") { changing = true }
            Button("Stop following") { Task { await store.setPullURL(session.id, nil) } }
        } label: {
            Image(systemName: "ellipsis.circle")
        }
        .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize()
        .help("Follow another pull request, or none")
        .accessibilityLabel("Follow another pull request, or none")
    }

    private var addressField: some View {
        HStack {
            TextField("Paste the address of a pull request", text: $address).textFieldStyle(.roundedBorder).onSubmit(follow)
            Button("Follow", action: follow).disabled(address.trimmingCharacters(in: .whitespaces).isEmpty || pulls.busy.contains(session.id))
            Button("Cancel") { changing = false; pulls.notes[session.id] = nil }
        }
    }

    private func follow() {
        let id = session.id, typed = address
        Task { if await store.setPullURL(id, typed) { address = ""; changing = false } }
    }

    // MARK: What it is

    private func header(_ pull: PullRequest) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(verbatim: "\(pull.repo) #\(pull.number) · \(pull.state.rawValue)").font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                Spacer(minLength: 8)
                if let chip = chip(pull) { ToneChip(chip: chip) }
                addressMenu
            }
            Text(verbatim: pull.title).font(.title3.weight(.semibold)).fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
                .followingDirection(of: pull.title)
            Text(verbatim: "\(pull.branch) into \(pull.baseBranch)" + (pull.fromFork == true ? " · from a fork" : ""))
                .font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).textSelection(.enabled)
        }
    }

    private func chip(_ pull: PullRequest) -> ItemChip? {
        switch pull.state {
        case .merged: return ItemChip("Merged", .good)
        case .closed: return ItemChip("Closed", .neutral)
        case .draft: return ItemChip("Draft", .neutral)
        case .open, .unknown:
            // Said before what GitHub says of merging: it is what the owner has to do.
            if pull.changesRequested == true { return ItemChip("Changes requested", .attention) }
            return pull.mergeState.map { state in
                switch state {
                case .ready: ItemChip("Ready to merge", .good)
                case .conflicts: ItemChip("Conflicts", .bad)
                case .behind: ItemChip("Behind \(pull.baseBranch)", .attention)
                case .reviewMissing: ItemChip("Review missing", .attention)
                case .blocked: ItemChip("Blocked", .attention)
                case .checking: ItemChip("GitHub is checking", .neutral)
                }
            }
        }
    }

    // MARK: Checks

    @ViewBuilder private func checks(_ pull: PullRequest) -> some View {
        let checks = pull.checks ?? []
        section("Checks", count: checks.count)
        if checks.isEmpty { Text("This pull request has no checks.").font(.callout).foregroundStyle(.secondary) }
        ForEach(checks) { check in checkRow(check) }
    }

    private func section(_ title: String, count: Int) -> some View {
        HStack(spacing: 6) {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary).accessibilityAddTraits(.isHeader)
            if count > 0 { CountBadge(count: count) }
        }
        .padding(.top, 6)
    }

    private func checkRow(_ check: PullCheck) -> some View {
        let key = pulls.logKey(session.id, check.id)
        let opens = check.hasLog == true && check.state == .failed
        let open = pulls.openChecks.contains(key)
        return VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                if check.state == .failed { mark(check.id, "Select \(check.name)") }
                Image(systemName: check.state == .failed ? "xmark.circle.fill" : check.state == .passed ? "checkmark.circle.fill"
                      : check.state == .running ? "circle.dotted" : check.state == .queued ? "clock" : "minus.circle")
                    .foregroundStyle(check.state.color)
                if opens {
                    Button { Task { await store.toggleLog(session.id, check: check.id) } } label: {
                        HStack(spacing: 4) {
                            Text(verbatim: check.name).fontWeight(.semibold)
                            Image(systemName: "chevron.right").font(.caption2.weight(.bold)).rotationEffect(.degrees(open ? 90 : 0)).foregroundStyle(.secondary)
                        }
                        .contentShape(Rectangle())
                    }
                    .buttonStyle(.plain)
                    .accessibilityHint(open ? "Hides the log" : "Shows the log")
                } else {
                    Text(verbatim: check.name).fontWeight(check.state == .failed ? .semibold : .regular)
                }
                if let url = check.url.flatMap({ ExternalLinks.safeURL($0) }) {
                    Link(destination: url) { Image(systemName: "arrow.up.right.square") }.foregroundStyle(.secondary).help("Open this check")
                }
                Spacer(minLength: 8)
                Text(verbatim: words(check)).font(.caption).foregroundStyle(.secondary).lineLimit(1).fixedSize()
            }
            if check.state == .failed, let text = check.text, !text.isEmpty { MarkdownView(text: text, allowLinks: false).font(.callout) }
            if open && opens { log(check, key: key) }
        }
    }

    private func words(_ check: PullCheck) -> String {
        let time = check.durationSeconds.map { $0 < 60 ? "\($0) s" : "\($0 / 60) min" }
        switch check.state {
        case .failed: return time.map { "failed after \($0)" } ?? "failed"
        case .passed: return time.map { "passed, \($0)" } ?? "passed"
        default: return check.state.rawValue
        }
    }

    @ViewBuilder private func log(_ check: PullCheck, key: String) -> some View {
        switch pulls.logs[key] {
        case .loaded(let log):
            VStack(alignment: .leading, spacing: 6) {
                if let step = log.step { Text(verbatim: "Step: \(step)").font(.caption).foregroundStyle(.secondary) }
                LogBox(text: log.shownText)
                HStack {
                    if log.truncated == true { Text("Only the part around the error.").font(.caption).foregroundStyle(.secondary) }
                    Spacer(minLength: 0)
                    sendButton("Send to agent") { await store.sendPull(session.id, checks: [check.id]) }
                }
            }
        case .failed(let sentence): warning(sentence)
        default: ProgressView().controlSize(.small)
        }
    }

    // MARK: Comments

    @ViewBuilder private func comments(_ pull: PullRequest) -> some View {
        let threads = pull.threads ?? []
        if !threads.isEmpty {
            section("Comments not resolved", count: threads.count)
            // Core lists them by file.
            let first = Set(threads.indices.filter { $0 == 0 || threads[$0 - 1].path != threads[$0].path }.map { threads[$0].id })
            ForEach(threads) { thread in
                VStack(alignment: .leading, spacing: 8) {
                    if first.contains(thread.id) {
                        Text(verbatim: thread.path).font(.system(.caption, design: .monospaced).weight(.semibold)).lineLimit(1).truncationMode(.middle)
                    }
                    threadCard(thread)
                }
            }
        }
    }

    private func threadCard(_ thread: ReviewThread) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                mark(thread.id, "Select the comment on \(thread.path)")
                Text(verbatim: thread.line.map { "Line \($0)" } ?? "The file").font(.caption.weight(.semibold))
                if thread.outdated == true { Text("the line has changed since").font(.caption).foregroundStyle(.secondary) }
                Spacer(minLength: 0)
                if let url = thread.url.flatMap({ ExternalLinks.safeURL($0) }) {
                    Link(destination: url) { Image(systemName: "arrow.up.right.square") }.foregroundStyle(.secondary).help("Open this comment")
                }
            }
            ForEach(Array(thread.comments.enumerated()), id: \.offset) { _, comment in
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: [comment.author, comment.at?.relative].compactMap { $0 }.joined(separator: " · ")).font(.caption).foregroundStyle(.secondary)
                    MarkdownView(text: comment.body, allowLinks: false).font(.callout)
                }
            }
            HStack { Spacer(minLength: 0); sendButton("Send to agent") { await store.sendPull(session.id, threads: [thread.id]) } }
        }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 8).fill(.quaternary.opacity(0.6)))
    }

    private func mark(_ id: String, _ label: String) -> some View {
        Toggle(label, isOn: Binding(get: { pulls.selected[session.id]?.contains(id) == true }, set: { on in
            if on { pulls.selected[session.id, default: []].insert(id) } else { pulls.selected[session.id]?.remove(id) }
        }))
        .toggleStyle(.checkbox).labelsHidden()
    }

    private func sendButton(_ title: String, _ send: @escaping () async -> Void) -> some View {
        Button(title) { Task { await send() } }.controlSize(.small).disabled(pulls.busy.contains(session.id))
    }

    // MARK: What can be done

    private func footer(_ pull: PullRequest) -> some View {
        let failed = (pull.checks ?? []).filter { $0.state == .failed }.map(\.id), threads = (pull.threads ?? []).map(\.id)
        let marked = pulls.selected[session.id] ?? []
        let chosen = (failed + threads).filter(marked.contains)
        let busy = pulls.busy.contains(session.id)
        let method = self.method ?? pull.mergeMethods?.first
        return VStack(alignment: .leading, spacing: 8) {
            if let note = pulls.notes[session.id] { warning(note) }
            HStack(spacing: 8) {
                if let url = ExternalLinks.safeURL(pull.url) { Link("Open in GitHub", destination: url) }
                Spacer(minLength: 8)
                if busy { ProgressView().controlSize(.small) }
                if !failed.isEmpty || !threads.isEmpty, pull.state == .open || pull.state == .draft {
                    Button(chosen.isEmpty ? "Send all to agent" : "Send \(chosen.count) to agent") {
                        Task {
                            await store.sendPull(session.id, checks: failed.filter(chosen.contains), threads: threads.filter(chosen.contains), all: chosen.isEmpty)
                        }
                    }
                    .buttonStyle(SignalButtonStyle(compact: true)).disabled(busy)
                }
                switch pull.state {
                case .draft: Button("Ready for review") { Task { await store.readyPull(session.id, url: pull.url) } }.disabled(busy)
                case .open:
                    if let method {
                        if (pull.mergeMethods?.count ?? 0) > 1 {
                            Picker("Method", selection: Binding(get: { method }, set: { self.method = $0 })) {
                                ForEach(pull.mergeMethods ?? [], id: \.self) { Text($0.label).tag($0) }
                            }
                            .labelsHidden().fixedSize()
                        }
                        if pull.mergeState == .ready {
                            Button("Merge…") { merging = (method, pull) }.buttonStyle(SignalButtonStyle(compact: true)).disabled(busy)
                        } else {
                            Button("Merge…") {}.disabled(true).help("GitHub does not allow it yet.")
                        }
                    }
                case .merged:
                    if session.state != .done {
                        Button("Finish agent") { store.finishRequested = session.id; store.closePanel() }.buttonStyle(SignalButtonStyle(compact: true))
                    }
                case .closed, .unknown: EmptyView()
                }
            }
        }
        .padding(.horizontal, 16).padding(.vertical, 10)
    }
}

/// The part of a log around its error: monospaced, scrolled both ways, at most as high as a third of a window.
private struct LogBox: View {
    let text: String
    @State private var height: CGFloat = 0

    var body: some View {
        ScrollView([.vertical, .horizontal]) {
            Text(verbatim: text).font(.system(size: 11, design: .monospaced)).textSelection(.enabled)
                .fixedSize()
                .padding(10)
                .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { height = $0 }
        }
        // The end is where it fails.
        .defaultScrollAnchor(.bottomLeading)
        .frame(height: min(max(height, 40), 260))
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 6).fill(ItemTone.bad.fill.opacity(0.5)))
    }
}
