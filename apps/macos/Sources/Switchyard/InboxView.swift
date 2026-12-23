import SwiftUI
import SwitchyardKit

struct InboxView: View {
    @Environment(AppStore.self) private var store
    @State private var selection: String?
    @State private var refreshing = false
    @State private var refreshErrors: [String] = []

    private var items: [SourceItem] {
        store.inbox.filter { item in
            (store.inboxSource == nil || item.source == store.inboxSource)
                && (!store.inboxUnseenOnly || !item.seen)
                && store.matchesSearch(item)
        }
    }

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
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
            } else if items.isEmpty {
                EmptyState(title: store.inbox.isEmpty ? "Inbox is empty" : "Nothing matches", symbol: "tray",
                           message: store.inbox.isEmpty ? "New tickets, pull requests and saved Slack messages appear here after the next poll (every \(store.settings.pollIntervalSeconds) seconds)." : "Change the filters or the search to see more.")
            } else {
                HStack(spacing: 0) {
                    List(items, selection: $selection) { item in
                        InboxRow(item: item).tag(item.id as String?)
                    }
                    .frame(minWidth: 340, idealWidth: 420, maxWidth: 480)
                    Divider()
                    Group {
                        if let item = items.first(where: { $0.id == selection }) {
                            InboxDetail(item: item) { store.sendItemId = item.id }
                        } else {
                            EmptyState(title: "Select an item", symbol: "text.page")
                        }
                    }
                    .frame(minWidth: 380, maxWidth: .infinity)
                }
                .frame(maxHeight: .infinity)
            }
        }
        .navigationTitle("Inbox")
        .task(id: items.count) { if selection == nil { selection = (items.first { !$0.seen } ?? items.first)?.id } }
        .sheet(item: Binding(get: { store.sendItemId.flatMap { id in store.inbox.first { $0.id == id } } }, set: { store.sendItemId = $0?.id })) { SendToAgentSheet(item: $0) }
        .onChange(of: selection) { _, id in
            if let item = store.inbox.first(where: { $0.id == id }) { Task { await store.markSeen(item) } }
        }
    }

    private func refresh() async {
        refreshing = true
        refreshErrors = await store.refreshInbox()
        refreshing = false
    }
}

private struct InboxRow: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    var body: some View {
        HStack(alignment: .top, spacing: 8) {
            Circle().fill(item.seen ? Color.clear : Brand.signalOrange).frame(width: 7, height: 7).padding(.top, 6)
                .accessibilityLabel(item.seen ? "Seen" : "Unseen")
            Image(systemName: item.source.symbol).foregroundStyle(.secondary).frame(width: 16).padding(.top, 2)
            VStack(alignment: .leading, spacing: 2) {
                Text(item.title).fontWeight(item.seen ? .regular : .semibold).lineLimit(2)
                HStack(spacing: 6) {
                    Text(item.externalId).font(.caption.monospaced())
                    Badge(text: item.status)
                    if !item.changes.isEmpty { Badge(text: "Updated", systemImage: "arrow.triangle.2.circlepath") }
                    if item.dismissed { Badge(text: "Dismissed") }
                    if let sid = item.sessionId, let s = store.session(sid) { Badge(text: "Agent: \(s.state.label)", systemImage: "sparkle") }
                    Spacer()
                    Text(item.updatedAt.relative).font(.caption).foregroundStyle(.secondary)
                    if let link = ExternalLinks.link(for: item, jiraBaseUrl: store.settings.jiraBaseUrl) {
                        Link(destination: link.url) { Image(systemName: "arrow.up.right.square") }.help(link.label).accessibilityLabel(link.label)
                    }
                }
                .foregroundStyle(.secondary)
                if let preview = item.body.split(whereSeparator: \.isNewline).first.map(String.init) {
                    Text(preview).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                }
            }
        }
        .padding(.vertical, 2)
    }
}

/// Kind, number, status and the link of an item. Never taller than one line, even in the narrowest column.
struct InboxDetailHeader: View {
    let item: SourceItem
    let jiraBaseUrl: String

    var body: some View {
        HStack(spacing: 6) {
            Image(systemName: item.source.symbol)
            Text("\(item.source.label) \(item.externalId)").font(.callout.monospaced()).lineLimit(1).truncationMode(.middle).help(item.externalId)
            Badge(text: item.status)
            Spacer()
            if let link = ExternalLinks.link(for: item, jiraBaseUrl: jiraBaseUrl) {
                Link(destination: link.url) { Label(link.label, systemImage: "arrow.up.right.square") }.lineLimit(1).fixedSize()
            }
        }
    }
}

