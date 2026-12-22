import SwiftUI
import SwitchyardKit

/// The focus pane. Terminal first: three slim rows on top (header, optional banner, tabs and
/// context), then the terminal or the selected tab fills everything else.
struct AgentView: View {
    @Environment(AppStore.self) private var store
    let session: Session
    private var showsConsent: Bool { session.needsProjectConsent && session.state == .failed && store.tab != .info }

    var body: some View {
        VStack(spacing: 0) {
            HeaderRow(session: session)
            if let line = OtherAgentsNote.sessionLine(session.otherAgents) {
                // Nothing is blocked: a quiet line, for as long as the agent is here.
                Text(verbatim: line).font(.caption).foregroundStyle(.secondary).lineLimit(2)
                    .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.bottom, 4)
                    .accessibilityLabel(line)
            }
            // Its text is read in full before the page below gets its share of a small window.
            if !showsConsent { BannerRow(session: session).layoutPriority(1) }
            TabRow(session: session)
            Divider()
            Group {
                if showsConsent { ProjectConsentPane(session: session) } else {
                switch store.tab {
                case .terminal: DirectTerminalPane(session: session)
                case .brief: BriefTab(session: session)
                case .plan: PlanTab(session: session)
                case .diff: DiffTab(session: session)
                case .approvals: ApprovalsTab(session: session)
                case .rules: RulesTab(session: session)
                case .info: InfoTab(session: session)
                }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .navigationTitle(session.name)
    }
}

private struct HeaderRow: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var showGraduate = false
    @State private var showFinish = false
    @State private var confirmDiscard = false
    @State private var width: CGFloat = 1000

    var body: some View {
        HStack(spacing: 8) {
            Text(store.key(for: session)).font(.system(.callout, design: .monospaced).weight(.semibold)).foregroundStyle(.secondary)
            Text(store.title(for: session)).font(.headline).lineLimit(1).truncationMode(.tail)
            if width > 860 {
                Badge(text: session.agent.label, systemImage: "sparkle")
                Badge(text: session.host, systemImage: session.host == localHostName ? "laptopcomputer" : "server.rack")
                Badge(text: session.policy, systemImage: "shield")
            }
            StateChip(session: session).fixedSize()
            Spacer(minLength: 8)
            ForEach(ExternalLinks.links(for: session, items: store.inbox, jiraBaseUrl: store.settings.jiraBaseUrl), id: \.url) { link in
                Link(destination: link.url) { Label(link.label, systemImage: "arrow.up.right.square") }.font(.callout)
            }
            let folder = WorkspaceOpener.action(for: session)
            Button(folder.label, systemImage: folder.target == .vscode ? "chevron.left.forwardslash.chevron.right" : "folder") {
                WorkspaceOpener.open(folder, session: session)
            }
            .disabled(!folder.isEnabled).help(folder.disabledReason ?? "Open this agent's folder")
            if session.workspaceKind == .scratch {
                Button("Graduate to repo…") { showGraduate = true }
                    .help("Moves the scratch folder to a new repository")
                Button("Finish & discard", role: .destructive) { confirmDiscard = true }
            } else if session.state != .done {
                Button("Finish…") { showFinish = true }
            }
            if store.canRemove(session) {
                Button("Remove from list", systemImage: "minus.circle") { store.requestRemoval(of: [session.id]) }
                    .help("Takes this agent off the list. Its files are not deleted.")
            }
        }
        .controlSize(.small)
        .padding(.horizontal, 12).padding(.vertical, 6)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .sheet(isPresented: $showGraduate) { GraduateSheet(session: session) }
        .sheet(isPresented: $showFinish) { FinishSheet(session: session) }
        .confirmation(isPresented: $confirmDiscard, title: "Discard \"\(session.name)\"?", message: "The agent ends and its scratch folder is deleted. This cannot be undone.") {
            let id = session.id
            return [ConfirmationButton(title: "Finish & discard", role: .destructive) { Task { _ = await store.discard(id) } },
                    ConfirmationButton(title: "Cancel", role: .cancel) {}]
        }
    }
}

/// At most one row, and only when something needs attention.
private struct BannerRow: View {
    @Environment(AppStore.self) private var store
    @AppStorage("settings.pane") private var settingsPane = "General"
    @Environment(AppModel.self) private var model
    let session: Session
    private var pane: DirectPaneState? { store.tab == .terminal ? .of(session, in: store, model: model) : nil }

