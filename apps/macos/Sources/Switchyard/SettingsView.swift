import SwiftUI
import SwitchyardKit

struct SettingsView: View {
    private enum Pane: String, CaseIterable, Identifiable {
        case general = "General", sources = "Sources", agents = "Agents", policies = "Policies"
        case credentials = "Credentials", hosts = "Hosts", finish = "Finish defaults", obsidian = "Obsidian export"
        var id: String { rawValue }
    }
    @AppStorage("settings.pane") private var paneName = Pane.general.rawValue
    private var pane: Pane { Pane(rawValue: paneName) ?? .general }

    var body: some View {
        VStack(spacing: 0) {
            Picker("Pane", selection: $paneName) { ForEach(Pane.allCases) { Text($0.rawValue).tag($0.rawValue) } }
                .pickerStyle(.segmented).labelsHidden().padding(10)
            Divider()
            Group {
                switch pane {
                case .general: SettingsDraft { GeneralPane(draft: $0) }
                case .sources: SettingsDraft { SourcesPane(draft: $0) }
                case .agents: AgentsPane()
                case .policies: PoliciesPane()
                case .credentials: CredentialsPane()
                case .hosts: HostsView(embedded: true)
                case .finish: SettingsDraft { FinishPane(draft: $0) }
                case .obsidian: SettingsDraft { ObsidianPane(draft: $0) }
                }
            }
        }
        .navigationTitle("Settings")
    }
}

/// Edits a copy of the settings; Save asks for Touch ID (admin) and writes it all in one call.
private struct SettingsDraft<Content: View>: View {
    @Environment(AppStore.self) private var store
    @ViewBuilder let content: (Binding<CoreSettings>) -> Content
    @State private var draft = CoreSettings()
    @State private var loaded = false
    @State private var saving = false

    var body: some View {
        VStack(spacing: 0) {
            ScrollView { content($draft).padding(16).frame(maxWidth: 1240, alignment: .leading).frame(maxWidth: .infinity) }
            Divider()
            if let error = store.settingsError {
                Label(error, systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(.red).textSelection(.enabled)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.vertical, 6).background(.red.opacity(0.1))
            }
            HStack {
                Label("Changes need Touch ID.", systemImage: "touchid").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Revert") { draft = store.settings }.disabled(draft == store.settings)
                Button {
                    Task { saving = true; if await store.saveSettings(draft) { draft = store.settings }; saving = false }
                } label: { HStack { if saving { ProgressView().controlSize(.small) }; Text("Save") } }
                .buttonStyle(SignalButtonStyle()).disabled(draft == store.settings || saving || store.connection != .connected)
                .keyboardShortcut("s")
            }
            .padding(10)
        }
        .onAppear { store.settingsError = nil; if !loaded { draft = store.settings; loaded = true } }
        .onChange(of: store.settings) { old, new in if draft == old { draft = new } }
    }
}

/// Two grouped forms next to each other in a wide window, one form in a narrow one.
struct FormColumns<L: View, R: View>: View {
    @ViewBuilder var left: () -> L
    @ViewBuilder var right: () -> R
    @State private var width: CGFloat = 0
    var body: some View {
        Group {
            if width > 1000 { HStack(alignment: .top, spacing: 0) { Form(content: left); Form(content: right) } }
            else { Form { left(); right() }.frame(maxWidth: 720) }
        }
        .formStyle(.grouped).scrollDisabled(true).scrollContentBackground(.hidden).frame(maxWidth: .infinity)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
    }
}

private struct GeneralPane: View {
    @Environment(AppStore.self) private var store
    @Binding var draft: CoreSettings
    @State private var version: String?

    @AppStorage(ThemePreference.defaultsKey, store: ClientDefaults.current) private var theme = ThemePreference.system.rawValue

