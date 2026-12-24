import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of what 0.1.15 adds, against the fake Core with --next --instruments: branches, left running, files,
/// environment, bundles, account marks. scripts/shoot-inbox.sh runs it with SCENARIO=insight. The window lies
/// outside every screen.
@MainActor
enum InsightTour {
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
            await wait(1.4)
            Snapshotter.shootWithPopovers(window.attachedSheet ?? window, to: "\(dir)/\(name).png")
        }
        func sheet(_ name: String, _ view: some View) async {
            let sheet = NSWindow(contentViewController: NSHostingController(rootView: view.environment(store).environment(model)))
            window.beginSheet(sheet) { _ in }
            await shot(name)
            window.endSheet(sheet)
            await wait(0.6)
        }

        store.route = .branches
        await shot("branches")
        store.branches.sort(by: .branch)
        await shot("branches-by-branch")
        store.branches.sortByNeed()
        store.route = .machine
        await shot("left-running")
        window.setContentSize(NSSize(width: 1440, height: 1400))
        await shot("left-running-tall")
        window.setContentSize(NSSize(width: 1440, height: 900))
        for (agent, panel) in [("s1", AgentPanel.files), ("s1", .environment), ("s1", .bundles), ("s2", .files), ("s2", .environment)] {
            store.open(agent: agent, panel: panel)
            await shot("\(panel.rawValue)-\(agent)")
        }
        store.closePanel()
        store.open(agent: "s1")
        await shot("agent-marks")
        window.setContentSize(NSSize(width: 960, height: 600))
        store.route = .branches
        await shot("small-branches")
        store.open(agent: "s1", panel: .environment)
        await shot("small-environment")
        store.open(agent: "s1", panel: .bundles)
        await shot("small-bundles")
        store.route = .machine
        await shot("small-machine")
        window.setContentSize(NSSize(width: 1440, height: 900))
        store.closePanel()
        store.route = .inbox
        store.inboxSelection = "i1"
        await shot("ticket-attachment")
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("switchyard-tour-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let logs = folder.appendingPathComponent("gateway logs.zip")
        try? Data("invented".utf8).write(to: logs)
        func several() -> StartPlan {
            let plan = store.makeStartPlan(["i6", "i7", "i10"])
            for line in plan.lines { plan.setRepo(store.repos.first?.path ?? "", for: line.id); plan.setIncluded(true, for: line.id) }
            plan.setHost("buildbox", for: "i10")
            plan.files.takesBundles = true
            plan.files.add([logs.path])
            return plan
        }
        await sheet("start-several", StartAgentsSheet(plan: several()))
        await sheet("new-agent", NewAgentSheet())
        UserDefaults.standard.set("Agents", forKey: "settings.pane")
        store.route = .settings
        await shot("settings-agents")
        window.setContentSize(NSSize(width: 960, height: 600))
        store.route = .inbox
        await sheet("small-new-agent", NewAgentSheet())
        await sheet("small-start-several", StartAgentsSheet(plan: several()))
        UserDefaults.standard.set("General", forKey: "settings.pane")
        await model.terminals.endAll()
        exit(0)
    }
}
