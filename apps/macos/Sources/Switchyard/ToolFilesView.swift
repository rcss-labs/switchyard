import AppKit
import SwiftUI
import SwitchyardKit

/// The global files of Claude Code and Codex, edited in place.
struct ToolFilesView: View {
    @Environment(AppStore.self) private var store

    var body: some View {
        let model = store.toolFiles
        Group {
            switch model.phase {
            case .idle, .loading: ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
            case .unsupported:
                EmptyState(title: "Global files are not available", symbol: "doc.text",
                           message: "This version of Switchyard Core cannot show the files of Claude Code and Codex. Update Core to use this screen.")
            case .failed(let message):
                ContentUnavailableView {
                    Label("Could not load the files", systemImage: "exclamationmark.triangle")
                } description: { Text(message) } actions: { Button("Try again") { Task { await model.load() } } }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            case .ready:
                if model.files.isEmpty {
                    EmptyState(title: "No files", symbol: "doc.text", message: "Claude Code and Codex have no global files on this computer yet.")
                } else { content(model) }
            }
        }
        .frame(maxHeight: .infinity)
        .task(id: store.connection == .connected) { if store.connection == .connected { await model.load() } }
    }

    private func content(_ model: ToolFilesModel) -> some View {
        HStack(spacing: 0) {
            List(selection: Binding(get: { model.selectedId }, set: { id in if let id { Task { await model.select(id) } } })) {
                ForEach(ToolFileGroup.allCases) { group in
                    let members = model.files.filter { ToolFileGroup($0.kind) == group }
                    if !members.isEmpty {
                        Section(group.rawValue) { ForEach(members) { row($0, model) } }
                    }
                }
            }
            .frame(minWidth: 280, idealWidth: 340, maxWidth: 400)
            Divider()
            editor(model).frame(maxWidth: .infinity)
        }
    }

    private func row(_ f: ToolFile, _ model: ToolFilesModel) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack(spacing: 6) {
                Text(f.title).fontWeight(.medium)
                if model.selectedId == f.id, model.isDirty { Circle().fill(Brand.signalOrange).frame(width: 6, height: 6).accessibilityLabel("Not saved") }
                if f.problem != nil { Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Brand.orangeText).accessibilityLabel("Cannot be opened") }
                Spacer(); Badge(text: f.agent.label)
            }
            Text(f.displayPath).font(.caption.monospaced()).foregroundStyle(.secondary).lineLimit(1).truncationMode(.middle)
        }
        .padding(.vertical, 2).tag(f.id as String?)
    }

    @ViewBuilder private func editor(_ model: ToolFilesModel) -> some View {
        @Bindable var model = model
        if let current = model.current {
            VStack(spacing: 0) {
                HStack {
                    VStack(alignment: .leading, spacing: 1) {
                        HStack(spacing: 6) {
                            Text(current.file.title).font(.headline)
                            if model.isDirty { Text("Not saved").font(.caption.weight(.semibold)).foregroundStyle(Brand.orangeText) }
                        }
                        Text(current.file.summary).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer()
                    let open = FileOpener.action
                    Button(open.label, systemImage: open.symbol) { FileOpener.open(path: current.file.path) }
                        .disabled(!current.file.exists)
                    Button("Revert") { model.revert() }.disabled(!model.isDirty)
                    Button("Save") { Task { await model.save() } }
                        .buttonStyle(SignalButtonStyle(compact: true)).disabled(!model.isDirty || !model.canEdit || model.isSaving).keyboardShortcut("s")
                }.controlSize(.small).padding(.horizontal, 12).padding(.vertical, 6)
                Divider()
                notices(model, current)
                CodeEditor(text: $model.text, editable: model.canEdit).accessibilityLabel("Contents of \(current.file.title)")
            }
        } else if model.isOpening {
            ProgressView().controlSize(.small).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if let message = model.saveError {
            EmptyState(title: "Could not open the file", symbol: "exclamationmark.triangle", message: message)
        } else {
            EmptyState(title: "Select a file", symbol: "doc.text")
        }
    }

    @ViewBuilder private func notices(_ model: ToolFilesModel, _ current: ToolFileContent) -> some View {
        if let problem = current.file.problem {
            banner("exclamationmark.triangle.fill", problem + " It cannot be shown or saved here.")
        } else if !current.file.exists {
            banner("info.circle", "This file does not exist yet. It is created when you save.", tint: .secondary)
        }
        if model.conflict {
            VStack(alignment: .leading, spacing: 6) {
                Label("\(current.file.title) was changed by another program after you opened it. Nothing was overwritten.", systemImage: "exclamationmark.triangle.fill")
                    .font(.callout).foregroundStyle(Brand.orangeText)
                HStack {
                    Button("Reload and drop my changes") { Task { await model.reloadAfterConflict() } }
                    Button("Keep editing") { model.keepEditing() }
                }.controlSize(.small)
            }
            .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.vertical, 8).background(Brand.signalOrange.opacity(0.1))
            Divider()
        }
        if let message = model.saveError {
            banner("xmark.octagon.fill", message, tint: .red)
        }
    }

    private func banner(_ symbol: String, _ text: String, tint: Color = Brand.orangeText) -> some View {
        VStack(spacing: 0) {
            Label(text, systemImage: symbol).font(.callout).foregroundStyle(tint).textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading).padding(.horizontal, 12).padding(.vertical, 8)
            Divider()
        }
    }
}

