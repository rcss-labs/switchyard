import SwiftUI
import SwitchyardKit

private struct TabScroll<Content: View>: View {
    @ViewBuilder let content: Content
    var body: some View {
        ScrollView { content.padding(16).frame(maxWidth: 860, alignment: .leading).frame(maxWidth: .infinity) }
    }
}

// MARK: Brief

struct BriefTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let client = store.client
        let id = session.id
        Remote(id: "brief-\(id)-\(session.sourceItemId ?? "")", load: { try await client.brief(id) }) { markdown in
            TabScroll {
                VStack(alignment: .leading, spacing: 12) {
                    if let item = store.sourceItem(session.sourceItemId) {
                        HStack {
                            Image(systemName: item.source.symbol)
                            Text("\(item.source.label) \(item.externalId)").font(.headline)
                            Badge(text: item.status)
                            Spacer()
                            if let url = ExternalLinks.safeURL(item.url, source: item.source, jiraBaseUrl: store.settings.jiraBaseUrl) { Link("Open source", destination: url) }
                        }
                        if !item.changes.isEmpty {
                            Label("Changed: " + item.changes.joined(separator: "; "), systemImage: "arrow.triangle.2.circlepath").font(.callout).foregroundStyle(Brand.orangeText)
                        }
                        Divider()
                    }
                    if let markdown, !markdown.isEmpty {
                        MarkdownView(text: markdown)
                    } else if session.sourceItemId == nil {
                        EmptyState(title: "Manual agent", symbol: "square.and.pencil", message: "This agent has no ticket, pull request or thread behind it, so there is no brief. Use Link to ticket… to attach one.")
                    } else {
                        EmptyState(title: "No brief yet", symbol: "doc.text", message: "The brief is written while the workspace is prepared.")
                    }
                }
            }
        }
    }
}

// MARK: Plan

struct PlanTab: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var changeNote = ""
    @State private var asking = false

    var body: some View {
        let client = store.client
        let id = session.id
        let reviewing = session.state == .waitingOnMe && session.waitingReason == .planReady
        // The plan gate stays closed in every state until the plan is approved (for example after an
        // approval answered during planning), so Approve must not depend on the waiting reason.
        let gatedElsewhere = session.planNeedsApproval && !reviewing && session.state != .preparing
        VStack(spacing: 0) {
            Remote(id: "plan-\(id)-\(session.state.rawValue)-\(session.waitingReason?.rawValue ?? "")", load: { try await client.plan(id) }) { markdown in
                if let markdown, !markdown.isEmpty {
                    TabScroll { MarkdownView(text: markdown) }
                } else {
                    EmptyState(title: session.state == .preparing || session.state == .planning ? "Plan in progress" : "No plan",
                               symbol: "list.bullet.clipboard",
                               message: session.state == .preparing || session.state == .planning
                                   ? "The agent is working on a plan. It will appear here and notify you when it is ready."
                                   : "This agent did not start with a plan.")
                }
            }
            if gatedElsewhere {
                Divider()
                HStack {
                    Label("This agent can only read until you approve the plan.", systemImage: "lock.fill").font(.callout).foregroundStyle(.secondary)
                    Spacer()
                    Button("Approve plan") { Task { await store.approvePlan(id) } }.buttonStyle(SignalButtonStyle())
                }
                .padding(12)
            }
            if reviewing {
                Divider()
                VStack(alignment: .leading, spacing: 8) {
                    if asking {
                        TextField("What should change?", text: $changeNote, axis: .vertical).lineLimit(2...5).textFieldStyle(.roundedBorder)
                    }
                    HStack {
                        Spacer()
                        if asking {
                            Button("Cancel") { asking = false; changeNote = "" }
                            Button("Send request") {
                                Task { await store.requestPlanChanges(id, note: changeNote); asking = false; changeNote = "" }
                            }.disabled(changeNote.trimmingCharacters(in: .whitespaces).isEmpty)
                        } else {
                            Button("Request changes…") { asking = true }
                            Button("Approve plan") { Task { await store.approvePlan(id) } }.buttonStyle(SignalButtonStyle())
                        }
                    }
                }
                .padding(12)
            }
        }
    }
}

// MARK: Diff

struct DiffTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let client = store.client
        let id = session.id
        Remote(id: "diff-\(id)-\(session.state.rawValue)", load: { try await client.diff(id) }) { result in
            if result.patch.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                EmptyState(title: "No changes", symbol: "plusminus.circle", message: "The workspace matches \(result.base).")
            } else {
                DiffView(base: result.base, patch: result.patch)
            }
        }
    }
}

struct DiffView: View {
    let base: String
    let patch: String

