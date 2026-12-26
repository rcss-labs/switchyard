import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The side menu of Settings and the page of the repositories, pressed through accessibility in this process's own window.
@MainActor @Suite(.serialized) struct SettingsViewTests {
    private func button(_ label: String, in element: Any, depth: Int = 0) -> NSAccessibilityProtocol? {
        guard depth < 40, let ax = element as? NSAccessibilityProtocol else { return nil }
        if ax.accessibilityRole() == .button, ax.accessibilityLabel() == label { return ax }
        for child in ax.accessibilityChildren() ?? [] { if let found = button(label, in: child, depth: depth + 1) { return found } }
        return nil
    }

    @Test func theMenuOpensTheRepositoriesAndOneIsEditedThere() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-settings-\(getpid()).sock")
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoSettingsNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let repo = try #require(store.repos.first)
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
        let content = try #require(window.contentView)
        let row = try #require(button("Repositories", in: content), "no row in the menu")
        _ = row.accessibilityPerformPress()
        try await settle()
        #expect(UserDefaults.standard.string(forKey: "settings.pane") == "Repositories")
        let name = (repo.path as NSString).lastPathComponent
        let edit = try #require(button("Edit \(name)", in: content), "no Edit on the page")
        _ = edit.accessibilityPerformPress()
        for _ in 0..<50 where window.attachedSheet == nil { try await Task.sleep(for: .milliseconds(100)) }
        let sheet = try #require(window.attachedSheet)
        window.endSheet(sheet)
    }
}

private struct NoSettingsNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