    var body: some View {
        FormColumns {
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
            }
        } right: {
            UpdateSettingsSection(draft: $draft)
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
    @Binding var draft: CoreSettings

    var body: some View {
        FormColumns {
            Section("Enabled sources") {
                ForEach(SourceKind.allCases, id: \.self) { kind in
                    Toggle(kind.label, isOn: Binding(
                        get: { draft.enabledSources.contains(kind) },
                        set: { on in
                            draft.enabledSources.removeAll { $0 == kind }
                            if on { draft.enabledSources.append(kind) }
                        }))
                }
                Stepper(value: $draft.pollIntervalSeconds, in: 30...3600, step: 30) {
                    LabeledContent("Poll every") { Text("\(draft.pollIntervalSeconds) seconds").monospacedDigit() }
                }
            }
            Section("Jira") {
                TextField("Base URL", text: $draft.jiraBaseUrl, prompt: Text("https://your-team.atlassian.net"))
                TextField("Email", text: $draft.jiraEmail)
                TextField("JQL", text: $draft.jiraJql, axis: .vertical).font(.system(.body, design: .monospaced)).lineLimit(2...4)
            }
        } right: {
            Section("Slack") {
                TextField("Trigger emoji", text: $draft.slackTriggerEmoji, prompt: Text("robot_face"))
            }
            ConnectorTokens(names: [("jira", "Jira API token"), ("github", "GitHub token"), ("slack", "Slack token")])
        }
    }
}

/// Write-only token fields. The value goes to Core after Touch ID and is cleared at once; it is never shown or logged.
struct ConnectorTokens: View {
    @Environment(AppStore.self) private var store
    let names: [(name: String, label: String)]

