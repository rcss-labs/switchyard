import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The side menu of Settings and the page of the repositories, clicked in this process's own window.
@MainActor @Suite(.serialized) struct SettingsViewTests {
    /// At a point counted from the top left of the content.
    private func click(_ window: NSWindow, _ x: CGFloat, _ y: CGFloat) throws {
        let point = NSPoint(x: x, y: window.contentView!.frame.height - y)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            NSApp.sendEvent(try #require(NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1)))
        }
    }

    @Test func theMenuOpensTheRepositoriesAndOneIsEditedThere() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-settings-\(getpid()).sock")
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoSettingsNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        #expect(!store.repos.isEmpty)
        let before = UserDefaults.standard.string(forKey: "settings.pane")
        defer { UserDefaults.standard.set(before, forKey: "settings.pane") }
        UserDefaults.standard.set("General", forKey: "settings.pane")
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1100, height: 700), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: SettingsView().environment(store))
        window.setContentSize(NSSize(width: 1100, height: 700))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        func settle() async throws { try await Task.sleep(for: .milliseconds(700)) }
        try await settle()
        // The fourth row of the menu: 8 above, 44 of title, 4 between, rows of 32.
        try click(window, 60, 8 + 44 + 4 + 3 * 36 + 16)
        try await settle()
        #expect(UserDefaults.standard.string(forKey: "settings.pane") == "Repositories")
        // "Edit" of the first row, at the right of the centred column; its height depends on the fonts.
        for y in stride(from: CGFloat(90), through: 150, by: 8) where window.attachedSheet == nil {
            try click(window, 967, y)
            try await Task.sleep(for: .milliseconds(400))
        }
        let sheet = try #require(window.attachedSheet, "no sheet")
        window.endSheet(sheet)
    }
}

private struct NoSettingsNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
