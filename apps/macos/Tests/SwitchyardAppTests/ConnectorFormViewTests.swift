import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The connector form as the owner uses it: in its sheet, with real key events through this process's own window.
@MainActor @Suite(.serialized) struct ConnectorFormViewTests {
    @MainActor private struct Shown {
        let store: AppStore
        let window: NSWindow
        let server: FakeCoreServer
        var sheet: NSWindow? { window.attachedSheet }
        var model: ConnectorFormModel? { store.connectorForm }

        func settle(_ milliseconds: Int = 500) async throws { try await Task.sleep(for: .milliseconds(milliseconds)) }

        /// The field that has the keyboard in the sheet.
        var focused: NSTextField? { (sheet?.firstResponder as? NSTextView)?.delegate as? NSTextField }

        func fields(_ view: NSView? = nil) -> [NSTextField] {
            guard let root = view ?? sheet?.contentView else { return [] }
            if let field = root as? NSTextField, field.isEditable { return [field] }
            return root.subviews.flatMap { fields($0) }
        }

        func click(_ point: NSPoint) throws {
            let sheet = try #require(sheet)
            let events = try [NSEvent.EventType.leftMouseDown, .leftMouseUp].map {
                try #require(NSEvent.mouseEvent(with: $0, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                windowNumber: sheet.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
            }
            for event in events { NSApp.sendEvent(event) }
        }

        /// As the field editor gets it, from the keyboard or a paste.
        func type(_ text: String) async throws {
            let editor = try #require(sheet?.firstResponder as? NSTextView)
            editor.insertText(text, replacementRange: editor.selectedRange())
            try await settle()
        }

