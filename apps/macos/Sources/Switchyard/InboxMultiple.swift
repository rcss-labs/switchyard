import AppKit
import SwiftUI
import SwitchyardKit

// Several items picked in the Inbox (docs/superpowers/specs/2026-12-23-tickets-and-templates-design.md, section 11).

/// The box at the left of a row: shown on hover, and on every row while something is picked.
struct RowCheckBox: View {
    let checked: Bool
    let toggle: () -> Void
    var body: some View {
        Button(action: toggle) {
            Image(systemName: checked ? "checkmark.square.fill" : "square")
                .font(.system(size: 14))
                .foregroundStyle(checked ? Brand.signalOrange : Color.secondary)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel("Selected")
        .accessibilityAddTraits(checked ? .isSelected : [])
    }
}

/// The right side while two or more are picked.
struct InboxSelectionPane: View {
    @Environment(AppStore.self) private var store
    let items: [SourceItem]
    let start: () -> Void
    let dismiss: () -> Void

    private func agent(_ item: SourceItem) -> Session? { item.sessionId.flatMap { store.session($0) } }

    var body: some View {
        let free = items.filter { agent($0) == nil }.count
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                Text("\(items.count) selected").font(.system(size: 22, weight: .semibold)).accessibilityAddTraits(.isHeader)
                HStack(spacing: 8) {
                    Button(free == 0 ? "Start agents…" : "Start \(free) \(free == 1 ? "agent" : "agents")", action: start)
                        .buttonStyle(SignalButtonStyle())
                    Button("Dismiss", action: dismiss).buttonStyle(QuietButtonStyle()).disabled(items.allSatisfy(\.dismissed))
                    Button("Clear selection") { store.listSelection = Set([store.inboxSelection].compactMap { $0 }) }.buttonStyle(.link)
                }
                .disabled(store.connection != .connected)
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                        if index > 0 { Divider() }
                        HStack(spacing: 10) {
                            RowCheckBox(checked: true) { store.toggleChecked(item.id) }
                            Image(systemName: item.source.symbol).foregroundStyle(.secondary).frame(width: 14)
                            if let number = item.shortNumber { Text(number).font(.callout.monospaced()).foregroundStyle(.secondary).fixedSize() }
                            Text(item.title).lineLimit(1).followingDirection(of: item.title)
                            if agent(item) != nil { Badge(text: "Has an agent", systemImage: "sparkle").foregroundStyle(.secondary).fixedSize() }
                        }
                        .padding(.vertical, 9)
                    }
                }
                .padding(.horizontal, 12)
                .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.04)))
            }
            .padding(.horizontal, 24).padding(.vertical, 18)
            .frame(maxWidth: 760, alignment: .leading)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(Color(nsColor: .textBackgroundColor))
    }
}

