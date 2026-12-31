import SwiftUI
import SwitchyardKit

/// The page "Jira boards": the column "Send to Agent", then the columns of the board as Jira has them.
struct BoardsView: View {
    @Environment(AppStore.self) private var store
    @State private var choosing: BoardSend?
    @State private var targeted: BoardDropTarget?

    var body: some View {
        let boards = store.boards
        VStack(alignment: .leading, spacing: 10) {
            if let board = boards.current {
                header(board)
                ForEach(boards.problems, id: \.self) { ProblemLine(text: $0) }
                if board.neverRead { reading }
                if board.more { Text("The board has more tickets than are shown.").font(.caption).foregroundStyle(Brand.quietInk) }
                HStack(alignment: .top, spacing: 10) {
                    // Outside the scrolling: a card far right can be dropped on it, and a failure stays in sight.
                    column("Send to Agent", count: boards.sends.count, target: .send) {
                        Text("Drop a ticket here").font(.callout).foregroundStyle(Brand.quietInk)
                            .frame(maxWidth: .infinity).padding(.vertical, 6)
                        ForEach(boards.sends) { send in
                            BoardSendCard(send: send) { choosing = send }
                        }
                    }
                    ScrollView(.horizontal) {
                        HStack(alignment: .top, spacing: 10) {
                            ForEach(Array(board.columns.enumerated()), id: \.offset) { _, part in
                                let tickets = boards.tickets(in: part), targets = boards.moveTargets(from: part)
                                column(part.name, count: tickets.count, target: .column(part.statusIds)) {
                                    ForEach(tickets) { BoardTicketCard(ticket: $0, targets: targets) }
                                }
                            }
                        }
                    }
                }
            } else {
                switch boards.emptyNote {
                case .noneChosen: EmptyState(title: "No board yet", symbol: "rectangle.split.3x1", message: "Choose boards in Settings, Sources, in the Jira card.")
                case .failed(let failure): EmptyState(title: "The boards could not be read", symbol: "exclamationmark.triangle", message: failure)
                case .reading: reading.frame(maxWidth: .infinity, maxHeight: .infinity)
                }
            }
        }
        .padding(16)
        .task { await boards.enter() }
        .sheet(item: $choosing) { BoardRepositorySheet(send: $0) }
        // Closed only by an answer: the binding would otherwise cancel the question that follows this one.
        .sheet(item: Binding(get: { boards.question }, set: { _ in })) { BoardMoveSheet(question: $0) }
    }

    private var reading: some View {
        HStack(spacing: 6) {
            ProgressView().controlSize(.small)
            Text("Reading the board…").foregroundStyle(Brand.quietInk)
        }
    }

    private func header(_ board: BoardView) -> some View {
        HStack(spacing: 12) {
            Picker("Board", selection: Binding(get: { board.id }, set: { id in Task { await store.boards.select(id) } })) {
                ForEach(store.boards.views) { Text(verbatim: $0.name).tag($0.id) }
            }
            .labelsHidden().fixedSize().accessibilityLabel("Board")
            Picker("Assignee", selection: Binding(get: { store.boards.assignee }, set: { store.boards.chooseAssignee($0) })) {
                ForEach(store.boards.assigneeOptions, id: \.choice) { Text(verbatim: $0.title).tag($0.choice) }
            }
            .fixedSize().accessibilityLabel("Assignee").accessibilityValue(Text(verbatim: store.boards.assigneeTitle))
            if let note = store.boards.shownNote { Text(verbatim: note).font(.caption).foregroundStyle(Brand.quietInk).lineLimit(1) }
            if let sprint = board.sprint { Text(verbatim: sprint).font(.headline).lineLimit(1) }
            if let read = board.readAt {
                SwiftUI.TimelineView(.everyMinute) { time in
                    Text(BoardWords.readAgo(read, now: time.date)).font(.caption).foregroundStyle(Brand.quietInk)
                }
            }
            if store.boards.refreshing { ProgressView().controlSize(.small).accessibilityLabel("Reading the board") }
            Spacer()
            Button("Refresh") { Task { await store.boards.refresh() } }.disabled(store.boards.refreshing || store.connection != .connected)
        }
    }

