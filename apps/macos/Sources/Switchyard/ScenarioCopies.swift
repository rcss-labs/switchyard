import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of what 0.1.14 adds, against the fake Core with --next --copies: the old copies of the code.
/// scripts/shoot-inbox.sh runs it with SCENARIO=copies. The window lies outside every screen.
@MainActor
enum CopiesTour {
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
        func shot(_ name: String) async {
            await wait()
            Snapshotter.shootWithPopovers(window.attachedSheet ?? window, to: "\(dir)/\(name).png")
        }

        UserDefaults.standard.set("Disk", forKey: "settings.pane")
        store.route = .settings
        await shot("disk")
        window.setContentSize(NSSize(width: 960, height: 600))
        await shot("disk-narrow")
        window.setContentSize(NSSize(width: 1440, height: 900))
        store.copies.askFree()
        await shot("confirmation")
        await store.copies.load(measure: true)
        await shot("confirmation-list-changed")
        store.copies.cancel()
        store.copies.askFree()
        store.copies.toggle("e")
        await shot("confirmation-one-taken-out")
        await store.copies.confirm()
        await shot("removing")
        await store.copies.stop()
        await shot("result")
        store.copies.dismissResult()
        store.copies.askFree("f")
        await shot("confirmation-one-copy")
        await store.copies.confirm()
        store.copies.connectionLost()
        await shot("outcome-not-known")
        store.open(agent: "s8")
        await shot("agent-copy-removed")
        store.jumpShown = true
        await shot("jump")
        store.jumpShown = false
        // A quit would ask about the running agents, and this run has nobody to answer: its own terminals are
        // ended and the run leaves.
        await model.terminals.endAll()
        exit(0)
    }
}
