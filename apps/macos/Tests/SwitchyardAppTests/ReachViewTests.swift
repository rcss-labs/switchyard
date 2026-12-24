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

    /// A small log is read before the list has a size: it is told the height when it gets one.
    @Test func theListSaysItsHeightWhenItGetsOneLater() async throws {
        _ = NSApplication.shared
        let list = LogLinesView()
        var told: [Int] = []
        list.onRows = { told.append($0) }
        list.tellRows(of: UUID())
        list.setFrameSize(NSSize(width: 400, height: 10 * LogLinesView.rowHeight))
        list.layout()
        try await wait { !told.isEmpty }
        #expect(told == [10])
    }

    @Test func theReaderFitsANarrowWindow() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-narrow-\(getpid()).sock")
        server.state.reach.offered = ["logs"]
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: SilentNotifier())
        store.start(); defer { store.stop() }
        try await wait { store.logReader.supported && store.hasLoaded }
        store.logReader.setShown(true)
        #expect(await store.logReader.open("/var/log/app.log") == nil)
        let tab = try #require(store.logReader.current)
        var query = LogQuery()
        query.text = "a long text that was searched for"
        query.levels = [.error]
        query.from = FakeReach.logStart
        query.to = FakeReach.logStart + 100
        await store.logReader.apply(query, to: tab)
        let host = NSHostingController(rootView: LogReaderView().environment(store))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 640, height: 700), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = host
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        try await Task.sleep(for: .milliseconds(300))
        #expect(host.sizeThatFits(in: NSSize(width: 640, height: 700)).width <= 640)
    }


    /// Lanes scrolled away under a resting pointer send no "left": the scrolling lets the next reading in.
    @Test func scrollingTheLanesLetsTheNextReadingIn() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-lanes-\(getpid()).sock")
        server.state.reach.offered = ["timeline"]
        var many: Timeline = FakeReach.fixture("timeline.json")
        many.lanes = (0..<60).map { i in var lane = many.lanes[0]; lane.sessionId = "s\(i)"; return lane }
        server.state.reach.timeline = many
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: SilentNotifier())
        store.start(); defer { store.stop() }
        try await wait { store.timeline.supported && store.hasLoaded }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1000, height: 600), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: AgentTimelineView().environment(store))
        window.setContentSize(NSSize(width: 1000, height: 600))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        try await wait { store.timeline.data?.moreLanes == 3 && find(NSScrollView.self, in: window.contentView!) != nil }
        store.timeline.hold(true)
        many.moreLanes = 9
        server.state.reach.timeline = many
        await store.timeline.load()
        #expect(store.timeline.data?.moreLanes == 3)
        let scroll = try #require(find(NSScrollView.self, in: window.contentView!))
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 300))
        scroll.reflectScrolledClipView(scroll.contentView)
        try await wait { store.timeline.data?.moreLanes == 9 }
        #expect(store.timeline.data?.moreLanes == 9)
    }
}
