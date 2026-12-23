import SwiftUI
import SwitchyardKit

struct InboxView: View {
    @Environment(AppStore.self) private var store
    @State private var refreshing = false
    @State private var pageWidth: CGFloat = 0
    @State private var refreshErrors: [String] = []
    @State private var dismissQuestion: ConfirmationQuestion?

    private var items: [SourceItem] { store.shownInbox }

    /// The selected item. It stays when "Unseen only" takes it off the list because it is now seen.
    private var selected: SourceItem? {
        guard let item = store.shownItem(store.inboxSelection),
              store.inboxSource == nil || item.source == store.inboxSource, store.matchesSearch(item) else { return nil }
        return item
    }

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
            SourceProblemRows()
            HStack(spacing: 12) {
                Picker("Source", selection: $store.inboxSource) {
                    Text("All").tag(SourceKind?.none)
                    ForEach(store.settings.enabledSources, id: \.self) { Text($0.label).tag(SourceKind?.some($0)) }
                }
                .pickerStyle(.segmented).labelsHidden().fixedSize()
                Toggle("Unseen only", isOn: $store.inboxUnseenOnly).toggleStyle(.checkbox)
                Toggle("Show dismissed", isOn: $store.includeDismissed).toggleStyle(.checkbox)
                    .onChange(of: store.includeDismissed) { _, _ in Task { await store.reloadInbox() } }
                Spacer()
                Button("Dismiss all") { dismissQuestion = store.dismissAllQuestion() }
                    .fixedSize()
                    .disabled(!items.contains { !$0.dismissed } || store.connection != .connected)
                Button { Task { await refresh() } } label: {
                    HStack(spacing: 5) { if refreshing { ProgressView().controlSize(.small) } else { Image(systemName: "arrow.clockwise") }; Text("Refresh") }
                }
                .disabled(refreshing || store.connection != .connected)
            }
            .controlSize(.small)
            .disabled(store.settings.enabledSources.isEmpty)
            .padding(.horizontal, 12).padding(.vertical, 6)
            if !refreshErrors.isEmpty {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(refreshErrors, id: \.self) { Label($0, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(.red).textSelection(.enabled) }
                }
                .padding(.horizontal, 12).padding(.vertical, 6).frame(maxWidth: .infinity, alignment: .leading).background(.red.opacity(0.1))
            }
            Divider()
            if store.settings.enabledSources.isEmpty {
                ContentUnavailableView {
                    Label("No sources connected", systemImage: "tray")
                } description: {
                    Text("Turn on Jira, GitHub or Slack in Settings and the items assigned to you will show up here.")
                } actions: {
                    Button("Open Settings") { store.route = .settings }.buttonStyle(SignalButtonStyle())
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if items.isEmpty && selected == nil {
                EmptyState(title: store.inbox.isEmpty ? "Inbox is empty" : "Nothing matches", symbol: "tray",
                           message: store.inbox.isEmpty ? "New tickets, pull requests and marked Slack messages appear here after the next poll (every \(store.settings.pollIntervalSeconds) seconds)." : "Change the filters or the search to see more.")
            } else {
                HStack(spacing: 0) {
                    List(items, selection: $store.inboxSelection) { item in
                        InboxRow(item: item).tag(item.id as String?)
                    }
                    // The list gives way first: the item is what is read.
                    .frame(width: min(420, max(280, pageWidth * 0.36)))
                    Divider()
                    Group {
                        if let item = selected {
                            // A new item starts at its top; news about the shown one leaves the place where it is.
                            InboxDetail(item: item) { store.sendItemId = item.id }.id(item.id)
                        } else {
                            EmptyState(title: "Select an item", symbol: "text.page")
                        }
                    }
                    .frame(maxWidth: .infinity)
                }
                .frame(maxHeight: .infinity)
                .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { pageWidth = $0 }
                .background { ClickWatcher(store: store) }
            }
        }
        .navigationTitle("Inbox")
        .confirmation(dismissQuestion, onEnded: { dismissQuestion = nil })
        .task(id: items.count) { store.selectInboxItemIfNone() }
        .sheet(item: Binding(get: { store.shownItem(store.sendItemId) }, set: { store.sendItemId = $0?.id })) { SendToAgentSheet(item: $0) }
        .onChange(of: store.inboxSelection, initial: true) { _, _ in Task { await store.showSelectedItem() } }
        .onDisappear { store.closeItem() }
    }

