import AppKit
import SwiftUI
import SwitchyardKit

// The log bundles of an agent: what was unpacked, what is in it, and what was left out and why.

struct BundlesTab: View {
    @Environment(AppStore.self) private var store
    let session: Session

    var body: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 14) {
                ForEach(store.bundles.list(session.id)) { BundleCard(session: session, bundle: $0) }
                if store.bundles.list(session.id).isEmpty {
                    Text("This agent has no bundle. Drop an archive or a log on its terminal.").foregroundStyle(.secondary)
                }
            }
            .padding(14).frame(maxWidth: .infinity, alignment: .leading)
        }
        .task(id: "\(session.id) \(store.connection == .connected)") { await store.bundles.load(session.id) }
    }
}

private struct BundleCard: View {
    @Environment(AppStore.self) private var store
    let session: Session
    let bundle: LogBundle

    var body: some View {
        let model = store.bundles
        Panel(title: CopyText.visible(bundle.name), trailing: {
            if bundle.isBusy { Button("Cancel") { Task { await model.cancel(session.id, bundle.id) } }.controlSize(.small) }
            else { Button("Remove", role: .destructive) { Task { await model.remove(session.id, bundle.id) } }.controlSize(.small).help("Deletes its folder") }
        }) {
            VStack(alignment: .leading, spacing: 6) {
                Text(bundle.stateWords).font(.callout.weight(.medium)).foregroundStyle(bundle.state == .failed ? ItemTone.bad.ink : Color.primary)
                if bundle.isBusy {
                    if let done = bundle.done, let total = bundle.total, total > 0 { ProgressView(value: Double(min(done, total)), total: Double(total)) }
                    else { ProgressView().progressViewStyle(.linear) }
                }
                if let reason = bundle.reason { plain(reason) }
                if !bundle.path.isEmpty { plain(bundle.path, mono: true) }
                // Given as it is: the path is the one file.
                if bundle.state == .givenAsIs, store.logReader.supported, !bundle.path.isEmpty, LogBundle.offersRead(bundle.path) {
                    Button("Read") { openInReader("") }.controlSize(.mini).accessibilityLabel("Read \(CopyText.visible(bundle.name)) in the log reader")
                }
                if let times = bundle.timeWords { plain(times) }
                if let stopped = bundle.stopped { plain(stopped, color: ItemTone.attention.ink) }
                list("Folders", (bundle.folders ?? []).map { ($0.path, "\($0.files) files · \(CopyFigures.size($0.bytes))") })
                list("Lines that say error or warning", (bundle.errors ?? []).map { ($0.path, "\($0.errors) errors · \($0.warnings) warnings") }, files: true)
                if let errors = bundle.errorWords { plain(errors, color: .secondary) }
                list("Largest files", (bundle.largest ?? []).map { ($0.path, CopyFigures.size($0.bytes)) }, files: true)
                if let left = bundle.leftOut, !left.isEmpty {
                    Text("Left out").font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(.top, 4)
                    ForEach(Array(left.enumerated()), id: \.offset) { _, entry in
                        plain(entry.words, color: ItemTone.attention.ink)
                        ForEach(Array((entry.names ?? []).enumerated()), id: \.offset) { _, name in plain(name, mono: true) }
                    }
                }
                ForEach(bundle.shownNotes, id: \.self) { plain($0, color: .secondary) }
                if bundle.state == .ready && !(bundle.notes ?? []).contains("The agent can read everything in this bundle.") {
                    plain("The agent can read everything in this bundle.", color: .secondary)
                }
                if let problem = model.problems[bundle.id] { plain(problem, color: ItemTone.attention.ink) }
                if bundle.canBeTold {
                    HStack {
                        Button("Tell the agent") { Task { await model.tell(session.id, bundle.id) } }
                        Button("Copy path") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(bundle.path, forType: .string) }
                    }
                    .controlSize(.small)
                }
            }
        }
    }

    private func plain(_ text: String, color: Color = .primary, mono: Bool = false) -> some View {
        Text(verbatim: CopyText.visible(text)).font(mono ? .system(size: 11, design: .monospaced) : .caption).foregroundStyle(color)
            .textSelection(.enabled).fixedSize(horizontal: false, vertical: true)
    }

    /// A file of the bundle, by its whole path.
    private func openInReader(_ file: String) {
        let folder = bundle.path.hasPrefix("/") ? bundle.path : (WorkspaceAction.folderPath(of: session) as NSString).appendingPathComponent(bundle.path)
        store.openLog(file.isEmpty ? folder : (folder as NSString).appendingPathComponent(file), host: session.host)
    }

    @ViewBuilder private func list(_ title: String, _ rows: [(String, String)], files: Bool = false) -> some View {
        if !rows.isEmpty {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(.top, 4)
            ForEach(Array(rows.enumerated()), id: \.offset) { _, row in
                HStack(alignment: .firstTextBaseline) {
                    Text(verbatim: CopyText.visible(row.0)).font(.system(size: 11, design: .monospaced)).lineLimit(1).truncationMode(.middle).help(CopyText.visible(row.0))
                    Spacer(minLength: 8)
                    Text(verbatim: row.1).font(.caption).foregroundStyle(.secondary).monospacedDigit().fixedSize()
                    if files, store.logReader.supported, LogBundle.offersRead(row.0) {
                        Button("Read") { openInReader(row.0) }.controlSize(.mini).fixedSize().accessibilityLabel("Read \(CopyText.visible(row.0)) in the log reader")
                    }
                }
            }
        }
    }
}

/// On a Jira ticket's attachment: unpack it for the ticket's agent.
struct GiveBundleButton: View {
    @Environment(AppStore.self) private var store
    let item: SourceItem
    let link: ItemLink

    var body: some View {
        if store.bundles.supported, let attachment = link.attachmentId, let id = item.sessionId, let session = store.session(id), session.state != .done {
            Button("Give its bundle") { Task { await store.bundles.addFromTicket(item.id, attachment: attachment, to: id) } }
                .controlSize(.small).disabled(store.bundles.isAdding(id, attachment))
                .help("Unpacks this attachment into the folder of \(store.title(for: session))")
                .fixedSize()
        }
    }
}
