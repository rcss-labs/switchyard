import AppKit
import SwiftUI
import SwitchyardKit

// Pictures and files for an agent (design 31).

extension NSPasteboard {
    /// What a paste from here gives an agent.
    var agentContent: PasteContent { content(dropped: false) { pictureData } }
    /// What a drop gives an agent.
    var dropContent: PasteContent { content(dropped: true) { pictureData } }
    /// Whether a drop would be taken, without reading the picture.
    var takesDrop: Bool {
        switch content(dropped: true, picture: { availableType(from: [.png, .tiff]) == nil ? nil : Data() }) {
        case .files, .picture: true
        case .text, .nothing: false
        }
    }

    private var pictureData: Data? {
        data(forType: .png) ?? data(forType: .tiff).flatMap { NSBitmapImageRep(data: $0)?.representation(using: .png, properties: [:]) }
    }

    private func content(dropped: Bool, picture: () -> Data?) -> PasteContent {
        PasteContent.of(files: readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] ?? [],
                        text: string(forType: .string), dropped: dropped, picture: picture)
    }

    static let agentDragTypes: [PasteboardType] = [.fileURL, .png, .tiff]
}

extension AttachedFiles {
    /// True when the pasteboard held files or a picture, which are then taken.
    @discardableResult
    func take(_ content: PasteContent) -> Bool {
        switch content {
        case .files(let paths): add(paths)
        case .picture(let png): addPicture(png)
        case .text, .nothing: return false
        }
        return true
    }
}

/// The chips and the paper clip of a sheet. The whole sheet it is in takes a drop, and ⌘V of a picture or a file.
struct AttachmentsField: View {
    let files: AttachedFiles
    var caption = "Drop files here, paste a picture, or use the paper clip."

    /// An archive that Core unpacks goes too.
    private var sent: Int { files.paths.count + files.bundlePaths.count }

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(spacing: 8) {
                Button { choose() } label: { Label("Attach files", systemImage: "paperclip") }.controlSize(.small)
                Text(files.chips.isEmpty ? caption : sent == 1 ? "1 file goes with the message." : "\(sent) files go with the message.")
                    .font(.caption).foregroundStyle(.secondary)
            }
            if !files.chips.isEmpty {
                ScrollView {
                    WrapLayout(spacing: 6) { ForEach(files.chips) { chip($0) } }.frame(maxWidth: .infinity, alignment: .leading)
                }
                .frame(maxHeight: files.chips.count > 4 ? 76 : nil)
                .fixedSize(horizontal: false, vertical: files.chips.count <= 4)
            }
        }
    }

    private func chip(_ chip: AttachedFiles.Chip) -> some View {
        HStack(spacing: 6) {
            Image(systemName: chip.problem == nil ? "doc" : "exclamationmark.triangle.fill")
                .foregroundStyle(chip.problem == nil ? Color.secondary : ItemTone.bad.ink)
            Text(verbatim: chip.name).lineLimit(1).truncationMode(.middle).frame(maxWidth: 200).fixedSize()
            Text(verbatim: chip.problem.map { "Not sent: \($0)" } ?? chip.detail).foregroundStyle(chip.problem == nil ? Color.secondary : ItemTone.bad.ink).lineLimit(1)
            Button { files.remove(chip.id) } label: { Image(systemName: "xmark.circle.fill") }
                .buttonStyle(.plain).foregroundStyle(.secondary).accessibilityLabel("Remove \(chip.name)")
        }
        .font(.caption)
        .padding(.horizontal, 8).padding(.vertical, 4)
        .background(RoundedRectangle(cornerRadius: 6).fill(Color.primary.opacity(0.06)))
        .help(chip.path)
    }

    private func choose() {
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.message = "Choose the files the agent gets"
        if panel.runModal() == .OK { files.add(panel.urls.map(\.path)) }
    }
}

/// "Start without the files": the other computer's Switchyard is too old to take them.
struct WithoutFilesNote: View {
    let message: String
    let start: () -> Void
    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(ItemTone.attention.ink)
            Text(verbatim: message).textSelection(.enabled)
            Spacer()
            Button("Start without the files", action: start).controlSize(.small)
        }
        .font(.callout)
    }
}

extension View {
    /// Files dropped anywhere on this view, or pasted in its window, go to `files`. Nil: nothing changes.
    func takesFiles(_ files: AttachedFiles?) -> some View {
        overlay { if let files { FileCatcher(files: files).accessibilityHidden(true) } }
    }
}

private struct FileCatcher: NSViewRepresentable {
    let files: AttachedFiles

    func makeNSView(context: Context) -> CatcherView { CatcherView(files: files) }
    func updateNSView(_ view: CatcherView, context: Context) { view.files = files }

    /// Lets every click through, and takes what is dragged or pasted.
    final class CatcherView: NSView {
        var files: AttachedFiles
        private var monitor: Any?

        init(files: AttachedFiles) {
            self.files = files
            super.init(frame: .zero)
            registerForDraggedTypes(NSPasteboard.agentDragTypes)
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation { sender.draggingPasteboard.takesDrop ? .copy : [] }
        override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool { files.take(sender.draggingPasteboard.dropContent) }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let monitor { NSEvent.removeMonitor(monitor); self.monitor = nil }
            guard window != nil else { return }
            // Before the menu: a text field would paste a file's name. A paste of text goes on as it was.
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                let taken = MainActor.assumeIsolated {
                    guard let self, event.window === self.window,
                          event.modifierFlags.intersection([.command, .shift, .option, .control]) == .command,
                          event.characters(byApplyingModifiers: .command) == "v" else { return false }
                    return self.files.take(NSPasteboard.general.agentContent)
                }
                return taken ? nil : event
            }
        }
    }
}
