import SwiftUI
import SwitchyardKit

struct MenuBarLabel: View {
    /// The Switchyard mark in the menu bar's own color; a system symbol when run without the app bundle.
    private static let mark: Image = {
        guard let url = Bundle.main.url(forResource: "switchyard-mark", withExtension: "svg"), let image = NSImage(contentsOf: url) else {
            return Image(systemName: "tray")
        }
        image.size = NSSize(width: 16 * image.size.width / image.size.height, height: 16)
        image.isTemplate = true
        image.accessibilityDescription = "Switchyard"
        return Image(nsImage: image)
    }()
    @Environment(AppStore.self) private var store
    @Environment(\.openWindow) private var openWindow
    var body: some View {
        HStack(spacing: 3) {
            Self.mark
            if store.waitingCount > 0 { Text("\(store.waitingCount)") }
            if store.updatePresentation.kind == .available { Image(systemName: "arrow.up.circle.fill").accessibilityLabel("Update available") }
        }
        .onChange(of: store.waitingCount, initial: true) { _, waiting in IconBadge.show(waiting: waiting) }
        // Lets a notification click bring the window back even if it was closed.
        // It appears even when it is not in the menu bar. A background run never shows a window.
        .onAppear { if !BackgroundRun.isOn { store.onShowMainWindow = { NSApp.activate(); openWindow(id: "main") } } }
    }
}

/// Menu bar popover: which agents wait for the owner; a click opens the agent's terminal.
struct MenuBarView: View {
    @Environment(AppStore.self) private var store
    @Environment(\.openWindow) private var openWindow

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("Waiting for you").font(.headline)
                Spacer()
                if store.waitingCount > 0 { CountBadge(count: store.waitingCount, highlighted: true) }
            }
            MenuBarUpdateRow()
            if case .disconnected = store.connection {
                Label("Core is offline. Counts are from the last connection.", systemImage: "bolt.slash.fill").font(.callout).foregroundStyle(.red)
            }
            if store.waitingSessions.isEmpty {
                Text("Nothing is waiting.").foregroundStyle(.secondary)
            }
            ForEach(store.waitingSessions) { s in
                Button { show(s.id) } label: {
                    VStack(alignment: .leading, spacing: 1) {
                        Text(verbatim: s.name).lineLimit(1)
                        Text(verbatim: AgentAsk.words(for: s)).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                    }
                    .frame(maxWidth: .infinity, alignment: .leading).contentShape(Rectangle())
                }.buttonStyle(.plain)
            }
            if let menu = store.calendar.menu {
                Button(menu.title) { Task { await store.calendar.chooseMenu() } }
            }
            Divider()
            HStack {
                Button("Open Switchyard") { NSApp.activate(); openWindow(id: "main") }
                Spacer()
                Button("Quit") { AppQuit.request() }
            }
        }
        .padding(12)
        .frame(width: 340)
    }

    private func show(_ id: String) {
        store.open(agent: id)
        NSApp.activate()
        openWindow(id: "main")
    }
}
