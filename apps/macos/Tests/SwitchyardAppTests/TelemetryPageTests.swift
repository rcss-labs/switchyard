import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

private struct QuietNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }

/// The page "Telemetry" in this process's own window, far outside every screen.
@MainActor @Suite(.serialized) struct TelemetryPageTests {
    private func wait(_ condition: () -> Bool) async throws {
        for _ in 0..<200 where !condition() { try await Task.sleep(for: .milliseconds(50)) }
    }

    private func views<V: NSView>(_ type: V.Type, _ view: NSView) -> [V] {
        ((view as? V).map { [$0] } ?? []) + view.subviews.flatMap { views(type, $0) }
    }

    private func opened(_ size: NSSize, _ root: some View) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: root)
        window.setContentSize(size)
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        return window
    }

    private func withStore(_ body: (FakeCoreServer, AppStore) async throws -> Void) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-telemetry-\(getpid()).sock")
        server.offerTelemetry()
        server.state.enableDirectTerminals()
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: QuietNotifier())
        store.start(); defer { store.stop() }
        try await wait { store.hasLoaded }
        let before = UserDefaults.standard.string(forKey: "settings.pane")
        defer { UserDefaults.standard.set(before, forKey: "settings.pane") }
        UserDefaults.standard.set("Telemetry", forKey: "settings.pane")
        try await body(server, store)
    }

    @Test func aRefusedAddressStaysInTheFieldAndIsNotStored() async throws {
        try await withStore { server, store in
            let window = opened(NSSize(width: 1100, height: 800), SettingsView().environment(store))
            defer { window.close() }
            let content = try #require(window.contentView)
            @MainActor func address() -> NSTextField? { views(NSTextField.self, content).first { $0.isEditable && $0.stringValue == "http://localhost:4318" } }
            try await wait { address() != nil }
            let field = try #require(address(), "the page is not shown")
            try await wait { server.receivedMethods.contains("telemetry.status") }
            #expect(server.receivedMethods.contains("telemetry.status"), "the page asks while it is shown")
            #expect(window.makeFirstResponder(field))
            let editor = try #require(window.firstResponder as? NSTextView)
            editor.selectAll(nil)
            editor.insertText("http://example.com", replacementRange: editor.selectedRange())
            try await wait { store.hasUnsaved(.telemetry) }
            await store.save(.telemetry)
            try await Task.sleep(for: .milliseconds(700))
            // SwiftUI builds no accessibility elements without a reader, so the line itself is not looked for here:
            // this is what the page shows beside the field.
            #expect(TelemetryPageModel.addressProblem(store.settingsDrafts.bar(.telemetry, stored: store.settings)) != nil)
            #expect(field.stringValue == "http://example.com", "what was typed stays")
            #expect(store.settings.telemetry?.endpoint == "http://localhost:4318")
        }
    }

    @Test func thePreviewIsShownAsItCame() async throws {
        try await withStore { server, store in
            let body = "{\"resourceMetrics\":[{\"name\":\"**not markdown** \\u202e\"}]}"
            server.telemetry.body = body
            let model = TelemetryPageModel()
            await model.detect(store.client)
            await model.showPreview(store.client)
            let window = opened(NSSize(width: 640, height: 460), TelemetryPreviewSheet(model: model))
            defer { window.close() }
            let content = try #require(window.contentView)
            try await wait { views(NSTextView.self, content).contains { $0.string == body } }
            #expect(views(NSTextView.self, content).map(\.string).contains(body))
        }
    }

    @Test func thePageFitsTheSmallestWindow() async throws {
        try await withStore { server, store in
            // The longest it gets: a problem of 200 characters, a long reason and everything left out.
            server.telemetry.status = [
                "state": "problem", "problem": .string("The collector did not accept the data: " + String(repeating: "x", count: 200)),
                "last_sent_at": "2026-12-26T14:05:10Z", "last_answer": "400", "figures": 212, "without_names": true,
                "tools": [["agent": "claude", "sends_itself": true, "why": "settings.json: CLAUDE_CODE_ENABLE_TELEMETRY",
                           "leaves": ["tokens", "cost", "tool_calls"]]],
            ]
            let terminals = TerminalRegistry()
            terminals.locateYard = { nil }
            let model = AppModel(store: store, terminals: terminals)
            let size = NSSize(width: 960, height: 600)
            let root = RootView().environment(store).environment(model).frame(minWidth: size.width, minHeight: size.height)
            let view = NSHostingView(rootView: root)
            view.appearance = NSAppearance(named: .aqua)
            view.sizingOptions = []
            view.frame = NSRect(origin: .zero, size: size)
            store.route = .settings
            for _ in 0..<20 { try await Task.sleep(for: .milliseconds(100)); view.layoutSubtreeIfNeeded() }
            #expect(server.receivedMethods.contains("telemetry.status"), "it is this page that was measured")
            #expect(try #require(view.subviews.map(\.frame.height).max()) == size.height)
            // The picture of the page, when a folder for it is named.
            if let folder = ProcessInfo.processInfo.environment["SWITCHYARD_TELEMETRY_PICTURE"] {
                let shown = opened(NSSize(width: 1100, height: 900), SettingsView().environment(store))
                defer { shown.close() }
                try await Task.sleep(for: .seconds(2))
                let content = try #require(shown.contentView)
                let picture = try #require(content.bitmapImageRepForCachingDisplay(in: content.bounds))
                content.cacheDisplay(in: content.bounds, to: picture)
                try #require(picture.representation(using: .png, properties: [:]))
                    .write(to: URL(fileURLWithPath: folder).appendingPathComponent("telemetry.png"))
            }
        }
    }
}
