import SwiftUI
import SwitchyardKit

/// The focus pane. Terminal first: slim rows on top (header, optional banner), then the terminal
/// with a thin strip of icons beside it. A panel opens over the terminal and never changes its size.
struct AgentView: View {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    let session: Session
    @State private var rest = KeyboardRest()
    @State private var hosted = HostedTerminal()
    /// The paused engine whose conversation is looked at.
    private var paused: AgentKind? { store.engineSwitch.looked(session) }

    var body: some View {
        // Before the terminal area below is updated.
        hosted.show(session.id)
        return VStack(spacing: 0) {
            HeaderRow(session: session)
            if let line = OtherAgentsNote.sessionLine(session.otherAgents) {
                // Nothing is blocked: a quiet line, for as long as the agent is here.
                Text(verbatim: line).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.bottom, 4)
                    .accessibilityLabel(line)
            }
            let notes = AgentNotes.lines(for: session, kinds: store.agentKinds)
            if !notes.isEmpty {
                Text(verbatim: notes.joined(separator: "\n")).font(.caption).foregroundStyle(.secondary).lineLimit(3)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.bottom, 4)
                    .accessibilityLabel(notes.joined(separator: " "))
                    .accessibilityIdentifier("agentNotes")
            }
            // Its height is kept from the start: what arrives later never changes the size of the terminal.
            if store.accounts.supported {
                AccountLine(parts: store.accountParts(of: session))
                    .frame(maxWidth: .infinity, alignment: .leading).frame(height: AccountLine.height).clipped()
                    .padding(.horizontal, 12).padding(.bottom, 4)
            }
            if let stop = session.limitStop { LimitLine(session: session, stop: stop) }
            if let switching = session.switching { SwitchingBar(session: session, switching: switching) }
            // Its text is read in full before the page below gets its share of a small window.
            BannerRow(session: session).layoutPriority(1)
            CopyRemovedBar(session: session).id(session.id).layoutPriority(1)
            NoticesArea(session: session).layoutPriority(1)
            // The dropdown hangs from the bar as one piece: no line between them, and the same height as the line,
            // so that the terminal keeps its size.
            Divider().opacity(store.questionOpen ? 0 : 1)
                .background {
                    let palette = AskPalette.of(session)
                    if store.questionOpen { palette.fill.overlay(alignment: .leading) { Rectangle().fill(palette.accent).frame(width: 3) } }
                }
            VStack(spacing: 0) {
                if store.engineSwitch.shows(session) { EngineTabBar(session: session) }
                HStack(spacing: 0) {
                    DirectTerminalPane(session: session, panel: store.panel, covered: paused != nil, hosted: hosted)
                        .frame(maxWidth: .infinity, maxHeight: .infinity)
                        .accessibilityHidden(paused != nil)
                        .background { PanelEvents(store: store, rest: rest) }
                        // Over the terminal, which stays as it is underneath.
                        .overlay { if let paused { PausedEngineView(session: session, agent: paused).id("\(session.id) \(paused.rawValue)") } }
                        .overlay { AgentPanelOverlay(session: session) }
                    AgentPanelStrip(session: session)
                }
            }
            // The dropdown hangs from the bar above over the tab bar and the terminal, and stays as wide as the terminal
            // was before: the strip at the right is not covered.
            .overlay { QuestionOverlay(session: session).padding(.trailing, AgentPanelStrip.width) }
        }
        // Whether the strip has a bundle icon.
        .task(id: "\(session.id) \(store.connection == .connected) \(store.bundles.supported)") { await store.bundles.load(session.id) }
        // A Slack item's name starts with an id that nobody reads.
        .navigationTitle(store.sourceItem(session.sourceItemId)?.source == .slack ? store.title(for: session) : session.name)
        // However the panel was closed, typing goes to the agent again.
        .onChange(of: store.panel) { _, panel in
            guard panel == nil, !store.questionOpen, paused == nil, let terminal = model.terminals.existing(session.id)?.view else { return }
            terminal.window?.makeFirstResponder(terminal)
        }
        // Typing must not reach a terminal that is not seen.
        .onChange(of: paused) { _, looked in
            let chosen = store.engineSwitch.takeReturn(session.id)
            guard !store.questionOpen, let terminal = model.terminals.existing(session.id)?.view else { return }
            if looked != nil {
                if let resting = rest.view { terminal.window?.makeFirstResponder(resting) }
                return
            }
            // A switch from elsewhere leaves a field the owner types in alone. Selected text is no such field.
            let typing = (terminal.window?.firstResponder as? NSText)?.isEditable == true
            if chosen || (store.panel == nil && !typing) { terminal.window?.makeFirstResponder(terminal) }
        }
        // The same when the owner closed the dropdown, unless the keyboard was taken elsewhere. Closed by itself,
        // the keyboard goes where typing does nothing.
        .onChange(of: store.questionOpen) { _, open in
            guard !open, store.panel == nil, store.questions.keyboardInDropdown, let terminal = model.terminals.existing(session.id)?.view else { return }
            store.questions.keyboardInDropdown = false
            let target = store.questions.closedByItself == session.id || paused != nil ? rest.view ?? terminal : terminal
            DispatchQueue.main.async { terminal.window?.makeFirstResponder(target) }
        }
    }
}

