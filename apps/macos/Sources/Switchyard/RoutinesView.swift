import SwiftUI
import SwitchyardKit

// The page "Routines" and its form. Names and prompts can come from an agent: shown with `Text(verbatim:)` only.

struct RoutinesView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let model = store.routines
        ScrollViewReader { scroll in TimelineView(.everyMinute) { time in
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 18) {
                    HStack(alignment: .firstTextBaseline) {
                        Text("An agent that starts by itself at set times with a set prompt.").foregroundStyle(.secondary)
                        Spacer(minLength: 8)
                        Button("New routine") { model.add() }.disabled(store.connection != .connected)
                    }
                    if let error = model.error { Text(verbatim: CopyText.visible(error)).foregroundStyle(ItemTone.bad.ink) }
                    if let problem = model.coreProblem { ProblemLine(text: RoutineWords.lines(problem)) }
                    ConnectionsUnread()
                    if model.saysNone { Text("No routines yet.").foregroundStyle(.secondary) }
                    ForEach(model.list) { RoutineCard(routine: $0, now: time.date) }
                }
                .padding(16).frame(maxWidth: 900, alignment: .leading).frame(maxWidth: .infinity)
            }
        }
        // Sent here by a notification.
        .onChange(of: model.focus, initial: true) { _, id in
            guard let id else { return }
            scroll.scrollTo(id, anchor: .top)
            model.focus = nil
        } }
        .navigationTitle("Routines")
        // What Core can do may be known only after the page is up.
        .task(id: "\(store.connection == .connected) \(model.supported) \(store.servers.savedSupported)") {
            await model.load()
            await model.loadConnections()
        }
        .sheet(item: Binding(get: { model.editor }, set: { if $0 == nil { model.closeEditor() } })) { RoutineForm(editor: $0) }
        .confirmation(model.question, onEnded: { model.questionEnded() })
    }
}

private struct RoutineCard: View {
    @Environment(AppStore.self) private var store
    let routine: Routine
    let now: Date

    var body: some View {
        let model = store.routines
        let name = CopyText.visible(routine.name)
        Panel(title: name, trailing: {
            if routine.approved {
                Toggle("On", isOn: Binding(get: { routine.enabled }, set: { on in Task { await model.enable(routine.id, on) } }))
                    .toggleStyle(.switch).controlSize(.small).disabled(model.isBusy(routine.id)).accessibilityLabel("On, \(name)")
            }
        }) {
            VStack(alignment: .leading, spacing: 5) {
                Text(verbatim: routine.statusWords(now: now)).font(.callout.weight(.medium))
                if routine.approved {
                    quiet("\(RoutineWords.schedule(routine.schedule)) · \(RoutineWords.place(routine.input))")
                    quiet("Can reach: " + (routine.connections.isEmpty ? "no saved connections"
                                            : routine.connections.map(model.connectionWords).joined(separator: ", ")))
                    if let run = routine.lastRun { RunLine(run: run, heading: "Last run") }
                }
                if let problem = model.problem(of: routine.id) { ProblemLine(text: CopyText.visible(problem)) }
                if let proposal = routine.proposal { ProposalBlock(routine: routine, proposal: proposal) }
                if routine.approved {
                    runs(model)
                    HStack(spacing: 8) {
                        Spacer(minLength: 0)
                        Button("Run now") { Task { await model.runNow(routine.id) } }
                            .disabled(model.isBusy(routine.id)).accessibilityLabel("Run now, \(name)")
                        Button("Edit") { model.edit(routine) }.accessibilityLabel("Edit, \(name)")
                        Button("Delete") { model.askToDelete(routine) }.accessibilityLabel("Delete, \(name)")
                    }
                    .controlSize(.small)
                }
            }
        }
    }

    private func runs(_ model: RoutinesModel) -> some View {
        DisclosureGroup("Runs", isExpanded: Binding(get: { model.opened.contains(routine.id) }, set: { model.showRuns(routine.id, $0) })) {
            VStack(alignment: .leading, spacing: 6) {
                if model.runs(of: routine.id).isEmpty { quiet("No runs yet.") }
                ForEach(model.runs(of: routine.id)) { RunLine(run: $0, heading: nil) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .font(.callout)
    }

    private func quiet(_ words: String) -> some View {
        Text(verbatim: words).font(.callout).foregroundStyle(Brand.quietInk).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }
}

private struct RunLine: View {
    @Environment(AppStore.self) private var store
    let run: RoutineRun
    let heading: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(verbatim: (heading.map { "\($0): " } ?? "") + RoutineWords.result(run.state) + " · "
                     + run.at.formatted(date: .abbreviated, time: .shortened) + (run.byHand ? " · Run now" : ""))
                    .font(.callout)
                if let id = run.sessionId {
                    if store.session(id) != nil { Button("Open agent") { store.open(agent: id) }.buttonStyle(.link).font(.callout) }
                    else { Text("Its agent is gone").font(.caption).foregroundStyle(Brand.quietInk) }
                }
            }
            if let words = run.reason ?? run.said {
                Text(verbatim: RoutineWords.lines(words)).font(.caption).foregroundStyle(run.state == "needs_you" ? ItemTone.attention.ink : Brand.quietInk)
                    .textSelection(.enabled).lineLimit(6).fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// Why the connections are not named and "Approve" is off, and another try.
private struct ConnectionsUnread: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        if let problem = store.routines.connectionsProblem {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                ProblemLine(text: "The saved connections could not be read: \(CopyText.visible(problem))")
                Button("Try again") { Task { await store.routines.loadConnections() } }
                    .controlSize(.small).accessibilityLabel("Try to read the saved connections again")
            }
        }
    }
}

/// What an agent asks for, apart from what is in use.
private struct ProposalBlock: View {
    @Environment(AppStore.self) private var store
    let routine: Routine
    let proposal: RoutineProposal

