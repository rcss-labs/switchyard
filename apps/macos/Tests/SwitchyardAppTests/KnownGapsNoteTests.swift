import AppKit
import SwiftUI
import Testing
import FakeCoreKit
import SwitchyardKit
@testable import Switchyard

@MainActor @Suite(.serialized) struct KnownGapsNoteTests {
    @Test func codexNoteIsRenderedBeforeStart() async throws {
        let server = FakeCoreServer(socketPath: "/tmp/sy-kg-\(getpid()).sock")
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: server.socketPath)
        let store = AppStore(client: client, authenticator: NoAuth(), notifier: NoNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let direct = await store.knownGaps(agent: .codex, host: nil)
        #expect(!direct.isEmpty)
        let host = NSHostingView(rootView: KnownGapsNote(agent: .codex, host: localHostName).environment(store).frame(width: 500))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 500, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        // Empty means zero height; the Codex note is several lines of caption text.
        var height: CGFloat = 0
        for _ in 0..<60 where height < 40 {
            try await Task.sleep(for: .milliseconds(50))
            host.layoutSubtreeIfNeeded()
            height = host.fittingSize.height
        }
        #expect(height >= 40, "note height \(height)")
    }
}

private struct NoAuth: AdminAuthenticating { func authenticate(reason: String) async throws {} }
private struct NoNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?) {} }
