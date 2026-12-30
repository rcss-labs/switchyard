import SwiftUI
import SwitchyardKit

struct InboxView: View {
    @Environment(AppStore.self) private var store
    @State private var refreshing = false
    @State private var refreshErrors: [String] = []
    @State private var dismissQuestion: ConfirmationQuestion?

    @State private var starting: StartPlan?

    /// The picked items that are on screen.
    private var picked: [SourceItem] { store.pickedItems }

    private var items: [SourceItem] { store.shownInbox }

    /// The selected item. It stays when "Unseen only" takes it off the list because it is now seen.
    private var selected: SourceItem? {
        guard let item = store.shownItem(store.inboxSelection),
              store.inboxSource == nil || item.source == store.inboxSource, store.matchesSearch(item) else { return nil }
        return item
    }

    private var sourcePicker: some View {
        @Bindable var store = store
        return Picker("Source", selection: $store.inboxSource) {
            Text("All").tag(SourceKind?.none)
            ForEach(store.filterSources, id: \.self) { Text($0.label).tag(SourceKind?.some($0)) }
        }
        .pickerStyle(.segmented).labelsHidden().fixedSize()
    }

    @ViewBuilder private var listChoices: some View {
        @Bindable var store = store
        Toggle("Unseen only", isOn: $store.inboxUnseenOnly).toggleStyle(.checkbox).fixedSize()
        Toggle("Show dismissed", isOn: $store.includeDismissed).toggleStyle(.checkbox).fixedSize()
            .onChange(of: store.includeDismissed) { _, _ in Task { await store.reloadInbox() } }
    }

    @ViewBuilder private var listButtons: some View {
        Button("Dismiss all") { dismissQuestion = store.dismissAllQuestion() }
            .fixedSize()
            .disabled(!items.contains { !$0.dismissed } || store.connection != .connected)
        Button { Task { await refresh() } } label: {
            HStack(spacing: 5) { if refreshing { ProgressView().controlSize(.small) } else { Image(systemName: "arrow.clockwise") }; Text("Refresh") }
        }
        .fixedSize()
        .disabled(refreshing || store.connection != .connected)
    }

    var body: some View {
        @Bindable var store = store
        VStack(spacing: 0) {
            HoldRow()
            SourceProblemRows()
            // One row where it fits; with many sources in a narrow window the picker gets its own.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 12) {
                    sourcePicker
                    listChoices
                    Spacer()
                    listButtons
                }
                VStack(alignment: .leading, spacing: 6) {
                    sourcePicker
                    HStack(spacing: 12) {
                        listChoices
                        Spacer()
                        listButtons
                    }
                }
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
                    Text(store.noSourcesWords)
                } actions: {
                    Button("Open Settings") { store.openSettings(.sources) }.buttonStyle(SignalButtonStyle())
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if items.isEmpty && selected == nil {
                EmptyState(title: store.inbox.isEmpty ? "Inbox is empty" : "Nothing matches", symbol: "tray",
                           message: store.inbox.isEmpty ? store.emptyInboxWords : "Change the filters or the search to see more.")
            } else {
                // The width comes from outside the row. Measured on the row itself and kept, it followed the list's own
                // width by a part of a point, and for some texts layout never ended.
                GeometryReader { page in
                    HStack(spacing: 0) {
                        List(items, selection: $store.listSelection) { item in
                            InboxRow(item: item).tag(item.id)
                        }
                        .onKeyPress(.space) {
                            guard let id = store.inboxSelection else { return .ignored }
                            store.toggleChecked(id)
                            return .handled
                        }
                        // The list gives way first: the item is what is read.
                        .frame(width: min(420, max(280, page.size.width * 0.36)))
                        Divider()
                        Group {
                            if picked.count >= 2 {
                                InboxSelectionPane(items: picked) { starting = store.makeStartPlan(picked.map(\.id)) }
                                    dismiss: { dismissQuestion = store.dismissQuestion(picked.map(\.id)) }
                            } else if let item = selected {
                                // A new item starts at its top; news about the shown one leaves the place where it is.
                                InboxDetail(item: item) { store.sendItemId = item.id }.id(item.id)
                            } else {
                                EmptyState(title: "Select an item", symbol: "text.page")
                            }
                        }
                        .frame(maxWidth: .infinity)
                    }
                    .frame(maxHeight: .infinity)
                }
                .background { ClickWatcher(store: store) }
            }
        }
        .navigationTitle("Inbox")
        .confirmation(dismissQuestion, onEnded: { dismissQuestion = nil })
        .task(id: items.count) { store.selectInboxItemIfNone() }
        .sheet(item: $starting) { StartAgentsSheet(plan: $0) }
        .sheet(item: Binding(get: { store.shownItem(store.sendItemId) }, set: { store.sendItemId = $0?.id })) { SendToAgentSheet(item: $0) }
        .onChange(of: store.inboxSelection, initial: true) { _, _ in Task { await store.showSelectedItem() } }
        // Back to one item from several: the selection may be what it was.
        .onChange(of: store.picksSeveral) { _, several in if !several { Task { await store.showSelectedItem() } } else { store.closeItem() } }
        .onDisappear { store.closeItem() }
    }

    private func refresh() async {
        refreshing = true
        refreshErrors = await store.refreshInbox()
        refreshing = false
    }
}

