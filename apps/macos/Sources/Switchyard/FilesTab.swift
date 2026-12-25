import AppKit
import SwiftUI
import SwitchyardKit

// The Files panel: what the agent read and changed, and what it never opened.

struct FilesTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        let model = store.seen, id = session.id
        VStack(spacing: 0) {
            TextField("Did it open…? A path or a part of one", text: Binding(get: { model.query(id) }, set: { model.setQuery($0, for: id) }))
                .textFieldStyle(.roundedBorder).padding(.horizontal, 14).padding(.vertical, 8)
            ScrollView {
                LazyVStack(alignment: .leading, spacing: 2) {
                    if let error = model.errors[id] { Text(verbatim: CopyText.visible(error)).font(.callout).foregroundStyle(ItemTone.bad.ink) }
                    if let seen = model.shown(id) { lists(seen) }
                    else if model.errors[id] == nil { ProgressView().controlSize(.small) }
                }
                .padding(.horizontal, 14).padding(.bottom, 14).frame(maxWidth: .infinity, alignment: .leading)
            }
        }
        .task(id: "\(id) \(store.connection == .connected) \(session.files?.read ?? -1) \(session.files?.changed ?? -1)") { await model.load(id) }
    }

    @ViewBuilder private func lists(_ seen: SeenFiles) -> some View {
        let model = store.seen
        if let since = seen.since { Text("Counted since \(since.formatted(date: .abbreviated, time: .shortened))").font(.caption).foregroundStyle(.secondary) }
        ForEach(model.notes(session.id), id: \.self) { Text(verbatim: CopyText.visible($0)).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        heading("Read", seen.readsKnown ? seen.read.count : nil)
        if let why = seen.noReadList { Text(why).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
        else { files(seen.read, "read", more: seen.more?.read, empty: "No read is known.", claude: seen.tool == .claude) }
        heading("Changed", seen.changed.count)
        files(seen.changed, "changed", more: seen.more?.changed, empty: "Nothing changed.", claude: seen.tool == .claude)
        heading("Created", seen.created.count)
        files(seen.created, "created", more: seen.more?.created, empty: "Nothing created.", claude: seen.tool == .claude)
        if seen.readsKnown {
            heading("Changed without reading", seen.unreadChanged.count)
            ForEach(keys(seen.unreadChanged, "unread"), id: \.id) { PathLine(session: session, path: $0.path, detail: "") }
            if seen.unreadChanged.isEmpty { quiet("None.") } else if seen.tool == .claude { shellNote }
        }
        never(seen)
    }

    @ViewBuilder private func never(_ seen: SeenFiles) -> some View {
        heading("Never opened", seen.neverIsKnown ? seen.neverTotal : nil)
        Picker("Compared with", selection: Binding(get: { store.seen.against(session.id) }, set: { store.seen.setAgainst($0, for: session.id) })) {
            Text("Files next to those it worked on").tag(FilesAgainst.near)
            Text("Files you gave it").tag(FilesAgainst.given)
            Text("The whole repository").tag(FilesAgainst.all)
        }
        .controlSize(.small).fixedSize()
        if !seen.neverIsKnown { quiet("not known") }
        else {
            ForEach(keys(seen.never, "never"), id: \.id) { PathLine(session: session, path: $0.path, detail: "", tell: true) }
            if seen.never.isEmpty { quiet("None.") }
            if seen.neverTotal > seen.never.count && !seen.never.isEmpty { quiet("\(seen.neverTotal - seen.never.count) more are not listed. Search for a path.") }
        }
        if seen.tool == .claude { shellNote }
    }

    private func heading(_ title: String, _ count: Int?) -> some View {
        HStack(spacing: 6) {
            Text(title).font(.headline)
            if let count { Text("\(count)").font(.callout).foregroundStyle(.secondary).monospacedDigit() }
        }
        .padding(.top, 12).accessibilityAddTraits(.isHeader)
    }

    private func quiet(_ text: String) -> some View { Text(text).font(.caption).foregroundStyle(.secondary) }
    private var shellNote: some View { quiet("Reads through shell commands are not seen.") }

    /// One path stands in several lists of the same lazy stack: its row is known by the list too.
    private func keys(_ paths: [String], _ list: String) -> [(id: String, path: String)] { paths.map { ("\(list)/\($0)", $0) } }

    @ViewBuilder private func files(_ files: [SeenFile], _ list: String, more: Int?, empty: String, claude: Bool) -> some View {
        ForEach(files.map { (id: "\(list)/\($0.path)", file: $0) }, id: \.id) { PathLine(session: session, path: $0.file.path, detail: $0.file.detail) }
        if files.isEmpty { quiet(empty) }
        if let more, more > 0 { quiet("\(more) more are not listed. Search for a path.") }
        if claude { shellNote }
    }
}

private struct PathLine: View {
    @Environment(AppStore.self) private var store
    let session: Session
    let path: String
    let detail: String
    var tell = false

    private var outside: Bool { path.hasPrefix("/") || path.hasPrefix("~") }
    /// Only a file of this computer can be opened here.
    private var file: URL? {
        guard session.host == localHostName else { return nil }
        let full = outside ? (path as NSString).expandingTildeInPath : (WorkspaceAction.folderPath(of: session) as NSString).appendingPathComponent(path)
        return URL(fileURLWithPath: full)
    }

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Button { if let file { WorkspaceOpener.openFile(file) } } label: {
                Text(verbatim: CopyText.visible(path)).font(.system(size: 11.5, design: .monospaced))
                    .foregroundStyle(outside ? Color.secondary : Color.primary).lineLimit(1).truncationMode(.middle)
            }
            .buttonStyle(.plain).disabled(file == nil)
            .help(CopyText.visible(path) + (outside ? "\nOutside the folder" : ""))
            if outside { Text("outside the folder").font(.caption2).foregroundStyle(.secondary).fixedSize() }
            Spacer(minLength: 6)
            Text(verbatim: detail).font(.caption).foregroundStyle(.secondary).lineLimit(1)
            if store.logReader.supported, LogBundle.looksLikeLog(path) {
                Button("Read") { read() }.controlSize(.mini).fixedSize().accessibilityLabel("Read \(CopyText.visible(path)) in the log reader")
            }
            if tell { Button("Tell the agent") { Task { await store.seen.tell(session.id, toRead: path) } }.controlSize(.mini).fixedSize() }
        }
        .padding(.vertical, 1.5)
        .contextMenu {
            Button("Copy path") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(path, forType: .string) }
            if let file { Button("Open") { WorkspaceOpener.openFile(file) } }
            if store.logReader.supported { Button("Read in the log reader") { read() } }
        }
    }

    private func read() {
        store.openLog(outside ? path : (WorkspaceAction.folderPath(of: session) as NSString).appendingPathComponent(path), host: session.host)
    }
}