        func key(_ characters: String, code: UInt16) async throws {
            let sheet = try #require(sheet)
            let event = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime,
                                                         windowNumber: sheet.windowNumber, context: nil, characters: characters,
                                                         charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code))
            // What AppKit does for the key window: a button's shortcut first, then the field.
            if !sheet.performKeyEquivalent(with: event) { sheet.sendEvent(event) }
            try await settle()
        }
        func pressReturn() async throws { try await key("\r", code: 36) }
        func pressEscape() async throws { try await key("\u{1b}", code: 53) }
    }

    /// What was typed on a settings page and not saved is still there after a connect and a disconnect.
    @Test func unsavedEditsOfAnotherPageSurviveConnectAndDisconnect() async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-connector-\(getpid()).sock")
        server.state.setConnector("jira", .notSet)
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoConnectorNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        UserDefaults.standard.set("General", forKey: "settings.pane")
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1200, height: 800), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: SettingsView().environment(store))
        window.setContentSize(NSSize(width: 1200, height: 800))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        func fields(_ view: NSView) -> [NSTextField] {
            if let field = view as? NSTextField, field.isEditable { return [field] }
            return view.subviews.flatMap(fields)
        }
        func settle() async throws { try await Task.sleep(for: .milliseconds(700)) }
        try await settle()
        let scratch = store.settings.scratchRoot
        let field = try #require(fields(window.contentView!).first { $0.stringValue == scratch })
        #expect(window.makeFirstResponder(field))
        let editor = try #require(window.firstResponder as? NSTextView)
        editor.selectAll(nil)
        editor.insertText("~/not-saved-yet", replacementRange: editor.selectedRange())
        try await settle()
        UserDefaults.standard.set("Sources", forKey: "settings.pane")
        try await settle()
        _ = try await store.client.connectService(ConnectorRequest(name: "jira", token: "good", site: "acme.atlassian.net", email: "sam@acme.example", unchecked: false))
        for _ in 0..<50 where store.settings.jiraEmail.isEmpty { try await Task.sleep(for: .milliseconds(100)) }
        await store.disconnectConnector(.jira)
        UserDefaults.standard.set("General", forKey: "settings.pane")
        try await settle()
        let shown = fields(window.contentView!).map(\.stringValue)
        #expect(shown.contains("~/not-saved-yet"), "\(shown)")
        #expect(store.settings.scratchRoot == scratch, "and it was not saved")
    }

    private func withForm(_ service: ConnectorService, saved: (site: String, email: String) = ("", ""), _ body: (Shown) async throws -> Void) async throws {
        _ = NSApplication.shared
        let server = FakeCoreServer(socketPath: "/tmp/sy-connector-\(getpid()).sock")
        server.state.setConnector("jira", .notSet)
        server.state.setJira(site: saved.site, email: saved.email)
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoConnectorNotifier())
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        UserDefaults.standard.set("Sources", forKey: "settings.pane")
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1200, height: 800), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: SettingsView().environment(store))
        window.setContentSize(NSSize(width: 1200, height: 800))
        window.orderFrontRegardless()
        // Far outside every screen: the owner must not see it.
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        store.openConnectorForm(service)
        for _ in 0..<50 where window.attachedSheet == nil { try await Task.sleep(for: .milliseconds(100)) }
        let shown = Shown(store: store, window: window, server: server)
        try await shown.settle()
        try await body(shown)
        store.closeConnectorForm()
        try await shown.settle()
    }

    @Test func theFirstEmptyFieldHasTheKeyboard() async throws {
        try await withForm(.jira) { shown in
            #expect(shown.focused?.placeholderString == "team.atlassian.net")
        }
        try await withForm(.github) { shown in
            #expect(shown.focused is NSSecureTextField)
        }
        // Not the first field of the form: with site and email known, the token is the empty one.
        try await withForm(.jira, saved: ("acme.atlassian.net", "sam@acme.example")) { shown in
            #expect(shown.focused is NSSecureTextField, "\(shown.focused?.placeholderString ?? "nothing")")
        }
    }

    @Test func returnChecksAndARefusalPutsTheKeyboardOnThatFieldWithItsTextSelected() async throws {
        try await withForm(.jira) { shown in
            try await shown.type("https://acme.atlassian.net/jira/your-work")
            shown.model?.form.email = "sam@acme.example"
            shown.model?.form.token = "bad-made-up"
            try await shown.settle()
            try await shown.pressReturn()
            #expect(shown.server.receivedMethods.contains("connectors.connect"))
            guard case .field(.token, _) = shown.model?.failure else { Issue.record("\(String(describing: shown.model?.failure))"); return }
            #expect(shown.model?.form.token == "bad-made-up" && shown.model?.form.site == "acme.atlassian.net")
            #expect(shown.focused is NSSecureTextField, "the token was refused: \(String(describing: shown.focused?.placeholderString)) \(String(describing: shown.focused?.stringValue)) \(String(describing: shown.sheet?.firstResponder))")
            // A paste replaces what was refused.
            try await shown.type("better-made-up")
            #expect(shown.model?.form.token == "better-made-up")
        }
    }

    /// Also when the keyboard is on that field already, and for a field that is not the token.
    @Test func aRefusedSiteIsSelectedToo() async throws {
        try await withForm(.jira) { shown in
            try await shown.type("nosuch")
            shown.model?.form.email = "sam@acme.example"
            shown.model?.form.token = "made-up"
            try await shown.settle()
            try await shown.pressReturn()
            guard case .field(.site, _) = shown.model?.failure else { Issue.record("\(String(describing: shown.model?.failure))"); return }
            #expect(shown.focused?.placeholderString == "team.atlassian.net")
            try await shown.type("acme")
            #expect(shown.model?.form.site.hasPrefix("acme") == true && shown.model?.form.site.contains("nosuch") == false)
        }
    }

    /// With other fields above it, the keyboard stays on the token, after what is typed.
    @Test func showKeepsTheKeyboardOnTheTokenOfAFormWithSeveralFields() async throws {
        try await withForm(.jira, saved: ("acme.atlassian.net", "sam@acme.example")) { shown in
            try await shown.type("made-up")
            let field = try #require(shown.fields().first { $0 is NSSecureTextField })
            let frame = field.convert(field.bounds, to: nil)
            try shown.click(NSPoint(x: frame.maxX + 32, y: frame.midY))
            try await shown.settle()
            #expect(shown.focused?.stringValue == "made-up", "\(shown.focused?.stringValue ?? "nothing")")
            try await shown.type("-token")
            #expect(shown.model?.form.token == "made-up-token")
        }
    }

    @Test func showIsOffWhileNothingIsTyped() async throws {
        try await withForm(.github) { shown in
            let field = try #require(shown.fields().first)
            let frame = field.convert(field.bounds, to: nil)
            try shown.click(NSPoint(x: frame.maxX + 32, y: frame.midY))
            try await shown.settle()
            #expect(shown.fields().first is NSSecureTextField)
        }
    }

    /// The value under Credentials: the same field, with Show, and a key keeps its lines.
    @Test func theValueOfACredentialCanBeShownAndKeepsItsLines() async throws {
        _ = NSApplication.shared
        let store = AppStore(client: CoreClient(socketPath: "/tmp/sy-none-\(getpid()).sock"), notifier: NoConnectorNotifier())
        var form = CredentialForm()
        form.binding.kind = .keychain
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 540, height: 700), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: CredentialEditor(form: form, isNew: true).environment(store))
        window.orderFrontRegardless()
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.close() }
        let shown = Shown(store: store, window: window, server: FakeCoreServer(socketPath: "/tmp/sy-unused-\(getpid()).sock"))
        try await shown.settle()
        let value = try #require(shown.fields(window.contentView).first { $0 is NSSecureTextField })
        #expect(window.makeFirstResponder(value))
        let editor = try #require(window.firstResponder as? NSTextView)
        editor.insertText("first line\nsecond line", replacementRange: editor.selectedRange())
        try await shown.settle()
        let frame = value.convert(value.bounds, to: nil)
        for type in [NSEvent.EventType.leftMouseDown, .leftMouseUp] {
            NSApp.sendEvent(try #require(NSEvent.mouseEvent(with: type, location: NSPoint(x: frame.maxX + 32, y: frame.midY), modifierFlags: [],
                                                            timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                                                            context: nil, eventNumber: 0, clickCount: 1, pressure: 1)))
        }
        try await shown.settle()
        // Readable now, not only hidden dots.
        #expect(shown.fields(window.contentView).filter { !($0 is NSSecureTextField) }.map(\.stringValue).contains("first line\nsecond line"))
        // And the keyboard is still there, after the value.
        let after = try #require(window.firstResponder as? NSTextView)
        #expect(after.string == "first line\nsecond line")
        #expect(after.selectedRange() == NSRange(location: (after.string as NSString).length, length: 0))
    }

    @Test func aPasteLosesWhiteSpaceInTheFieldToo() async throws {
        try await withForm(.github) { shown in
            try await shown.type(" ghp_made\n up\u{200B} ")
            #expect(shown.model?.form.token == "ghp_madeup")
            #expect(shown.focused?.stringValue == "ghp_madeup")
        }
    }

    @Test func showRevealsWhatIsTyped() async throws {
        try await withForm(.github) { shown in
            try await shown.type("ghp_madeup")
            #expect(shown.fields().allSatisfy { $0 is NSSecureTextField })
            // "Show" stands right of the field.
            let field = try #require(shown.fields().first)
            let frame = field.convert(field.bounds, to: nil)
            try shown.click(NSPoint(x: frame.maxX + 32, y: frame.midY))
            try await shown.settle()
            #expect(shown.fields().map(\.stringValue) == ["ghp_madeup"])
            #expect(!(shown.fields().first is NSSecureTextField))
            #expect(shown.focused?.stringValue == "ghp_madeup")
        }
    }

    @Test func escapeCancelsAlsoDuringACheck() async throws {
        try await withForm(.github) { shown in
            shown.server.delays = ["connectors.connect": .seconds(2)]
            let model = try #require(shown.model)
            try await shown.type("made-up")
            try await shown.pressReturn()
            #expect(model.checking)
            try await shown.pressEscape()
            #expect(shown.store.connectorForm == nil && shown.sheet == nil)
            #expect(model.form.token.isEmpty)
            try await shown.settle(2000)
            #expect(!model.finished)
        }
    }

    /// From the Inbox or a notification: the Sources page shows that card, also in a small window.
    @Test func aCardTheOwnerIsSentToIsScrolledIntoView() async throws {
        try await withForm(.github) { shown in
            shown.store.closeConnectorForm()
            UserDefaults.standard.set("General", forKey: "settings.pane")
            shown.window.setContentSize(NSSize(width: 800, height: 420))
            try await shown.settle()
            shown.store.focusedConnector = .slack
            // A busy machine needs longer to lay the page out.
            for _ in 0..<60 where shown.store.focusedConnector != nil { try await shown.settle(100) }
            try await shown.settle()
            #expect(shown.store.focusedConnector == nil)
            #expect(UserDefaults.standard.string(forKey: "settings.pane") == "Sources")
            let offset = scrollViews(shown.window.contentView!).map(\.contentView.bounds.origin.y).max() ?? 0
            #expect(offset > 100, "scrolled by \(offset)")
        }
    }

    private func scrollViews(_ view: NSView) -> [NSScrollView] {
        ((view as? NSScrollView).map { [$0] } ?? []) + view.subviews.flatMap { scrollViews($0) }
    }
}

private struct NoConnectorNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
