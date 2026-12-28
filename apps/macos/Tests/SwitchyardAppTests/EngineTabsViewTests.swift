import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// The engine tabs, the sheet and a paused tab, in the real window with a real terminal.
@MainActor @Suite(.serialized) struct EngineTabsViewTests {
    @MainActor private struct Shown {
        let model: AppModel
        let window: NSWindow
        let terminal: GhosttyTerminalView
        let server: FakeCoreServer
        var store: AppStore { model.store }
        var frame: NSRect { terminal.convert(terminal.bounds, to: nil) }
        var hitsTerminal: Bool {
            let content = window.contentView!
            return content.hitTest(content.superview!.convert(NSPoint(x: frame.midX, y: frame.midY), from: nil))?.isDescendant(of: terminal) ?? false
        }
        var session: Session { store.session("s1")! }

        func settle() async throws { try await Task.sleep(for: .milliseconds(700)) }

        /// The element VoiceOver would find under this name.
        func element(_ name: String) -> NSObject? {
            func search(_ node: Any) -> NSObject? {
                guard let node = node as? NSObject else { return nil }
                for selector in ["accessibilityLabel", "accessibilityTitle", "accessibilityValue"] where node.responds(to: NSSelectorFromString(selector)) {
                    // A menu button's title comes with its font.
                    let value = node.perform(NSSelectorFromString(selector))?.takeUnretainedValue()
                    if (value as? NSAttributedString)?.string ?? value as? String == name { return node }
                }
                guard node.responds(to: NSSelectorFromString("accessibilityChildren")),
                      let children = node.perform(NSSelectorFromString("accessibilityChildren"))?.takeUnretainedValue() as? [Any] else { return nil }
                for child in children { if let found = search(child) { return found } }
                return nil
            }
            return search(window.contentView!)
        }

        func press(_ name: String) async throws {
            let found = try #require(element(name), "no element named \(name)")
            _ = found.perform(NSSelectorFromString("accessibilityPerformPress"))
            try await settle()
        }
    }