private struct HeaderRow: View {
    @Environment(AppStore.self) private var store
    let session: Session
    /// The agent a sheet was opened for. This view stays when another agent is shown (a notification, Spotlight,
    /// an address); its open dialog must not come to act on that one.
    @State private var graduating: Session?
    @State private var finishing: Session?
    @State private var confirmDiscard = false
    @State private var width: CGFloat = 1000

    var body: some View {
        HStack(spacing: 8) {
            Text(store.key(for: session)).font(.system(.callout, design: .monospaced).weight(.semibold)).foregroundStyle(.secondary)
            Text(store.title(for: session)).font(.headline).lineLimit(1).truncationMode(.tail)
            if width > 860 {
                Badge(text: session.agent.label, systemImage: "sparkle")
                Badge(text: session.host, systemImage: session.host == localHostName ? "laptopcomputer" : "server.rack")
            }
            if let routine = session.routine {
                Badge(text: CopyText.visible(routine.name), systemImage: "repeat").help("Started by the routine of this name")
            }
            StateChip(session: session).fixedSize()
            Spacer(minLength: 8)
            ForEach(ExternalLinks.links(for: session, items: store.inbox, jiraBaseUrl: store.settings.jiraBaseUrl, yumdrakeUrl: store.settings.yumdrakeUrl), id: \.url) { link in
                Link(destination: link.url) { Label(link.label, systemImage: "arrow.up.right.square") }.font(.callout)
            }
            let folder = WorkspaceOpener.action(for: session)
            Button(folder.label, systemImage: folder.target == .vscode ? "chevron.left.forwardslash.chevron.right" : "folder") {
                WorkspaceOpener.open(folder, session: session)
            }
            .disabled(!folder.isEnabled).help(folder.disabledReason ?? "Open this agent's folder")
            if session.workspaceKind == .scratch {
                Button("Graduate to repo…") { graduating = session }
                    .help("Moves the scratch folder to a new repository")
                Button("Finish & discard", role: .destructive) { confirmDiscard = true }
            } else if session.state != .done {
                Button("Finish…") { finishing = session }
            }
            if store.canRemove(session) {
                Button("Remove from list", systemImage: "minus.circle") { store.requestRemoval(of: [session.id]) }
                    .help("Takes this agent off the list. Its files are not deleted.")
            }
        }
        .controlSize(.small)
        .padding(.horizontal, 12).padding(.vertical, 6)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .sheet(item: $graduating) { GraduateSheet(session: $0) }
        .sheet(item: $finishing) { FinishSheet(session: $0) }
        .onChange(of: store.finishRequested, initial: true) { _, id in
            guard id == session.id else { return }
            store.finishRequested = nil
            finishing = session
        }
        .confirmation(isPresented: $confirmDiscard, title: "Discard \"\(session.name)\"?", message: "The agent ends and its scratch folder is deleted. This cannot be undone.") {
            let id = session.id
            return [ConfirmationButton(title: "Finish & discard", role: .destructive) { Task { _ = await store.discard(id) } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }
}

/// At most one row, and only when something needs attention.
struct BannerRow: View {
    @Environment(AppStore.self) private var store
    @Environment(AppModel.self) private var model
    let session: Session
    private var pane: DirectPaneState { .of(session, in: store, model: model) }

    var body: some View {
        VStack(spacing: 0) {
            // A reason Core gives for an agent that has not failed (Switchyard cannot see what OpenCode does) is shown as written.
            if let reason = session.bannerReason {
                row(tint: .orange, icon: "exclamationmark.triangle.fill") {
                    // Without a limit the row asks for one line per word at its narrowest, and pushes the page out under the toolbar.
                    Text(verbatim: reason).fontWeight(.semibold).lineLimit(3).fixedSize(horizontal: false, vertical: true).help(reason)
                } actions: {}
            }
            current
        }
    }

    @ViewBuilder private var current: some View {
        if session.waitingReason == .interrupted, !DirectPaneState.bannerOffersContinue(session, pane: pane) {
            // The terminal area says it itself, with the same button.
            EmptyView()
        } else if session.state == .waitingOnMe, store.questions.supported, let ask = store.ask(for: session.id) {
            QuestionBar(ask: ask, palette: .of(session))
        } else if session.state == .waitingOnMe {
            row(tint: AskPalette.of(session).accent, icon: session.isFinishedTurn ? "checkmark.bubble.fill" : "questionmark.bubble.fill") {
                Text(verbatim: AgentAsk.words(for: session)).fontWeight(.semibold)
                Text(session.waitingReason == .terminal ? DirectWording.answerInTerminal(session.agent.label)
                     : session.waitingReason == .interrupted ? DirectWording.interrupted : "Answer in the terminal.")
                    .foregroundStyle(.secondary).lineLimit(2).fixedSize(horizontal: false, vertical: true)
            } actions: {
                if DirectPaneState.bannerOffersContinue(session, pane: pane) {
                    Button(DirectWording.continueLabel) { Task { await store.continueSession(session.id) } }.buttonStyle(SignalButtonStyle(compact: true))
                }
            }
        } else if session.state == .failed {
            // The reason can be long; it gets its own wrapped block instead of a single-line row.
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "xmark.octagon.fill").foregroundStyle(.red)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Agent failed").fontWeight(.semibold)
                    let reason = Text(session.failureReason ?? "Look at the terminal for the cause, then retry.").foregroundStyle(.secondary)
                        .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                    // As tall as the reason, up to a limit: a frame with only a limit would take all of it.
                    UpTo(height: 160) { ScrollView { reason }.scrollBounceBehavior(.basedOnSize) }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .layoutPriority(1)
                if session.failedForMissingProgram {
                    Button("Open Settings") { store.openSettings(.agents) }.fixedSize()
                }
                Button("Retry") { Task { await store.retry(session.id) } }.buttonStyle(SignalButtonStyle(compact: true)).fixedSize()
            }
            .font(.callout).controlSize(.small)
            .padding(.horizontal, 12).padding(.vertical, 6)
            .background(Color.red.opacity(0.14))
            .overlay(alignment: .leading) { Rectangle().fill(Color.red).frame(width: 3) }
        } else if session.state == .preparing {
            row(tint: .blue, icon: "hammer.fill") {
                ProgressView().controlSize(.small)
                Text("Preparing the workspace").fontWeight(.semibold)
                Text("Worktree, branch and brief.").foregroundStyle(.secondary)
            } actions: {}
        }
    }

    private func row<L: View, A: View>(tint: Color, icon: String, @ViewBuilder _ label: () -> L, @ViewBuilder actions: () -> A) -> some View {
        HStack(spacing: 8) {
            Image(systemName: icon).foregroundStyle(tint)
            label()
            Spacer(minLength: 8)
            HStack(spacing: 8) { actions() }.fixedSize()
        }
        .font(.callout)
        .controlSize(.small)
        .padding(.horizontal, 12).padding(.vertical, 4)
        .background(tint.opacity(0.14))
        .overlay(alignment: .leading) { Rectangle().fill(tint).frame(width: 3) }
    }
}

struct LinkTicketSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let session: Session
    @State private var choice: String?

