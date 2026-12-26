import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// What an address and a place do in a real window.
@MainActor @Suite(.serialized) struct DesktopSearchViewTests {
    @MainActor private struct Shown {
        let server: FakeCoreServer
        let store: AppStore
        let model: AppModel
        let window: NSWindow

        func settle(_ milliseconds: Int = 700) async throws { try await Task.sleep(for: .milliseconds(milliseconds)) }
        func open(_ address: String) throws { model.places.open(OpenPlace(address: try #require(URL(string: address)))) }

        /// The text field of the New agent sheet.
        func editor() throws -> NSTextView {
            @MainActor func all(_ view: NSView) -> [NSTextView] { (view as? NSTextView).map { [$0] } ?? view.subviews.flatMap(all) }
            let sheet = try #require(window.attachedSheet, "no sheet")
            // Not one `#require` inside another: a macro does not expand within itself.
            let content = try #require(sheet.contentView)
            return try #require(all(content).first { $0.isEditable && !$0.isFieldEditor }, "no text editor")
        }

        private func returnKey(in target: NSWindow) throws -> NSEvent {
            try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                          windowNumber: target.windowNumber, context: nil, characters: "\r",
                                          charactersIgnoringModifiers: "\r", isARepeat: false, keyCode: 36))
        }

        /// Return as the sheet's default button gets it.
        func pressReturn(in target: NSWindow) throws {
            _ = target.performKeyEquivalent(with: try returnKey(in: target))
        }

        /// Return as typed with the cursor in the text.
        func typeReturn(into editor: NSTextView) throws {
            let target = try #require(editor.window)
            target.makeFirstResponder(editor)
            target.sendEvent(try returnKey(in: target))
        }
    }

    private func withWindow(_ body: (Shown) async throws -> Void) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-search-\(getpid()).sock")
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoSearchNotifier())
        let model = AppModel(store: store, terminals: TerminalRegistry())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1300, height: 800), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: RootView().environment(store).environment(model))
        window.setContentSize(NSSize(width: 1300, height: 800))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer {
            if let sheet = window.attachedSheet { window.endSheet(sheet) }
            window.orderOut(nil)
        }
        try await body(Shown(server: server, store: store, model: model, window: window))
    }

    @Test func anAddressOpensItsPlace() async throws {
        try await withWindow { shown in
            try shown.open("switchyard://agent/s2")
            #expect(shown.store.route == .agent("s2"))
            try shown.open("switchyard://questions")
            #expect(shown.store.route == .questions)
            try shown.open("switchyard://agent/not-there")
            #expect(shown.store.route == .questions)
            #expect(shown.store.toast?.message == "That agent is not there any more.")
        }
    }

    @Test func aFormFilledByALinkSaysSo() async throws {
        try await withWindow { shown in
            try shown.open("switchyard://new?text=fix%20the%20login%20page%20of%20the%20webshop")
            try await shown.settle()
            #expect(try shown.editor().string == "fix the login page of the webshop")
            // The line itself is SwiftUI text: it is looked at on the screen (the run on the Mac).
            // A second link does not throw the first text away.
            try shown.open("switchyard://new?text=something%20else")
            try await shown.settle()
            #expect(try shown.editor().string == "fix the login page of the webshop")
        }
    }

    @Test func theSuggestionWaitsUntilTheLinkTextIsEdited() async throws {
        try await withWindow { shown in
            try shown.open("switchyard://new?text=fix%20the%20login%20page%20of%20the%20webshop")
            // Longer than the pause after which a typed text is asked about.
            try await shown.settle(2500)
            #expect(!shown.server.receivedMethods.contains("workspace.suggest"))
            let editor = try shown.editor()
            editor.insertText(" today", replacementRange: NSRange(location: editor.string.utf16.count, length: 0))
            try await shown.settle(2500)
            #expect(shown.server.receivedMethods.contains("workspace.suggest"))
        }
    }

    @Test func aLinkStartsNoAgent() async throws {
        try await withWindow { shown in
            // Long enough to be asked about, had it been typed.
            try shown.open("switchyard://new?text=fix%20the%20login%20page%20of%20the%20webshop")
            try await shown.settle()
            try shown.pressReturn(in: try #require(shown.window.attachedSheet, "no sheet"))
            let editor = try shown.editor()
            editor.setSelectedRange(NSRange(location: editor.string.utf16.count, length: 0))
            try shown.typeReturn(into: editor)
            // Longer than the pause after which a typed text is asked about.
            try await shown.settle(2500)
            #expect(editor.string == "fix the login page of the webshop\n", "the key reached the text")
            #expect(!shown.server.receivedMethods.contains("workspace.suggest"))
            #expect(!shown.server.receivedMethods.contains("sessions.create"))
            #expect(shown.window.attachedSheet != nil)
        }
    }

    @Test func anOpenFinishDialogKeepsItsAgent() async throws {
        try await withWindow { shown in
            shown.store.open(agent: "s1")
            let other = shown.store.session("s2")
            #expect(shown.store.session("s1")?.state != .review)
            shown.store.finishRequested = "s1"
            try await shown.settle()
            let dialog = try #require(shown.window.attachedSheet, "no Finish sheet")
            try shown.open("switchyard://agent/s2")
            try await shown.settle()
            #expect(shown.store.route == .agent("s2"))
            #expect(shown.window.attachedSheet === dialog)
            try shown.pressReturn(in: dialog)
            // The stand-in puts a finished agent with a worktree into review, with a pull request.
            for _ in 0..<60 where shown.store.session("s1")?.state != .review { try await Task.sleep(for: .milliseconds(50)) }
            #expect(shown.store.session("s1")?.state == .review)
            #expect(shown.store.session("s2") == other)
        }
    }
}

private struct NoSearchNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