    private func withAgent(switching enabled: Bool = true, limit: LimitStop? = nil, waiting: Switching? = nil, _ body: (Shown) async throws -> Void) async throws {
        _ = NSApplication.shared
        // SwiftUI builds its accessibility tree only once it has been asked for.
        NSApp.accessibilitySetValue(true, forAttribute: NSAccessibility.Attribute(rawValue: "AXEnhancedUserInterface"))
        let server = FakeCoreServer(socketPath: "/tmp/sy-tabs-\(getpid()).sock")
        server.state.enableDirectTerminals()
        server.state.switchEnabled = enabled
        server.state.setConversation("claude:s1-claude", messages: [
            ConversationMessage(n: 0, kind: .owner, text: [TextSpan("Fix the timeout.")]),
            ConversationMessage(n: 1, kind: .output, text: [TextSpan("running 3 tests\nall passed")]),
        ])
        try server.start(); defer { server.stop() }
        let yard = NSTemporaryDirectory() + "sy-tabs-yard-\(getpid())"
        try "#!/bin/sh\nexec sleep 60\n".write(toFile: yard, atomically: true, encoding: .utf8)
        chmod(yard, 0o755)
        defer { try? FileManager.default.removeItem(atPath: yard) }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoNotifier())
        let registry = TerminalRegistry()
        registry.locateYard = { yard }
        registry.clientId = "c"
        let model = AppModel(store: store, terminals: registry)
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        var session = try #require(store.session("s1"))
        session.agent = .codex
        session.engines = [EngineTab(agent: .claude, conversationId: "s1-claude", pausedAt: Date(timeIntervalSince1970: 1_800_000_000)), EngineTab(agent: .codex)]
        session.limitStop = limit
        session.switching = waiting
        server.state.upsert(session)
        for _ in 0..<100 where store.session("s1")?.engines.count != 2 { try await Task.sleep(for: .milliseconds(50)) }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1300, height: 800), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: RootView().environment(store).environment(model))
        window.setContentSize(NSSize(width: 1300, height: 800))
        window.orderFrontRegardless()
        // Far outside every screen: the owner must not see it.
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.orderOut(nil) }
        do {
            store.open(agent: "s1")
            model.terminals.start("s1")
            let terminal = try #require(model.terminals.existing("s1")).view
            for _ in 0..<100 where window.firstResponder !== terminal { try await Task.sleep(for: .milliseconds(50)) }
            try await Task.sleep(for: .milliseconds(700))
            try await body(Shown(model: model, window: window, terminal: terminal, server: server))
        } catch { await registry.endAll(); throw error }
        await registry.endAll()
    }

    @Test func lookingAtAPausedTabLeavesTheTerminalRunning() async throws {
        try await withAgent { shown in
            let frame = shown.frame, grid = shown.terminal.grid
            #expect(shown.hitsTerminal)
            try await shown.press("Claude Code, paused")
            #expect(shown.store.engineSwitch.looked(shown.session) == .claude)
            #expect(shown.frame == frame && shown.terminal.grid == grid)
            #expect(shown.terminal.window === shown.window, "the terminal stays where it is")
            #expect(shown.model.terminals.existing("s1")?.exited == false)
            #expect(!shown.hitsTerminal, "the conversation lies over it")
            #expect(shown.window.firstResponder !== shown.terminal, "typing must not reach a terminal that is not seen")
            #expect(shown.element("Claude Code is paused.") != nil || shown.element("Continue here") != nil)

            try await shown.press("Codex, working")
            #expect(shown.hitsTerminal)
            #expect(shown.window.firstResponder === shown.terminal)
            #expect(shown.frame == frame && shown.terminal.grid == grid)
        }
    }

    @Test func continueHereOpensTheSheet() async throws {
        try await withAgent { shown in
            try await shown.press("Claude Code, paused")
            #expect(shown.window.attachedSheet == nil)
            try await shown.press("Continue here")
            #expect(shown.store.engineSwitch.sheet?.agent == .claude)
            #expect(shown.window.attachedSheet != nil)
            shown.store.engineSwitch.dismiss(try #require(shown.store.engineSwitch.sheet).token)
            try await shown.settle()
        }
    }

    @Test func aFailedLoadOffersToTryAgain() async throws {
        try await withAgent { shown in
            shown.server.state.switchEnabled = false
            try await shown.press("Claude Code, paused")
            #expect(shown.element("Output: running 3 tests") == nil)
            shown.server.state.switchEnabled = true
            try await shown.press("Try again")
            #expect(shown.element("Output: running 3 tests") != nil)
            #expect(shown.element("Try again") == nil)
        }
    }

    @Test func aConversationWithoutMessagesSaysSo() async throws {
        try await withAgent { shown in
            shown.server.state.setConversation("claude:s1-claude", messages: [])
            try await shown.press("Claude Code, paused")
            #expect(shown.element("No messages to show.") != nil)
        }
    }

    @Test func aLongListOfGapsScrolls() async throws {
        try await withAgent { shown in
            shown.store.engineSwitch.ask("s1", .claude)
            shown.store.engineSwitch.sheet?.gaps = (1...200).map { "Picture \($0) of Codex" }
            try await shown.settle()
            let sheet = try #require(shown.window.attachedSheet)
            #expect(sheet.frame.height < 500, "\(sheet.frame.height)")
        }
    }

    @Test func aFailedStayOrSwitchNowShowsWhatCoreSays() async throws {
        try await withAgent(waiting: Switching(to: .claude, phase: .finishing)) { shown in
            shown.server.state.switchEnabled = false
            try await shown.press("Stay with Codex")
            #expect(shown.store.toast?.message == "unknown method sessions.switch_cancel")
            try await shown.press("Switch now")
            #expect(shown.store.toast?.message == "unknown method sessions.switch_engine")
        }
    }

    @Test func aFailedChangeInInfoShowsWhatCoreSays() async throws {
        try await withAgent { shown in
            var session = shown.session
            session.onLimit = OnLimit.shipped
            shown.server.state.upsert(session)
            shown.store.open(agent: "s1", panel: .info)
            try await shown.settle()
            shown.server.state.switchEnabled = false
            try await shown.press("Use the default")
            #expect(shown.store.toast?.message == "unknown method sessions.on_limit")
        }
    }

    @Test func outputIsFoldedAndOpens() async throws {
        try await withAgent { shown in
            try await shown.press("Claude Code, paused")
            let folded = try #require(shown.element("Output: running 3 tests"))
            #expect(folded.value(forKey: "accessibilityValue") as? String == "Folded")
            try await shown.press("Output: running 3 tests")
            #expect(shown.element("Output: running 3 tests")?.value(forKey: "accessibilityValue") as? String == "Open")
        }
    }

    /// At a limit the line offers the other engines; the working one is not among them.
    @Test func theLimitLineOffersTheEnginesThatCanStart() async throws {
        try await withAgent(limit: LimitStop(.codex, resetsAt: Date(timeIntervalSince1970: 1_800_000_000 + 3600))) { shown in
            try await shown.settle()
            #expect(shown.element("Continue with OpenCode") != nil)
            #expect(shown.element("Continue with Codex") == nil)
        }
    }

    /// A waiting switch shows what it waits for and the two ways to end the wait.
    @Test func aWaitingSwitchShowsSwitchNowAndStay() async throws {
        try await withAgent(waiting: Switching(to: .claude, phase: .finishing)) { shown in
            #expect(shown.element("Codex is finishing its task, then Claude Code goes on.") != nil)
            #expect(shown.element("Switch now") != nil)
            #expect(shown.element("Stay with Codex") != nil)
        }
        try await withAgent(waiting: Switching(to: .claude, phase: .stopping)) { shown in
            #expect(shown.element("Switching to Claude Code…") != nil)
            #expect(shown.element("Switch now") == nil)
            #expect(shown.element("Stay with Codex") == nil)
        }
    }

    @Test func theBarOffersTheOtherEnginesAndAnOlderCoreHasNone() async throws {
        try await withAgent { shown in
            #expect(shown.element("Continue with another engine") != nil)
            #expect(shown.element("Codex, working") != nil)
        }
        try await withAgent(switching: false) { shown in
            #expect(shown.element("Codex, working") == nil)
            #expect(shown.element("Continue with another engine") == nil)
        }
    }

}

private struct NoNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }
