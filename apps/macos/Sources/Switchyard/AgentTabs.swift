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
                            Text("\(item.source.label) \(item.readableId)").font(.headline)
                            // AWS's own status says nothing to the owner.
                            if item.source != .aws { Badge(text: item.status) }
                            Spacer()
                            if let url = ExternalLinks.safeURL(item.url, source: item.source, jiraBaseUrl: store.settings.jiraBaseUrl, yumdrakeUrl: store.settings.yumdrakeUrl) { Link("Open source", destination: url) }
                        }
                        if !item.changes.isEmpty {
                            Label("Changed: " + item.changes.joined(separator: "; "), systemImage: "arrow.triangle.2.circlepath").font(.callout).foregroundStyle(Brand.orangeText)
                        }
                        Divider()
                    }
                    if let markdown, !markdown.isEmpty {
                        MarkdownView(text: markdown)
                    } else if session.sourceItemId == nil {
                        EmptyState(title: "Manual agent", symbol: "square.and.pencil", message: "This agent has no ticket, pull request or thread behind it, so there is no brief. To attach one, use Link to ticket… in Info.")
                    } else {
                        EmptyState(title: "No brief yet", symbol: "doc.text", message: "The brief is written while the workspace is prepared.")
                    }
                }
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
                        Text(store.agentKinds.rulesIntro(for: session.agent))
                            .font(.callout).foregroundStyle(.secondary)
                        ForEach(RuleScope.allCases, id: \.self) { scope in
                            let inScope = files.filter { $0.scope == scope }
                            if !inScope.isEmpty {
                                Text(scope.rawValue.capitalized).font(.title3.bold())
                                let split = store.agentKinds.rulesColumns(inScope, for: session.agent)
                                HStack(alignment: .top, spacing: 12) {
                                    column(split.own, title: session.agent.label + " (this agent)")
                                    column(split.other, title: split.otherTitle)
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
                    MarkdownView(text: f.content, keepsLineBreaks: false)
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
    @State private var exportedPath: String?
    @State private var showLink = false
    @State private var pullAddress = ""

    var body: some View {
        TabScroll {
            VStack(alignment: .leading, spacing: 20) {
                StepsCard(session: session)
                details
                limitSection
                lfsNote
                pullSection
                usageSection
                extensionsSection
                notesSection
            }
        }
        .sheet(isPresented: $showLink) { LinkTicketSheet(session: session) }
    }

    /// The limit choice of this agent. Until the owner changes it here it follows the Settings default.
    @ViewBuilder private var limitSection: some View {
        if store.engineSwitch.supported {
            let engines = store.engineSwitch
            let current = engines.limitChoice(session)
            let id = session.id
            VStack(alignment: .leading, spacing: 8) {
                HStack(spacing: 8) {
                    Text("At a limit").font(.headline)
                    Text(current.source == .settings ? "From Settings" : "Set for this agent").foregroundStyle(.secondary)
                    if current.source == .agent {
                        Button("Use the default") { Task { _ = await store.run { try await engines.choose(id, nil) } } }.buttonStyle(.link)
                    }
                }
                // Read when asked, not when drawn: a second change is built on the first.
                LimitChoiceView(priority: "Priority", value: Binding(get: { engines.limitChoice(store.session(id) ?? session).value }, set: { newValue in
                    Task { _ = await store.run { try await engines.choose(id, newValue) } }
                }))
            }
        }
    }

    /// A pull request that Core does not know of is named here.
    @ViewBuilder private var pullSection: some View {
        if store.pulls.supported, !store.hasPull(session) {
            VStack(alignment: .leading, spacing: 6) {
                Text("Pull request").font(.headline)
                HStack {
                    TextField("Paste the address of a pull request", text: $pullAddress).textFieldStyle(.roundedBorder)
                        .onSubmit(follow)
                    Button("Follow", action: follow).disabled(pullAddress.trimmingCharacters(in: .whitespaces).isEmpty)
                }
                if let note = store.pulls.notes[session.id] { Text(note).font(.callout).foregroundStyle(.red) }
            }
        }
    }

    private func follow() {
        let id = session.id, address = pullAddress
        Task { if await store.followPull(id, address) { pullAddress = "" } }
    }

    @ViewBuilder private var lfsNote: some View {
        if session.usesLfs {
            Label("This repository uses Git LFS. Large files are placeholder text files in this workspace, so tools that read them will see pointers, not the real content.", systemImage: "doc.badge.ellipsis")
                .font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
        }
    }

    private var details: some View {
        Grid(alignment: .leading, horizontalSpacing: 16, verticalSpacing: 6) {
            // Where the work is and what it is for come first.
            if let b = session.branch { row("Branch", b + (session.baseBranch.map { " (base \($0))" } ?? ""), mono: true) }
            else { row("Folder", session.path, mono: true) }
            sourceRow
            Divider().gridCellUnsizedAxes(.horizontal).padding(.vertical, 2)
            row("Agent", session.agent.label)
            row("Host", session.host)
            row("Workspace", session.workspaceKind.rawValue.capitalized)
            // Not twice: without a branch, the folder above is the path.
            if session.branch != nil { row("Path", session.path, mono: true) }
            if let r = session.repoPath { row("Repo", r, mono: true) }
            if let g = session.graduatedTo { row("Graduated to", g, mono: true) }
            // Only for a Core that knows remote control; Codex has none for a single agent.
            if session.agent == .claude, session.remoteControl || store.settings.remoteControl != nil {
                row("Remote control", session.remoteControl ? "On: follow and steer it from claude.ai or the Claude app" : "Off")
            }
            row("Started", session.createdAt.formatted(date: .abbreviated, time: .shortened))
            if let e = session.endedAt { row("Ended", e.formatted(date: .abbreviated, time: .shortened)) }
        }
    }

    private var sourceRow: some View {
        GridRow {
            Text("Source").foregroundStyle(.secondary).gridColumnAlignment(.trailing)
            if let item = store.sourceItem(session.sourceItemId) {
                if let url = ExternalLinks.safeURL(item.url, source: item.source, jiraBaseUrl: store.settings.jiraBaseUrl, yumdrakeUrl: store.settings.yumdrakeUrl) {
                    Link(destination: url) { Label("\(item.source.label) \(item.readableId)", systemImage: item.source.symbol) }
                } else {
                    Text("\(item.source.label) \(item.readableId)").textSelection(.enabled)
                }
            } else {
                HStack(spacing: 8) {
                    Text("Manual")
                    Button("Link to ticket…") { showLink = true }.buttonStyle(.link)
                }
            }
        }
    }

    private func row(_ k: String, _ v: String, mono: Bool = false) -> some View {
        GridRow {
            Text(k).foregroundStyle(.secondary).gridColumnAlignment(.trailing)
            Text(v).font(mono ? .system(.body, design: .monospaced) : .body).textSelection(.enabled)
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
