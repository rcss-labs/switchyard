import SwiftUI
import SwitchyardKit

struct SettingsView: View {
    @Environment(AppStore.self) private var store
    @AppStorage("settings.pane") private var paneName = SettingsPage.general.rawValue
    private var page: SettingsPage { .chosen(paneName, templates: store.templates.supported, disk: store.copies.supported, telemetry: telemetry.supported, connections: store.servers.savedSupported) }
    @State private var telemetry = TelemetryPageModel()
    @State private var narrow = false

    var body: some View {
        HStack(spacing: 0) {
            SettingsMenu(pages: SettingsPage.shown(templates: store.templates.supported, disk: store.copies.supported, telemetry: telemetry.supported, connections: store.servers.savedSupported), chosen: page,
                         unsaved: { store.hasUnsaved($0) }, select: { paneName = $0.rawValue })
                .frame(width: narrow ? 180 : 216)
            Brand.line.frame(width: 1)
            Group {
                switch page {
                case .general: SettingsDraft(page: .general) { GeneralPane(draft: $0) }
                case .sources: SettingsDraft(page: .sources) { SourcesPane(draft: $0) }
                case .agents: AgentsPane()
                case .repositories: RepositoriesPane()
                case .connections: ConnectionsPane()
                case .credentials: CredentialsPane()
                case .hosts: HostsView(embedded: true)
                case .finish: SettingsDraft(page: .finish) { FinishPane(draft: $0) }
                case .templates: TemplatesPane()
                case .obsidian: SettingsDraft(page: .obsidian) { ObsidianPane(draft: $0) }
                case .telemetry: SettingsDraft(page: .telemetry) { TelemetryPage(model: telemetry, draft: $0) }
                case .disk: CopiesPane()
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .onGeometryChange(for: Bool.self) { $0.size.width < 800 } action: { narrow = $0 }
        .navigationTitle("Settings")
        // Sent to a card, from the Inbox or a notification.
        .onChange(of: store.focusedConnector, initial: true) { _, card in if card != nil { paneName = SettingsPage.sources.rawValue } }
        // Core sends no event when only the times changed.
        .task { await store.reloadConnectors() }
        .task(id: store.connection) { await telemetry.detect(store.client) }
        .sheet(item: Binding(get: { store.connectorForm }, set: { if $0 == nil { store.closeConnectorForm() } })) { ConnectorFormView(model: $0) }
    }
}

/// Edits a copy of the settings; Save writes it all in one call.
private struct SettingsDraft<Content: View>: View {
    @Environment(AppStore.self) private var store
    let page: SettingsPage
    @ViewBuilder let content: (Binding<CoreSettings>) -> Content

    private var drafts: SettingsDrafts { store.settingsDrafts }
    private var binding: Binding<CoreSettings> {
        Binding(get: { drafts.draft(page, stored: store.settings) }, set: { drafts.edit(page, $0, stored: store.settings) })
    }

    var body: some View {
        VStack(spacing: 0) {
            content(binding).frame(maxWidth: .infinity, maxHeight: .infinity)
            if let bar = drafts.bar(page, stored: store.settings) {
                SaveBar(state: bar, saving: drafts.isSaving(page),
                        canSave: drafts.canSave(page, stored: store.settings) && store.connection == .connected) {
                    Task { await store.save(page) }
                } discard: {
                    drafts.revert(page)
                }
            }
        }
        // Also what changed while another page or screen was shown.
        .onAppear { drafts.follow(page, stored: store.settings) }
        .onChange(of: store.settings) { drafts.follow(page, stored: store.settings) }
    }
}

private struct GeneralPane: View {
    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings
    @State private var version: String?

    @AppStorage(ThemePreference.defaultsKey, store: ClientDefaults.current) private var theme = ThemePreference.system.rawValue

    var body: some View {
        SettingsColumn {
            Section("Appearance") {
                Picker("Theme", selection: $theme) { ForEach(ThemePreference.allCases) { Text($0.rawValue).tag($0.rawValue) } }.pickerStyle(.segmented)
                    .onChange(of: theme) { _, new in ThemePreference(rawValue: new)?.apply() }
            }
            Section("Workspaces") {
                folderField("Scratch folders", $draft.scratchRoot)
                folderField("Graduate root", $draft.graduateRoot)
                Toggle("Suggest the repository for a new agent", isOn: $draft.suggestWorkspace)
                Text("Sends the ticket's text and the names, origins and short descriptions of your repositories to Claude Code or Codex")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                if draft.ticketCheck != nil {
                    Toggle("Check whether a ticket is ready for an agent", isOn: Binding(get: { draft.ticketCheck ?? true }, set: { draft.ticketCheck = $0 }))
                    Text("Sends the text of a ticket you open, with its comments, to Claude Code or Codex through your own login.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                if draft.teachSuggestions != nil {
                    Toggle("Look each week for what agents should know", isOn: Binding(get: { draft.teachSuggestions ?? true }, set: { draft.teachSuggestions = $0 }))
                    Text("For projects with an agent in the last 7 days. Off: only when you press Look again.")
                        .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
            UpdateSettingsSection(draft: $draft)
            if store.search.supported {
                Section("Search old work") {
                    LabeledContent("The index of your conversations on this computer") { DeleteIndexButton() }
                }
            }
            DesktopSearchSection()
            Section("Core") {
                LabeledContent("Status") {
                    switch store.connection {
                    case .connected: Label("Connected", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                    case .connecting: Text("Connecting")
                    case .disconnected(let r): Label(r, systemImage: "bolt.slash.fill").foregroundStyle(.red)
                    }
                }
                LabeledContent("Version") { Text(version ?? "unknown") }
            }
        }
        .task(id: store.connection) { version = try? await store.client.ping() }
    }

    private func folderField(_ title: String, _ value: Binding<String>) -> some View {
        HStack {
            Text(title)
            TextField(title, text: value).labelsHidden().multilineTextAlignment(.trailing).font(.system(.body, design: .monospaced))
            Button("Choose…") { if let p = pickFolder(message: title) { value.wrappedValue = p } }
        }
    }
}

private struct SourcesPane: View {
    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings

    var body: some View {
        @Bindable var drafts = store.settingsDrafts
        SettingsColumn(heading: "Sources", sub: "Where inbox items come from. Tokens are never shown again. Core keeps them in your secret store.") {
            ConnectorCardSection(service: .jira, draft: $draft) {
                JqlField(jql: $draft.jiraJql)
                if store.boards.supported { JiraBoardsField(draft: $draft) }
            }
            ConnectorCardSection(service: .github, draft: $draft) {}
            ConnectorCardSection(service: .slack, draft: $draft) {
                TextField("Trigger emoji", text: $draft.slackTriggerEmoji, prompt: Text("robot_face"))
                Text("React to a Slack message with this emoji and it appears in the Inbox, with a summary of the conversation that \(draft.defaultAgent.label) writes. Messages you marked before Slack was connected, or before you changed the emoji, stay out.")
                    .font(.caption).foregroundStyle(Brand.quietInk)
            }
            YumdrakeCardSection(draft: $draft)
            AwsCardSection(draft: $draft, typedAmount: $drafts.awsAmount, typedRegions: $drafts.awsRegions)
            CalendarCardSection()
            Section("Inbox") {
                Stepper(value: $draft.pollIntervalSeconds, in: 30...3600, step: 30) {
                    LabeledContent("Poll every") { Text("\(draft.pollIntervalSeconds) seconds").monospacedDigit() }
                }
            }
        }
    }
}

/// "Let agents state their plan". Not shown for a Core without plans.
private struct PlanReportsRow: View {
    @Environment(AppStore.self) private var store
    @Binding var on: Bool?

    var body: some View {
        if on != nil, store.plan.supported {
            Toggle("Let agents state their plan", isOn: Binding(get: { on ?? true }, set: { on = $0 }))
            Text("An agent is told how to state its plan, and the Plan screen shows it.")
                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// Core's words for everything agents are told. Not shown while there are none.
private struct TaughtTextBlock: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if let taught = store.plan.taughtText {
            Text("What agents are told").font(.caption).foregroundStyle(.secondary)
            Text(verbatim: taught).font(.caption.monospaced()).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 6).fill(Color.primary.opacity(0.05)))
        }
    }
}

private struct AgentsPane: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        SettingsDraft(page: .agents) { draft in
            SettingsColumn {
                Section("Defaults") {
                    Picker("Agent", selection: draft.defaultAgent) { ForEach(store.agentKinds.offered(keeping: draft.wrappedValue.defaultAgent), id: \.self) { Text(store.agentKinds.name(of: $0)).tag($0) } }
                    if draft.wrappedValue.stepLists != nil {
                        Toggle("Let agents keep a list of their steps", isOn: Binding(get: { draft.wrappedValue.stepLists ?? true }, set: { draft.wrappedValue.stepLists = $0 }))
                        Text("Applies to agents started or continued from now on. Nothing is written into the settings of Claude Code or Codex.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    PlanReportsRow(on: draft.planReports)
                    if draft.wrappedValue.teachOpenAgents != nil {
                        Toggle("Tell agents how to open other agents", isOn: Binding(get: { draft.wrappedValue.teachOpenAgents ?? true }, set: { draft.wrappedValue.teachOpenAgents = $0 }))
                        Text("An agent learns the commands yard new and yard list, to open another agent when you ask it to.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    TaughtTextBlock()
                    if draft.wrappedValue.noticeCircles != nil {
                        Toggle("Notify when an agent seems to go in circles", isOn: Binding(get: { draft.wrappedValue.noticeCircles ?? true }, set: { draft.wrappedValue.noticeCircles = $0 }))
                        Text("Off: the bar is shown all the same. Nothing ever stops an agent.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    if draft.wrappedValue.limitNotices != nil {
                        Toggle("Notify about the limits of the plans", isOn: Binding(get: { draft.wrappedValue.limitNotices ?? true }, set: { draft.wrappedValue.limitNotices = $0 }))
                    }
                    if draft.wrappedValue.continueAfterLimit != nil {
                        Toggle("Continue by itself when the limit resets", isOn: Binding(get: { draft.wrappedValue.continueAfterLimit ?? false }, set: { draft.wrappedValue.continueAfterLimit = $0 }))
                        Text("Types \"Continue where you stopped.\" into the agents that a limit stopped. Claude Code is left to continue on its own first. A terminal you typed in since the agent's last message gets nothing.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                    // An older Core has no default for this: the choice is not shown, and nothing is saved for it.
                    if draft.wrappedValue.onLimit != nil {
                        LimitChoiceView(priority: "Default priority", value: Binding(get: { draft.wrappedValue.onLimit ?? .shipped }, set: { draft.wrappedValue.onLimit = $0 }))
                    }
                    if draft.wrappedValue.suggestAgentByLimits != nil {
                        Toggle("Suggest the tool with more left for new agents", isOn: Binding(get: { draft.wrappedValue.suggestAgentByLimits ?? false }, set: { draft.wrappedValue.suggestAgentByLimits = $0 }))
                    }
                    // An older Core does not know the setting: the switch is not shown, and nothing is saved for it.
                    if draft.wrappedValue.remoteControl != nil {
                        Toggle("Remote control for new Claude Code agents", isOn: Binding(get: { draft.wrappedValue.remoteControl ?? true }, set: { draft.wrappedValue.remoteControl = $0 }))
                        Text("Follow and steer an agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
                AccountSettings(draft: draft)
                Section("Programs") {
                    ProgramRow(agent: .claude, path: draft.claudePath)
                    ProgramRow(agent: .codex, path: draft.codexPath)
                    if store.agentKinds.info(.openCode) != nil {
                        ProgramRow(agent: .openCode, path: Binding(get: { draft.wrappedValue.opencodePath ?? "" },
                                                                   set: { draft.wrappedValue.opencodePath = $0 }))
                    }
                    if let note = OtherComputers.pageNote(store.hosts) { Text(note).font(.caption).foregroundStyle(.secondary) }
                }
            }
        }
        .task { await store.loadPrograms(); await store.checkHost(localHostName) }
        // What agents are told is read at once only while it can be seen.
        .onAppear { store.plan.taughtShown(true) }
        .onDisappear { store.plan.taughtShown(false) }
        .background(WindowShown { store.plan.taughtShown($0) })
    }
}

private struct RepositoriesPane: View {
    @Environment(AppStore.self) private var store
    @State private var editing: RepoConfig?

    var body: some View {
        SettingsColumn(heading: "Repositories", sub: "Repos Switchyard knows about, with the defaults used for new agents.") {
            Button("Add repository…") {
                if let path = pickFolder(message: "Choose a git repository") { editing = .added(path: path, agent: store.settings.defaultAgent) }
            }
            .buttonStyle(SignalButtonStyle())
        } content: {
            Section {
                if store.repos.isEmpty { SettingsEmptyNote(title: "No repositories yet", message: "Add one to give new agents sensible defaults.") }
                ForEach(store.repos) { repo in
                    HStack(spacing: 10) {
                        Image(systemName: "folder").foregroundStyle(Brand.quietInk).accessibilityHidden(true)
                        VStack(alignment: .leading, spacing: 2) {
                            Text(repo.path).font(.system(.body, design: .monospaced)).lineLimit(1).truncationMode(.middle).help(repo.path)
                            Text(verbatim: "Base \(repo.defaultBaseBranch), \(repo.defaultAgent.label), worktrees in \(repo.worktreeRoot)")
                                .font(.caption).foregroundStyle(Brand.quietInk).lineLimit(1).truncationMode(.middle).help(repo.worktreeRoot)
                        }
                        Spacer(minLength: 8)
                        Button("Edit") { editing = repo }.accessibilityLabel("Edit \((repo.path as NSString).lastPathComponent)")
                    }
                }
            }
        }
        .sheet(item: $editing) { RepoEditor(repo: $0) }
    }
}

/// Which `claude` or `codex` is used on this computer, and a way to choose another. Empty means automatic.
private struct ProgramRow: View {
    @Environment(AppStore.self) private var store
    let agent: AgentKind
    @Binding var path: String

    private var program: AgentProgram? { store.programs.first { $0.agent == agent } }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(agent.label).fontWeight(.medium)
            HStack {
                TextField(agent.label, text: $path, prompt: Text("Found automatically")).labelsHidden()
                    .textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced))
                Button("Choose…") { if let p = pickProgram(message: "Choose the \(agent.label) program") { path = p } }
                Button("Automatic") { path = "" }.disabled(path.isEmpty)
            }
            status
            if agent == .openCode, let cli = store.hostChecks[localHostName]?.clis.first(where: { $0.agent == agent }) {
                checkLines(AgentCheckView(cli: cli, name: store.agentKinds.name(of: agent)))
            }
        }
    }

    @ViewBuilder private func checkLines(_ view: AgentCheckView) -> some View {
        if let version = view.version { Text(verbatim: "Version \(version)").foregroundStyle(.secondary) }
        if let providers = view.providers { Text(providers).foregroundStyle(.secondary) }
        if let command = view.command {
            Text(command).font(.system(.body, design: .monospaced)).textSelection(.enabled)
                .accessibilityLabel(Text(verbatim: "Command: \(command)"))
        }
        if let problem = view.problem { Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange) }
    }

    @ViewBuilder private var status: some View {
        if store.programsSupported == false {
            EmptyView()
        } else if let program {
            if let problem = program.problem {
                Label(problem, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange)
            } else if let found = program.path {
                Text("\(program.source == .setting ? "Using" : "Found"): \(found)").foregroundStyle(.secondary).textSelection(.enabled)
            } else {
                Label("Not found. Install it or choose it here.", systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange)
            }
        } else if store.programsLoading {
            HStack(spacing: 6) { ProgressView().controlSize(.small); Text("Looking…").foregroundStyle(.secondary) }
        }
    }
}

private struct RepoEditor: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State var repo: RepoConfig

    init(repo: RepoConfig) { _repo = State(initialValue: repo) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Repository").font(.headline)
            Form {
                LabeledContent("Path") { Text(repo.path).font(.system(.callout, design: .monospaced)).textSelection(.enabled) }
                TextField("Default base branch", text: $repo.defaultBaseBranch)
                Picker("Default agent", selection: $repo.defaultAgent) { ForEach(store.agentKinds.offered(keeping: repo.defaultAgent), id: \.self) { Text(store.agentKinds.name(of: $0)).tag($0) } }
                HStack {
                    TextField("Worktree root", text: $repo.worktreeRoot).font(.system(.body, design: .monospaced))
                    Button("Choose…") { if let p = pickFolder(message: "Worktree root") { repo.worktreeRoot = p } }
                }
            }.formStyle(.grouped)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Save") { Task { if await store.saveRepo(repo) { dismiss() } } }.buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction)
            }
        }.padding(20).frame(width: 520)
    }
}

private struct FinishPane: View {
    @Binding var draft: CoreSettings
    var body: some View {
        SettingsColumn {
            Section("Steps that are on by default when finishing an agent") {
                Toggle("Open a draft pull request linked to the source", isOn: $draft.finishDefaults.openDraftPr)
                Toggle("Comment on the ticket, issue or thread with a summary and PR link", isOn: $draft.finishDefaults.commentBack)
                Toggle("Remove the worktree", isOn: $draft.finishDefaults.removeWorktree)
                Toggle("Export plan, decisions and summary to Obsidian", isOn: $draft.finishDefaults.exportToObsidian)
            }
            Section { Text("Comments are posted as you and end with \"via Switchyard\". Each step can still be changed when you finish an agent.").font(.caption).foregroundStyle(.secondary) }
        }
    }
}

private struct ObsidianPane: View {
    @Binding var draft: CoreSettings
    var body: some View {
        SettingsColumn {
            Section("Export folder") {
                HStack {
                    TextField("Folder", text: $draft.obsidianExportDir, prompt: Text("Not set")).font(.system(.body, design: .monospaced))
                    Button("Choose…") { if let p = pickFolder(message: "Choose the Obsidian folder for exports") { draft.obsidianExportDir = p } }
                }
                if draft.obsidianExportDir.isEmpty {
                    Label("Exporting is unavailable until a folder is set.", systemImage: "info.circle").font(.callout).foregroundStyle(.secondary)
                }
            }
            Section { Text("Each agent exports one note with its plan, decisions and summary. Existing files are never overwritten.").font(.caption).foregroundStyle(.secondary) }
        }
    }
}

// MARK: Credentials

private struct CredentialsPane: View {
    @Environment(AppStore.self) private var store
    @State private var editing: CredentialEdit?
    @State private var deleting: CredentialBinding?

    var body: some View {
        SettingsColumn(heading: "Credentials", sub: "Every agent can use these, in addition to your normal terminal environment and logins.") {
            Button("Add credential…") { editing = CredentialEdit(form: CredentialForm(), isNew: true) }
                .buttonStyle(SignalButtonStyle()).disabled(store.connection != .connected)
        } content: {
            Section {
                if store.credentials.isEmpty { SettingsEmptyNote(title: "No credentials yet", message: "Add one to give it to every agent.") }
                ForEach(store.credentials) { c in
                    HStack {
                        Image(systemName: "key.fill").foregroundStyle(.secondary).accessibilityHidden(true)
                        VStack(alignment: .leading) {
                            Text(c.name).fontWeight(.medium)
                            Text(c.reference).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        }
                        Spacer()
                        Badge(text: c.kind.label)
                        if let variable = c.envVar { Text(variable).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle) }
                        Button("Edit") { editing = CredentialEdit(form: CredentialForm(binding: c), isNew: false) }
                        Button("Delete", role: .destructive) { deleting = c }
                    }
                }
            }
            ConnectorCardSection(service: .onepassword) {}
        }
        .sheet(item: $editing) { CredentialEditor(form: $0.form, isNew: $0.isNew) }
        .confirmation(isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), title: "Delete \(deleting?.name ?? "")?",
                      message: deleting?.deleteMessage ?? "") {
            let name = deleting?.name
            return [ConfirmationButton(title: "Delete", role: .destructive) { if let name { Task { await store.deleteCredential(name) } } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }
}

/// What the editor sheet was opened with.
private struct CredentialEdit: Identifiable {
    let id = UUID()
    let form: CredentialForm
    let isNew: Bool
}

struct CredentialEditor: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State var form: CredentialForm
    let isNew: Bool
    @State private var saving = false
    @State private var refusal: String?
    @State private var revealed = false
    @FocusState private var focused: Field?

    private enum Field { case name, envVar, value, reference, profile, region }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            Text(isNew ? "New credential" : "Edit \(form.binding.name)").font(.headline)
            BoxedField(label: "Name", value: $form.binding.name, key: Field.name, focus: $focused).disabled(!isNew)
            VStack(alignment: .leading, spacing: 5) {
                Text("Stored in").font(.callout.weight(.medium)).accessibilityHidden(true)
                Picker("Stored in", selection: $form.binding.kind) {
                    ForEach(kinds, id: \.self) { Text($0.label).tag($0) }
                }
                .labelsHidden()
            }
            if form.takesEnvVar {
                BoxedField(label: "Environment variable", value: optional(\.envVar), key: Field.envVar, focus: $focused, monospaced: true)
            }
            if form.takesSecret {
                BoxedField(label: "Value", value: $form.secret, key: Field.value, focus: $focused, revealed: $revealed, monospaced: true) {
                    hint("Leave empty to use a secret that is already there.")
                }
            }
            BoxedField(label: referenceLabel, value: $form.binding.reference, key: Field.reference, focus: $focused, monospaced: true) {
                if let referenceHint { hint(referenceHint) }
            }
            if form.usesAws {
                HStack(alignment: .top, spacing: 12) {
                    BoxedField(label: "AWS profile", value: optional(\.awsSourceProfile), key: Field.profile, focus: $focused)
                    BoxedField(label: "Region", value: optional(\.awsRegion), key: Field.region, focus: $focused)
                }
            }
            if form.binding.kind == .awsRole {
                Stepper(value: $form.binding.ttlSeconds, in: 900...43200, step: 900) { Text("Lifetime: \(form.binding.ttlSeconds / 60) minutes").monospacedDigit() }
            }
            if let refusal { ProblemLine(text: refusal) }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task {
                        saving = true
                        refusal = await store.saveCredential(form)
                        saving = false
                        if refusal == nil { form.secret = ""; dismiss() }
                    }
                } label: { HStack { if saving { ProgressView().controlSize(.small) }; Text("Save") } }
                .buttonStyle(SignalButtonStyle()).disabled(!form.canSave || saving || store.connection != .connected).keyboardShortcut(.defaultAction)
            }
        }
        .autocorrectionDisabled()
        .padding(20).frame(width: 540)
        .defaultFocus($focused, isNew ? .name : .reference)
    }

    private func hint(_ text: String) -> some View {
        Text(text).font(.caption).foregroundStyle(Brand.quietInk)
    }

    /// A stored kind that is not offered stays selectable for its own credential.
    private var kinds: [CredentialKind] {
        CredentialForm.offeredKinds + (CredentialForm.offeredKinds.contains(form.binding.kind) ? [] : [form.binding.kind])
    }

    private func optional(_ path: WritableKeyPath<CredentialBinding, String?>) -> Binding<String> {
        Binding(get: { form.binding[keyPath: path] ?? "" }, set: { form.binding[keyPath: path] = $0.isEmpty ? nil : $0 })
    }

    private var referenceLabel: String {
        switch form.binding.kind {
        case .awsRole: "Role ARN"
        case .onePassword: "op:// reference"
        case .keychain: "Keychain item name"
        case .awsSecretsManager: "Secret name or ARN"
        case .kwallet, .secretService, .env, .unknown: "Reference"
        }
    }

    private var referenceHint: String? {
        switch form.binding.kind {
        case .keychain: "Empty: the credential's name."
        case .awsSecretsManager: "name#key picks one key of a JSON secret."
        default: nil
        }
    }
}

// MARK: Hosts

struct HostsView: View {
    @Environment(AppStore.self) private var store
    var embedded = false
    @State private var showAdd = false
    @State private var removing: AgentHost?
    @State private var choosing: AgentHost?
    @State private var checking: AgentHost?

    var body: some View {
        Group {
            if embedded {
                SettingsColumn(heading: "Hosts", sub: "Remote machines that run Switchyard Runner. Agents on a remote host appear in the sidebar tagged with its name.") {
                    addButton.buttonStyle(SignalButtonStyle())
                } content: {
                    Section {
                        if store.hosts.isEmpty { SettingsEmptyNote(title: "No other hosts", message: "Agents run on this Mac. Add a host to run them on another computer too.") }
                        ForEach(store.hosts) { row($0) }
                    }
                }
            } else {
                page
            }
        }
        .navigationTitle(embedded ? "Settings" : "Hosts")
        .sheet(isPresented: $showAdd) { AddHostSheet() }
        .sheet(item: $choosing) { HostProgramsSheet(host: $0) }
        .sheet(item: $checking) { HostCheckSheet(host: $0) }
        .confirmation(isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), title: "Remove host \(removing?.name ?? "")?",
                      message: "Agents already running on it are not stopped.") {
            let name = removing?.name
            return [ConfirmationButton(title: "Remove", role: .destructive) { if let name { Task { await store.removeHost(name) } } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }

    private var addButton: some View {
        Button("Add host…") { showAdd = true }.disabled(store.connection != .connected)
    }

    /// The screen of its own.
    private var page: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Agents run on this Mac and on the hosts you add, which run Switchyard Runner over SSH.").font(.callout).foregroundStyle(.secondary)
                Spacer()
                addButton
            }.padding(12)
            Divider()
            if store.hosts.isEmpty {
                EmptyState(title: "No other hosts", symbol: "server.rack", message: "Agents run on this Mac. Add a host to run them on another computer too.")
            } else {
                List(store.hosts) { row($0) }
            }
        }
    }

    private func row(_ host: AgentHost) -> some View {
        HStack {
            Circle().fill(color(host.status)).frame(width: 9, height: 9)
            VStack(alignment: .leading) {
                Text(host.name).fontWeight(.medium)
                Text(host.sshTarget.isEmpty ? "This Mac" : host.sshTarget).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                if let command = host.updateCommand {
                    // Core's command, selectable so that it can be copied as it is.
                    Text("Run this on this computer:").font(.caption).foregroundStyle(.secondary)
                    Text(command).font(.system(.caption, design: .monospaced)).textSelection(.enabled)
                }
            }
            Spacer()
            Text(host.status.label).foregroundStyle(.secondary).multilineTextAlignment(.trailing).fixedSize(horizontal: false, vertical: true).frame(maxWidth: 260, alignment: .trailing)
            if let v = host.daemonVersion { Badge(text: "v\(v)") }
            // An older Core does not send the paths and could not save them.
            if host.name != localHostName, host.claudePath != nil { Button("Programs…") { choosing = host } }
            Button("Check…") { checking = host }
            if host.name != localHostName { Button("Remove", role: .destructive) { removing = host } }
        }
        .accessibilityElement(children: .combine)
    }

    private func color(_ s: HostStatus) -> Color { s == .connected ? .green : s == .connecting || s == .needsUpdate ? .yellow : .red }
}

/// What each program of a computer answers: one row for each kind of agent the table knows.
private struct HostCheckSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let host: AgentHost

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(verbatim: "Check of \(host.name)").font(.headline)
            if let words = store.hostCheckErrors[host.name] {
                Label(words, systemImage: "exclamationmark.triangle.fill").foregroundStyle(.orange).textSelection(.enabled)
                HStack { Button("Try again") { Task { await store.checkHost(host.name) } } ; Spacer() }
            } else if let check = store.hostChecks[host.name] {
                ForEach(HostCheckRow.rows(for: check, kinds: store.agentKinds), id: \.agent) { row in
                    VStack(alignment: .leading, spacing: 2) {
                        Text(row.name).fontWeight(.medium)
                        Text(row.text).foregroundStyle(row.answered ? Color.secondary : Color.orange).textSelection(.enabled)
                    }
                    .accessibilityElement(children: .combine)
                }
            } else {
                HStack(spacing: 6) { ProgressView().controlSize(.small); Text("Checking…").foregroundStyle(.secondary) }
            }
            HStack { Spacer(); Button("Done") { dismiss() }.keyboardShortcut(.defaultAction) }
        }
        .padding(20).frame(minWidth: 380, alignment: .leading)
        .task { await store.checkHost(host.name) }
    }
}