/// The caption under the attachments of a start form: OpenCode gets no pictures from Switchyard.
func startFormAttachmentsCaption(_ kinds: AgentKinds, _ agent: AgentKind) -> String {
    kinds.offersPictures(agent) ? "Drop files here, paste a picture, or use the paper clip."
        : "Drop files here or use the paper clip. Pictures are not passed to \(kinds.name(of: agent))."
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
    @State private var hovered = false

    var body: some View {
        let checked = store.inboxChecked.contains(item.id)
        return HStack(alignment: .top, spacing: 8) {
            // One column: the unseen dot, or the check box while picking.
            ZStack {
                Circle().fill(item.seen ? Color.clear : Brand.signalOrange).frame(width: 7, height: 7)
                    .accessibilityLabel(item.seen ? "Seen" : "Unseen")
                    .opacity(hovered || !store.inboxChecked.isEmpty ? 0 : 1)
                RowCheckBox(checked: checked) { store.toggleChecked(item.id) }
                    .opacity(hovered || !store.inboxChecked.isEmpty ? 1 : 0)
            }
            .frame(width: 15, height: 17)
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
        .onHover { hovered = $0 }
    }

    private func topLine(type: Bool, link: Bool, time: Bool = true) -> some View {
        HStack(spacing: 6) {
            Image(systemName: item.source.symbol).frame(width: 14)
            if let number = item.shortNumber { Text(number).font(.caption.monospaced()).lineLimit(1).fixedSize() }
            if type, let label = item.detail?.typeLabel, !label.isEmpty { Text(label).font(.caption).lineLimit(1).fixedSize() }
            if let chip = item.chips.first { ToneChip(chip: chip) }
            Spacer(minLength: 4)
            if time { Text(item.updatedAt.relative).font(.caption).lineLimit(1).fixedSize() }
            if link, let original = ExternalLinks.link(for: item, jiraBaseUrl: store.settings.jiraBaseUrl, yumdrakeUrl: store.settings.yumdrakeUrl) {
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
            let line = item.startedBy ?? PreviewCache.shared.line(for: item.body)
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
    @State private var branchField = BranchField()
    @State private var place = WorkPlace()
    @State private var baseBranch = "main"
    @State private var agent = AgentKind.claude
    @State private var host = localHostName
    @State private var remoteControl: Bool?
    @State private var working = false
    @State private var suggester: WorkspaceSuggester?
    /// Repositories Core suggested that are not saved ones: the field must be able to show them.
    @State private var suggestedRepos: [RepoCandidate] = []
    /// The chosen template, with what the ticket filled. nil: the ticket's brief alone.
    @State private var fill: TemplateFill?
    @State private var files = AttachedFiles()

    /// What the template or the ticket makes, until it is edited.
    private var autoBranch: String { fill?.branch ?? BranchNaming.suggest(for: item) }
    private var branch: String { branchField.shown(autoBranch) }
    private var hasTyped: Bool {
        branchField.isTyped || place.hasTypedFolder || !files.chips.isEmpty || fill?.hasTyped == true
    }
    private var ready: Bool { (fill?.isComplete ?? true) && place.isReady(repo: repoPath, branch: branch) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Send to agent").font(.title3.weight(.semibold))
            SheetBody(height: fill == nil ? nil : 450) {
            Form {
                if store.templates.supported == true, !store.templates.list.isEmpty {
                    Picker("Template", selection: Binding(get: { fill?.template.id ?? "" }, set: { use($0) })) {
                        Text("None").tag("")
                        ForEach(store.templates.list) { Text(verbatim: $0.name).tag($0.id) }
                    }
                }
                Picker("Work in", selection: $place.kind) {
                    ForEach(WorkspaceKind.allCases, id: \.self) { Text($0.choice).tag($0) }
                }.pickerStyle(.segmented)
                if place.kind == .worktree {
                HStack {
                    Picker("Repo", selection: Binding(get: { repoPath }, set: { chose(repo: $0) })) {
                        if store.repos.isEmpty && suggestedRepos.isEmpty { Text("No repositories configured").tag("") }
                        ForEach(store.repos) { Text(($0.path as NSString).lastPathComponent).tag($0.path) }
                        ForEach(unsavedSuggestions(suggestedRepos, saved: store.repos), id: \.path) { Text(verbatim: $0.name).tag($0.path) }
                    }
                    Button("Add repository…") { addRepo() }.controlSize(.small)
                }
                if let suggester { SuggestionNotes(suggester: suggester) }
                TextField("Branch", text: Binding(get: { branch }, set: { branchField.set($0, auto: autoBranch) })).font(.system(.body, design: .monospaced))
                TextField("Base branch", text: $baseBranch).font(.system(.body, design: .monospaced))
                }
                if place.kind == .folder {
                    HStack {
                        TextField("Folder", text: $place.folder).font(.system(.body, design: .monospaced))
                        Button("Choose…") { if let p = pickFolder(message: "Choose the folder the agent works in") { place.folder = p } }
                    }
                }
                if place.kind == .scratch {
                    Text("Creates \(store.settings.scratchRoot)/<id> with git init, so the Diff tab works.").font(.callout).foregroundStyle(.secondary)
                }
                Picker("Agent", selection: $agent) { ForEach(store.agentKinds.offered(keeping: agent), id: \.self) { Text(store.agentKinds.name(of: $0)).tag($0) } }
                ForEach(store.agentKinds.startNotes(for: agent), id: \.self) { Text($0).font(.caption).foregroundStyle(.secondary) }
                Picker("Host", selection: $host) { ForEach(AgentHost.choices(store.hosts, including: host), id: \.self) { Text(verbatim: AgentHost.label($0, among: store.hosts)).tag($0) } }
                RemoteControlToggle(agent: agent, choice: $remoteControl)
            }
            .formStyle(.grouped)
            .fixedSize(horizontal: false, vertical: fill != nil)
            if fill != nil {
                TemplateFillView(fill: Binding(get: { fill ?? TemplateFill(AgentTemplate(name: "", firstPrompt: ""), item: nil) }, set: { fill = $0 }))
                Text("The ticket goes to the agent too, as its brief.").font(.caption).foregroundStyle(.secondary)
            } else {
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
            }
            }
            if store.attachmentsSupported {
                AttachmentsField(files: files, caption: startFormAttachmentsCaption(store.agentKinds, agent))
                if let message = files.askWithoutFiles { WithoutFilesNote(message: message) { Task { await create(withoutFiles: true) } } }
            }
            AccountPreviewLine(repo: place.path(repo: repoPath), host: host)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { await create() }
                } label: { HStack { if working { ProgressView().controlSize(.small) }; Text("Start agent") } }
                .buttonStyle(SignalButtonStyle()).disabled(working || !ready).keyboardShortcut(.defaultAction)
            }
        }
        .padding(20).frame(width: 520)
        .countsAsUnsaved(hasTyped ? "An agent for a ticket is not started." : nil)
        .takesFiles(store.attachmentsSupported ? files : nil)
        .task(id: store.bundles.supported) { files.takesBundles = store.bundles.supported }
        .onDisappear { files.discard() }
        .onAppear { prefill(); startSuggesting() }
        .onDisappear { suggester?.close() }
        .onChange(of: repoPath) { _, new in
            if let r = store.repos.first(where: { $0.path == new }) {
                baseBranch = fill?.template.baseBranch ?? r.defaultBaseBranch
                // Without a repository its agent means nothing.
                if place.kind == .worktree { agent = fill?.template.agent ?? r.defaultAgent }
            }
        }
        .onChange(of: place.kind) { _, new in
            guard fill?.template.agent == nil else { return }
            let usual = store.settings.defaultAgent, ofRepo = store.repos.first { $0.path == repoPath }?.defaultAgent ?? usual
            // An agent the owner picked stays.
            if new == .worktree { if agent == usual { agent = ofRepo } } else if agent == ofRepo { agent = usual }
        }
    }

    private func prefill() {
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

    private func use(_ id: String) {
        let template = store.templates.list.first { $0.id == id }
        fill = template.map { TemplateFill($0, item: store.shownItem(item.id) ?? item, keeping: fill) }
        branchField = BranchField()
        place.take(template)
        guard let template else { return }
        if let path = template.repoPath, template.workspace == .worktree {
            if !store.repos.contains(where: { $0.path == path }) {
                let repo = RepoCandidate(path: path, name: (path as NSString).lastPathComponent)
                if !suggestedRepos.contains(repo) { suggestedRepos.append(repo) }
            }
            chose(repo: path)
        }
        if let base = template.baseBranch { baseBranch = base }
        if let other = template.agent { agent = other }
        host = template.host ?? localHostName
        remoteControl = template.remoteControl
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

    private func create(withoutFiles: Bool = false) async {
        guard !working else { return }
        working = true
        // What is on screen is what is sent: the suggestion is never waited for, and a late answer changes nothing.
        suggester?.close()
        let request = CreateSession(name: item.numberedTitle(separator: " "),
                                    workspace: place.request(repo: repoPath, branch: branch, baseBranch: baseBranch),
                                    sourceItemId: item.id, agent: agent, host: host, firstPrompt: fill.map(\.message),
                                    remoteControl: RemoteControlChoice.toSend(agent: agent, setting: store.settings.remoteControl, choice: remoteControl))
        if await store.startAgent(request, with: files, withoutThem: withoutFiles) { dismiss() }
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
    /// A task typed into the Cmd-K field, or the text a link brought.
    private func takeTask() {
        if !store.newAgentTask.isEmpty { prompt = store.newAgentTask; store.newAgentTask = "" }
        takeLinkText()
    }
    @State private var linked = LinkedPrompt()
    private func linkNote(_ text: String) -> some View {
        Label(text, systemImage: "link").font(.callout).foregroundStyle(Brand.orangeText).fixedSize(horizontal: false, vertical: true)
    }
    private func takeLinkText() {
        guard let text = store.newAgentLinkText else { return }
        store.newAgentLinkText = nil
        linked.take(text, into: &prompt, hidden: fill != nil)
    }
    @State private var remoteControl: Bool?
    @State private var working = false
    @State private var suggester: WorkspaceSuggester?
    @State private var suggestedRepos: [RepoCandidate] = []
    /// The chosen template with what is typed into its blanks. nil: "Empty".
    @State private var fill: TemplateFill?
    @State private var baseBranch: String?
    @State private var saving: AgentTemplate?
    /// The tool the limits suggested when the form was opened.
    @State private var suggestedByLimits: AgentKind?
    @State private var files = AttachedFiles()

    private var offersTemplates: Bool { store.templates.supported == true && !store.templates.list.isEmpty }
    /// What is typed, else what the pattern makes.
    private var shownBranch: Binding<String> {
        Binding(get: { branch.isEmpty ? fill?.branch ?? "" : branch }, set: { branch = $0 == fill?.branch ? "" : $0 })
    }

    private var hasTyped: Bool {
        let template = fill?.template
        let written = [prompt, branch, name == template?.name ? "" : name, folder == template?.repoPath ? "" : folder]
        return written.contains { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty } || !files.chips.isEmpty || fill?.hasTyped == true
    }

    private var valid: Bool {
        if let fill, !fill.isComplete { return false }
        switch kind {
        case .worktree: return !repoPath.isEmpty
        case .folder: return !folder.isEmpty
        case .scratch: return true
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("New agent").font(.title3.weight(.semibold)).onAppear(perform: takeTask)
            SheetBody(height: offersTemplates ? (store.attachmentsSupported ? 524 : 480) - (store.accounts.supported ? 28 : 0) : nil) {
            if offersTemplates {
                TemplateCards(templates: store.templates.list, selected: fill?.template.id) { use($0) }
            }
            if linked.refused { linkNote("The text here was kept.") }
            if fill != nil {
                TemplateFillView(fill: Binding(get: { fill ?? TemplateFill(AgentTemplate(name: "", firstPrompt: ""), item: nil) }, set: { fill = $0 }))
            } else {
            VStack(alignment: .leading, spacing: 4) {
                Text("What should it do?").font(.headline)
                if linked.fromLink && !prompt.isEmpty { linkNote("Filled in from a link. Read it before you start.") }
                TextEditor(text: $prompt).font(.body).scrollContentBackground(.hidden).padding(6).frame(height: 66)
                    .background(RoundedRectangle(cornerRadius: 8).fill(.background)).overlay(RoundedRectangle(cornerRadius: 8).stroke(.separator))
                Text("Leave it empty to start at a blank terminal.").font(.caption).foregroundStyle(.secondary)
            }
            }
            if store.attachmentsSupported { AttachmentsField(files: files, caption: startFormAttachmentsCaption(store.agentKinds, agent)) }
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
                    TextField("Branch", text: shownBranch, prompt: Text("scratch/<date>-<n>")).font(.system(.body, design: .monospaced))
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
                Picker("Agent", selection: $agent) { ForEach(store.agentKinds.offered(keeping: agent), id: \.self) { Text(store.agentKinds.name(of: $0)).tag($0) } }
                ForEach(store.agentKinds.startNotes(for: agent), id: \.self) { Text($0).font(.caption).foregroundStyle(.secondary) }
                if agent == suggestedByLimits { Text("\(agent.label) has more left").font(.caption).foregroundStyle(.secondary) }
                Picker("Host", selection: $host) { ForEach(AgentHost.choices(store.hosts, including: host), id: \.self) { Text(verbatim: AgentHost.label($0, among: store.hosts)).tag($0) } }
                RemoteControlToggle(agent: agent, choice: $remoteControl)
            }
            .formStyle(.grouped)
            // With cards and blanks above it, the form keeps its own height instead of scrolling in a slit.
            .fixedSize(horizontal: false, vertical: offersTemplates)
            }
            if let message = files.askWithoutFiles { WithoutFilesNote(message: message) { Task { await create(withoutFiles: true) } } }
            AccountPreviewLine(repo: kind == .worktree ? (repoPath.isEmpty ? nil : repoPath) : kind == .folder ? (folder.isEmpty ? nil : folder) : nil, host: host)
            HStack {
                if store.templates.supported == true {
                    Button("Save as template…") { saving = asTemplate() }
                }
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { await create() }
                } label: { HStack { if working { ProgressView().controlSize(.small) }; Text("Start agent") } }
                .buttonStyle(SignalButtonStyle()).disabled(working || !valid)
                // A link can open this sheet under a hand on the Return key: its unread text is not sent by that.
                .keyboardShortcut(linked.isAsGiven && fill == nil ? nil : KeyboardShortcut.defaultAction)
            }
        }
        .padding(16).frame(width: offersTemplates ? 620 : 540)
        .countsAsUnsaved(hasTyped ? "A new agent is not started." : nil)
        .takesFiles(store.attachmentsSupported ? files : nil)
        .task(id: store.bundles.supported) { files.takesBundles = store.bundles.supported }
        .onDisappear { files.discard() }
        .sheet(item: $saving) { SaveTemplateSheet(template: $0) }
        .onAppear {
            agent = store.suggestedAgentForNew ?? store.settings.defaultAgent
            suggestedByLimits = store.suggestedAgentForNew
            if let r = store.repos.first { repoPath = r.path }
            suggester = store.makeSuggester { candidate in
                // Not chosen by the owner, so it may set the workspace to a repository.
                if !suggestedRepos.contains(candidate) { suggestedRepos.append(candidate) }
                kind = .worktree
                repoPath = candidate.path
            }
            if let id = store.newAgentTemplate {
                store.newAgentTemplate = nil
                use(store.templates.list.first { $0.id == id })
            }
        }
        // No suggestion for a link's text until the owner edits it: asking sends it to Claude Code or Codex.
        .onChange(of: prompt) { _, new in if linked.mayAsk(new) { suggester?.textChanged(new, agent: agent) } }
        .onChange(of: store.newAgentLinkText) { _, _ in takeLinkText() }
        .onDisappear { suggester?.close() }
    }

    /// A template fills the form; "Empty" leaves it as it is.
    private func use(_ template: AgentTemplate?) {
        guard template?.id != fill?.template.id else { return }
        fill = template.map { TemplateFill($0, item: nil, keeping: fill) }
        branch = ""
        baseBranch = template?.baseBranch
        guard let template else { return }
        name = template.name
        agent = template.agent ?? suggestedByLimits ?? store.settings.defaultAgent
        host = template.host ?? localHostName
        remoteControl = template.remoteControl
        switch template.workspace {
        case .worktree:
            chose(kind: .worktree)
            if let path = template.repoPath {
                if !store.repos.contains(where: { $0.path == path }) {
                    let repo = RepoCandidate(path: path, name: (path as NSString).lastPathComponent)
                    if !suggestedRepos.contains(repo) { suggestedRepos.append(repo) }
                }
                chose(repo: path)
            }
        case .folder:
            chose(kind: .folder)
            if let path = template.repoPath { folder = path }
        case .scratch: chose(kind: .scratch)
        }
    }

    private func asTemplate() -> AgentTemplate {
        let used = fill?.template
        let path = kind == .worktree ? repoPath : kind == .folder ? folder : ""
        return AgentTemplate(name: used == nil ? name : "", color: used?.color ?? .grey, agent: agent,
                             host: host == localHostName ? nil : host,
                             workspace: kind == .worktree ? .worktree : kind == .folder ? .folder : .scratch,
                             repoPath: path.isEmpty ? nil : path, baseBranch: baseBranch,
                             branchPattern: used?.branchPattern ?? (branch.isEmpty ? nil : branch),
                             firstPrompt: used?.firstPrompt ?? prompt, remoteControl: remoteControl)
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

    private func create(withoutFiles: Bool = false) async {
        guard !working else { return }
        working = true
        let workspace: WorkspaceRequest
        switch kind {
        case .worktree:
            let typed = shownBranch.wrappedValue
            workspace = .worktree(repoPath: repoPath, branch: typed.isEmpty ? nil : typed,
                                  baseBranch: baseBranch ?? store.repos.first { $0.path == repoPath }?.defaultBaseBranch)
        case .folder: workspace = .folder(path: folder)
        case .scratch: workspace = .scratch
        }
        let text = (fill?.message ?? prompt).trimmingCharacters(in: .whitespacesAndNewlines)
        // What is on screen is what is sent: the suggestion is never waited for, and a late answer changes nothing.
        suggester?.close()
        let request = CreateSession(name: name.isEmpty ? nil : name, workspace: workspace, agent: agent, host: host,
                                    firstPrompt: text.isEmpty ? nil : text,
                                    remoteControl: RemoteControlChoice.toSend(agent: agent, setting: store.settings.remoteControl, choice: remoteControl))
        if await store.startAgent(request, with: files, withoutThem: withoutFiles) { dismiss() }
        working = false
    }
}
