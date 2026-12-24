import SwiftUI
import SwitchyardKit

// The Environment panel: what the agent works as, and the tools and variables it gets next to the owner's terminal.

struct EnvironmentTab: View {
    @Environment(AppStore.self) private var store
    let session: Session
    /// A window that cannot be seen keeps its views: they do not go on reading.
    @State private var windowVisible = false

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 18) {
                if store.accounts.supported { AccountCard(session: session) }
                if store.toolbox.supported { tools }
            }
            .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        }
        .background(WindowVisibility { windowVisible = $0 })
        .task(id: "\(windowVisible) \(session.id) \(store.connection == .connected) \(store.toolbox.supported)") {
            if windowVisible { await store.toolbox.load(session.id) }
        }
        // A switched context is seen while the panel is open.
        .task(id: "\(windowVisible) \(session.id) \(store.connection == .connected) \(store.accounts.supported)") {
            guard windowVisible else { return }
            while !Task.isCancelled {
                await store.accounts.read(session.id)
                try? await Task.sleep(for: .seconds(60))
            }
        }
    }

    @ViewBuilder private var tools: some View {
        let model = store.toolbox, id = session.id
        let box = model.of(id)
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Tools").font(.headline)
                if model.isReading(id) { ProgressView().controlSize(.small); Text("Asking…").font(.caption).foregroundStyle(.secondary) }
                Spacer()
                Button("Look again") { Task { await model.load(id, refresh: true) } }.controlSize(.small).disabled(model.isReading(id))
            }
            if let error = model.errors[id] { Text(verbatim: CopyText.visible(error)).font(.callout).foregroundStyle(ItemTone.bad.ink) }
            if box?.state == .notKnown { Text("Tools and versions are not known.").foregroundStyle(.secondary) }
            if let at = box?.readAt { Text("Asked \(at.formatted(date: .omitted, time: .shortened))").font(.caption).foregroundStyle(.secondary) }
            ForEach(box?.shownTools ?? []) { ToolLine(row: $0) }
        }
        if let box, !box.path.agent.isEmpty || !box.path.terminal.isEmpty { paths(box) }
        if let box, !box.variables.isEmpty { variables(box) }
        ForEach(box?.notes ?? [], id: \.self) { Text(verbatim: CopyText.visible($0)).font(.caption).foregroundStyle(.secondary) }
    }

    @ViewBuilder private func paths(_ box: Toolbox) -> some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("PATH").font(.headline)
            entries("The agent", box.path.agent, only: Set(box.path.onlyAgent), mark: "only the agent")
            entries("Your terminal", box.path.terminal, only: Set(box.path.onlyTerminal), mark: "only your terminal")
            if box.pathDiffers {
                Button("Use my terminal's PATH from now") {
                    Task { await store.toolbox.useTerminalPath(session.id, host: session.host == localHostName ? nil : session.host) }
                }
                .controlSize(.small).disabled(store.toolbox.isRefreshingPath(session.id))
                Text("For agents started from now on. A running agent keeps what it has.").font(.caption).foregroundStyle(.secondary)
            }
            if let note = store.toolbox.notes[session.id] { Text(verbatim: CopyText.visible(note)).font(.caption) }
        }
    }

    private func entries(_ title: String, _ entries: [String], only: Set<String>, mark: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
            if entries.isEmpty { Text("not known").font(.caption).foregroundStyle(.secondary) }
            ForEach(Array(entries.enumerated()), id: \.offset) { _, entry in
                HStack(spacing: 6) {
                    Text(verbatim: CopyText.visible(entry)).font(.system(size: 11, design: .monospaced)).textSelection(.enabled).lineLimit(1).truncationMode(.middle)
                    if only.contains(entry) { Text(mark).font(.caption2.weight(.semibold)).foregroundStyle(ItemTone.attention.ink).fixedSize() }
                }
            }
        }
    }

    private func variables(_ box: Toolbox) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("Variables").font(.headline)
            Text("Names only. Switchyard shows no value.").font(.caption).foregroundStyle(.secondary)
            ForEach(box.variables) { variable in
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(verbatim: CopyText.visible(variable.name)).font(.system(size: 11.5, design: .monospaced)).textSelection(.enabled)
                    Spacer(minLength: 8)
                    Text(verbatim: variable.words).font(.caption)
                        .foregroundStyle(variable.differs || variable.onlyAgent ? ItemTone.attention.ink : Color.secondary)
                        .multilineTextAlignment(.trailing)
                }
            }
        }
    }
}

