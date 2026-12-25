import AppKit
import SwiftUI
import SwitchyardKit

// Tunnels to what runs elsewhere (docs/api.md, "Tunnels"), a card on the Machine screen.

struct TunnelsCard: View {
    @Environment(AppStore.self) private var store
    let visible: Bool
    @State private var card = UUID()

    var body: some View {
        let model = store.tunnels
        Panel(title: "Tunnels", trailing: { Button("New tunnel…") { model.adding = true }.controlSize(.small).disabled(model.hosts.isEmpty) }) {
            if let error = model.error { Text(verbatim: CopyText.visible(error)).font(.caption).foregroundStyle(ItemTone.bad.ink) }
            if model.hosts.isEmpty { Text("A tunnel goes through a host. Add one on the Hosts screen.").foregroundStyle(.secondary) }
            if let view = model.view {
                if view.open.isEmpty, !model.hosts.isEmpty { Text("No tunnel is open.").foregroundStyle(.secondary).padding(.vertical, 4) }
                ForEach(view.open) { tunnel in TunnelLine(tunnel: tunnel) }
                if !view.earlier.isEmpty {
                    Text("Earlier").font(.caption.weight(.semibold)).foregroundStyle(.secondary).padding(.top, 8)
                    ForEach(view.earlier) { tunnel in
                        HStack(spacing: 8) {
                            Text(verbatim: tunnel.title).lineLimit(1).help(tunnel.title)
                            Text(verbatim: "\(CopyText.visible(tunnel.host)) to \(CopyText.visible(tunnel.targetHost)):\(tunnel.targetPort)")
                                .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                            Spacer(minLength: 8)
                            Button("Open again") { Task { await model.again(tunnel) } }.accessibilityLabel("Open again, \(tunnel.title)").fixedSize()
                            Button("Forget") { Task { await model.forget(tunnel.id) } }.accessibilityLabel("Forget, \(tunnel.title)").fixedSize()
                        }
                        .controlSize(.small).padding(.vertical, 2)
                    }
                }
                ForEach(view.notes ?? [], id: \.self) { Text(verbatim: CopyText.visible($0)).font(.caption).foregroundStyle(.secondary).padding(.top, 4) }
            }
        }
        .task(id: "\(visible) \(store.connection == .connected)") {
            model.watch(card, visible)
            if visible { await model.load() }
        }
        .onDisappear { model.watch(card, false) }
    }
}

private struct TunnelLine: View {
    @Environment(AppStore.self) private var store
    let tunnel: Tunnel

    var body: some View {
        let model = store.tunnels
        // Agents on a host cannot use a port of this computer.
        let agents = store.sessions.filter { $0.host == localHostName && $0.state != .done && $0.state != .failed }
        ViewThatFits(in: .horizontal) {
            HStack(alignment: .top, spacing: 8) {
                words(oneLine: true)
                buttons(model, agents)
            }
            VStack(alignment: .leading, spacing: 4) {
                words(oneLine: false)
                buttons(model, agents)
            }
        }
        .padding(.vertical, 5)
    }

    /// Only the route says how wide the words want to be: the target is never cut out of it.
    private func words(oneLine: Bool) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(verbatim: tunnel.title).fontWeight(.semibold).lineLimit(1).help(tunnel.title)
                .frame(idealWidth: 0, maxWidth: .infinity, alignment: .leading)
            Text(verbatim: tunnel.route).font(.system(size: 11.5, design: .monospaced)).textSelection(.enabled)
                .fixedSize(horizontal: oneLine, vertical: true).help(tunnel.route)
            Text(verbatim: tunnel.facts).font(.caption).foregroundStyle(tunnel.state == .lost ? ItemTone.bad.ink : Color.secondary)
                .fixedSize(horizontal: false, vertical: true)
                .frame(idealWidth: 0, maxWidth: .infinity, alignment: .leading)
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func buttons(_ model: TunnelsModel, _ agents: [Session]) -> some View {
        HStack(spacing: 8) {
            if let page = tunnel.webPage { Button("Open") { NSWorkspace.shared.open(page) }.accessibilityLabel("Open, \(tunnel.title)") }
            if tunnel.state == .lost { Button("Open again") { Task { await model.again(tunnel) } }.accessibilityLabel("Open again, \(tunnel.title)") }
            if tunnel.state == .open, let address = tunnel.address {
                Button("Copy address") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString(address, forType: .string) }
                    .accessibilityLabel("Copy address, \(tunnel.title)")
                Menu("Tell an agent") {
                    ForEach(agents) { agent in Button(CopyText.visible(store.title(for: agent))) { Task { await model.tell(agent.id, about: tunnel) } } }
                }
                .disabled(agents.isEmpty).accessibilityLabel("Tell an agent about \(tunnel.title)")
            }
            Button("Close") { Task { await model.close(tunnel.id) } }.accessibilityLabel("Close, \(tunnel.title)")
        }
        .controlSize(.small).fixedSize()
    }
}

struct NewTunnelSheet: View {
    @Environment(AppStore.self) private var store
    @Environment(\.dismiss) private var dismiss
    @State private var host = ""
    @State private var target = "127.0.0.1"
    @State private var port = ""
    @State private var local = ""
    @State private var name = ""
    @State private var problem: String?

    private static func number(_ text: String) -> Int? { Int(text.trimmingCharacters(in: .whitespaces)).flatMap { (1...65535).contains($0) ? $0 : nil } }

    var body: some View {
        let target = target.trimmingCharacters(in: .whitespaces)
        let ready = !host.isEmpty && Self.number(port) != nil && (local.isEmpty || Self.number(local) != nil)
        VStack(alignment: .leading, spacing: 12) {
            Text("New tunnel").font(.headline)
            Form {
                Picker("Through", selection: $host) { ForEach(store.tunnels.hosts) { Text($0.name).tag($0.name) } }
                TextField("Address there", text: $target)
                TextField("Port there", text: $port)
                TextField("Port here", text: $local, prompt: Text("the same, or the next free one"))
                TextField("Name", text: $name, prompt: Text("optional"))
            }
            if let problem { Text(verbatim: CopyText.visible(problem)).font(.callout).foregroundStyle(ItemTone.bad.ink).fixedSize(horizontal: false, vertical: true) }
            HStack {
                Spacer()
                Button("Cancel", role: .cancel) { dismiss() }.keyboardShortcut(.cancelAction)
                Button("Open") {
                    guard let number = Self.number(port) else { return }
                    let name = name.trimmingCharacters(in: .whitespaces)
                    let request = TunnelRequest(host: host, targetHost: target.isEmpty ? nil : target, targetPort: number,
                                                localPort: Self.number(local), name: name.isEmpty ? nil : name)
                    Task { if let why = await store.tunnels.open(request) { problem = why } else { dismiss() } }
                }
                .keyboardShortcut(.defaultAction).disabled(!ready)
            }
        }
        .padding(18).frame(width: 400)
        .onAppear { if host.isEmpty { host = store.tunnels.hosts.first?.name ?? "" } }
    }
}
