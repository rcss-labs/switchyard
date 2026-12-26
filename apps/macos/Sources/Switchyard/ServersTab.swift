import SwiftUI
import SwitchyardKit

// The Servers panel (docs/api.md, "Servers"): the machines this agent reaches by a name.

struct ServersTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let model = store.servers, id = session.id
        let finished = session.state == .done
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 10) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    // A finished agent reaches nothing.
                    if !finished {
                        Text(verbatim: "This agent reaches them by name: yard connect NAME").font(.caption).foregroundStyle(.secondary)
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 8)
                    if !finished { Button("Add server") { model.add(to: id) }.controlSize(.small).fixedSize().disabled(model.of(id) == nil) }
                }
                if let error = model.error(of: id) { ProblemLine(text: CopyText.visible(error)) }
                if let view = model.of(id) {
                    if !view.usable, let note = view.note {
                        Text(verbatim: CopyText.visible(note)).font(.callout).foregroundStyle(ItemTone.attention.ink)
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                    if let command = view.updateCommand(for: store.hosts.first { $0.name == session.host }) { CommandLine(command: command) }
                    if view.servers.isEmpty { Text("No server yet.").foregroundStyle(.secondary) }
                    ForEach(view.servers) { server in
                        ServerRow(session: session, server: server, view: view)
                        Divider()
                    }
                }
            }
            .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: "\(id) \(finished) \(store.connection == .connected) \(model.supported)") {
            model.watch(id, true)
            await model.load(id)
        }
        .onDisappear {
            model.watch(id, false)
            model.closeEditor()
            model.questionEnded()
        }
        .sheet(item: Binding(get: { model.editor?.session == id ? model.editor : nil }, set: { if $0 == nil { model.closeEditor() } })) { editor in
            ServerForm(editor: editor, session: session)
        }
        .confirmation(model.question?.session == id ? model.question?.question : nil, onEnded: { model.questionEnded() })
    }
}

/// A command for the owner to run, as text that can be selected.
private struct CommandLine: View {
    let command: String

    var body: some View {
        Text(verbatim: CopyText.visible(command)).font(.system(size: 11.5, design: .monospaced))
            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }
}

private struct ServerRow: View {
    @Environment(AppStore.self) private var store
    let session: Session
    let server: AgentServer
    let view: AgentServers

    var body: some View {
        let model = store.servers
        let finished = session.state == .done
        let actions = server.actions(in: view, finished: finished)
        let busy = model.isBusy(server.id, in: session.id)
        let name = CopyText.visible(server.name)
        VStack(alignment: .leading, spacing: 5) {
            HStack(alignment: .firstTextBaseline, spacing: 8) {
                Text(verbatim: name).fontWeight(.semibold).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                Text(verbatim: server.protocolWord).font(.caption.weight(.semibold)).foregroundStyle(.secondary).fixedSize()
                Spacer(minLength: 0)
            }
            Text(verbatim: server.destination).font(.system(size: 11.5, design: .monospaced)).foregroundStyle(.secondary)
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            if model.isTrying(server.id, in: session.id) {
                HStack(spacing: 6) { ProgressView().controlSize(.small); Text("Trying…").font(.callout).foregroundStyle(.secondary) }
            } else {
                Text(verbatim: server.stateWords).font(.callout).foregroundStyle(ink)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                if let warning = server.warning {
                    Text(verbatim: warning).font(.callout).foregroundStyle(ItemTone.bad.ink)
                        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
            }
            if !finished, let key = server.keyToAccept { offered(key, name: name, busy: busy) }
            if actions.open, let why = server.openBlocked(in: view) {
                Text(verbatim: why).font(.caption).foregroundStyle(ItemTone.attention.ink).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                CommandLine(command: AgentServers.installFreeRDP)
            }
            if let problem = model.problem(of: server.id, in: session.id) { ProblemLine(text: CopyText.visible(problem)) }
            if actions != ServerActions() { buttons(actions, name: name, busy: busy) }
        }
        .padding(.vertical, 2)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private var ink: Color {
        if server.keyChanged { return ItemTone.bad.ink }
        return switch server.state {
        case "needs_you": ItemTone.attention.ink
        case "unreachable": ItemTone.bad.ink
        default: Color.secondary
        }
    }

    /// The key or certificate the server showed, whole, and the button that accepts that one.
    private func offered(_ key: ServerKeyPrint, name: String, busy: Bool) -> some View {
        let what = key.keyType == "x509" ? "certificate" : "key"
        let title = server.keyChanged ? "Accept the new key" : "Accept key"
        return VStack(alignment: .leading, spacing: 5) {
            if server.keyChanged, let old = server.hostKey.accepted {
                keyLines("Accepted before", old)
                keyLines("The server shows now", key)
            } else {
                keyLines(nil, key)
            }
            Text(verbatim: "Compare it with the \(what) on the server, then accept it.").font(.caption).foregroundStyle(.secondary)
                .fixedSize(horizontal: false, vertical: true)
            HStack {
                Spacer(minLength: 0)
                Button(server.keyChanged ? "\(title)…" : title) { Task { await store.servers.acceptShown(server, of: session.id) } }
                    .controlSize(.small).fixedSize()
                    .disabled(busy || !store.servers.isArmed(server.id, fingerprint: key.fingerprint, in: session.id))
                    .accessibilityLabel("\(title), \(name)")
            }
        }
        .padding(8).frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8).fill(.quinary))
        .task(id: key.fingerprint) { await store.servers.holdKey(server.id, fingerprint: key.fingerprint, of: session.id) }
    }

    private func keyLines(_ heading: String?, _ key: ServerKeyPrint) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            if let heading { Text(heading).font(.caption.weight(.semibold)).foregroundStyle(.secondary) }
            Text(verbatim: key.typeWord).font(.caption.weight(.semibold))
            Text(verbatim: CopyText.visible(key.fingerprint)).font(.system(size: 11, design: .monospaced))
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func buttons(_ actions: ServerActions, name: String, busy: Bool) -> some View {
        let model = store.servers, id = session.id
        let program = view.rdpProgram
        return HStack(spacing: 8) {
            Spacer(minLength: 0)
            if actions.open {
                Button("Open") { Task { await model.open(server.id, of: id) } }
                    .disabled(busy || server.openBlocked(in: view) != nil)
                    .help(program.map { $0.takesPassword ? "Opens the desktop with \($0.name)" : "Opens the desktop with \($0.name), which asks for the password itself" } ?? "Opens the desktop")
                    .accessibilityLabel("Open, \(name)")
            }
            if actions.test {
                Button("Try") { Task { await model.tryServer(server.id, of: id) } }.disabled(busy).accessibilityLabel("Try, \(name)")
            }
            if actions.edit { Button("Edit") { model.edit(server, of: id) }.disabled(busy).accessibilityLabel("Edit, \(name)") }
            if actions.remove { Button("Remove") { model.askToRemove(server, of: id) }.disabled(busy).accessibilityLabel("Remove, \(name)") }
        }
        .controlSize(.small)
    }
}