    var body: some View {
        Section("Connector tokens") {
            if store.connectorsSupported == false {
                Label("This version of Core cannot store tokens from the app yet. Set them with the yard command.", systemImage: "info.circle")
                    .font(.callout).foregroundStyle(.secondary)
            } else {
                ForEach(names, id: \.name) { ConnectorTokenRow(name: $0.name, label: $0.label) }
                Text("Tokens are write-only. They are never shown, and Core keeps them in your secret store.").font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

private struct ConnectorTokenRow: View {
    @Environment(AppStore.self) private var store
    let name: String
    let label: String
    @State private var token = ""
    @State private var saving = false

    var body: some View {
        let configured = store.connector(name)?.configured
        HStack {
            VStack(alignment: .leading, spacing: 1) {
                Text(label)
                Text(configured == true ? "Configured" : configured == false ? "Not set" : "Unknown")
                    .font(.caption).foregroundStyle(configured == true ? .green : .secondary)
            }
            Spacer(minLength: 12)
            SecureField("Paste token", text: $token).textFieldStyle(.roundedBorder).frame(width: 220)
                .textContentType(.password).disableAutocorrection(true)
            Button {
                let value = token
                Task { saving = true; if await store.setConnectorToken(name, token: value) { token = "" }; saving = false }
            } label: { HStack { if saving { ProgressView().controlSize(.small) }; Text("Save token") } }
            .disabled(token.isEmpty || saving || store.connection != .connected)
        }
    }
}

private struct AgentsPane: View {
    @Environment(AppStore.self) private var store
    @State private var editing: RepoConfig?

    var body: some View {
        SettingsDraft { draft in
            FormColumns {
                Section("Defaults") {
                    Picker("Agent", selection: draft.defaultAgent) { ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag($0) } }
                    Picker("Policy", selection: draft.defaultPolicy) {
                        ForEach(store.policies) { Text($0.name).tag($0.name) }
                        if store.policy(named: draft.wrappedValue.defaultPolicy) == nil { Text(draft.wrappedValue.defaultPolicy).tag(draft.wrappedValue.defaultPolicy) }
                    }
                    Toggle("Plan first for agents from tickets", isOn: draft.planFirstSourced)
                    Toggle("Plan first for blank agents", isOn: draft.planFirstBlank)
                    // An older Core does not know the setting: the switch is not shown, and nothing is saved for it.
                    if draft.wrappedValue.remoteControl != nil {
                        Toggle("Remote control for new Claude Code agents", isOn: Binding(get: { draft.wrappedValue.remoteControl ?? true }, set: { draft.wrappedValue.remoteControl = $0 }))
                        Text("Follow and steer an agent from claude.ai or the Claude app. While it is on, Anthropic also stores the conversation.")
                            .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    }
                }
                Section("Programs") {
                    ProgramRow(agent: .claude, path: draft.claudePath)
                    ProgramRow(agent: .codex, path: draft.codexPath)
                    if let note = OtherComputers.pageNote(store.hosts) { Text(note).font(.caption).foregroundStyle(.secondary) }
                }
            } right: {
                Section("Repositories") {
                    if store.repos.isEmpty { Text("No repositories yet.").foregroundStyle(.secondary) }
                    ForEach(store.repos) { repo in
                        HStack {
                            VStack(alignment: .leading) {
                                Text((repo.path as NSString).lastPathComponent).fontWeight(.medium)
                                Text(repo.path).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary)
                            }
                            Spacer()
                            Text("\(repo.defaultAgent.label), \(repo.defaultPolicy), base \(repo.defaultBaseBranch)").font(.caption).foregroundStyle(.secondary)
                            Button("Edit") { editing = repo }
                        }
                    }
                    Button("Add repository…") {
                        if let p = pickFolder(message: "Choose a git repository") {
                            editing = RepoConfig(path: p, defaultBaseBranch: "main", defaultAgent: store.settings.defaultAgent,
                                                 defaultPolicy: store.settings.defaultPolicy, worktreeRoot: p + "-worktrees")
                        }
                    }
                }
            }
        }
        .sheet(item: $editing) { RepoEditor(repo: $0) }
        .task { await store.loadPrograms() }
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
        }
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
                Picker("Default agent", selection: $repo.defaultAgent) { ForEach(AgentKind.allCases, id: \.self) { Text($0.label).tag($0) } }
                Picker("Default policy", selection: $repo.defaultPolicy) { ForEach(store.policies) { Text($0.name).tag($0.name) } }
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
        Form {
            Section("Steps that are on by default when finishing an agent") {
                Toggle("Open a draft pull request linked to the source", isOn: $draft.finishDefaults.openDraftPr)
                Toggle("Comment on the ticket, issue or thread with a summary and PR link", isOn: $draft.finishDefaults.commentBack)
                Toggle("Remove the worktree", isOn: $draft.finishDefaults.removeWorktree)
                Toggle("Export plan, decisions and summary to Obsidian", isOn: $draft.finishDefaults.exportToObsidian)
            }
            Section { Text("Comments are posted as you and end with \"via Switchyard\". Each step can still be changed when you finish an agent.").font(.caption).foregroundStyle(.secondary) }
        }.formStyle(.grouped)
    }
}

private struct ObsidianPane: View {
    @Binding var draft: CoreSettings
    var body: some View {
        Form {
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
        }.formStyle(.grouped)
    }
}

// MARK: Policies

private struct PoliciesPane: View {
    @Environment(AppStore.self) private var store
    @State private var selected: String?
    @State private var draft: PolicyProfile?
    @State private var newName = ""
    @State private var showNew = false
    @State private var confirmDelete = false
    @State private var saving = false

    var body: some View {
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                List(store.policies, selection: $selected) { Text($0.name).tag($0.name as String?) }
                Divider()
                HStack {
                    Button { showNew = true } label: { Image(systemName: "plus") }.help("New profile based on the selected one")
                    Button { confirmDelete = true } label: { Image(systemName: "minus") }.disabled(selected == nil || store.policies.count < 2)
                    Spacer()
                }.padding(6)
            }
            .frame(width: 190)
            Divider()

