import AppKit
import SwiftUI
import SwitchyardKit

// Ports and servers that agents left running. "Stop" ends exactly its row, at once; nothing is stopped by itself.

struct LeftRunningCard: View {
    @Environment(AppStore.self) private var store
    let visible: Bool

    var body: some View {
        let model = store.running
        Panel("Left running") {
            if let error = model.error { Text(verbatim: CopyText.visible(error)).font(.caption).foregroundStyle(ItemTone.bad.ink) }
            if let view = model.view {
                if model.shownRows.isEmpty { Text("Nothing is left running.").foregroundStyle(.secondary).padding(.vertical, 4) }
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(model.shownRows.enumerated()), id: \.element.id) { index, row in
                        if index > 0 { Divider() }
                        RunningLine(row: row)
                    }
                }
                ForEach(view.notes, id: \.self) { Text(verbatim: CopyText.visible($0)).font(.caption).foregroundStyle(.secondary).padding(.top, 4) }
                ForEach(view.notListed, id: \.self) {
                    Text(verbatim: "Not listed: \(CopyText.visible($0)).").font(.caption).foregroundStyle(.secondary).padding(.top, 4)
                }
                if store.hosts.contains(where: { $0.name != localHostName }) {
                    Text("Containers on other computers are not listed.").font(.caption).foregroundStyle(.secondary).padding(.top, 4)
                }
            } else if model.error == nil {
                HStack(spacing: 8) { ProgressView().controlSize(.small); Text("Looking…").foregroundStyle(.secondary) }
            }
        }
        .onHover { model.hold($0) }
        .onDisappear { model.hold(false) }
        .task(id: "\(visible) \(store.connection == .connected)") {
            guard visible else { return }
            while !Task.isCancelled {
                await model.load()
                try? await Task.sleep(for: .seconds(10))
            }
        }
    }
}

private struct RunningLine: View {
    @Environment(AppStore.self) private var store
    let row: RunningRow

    var body: some View {
        let model = store.running
        HStack(alignment: .top, spacing: 10) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    if row.kind == "container" { Image(systemName: "shippingbox").imageScale(.small).accessibilityLabel("Container") }
                    Text(verbatim: CopyText.visible(row.name)).fontWeight(.semibold)
                    if row.chain.count > 1 { Text(verbatim: row.chain.map(CopyText.visible).joined(separator: " > ")).font(.caption).foregroundStyle(.secondary) }
                    if let image = row.container?.image { Text(verbatim: CopyText.visible(image)).font(.caption).foregroundStyle(.secondary) }
                    if let host = row.host { Text(verbatim: "on \(CopyText.visible(host))").font(.caption).foregroundStyle(.secondary) }
                }
                if row.ports.isEmpty { Text("no port").font(.system(size: 11.5, design: .monospaced)) }
                ForEach(Array(zip(row.portWords, zip(row.ports, row.addresses)).enumerated()), id: \.offset) { _, line in
                    let (words, (port, address)) = line
                    HStack(spacing: 8) {
                        Text(verbatim: words).font(.system(size: 11.5, design: .monospaced)).textSelection(.enabled)
                            .foregroundStyle(port.openToNetwork ? ItemTone.attention.ink : Color.primary)
                        if !model.isOver(row.id) {
                            if let url = address.open { Button("Open") { NSWorkspace.shared.open(url) }.controlSize(.mini).help(url.absoluteString) }
                            else { Button("Copy address") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(address.copy, forType: .string) }.controlSize(.mini) }
                            if store.tunnels.supported, let request = row.tunnel(to: port) {
                                Button("Open here") { Task { await store.tunnels.openHere(request) } }.controlSize(.mini)
                                    .help("A tunnel to it, and its page in your browser").accessibilityLabel("Open here, \(CopyText.visible(row.name)), port \(String(port.port))")
                            }
                        }
                    }
                }
                Text(verbatim: facts).font(.caption).foregroundStyle(row.by == "folder" ? .tertiary : .secondary)
                if let below = row.belowWords { Text(below).font(.caption).foregroundStyle(.secondary) }
                if let problem = model.problems[row.id] { Text(verbatim: CopyText.visible(problem)).font(.caption).foregroundStyle(ItemTone.bad.ink) }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            if !model.isOver(row.id) {
                Button(row.canForce ? "Stop by force" : "Stop", role: .destructive) { Task { await model.stop(row, force: row.canForce) } }
                    .controlSize(.small).disabled(model.stopping.contains(row.id))
            }
        }
        .padding(.vertical, 6)
    }

    private var facts: String {
        var parts = [row.owner({ id in store.session(id).map { store.title(for: $0) } }, ended: { store.lastActivity(of: $0) })]
        if let since = row.since { parts.append("since \(since.formatted(date: .abbreviated, time: .shortened))") }
        if let bytes = row.memoryBytes { parts.append(Figures.binary(Double(bytes))) }
        return parts.joined(separator: " · ")
    }
}