private struct ToolLine: View {
    let row: ToolRow

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Text(verbatim: CopyText.visible(row.name)).font(.callout.weight(.semibold))
                Spacer(minLength: 8)
                if let verdict = row.verdict { Text(verdict).font(.caption.weight(.semibold)).foregroundStyle(ItemTone.attention.ink) }
            }
            line("agent", row.agent)
            // The same on both sides is said once.
            if row.terminal != row.agent { line("terminal", row.terminal) }
        }
        .padding(.vertical, 3)
        Divider()
    }

    private func line(_ side: String, _ found: FoundTool?) -> some View {
        HStack(alignment: .firstTextBaseline, spacing: 6) {
            Text(side).font(.caption).foregroundStyle(.secondary).frame(width: 56, alignment: .leading)
            if let found {
                VStack(alignment: .leading, spacing: 0) {
                    Text(verbatim: found.versionWords).font(.caption)
                    Text(verbatim: CopyText.visible(found.path)).font(.system(size: 10.5, design: .monospaced)).foregroundStyle(.secondary)
                        .textSelection(.enabled).lineLimit(1).truncationMode(.middle)
                }
            } else {
                Text("not found").font(.caption).foregroundStyle(.secondary)
            }
        }
    }
}

private struct AccountCard: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let model = store.accounts
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Works as").font(.headline)
                Spacer()
                if let aws = model.account(of: session)?.aws {
                    Button(model.isAsking(session.id) ? "Asking AWS…" : aws.state == "not_asked" ? "Ask AWS" : "Look again") { Task { await model.read(session.id, askAws: true) } }
                        .controlSize(.small).disabled(model.isAsking(session.id))
                        .help("Asks AWS once which account this agent has")
                }
            }
            if let account = model.account(of: session) {
                let parts = account.parts(store.settings.accountMarks ?? [])
                if !parts.isEmpty { AccountLine(parts: parts) }
                Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 4) {
                    if let aws = account.aws {
                        row("AWS account", aws.account ?? "not known")
                        if let asked = aws.askedWords(now: Date()) { row("AWS answered", asked) }
                        if let v = aws.principal { row("AWS role or user", v) }
                        row("AWS region", aws.region ?? "not known")
                        if let v = aws.profile { row("AWS profile", v) }
                        if let v = aws.source { row("AWS from", v) }
                    }
                    if let kube = account.kube {
                        row("Kubernetes context", kube.context)
                        if let v = kube.cluster { row("Cluster", v) }
                        if let v = kube.namespace { row("Namespace", v) }
                    }
                    if let github = account.github {
                        row("GitHub", "\(github.login) on \(github.host)")
                        if let v = github.source { row("GitHub token from", v) }
                    }
                    if let git = account.git { row("Git", "\(git.name ?? "name not known") <\(git.email ?? "email not known")>") }
                    if let v = account.dockerContext { row("Docker context", v) }
                    row("Computer", account.computer)
                }
                if let hint = account.aws?.hint { Text(verbatim: hint).font(.caption).foregroundStyle(ItemTone.attention.ink).textSelection(.enabled) }
                ForEach(account.notes ?? [], id: \.self) { Text(verbatim: CopyText.visible($0)).font(.caption).foregroundStyle(.secondary) }
                if !(account.notes ?? []).contains(where: { $0.hasPrefix("This is what the agent starts with") }) {
                    Text("This is what the agent starts with. A command may choose another profile or context.").font(.caption).foregroundStyle(.secondary)
                }
            } else {
                Text("Not known yet.").foregroundStyle(.secondary)
            }
            if let error = model.errors[session.id] { Text(verbatim: CopyText.visible(error)).font(.caption).foregroundStyle(ItemTone.bad.ink) }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private func row(_ name: String, _ value: String) -> some View {
        GridRow {
            Text(name).font(.caption).foregroundStyle(.secondary)
            Text(verbatim: CopyText.visible(value)).font(.callout).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading)
        }
    }
}
