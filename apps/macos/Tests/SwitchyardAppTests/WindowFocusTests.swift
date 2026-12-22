import AppKit
import SwiftUI
import Testing
import FakeCoreKit
import SwitchyardKit
@testable import Switchyard

/// Opening an agent in the real window, where the sidebar wants the keyboard too.
@MainActor @Suite(.serialized) struct WindowFocusTests {
    /// The whole window, with a fake Core and terminals whose program only waits.
    private func withWindow(_ body: (AppModel, FakeCoreServer, NSWindow) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: "/tmp/sy-resp-\(getpid()).sock")
        try server.start(); defer { server.stop() }
        let yard = NSTemporaryDirectory() + "sy-window-yard-\(getpid())"
        try "#!/bin/sh\nexec sleep 30\n".write(toFile: yard, atomically: true, encoding: .utf8)
        chmod(yard, 0o755)
        defer { try? FileManager.default.removeItem(atPath: yard) }
        // Injected, not set in this process's environment: Ghostty keeps a pointer to that.
        server.state.enableDirectTerminals()
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), authenticator: NoAuth(), notifier: NoNotifier())
        let registry = TerminalRegistry()
        registry.locateYard = { yard }
        registry.clientId = "c"
        let model = AppModel(store: store, terminals: registry)
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !model.store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1100, height: 700), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: RootView().environment(model.store).environment(model))
        window.setContentSize(NSSize(width: 1100, height: 700))
        do { try await body(model, server, window) } catch { await model.terminals.endAll(); throw error }
        await model.terminals.endAll()
    }

    @Test func openingAnAgentPutsTheKeyboardInItsTerminal() async throws {
        try await withWindow { model, _, window in
            window.orderFrontRegardless()
            // Far outside every screen: the test needs a window that can hold the keyboard, not one the owner sees.
            window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
            defer { window.orderOut(nil) }
            let ids = model.store.sessions.prefix(2).map(\.id)
            #expect(ids.count == 2)
            for round in 0..<6 {
                let id = ids[round % 2]
                model.store.open(agent: id, tab: .terminal)
                model.terminals.start(id)
                let view = try #require(model.terminals.existing(id)).view
                for _ in 0..<100 where window.firstResponder !== view { try await Task.sleep(for: .milliseconds(50)) }
                // The sidebar must not take it back afterwards.
                try await Task.sleep(for: .milliseconds(400))
                #expect(window.firstResponder === view, "round \(round): \(String(describing: window.firstResponder))")
            }
        }
    }
}

private struct NoAuth: AdminAuthenticating { func authenticate(reason: String) async throws {} }
private struct NoNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?) {} }