    private struct Line: Identifiable { let id: Int; let text: String; let kind: Kind }
    private enum Kind { case file, hunk, add, remove, context, meta }

    private var lines: [Line] {
        patch.components(separatedBy: "\n").enumerated().map { i, t in
            let kind: Kind
            if t.hasPrefix("diff --git") { kind = .file }
            else if t.hasPrefix("@@") { kind = .hunk }
            else if t.hasPrefix("+++") || t.hasPrefix("---") || t.hasPrefix("index ") || t.hasPrefix("new file") || t.hasPrefix("deleted file") { kind = .meta }
            else if t.hasPrefix("+") { kind = .add }
            else if t.hasPrefix("-") { kind = .remove }
            else { kind = .context }
            return Line(id: i, text: t, kind: kind)
        }
    }

    var body: some View {
        let all = lines
        let files = all.filter { $0.kind == .file }.count
        let added = all.filter { $0.kind == .add }.count
        let removed = all.filter { $0.kind == .remove }.count
        VStack(spacing: 0) {
            HStack(spacing: 10) {
                Text("\(files) file\(files == 1 ? "" : "s") changed vs \(DiffBase.display(base))").font(.callout)
                Text("+\(added)").foregroundStyle(.green).monospacedDigit()
                Text("-\(removed)").foregroundStyle(.red).monospacedDigit()
                Spacer()
            }
            .padding(.horizontal, 12).padding(.vertical, 6)
            Divider()
            ScrollView(.vertical) {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(all) { line in
                        Text(line.text.isEmpty ? " " : line.text)
                            .font(.system(size: 12, design: .monospaced).weight(line.kind == .file ? .bold : .regular))
                            .foregroundStyle(color(line.kind))
                            .padding(.horizontal, 12).padding(.vertical, line.kind == .file ? 4 : 0)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .background(background(line.kind))
                            .textSelection(.enabled)
                    }
                }
            }
        }
    }

    private func color(_ k: Kind) -> Color {
        switch k { case .add: return .green; case .remove: return .red; case .hunk: return .blue; case .meta: return .secondary; default: return .primary }
    }
    private func background(_ k: Kind) -> Color {
        switch k { case .add: return .green.opacity(0.08); case .remove: return .red.opacity(0.08); case .file: return Color.secondary.opacity(0.14); default: return .clear }
    }
}

// MARK: Approvals

struct ApprovalsTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let mine = store.approvals.filter { $0.sessionId == session.id }
        let pending = mine.filter(\.isPending)
        let past = mine.filter { !$0.isPending }.sorted { ($0.decidedAt ?? $0.requestedAt) > ($1.decidedAt ?? $1.requestedAt) }
        if mine.isEmpty {
            EmptyState(title: "No approval requests", symbol: "checkmark.shield",
                       message: "When this agent hits an action that your policy asks about, it shows up here and in the menu bar.")
        } else {
            TabScroll {
                VStack(alignment: .leading, spacing: 14) {
                    if !pending.isEmpty {
                        Text("Pending").font(.headline)
                        ForEach(pending) { PendingApprovalCard(approval: $0) }
                    }
                    if !past.isEmpty {
                        Text("History").font(.headline).padding(.top, 4)
                        ForEach(past) { a in
                            HStack(alignment: .firstTextBaseline) {
                                Image(systemName: a.decision == .deny ? "xmark.circle.fill" : "checkmark.circle.fill")
                                    .foregroundStyle(a.decision == .deny ? .red : .green)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(a.capability.label).fontWeight(.medium)
                                    Text(a.detail).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).textSelection(.enabled)
                                    if let note = a.note, !note.isEmpty { Text("Note: \(note)").font(.caption).foregroundStyle(.secondary) }
                                }
                                Spacer()
                                VStack(alignment: .trailing, spacing: 2) {
                                    Text(a.decision?.label ?? "").font(.callout)
                                    Text("\(a.answeredFrom == .app ? "in the app" : "in the terminal"), \((a.decidedAt ?? a.requestedAt).relative)")
                                        .font(.caption).foregroundStyle(.secondary)
                                }
                            }
                            Divider()
                        }
                    }
                }
            }
        }
    }
}

