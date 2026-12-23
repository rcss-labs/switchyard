import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The Inbox in a real window, with real clicks.
@MainActor @Suite(.serialized) struct InboxViewTests {
    /// The item that the app selected is read only once the owner clicks into the list or into it. Clicked here in
    /// the item: a click on a row runs the list's own event loop, which ends a test.
    @Test func aClickReadsTheItemThatTheAppSelected() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-inbox-\(getpid()).sock")
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: QuietNotifier())
        let model = AppModel(store: store, terminals: TerminalRegistry())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1300, height: 800), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: InboxView().environment(store).environment(model))
        window.setContentSize(NSSize(width: 1300, height: 800))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.orderOut(nil) }
        func settle() async throws { try await Task.sleep(for: .milliseconds(700)) }
        try await settle()
        let id = try #require(store.inboxSelection)
        #expect(store.sourceItem(id)?.seen == false)

        // In an empty part of the item.
        let point = NSPoint(x: 1200, y: 60)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            NSApp.sendEvent(try #require(NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                             windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)))
            try await settle()
        }
        #expect(store.sourceItem(id)?.seen == true && store.inboxSelection == id)
    }
}

private struct QuietNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