    private func refresh() async {
        refreshing = true
        refreshErrors = await store.refreshInbox()
        refreshing = false
    }
}

/// A click into the list or the item says that the owner looks at what is selected, also when it changes
/// no selection. It takes nothing away from what is clicked.
private struct ClickWatcher: NSViewRepresentable {
    let store: AppStore

    func makeNSView(context: Context) -> Watcher { Watcher(store: store) }
    func updateNSView(_ view: Watcher, context: Context) {}
    static func dismantleNSView(_ view: Watcher, coordinator: ()) { view.remove() }

    final class Watcher: NSView {
        private let store: AppStore
        private var monitor: Any?
        init(store: AppStore) { self.store = store; super.init(frame: .zero) }
        required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            remove()
            guard window != nil else { return }
            store.inboxOnScreen = { [weak self] in self?.window?.occlusionState.contains(.visible) == true }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .leftMouseDown) { [weak self] event in
                MainActor.assumeIsolated { self?.saw(event) }
                return event
            }
        }

        func remove() {
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
        }

        private func saw(_ event: NSEvent) {
            guard let window, event.window === window, bounds.contains(convert(event.locationInWindow, from: nil)) else { return }
            let store = store, selected = store.inboxSelection
            // After the click has done its work: one that moves the selection, or dismisses the item, was not for reading it.
            RunLoop.main.perform(inModes: [.default]) {
                MainActor.assumeIsolated { if store.inboxSelection == selected { store.ownerClickedSelection() } }
            }
            CFRunLoopWakeUp(CFRunLoopGetMain())
        }
    }
}

private struct InboxRow: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem

    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Circle().fill(item.seen ? Color.clear : Brand.signalOrange).frame(width: 7, height: 7).padding(.top, 5)
                .accessibilityLabel(item.seen ? "Seen" : "Unseen")
            VStack(alignment: .leading, spacing: 4) {
                // A narrow list leaves out the type and the link rather than cutting the number and the status short.
                ViewThatFits(in: .horizontal) {
                    topLine(type: true, link: true)
                    topLine(type: false, link: false)
                    topLine(type: false, link: false, time: false)
                }
                .foregroundStyle(.secondary)
                Text(item.title).fontWeight(item.seen ? .regular : .semibold).lineLimit(2)
                    .followingDirection(of: item.title)
                quietLine
                badges
            }
        }
        .padding(.vertical, 5)
    }

    private func topLine(type: Bool, link: Bool, time: Bool = true) -> some View {
        HStack(spacing: 6) {
            Image(systemName: item.source.symbol).frame(width: 14)
            if let number = item.shortNumber { Text(number).font(.caption.monospaced()).lineLimit(1).fixedSize() }
            if type, let label = item.detail?.typeLabel, !label.isEmpty { Text(label).font(.caption).lineLimit(1).fixedSize() }
            if let chip = item.chips.first { ToneChip(chip: chip) }
            Spacer(minLength: 4)
            if time { Text(item.updatedAt.relative).font(.caption).lineLimit(1).fixedSize() }
            if link, let original = ExternalLinks.link(for: item, jiraBaseUrl: store.settings.jiraBaseUrl) {
                Link(destination: original.url) { Image(systemName: "arrow.up.right.square") }.help(original.label).accessibilityLabel(original.label)
            }
        }
    }

    @ViewBuilder private var quietLine: some View {
        switch item.detail?.digest?.state {
        case .working:
            HStack(spacing: 5) {
                ProgressView().controlSize(.mini)
                Text("Summarizing…")
            }
            .font(.caption).foregroundStyle(ItemTone.info.ink)
        case .failed:
            Label("No summary", systemImage: "exclamationmark.triangle.fill").font(.caption).foregroundStyle(ItemTone.bad.ink)
        default:
            let line = PreviewCache.shared.line(for: item.body)
            if !line.isEmpty { Text(line).font(.caption).foregroundStyle(.secondary).lineLimit(1).followingDirection(of: line) }
        }
    }

    @ViewBuilder private var badges: some View {
        let agent = item.sessionId.flatMap { store.session($0) }
        if !item.changes.isEmpty || item.dismissed || agent != nil {
            HStack(spacing: 6) {
                if !item.changes.isEmpty { Badge(text: "Updated", systemImage: "arrow.triangle.2.circlepath") }
                if item.dismissed { Badge(text: "Dismissed") }
                if let agent { Badge(text: "Agent: \(agent.state.label)", systemImage: "sparkle") }
            }
            .foregroundStyle(.secondary)
        }
    }
}