private struct InboxDetail: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let send: () -> Void

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 12) {
                InboxDetailHeader(item: item, jiraBaseUrl: store.settings.jiraBaseUrl)
                Text(item.title).font(.title2.weight(.semibold))
                if !item.changes.isEmpty {
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Changed since you last looked").font(.caption.weight(.semibold)).foregroundStyle(Brand.orangeText)
                        ForEach(item.changes, id: \.self) { Text("• \($0)").font(.callout) }
                    }
                }
                HStack {
                    if let sid = item.sessionId, store.session(sid) != nil {
                        Button("Open agent") { store.open(agent: sid) }.buttonStyle(SignalButtonStyle())
                    } else {
                        Button("Send to agent") { send() }.buttonStyle(SignalButtonStyle()).disabled(store.connection != .connected)
                    }
                    Button("Dismiss") { Task { await store.dismiss(item) } }.disabled(item.dismissed)
                }
                Divider()
                if item.body.isEmpty { Text("No description.").foregroundStyle(.secondary) } else { MarkdownView(text: item.body) }
            }
            .padding(16)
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
    @State private var policy = "balanced"
    @State private var host = localHostName
    @State private var planFirst = true
    @State private var remoteControl: Bool?
    @State private var allFolders = false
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
                if let suggester { AlsoAllowFolders(suggester: suggester, main: repoPath, host: host, all: $allFolders) }
                TextField("Branch", text: $branch).font(.system(.body, design: .monospaced))
                TextField("Base branch", text: $baseBranch).font(.system(.body, design: .monospaced))
                Picker("Agent", selection: $agent) { ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag($0) } }
                Picker("Policy", selection: $policy) { ForEach(store.policies) { Text($0.name).tag($0.name) } }
                Picker("Host", selection: $host) { ForEach(store.hosts) { Text($0.name).tag($0.name) } }
                Toggle("Plan first", isOn: $planFirst)
                RemoteControlToggle(agent: agent, choice: $remoteControl)
            }
            .formStyle(.grouped)
            KnownGapsNote(agent: agent, host: host)
            VStack(alignment: .leading, spacing: 4) {
                Text("Brief preview").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                ScrollView {
                    VStack(alignment: .leading, spacing: 6) {
                        Text("\(item.externalId): \(item.title)").font(.headline)
                        Text(item.body.isEmpty ? "No description." : item.body).font(.callout)
                        Text(item.url).font(.caption).foregroundStyle(.secondary)
                    }.frame(maxWidth: .infinity, alignment: .leading).padding(8)
                }
                .frame(height: 72)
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
            if let r = store.repos.first(where: { $0.path == new }) { baseBranch = r.defaultBaseBranch; agent = r.defaultAgent; policy = r.defaultPolicy }
        }
    }

    private func prefill() {
        branch = BranchNaming.suggest(externalId: item.externalId, title: item.title)
        agent = store.settings.defaultAgent
        policy = store.policy(named: store.settings.defaultPolicy) != nil ? store.settings.defaultPolicy : (store.policies.first?.name ?? "balanced")
        planFirst = store.settings.planFirstSourced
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
                              defaultPolicy: store.settings.defaultPolicy, worktreeRoot: path + "-worktrees")
        Task { if await store.saveRepo(repo) { chose(repo: path) } }
    }

    private func create() async {
        working = true
        // What is on screen is what is sent: the suggestion is never waited for, and a late answer changes nothing.
        let extras = AllFoldersChoice.toSend(all: allFolders, chosen: suggester?.extraFolders(main: repoPath, host: host) ?? [])
        suggester?.close()
        var request = CreateSession(name: "\(item.externalId) \(item.title)",
                                    workspace: .worktree(repoPath: repoPath, branch: branch, baseBranch: baseBranch.isEmpty ? nil : baseBranch),
                                    sourceItemId: item.id, agent: agent, policy: policy, host: host, planFirst: planFirst,
                                    remoteControl: RemoteControlChoice.toSend(agent: agent, setting: store.settings.remoteControl, choice: remoteControl))
        request.extraFolders = extras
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
    @State private var policy = "balanced"
    @State private var host = localHostName
    @State private var prompt = ""
    @State private var planFirst = false
    @State private var remoteControl: Bool?
    @State var allFolders = false
    @State private var working = false
    @State private var suggester: WorkspaceSuggester?
    @State private var suggestedRepos: [RepoCandidate] = []

    /// The main workspace folder the agent starts in, when there is one.
    private var mainPath: String? {
        switch kind {
        case .worktree: return repoPath.isEmpty ? nil : repoPath
        case .folder: return folder.isEmpty ? nil : folder
        case .scratch: return nil
        }
    }

    private var valid: Bool {
        switch kind {
        case .worktree: return !repoPath.isEmpty
        case .folder: return !folder.isEmpty
        case .scratch: return true
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("New agent").font(.title3.weight(.semibold))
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
                if let suggester { AlsoAllowFolders(suggester: suggester, main: mainPath, host: host, all: $allFolders) }
                Picker("Agent", selection: $agent) { ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag($0) } }
                Picker("Policy", selection: $policy) { ForEach(store.policies) { Text($0.name).tag($0.name) } }
                Picker("Host", selection: $host) { ForEach(store.hosts) { Text($0.name).tag($0.name) } }
                Toggle("Plan first", isOn: $planFirst).disabled(prompt.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty)
                RemoteControlToggle(agent: agent, choice: $remoteControl)
            }
            .formStyle(.grouped)
            KnownGapsNote(agent: agent, host: host)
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
            policy = store.policy(named: store.settings.defaultPolicy) != nil ? store.settings.defaultPolicy : (store.policies.first?.name ?? "balanced")
            planFirst = store.settings.planFirstBlank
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
                              defaultPolicy: store.settings.defaultPolicy, worktreeRoot: path + "-worktrees")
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
        let extras = AllFoldersChoice.toSend(all: allFolders, chosen: suggester?.extraFolders(main: mainPath, host: host) ?? [])
        suggester?.close()
        var request = CreateSession(name: name.isEmpty ? nil : name, workspace: workspace, agent: agent, policy: policy, host: host,
                                    firstPrompt: text.isEmpty ? nil : text, planFirst: text.isEmpty ? nil : planFirst,
                                    remoteControl: RemoteControlChoice.toSend(agent: agent, setting: store.settings.remoteControl, choice: remoteControl))
        request.extraFolders = extras
        if await store.createAgent(request) != nil { dismiss() }
        working = false
    }
}