    private func column<Cards: View>(_ name: String, count: Int, target: BoardDropTarget, @ViewBuilder cards: () -> Cards) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(verbatim: name).font(.headline).lineLimit(1)
                Text("\(count)").font(.caption.monospacedDigit()).foregroundStyle(Brand.quietInk)
            }
            .accessibilityElement(children: .combine).accessibilityAddTraits(.isHeader)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 8) { cards() }
            }
        }
        .padding(10)
        .frame(width: 240)
        .frame(maxHeight: .infinity, alignment: .top)
        .background(RoundedRectangle(cornerRadius: 9).fill(Color.primary.opacity(0.045)))
        .overlay { if targeted == target { RoundedRectangle(cornerRadius: 9).strokeBorder(Color.accentColor, lineWidth: 2) } }
        .contentShape(Rectangle())
        .dropDestination(for: String.self) { dragged, _ in store.boards.drop(dragged, on: target) } isTargeted: { over in
            if over { targeted = store.boards.takes(target) ? target : nil } else if targeted == target { targeted = nil }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel(name)
    }
}

private struct BoardCardShape: ViewModifier {
    func body(content: Content) -> some View {
        content.padding(9).frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 8).fill(.background))
            .overlay(RoundedRectangle(cornerRadius: 8).stroke(.separator))
    }
}

private struct BoardTicketCard: View {
    @Environment(AppStore.self) private var store
    let ticket: BoardTicket
    /// The columns of "Move to".
    let targets: [BoardColumn]

    var body: some View {
        let moving = store.boards.isMoving(ticket.key)
        let link = ExternalLinks.safeURL(ticket.url, source: .jira, jiraBaseUrl: store.settings.jiraBaseUrl)
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: 6) {
                Text(verbatim: ticket.key).font(.caption.monospaced().weight(.semibold))
                Spacer(minLength: 0)
                if moving { ProgressView().controlSize(.mini).accessibilityLabel("Moving \(ticket.key)") }
                if let agent = ticket.sessionId {
                    Button { store.open(agent: agent) } label: { Image(systemName: "terminal.fill").foregroundStyle(Brand.orangeText) }
                        .buttonStyle(.plain).help("Open the agent of this ticket").accessibilityLabel("Open the agent of \(ticket.key)")
                }
                Menu { actions(link) } label: { Image(systemName: "ellipsis.circle") }
                    .menuStyle(.borderlessButton).menuIndicator(.hidden).fixedSize().accessibilityLabel("Ticket \(ticket.key)")
            }
            // Not a Button: it would take the mouse, and a drag could not start from the title.
            VStack(alignment: .leading, spacing: 3) {
                Text(verbatim: ticket.title).font(.callout).lineLimit(4).multilineTextAlignment(.leading)
                Text(verbatim: [ticket.typeLabel, ticket.priority, ticket.assignee].compactMap { $0 }.joined(separator: " · "))
                    .font(.caption).foregroundStyle(Brand.quietInk).lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .contentShape(Rectangle())
            .onTapGesture { open(link) }
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { open(link) }
            .help(link == nil ? ticket.title : "Open \(ticket.key) in Jira")
        }
        .modifier(BoardCardShape())
        .opacity(moving ? 0.55 : 1)
        .modifier(BoardTicketDrag(key: ticket.key, enabled: !store.boards.busy.contains(ticket.key)))
        .contextMenu { actions(link) }
    }

    private func open(_ link: URL?) {
        if let link { NSWorkspace.shared.open(link) }
    }

    @ViewBuilder private func actions(_ link: URL?) -> some View {
        Button("Send to Agent") { Task { await store.boards.send(ticket.key) } }
            .disabled(store.boards.busy.contains(ticket.key) || store.connection != .connected)
        if !targets.isEmpty {
            Menu("Move to") {
                ForEach(Array(targets.enumerated()), id: \.offset) { _, column in
                    Button { store.boards.move(ticket.key, to: column.statusIds) } label: { Text(verbatim: column.name) }
                }
            }
            .disabled(store.boards.busy.contains(ticket.key) || store.connection != .connected)
        }
        if let link { Button("Open in Jira") { NSWorkspace.shared.open(link) } }
    }
}

private struct BoardTicketDrag: ViewModifier {
    @Environment(AppStore.self) private var store
    let key: String
    let enabled: Bool

