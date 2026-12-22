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
        if let scenario = ProcessInfo.processInfo.environment["SWITCHYARD_SCENARIO"] {
            await Scenario.run(scenario, model: model, dir: dir)
            return
        }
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
                Step(name: "approval-warning-banner") { store.open(agent: "s3", tab: .info) },
                Step(name: "approval-warning-card") { store.open(agent: "s3", tab: .approvals) },
                Step(name: "plan-gate-running") { store.open(agent: "s10", tab: .plan) },
                Step(name: "consent-unreviewable") { store.open(agent: "s9") },
                Step(name: "project-consent") { store.open(agent: "s8") },
                Step(name: "agent-info-gaps") { store.open(agent: "s1", tab: .info) },
                Step(name: "agent-terminal-revisit") { store.open(agent: "s1") },
                Step(name: "skills-plugins") { store.route = .extensions },
                Step(name: "skills-plugin-detail") { store.route = .extensions; store.showSkillsSelection = "claude-plugin-typesafe" },
                // Skills & Plugins changes, in the order an owner would make them.
                Step(name: "ext-marketplaces-sheet") { store.route = .extensions; store.showMarketplacesSheet = true },
                Step(name: "ext-marketplace-added") { Task { _ = await store.addMarketplace(agent: .claude, source: "acme/plugins") } },
                Step(name: "ext-marketplace-removed") {
                    Task { if let m = store.marketplaces.first(where: { $0.source == "acme/plugins" }) { _ = await store.removeMarketplace(m) } }
                },
                Step(name: "ext-install-unknown-code") { store.showMarketplacesSheet = false; store.showInstallSheet = true; store.installCandidateId = "claude:claude-plugins-official:code-review"; store.confirmInstall = true },
                Step(name: "ext-install-lists-parts") { store.confirmInstall = false; store.installCandidateId = "claude:claude-plugins-official:frontend-design"; store.confirmInstall = true },
                Step(name: "ext-install-no-warning") { store.confirmInstall = false; store.installCandidateId = "codex:codex-community:terraform-tools"; store.confirmInstall = true },
                Step(name: "ext-install-done") {
                    store.confirmInstall = false; store.installCandidateId = "claude:claude-plugins-official:code-review"
                    Task { if let p = (try? await store.client.availablePlugins())?.first(where: { $0.name == "code-review" }) { _ = await store.installPlugin(p) }
                           store.showInstallSheet = false; store.installCandidateId = nil
                           store.showSkillsSelection = "claude-plugin-code-review" }
                },
                Step(name: "ext-updated") { Task { if let e = store.extensions.first(where: { $0.id == "claude-plugin-code-review" }) { _ = await store.updateExtension(e) } } },
                Step(name: "ext-removed") { Task { if let e = store.extensions.first(where: { $0.id == "claude-plugin-code-review" }) { _ = await store.removeExtension(e) }; store.showSkillsSelection = nil } },
                // The update banner in each state, shown without asking Core.
                Step(name: "update-available") { store.route = .inbox; store.previewUpdate(Self.sampleUpdate()) },
                Step(name: "update-downloading") { store.previewUpdate(Self.sampleUpdate(phase: .downloading, progress: 42)) },
                Step(name: "update-installing") { store.previewUpdate(Self.sampleUpdate(phase: .installing)) },
                Step(name: "update-failed") { store.previewUpdate(Self.sampleUpdate(error: "The password was not entered, so nothing was changed.")) },
                Step(name: "update-blocker") { store.previewUpdate(Self.sampleUpdate(blocker: "This is a developer build, so it cannot update itself. Install the release to get updates.")) },
                Step(name: "update-restarting") { store.previewUpdate(Self.sampleUpdate(phase: .installing), restarting: true) },
                Step(name: "update-updated") { store.previewUpdate(UpdateStatus(currentVersion: "0.2.0"), updatedTo: "0.2.0") },
                Step(name: "update-whats-new") { store.previewUpdate(Self.sampleUpdate()); store.showUpdateNotes = true },
                Step(name: "update-settings") { store.showUpdateNotes = false; pane("General"); store.route = .settings; store.previewUpdate(Self.sampleUpdate()) },
                Step(name: "update-cleared") { store.previewUpdate(nil); store.route = .inbox },
                Step(name: "hosts") { store.route = .hosts },
                Step(name: "settings-general") { pane("General"); store.route = .settings },
                Step(name: "settings-sources") { pane("Sources") },
                Step(name: "settings-policies") { pane("Policies") },
                Step(name: "settings-credentials") { pane("Credentials") },
                Step(name: "settings-agents") { pane("Agents"); store.route = .settings },
                Step(name: "failed-agent-program-missing") { store.open(agent: "s11") },
                // Empty and fresh-install states. Run the tour with FakeCore --empty for the no-sources, no-agents case.
                Step(name: "empty-agent-missing") { store.open(agent: "no-such-agent") },
                Step(name: "empty-inbox-no-match") { store.searchText = "zzzz"; store.route = .inbox },
                Step(name: "empty-skills-no-match") { store.route = .extensions },
                Step(name: "empty-search-cleared") { store.searchText = ""; store.route = .inbox },
                Step(name: "empty-brief") { store.open(agent: "s4", tab: .brief) },
                Step(name: "empty-plan") { store.open(agent: "s4", tab: .plan) },
                Step(name: "empty-diff") { store.open(agent: "s4", tab: .diff) },
                Step(name: "empty-approvals") { store.open(agent: "s4", tab: .approvals) },
                Step(name: "empty-rules") { store.open(agent: "s4", tab: .rules) },
                Step(name: "empty-info") { store.open(agent: "s4", tab: .info) },
                Step(name: "send-to-agent-sheet") { store.route = .inbox; store.sendItemId = "i6" },
                Step(name: "new-agent-sheet") { store.route = .inbox; store.showNewAgent = true },
            ]
        } else {
            steps = [Step(name: "disconnected") {}]
        }
        // SWITCHYARD_SNAPSHOT_ONLY=failed-agent,project-consent limits the tour to those steps.
        if let only = ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_ONLY"]?.split(separator: ",").map(String.init) {
            steps = steps.filter { only.contains($0.name) }
        } else if store.hasLoaded { await checkToolbar(store: store, into: dir) }
        for step in steps {
            step.apply()
            try? await Task.sleep(for: .milliseconds(1800))
            capture(name: step.name, into: dir)
            if case .agent(let id) = store.route, store.tab == .terminal {
                let v = model.terminals.terminal(for: id).view
                let line = "\(step.name): terminal frame \(v.frame) in superview bounds \(v.superview?.bounds ?? .zero), window \(v.window?.frame.size ?? .zero)\n"
                if let h = FileHandle(forWritingAtPath: "\(dir)/terminal-frames.txt") ?? { FileManager.default.createFile(atPath: "\(dir)/terminal-frames.txt", contents: nil); return FileHandle(forWritingAtPath: "\(dir)/terminal-frames.txt") }() {
                    h.seekToEndOfFile(); h.write(Data(line.utf8)); try? h.close()
                }
            }
            if store.sendItemId != nil { store.sendItemId = nil; try? await Task.sleep(for: .milliseconds(400)) }
            if store.showNewAgent { store.showNewAgent = false; try? await Task.sleep(for: .milliseconds(400)) }
        }
        if store.hasLoaded {
            let host = NSHostingView(rootView: MenuBarView().environment(model).environment(store).background(Color(nsColor: .windowBackgroundColor)))
            let size = host.fittingSize
            host.frame = NSRect(origin: .zero, size: size)
            let window = NSWindow(contentRect: host.frame, styleMask: [.borderless], backing: .buffered, defer: false)
            window.contentView = host
            host.layoutSubtreeIfNeeded()
            try? await Task.sleep(for: .milliseconds(500))
            write(host, to: "\(dir)/menubar-popover.png")
        }
        NSApp.terminate(nil)
    }

    private static func sampleUpdate(phase: UpdatePhase = .idle, progress: Int? = nil, error: String? = nil, blocker: String? = nil) -> UpdateStatus {
        UpdateStatus(currentVersion: "0.1.0", phase: phase,
                     available: AvailableUpdate(version: "0.2.0", notes: "## What's new\n\n- Switchyard can **update itself** from the app.\n- Approvals show what an agent is about to run.\n- A [link](https://example.com/untrusted) in the notes stays plain text.\n\n## Fixes\n\n- The terminal keeps its place after a reconnect.",
                                                url: "https://github.com/acme/switchyard/releases/tag/v0.2.0", size: 48_500_000),
                     progress: progress, error: error, blocker: blocker, lastChecked: Date().addingTimeInterval(-3600))
    }

    /// Dumps the toolbar and exercises search, the New agent button and Command-N.
    private static func checkToolbar(store: AppStore, into dir: String) async {
        guard let window = NSApp.windows.first(where: { $0.toolbar != nil && $0.isVisible }) else {
            try? "no window with a toolbar\n".write(toFile: "\(dir)/toolbar-check.txt", atomically: true, encoding: .utf8); return
        }
        var out = ""
        let items = window.toolbar?.items ?? []
        for i in items { out += "item id=\(i.itemIdentifier.rawValue) label=\"\(i.label)\" class=\(type(of: i)) enabled=\(i.isEnabled)\n" }

        // Search field: type into the real field editor so SwiftUI sees the change.
        if let search = items.compactMap({ $0 as? NSSearchToolbarItem }).first {
            out += "search field present, placeholder=\"\(search.searchField.placeholderString ?? "")\"\n"
            window.makeFirstResponder(search.searchField)
            (search.searchField.currentEditor() as? NSTextView)?.insertText("jenkins", replacementRange: NSRange(location: NSNotFound, length: 0))
            try? await Task.sleep(for: .milliseconds(500))
            out += "after typing 'jenkins': store.searchText=\"\(store.searchText)\", waiting agents=\(store.agents(in: .waitingOnMe).count), running agents=\(store.agents(in: .running).count)\n"
            search.searchField.stringValue = ""
            (search.searchField.currentEditor() as? NSTextView)?.string = ""
            store.searchText = ""
            window.makeFirstResponder(nil)
        } else { out += "NO search toolbar item\n" }

        // New agent button, pressed through accessibility.
        store.showNewAgent = false
        if let item = items.first(where: { $0.label.lowercased().contains("new agent") }), let view = item.view {
            out += "New agent item view accessibility tree:\n" + axDump(view, depth: 1)
            if let button = findButton(in: view, label: "New agent") {
                out += "pressing AX button role=\(button.accessibilityRole()?.rawValue ?? "?") label=\(button.accessibilityLabel() ?? "?")\n"
                _ = button.accessibilityPerformPress()
                try? await Task.sleep(for: .milliseconds(500))
                out += "after pressing New agent: showNewAgent=\(store.showNewAgent)\n"
            } else {
                // The toolbar item exposes only a group, so click its centre with real mouse events.
                let centre = view.convert(NSPoint(x: view.bounds.midX, y: view.bounds.midY), to: nil)
                out += "no AX button; clicking at \(centre) in window\n"
                for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                    if let ev = NSEvent.mouseEvent(with: type, location: centre, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                   windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1) {
                        window.sendEvent(ev)
                    }
                    try? await Task.sleep(for: .milliseconds(80))
                }
                try? await Task.sleep(for: .milliseconds(500))
                out += "after clicking New agent: showNewAgent=\(store.showNewAgent)\n"
            }
        } else { out += "NO New agent toolbar item\n" }
        store.showNewAgent = false
        try? await Task.sleep(for: .milliseconds(400))

        // Command-N through the main menu.
        let menuItem = NSApp.mainMenu?.items.flatMap { $0.submenu?.items ?? [] }.first { $0.title == "New Agent" }
        out += "menu item 'New Agent': key=\"\(menuItem?.keyEquivalent ?? "none")\" mask=\(menuItem?.keyEquivalentModifierMask.rawValue ?? 0) enabled=\(menuItem?.isEnabled ?? false)\n"
        if let ev = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: .command, timestamp: 0, windowNumber: window.windowNumber,
                                     context: nil, characters: "n", charactersIgnoringModifiers: "n", isARepeat: false, keyCode: 45) {
            let handled = NSApp.mainMenu?.performKeyEquivalent(with: ev) ?? false
            try? await Task.sleep(for: .milliseconds(400))
            out += "Command-N handled=\(handled) showNewAgent=\(store.showNewAgent)\n"
        }
        store.showNewAgent = false
        try? await Task.sleep(for: .milliseconds(400))
        try? out.write(toFile: "\(dir)/toolbar-check.txt", atomically: true, encoding: .utf8)
    }

    private static func axDump(_ element: Any, depth: Int) -> String {
        guard let ax = element as? NSAccessibilityProtocol else { return "" }
        var out = String(repeating: "  ", count: depth) + "\(ax.accessibilityRole()?.rawValue ?? "?") \"\(ax.accessibilityLabel() ?? "")\"\n"
        if depth < 6 { for c in ax.accessibilityChildren() ?? [] { out += axDump(c, depth: depth + 1) } }
        return out
    }

    private static func findButton(in root: Any, label: String) -> NSAccessibilityProtocol? {
        guard let ax = root as? NSAccessibilityProtocol else { return nil }
        if ax.accessibilityRole() == .button, (ax.accessibilityLabel() ?? "").contains(label) { return ax }
        for c in ax.accessibilityChildren() ?? [] { if let f = findButton(in: c, label: label) { return f } }
        return nil
    }

    static func capture(name: String, into dir: String) {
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