    private var candidates: [SourceItem] { store.inbox.filter { $0.sessionId == nil || $0.sessionId == session.id } }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Link \"\(session.name)\" to a ticket").font(.headline)
            Text("This lets the finish step comment back on the source.").font(.callout).foregroundStyle(.secondary)
            if candidates.isEmpty {
                EmptyState(title: "No inbox items to link", symbol: "tray", message: "Refresh the Inbox, or check that a source is enabled in Settings.")
                    .frame(height: 160)
            } else {
                List(candidates, selection: $choice) { item in
                    HStack {
                        Image(systemName: item.source.symbol).foregroundStyle(.secondary)
                        Text(item.readableId).font(.system(.callout, design: .monospaced))
                        Text(item.title).lineLimit(1)
                    }.tag(item.id as String?)
                }
                .frame(height: 220)
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Link") {
                    guard let choice else { return }
                    Task { await store.linkSource(session.id, itemId: choice); dismiss() }
                }
                .buttonStyle(SignalButtonStyle()).disabled(choice == nil).keyboardShortcut(.defaultAction)
            }
        }
        .padding(20).frame(width: 520)
    }
}

struct FinishSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let session: Session
    @State private var steps = FinishSteps()
    @State private var working = false
    @State private var warnings: [String] = []
    @State private var finished = false

    /// A source that is not loaded may well take one; Core refuses what it cannot post.
    private var takesComments: Bool { store.sourceItem(session.sourceItemId)?.takesComments ?? true }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Finish \"\(session.name)\"").font(.headline)
            if finished {
                Label("Finished.", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                ForEach(warnings, id: \.self) { Label($0, systemImage: "exclamationmark.triangle").font(.callout) }
                HStack { Spacer(); Button("Close") { dismiss() }.buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction) }
            } else {
                Toggle("Open a draft pull request", isOn: $steps.openDraftPr)
                Toggle("Comment on the source ticket with a summary", isOn: $steps.commentBack)
                    .disabled(session.sourceItemId == nil || !takesComments)
                if session.sourceItemId == nil { Text("Link a ticket first to enable comment-back.").font(.caption).foregroundStyle(.secondary) }
                else if !takesComments, let item = store.sourceItem(session.sourceItemId) { Text(item.noCommentsWords).font(.caption).foregroundStyle(.secondary) }
                Toggle("Remove the worktree", isOn: $steps.removeWorktree)
                Toggle("Export plan, decisions and summary to Obsidian", isOn: $steps.exportToObsidian)
                HStack {
                    Spacer()
                    Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                    Button {
                        Task {
                            working = true
                            if let result = await store.finish(session.id, steps: steps) {
                                warnings = result.warnings
                                if warnings.isEmpty { dismiss() } else { finished = true }
                            }
                            working = false
                        }
                    } label: { HStack { if working { ProgressView().controlSize(.small) }; Text("Finish") } }
                    .buttonStyle(SignalButtonStyle()).disabled(working).keyboardShortcut(.defaultAction)
                }
            }
        }
        .padding(20).frame(width: 460)
        .onAppear {
            steps = store.settings.finishDefaults
            if session.sourceItemId == nil || !takesComments { steps.commentBack = false }
        }
    }
}

