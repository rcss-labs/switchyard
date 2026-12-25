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
        // SWITCHYARD_SNAPSHOT_SIZE=2500x1300 sets the size of the window's content before the tour.
        if let size = ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_SIZE"]?.split(separator: "x").compactMap({ Double($0) }), size.count == 2 {
            NSApp.windows.first { $0.title != "" }?.setContentSize(NSSize(width: size[0], height: size[1]))
        }
        // Wait for the first load (or give up and capture the disconnected state).
        for _ in 0..<50 where !store.hasLoaded { try? await Task.sleep(for: .milliseconds(100)) }
        try? await Task.sleep(for: .seconds(1))

        struct Step { let name: String; let apply: @MainActor () -> Void }
        let pane = { (name: String) in UserDefaults.standard.set(name, forKey: "settings.pane") }
        var steps: [Step] = []
        if store.hasLoaded {
            steps = [
                Step(name: "inbox") { store.route = .inbox },
                Step(name: "agent-terminal-waiting") { if store.directTerminal { model.terminals.start("s1") }; store.open(agent: "s1") },
                Step(name: "agent-diff") { store.open(agent: "s1", panel: .diff) },
                Step(name: "agent-rules") { store.open(agent: "s1", panel: .rules) },
                Step(name: "agent-info") { store.open(agent: "s1", panel: .info) },
                Step(name: "agent-brief") { store.open(agent: "s1", panel: .brief) },
                // The workers of one agent: five boxes and more, a box's details, filled, alone, many, folded, not understood.
                Step(name: "agent-workers") { store.open(agent: "s1", panel: .workers) },
                Step(name: "agent-workers-details") { store.workers.select("a1") },
                Step(name: "agent-workers-filled") { store.workers.select(nil); store.toggleFill() },
                Step(name: "agent-workers-alone") { store.open(agent: "s4", panel: .workers) },
                Step(name: "agent-workers-many") { store.open(agent: "s3", panel: .workers) },
                Step(name: "agent-workers-many-details") { store.workers.select("w3") },
                Step(name: "agent-workers-many-filled") { store.workers.select(nil); store.toggleFill() },
                Step(name: "agent-workers-folded") { store.open(agent: "s5", panel: .workers) },
                Step(name: "agent-workers-thousand") { store.open(agent: "s15", panel: .workers) },
                Step(name: "agent-workers-unsupported") { store.open(agent: "s2", panel: .workers) },
                Step(name: "scratch-terminal") { store.open(agent: "s4") },
                Step(name: "failed-agent") { store.open(agent: "s7") },
                // An agent without a terminal: the card stays usable beside an open panel.
                Step(name: "failed-agent-info") { store.open(agent: "s7", panel: .info) },
                // Removing finished agents: the header button of a done agent, then the one question asked first.
                Step(name: "done-agent-remove") { store.open(agent: "s12") },
                Step(name: "remove-confirmation") { store.requestRemoval(of: ["s12"], folderExists: { _ in true }) },
                Step(name: "remove-confirmation-closed") { store.cancelRemoval() },
                Step(name: "remove-all-confirmation") { store.requestRemoval(of: store.finishedAgentIDs, folderExists: { _ in true }) },
                Step(name: "confirmation-drive") { store.open(agent: "s12") },
                Step(name: "remove-reset") { store.cancelRemoval(); store.route = .inbox },
                Step(name: "agent-terminal-revisit") { store.open(agent: "s1") },
                Step(name: "usage") { store.route = .usage },
                Step(name: "usage-tokens") { store.usage.metric = .tokens; store.usage.grouping = .model },
                Step(name: "usage-reset") { store.usage.metric = .cost; store.usage.grouping = .agent; store.route = .usage },
                Step(name: "machine") { store.machine.period = .hour; store.route = .machine },
                Step(name: "machine-today") { store.machine.period = .day },
                Step(name: "machine-container") { store.machine.period = .hour; store.machine.selectContainer("a81d55e0c9f2") },
                Step(name: "machine-reset") { store.machine.period = .hour; store.machine.selectAgent(nil) },
                Step(name: "tool-files") { store.toolsSection = .files; store.route = .extensions },
                Step(name: "tool-files-unsaved") { store.toolFiles.text += "\n- A new rule\n" },
                Step(name: "tool-files-conflict") {
                    // Another program changes the file (a second save with the revision that was read), then the open editor saves.
                    Task {
                        if let c = store.toolFiles.current { _ = try? await store.client.saveToolFile(c.file.id, content: "# Edited elsewhere\n", revision: c.revision) }
                        _ = await store.toolFiles.save()
                    }
                },
                Step(name: "tool-files-settings") { Task { await store.toolFiles.reloadAfterConflict(); await store.toolFiles.select("claude-settings"); store.toolFiles.text = "{ broken"; _ = await store.toolFiles.save() } },
                Step(name: "tool-files-reset") { store.toolFiles.revert(); Task { await store.toolFiles.select("claude-memory") } },
                Step(name: "tool-list") { store.toolsSection = .skills; store.route = .extensions; store.showSkillsSelection = "claude-plugin-typesafe" },
                Step(name: "skills-plugins") { store.showSkillsSelection = nil; store.route = .extensions },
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
                Step(name: "settings-credentials") { pane("Credentials") },
                Step(name: "settings-agents") { pane("Agents"); store.route = .settings },
                Step(name: "failed-agent-program-missing") { store.open(agent: "s11") },
                // Empty and fresh-install states. Run the tour with FakeCore --empty for the no-sources, no-agents case.
                Step(name: "empty-agent-missing") { store.open(agent: "no-such-agent") },
                Step(name: "empty-inbox-no-match") { store.searchText = "zzzz"; store.route = .inbox },
                Step(name: "empty-skills-no-match") { store.route = .extensions },
                Step(name: "empty-search-cleared") { store.searchText = ""; store.route = .inbox },
                Step(name: "empty-brief") { store.open(agent: "s4", panel: .brief) },
                Step(name: "empty-diff") { store.open(agent: "s4", panel: .diff) },
                Step(name: "empty-rules") { store.open(agent: "s4", panel: .rules) },
                Step(name: "empty-info") { store.open(agent: "s4", panel: .info) },
                Step(name: "send-to-agent-sheet") { store.route = .inbox; store.sendItemId = "i6" },
                // The suggestion in each state: found (two other repositories), not sure, still looking, a problem.
                Step(name: "suggest-unsure") { store.sendItemId = "i7" },
                Step(name: "suggest-looking") { store.sendItemId = "i8" },
                Step(name: "suggest-nothing") { store.sendItemId = "i9" },
                Step(name: "new-agent-sheet") { store.route = .inbox; store.showNewAgent = true },
            ]
            if store.directTerminal {
                // Each state of the terminal area, with a throwaway fake `yard run`.
                steps += [
                    Step(name: "direct-terminal-asks") { model.terminals.start("d1"); store.open(agent: "d1") },
                    Step(name: "direct-elsewhere") { store.open(agent: "d2") },
                    Step(name: "direct-interrupted") { store.open(agent: "d3") },
                    Step(name: "direct-interrupted-banner") { store.open(agent: "d3", panel: .info) },
                    Step(name: "direct-asleep") { store.open(agent: "d4") },
                ]
            }
            // Every kind of question of the orange bar (FakeCore --direct --questions).
            if store.session("q-command") != nil {
                func shown(_ name: String, _ id: String, open: Bool = true, then: @escaping @MainActor () -> Void = {}) -> Step {
                    Step(name: name) {
                        if store.session(id)?.terminal != .elsewhere { model.terminals.start(id) }
                        store.closeQuestion()
                        store.open(agent: id)
                        // After the terminal has drawn and has the keyboard.
                        Task {
                            try? await Task.sleep(for: .milliseconds(700))
                            if open { store.toggleQuestion() }
                            then()
                        }
                    }
                }
                steps += [
                    shown("question-command", "q-command"),
                    shown("question-edit", "q-edit"),
                    shown("question-choice", "q-choice"),
                    shown("question-choices", "q-choices") {
                        var draft = AnswerDraft()
                        draft.pick("eu-west-1", question: 0, multi: false)
                        draft.pick("CloudWatch alarms", question: 1, multi: true)
                        draft.pick("Daily backups", question: 1, multi: true)
                        store.questions.setDraft(draft, "q-choices", "q2c")
                    },
                    shown("question-plan", "q-plan"),
                    shown("question-message", "q-message"),
                    shown("question-finished-closed", "q-finished", open: false),
                    shown("question-finished-open", "q-finished"),
                    shown("question-long", "q-long"),
                    shown("question-one-of-three", "q-many"),
                    shown("question-failed", "q-failed") { Task { await store.answer(.yes(auto: false), session: "q-failed", question: store.ask(for: "q-failed")?.key ?? "") } },
                    shown("question-elsewhere", "q-elsewhere"),
                    shown("question-command-closed", "q-command", open: false),
                ]
            }
            // The timeline (FakeCore --timeline).
            if store.timeline.supported {
                steps.append(Step(name: "timeline") { store.closeQuestion(); store.route = .timeline })
            }
        } else {
            steps = [Step(name: "disconnected") {}]
        }
        // SWITCHYARD_SNAPSHOT_ONLY=failed-agent,usage limits the tour to those steps.
        if let only = ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_ONLY"]?.split(separator: ",").map(String.init) {
            steps = steps.filter { only.contains($0.name) }
        } else if store.hasLoaded {
            await checkToolbar(store: store, into: dir)
            await checkPanels(model: model, into: dir)
        }
        // The full tour checks it above; this is for a tour of a few steps.
        if ProcessInfo.processInfo.environment["SWITCHYARD_SNAPSHOT_PANEL_CHECK"] == "1" { await checkPanels(model: model, into: dir) }
        for step in steps {
            step.apply()
            try? await Task.sleep(for: .milliseconds(1800))
            // A very large answer takes longer to read than the fixed pause; wait for it, and say how long it took.
            let began = Date()
            while store.machine.phase == .loading, Date().timeIntervalSince(began) < 30 { try? await Task.sleep(for: .milliseconds(100)) }
            if Date().timeIntervalSince(began) > 0.2 { FileHandle.standardError.write(Data("step \(step.name) waited \(Date().timeIntervalSince(began))s for data\n".utf8)) }
            capture(name: step.name, into: dir)
            if step.name == "confirmation-drive" { await Self.driveConfirmations(store: store, into: dir) }
            if case .agent(let id) = store.route, let v = model.terminals.existing(id)?.view {
                let line = "\(step.name): panel \(store.panel?.rawValue ?? "closed"), terminal frame \(v.frame) in superview bounds \(v.superview?.bounds ?? .zero), window \(v.window?.frame.size ?? .zero)\n"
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
        store.toolFiles.revert()   // quitting asks about unsaved edits
        // And about working agents, which nobody is there to answer: close what was opened and go.
        await model.terminals.endAll()
        AppQuit.phase = .ready
        AppQuit.request()
    }

    /// Opens each panel over one agent's terminal and writes whether the terminal kept its place and size.
    private static func checkPanels(model: AppModel, into dir: String) async {
        let store = model.store
        guard store.directTerminal else { return }
        model.terminals.start("s1")
        store.open(agent: "s1")
        try? await Task.sleep(for: .seconds(2))
        guard let view = model.terminals.existing("s1")?.view, view.window != nil else {
            try? "no terminal on screen\n".write(toFile: "\(dir)/panel-check.txt", atomically: true, encoding: .utf8); return
        }
        func size() -> String { "frame \(view.convert(view.bounds, to: nil)), \(view.grid.columns)x\(view.grid.rows) characters" }
        let closed = size()
        var out = "closed: \(closed)\n"
        func check(_ name: String) async {
            try? await Task.sleep(for: .milliseconds(700))
            out += "\(size() == closed ? "PASS" : "FAIL") \(name): \(size())\n"
        }
        for panel in AgentPanel.allCases {
            store.open(agent: "s1", panel: panel)
            await check(panel.rawValue)
        }
        store.open(agent: "s1", panel: .workers)
        store.toggleFill()
        await check("workers filled")
        store.closePanel()
        await check("closed again")
        // The orange dropdown, short and as tall as it can get.
        for id in ["s1", "q-long"] where store.session(id) != nil {
            model.terminals.start(id)
            store.open(agent: id)
            try? await Task.sleep(for: .seconds(1))
            guard let shown = model.terminals.existing(id)?.view, shown.window != nil else { out += "FAIL no terminal of \(id)\n"; continue }
            func now() -> String { "frame \(shown.convert(shown.bounds, to: nil)), \(shown.grid.columns)x\(shown.grid.rows) characters" }
            let before = now()
            for (name, act) in [("open", { store.toggleQuestion() }), ("closed", { store.closeQuestion() })] {
                act()
                try? await Task.sleep(for: .milliseconds(700))
                out += "\(now() == before ? "PASS" : "FAIL") question of \(id) \(name): \(now())\n"
            }
        }
        try? out.write(toFile: "\(dir)/panel-check.txt", atomically: true, encoding: .utf8)
    }

    /// Presses the buttons of the removal question in this app's own window with performClick, and closes it from code,
    /// then writes what happened to the agent. Nothing is sent to any other app.
    private static func driveConfirmations(store: AppStore, into dir: String) async {
        var out = ""
        func settle() async { try? await Task.sleep(for: .milliseconds(700)) }
        func asked(_ label: String) { out += "\(label): question showing=\(SheetPresenter.current?.window.sheetParent != nil) s12 on list=\(store.session("s12") != nil)\n" }
        func ask() async { store.requestRemoval(of: ["s12"], folderExists: { _ in true }); await settle() }
        func press(_ index: Int) { SheetPresenter.current?.buttons[index].performClick(nil) }

        await ask(); asked("1 asked")
        press(1); await settle(); asked("2 after Cancel")
        await ask(); store.cancelRemoval(); await settle(); asked("3 after closing it from code")
        await ask()
        if let alert = SheetPresenter.current, let cancel = alert.buttons.last,
           let escape = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 0, windowNumber: alert.window.windowNumber, context: nil, characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53) {
            _ = cancel.performKeyEquivalent(with: escape)
        }
        await settle(); asked("4 after Escape")
        await ask(); store.requestRemoval(of: ["s6", "s12"], folderExists: { _ in true }); await settle(); asked("5 replaced by a request for two")
        press(0); await settle()
        out += "6 after the button: s12 on list=\(store.session("s12") != nil) s6 on list=\(store.session("s6") != nil)\n"
        try? out.write(toFile: "\(dir)/confirmation-drive.txt", atomically: true, encoding: .utf8)
    }

    private static func sampleUpdate(phase: UpdatePhase = .idle, progress: Int? = nil, error: String? = nil, blocker: String? = nil) -> UpdateStatus {
        UpdateStatus(currentVersion: "0.1.0", phase: phase,
                     available: AvailableUpdate(version: "0.2.0", notes: "## What's new\n\n- Switchyard can **update itself** from the app.\n- Faster startup.\n- A [link](https://example.com/untrusted) in the notes stays plain text.\n\n## Fixes\n\n- The terminal keeps its place after a reconnect.",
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
        shoot(window, to: "\(dir)/\(name).png")
        if let sheet = window.attachedSheet?.contentView { write(sheet, to: "\(dir)/\(name)-sheet.png") }
    }

    /// This app's own window as the window server draws it, so it shows the current system look.
    static func shoot(_ window: NSWindow, to path: String) {
        typealias F = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { print("no symbol"); return }
        guard let image = unsafeBitCast(sym, to: F.self)(.null, 8, UInt32(window.windowNumber), 1)?.takeRetainedValue() else { print("no image"); return }
        if let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) { try? data.write(to: URL(fileURLWithPath: path)) }
    }

    /// A popover is a window of its own: it is drawn over the picture of the window it belongs to.
    /// The system keeps a popover on a screen, and these windows are on none: `at` is where the owner sees it, from
    /// the top left of the window's picture.
    static func shootWithPopovers(_ window: NSWindow, to path: String, at place: CGPoint? = nil) {
        typealias F = @convention(c) (CGRect, UInt32, UInt32, UInt32) -> Unmanaged<CGImage>?
        guard let sym = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "CGWindowListCreateImage") else { print("no symbol"); return }
        let capture = { (w: NSWindow) in unsafeBitCast(sym, to: F.self)(.null, 8, UInt32(w.windowNumber), 1)?.takeRetainedValue() }
        guard let base = capture(window) else { print("no image"); return }
        let scale = CGFloat(base.width) / window.frame.width
        guard let context = CGContext(data: nil, width: base.width, height: base.height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
        context.draw(base, in: CGRect(x: 0, y: 0, width: base.width, height: base.height))
        for child in window.childWindows ?? [] where child.isVisible {
            guard let image = capture(child) else { continue }
            var frame = child.frame
            if let place { frame.origin = CGPoint(x: window.frame.minX + place.x, y: window.frame.maxY - place.y - frame.height) }
            context.draw(image, in: CGRect(x: (frame.minX - window.frame.minX) * scale, y: (frame.minY - window.frame.minY) * scale,
                                           width: CGFloat(image.width), height: CGFloat(image.height)))
        }
        guard let image = context.makeImage(), let data = NSBitmapImageRep(cgImage: image).representation(using: .png, properties: [:]) else { return }
        try? data.write(to: URL(fileURLWithPath: path))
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