struct PendingApprovalCard: View {
    @Environment(AppStore.self) private var store
    let approval: Approval
    @State private var note = ""

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Image(systemName: "hand.raised.fill").foregroundStyle(Brand.orangeText)
                Text(approval.capability.label).font(.headline)
                Spacer()
                Text(approval.requestedAt.relative).font(.caption).foregroundStyle(.secondary)
            }
            Text(approval.detail).font(.system(.callout, design: .monospaced)).textSelection(.enabled)
                .padding(8).frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary))
            if let warning = approval.warning { ApprovalWarning(text: warning) }
            ApprovalFolderNote(choices: choices)
            if !approval.also.isEmpty {
                VStack(alignment: .leading, spacing: 4) {
                    Text("Allow also covers \(approval.also.count == 1 ? "this other part" : "these other parts") of the same command")
                        .font(.caption.weight(.semibold)).foregroundStyle(Brand.orangeText)
                    ForEach(Array(approval.also.enumerated()), id: \.offset) { _, part in
                        HStack(alignment: .firstTextBaseline, spacing: 6) {
                            Badge(text: part.capability.label)
                            if !part.detail.isEmpty { Text(part.detail).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).textSelection(.enabled) }
                        }
                    }
                }
            }
            TextField("Optional note sent back to the agent when denying", text: $note).textFieldStyle(.roundedBorder)
            HStack {
                if let title = choices.folderTitle, let choice = choices.folderChoice {
                    Button(title) { decide(choice) }.buttonStyle(SignalButtonStyle()).lineLimit(1)
                        .accessibilityLabel(choices.folderAccessibilityLabel ?? title)
                    if choices.allowsOnce { Button(choices.onceTitle) { decide(choices.onceChoice) } }
                } else {
                    Button(choices.onceTitle) { decide(choices.onceChoice) }.buttonStyle(SignalButtonStyle())
                    if let title = choices.sessionTitle { Button(title) { decide(choices.sessionChoice) } }
                }
                if choices.allowsAlways { Button("Always…") { decide(.always) }.help("Adds an allow rule to the policy profile. Needs Touch ID.") }
                Spacer()
                Button("Deny", role: .destructive) { decide(.deny) }
            }
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: 8).fill(Brand.signalOrange.opacity(0.1)))
        .overlay(RoundedRectangle(cornerRadius: 8).stroke(Brand.signalOrange.opacity(0.5)))
    }

    private var choices: ApprovalChoices { ApprovalChoices(approval) }

    private func decide(_ d: ApprovalDecision) {
        Task { await store.decide(approvalId: approval.id, decision: d, note: d == .deny && !note.isEmpty ? note : nil) }
    }
    private func decide(_ choice: ApprovalChoices.Choice) {
        Task { await store.decide(approvalId: approval.id, choice: choice) }
    }
}

// MARK: Rules