/// Which `claude` and `codex` start on another computer. Core asks that computer before it saves.
private struct HostProgramsSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State var host: AgentHost
    @State private var saving = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(verbatim: "Programs on \(host.name)").font(.headline)
            Form {
                TextField(AgentKind.claude.label, text: Binding(get: { host.claudePath ?? "" }, set: { host.claudePath = $0 }), prompt: Text("Found automatically"))
                TextField(AgentKind.codex.label, text: Binding(get: { host.codexPath ?? "" }, set: { host.codexPath = $0 }), prompt: Text("Found automatically"))
                if store.agentKinds.info(.openCode) != nil {
                    TextField(store.agentKinds.name(of: .openCode), text: Binding(get: { host.opencodePath ?? "" }, set: { host.opencodePath = $0 }), prompt: Text("Found automatically"))
                }
            }.formStyle(.grouped).font(.system(.body, design: .monospaced))
            Text("Full paths on that computer. Used from the next start of an agent.").font(.caption).foregroundStyle(.secondary)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { saving = true; if await store.saveHostPrograms(host) { dismiss() }; saving = false }
                } label: { HStack { if saving { ProgressView().controlSize(.small) }; Text("Save") } }
                .buttonStyle(SignalButtonStyle()).disabled(saving).keyboardShortcut(.defaultAction)
            }
        }.padding(20).frame(width: 520)
    }
}

private struct AddHostSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var name = ""
    @State private var target = ""
    @State private var saving = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Add host").font(.headline)
            Form {
                TextField("Name", text: $name, prompt: Text("buildbox"))
                TextField("SSH target", text: $target, prompt: Text("user@host")).font(.system(.body, design: .monospaced))
            }.formStyle(.grouped)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { saving = true; if await store.addHost(name: name, sshTarget: target) { dismiss() }; saving = false }
                } label: { HStack { if saving { ProgressView().controlSize(.small) }; Text("Add") } }
                .buttonStyle(SignalButtonStyle()).disabled(name.isEmpty || target.isEmpty || saving).keyboardShortcut(.defaultAction)
            }
        }.padding(20).frame(width: 440)
    }
}
