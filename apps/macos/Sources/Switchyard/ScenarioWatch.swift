import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of what 0.1.13 adds, against the fake Core with --next --watch: circles, two agents in one file,
/// limits. scripts/shoot-inbox.sh runs it with SCENARIO=watch. The window lies outside every screen.
@MainActor
enum WatchTour {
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
        /// A sheet of this tour's own, for what a button inside the window would open.
        func sheet(_ name: String, _ view: some View) async {
            let sheet = NSWindow(contentViewController: NSHostingController(rootView: view.environment(store).environment(model)))
            window.beginSheet(sheet) { _ in }
            await shot(name)
            window.endSheet(sheet)
            await wait(0.6)
        }

        store.open(agent: "s3")
        await shot("circles-and-collision")
        store.tells.set("The port is taken by the last run. Pick a free one.", for: "circles:s3")
        await shot("circles-telling")
        store.tells.forget("circles:s3")
        if let session = store.session("s3") { await sheet("circles-tries", TriesSheet(session: session)) }
        store.open(agent: "s4")
        await shot("circles-no-change")
        store.collisions.open(nil)
        await shot("collision-panel")
        store.collisions.isPanelOpen = false
        await wait(0.6)
        if let card = store.collisions.cards.first {
            await sheet("collision-both-changes", CollisionDiffSheet(card: card))
            store.tells.set(card.wordsForTheSecond, for: card.tellKey)
            store.collisions.open(card.id)
            await shot("collision-telling")
            store.collisions.isPanelOpen = false
            store.tells.forget(card.tellKey)
            await wait(0.6)
        }
        store.open(agent: "s2")
        await shot("limit-stopped")
        await sheet("limits-card", LimitsCard().padding(14).frame(width: 340))
        store.route = .usage
        await wait(1)
        await shot("usage-limits")
        store.showNewAgent = true
        await shot("new-agent-default")
        store.showNewAgent = false
        await wait(0.6)
        await store.setLimitSwitch(\.suggestAgentByLimits, true)
        store.showNewAgent = true
        await shot("new-agent-suggested")
        store.showNewAgent = false
        await wait(0.6)
        UserDefaults.standard.set("Agents", forKey: "settings.pane")
        store.route = .settings
        await shot("settings-agents")
        // A quit would ask about the running agents, and this run has nobody to answer: its own terminals are
        // ended and the run leaves.
        await model.terminals.endAll()
        exit(0)
    }
}