/// One line per ticket; they start together and each says how it went.
struct StartAgentsSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Bindable var plan: StartPlan

    private static let widths: (repo: CGFloat, agent: CGFloat, host: CGFloat, branch: CGFloat) = (150, 125, 120, 210)

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text(plan.done ? "Agents started" : "Start \(plan.startCount) \(plan.startCount == 1 ? "agent" : "agents")")
                    .font(.title3.weight(.semibold))
                Spacer()
                if store.templates.supported == true, !store.templates.list.isEmpty {
                    Picker("Template for all", selection: Binding(get: { plan.template?.id ?? "" }, set: { id in plan.use(store.templates.list.first { $0.id == id }) })) {
                        Text("None").tag("")
                        ForEach(store.templates.list) { Text(verbatim: $0.name).tag($0.id) }
                    }.fixedSize()
                }
            }
            if !plan.blanks.isEmpty {
                SheetBody(height: plan.blanks.count > 3 ? 110 : nil) {
                    ForEach(plan.blanks, id: \.self) { blank in
                        HStack(spacing: 8) {
                            TextField(blank.prefix(1).uppercased() + blank.dropFirst(),
                                      text: Binding(get: { plan.values[blank] ?? "" }, set: { plan.values[blank] = $0 }), prompt: Text("{\(blank)}"))
                                .textFieldStyle(.roundedBorder)
                            if let used = plan.use(of: blank) {
                                Text(used).font(.caption).foregroundStyle(.secondary).lineLimit(1).help(used).frame(maxWidth: 260, alignment: .leading)
                            }
                        }
                    }
                }
            }
            Picker("Work in", selection: $plan.place) {
                ForEach(WorkspaceKind.allCases, id: \.self) { Text($0.choice).tag($0) }
            }
            .pickerStyle(.segmented).fixedSize().disabled(plan.done)
            if plan.needsFolder {
                HStack {
                    TextField("Folder", text: $plan.folder, prompt: Text("The folder the agents work in")).textFieldStyle(.roundedBorder).font(.body.monospaced())
                    Button("Choose…") { if let p = pickFolder(message: "Choose the folder the agents work in") { plan.folder = p } }
                }
            }
            VStack(alignment: .leading, spacing: 0) {
                header
                Divider()
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(plan.lines) { line in
                            row(line)
                            Divider()
                        }
                    }
                }
                .frame(height: min(CGFloat(plan.lines.count) * 62, (plan.blanks.isEmpty ? (plan.needsFolder ? 276 : 338) : 214)
                    - (store.accounts.supported && !plan.done ? min(CGFloat(plan.accountChoices.count), 3) * (AccountLine.height + 4) + 12 : 0)))
            }
            .padding(.horizontal, 10)
            .background(RoundedRectangle(cornerRadius: 10).fill(Color.primary.opacity(0.035)))
            if store.accounts.supported && !plan.done { accounts }
            if store.attachmentsSupported && !plan.done { AttachmentsField(files: plan.files, caption: "Files here go to every agent.") }
            HStack {
                Text(plan.needsFolder ? "Each agent gets its ticket as a brief. They all work in this one folder."
                     : plan.needsRepo ? "Each agent gets its ticket as a brief and a worktree of its own."
                     : "Each agent gets its ticket as a brief and an empty folder of its own.")
                    .font(.caption).foregroundStyle(.secondary)
                Spacer()
                if plan.done {
                    Button("Done") { dismiss() }.buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction)
                } else {
                    Button(plan.lines.contains { $0.sessionId != nil } ? "Close" : "Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                    Button("Start \(plan.startCount) \(plan.startCount == 1 ? "agent" : "agents")") { Task { await plan.start() } }
                        .buttonStyle(SignalButtonStyle())
                        .disabled(!plan.canStart || store.connection != .connected)
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(18)
        .frame(width: 940)
        .countsAsUnsaved(plan.hasTyped ? "The agents you set up are not started." : nil)
        .takesFiles(store.attachmentsSupported && !plan.done ? plan.files : nil)
        // Again when the owner comes back to repositories: nothing was looked up for the other places.
        .task(id: plan.needsRepo) { await plan.suggest() }
        .task(id: store.bundles.supported) { if store.instrumentsKnown { plan.files.takesBundles = store.bundles.supported } }
        .onDisappear { plan.close() }
        .onChange(of: store.sessions.map(\.id)) { plan.settle() }
    }

    /// One line for every repository and computer the tickets go to.
    @ViewBuilder private var accounts: some View {
        let choices = plan.accountChoices
        let several = choices.count > 1
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 4) {
                ForEach(choices) { choice in
                    let place = [choice.repo.map { ($0 as NSString).lastPathComponent }, choice.host].compactMap(\.self).map(CopyText.visible).joined(separator: " on ")
                    let tickets = choice.lines.compactMap { id in plan.lines.first { $0.id == id }.map { $0.item.shortNumber ?? $0.item.title } }.joined(separator: ", ")
                    AccountPreviewLine(repo: choice.repo, host: choice.host ?? localHostName,
                                       lead: several ? "\(tickets)\(place.isEmpty ? "" : " in \(place)") will work as" : "These agents will work as")
                }
            }
        }
        .frame(height: min(CGFloat(choices.count), 3) * (AccountLine.height + 4))
    }

    private var header: some View {
        HStack(spacing: 8) {
            Color.clear.frame(width: 16, height: 1)
            Text("Ticket").frame(maxWidth: .infinity, alignment: .leading)
            if plan.needsRepo { Text("Repository").frame(width: Self.widths.repo, alignment: .leading) }
            Text("Agent").frame(width: Self.widths.agent, alignment: .leading)
            Text("Computer").frame(width: Self.widths.host, alignment: .leading)
            if plan.needsRepo { Text("Branch").frame(width: Self.widths.branch, alignment: .leading) }
        }
        .font(.caption.weight(.semibold)).foregroundStyle(.secondary)
        .padding(.vertical, 7)
    }

    private func row(_ line: StartLine) -> some View {
        let id = line.id
        let status = plan.status(of: line)
        let fixed = status == .starting || status == .started || line.sessionId != nil
        return HStack(spacing: 8) {
            Toggle("Start this one", isOn: Binding(get: { line.included }, set: { plan.setIncluded($0, for: id) }))
                .toggleStyle(.checkbox).labelsHidden().tint(Brand.signalOrange).frame(width: 16).disabled(fixed)
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    if let number = line.item.shortNumber { Text(number).font(.caption.monospaced()).foregroundStyle(.secondary).fixedSize() }
                    Text(line.item.title).lineLimit(1).help(line.item.title)
                }
                note(line, status)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            Group {
                if plan.needsRepo { repoPicker(id).frame(width: Self.widths.repo, alignment: .leading) }
                Picker("Agent", selection: Binding(get: { plan.agent(of: id) }, set: { plan.setAgent($0, for: id) })) {
                    ForEach(store.agentKinds.offered(keeping: plan.agent(of: id)), id: \.self) { Text(store.agentKinds.name(of: $0)).tag($0) }
                }.labelsHidden().frame(width: Self.widths.agent, alignment: .leading)
                Picker("Computer", selection: Binding(get: { plan.host(of: id) }, set: { plan.setHost($0, for: id) })) {
                    ForEach(AgentHost.choices(store.hosts, including: plan.host(of: id)), id: \.self) { Text(verbatim: AgentHost.label($0, among: store.hosts)).tag($0) }
                }.labelsHidden().frame(width: Self.widths.host, alignment: .leading)
                if plan.needsRepo {
                    TextField("Branch", text: Binding(get: { plan.branch(of: id) }, set: { plan.setBranch($0, for: id) }))
                        .textFieldStyle(.roundedBorder).font(.system(size: 11, design: .monospaced)).labelsHidden()
                        .frame(width: Self.widths.branch).help(plan.branch(of: id))
                }
            }
            .disabled(fixed || !line.included)
        }
        .frame(height: 61)
        .opacity(line.included ? 1 : 0.6)
    }

    @ViewBuilder private func note(_ line: StartLine, _ status: StartStatus) -> some View {
        switch status {
        case .starting:
            HStack(spacing: 5) { ProgressView().controlSize(.mini); Text("Starting…") }.font(.caption).foregroundStyle(ItemTone.info.ink)
        case .started:
            Label(line.sessionId.flatMap { store.session($0) }?.state == .preparing ? "Setting up…" : "Started", systemImage: "checkmark.circle.fill")
                .font(.caption).foregroundStyle(ItemTone.good.ink)
        case .failed(let reason):
            HStack(spacing: 6) {
                Image(systemName: "exclamationmark.triangle.fill")
                Text(reason).lineLimit(2).help(reason).textSelection(.enabled)
                Button("Try again") { Task { await plan.retry(line.id) } }.buttonStyle(.link).fixedSize()
                if plan.asksToStartWithoutFiles(line.id) {
                    Button("Start without the files") { Task { await plan.startWithoutFiles(line.id) } }.buttonStyle(.link).fixedSize()
                }
            }
            .font(.caption).foregroundStyle(ItemTone.bad.ink)
        case .waiting:
            if let name = line.agentName {
                Text(line.included ? "Has an agent already: \(name). Starting another." : "Has an agent: \(name). Left out.")
                    .font(.caption).foregroundStyle(.secondary).lineLimit(1).help(name)
            }
        }
    }

    private func repoPicker(_ id: String) -> some View {
        let chosen = plan.repo(of: id)
        let looking = plan.lines.first { $0.id == id }?.looking == true
        return HStack(spacing: 4) {
            Picker("Repository", selection: Binding(get: { chosen }, set: { path in
                if path == "\u{0}" { if let p = pickFolder(message: "Choose a git repository") { plan.setRepo(p, for: id) } }
                else { plan.setRepo(path, for: id) }
            })) {
                if chosen.isEmpty { Text(looking ? "Looking…" : "Choose…").tag("") }
                ForEach(store.repos) { Text(($0.path as NSString).lastPathComponent).tag($0.path) }
                if !chosen.isEmpty, !store.repos.contains(where: { $0.path == chosen }) { Text(verbatim: (chosen as NSString).lastPathComponent).tag(chosen) }
                Divider()
                Text("Other folder…").tag("\u{0}")
            }
            .labelsHidden()
            if looking { ProgressView().controlSize(.mini).help("Finding the right repository…") }
        }
    }
}
