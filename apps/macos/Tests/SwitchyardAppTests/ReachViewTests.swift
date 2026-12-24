import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

private struct SilentNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }

@MainActor @Suite struct ReachViewTests {
    private func find<T: NSView>(_ type: T.Type, in view: NSView) -> T? {
        if let found = view as? T { return found }
        return view.subviews.lazy.compactMap { find(type, in: $0) }.first
    }

    private func wait(_ condition: () -> Bool) async throws {
        for _ in 0..<200 where !condition() { try await Task.sleep(for: .milliseconds(50)) }
    }

    /// The list is told how high it is, and the model keeps what that needs and no more.
    @Test func theReaderGoesThroughTenMillionLines() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-reach-\(getpid()).sock")
        server.state.reach.offered = ["logs"]
        server.state.reach.logLines = 10_000_000
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: SilentNotifier())
        store.start(); defer { store.stop() }
        try await wait { store.logReader.supported && store.hasLoaded }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1000, height: 700), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: LogReaderView().environment(store))
        window.setContentSize(NSSize(width: 1000, height: 700))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        #expect(await store.logReader.open("/var/log/app.log") == nil)
        let tab = try #require(store.logReader.current)
        try await wait { tab.lines[1] != nil }
        let list = try #require(find(LogLinesView.self, in: window.contentView!))
        #expect(list.rows > 10)
        list.onScroll(5_000_000)
        try await wait { list.shown.lines[5_000_000] != nil }
        #expect(list.shown.top == 5_000_000 && list.shown.total == 10_000_000)
        #expect(tab.lines.count <= 3 * list.rows)
        // VoiceOver hears the rows on screen, with their numbers as names.
        let spoken = (list.accessibilityChildren() ?? []).compactMap { ($0 as? NSAccessibilityElement)?.accessibilityLabel() }
        #expect(spoken.count == list.rows && spoken.first?.hasPrefix("line 5000000, ") == true)
    }
}