    func body(content: Content) -> some View {
        if enabled {
            // Not `draggable`: the page has to know when a drag begins.
            content.onDrag {
                store.boards.startDrag(key)
                return NSItemProvider(object: key as NSString)
            }
        } else {
            content
        }
    }
}

/// Which status of the column a ticket goes to.
struct BoardMoveSheet: View {
    @Environment(AppStore.self) private var store
    let question: BoardMoveQuestion

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text(verbatim: question.title).font(.title3.weight(.semibold))
            ForEach(question.choose) { status in
                Button { store.boards.answer(question, with: status) } label: {
                    Text(verbatim: status.name).lineLimit(1).frame(maxWidth: .infinity)
                }
                .controlSize(.large)
            }
            HStack {
                Spacer()
                Button("Cancel") { store.boards.answer(question, with: nil) }.keyboardShortcut(.cancelAction)
            }
        }
        .padding(16).frame(width: 320)
    }
}

private struct BoardSendCard: View {
    @Environment(AppStore.self) private var store
    let send: BoardSend
    let chooseRepository: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(verbatim: send.key).font(.caption.monospaced().weight(.semibold))
            Text(verbatim: send.title).font(.callout).lineLimit(3)
            if send.state == .running {
                HStack(spacing: 6) {
                    ProgressView().controlSize(.small)
                    Text(send.step == .repository ? "Finding the repository…" : send.step == .move ? "Moving to In Progress…" : "Starting the agent…")
                        .font(.caption).foregroundStyle(Brand.quietInk)
                }
            } else if let problem = send.problem {
                ProblemLine(text: problem)
            } else if send.state == .needsYou {
                ProblemLine(text: "Core is not sure which repository this needs.", symbol: "questionmark.circle", ink: Brand.quietInk)
            }
            ForEach(send.actions, id: \.self) { action in
                switch action {
                case .chooseRepository: button("Choose repository", chooseRepository)
                case .chooseInProgress:
                    button("Choose what In Progress means") {
                        store.focusedConnector = .jira
                        store.openSettings(.sources)
                    }
                case .retry: button("Retry") { Task { await store.boards.retry(send.key) } }
                case .remove: button("Remove") { Task { await store.boards.remove(send.key) } }
                }
            }
        }
        .modifier(BoardCardShape())
    }

    private func button(_ title: String, _ action: @escaping () -> Void) -> some View {
        Button(title, action: action).controlSize(.small)
            .disabled(store.boards.busy.contains(send.key) || store.connection != .connected)
            .accessibilityLabel("\(title): \(send.key)")
    }
}

/// The repository of a ticket, with the fields of the start form.
private struct BoardRepositorySheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let send: BoardSend
    @State private var repoPath = ""
    @State private var baseBranch = ""

    private var suggested: [RepoCandidate] {
        [send.suggestion?.primary].compactMap { $0 } + (send.suggestion?.also ?? [])
    }
    private var defaultBranch: String? { store.repos.first { $0.path == repoPath }?.defaultBaseBranch }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Repository for \(send.key)").font(.title3.weight(.semibold))
            Text(verbatim: send.title).font(.callout).lineLimit(2)
            Form {
                HStack {
                    Picker("Repo", selection: $repoPath) {
                        if repoPath.isEmpty { Text("Choose a repository").tag("") }
                        ForEach(store.repos) { Text(($0.path as NSString).lastPathComponent).tag($0.path) }
                        ForEach(unsavedSuggestions(suggested, saved: store.repos), id: \.path) { Text(verbatim: $0.name).tag($0.path) }
                    }
                    Button("Add repository…") { addRepo() }.controlSize(.small)
                }
                if let reason = send.suggestion?.reason, !reason.isEmpty { Text(verbatim: reason).font(.caption).foregroundStyle(.secondary) }
                TextField("Base branch", text: $baseBranch, prompt: Text(verbatim: defaultBranch ?? "main"))
                    .font(.system(.body, design: .monospaced))
            }
            .formStyle(.grouped)
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Send to Agent") {
                    let branch = baseBranch.trimmingCharacters(in: .whitespaces)
                    Task { await store.boards.send(send.key, repoPath: repoPath, baseBranch: branch.isEmpty ? defaultBranch : branch) }
                    dismiss()
                }
                .buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction).disabled(repoPath.isEmpty)
            }
        }
        .padding(16).frame(width: 540)
        .onAppear { repoPath = send.suggestion?.primary?.path ?? "" }
    }

    private func addRepo() {
        guard let path = pickFolder(message: "Choose a git repository") else { return }
        let repo = RepoConfig(path: path, defaultBaseBranch: "main", defaultAgent: store.settings.defaultAgent,
                              worktreeRoot: path + "-worktrees")
        Task { if await store.saveRepo(repo) { repoPath = path } }
    }
}

