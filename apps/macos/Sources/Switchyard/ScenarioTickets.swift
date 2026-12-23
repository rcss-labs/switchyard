import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of what 0.1.10 adds, against the fake Core: changing a ticket, starting several agents, templates.
/// The window is this run's own and lies outside every screen. scripts/shoot-inbox.sh runs it with SCENARIO=tickets.
@MainActor
enum TicketsTour {
    static func run(model: AppModel, dir: String) async {
        let store = model.store
        NSApp.appearance = NSAppearance(named: ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" ? .darkAqua : .aqua)
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        func wait(_ seconds: Double = 1.0) async { try? await Task.sleep(for: .seconds(seconds)) }
        for _ in 0..<100 where !store.hasLoaded { await wait(0.1) }

        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1440, height: 900), styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.title = "Switchyard"
        let root = NSHostingController(rootView: RootView().environment(store).environment(model))
        root.sizingOptions = []
        window.contentViewController = root
        window.setContentSize(NSSize(width: 1440, height: 900))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        func shot(_ name: String, popover: CGPoint? = nil) async {
            await wait()
            Snapshotter.shootWithPopovers(window.attachedSheet ?? window, to: "\(dir)/\(name).png", at: popover)
        }

        store.route = .inbox
        store.inboxSelection = "i6"
        await wait()
        store.itemActions.setText("Found it: the gateway runs out of ports when the nightly rebuild starts. The alarm is on its way.", for: "i6")
        await shot("ticket-comment")
        if let status = store.shownItem("i6")?.detail?.actions.first(where: { $0.id == "status" }) {
            store.itemActions.setOpen(true, status, on: "i6")
            await shot("ticket-status-menu", popover: CGPoint(x: 796, y: 420))
            store.itemActions.openList = nil
        }
        store.inboxSelection = "i7"
        await shot("pull-request-actions")

        AppQuit.request()
    }
}