    var body: some View {
        if let approval = store.pendingApprovals(for: session.id).first {
            let more = store.pendingApprovals(for: session.id).count - 1
            let choices = ApprovalChoices(approval)
            VStack(spacing: 0) {
            row(tint: Brand.signalOrange, icon: "hand.raised.fill") {
                Text("Approval needed").fontWeight(.semibold)
                Text("\(approval.capability.label): \(approval.detail)").lineLimit(1).truncationMode(.middle).foregroundStyle(.secondary)
                if !approval.also.isEmpty { Text("+ \(approval.also.count) more gated \(approval.also.count == 1 ? "part" : "parts")").foregroundStyle(Brand.orangeText) }
                if more > 0 { Text("+\(more) more").foregroundStyle(.secondary) }
            } actions: {
                if choices.folder == nil {
                    Button(choices.onceTitle) { Task { await store.decide(approvalId: approval.id, choice: choices.onceChoice) } }.buttonStyle(SignalButtonStyle(compact: true))
                    if let title = choices.sessionTitle { Button(title) { Task { await store.decide(approvalId: approval.id, choice: choices.sessionChoice) } } }
                    Button("Deny") { Task { await store.decide(approvalId: approval.id, decision: .deny) } }
                }
                Button("Details") { store.tab = .approvals }
            }
            if let warning = approval.warning {
                ApprovalWarning(text: warning).padding(.horizontal, 12).padding(.vertical, 4)
            }
            if let title = choices.folderTitle, let choice = choices.folderChoice {
                // The folder's name can be long, so its buttons get a row of their own under what they open.
                VStack(alignment: .leading, spacing: 6) {
                    ApprovalFolderNote(choices: choices, compact: true)
                    HStack(spacing: 8) {
                        Spacer(minLength: 0)
                        Button(title) { Task { await store.decide(approvalId: approval.id, choice: choice) } }.buttonStyle(SignalButtonStyle(compact: true)).lineLimit(1)
                            .accessibilityLabel(choices.folderAccessibilityLabel ?? title)
                        if choices.allowsOnce { Button(choices.onceTitle) { Task { await store.decide(approvalId: approval.id, choice: choices.onceChoice) } } }
                        Button("Deny") { Task { await store.decide(approvalId: approval.id, decision: .deny) } }
                    }.controlSize(.small)
                }
                .font(.callout)
                .padding(.horizontal, 12).padding(.vertical, 6)
                .background(Rectangle().fill(Brand.signalOrange.opacity(0.08)))
            }
            }
        } else if session.state == .waitingOnMe, session.waitingReason == .planReady {
            row(tint: .blue, icon: "list.bullet.clipboard") {
                Text("Plan ready").fontWeight(.semibold)
                Text("Review it, then approve or ask for changes.").foregroundStyle(.secondary)
            } actions: {
                Button("Approve plan") { Task { await store.approvePlan(session.id) } }.buttonStyle(SignalButtonStyle(compact: true))
                Button("View plan") { store.tab = .plan }
            }
        } else if session.planNeedsApproval, session.state != .preparing, session.state != .failed, session.state != .waitingOnMe {
            row(tint: .blue, icon: "lock.fill") {
                Text("Plan not approved").fontWeight(.semibold)
                Text("The agent can only read until you approve the plan.").foregroundStyle(.secondary)
            } actions: {
                Button("Approve plan") { Task { await store.approvePlan(session.id) } }.buttonStyle(SignalButtonStyle(compact: true))
                Button("View plan") { store.tab = .plan }
            }
        } else if session.waitingReason == .interrupted, !DirectPaneState.bannerOffersContinue(session, pane: pane) {
            // The terminal tab says it itself, with the same button.
            EmptyView()
        } else if session.state == .waitingOnMe {
            row(tint: Brand.signalOrange, icon: "questionmark.bubble.fill") {
                Text(session.waitingReason?.label ?? "Waiting on me").fontWeight(.semibold)
                Text(session.waitingReason == .credentialsUnavailable ? "Sign in again (for example aws sso login), then continue in the terminal."
                     : session.waitingReason == .terminal ? DirectWording.answerInTerminal(session.agent.label)
                     : session.waitingReason == .interrupted ? DirectWording.interrupted : "Answer in the terminal.")
                    .foregroundStyle(.secondary).lineLimit(2).fixedSize(horizontal: false, vertical: true)
            } actions: {
                if DirectPaneState.bannerOffersContinue(session, pane: pane) {
                    Button(DirectWording.continueLabel) { Task { await store.continueSession(session.id) } }.buttonStyle(SignalButtonStyle(compact: true))
                }
                if store.tab != .terminal { Button("Open terminal") { store.tab = .terminal } }
            }
        } else if session.state == .failed {
            // The reason can be long; it gets its own wrapped block instead of a single-line row.
            HStack(alignment: .top, spacing: 8) {
                Image(systemName: "xmark.octagon.fill").foregroundStyle(.red)
                VStack(alignment: .leading, spacing: 2) {
                    Text("Agent failed").fontWeight(.semibold)
                    let reason = Text(session.failureReason ?? "Look at the terminal for the cause, then retry.").foregroundStyle(.secondary)
                        .textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
                    ViewThatFits(in: .vertical) { reason; ScrollView { reason } }.frame(maxHeight: 160)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .layoutPriority(1)
                if session.failedForMissingProgram {
                    Button("Open Settings") { settingsPane = "Agents"; store.route = .settings }.fixedSize()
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

private struct TabRow: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var showLink = false
    @State private var width: CGFloat = 1200

    var body: some View {
        @Bindable var store = store
        HStack(spacing: 12) {
            Picker("Tab", selection: $store.tab) {
                ForEach(AgentTab.allCases) { tab in
                    if tab == .approvals, case let n = store.pendingApprovals(for: session.id).count, n > 0 {
                        Text("Approvals (\(n))").tag(tab)
                    } else { Text(tab.title).tag(tab) }
                }
            }
            .pickerStyle(.segmented).labelsHidden().frame(maxWidth: 730)

            Spacer(minLength: 0)

            if width < 1000 { EmptyView() } else if let branch = session.branch {
                Label(branch, systemImage: "arrow.triangle.branch").font(.system(.caption, design: .monospaced)).lineLimit(1).truncationMode(.middle)
                    .foregroundStyle(.secondary).help("Branch" + (session.baseBranch.map { " (base \($0))" } ?? ""))
            } else if session.workspaceKind == .scratch {
                Label("Scratch folder", systemImage: "folder").font(.caption).foregroundStyle(.secondary)
            } else if session.workspaceKind == .folder {
                Label(session.path, systemImage: "folder").font(.caption).lineLimit(1).truncationMode(.head).foregroundStyle(.secondary)
            }
            if width < 1000 { EmptyView() } else if let item = store.sourceItem(session.sourceItemId) {
                if let url = ExternalLinks.safeURL(item.url, source: item.source, jiraBaseUrl: store.settings.jiraBaseUrl) {
                    Link(destination: url) { Label(item.externalId, systemImage: item.source.symbol) }.font(.caption)
                }
            } else {
                HStack(spacing: 4) {
                    Text("Manual").font(.caption).foregroundStyle(.secondary)
                    Button("Link to ticket…") { showLink = true }.buttonStyle(.link).font(.caption)
                }
            }
        }
        .padding(.horizontal, 12).padding(.vertical, 5)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { width = $0 }
        .sheet(isPresented: $showLink) { LinkTicketSheet(session: session) }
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
                        Text(item.externalId).font(.system(.callout, design: .monospaced))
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

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text("Finish \"\(session.name)\"").font(.headline)
            if finished {
                Label("Finished.", systemImage: "checkmark.circle.fill").foregroundStyle(.green)
                ForEach(warnings, id: \.self) { Label($0, systemImage: "exclamationmark.triangle").font(.callout) }
                HStack { Spacer(); Button("Close") { dismiss() }.buttonStyle(SignalButtonStyle()).keyboardShortcut(.defaultAction) }
            } else {
                let notYet = OtherComputers.notYet(session.host)
                Toggle("Open a draft pull request", isOn: Binding(get: { steps.possible(on: session.host).openDraftPr }, set: { steps.openDraftPr = $0 }))
                    .disabled(notYet != nil)
                if let notYet { Text(verbatim: notYet).font(.caption).foregroundStyle(.secondary) }
                Toggle("Comment on the source ticket with a summary", isOn: $steps.commentBack)
                    .disabled(session.sourceItemId == nil)
                if session.sourceItemId == nil { Text("Link a ticket first to enable comment-back.").font(.caption).foregroundStyle(.secondary) }
                Toggle("Remove the worktree", isOn: $steps.removeWorktree)
                Toggle("Export plan, decisions and summary to Obsidian", isOn: $steps.exportToObsidian)
                HStack {
                    Spacer()
                    Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                    Button {
                        Task {
                            working = true
                            if let result = await store.finish(session.id, steps: steps.possible(on: session.host)) {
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
            if session.sourceItemId == nil { steps.commentBack = false }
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
                 ? "Moves the scratch folder to a new repo on \(session.host), keeps the history and makes an import commit. The destination is a path on \(session.host); ~ is fine. Adding a remote or pushing are separate steps under your policy."
                 : "Moves the scratch folder to a new local repo, keeps the history and makes an import commit. Adding a remote or pushing are separate steps under your policy.")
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
