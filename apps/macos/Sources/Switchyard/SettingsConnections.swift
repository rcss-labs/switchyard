import SwiftUI
import SwitchyardKit

/// Settings, Connections: the servers and databases that routines choose from (docs/api.md, "Servers").
struct ConnectionsPane: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let model = store.servers, owner = ServersModel.savedOwner
        let view = model.of(owner)
        SettingsColumn(heading: "Connections",
                       sub: "Servers and databases that routines can be given. A password stays until the connection is deleted or its password is forgotten.",
                       actions: {
            Button("Add server") { model.add(to: owner) }.disabled(view == nil)
            if view?.offeredDatabaseProtocols.isEmpty == false { Button("Add database") { model.addDatabase(to: owner) } }
        }) {
            Section {
                if let error = model.error(of: owner) { ProblemLine(text: CopyText.visible(error)) }
                if let view {
                    if !view.usable, let note = view.note {
                        Text(verbatim: CopyText.visible(note)).font(.callout).foregroundStyle(ItemTone.attention.ink).textSelection(.enabled)
                    }
                    if view.servers.isEmpty {
                        SettingsEmptyNote(title: "No connections", message: "Add a server or a database, and choose it in a routine.")
                    }
                    ForEach(view.servers) { ServerRow(owner: owner, finished: false, server: $0, view: view) }
                } else if model.error(of: owner) == nil {
                    HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Asking Core…").foregroundStyle(Brand.quietInk) }
                }
            }
        }
        .task(id: "\(store.connection == .connected) \(model.savedSupported)") {
            model.watch(owner, true)
            await model.load(owner)
        }
        .onDisappear {
            model.watch(owner, false)
            model.closeEditor()
            model.questionEnded()
        }
        .sheet(item: Binding(get: { model.editor?.session == owner ? model.editor : nil }, set: { if $0 == nil { model.closeEditor() } })) { editor in
            ServerForm(editor: editor, session: nil)
        }
        .sheet(item: Binding(get: { model.databaseEditor?.session == owner ? model.databaseEditor : nil },
                             set: { if $0 == nil { model.closeEditor() } })) { DatabaseForm(editor: $0) }
        .confirmation(model.question?.session == owner ? model.question?.question : nil, onEnded: { model.questionEnded() })
    }
}
