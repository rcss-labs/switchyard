import SwiftUI
import SwitchyardKit
import UniformTypeIdentifiers

/// Settings, Templates: the list at the left, the one chosen at the right.
struct TemplatesPane: View {
    @Environment(AppStore.self) private var store
    @State private var report: String?

    private var templates: TemplatesModel { store.templates }

    var body: some View {
        if templates.supported == false {
            EmptyState(title: "No templates", symbol: "square.grid.2x2", message: "This needs a newer Switchyard Core.")
        } else {
            // All of it inside, so that nothing here asks the window to be taller.
            GeometryReader { space in
                VStack(spacing: 0) {
                    SettingsHeading(title: "Templates", sub: "Starting points for agents you run often") {}
                        .padding(.horizontal, 18).padding(.vertical, 14)
                    Divider()
                    // Side by side where there is room for both, else the list above the editor.
                    if space.size.width >= 740 {
                        HStack(spacing: 0) {
                            list.frame(width: 270)
                            Divider()
                            editor.frame(maxWidth: .infinity, maxHeight: .infinity)
                        }
                    } else {
                        list.frame(height: max(170, space.size.height * 0.36))
                        Divider()
                        editor.frame(maxWidth: .infinity, maxHeight: .infinity)
                    }
                    saveBar
                }
                .frame(width: space.size.width, height: space.size.height)
            }
        }
    }

    @ViewBuilder private var saveBar: some View {
        if let key = templates.selection, let template = templates.shown(key),
           let state = SaveBarState(unsaved: templates.isUnsaved(key), saving: templates.saving.contains(key), blocked: nil, error: templates.problem) {
            SaveBar(state: state, saving: templates.saving.contains(key),
                    canSave: templates.isUnsaved(key) && !template.name.trimmingCharacters(in: .whitespaces).isEmpty && store.connection == .connected) {
                Task { await templates.save(key) }
            } discard: {
                templates.revert(key)
            }
        }
    }

    private var list: some View {
        @Bindable var model = store.templates
        return VStack(spacing: 0) {
            List(selection: $model.selection) {
                ForEach(templates.rows) { row in
                    HStack(spacing: 8) {
                        RoundedRectangle(cornerRadius: 3).fill(row.template.color.color).frame(width: 10, height: 10)
                        VStack(alignment: .leading, spacing: 1) {
                            Text(row.template.name.isEmpty ? "New template" : row.template.name).lineLimit(1)
                            Text(row.template.line).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                        }
                        Spacer(minLength: 4)
                        if row.unsaved { Circle().fill(Brand.signalOrange).frame(width: 7, height: 7).help("Not saved").accessibilityLabel("Not saved") }
                    }
                    .padding(.vertical, 3)
                    .tag(row.id)
                }
                .onMove { from, to in Task { await templates.move(from: from, to: to) } }
            }
            if let gone = templates.deleted {
                HStack {
                    Text("Deleted “\(gone.name)”").font(.callout).lineLimit(1)
                    Spacer()
                    Button("Undo") { Task { await templates.undoDelete() } }.controlSize(.small)
                }
                .padding(.horizontal, 10).padding(.vertical, 6).background(Color.primary.opacity(0.06))
            }
            if let report {
                HStack {
                    Text(report).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Spacer()
                    Button { self.report = nil } label: { Image(systemName: "xmark") }.buttonStyle(.plain).accessibilityLabel("Close")
                }
                .padding(.horizontal, 10).padding(.vertical, 4)
            }
            Divider()
            HStack(spacing: 6) {
                Button { templates.add() } label: { Image(systemName: "plus") }.help("Add a template").accessibilityLabel("Add a template")
                Button { if let id = templates.selection { Task { await templates.duplicate(id) } } } label: { Image(systemName: "plus.square.on.square") }
                    .help("Duplicate").accessibilityLabel("Duplicate").disabled(templates.selection == nil)
                Button { if let id = templates.selection { Task { await templates.delete(id) } } } label: { Image(systemName: "trash") }
                    .help("Delete").accessibilityLabel("Delete").disabled(templates.selection == nil)
                Spacer()
                Button("Import…", action: importFile)
                Button("Export…", action: exportFile).disabled(templates.list.isEmpty)
            }
            .controlSize(.small)
            .disabled(store.connection != .connected)
            .padding(8)
        }
    }

    @ViewBuilder private var editor: some View {
        if let key = templates.selection, let template = templates.shown(key) {
            VStack(spacing: 0) {
                ScrollView {
                    TemplateEditor(template: Binding(get: { templates.shown(key) ?? template }, set: { templates.edit($0, as: key) }))
                        .padding(18).frame(maxWidth: 760, alignment: .leading).frame(maxWidth: .infinity, alignment: .leading)
                }
                .id(key)
            }
        } else {
            EmptyState(title: "No template chosen", symbol: "square.grid.2x2", message: "Choose one, or add one with +.")
        }
    }

    private func exportFile() {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = "switchyard-templates.json"
        panel.allowedContentTypes = [.json]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        do { try templates.exported().write(to: url); report = "Saved \(templates.list.count) templates." }
        catch { report = error.localizedDescription }
    }

    private func importFile() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json]
        guard panel.runModal() == .OK, let url = panel.url else { return }
        Task {
            do { report = await templates.importFile(try Data(contentsOf: url)) }
            catch { report = error.localizedDescription }
        }
    }
}