struct SendToAgentSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let item: SourceItem
    @State private var repoPath = ""
    @State private var branch = ""
    @State private var baseBranch = "main"
    @State private var agent = AgentKind.claude
    @State private var host = localHostName
    @State private var remoteControl: Bool?
    @State private var working = false
    @State private var suggester: WorkspaceSuggester?
    /// Repositories Core suggested that are not saved ones: the field must be able to show them.
    @State private var suggestedRepos: [RepoCandidate] = []

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Send to agent").font(.title3.weight(.semibold))
            Form {
                HStack {
                    Picker("Repo", selection: Binding(get: { repoPath }, set: { chose(repo: $0) })) {
                        if store.repos.isEmpty && suggestedRepos.isEmpty { Text("No repositories configured").tag("") }
                        ForEach(store.repos) { Text(($0.path as NSString).lastPathComponent).tag($0.path) }
                        ForEach(unsavedSuggestions(suggestedRepos, saved: store.repos), id: \.path) { Text(verbatim: $0.name).tag($0.path) }
                    }
                    Button("Add repository…") { addRepo() }.controlSize(.small)
                }
                if let suggester { SuggestionNotes(suggester: suggester) }
                TextField("Branch", text: $branch).font(.system(.body, design: .monospaced))
                TextField("Base branch", text: $baseBranch).font(.system(.body, design: .monospaced))
                Picker("Agent", selection: $agent) { ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag($0) } }
                Picker("Host", selection: $host) { ForEach(AgentHost.choices(store.hosts), id: \.self) { Text(verbatim: AgentHost.label($0)).tag($0) } }
                RemoteControlToggle(agent: agent, choice: $remoteControl)
            }
            .formStyle(.grouped)
            VStack(alignment: .leading, spacing: 4) {
                Text("Brief preview").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                ScrollView {
                    VStack(alignment: .leading, spacing: 6) {
                        Text(verbatim: item.numberedTitle(separator: ": ")).font(.headline)
                        if item.body.isEmpty { Text("No description.").font(.callout) } else { MarkdownView(text: item.body).font(.callout) }
                        Text(item.url).font(.caption).foregroundStyle(.secondary)
                    }.frame(maxWidth: .infinity, alignment: .leading).padding(8)
                }
                .frame(height: 110)
                .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary))
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { await create() }
                } label: { HStack { if working { ProgressView().controlSize(.small) }; Text("Start agent") } }
                .buttonStyle(SignalButtonStyle()).disabled(working || repoPath.isEmpty || branch.isEmpty).keyboardShortcut(.defaultAction)
            }
        }
        .padding(20).frame(width: 520)
        .onAppear { prefill(); startSuggesting() }
        .onDisappear { suggester?.close() }
        .onChange(of: repoPath) { _, new in
            if let r = store.repos.first(where: { $0.path == new }) { baseBranch = r.defaultBaseBranch; agent = r.defaultAgent }
        }
    }

    private func prefill() {
        branch = BranchNaming.suggest(for: item)
        agent = store.settings.defaultAgent
        if let r = store.repos.first { repoPath = r.path }
    }

    private func startSuggesting() {
        let made = store.makeSuggester { candidate in
            if !suggestedRepos.contains(candidate) { suggestedRepos.append(candidate) }
            repoPath = candidate.path
        }
        suggester = made
        made.askForItem(item.id, agent: agent)
    }

    private func chose(repo: String) {
        repoPath = repo
        suggester?.ownerChose()
    }

    private func addRepo() {
        guard let path = pickFolder(message: "Choose a git repository") else { return }
        let repo = RepoConfig(path: path, defaultBaseBranch: "main", defaultAgent: store.settings.defaultAgent,
                              worktreeRoot: path + "-worktrees")
        Task { if await store.saveRepo(repo) { chose(repo: path) } }
    }

    private func create() async {
        working = true
        // What is on screen is what is sent: the suggestion is never waited for, and a late answer changes nothing.
        suggester?.close()
        let request = CreateSession(name: item.numberedTitle(separator: " "),
                                    workspace: .worktree(repoPath: repoPath, branch: branch, baseBranch: baseBranch.isEmpty ? nil : baseBranch),
                                    sourceItemId: item.id, agent: agent, host: host,
                                    remoteControl: RemoteControlChoice.toSend(agent: agent, setting: store.settings.remoteControl, choice: remoteControl))
        if await store.createAgent(request) != nil { dismiss() }
        working = false
    }
}

