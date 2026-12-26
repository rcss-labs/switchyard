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
                        Text(verbatim: "This agent reaches them by name: yard connect NAME").font(.caption).foregroundStyle(Brand.quietInk)
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                    Spacer(minLength: 8)
                    if !finished {
                        Button("Add server") { model.add(to: id) }.controlSize(.small).fixedSize().disabled(model.of(id) == nil)
                        // Offered only where a database can be used.
                        if model.of(id)?.offeredDatabaseProtocols.isEmpty == false {
                            Button("Add database") { model.addDatabase(to: id) }.controlSize(.small).fixedSize()
                        }
                    }
                }
                if let error = model.error(of: id) { ProblemLine(text: CopyText.visible(error)) }
                if let view = model.of(id) {
                    if !view.usable, let note = view.note {
                        Text(verbatim: CopyText.visible(note)).font(.callout).foregroundStyle(ItemTone.attention.ink)
                            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                    }
                    if let command = view.updateCommand {
                        VStack(alignment: .leading, spacing: 3) {
                            Text("Run this on this computer:").font(.caption).foregroundStyle(Brand.quietInk)
                            CommandLine(command: command)
                        }
                    }
                    if view.servers.isEmpty { empty(finished) }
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
        .sheet(item: Binding(get: { model.databaseEditor?.session == id ? model.databaseEditor : nil },
                             set: { if $0 == nil { model.closeEditor() } })) { editor in
            DatabaseForm(editor: editor)
        }
        .confirmation(model.question?.session == id ? model.question?.question : nil, onEnded: { model.questionEnded() })
    }

    private func empty(_ finished: Bool) -> some View {
        VStack(spacing: 6) {
            Text("No servers").font(.headline)
            Text(finished ? "This agent was given none." : "Add a server, and this agent reaches it by its name, without seeing the password.")
                .font(.callout).foregroundStyle(Brand.quietInk).multilineTextAlignment(.center).fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: .infinity).padding(.top, 28).padding(.horizontal, 12)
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
                Text(verbatim: server.protocolWord).font(.caption.weight(.semibold)).foregroundStyle(Brand.quietInk).fixedSize()
                Spacer(minLength: 8)
                // A finished agent reaches nothing: its list is only what it had.
                if !finished {
                    let trying = model.isTrying(server.id, in: session.id)
                    if trying { ProgressView().controlSize(.small) }
                    Text(verbatim: trying ? "Trying…" : server.stateWords).font(.callout.weight(.medium))
                        .foregroundStyle(trying ? Brand.quietInk : server.stateTone?.ink ?? Brand.quietInk).fixedSize()
                }
            }
            Text(verbatim: server.destination).font(.system(size: 11.5, design: .monospaced)).foregroundStyle(Brand.quietInk)
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            if let route = server.route(in: view) {
                Text(verbatim: route).font(.caption).foregroundStyle(Brand.quietInk)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            }
            if !finished, let detail = server.detail {
                Text(verbatim: detail).font(.callout).foregroundStyle(server.keyChanged ? ItemTone.bad.ink : Color.primary)
                    .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
            }
            if !finished {
                ForEach(Array(server.writeFindings.enumerated()), id: \.offset) { _, finding in
                    Text(verbatim: finding).font(.callout).foregroundStyle(Brand.quietInk)
                        .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                }
            }
            if !finished, let key = server.keyToAccept { offered(key) }
            if actions.open, let why = server.openBlocked(in: view) {
                Text(verbatim: why).font(.caption).foregroundStyle(ItemTone.attention.ink).textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
                CommandLine(command: AgentServers.installFreeRDP)
            }
            if let problem = model.problem(of: server.id, in: session.id) { ProblemLine(text: CopyText.visible(problem)) }
            if actions != ServerActions() || (!finished && server.keyToAccept != nil) { buttons(actions, name: name, busy: busy) }
        }
        .padding(.vertical, 2)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// The key or certificate the server showed, whole. Its button stands with the others.
    private func offered(_ key: ServerKeyPrint) -> some View {
        let what = key.keyType == "x509" ? "server's certificate" : "key on the server"
        return VStack(alignment: .leading, spacing: 5) {
            if server.keyChanged, let old = server.hostKey.accepted {
                keyLines("Accepted before", old)
                keyLines("The server shows now", key)
            } else {
                keyLines("The server shows", key)
            }
            Text(verbatim: "Compare it with the \(what), then accept it.").font(.caption).foregroundStyle(Brand.quietInk)
                .fixedSize(horizontal: false, vertical: true)
        }
        .padding(8).frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 8).fill(.quinary))
        .task(id: key.fingerprint) { await store.servers.holdKey(server.id, fingerprint: key.fingerprint, of: session.id) }
    }

    private func keyLines(_ heading: String, _ key: ServerKeyPrint) -> some View {
        VStack(alignment: .leading, spacing: 1) {
            Text(verbatim: "\(heading) · \(key.typeWord)").font(.caption.weight(.semibold)).foregroundStyle(Brand.quietInk)
            Text(verbatim: CopyText.visible(key.fingerprint)).font(.system(size: 11, design: .monospaced))
                .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
        }
    }

    private func buttons(_ actions: ServerActions, name: String, busy: Bool) -> some View {
        let model = store.servers, id = session.id
        let program = view.rdpProgram
        return HStack(spacing: 8) {
            Spacer(minLength: 0)
            if session.state != .done, let key = server.keyToAccept {
                let what = key.keyType == "x509" ? "certificate" : "key"
                let title = server.keyChanged ? "Accept the new \(what)" : "Accept \(what)"
                Button(title) { Task { await model.acceptShown(server, of: id) } }
                    .disabled(busy || !model.isArmed(server.id, fingerprint: key.fingerprint, in: id))
                    .accessibilityLabel("\(title), \(name)")
            }
            if actions.open {
                Button(model.isOpening(server.id, in: id) ? "Opening…" : "Open") { Task { await model.open(server.id, of: id) } }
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
