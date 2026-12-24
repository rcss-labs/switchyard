import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// What the search screen and the pull request panel do in a real window.
@MainActor @Suite(.serialized) struct ReviewViewTests {
    private func withStore(_ prepare: (FakeCoreServer) -> Void, _ body: (FakeCoreServer, AppStore) async throws -> Void) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-review-\(getpid()).sock")
        prepare(server)
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoReviewNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded || !(store.search.supported || store.pulls.supported) { try await Task.sleep(for: .milliseconds(50)) }
        try await body(server, store)
    }

    private func window(_ view: some View) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 500), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: view)
        window.setContentSize(NSSize(width: 800, height: 500))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        return window
    }

    private func scrollViews(_ view: NSView) -> [NSScrollView] {
        (view as? NSScrollView).map { [$0] } ?? view.subviews.flatMap(scrollViews)
    }

    private func settle() async throws { try await Task.sleep(for: .milliseconds(500)) }

    @Test func theResultsKeepTheirPlaceAfterAConversationWasRead() async throws {
        try await withStore({ server in
            server.state.search.enabled = true
            server.state.search.conversations = (0..<30).map {
                FakeSearch.Conversation(key: "claude:\($0)", title: "Conversation \($0)", folder: "/tmp/p", at: Date(timeIntervalSinceNow: -Double($0)), messages: [(.owner, "needle \($0)")])
            }
        }) { _, store in
            store.route = .search
            let window = window(SearchView().environment(store))
            defer { window.orderOut(nil) }
            store.search.words = "needle"
            store.searchChanged()
            for _ in 0..<100 where store.search.results == nil { try await Task.sleep(for: .milliseconds(50)) }
            try await settle()
            /// The list of results: the tallest content.
            @MainActor func list() -> NSScrollView? {
                scrollViews(window.contentView!).max { ($0.documentView?.frame.height ?? 0) < ($1.documentView?.frame.height ?? 0) }
            }
            let shown = try #require(list())
            try #require((shown.documentView?.frame.height ?? 0) > shown.frame.height + 600)
            shown.contentView.scroll(to: NSPoint(x: 0, y: 600))
            shown.reflectScrolledClipView(shown.contentView)
            try await settle()
            await store.readConversation("claude:20", at: 0)
            try await settle()
            store.closeConversation()
            try await settle()
            let back = try #require(list())
            #expect(abs(back.contentView.bounds.origin.y - 600) < 5, "\(back.contentView.bounds.origin.y)")
        }
    }

    @Test func aPanelWithAThousandChecksAndCommentsIsDrawnAtOnce() async throws {
        try await withStore({ server in
            server.state.pulls.enabled = true
            var view = FakePulls.sample("s1")
            view.pull?.checks = (0..<1000).map { PullCheck(id: "c\($0)", name: "Check \($0)", state: .failed, text: "It failed at step \($0).") }
            view.pull?.threads = (0..<1000).map { ReviewThread(id: "t\($0)", path: "src/file\($0 / 10).rs", line: UInt32($0), comments: [ReviewComment(author: "dana", body: "Comment **\($0)**.")]) }
            server.state.pulls.views["s1"] = view
        }) { _, store in
            await store.loadPull("s1")
            let session = try #require(store.session("s1"))
            let started = ContinuousClock.now
            let window = window(PullTab(session: session).environment(store))
            defer { window.orderOut(nil) }
            window.contentView?.layoutSubtreeIfNeeded()
            window.displayIfNeeded()
            let took = ContinuousClock.now - started
            #expect(took < .seconds(1.5), "\(took)")
        }
    }
}

private struct NoReviewNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