    var body: some View {
        let model = store.routines
        let change = routine.approved
        let name = CopyText.visible(routine.name)
        VStack(alignment: .leading, spacing: 6) {
            Text(verbatim: "\(change ? "A change proposed" : "Proposed") by the agent \(RoutineWords.lines(CopyText.visible(proposal.by))). Not in use.")
                .font(.callout.weight(.semibold)).foregroundStyle(ItemTone.attention.ink)
            ForEach(RoutineWords.approval(of: proposal.routine, approved: change ? routine.input : nil, names: model.connectionWords)) { row in
                VStack(alignment: .leading, spacing: 1) {
                    Text(verbatim: row.before == nil ? row.label : "\(row.label) · changed").font(.caption.weight(.semibold)).foregroundStyle(Brand.quietInk)
                    if let before = row.before {
                        value("Now: \(before)").foregroundStyle(Brand.quietInk)
                        value("Proposed: \(row.after)")
                    } else {
                        value(row.after)
                    }
                }
                .accessibilityElement(children: .combine)
            }
            if !proposal.routine.connections.isEmpty { ConnectionsUnread() }
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                Button("Reject") { Task { await model.reject(routine) } }.disabled(model.isBusy(routine.id) || !model.isArmed(routine)).accessibilityLabel("Reject, \(name)")
                Button("Approve") { Task { await model.approve(routine) } }
                    .disabled(model.isBusy(routine.id) || !model.canApprove(routine)).accessibilityLabel("Approve, \(name)")
            }
            .controlSize(.small)
        }
        .padding(8).frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8).fill(.quinary))
        // Whatever changes here is read before it can be answered.
        .task(id: model.onScreen(routine)) { await model.holdProposal(routine) }
    }

    private func value(_ words: String) -> Text { Text(verbatim: words).font(.callout) }
}

private struct RoutineForm: View {
    @Environment(AppStore.self) private var store
    @Bindable var editor: RoutineEditor