/// Opens a file the way `WorkspaceOpener` opens a folder: VS Code when installed, else Finder.
@MainActor
enum FileOpener {
    private static var vscodeURL: URL? {
        WorkspaceAction.vscodeBundleIds.lazy.compactMap { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) }.first
    }
    static var action: (label: String, symbol: String) {
        vscodeURL != nil ? ("Open in VS Code", "chevron.left.forwardslash.chevron.right") : ("Show in Finder", "folder")
    }
    static func open(path: String) {
        let url = URL(fileURLWithPath: (path as NSString).expandingTildeInPath)
        if let app = vscodeURL { NSWorkspace.shared.open([url], withApplicationAt: app, configuration: NSWorkspace.OpenConfiguration()) }
        else { NSWorkspace.shared.activateFileViewerSelecting([url]) }
    }
}

/// A plain-text editor for files where a typographic quote or dash would break the file.
struct CodeEditor: NSViewRepresentable {
    @Binding var text: String
    var editable = true

    func makeCoordinator() -> Coordinator { Coordinator(self) }

    func makeNSView(context: Context) -> NSScrollView {
        let scroll = NSTextView.scrollableTextView()
        scroll.drawsBackground = false
        scroll.borderType = .noBorder
        guard let view = scroll.documentView as? NSTextView else { return scroll }
        view.delegate = context.coordinator
        view.isRichText = false
        view.allowsUndo = true
        view.font = .monospacedSystemFont(ofSize: 13, weight: .regular)
        view.textColor = .labelColor
        view.drawsBackground = false
        view.textContainerInset = NSSize(width: 8, height: 8)
        view.isAutomaticQuoteSubstitutionEnabled = false
        view.isAutomaticDashSubstitutionEnabled = false
        view.isAutomaticTextReplacementEnabled = false
        view.isAutomaticSpellingCorrectionEnabled = false
        view.isAutomaticLinkDetectionEnabled = false
        view.isContinuousSpellCheckingEnabled = false
        view.string = text
        view.isEditable = editable
        return scroll
    }

    func updateNSView(_ scroll: NSScrollView, context: Context) {
        context.coordinator.parent = self
        guard let view = scroll.documentView as? NSTextView else { return }
        view.isEditable = editable
        if view.string != text { view.string = text }
    }

    final class Coordinator: NSObject, NSTextViewDelegate {
        var parent: CodeEditor
        init(_ parent: CodeEditor) { self.parent = parent }
        func textDidChange(_ notification: Notification) {
            guard let view = notification.object as? NSTextView else { return }
            if parent.text != view.string { parent.text = view.string }
        }
    }
}