struct GraduateSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    let session: Session
    @State private var destination = ""
    @State private var working = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Graduate to repo").font(.headline)
            Text(remote
                 ? "Moves the scratch folder to a new repo on \(session.host), keeps the history and makes an import commit. The destination is a path on \(session.host); ~ is fine. Adding a remote or pushing are separate steps."
                 : "Moves the scratch folder to a new local repo, keeps the history and makes an import commit. Adding a remote or pushing are separate steps.")
                .font(.callout).foregroundStyle(.secondary)
            HStack {
                TextField(remote ? "Destination on \(session.host)" : "Destination", text: $destination).textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced))
                if !remote { Button("Choose…") { if let p = pickFolder(message: "Choose where the new repo goes") { destination = p + "/" + slug } } }
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button {
                    Task { working = true; if await store.graduate(session.id, destination: destination) { dismiss() }; working = false }
                } label: { HStack { if working { ProgressView().controlSize(.small) }; Text("Graduate") } }
                .buttonStyle(SignalButtonStyle()).disabled(working || destination.isEmpty).keyboardShortcut(.defaultAction)
            }
        }
        .padding(20).frame(width: 520)
        .onAppear { destination = (remote ? "~" : store.settings.graduateRoot) + "/" + slug }
    }

    private var remote: Bool { session.host != localHostName }

    private var slug: String {
        let s = session.name.lowercased().map { $0.isLetter || $0.isNumber ? $0 : "-" }
        return String(s).split(separator: "-", omittingEmptySubsequences: true).joined(separator: "-")
    }
}