    var body: some View {
        let draft = editor.draft
        let problem = draft.problem(now: Date())
        VStack(alignment: .leading, spacing: 10) {
            Text(draft.id == nil ? "New routine" : "Edit routine").font(.headline).accessibilityAddTraits(.isHeader)
            Form {
                TextField("Name", text: $editor.draft.name)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Prompt").accessibilityHidden(true)
                    TextEditor(text: $editor.draft.prompt).font(.body).frame(height: 80).accessibilityLabel("Prompt")
                }
                schedule
                Picker("Agent", selection: $editor.draft.agent) {
                    Text("The default agent").tag(AgentKind?.none)
                    ForEach(store.agentKinds.offered(keeping: draft.agent ?? store.settings.defaultAgent).filter { $0.rawValue != "opencode" }, id: \.self) {
                        Text(store.agentKinds.name(of: $0)).tag(AgentKind?.some($0))
                    }
                }
                place
                connections
                RemoteControlToggle(agent: draft.agent ?? store.settings.defaultAgent, choice: $editor.draft.remoteControl)
                note("The routine's agent runs as you. yard reaches only what you choose here; this computer's own ssh is not limited. The agent's own permissions may ask, then the run waits for you.")
            }
            .formStyle(.grouped)
            if let refusal = editor.refusal { ProblemLine(text: CopyText.visible(refusal)) }
            HStack {
                if let problem { Text(verbatim: problem).font(.callout).foregroundStyle(Brand.quietInk) }
                Spacer()
                if editor.saving { ProgressView().controlSize(.small) }
                Button("Cancel", role: .cancel) { store.routines.closeEditor() }.keyboardShortcut(.cancelAction)
                Button("Save") { Task { await store.routines.save(editor) } }
                    .buttonStyle(SignalButtonStyle()).disabled(problem != nil || editor.saving)
            }
        }
        .padding(16).frame(width: 560, height: 640)
    }

    @ViewBuilder private var schedule: some View {
        Picker("Schedule", selection: $editor.draft.repeats) {
            Text("Weekly").tag(true)
            Text("Once").tag(false)
        }
        .pickerStyle(.segmented)
        if editor.draft.repeats {
            HStack(spacing: 4) {
                ForEach(RoutineWords.week, id: \.self) { day in
                    Toggle(RoutineWords.day(day), isOn: Binding(get: { editor.draft.weekdays.contains(day) }, set: { on in
                        if on { editor.draft.weekdays.insert(day) } else { editor.draft.weekdays.remove(day) }
                    }))
                    .toggleStyle(.button)
                }
            }
            .accessibilityElement(children: .contain).accessibilityLabel("Days")
            ForEach(editor.draft.times.indices, id: \.self) { index in
                HStack {
                    DatePicker("Time", selection: time(index), displayedComponents: .hourAndMinute)
                    if editor.draft.times.count > 1 {
                        Button("Remove") { editor.draft.times.remove(at: index) }.controlSize(.small)
                            .accessibilityLabel("Remove the time \(editor.draft.times[index])")
                    }
                }
            }
            Button("Add a time") { editor.draft.times.append("17:00") }.controlSize(.small)
        } else {
            DatePicker("Date and time", selection: $editor.draft.once, displayedComponents: [.date, .hourAndMinute])
        }
    }

    /// A time of the list, "09:00", as the picker takes it.
    private func time(_ index: Int) -> Binding<Date> {
        Binding(get: {
            let parts = (editor.draft.times.indices.contains(index) ? editor.draft.times[index] : "").split(separator: ":").compactMap { Int($0) }
            return Calendar.current.date(bySettingHour: parts.first ?? 9, minute: parts.count > 1 ? parts[1] : 0, second: 0, of: Date()) ?? Date()
        }, set: { date in
            guard editor.draft.times.indices.contains(index) else { return }
            let clock = Calendar.current.dateComponents([.hour, .minute], from: date)
            editor.draft.times[index] = String(format: "%02d:%02d", clock.hour ?? 0, clock.minute ?? 0)
        })
    }

    @ViewBuilder private var place: some View {
        Picker("Where it works", selection: $editor.draft.place) {
            ForEach(RoutineDraft.Place.allCases) { Text($0.label).tag($0) }
        }
        switch editor.draft.place {
        case .worktree:
            HStack {
                Picker("Repo", selection: $editor.draft.repoPath) {
                    Text("Choose a repository").tag("")
                    ForEach(store.repos) { Text(verbatim: ($0.path as NSString).lastPathComponent).tag($0.path) }
                    if !editor.draft.repoPath.isEmpty && !store.repos.contains(where: { $0.path == editor.draft.repoPath }) {
                        Text(verbatim: CopyText.visible(editor.draft.repoPath)).tag(editor.draft.repoPath)
                    }
                }
                Button("Choose…") { if let path = pickFolder(message: "Choose a git repository") { editor.draft.repoPath = path } }
                    .controlSize(.small).accessibilityLabel("Choose the repository")
            }
            TextField("Base branch", text: $editor.draft.baseBranch,
                      prompt: Text(verbatim: store.repos.first { $0.path == editor.draft.repoPath }?.defaultBaseBranch ?? "main"))
        case .folder:
            HStack {
                TextField("Folder", text: $editor.draft.folder).font(.system(.body, design: .monospaced))
                Button("Choose…") { if let path = pickFolder(message: "Choose the folder the agent works in") { editor.draft.folder = path } }
                    .controlSize(.small).accessibilityLabel("Choose the folder")
            }
        case .own:
            note("The same folder for each run, under your scratch folders.")
        }
        Picker("Host", selection: $editor.draft.host) {
            ForEach(AgentHost.choices(store.hosts, including: editor.draft.host), id: \.self) {
                Text(verbatim: AgentHost.label($0, among: store.hosts)).tag($0)
            }
        }
    }

    @ViewBuilder private var connections: some View {
        if store.servers.savedSupported {
            let model = store.routines
            let saved = model.connections
            let gone = editor.draft.connections.filter { id in model.connectionsKnown && !saved.contains { $0.id == id } }
            let remote = editor.draft.host != localHostName
            Section("Connections") {
                if saved.isEmpty && gone.isEmpty { note("None saved yet. Add them in Settings, Connections.") }
                ForEach(saved) { server in
                    VStack(alignment: .leading, spacing: 2) {
                        Toggle(isOn: chosen(server.id, among: saved)) {
                            Text(verbatim: "\(CopyText.visible(server.name)) (\(server.protocolWord))")
                        }
                        .disabled(!editor.draft.neededBy(server.id, among: saved).isEmpty || (remote && !editor.draft.connections.contains(server.id)))
                        if let words = editor.draft.note(for: server.id, among: saved) { note(words) }
                    }
                }
                ForEach(gone, id: \.self) { id in
                    Toggle("A deleted connection", isOn: chosen(id, among: saved))
                }
                if remote { note("Connections work only for a routine on this computer.") }
                note("A changed choice counts from the next run. The earlier run's agent loses its access when the next one begins.")
            }
        }
    }

    private func chosen(_ id: String, among saved: [AgentServer]) -> Binding<Bool> {
        Binding(get: { editor.draft.connections.contains(id) }, set: { _ in editor.draft.toggle(id, among: saved) })
    }

    private func note(_ words: String) -> some View {
        Text(verbatim: words).font(.caption).foregroundStyle(Brand.quietInk).fixedSize(horizontal: false, vertical: true)
    }
}