            if let profile = draft {
                VStack(spacing: 0) {
                    ScrollView { editor(profile).padding(16).frame(maxWidth: 760, alignment: .leading).frame(maxWidth: .infinity) }
                    Divider()
                    HStack {
                        Label("Changes need Touch ID.", systemImage: "touchid").font(.caption).foregroundStyle(.secondary)
                        Spacer()
                        Button("Revert") { draft = store.policy(named: profile.name) }.disabled(draft == store.policy(named: profile.name))
                        Button {
                            Task { saving = true; if let d = draft { _ = await store.savePolicy(d) }; saving = false }
                        } label: { HStack { if saving { ProgressView().controlSize(.small) }; Text("Save") } }
                        .buttonStyle(SignalButtonStyle()).disabled(draft == store.policy(named: profile.name) || saving)
                    }.padding(10)
                }
            } else {
                EmptyState(title: "No policy profile", symbol: "shield", message: "Select or create a profile.")
            }
        }
        .onAppear { if selected == nil { selected = store.policies.first?.name } }
        .onChange(of: selected) { _, name in draft = name.flatMap { store.policy(named: $0) } }
        .onChange(of: store.policies) { _, _ in if let n = selected, draft == nil || draft?.name != n { draft = store.policy(named: n) } }
        .task { draft = selected.flatMap { store.policy(named: $0) } }
        .alert("New profile", isPresented: $showNew) {
            TextField("Name", text: $newName)
            Button("Create") {
                let name = newName.trimmingCharacters(in: .whitespaces).lowercased().replacingOccurrences(of: " ", with: "-")
                guard !name.isEmpty, var copy = draft ?? store.policies.first else { return }
                copy.name = name
                newName = ""
                Task { if await store.savePolicy(copy) { selected = name } }
            }
            Button("Cancel", role: .cancel) { newName = "" }
        } message: { Text("Starts as a copy of the selected profile.") }
        .confirmation(isPresented: $confirmDelete, title: "Delete profile \(selected ?? "")?") {
            let name = selected
            return [ConfirmationButton(title: "Delete", role: .destructive) { if let name { Task { await store.deletePolicy(name); selected = store.policies.first?.name } } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }

    @ViewBuilder private func editor(_ profile: PolicyProfile) -> some View {
        let binding = Binding<PolicyProfile>(get: { draft ?? profile }, set: { draft = $0 })
        VStack(alignment: .leading, spacing: 16) {
            Text(profile.name).font(.title2.bold())
            Text("Blocked rows that are not approvable can never be loosened, not by an approval and not by a per-agent override.").font(.callout).foregroundStyle(.secondary)
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
                GridRow {
                    Text("Capability").font(.caption.weight(.semibold)); Text("Mode").font(.caption.weight(.semibold)); Text("Approvable").font(.caption.weight(.semibold))
                }
                ForEach(binding.wrappedValue.rules.capabilitiesToShow, id: \.self) { cap in
                    GridRow {
                        Text(cap.label)
                        Picker("", selection: Binding(get: { binding.wrappedValue.rules[cap]?.mode ?? .ask },
                                                      set: { m in var d = binding.wrappedValue; var r = d.rules[cap] ?? CapabilityRule(mode: m, approvable: true); r.mode = m; d.rules[cap] = r; binding.wrappedValue = d })) {
                            ForEach(RuleMode.allCases, id: \.self) { Text($0.label).tag($0) }
                        }.labelsHidden().pickerStyle(.segmented).frame(width: 190)
                        Toggle("", isOn: Binding(get: { binding.wrappedValue.rules[cap]?.approvable ?? true },
                                                 set: { a in var d = binding.wrappedValue; var r = d.rules[cap] ?? CapabilityRule(mode: .ask, approvable: a); r.approvable = a; d.rules[cap] = r; binding.wrappedValue = d }))
                            .labelsHidden().disabled(binding.wrappedValue.rules[cap]?.mode == .allow)
                    }
                }
            }
            LinesField(title: "Network allowlist", lines: binding.networkAllowlist)
            LinesField(title: "MCP tool allowlist", lines: binding.mcpAllowlist, hint: "One per line: an exact tool name, or a server prefix ending in *.")
            LinesField(title: "Protected branches", lines: binding.protectedBranches)
            LinesField(title: "Production AWS profiles", lines: binding.prodAwsProfiles)
            VStack(alignment: .leading, spacing: 4) {
                Text("Credential bindings granted").font(.headline)
                if store.credentials.isEmpty { Text("No credential bindings exist yet. Add them in Credentials.").font(.callout).foregroundStyle(.secondary) }
                ForEach(store.credentials) { c in
                    Toggle(c.name, isOn: Binding(
                        get: { binding.wrappedValue.credentialBindings.contains(c.name) },
                        set: { on in
                            var d = binding.wrappedValue
                            d.credentialBindings.removeAll { $0 == c.name }
                            if on { d.credentialBindings.append(c.name) }
                            binding.wrappedValue = d
                        }))
                }
            }
        }
    }
}

private struct LinesField: View {
    let title: String
    @Binding var lines: [String]
    var hint = "One per line."
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.headline)
            TextEditor(text: Binding(get: { lines.joined(separator: "\n") },
                                     set: { lines = $0.split(separator: "\n", omittingEmptySubsequences: true).map { $0.trimmingCharacters(in: .whitespaces) }.filter { !$0.isEmpty } }))
                .font(.system(.callout, design: .monospaced)).frame(height: 66)
                .overlay(RoundedRectangle(cornerRadius: 6).stroke(.separator))
            Text(hint).font(.caption).foregroundStyle(.secondary)
        }
    }
}