struct RulesTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let client = store.client
        let id = session.id
        Remote(id: "rules-\(id)", load: { try await client.rules(id) }) { files in
            if files.isEmpty {
                EmptyState(title: "No rule files", symbol: "doc.plaintext", message: "No CLAUDE.md or AGENTS.md was found from the global layer down to this folder.")
            } else {
                TabScroll {
                    VStack(alignment: .leading, spacing: 18) {
                        Text("Global, then repo, then folder. \(session.agent.label) reads \(session.agent == .claude ? "CLAUDE.md" : "AGENTS.md"); the other tool's file is alongside so drift is easy to see.")
                            .font(.callout).foregroundStyle(.secondary)
                        ForEach(RuleScope.allCases, id: \.self) { scope in
                            let inScope = files.filter { $0.scope == scope }
                            if !inScope.isEmpty {
                                Text(scope.rawValue.capitalized).font(.title3.bold())
                                HStack(alignment: .top, spacing: 12) {
                                    column(inScope.filter { $0.agent == session.agent }, title: session.agent.label + " (this agent)")
                                    column(inScope.filter { $0.agent != session.agent }, title: (session.agent == .claude ? AgentKind.codex : .claude).label)
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    private func column(_ files: [RuleFile], title: String) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            if files.isEmpty { Text("No file").font(.callout).foregroundStyle(.tertiary) }
            ForEach(files) { f in
                VStack(alignment: .leading, spacing: 4) {
                    Text(f.path).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).textSelection(.enabled)
                    MarkdownView(text: f.content)
                }
                .padding(10).frame(maxWidth: .infinity, alignment: .leading)
                .background(RoundedRectangle(cornerRadius: 6).fill(.quaternary.opacity(0.6)))
            }
        }
        .frame(maxWidth: .infinity, alignment: .topLeading)
    }
}

// MARK: Info

struct InfoTab: View {
    @Environment(AppStore.self) private var store
    let session: Session
    @State private var overrides = CapabilityMap<RuleMode>()
    @State private var exportedPath: String?

    var body: some View {
        TabScroll {
            VStack(alignment: .leading, spacing: 20) {
                details
                sandboxNotes
                credentialsInUse
                overridesSection
                usageSection
                extensionsSection
                notesSection
            }
        }
        .onAppear { overrides = session.overrides }
        .onChange(of: session.overrides) { _, new in overrides = new }
    }

    @ViewBuilder private var sandboxNotes: some View {
        if !session.knownGaps.isEmpty || !session.outsidePolicy.isEmpty || !session.unreviewableFiles.isEmpty || session.usesLfs {
            VStack(alignment: .leading, spacing: 14) {
                if !session.knownGaps.isEmpty {
                    infoList("What the sandbox does not cover", symbol: "info.circle", items: session.knownGaps)
                }
                if !session.outsidePolicy.isEmpty {
                    Label("Project settings that run outside the policy", systemImage: "exclamationmark.triangle.fill").font(.headline).foregroundStyle(Brand.orangeText)
                    OutsidePolicyList(entries: session.outsidePolicy)
                }
                if !session.unreviewableFiles.isEmpty {
                    infoList("Project files that cannot be shown", symbol: "exclamationmark.triangle.fill", items: session.unreviewableFiles, mono: true, tint: Brand.orangeText)
                }
                if session.usesLfs {
                    Label("This repository uses Git LFS. Large files are placeholder text files in this workspace, so tools that read them will see pointers, not the real content.", systemImage: "doc.badge.ellipsis")
                        .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
            }
        }
    }

    private func infoList(_ title: String, symbol: String, items: [String], mono: Bool = false, tint: Color = .secondary) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Label(title, systemImage: symbol).font(.headline).foregroundStyle(tint)
            ForEach(items, id: \.self) {
                Text($0).font(mono ? .system(.callout, design: .monospaced) : .callout).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true).textSelection(.enabled)
            }
        }
    }

    private var details: some View {
        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
            row("Agent", session.agent.label)
            row("Host", session.host)
            row("Workspace", session.workspaceKind.rawValue.capitalized)
            row("Path", session.path, mono: true)
            if let r = session.repoPath { row("Repo", r, mono: true) }
            if !session.extraFolders.isEmpty { row(session.extraFolders.count == 1 ? "Also allowed" : "Also allowed (\(session.extraFolders.count))", session.extraFolders.joined(separator: "\n"), mono: true) }
            if let b = session.branch { row("Branch", b + (session.baseBranch.map { " (base \($0))" } ?? ""), mono: true) }
            if let g = session.graduatedTo { row("Graduated to", g, mono: true) }
            row("Policy", session.policy)
            // Only for a Core that knows remote control; Codex has none for a single agent.
            if session.agent == .claude, session.remoteControl || store.settings.remoteControl != nil {
                row("Remote control", session.remoteControl ? "On: follow and steer it from claude.ai or the Claude app" : "Off")
            }
            row("Source", store.sourceItem(session.sourceItemId).map { "\($0.source.label) \($0.externalId)" } ?? "Manual")
            row("Started", session.createdAt.formatted(date: .abbreviated, time: .shortened))
            if let e = session.endedAt { row("Ended", e.formatted(date: .abbreviated, time: .shortened)) }
        }
    }

    private func row(_ k: String, _ v: String, mono: Bool = false) -> some View {
        GridRow {
            Text(k).foregroundStyle(.secondary).gridColumnAlignment(.trailing)
            Text(v).font(mono ? .system(.body, design: .monospaced) : .body).textSelection(.enabled)
        }
    }

    private var credentialsInUse: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Credentials in use").font(.headline)
            let names = store.policy(named: session.policy)?.credentialBindings ?? []
            if names.isEmpty {
                Text("The \(session.policy) policy grants no credentials, so this agent holds none.").font(.callout).foregroundStyle(.secondary)
            }
            ForEach(names, id: \.self) { name in
                if let b = store.credentials.first(where: { $0.name == name }) {
                    HStack {
                        Image(systemName: "key.fill").foregroundStyle(.secondary)
                        Text(b.name).fontWeight(.medium)
                        Text(b.reference).font(.system(.caption, design: .monospaced)).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
                        Spacer()
                        Badge(text: b.visibility == .helperOnly ? "helper only" : "env visible")
                        Badge(text: "\(b.ttlSeconds / 60) min")
                    }
                } else {
                    Label("\(name) (binding missing)", systemImage: "exclamationmark.triangle").foregroundStyle(.red)
                }
            }
        }
    }

    private var overridesSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Overrides").font(.headline)
                Spacer()
                Button("Reset") { overrides = .init() }.disabled(overrides.isEmpty)
                Button("Save") { Task { await store.setOverrides(session.id, overrides) } }.disabled(overrides == session.overrides)
            }
            Text("An agent can loosen only what the \(session.policy) policy marks as approvable.").font(.caption).foregroundStyle(.secondary)
            if let profile = store.policy(named: session.policy) {
                Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 4) {
                    ForEach(profile.rules.capabilitiesToShow, id: \.self) { cap in
                        if let rule = profile.rules[cap] {
                            GridRow {
                                Text(cap.label)
                                Text(rule.mode.label).foregroundStyle(.secondary)
                                if rule.approvable && rule.mode != .allow {
                                    Picker("", selection: Binding(get: { overrides[cap] }, set: { overrides[cap] = $0 })) {
                                        Text("Policy default").tag(RuleMode?.none)
                                        if rule.mode == .block { Text("Ask").tag(RuleMode?.some(.ask)) }
                                        Text("Allow").tag(RuleMode?.some(.allow))
                                    }.labelsHidden().frame(width: 150)
                                } else {
                                    Text(rule.mode == .allow ? "Already allowed" : "Not approvable").font(.caption).foregroundStyle(.tertiary)
                                }
                            }
                        }
                    }
                }
            } else {
                Text("Policy \"\(session.policy)\" was not found.").font(.callout).foregroundStyle(.secondary)
            }
        }
    }

    private var extensionsSection: some View {
        let client = store.client
        let id = session.id
        return VStack(alignment: .leading, spacing: 6) {
            Text("Skills and plugins this agent sees").font(.headline)
            if let notYet = OtherComputers.notYet(session.host) {
                Text(verbatim: notYet).font(.callout).foregroundStyle(.secondary)
            } else if store.extensionsSupported == false {
                Text("This version of Core does not report skills and plugins.").font(.callout).foregroundStyle(.secondary)
            } else {
                Remote(id: "agent-ext-\(id)-\(store.extensions.count)", load: { try await client.listExtensions(sessionId: id) }) { list in
                    if list.isEmpty {
                        Text("None. Install some on the Skills & Plugins screen.").font(.callout).foregroundStyle(.secondary)
                    } else {
                        VStack(alignment: .leading, spacing: 4) {
                            ForEach(list) { e in
                                HStack {
                                    Image(systemName: e.kind == .plugin ? "puzzlepiece.extension" : "wand.and.stars").foregroundStyle(.secondary)
                                    Text(e.name).fontWeight(.medium)
                                    Badge(text: e.scope.rawValue)
                                    if !e.runsCode.isEmpty { Badge(text: "runs code", systemImage: "exclamationmark.triangle") }
                                    Spacer()
                                    Text(e.enabled ? "on" : "off").font(.caption).foregroundStyle(.secondary)
                                }
                            }
                            Text("Running agents pick up changes after a restart.").font(.caption).foregroundStyle(.secondary)
                        }
                    }
                }
                .frame(minHeight: 30)
            }
        }
    }

    private var usageSection: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("Tokens and cost").font(.headline)
            Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 4) {
                row("Input", formatTokens(session.usage.inputTokens))
                row("Output", formatTokens(session.usage.outputTokens))
                row("Cache read", formatTokens(session.usage.cacheReadTokens))
                row("Cache write", formatTokens(session.usage.cacheWriteTokens))
                row("Estimated cost", formatCost(session.usage.estimatedCostUsd))
            }
            Text(store.usageToday.unpricedModels.isEmpty ? "Visibility only." : "Visibility only. Cost unknown for \(store.usageToday.unpricedModels.joined(separator: ", ")); those models count as zero.").font(.caption).foregroundStyle(.secondary)
        }
    }

    private var notesSection: some View {
        let client = store.client
        let id = session.id
        return VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("Notes").font(.headline)
                Spacer()
                Button("Export to Obsidian") {
                    Task { if let path = await store.run({ try await client.exportNotes(sessionId: id) }) { exportedPath = path; store.showToast("Exported to \(path)", isError: false) } }
                }
            }
            Remote(id: "notes-\(id)-\(exportedPath ?? "")", load: { try await client.listNotes(sessionId: id) }) { notes in
                if notes.isEmpty {
                    Text("No plan, decision or summary notes yet.").font(.callout).foregroundStyle(.secondary)
                } else {
                    VStack(alignment: .leading, spacing: 8) {
                        ForEach(notes) { n in
                            HStack(alignment: .firstTextBaseline) {
                                Badge(text: n.kind.rawValue)
                                Text(n.body)
                                Spacer()
                                if n.exported { Image(systemName: "checkmark.circle").foregroundStyle(.green).help("Exported") }
                            }
                        }
                    }
                }
            }
            .frame(minHeight: 40)
        }
    }
}
