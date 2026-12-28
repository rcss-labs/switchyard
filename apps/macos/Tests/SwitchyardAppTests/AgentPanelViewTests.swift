import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The panel over the terminal, in the real window, with real events through this process's own queue.
@MainActor @Suite(.serialized) struct AgentPanelViewTests {
    @MainActor private struct Shown {
        let model: AppModel
        let window: NSWindow
        let terminal: GhosttyTerminalView
        var store: AppStore { model.store }
        let server: FakeCoreServer
        var workerCalls: Int { server.receivedMethods.filter { $0 == "sessions.workers" }.count }
        /// The terminal in the window's coordinates.
        var frame: NSRect { terminal.convert(terminal.bounds, to: nil) }
        /// Inside every panel, and left of all of them.
        var covered: NSPoint { NSPoint(x: frame.maxX - 100, y: frame.midY) }
        var uncovered: NSPoint { NSPoint(x: frame.minX + 30, y: frame.midY) }

        func hitsTerminal(_ point: NSPoint) -> Bool {
            let content = window.contentView!
            return content.hitTest(content.superview!.convert(point, from: nil))?.isDescendant(of: terminal) ?? false
        }

        func settle() async throws { try await Task.sleep(for: .milliseconds(450)) }

        /// Dispatches an event as the running app does, so that event monitors see it first.
        func send(_ event: NSEvent) async throws {
            NSApp.sendEvent(event)
            try await settle()
        }

        func click(_ point: NSPoint) async throws {
            for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
                try await send(try #require(NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                              windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)))
            }
        }

        func escape() async throws {
            try await send(try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                         windowNumber: window.windowNumber, context: nil, characters: "\u{1b}",
                                                         charactersIgnoringModifiers: "\u{1b}", isARepeat: false, keyCode: 53)))
        }
    }

    private func withTerminal(_ body: (Shown) async throws -> Void) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-panel-\(getpid()).sock")
        server.state.enableDirectTerminals()
        try server.start(); defer { server.stop() }
        let yard = NSTemporaryDirectory() + "sy-panel-yard-\(getpid())"
        try "#!/bin/sh\nexec sleep 60\n".write(toFile: yard, atomically: true, encoding: .utf8)
        chmod(yard, 0o755)
        defer { try? FileManager.default.removeItem(atPath: yard) }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoNotifier())
        let registry = TerminalRegistry()
        registry.locateYard = { yard }
        registry.clientId = "c"
        let model = AppModel(store: store, terminals: registry)
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let window = UnconstrainedWindow(contentRect: NSRect(x: 0, y: 0, width: 1300, height: 800), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: RootView().environment(store).environment(model))
        window.setContentSize(NSSize(width: 1300, height: 800))
        window.orderFrontRegardless()
        // Far outside every screen: the owner must not see it.
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.orderOut(nil) }
        do {
            store.open(agent: "s1")
            model.terminals.start("s1")
            let terminal = try #require(model.terminals.existing("s1")).view
            for _ in 0..<100 where window.firstResponder !== terminal { try await Task.sleep(for: .milliseconds(50)) }
            try await Task.sleep(for: .milliseconds(500))
            try await body(Shown(model: model, window: window, terminal: terminal, server: server))
        } catch { await registry.endAll(); throw error }
        await registry.endAll()
    }

    @Test func aPanelCoversTheTerminalAndNeverResizesIt() async throws {
        try await withTerminal { shown in
            let frame = shown.frame, grid = shown.terminal.grid
            #expect(frame.width > 800, "the terminal is shown: \(frame)")
            #expect(shown.hitsTerminal(shown.covered))
            for panel in AgentPanel.allCases + [.diff, .brief] {
                shown.store.open(agent: "s1", panel: panel)
                try await shown.settle()
                #expect(shown.frame == frame && shown.terminal.grid == grid, "\(panel)")
                #expect(!shown.hitsTerminal(shown.covered), "\(panel) covers the right side")
                #expect(shown.hitsTerminal(shown.uncovered), "\(panel) leaves the left side to the terminal")
                #expect(shown.window.firstResponder === shown.terminal, "\(panel) takes no keyboard by opening")
            }
            shown.store.closePanel()
            try await shown.settle()
            #expect(shown.frame == frame && shown.terminal.grid == grid)
            #expect(shown.hitsTerminal(shown.covered))
        }
    }

    @Test func theWorkersPanelFillsTheAreaAndAsksOnlyWhileOpen() async throws {
        try await withTerminal { shown in
            let frame = shown.frame, grid = shown.terminal.grid
            #expect(shown.workerCalls == 0)
            shown.store.toggle(.workers)
            try await shown.settle()
            #expect(shown.workerCalls >= 1)
            shown.store.toggleFill()
            try await shown.settle()
            #expect(shown.frame == frame && shown.terminal.grid == grid, "filled")
            #expect(!shown.hitsTerminal(shown.uncovered), "filled, it covers all of the terminal")
            // A click at the far left is inside the filled panel, so it does not close it.
            try await shown.click(shown.uncovered)
            #expect(shown.store.panel == .workers)
            // Escape closes the details first, then the panel.
            shown.store.workers.select("a1")
            try await shown.settle()
            try await shown.escape()
            #expect(shown.store.workers.selected == nil && shown.store.panel == .workers)
            try await shown.escape()
            #expect(shown.store.panel == nil)
            try await shown.settle()
            let calls = shown.workerCalls
            try await Task.sleep(for: .milliseconds(2500))
            #expect(shown.workerCalls == calls, "closed, it asks nothing")
            #expect(shown.frame == frame && shown.terminal.grid == grid)
        }
    }

    @Test func escapeClosesThePanelOnlyWhileTheKeyboardIsInIt() async throws {
        try await withTerminal { shown in
            shown.store.toggle(.info)
            try await shown.settle()
            try await shown.escape()
            #expect(shown.store.panel == .info, "Escape in the terminal is the agent's")

            // A click in the panel takes the keyboard there. Its lower part has nothing to press.
            try await shown.click(NSPoint(x: shown.covered.x, y: shown.frame.minY + 4))
            #expect(shown.store.panel == .info)
            #expect(shown.window.firstResponder !== shown.terminal)
            try await shown.escape()
            #expect(shown.store.panel == nil)
            #expect(shown.window.firstResponder === shown.terminal)
        }
    }

    @Test func aClickOnTheTerminalClosesThePanel() async throws {
        try await withTerminal { shown in
            shown.store.toggle(.brief)
            try await shown.settle()
            try await shown.click(shown.uncovered)
            #expect(shown.store.panel == nil)
            #expect(shown.window.firstResponder === shown.terminal)
        }
    }
}

/// AppKit would cut it down to the screen, 1024 points wide on the CI machine: there a 720 point panel leaves no
/// terminal to its left, and the test is about the part it leaves.
private final class UnconstrainedWindow: NSWindow {
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}

private struct NoNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