/// "Boards" of the Jira card: the chosen ones, and what "In Progress" means on each.
struct JiraBoardsField: View {
    @Binding var draft: CoreSettings
    @State private var choosing = false

    var body: some View {
        LabeledContent("Boards") { Button("Choose boards…") { choosing = true } }
            .sheet(isPresented: $choosing) { ChooseBoardsSheet(draft: $draft) }
        ForEach(draft.jiraBoards ?? []) { board in
            InProgressPicker(board: board, chosen: Binding(
                get: { draft.jiraBoards?.first { $0.id == board.id }?.inProgress },
                set: { status in
                    if let i = draft.jiraBoards?.firstIndex(where: { $0.id == board.id }) { draft.jiraBoards?[i].inProgress = status }
                }))
        }
    }
}

private struct InProgressPicker: View {
    @Environment(AppStore.self) private var store
    let board: JiraBoardChoice
    @Binding var chosen: String?
    @State private var statuses: [BoardStatus] = []
    @State private var failure: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Picker(selection: $chosen) {
                Text("Find it by itself").tag(String?.none)
                ForEach(statuses) { Text(verbatim: $0.name).tag(String?.some($0.id)) }
                // What is stored stays selected while, or when, Jira does not name it.
                if let chosen, !statuses.contains(where: { $0.id == chosen }) { Text(verbatim: "Status \(chosen)").tag(String?.some(chosen)) }
            } label: {
                Text(verbatim: "\(board.name): In Progress means")
            }
            if let failure { ProblemLine(text: failure) }
        }
        .task(id: board.id) {
            do { statuses = try await store.client.boardStatuses(board.id); failure = nil }
            catch { failure = error.localizedDescription }
        }
    }
}

private struct ChooseBoardsSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @Binding var draft: CoreSettings
    @State private var query = ""
    @State private var found: BoardsAvailable?
    @State private var failure: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Choose boards").font(.title3.weight(.semibold))
            TextField("Search", text: $query, prompt: Text("Search boards")).textFieldStyle(.roundedBorder).labelsHidden()
                .accessibilityLabel("Search boards")
            if let failure { ProblemLine(text: failure) }
            List {
                if let found {
                    ForEach(found.boards) { board in
                        Toggle(isOn: chosen(board)) {
                            Text(verbatim: board.project.map { "\(board.name) (\($0))" } ?? board.name)
                        }
                        .toggleStyle(.checkbox)
                    }
                    if found.boards.isEmpty { Text("No boards found.").foregroundStyle(.secondary) }
                } else if failure == nil {
                    ProgressView().controlSize(.small)
                }
            }
            .frame(height: 280)
            if found?.more == true { Text("There are more boards. Type a name to find one.").font(.caption).foregroundStyle(.secondary) }
            HStack {
                Spacer()
                Button("Done") { dismiss() }.keyboardShortcut(.defaultAction)
            }
        }
        .padding(16).frame(width: 420)
        .task(id: query) {
            // Not one question per letter.
            if !query.isEmpty { try? await Task.sleep(for: .milliseconds(300)) }
            guard !Task.isCancelled else { return }
            do {
                let answer = try await store.client.availableBoards(query: query)
                guard !Task.isCancelled else { return }
                found = answer
                failure = nil
            } catch {
                if !Task.isCancelled { failure = error.localizedDescription }
            }
        }
    }

    private func chosen(_ board: BoardInfo) -> Binding<Bool> {
        Binding(get: { draft.jiraBoards?.contains { $0.id == board.id } == true }, set: { on in
            var list = draft.jiraBoards ?? []
            store.boards.choose(board, on, in: &list)
            draft.jiraBoards = list
        })
    }
}