// MARK: Credentials

private struct CredentialsPane: View {
    @Environment(AppStore.self) private var store
    @State private var editing: CredentialBinding?
    @State private var deleting: CredentialBinding?

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Label("Bindings hold references such as role ARNs and op:// paths. Secret values are never entered or shown here.", systemImage: "lock.shield")
                    .font(.callout).foregroundStyle(.secondary)
                Spacer()
                Button("Add binding…") {
                    editing = CredentialBinding(name: "", kind: .awsRole, reference: "", ttlSeconds: 900, visibility: .helperOnly, awsRegion: "eu-west-1")
                }
            }.padding(12)
            Divider()
            Form { ConnectorTokens(names: [("op-service-account", "1Password service account token")]) }
                .formStyle(.grouped).frame(maxHeight: 130)
            Divider()
            if store.credentials.isEmpty {
                EmptyState(title: "No credential bindings", symbol: "key", message: "Agents hold no credentials until a policy profile grants a binding.")
            } else {
                List(store.credentials) { c in
                    HStack {
                        Image(systemName: "key.fill").foregroundStyle(.secondary)
                        VStack(alignment: .leading) {
                            Text(c.name).fontWeight(.medium)
                            Text(c.reference).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        }
                        Spacer()
                        Badge(text: c.kind.rawValue.replacingOccurrences(of: "_", with: " "))
                        Badge(text: c.visibility == .helperOnly ? "helper only" : "env visible")
                        Badge(text: "\(c.ttlSeconds / 60) min")
                        Button("Edit") { editing = c }
                        Button("Delete", role: .destructive) { deleting = c }
                    }
                }
            }
        }
        .sheet(item: $editing) { CredentialEditor(binding: $0) }
        .confirmation(isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } }), title: "Delete binding \(deleting?.name ?? "")?",
                      message: "Policy profiles that grant it will fail to hand it out. Needs Touch ID.") {
            let name = deleting?.name
            return [ConfirmationButton(title: "Delete", role: .destructive) { if let name { Task { await store.deleteCredential(name) } } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }
}

private struct CredentialEditor: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State var binding: CredentialBinding
    @State private var saving = false
    private let isNew: Bool

    init(binding: CredentialBinding) { _binding = State(initialValue: binding); isNew = binding.name.isEmpty }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(isNew ? "New credential binding" : "Edit \(binding.name)").font(.headline)
            Form {
                TextField("Name", text: $binding.name).disabled(!isNew)
                Picker("Kind", selection: $binding.kind) { ForEach(CredentialKind.selectable + (binding.kind == .unknown ? [.unknown] : []), id: \.self) { Text($0 == .unknown ? "unknown kind" : $0.rawValue.replacingOccurrences(of: "_", with: " ")).tag($0) } }
                TextField(referenceLabel, text: $binding.reference).font(.system(.body, design: .monospaced))
                Stepper(value: $binding.ttlSeconds, in: 60...43200, step: 60) { LabeledContent("Lifetime") { Text("\(binding.ttlSeconds / 60) minutes").monospacedDigit() } }
                Picker("Visibility", selection: $binding.visibility) {
                    Text("Helper only").tag(CredentialVisibility.helperOnly)
                    Text("Visible as environment variable").tag(CredentialVisibility.envVisible)
                }
                if binding.visibility == .envVisible {
                    TextField("Variable name", text: Binding(get: { binding.envVar ?? "" }, set: { binding.envVar = $0.isEmpty ? nil : $0 }))
                    Label("Anything the agent runs can read an environment variable.", systemImage: "exclamationmark.triangle.fill").font(.callout).foregroundStyle(Brand.orangeText)
                }
                if binding.kind == .awsRole {
                    TextField("Source SSO profile", text: Binding(get: { binding.awsSourceProfile ?? "" }, set: { binding.awsSourceProfile = $0.isEmpty ? nil : $0 }))
                    TextField("Region", text: Binding(get: { binding.awsRegion ?? "" }, set: { binding.awsRegion = $0.isEmpty ? nil : $0 }))
                }
            }.formStyle(.grouped)
            HStack {
                Label("Saving needs Touch ID.", systemImage: "touchid").font(.caption).foregroundStyle(.secondary)
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { saving = true; if await store.saveCredential(binding) { dismiss() }; saving = false }
                } label: { HStack { if saving { ProgressView().controlSize(.small) }; Text("Save") } }
                .buttonStyle(SignalButtonStyle()).disabled(binding.name.isEmpty || binding.reference.isEmpty || saving).keyboardShortcut(.defaultAction)
            }
        }.padding(20).frame(width: 540)
    }

    private var referenceLabel: String {
        switch binding.kind {
        case .awsRole: return "Role ARN"
        case .onePassword: return "op:// reference"
        case .keychain: return "Keychain item name"
        case .kwallet: return "KWallet entry"
        case .secretService: return "Secret Service item"
        case .unknown: return "Reference"
        case .env: return "Environment variable to read"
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

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Text("Hosts run agents. Local is always available; remote hosts run Switchyard Runner over SSH.").font(.callout).foregroundStyle(.secondary)
                Spacer()
                Button("Add host…") { showAdd = true }.disabled(store.connection != .connected)
            }.padding(12)
            Divider()
            if store.hosts.isEmpty {
                EmptyState(title: "No hosts", symbol: "server.rack", message: "Core did not report any hosts.")
            } else {
                List(store.hosts) { host in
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
                        if host.name != localHostName { Button("Remove", role: .destructive) { removing = host } }
                    }
                    .accessibilityElement(children: .combine)
                }
            }
        }
        .navigationTitle(embedded ? "Settings" : "Hosts")
        .sheet(isPresented: $showAdd) { AddHostSheet() }
        .sheet(item: $choosing) { HostProgramsSheet(host: $0) }
        .confirmation(isPresented: Binding(get: { removing != nil }, set: { if !$0 { removing = nil } }), title: "Remove host \(removing?.name ?? "")?",
                      message: "Agents already running on it are not stopped. Needs Touch ID.") {
            let name = removing?.name
            return [ConfirmationButton(title: "Remove", role: .destructive) { if let name { Task { await store.removeHost(name) } } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }

    private func color(_ s: HostStatus) -> Color { s == .connected ? .green : s == .connecting || s == .needsUpdate ? .yellow : .red }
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
            }.formStyle(.grouped).font(.system(.body, design: .monospaced))
            Text("Full paths on that computer. Used from the next start of an agent.").font(.caption).foregroundStyle(.secondary)
            HStack {
                Label("Saving needs Touch ID.", systemImage: "touchid").font(.caption).foregroundStyle(.secondary)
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
                Label("Saving needs Touch ID.", systemImage: "touchid").font(.caption).foregroundStyle(.secondary)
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