struct NewAgentSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    private enum Kind: String, CaseIterable, Identifiable {
        case worktree = "Repo + worktree", folder = "Existing folder", scratch = "Empty scratch folder"
        var id: String { rawValue }
    }
    @State private var name = ""
    @State private var kind = Kind.scratch
    @State private var repoPath = ""
    @State private var branch = ""
    @State private var folder = ""
    @State private var agent = AgentKind.claude
    @State private var host = localHostName
    @State private var prompt = ""
    /// A task typed into the Cmd-K field.
    private func takeTask() { if !store.newAgentTask.isEmpty { prompt = store.newAgentTask; store.newAgentTask = "" } }
    @State private var remoteControl: Bool?
    @State private var working = false
    @State private var suggester: WorkspaceSuggester?
    @State private var suggestedRepos: [RepoCandidate] = []

    private var valid: Bool {
        switch kind {
        case .worktree: return !repoPath.isEmpty
        case .folder: return !folder.isEmpty
        case .scratch: return true
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("New agent").font(.title3.weight(.semibold)).onAppear(perform: takeTask)
            VStack(alignment: .leading, spacing: 4) {
                Text("What should it do?").font(.headline)
                TextEditor(text: $prompt).font(.body).scrollContentBackground(.hidden).padding(6).frame(height: 66)
                    .background(RoundedRectangle(cornerRadius: 8).fill(.background)).overlay(RoundedRectangle(cornerRadius: 8).stroke(.separator))
                Text("Leave it empty to start at a blank terminal.").font(.caption).foregroundStyle(.secondary)
            }
            Form {
                TextField("Name", text: $name, prompt: Text("Untitled agent"))
                Picker("Workspace", selection: Binding(get: { kind }, set: { chose(kind: $0) })) { ForEach(Kind.allCases) { Text($0.rawValue).tag($0) } }
                switch kind {
                case .worktree:
                    HStack {
                        Picker("Repo", selection: Binding(get: { repoPath }, set: { chose(repo: $0) })) {
                            if store.repos.isEmpty && suggestedRepos.isEmpty { Text("No repositories configured").tag("") }
                            ForEach(store.repos) { Text(($0.path as NSString).lastPathComponent).tag($0.path) }
                            ForEach(unsavedSuggestions(suggestedRepos, saved: store.repos), id: \.path) { Text(verbatim: $0.name).tag($0.path) }
                        }
                        Button("Add repository…") { addRepo() }.controlSize(.small)
                    }
                    if let suggester { SuggestionNotes(suggester: suggester) }
                    TextField("Branch", text: $branch, prompt: Text("scratch/<date>-<n>")).font(.system(.body, design: .monospaced))
                case .folder:
                    HStack {
                        TextField("Folder", text: Binding(get: { folder }, set: { chose(folder: $0) })).font(.system(.body, design: .monospaced))
                        Button("Choose…") { if let p = pickFolder(message: "Choose the folder the agent works in") { chose(folder: p) } }
                    }
                    Label("Edits land directly in this folder. There is no worktree and no branch to throw away.", systemImage: "exclamationmark.triangle.fill")
                        .font(.callout).foregroundStyle(Brand.orangeText)
                case .scratch:
                    Text("Creates \(store.settings.scratchRoot)/<id> with git init, so the Diff tab works.").font(.callout).foregroundStyle(.secondary)
                }
                Picker("Agent", selection: $agent) { ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag($0) } }
                Picker("Host", selection: $host) { ForEach(AgentHost.choices(store.hosts), id: \.self) { Text(verbatim: AgentHost.label($0)).tag($0) } }
                RemoteControlToggle(agent: agent, choice: $remoteControl)
            }
            .formStyle(.grouped)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { await create() }
                } label: { HStack { if working { ProgressView().controlSize(.small) }; Text("Start agent") } }
                .buttonStyle(SignalButtonStyle()).disabled(working || !valid).keyboardShortcut(.defaultAction)
            }
        }
        .padding(16).frame(width: 540)
        .onAppear {
            agent = store.settings.defaultAgent
            if let r = store.repos.first { repoPath = r.path }
            suggester = store.makeSuggester { candidate in
                // Not chosen by the owner, so it may set the workspace to a repository.
                if !suggestedRepos.contains(candidate) { suggestedRepos.append(candidate) }
                kind = .worktree
                repoPath = candidate.path
            }
        }
        .onChange(of: prompt) { _, new in suggester?.textChanged(new, agent: agent) }
        .onDisappear { suggester?.close() }
    }

    private func chose(kind new: Kind) { kind = new; suggester?.ownerChose() }
    private func chose(repo: String) { repoPath = repo; suggester?.ownerChose() }
    private func chose(folder new: String) { folder = new; suggester?.ownerChose() }

    private func addRepo() {
        guard let path = pickFolder(message: "Choose a git repository") else { return }
        let repo = RepoConfig(path: path, defaultBaseBranch: "main", defaultAgent: store.settings.defaultAgent,
                              worktreeRoot: path + "-worktrees")
        Task { if await store.saveRepo(repo) { chose(repo: path) } }
    }

    private func create() async {
        working = true
        let workspace: WorkspaceRequest
        switch kind {
        case .worktree: workspace = .worktree(repoPath: repoPath, branch: branch.isEmpty ? nil : branch, baseBranch: store.repos.first { $0.path == repoPath }?.defaultBaseBranch)
        case .folder: workspace = .folder(path: folder)
        case .scratch: workspace = .scratch
        }
        let text = prompt.trimmingCharacters(in: .whitespacesAndNewlines)
        // What is on screen is what is sent: the suggestion is never waited for, and a late answer changes nothing.
        suggester?.close()
        let request = CreateSession(name: name.isEmpty ? nil : name, workspace: workspace, agent: agent, host: host,
                                    firstPrompt: text.isEmpty ? nil : text,
                                    remoteControl: RemoteControlChoice.toSend(agent: agent, setting: store.settings.remoteControl, choice: remoteControl))
        if await store.createAgent(request) != nil { dismiss() }
        working = false
    }
}
