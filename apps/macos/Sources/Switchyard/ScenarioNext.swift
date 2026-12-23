import AppKit
import SwiftUI
import SwitchyardKit

/// Pictures of what 0.1.12 adds, against the fake Core with --next: progress, the ticket check, what agents should
/// know, files. scripts/shoot-inbox.sh runs it with SCENARIO=next. The window lies outside every screen.
@MainActor
enum NextTour {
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

        store.open(agent: "s3", panel: .info)
        await shot("progress")
        store.open(agent: "s15", panel: .info)
        await shot("progress-long-list")
        store.route = .inbox
        store.inboxSelection = "i6"
        await shot("ready-two-missing")
        store.inboxSelection = "i10"
        await shot("ready-cannot-ask")
        store.inboxSelection = "i7"
        await shot("ready")
        if let project = store.teachProjects.first(where: { $0.hasSuffix("/infra") }) {
            await store.teach.open(project)
            await wait()
            await shot("agents-should-know")
            store.teach.shown = nil
            await wait(0.6)
        }
        // Files: invented ones, in a folder of this run.
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("switchyard-tour-\(UUID().uuidString)")
        defer { try? FileManager.default.removeItem(at: folder) }
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let log = folder.appendingPathComponent("gateway.log")
        try? String(repeating: "port allocation failed\n", count: 212).write(to: log, atomically: true, encoding: .utf8)
        let picture = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 390, pixelsHigh: 844, bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true,
                                       isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0)?.representation(using: .png, properties: [:])
        let screen = folder.appendingPathComponent("login screen.png")
        try? picture?.write(to: screen)
        let big = folder.appendingPathComponent("core dump.bin")
        FileManager.default.createFile(atPath: big.path, contents: nil)
        try? FileHandle(forWritingTo: big).truncate(atOffset: UInt64(AttachedFiles.maxFileBytes + 1))

        let plan = store.makeStartPlan(["i6", "i7", "i10"])
        for line in plan.lines { plan.setRepo(store.repos.first?.path ?? "", for: line.id) }
        plan.files.add([screen.path, log.path])
        let sheet = NSWindow(contentViewController: NSHostingController(rootView: StartAgentsSheet(plan: plan).environment(store).environment(model)))
        window.beginSheet(sheet) { _ in }
        await shot("start-three-with-files")
        window.endSheet(sheet)
        await wait(0.6)

        let files = AttachedFiles()
        files.add([screen.path, log.path, big.path])
        let chips = NSWindow(contentViewController: NSHostingController(rootView: AttachmentsField(files: files).padding(16).frame(width: 520)))
        window.beginSheet(chips) { _ in }
        await shot("files-chips")
        window.endSheet(chips)
        await wait(0.6)
        store.showNewAgent = true
        await shot("new-agent")
        store.showNewAgent = false
        await wait(0.6)

        UserDefaults.standard.set("Agents", forKey: "settings.pane")
        store.route = .settings
        await shot("settings-agents")
        UserDefaults.standard.set("General", forKey: "settings.pane")
        await shot("settings-general")
        // A quit would ask about the running agents, and this run has nobody to answer: its own terminals are
        // ended and the run leaves.
        await model.terminals.endAll()
        exit(0)
    }
}
