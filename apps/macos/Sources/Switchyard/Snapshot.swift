import AppKit
import SwiftUI
import SwitchyardKit

/// Development aid: with SWITCHYARD_SNAPSHOT_DIR set, the app walks through its screens, writes a
/// PNG of the window for each one (no screen-recording permission needed) and quits.
@MainActor
enum Snapshotter {
    static var directory: String? { ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DIR"] }

    static func run(model: AppModel) async {
        guard let dir = directory else { return }
        let store = model.store
        if ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_DARK"] == "1" { NSApp.appearance = NSAppearance(named: .darkAqua) }
        else { NSApp.appearance = NSAppearance(named: .aqua) }
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        // Wait for the first load (or give up and capture the disconnected state).
        for _ in 0..<50 where !store.hasLoaded { try? await Task.sleep(for: .milliseconds(100)) }
        try? await Task.sleep(for: .seconds(1))

        struct Step { let name: String; let apply: @MainActor () -> Void }
        let pane = { (name: String) in UserDefaults.standard.set(name, forKey: "settings.pane") }
        var steps: [Step] = []
        if store.hasLoaded {
            steps = [
                Step(name: "inbox") { store.route = .inbox },
                Step(name: "agent-terminal-approval") { store.open(agent: "s1") },
                Step(name: "agent-plan") { store.open(agent: "s2", tab: .plan) },
                Step(name: "agent-diff") { store.open(agent: "s1", tab: .diff) },
                Step(name: "agent-approvals") { store.open(agent: "s1", tab: .approvals) },
                Step(name: "agent-rules") { store.open(agent: "s1", tab: .rules) },
                Step(name: "agent-info") { store.open(agent: "s1", tab: .info) },
                Step(name: "agent-brief") { store.open(agent: "s1", tab: .brief) },
                Step(name: "scratch-terminal") { store.open(agent: "s4") },
                Step(name: "failed-agent") { store.open(agent: "s7") },
                Step(name: "agent-terminal-revisit") { store.open(agent: "s1") },
                Step(name: "hosts") { store.route = .hosts },
                Step(name: "settings-general") { pane("General"); store.route = .settings },
                Step(name: "settings-sources") { pane("Sources") },
                Step(name: "settings-policies") { pane("Policies") },
                Step(name: "settings-credentials") { pane("Credentials") },
                Step(name: "settings-agents") { pane("Agents") },
                Step(name: "new-agent-sheet") { store.route = .inbox; store.showNewAgent = true },
            ]
        } else {
            steps = [Step(name: "disconnected") {}]
        }
        for step in steps {
            step.apply()
            try? await Task.sleep(for: .milliseconds(1800))
            capture(name: step.name, into: dir)
            if store.showNewAgent { store.showNewAgent = false; try? await Task.sleep(for: .milliseconds(400)) }
        }
        NSApp.terminate(nil)
    }

    private static func capture(name: String, into dir: String) {
        guard let window = NSApp.windows.first(where: { $0.contentView != nil && $0.isVisible && !($0 is NSPanel) && $0.title != "" }) else { return }
        write(window.contentView!, to: "\(dir)/\(name).png")
        if let sheet = window.attachedSheet?.contentView { write(sheet, to: "\(dir)/\(name)-sheet.png") }
    }

    private static func write(_ view: NSView, to path: String) {
        guard let rep = view.bitmapImageRepForCachingDisplay(in: view.bounds) else { return }
        // The window background is drawn by the window server, so paint it first.
        if let ctx = NSGraphicsContext(bitmapImageRep: rep) {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = ctx
            view.effectiveAppearance.performAsCurrentDrawingAppearance {
                NSColor.windowBackgroundColor.setFill()
                NSRect(x: 0, y: 0, width: rep.pixelsWide, height: rep.pixelsHigh).fill()
            }
            NSGraphicsContext.restoreGraphicsState()
        }
        view.cacheDisplay(in: view.bounds, to: rep)
        if let data = rep.representation(using: .png, properties: [:]) { try? data.write(to: URL(fileURLWithPath: path)) }
    }
}
