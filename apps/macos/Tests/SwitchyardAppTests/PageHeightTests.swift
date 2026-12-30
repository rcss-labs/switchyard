import AppKit
import SwiftUI
import Testing
import FakeCoreKit
@testable import SwitchyardKit
@testable import Switchyard

/// A page that asks for more height than the window has pushes everything out under the toolbar. Measured in a view
/// that is in no window, at the smallest size the window can have.
@MainActor @Suite(.serialized) struct PageHeightTests {
    fileprivate static let smallest = NSSize(width: 960, height: 600)

    fileprivate func height(of model: AppModel) async throws -> CGFloat {
        let root = RootView().environment(model.store).environment(model).frame(minWidth: Self.smallest.width, minHeight: Self.smallest.height)
        let view = NSHostingView(rootView: root)
        view.appearance = NSAppearance(named: .aqua)
        view.sizingOptions = []
        view.frame = NSRect(origin: .zero, size: Self.smallest)
        // The split view asks its columns for their smallest height a moment after they appeared.
        for _ in 0..<8 { try await Task.sleep(for: .milliseconds(50)); view.layoutSubtreeIfNeeded() }
        return try #require(view.subviews.map(\.frame.height).max())
    }

    fileprivate func withModel(prepare: (FakeCoreState) -> Void = { _ in }, _ body: @MainActor (AppModel) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: "/tmp/sy-height-\(getpid()).sock", state: .sample(moreCases: true))
        server.state.enableDirectTerminals()
        prepare(server.state)
        try server.start(); defer { server.stop() }
        let store = AppStore(client: CoreClient(socketPath: server.socketPath), notifier: NoNotifier())
        let terminals = TerminalRegistry()
        terminals.locateYard = { nil }
        store.start(); defer { store.stop() }
        for _ in 0..<100 where !store.hasLoaded { try await Task.sleep(for: .milliseconds(50)) }
        try await body(AppModel(store: store, terminals: terminals))
    }

    @Test func everyStateOfTheTerminalAreaFitsTheSmallestWindow() async throws {
        try await withModel { model in
            let store = model.store, now = Date()
            @MainActor func check(_ expected: DirectPaneState, _ change: (inout Session) -> Void) async throws {
                var s = try #require(store.session("d1"))
                s.waitingReason = nil; s.state = .running; s.terminal = .none; s.createdAt = now; s.lastEventAt = now
                change(&s)
                store.apply(.sessionChanged(s)); store.open(agent: "d1")
                #expect(DirectPaneState.of(s, in: store, model: model) == expected)
                #expect(try await height(of: model) == Self.smallest.height, "\(expected)")
            }
            try await check(.interrupted) { $0.state = .waitingOnMe; $0.waitingReason = .interrupted }
            try await check(.elsewhere) { $0.terminal = .elsewhere }
            try await check(.asleep) { $0.createdAt = now.addingTimeInterval(-9 * 86_400); $0.lastEventAt = $0.createdAt }
            try await check(.starting) { $0.terminal = .wanted }
            try await check(.idle) { $0.state = .done }
            store.coreIsTooOld = true
            try await check(.coreTooOld) { _ in }
            store.coreIsTooOld = false
            model.terminals.start("d1") // there is no yard, so it says why it could not be opened
            try await check(.terminal) { $0.terminal = .wanted }
        }
    }

    @Test(arguments: ["Switchyard cannot see what this agent does. It runs; answer it in its terminal.",
                      "Switchyard cannot see what this agent does. Your first message was not sent: type it in its terminal."])
    func anAgentThatCannotBeSeenFitsTheSmallestWindow(reason: String) async throws {
        try await withModel { model in
            let store = model.store
            var session = try #require(store.session("d1"))
            session.agent = .openCode
            session.state = .running; session.waitingReason = nil; session.terminal = .elsewhere
            session.failureReason = reason
            #expect(session.bannerReason == reason)
            store.apply(.sessionChanged(session)); store.open(agent: "d1")
            #expect(try await height(of: model) == Self.smallest.height)
        }
    }

    /// With a proposal, a change and their runs open.
    @Test func theRoutinesPageFitsTheSmallestWindow() async throws {
        try await withModel(prepare: { $0.enableRoutines() }) { model in
            let store = model.store
            for _ in 0..<100 where store.routines.list.isEmpty { try await Task.sleep(for: .milliseconds(50)) }
            store.route = .routines
            for routine in store.routines.list { store.routines.showRuns(routine.id, true) }
            #expect(try await height(of: model) == Self.smallest.height)
        }
    }

    /// The bar, the card and the line of a limit stand above the terminal area together.
    @Test func anAgentWithEveryNoticeFitsTheSmallestWindow() async throws {
        try await withModel(prepare: { $0.enableWatch() }) { model in
            let store = model.store
            for _ in 0..<100 where store.collisions.loud.isEmpty { try await Task.sleep(for: .milliseconds(50)) }
            store.open(agent: "s3")
            #expect(!store.collisions.cards(of: "s3").isEmpty)
            let session = try #require(store.session("s3"))
            #expect(store.shownCircles(session) != nil)
            #expect(try await height(of: model) == Self.smallest.height)
            // With both fields for words open.
            store.tells.set("Pick a free port.", for: "circles:s3")
            let card = try #require(store.collisions.cards(of: "s3").first)
            store.tells.set(card.wordsForTheSecond, for: card.tellKey)
            #expect(try await height(of: model) == Self.smallest.height, "with the fields")
        }
    }

    @Test func theDiskPaneAndAnAgentWhoseCopyIsGoneFitTheSmallestWindow() async throws {
        try await withModel(prepare: { $0.enableCopies() }) { model in
            let store = model.store
            let before = UserDefaults.standard.string(forKey: "settings.pane")
            defer { UserDefaults.standard.set(before, forKey: "settings.pane") }
            UserDefaults.standard.set("Disk", forKey: "settings.pane")
            store.route = .settings
            for _ in 0..<100 where !store.copies.supported { try await Task.sleep(for: .milliseconds(50)) }
            #expect(try await height(of: model) == Self.smallest.height, "the pane")
            store.open(agent: "s8")
            #expect(store.session("s8")?.copyRemovedAt != nil)
            #expect(try await height(of: model) == Self.smallest.height, "the agent")
        }
    }

    /// The bar of a failed agent takes what its reason needs, and a long one scrolls in it.
    @Test func theFailedBarIsAsTallAsItsReason() async throws {
        try await withModel { model in
            /// What is left under the bar in a page of 600 points.
            @MainActor func left(_ reason: String) async throws -> CGFloat {
                var session = try #require(model.store.session("s8"))
                session.state = .failed
                session.failureReason = reason
                final class Left { var height: CGFloat = 0 }
                let left = Left()
                let page = VStack(spacing: 0) {
                    BannerRow(session: session).layoutPriority(1)
                    Color.clear.onGeometryChange(for: CGFloat.self) { $0.size.height } action: { left.height = $0 }
                }
                let view = NSHostingView(rootView: page.environment(model.store).environment(model).frame(width: 700, height: 600))
                view.frame = NSRect(x: 0, y: 0, width: 700, height: 600)
                for _ in 0..<6 { try await Task.sleep(for: .milliseconds(50)); view.layoutSubtreeIfNeeded() }
                return left.height
            }
            let one = try await left("It ended before it answered.")
            #expect(one > 540, "one line")
            let long = try await left(String(repeating: "A line of the reason.\n", count: 80))
            #expect(long > 380 && long < one - 80, "many lines")
        }
    }

    /// The rows about sources with a problem stand above the list of items.
    @Test func theInboxWithSourceProblemsFitsTheSmallestWindow() async throws {
        try await withModel { model in
            let store = model.store
            store.route = .inbox
            #expect(!store.shownInbox.isEmpty)
            let plain = try await height(of: model)
            #expect(plain == Self.smallest.height, "without problems")
            store.previewConnectors([
                ConnectorStatus(name: "jira", configured: true, state: .connected, problem: "The value 'ABX' does not exist for the field 'project'."),
                ConnectorStatus(name: "github", configured: true, state: .refused, problem: "GitHub no longer accepts this token."),
                ConnectorStatus(name: "slack", configured: true, state: .incomplete, account: "sam", missing: ["todos:read"])])
            #expect(store.sourceProblems.count == 3)
            let marked = try await height(of: model)
            #expect(marked == Self.smallest.height, "with problems")
        }
    }

    @Test(arguments: ["General", "Sources", "Repositories", "Credentials", "Hosts", "Templates"])
    func theSettingsPagesFitTheSmallestWindow(pane: String) async throws {
        // Connected cards are the widest: two buttons beside the words.
        try await withModel(prepare: { state in for name in ["jira", "github", "slack", "onepassword"] { state.setConnector(name, .connected) } }) { model in
            let before = UserDefaults.standard.string(forKey: "settings.pane")
            defer { UserDefaults.standard.set(before, forKey: "settings.pane") }
            UserDefaults.standard.set(pane, forKey: "settings.pane")
            model.store.route = .settings
            let measured = try await height(of: model)
            #expect(measured == Self.smallest.height)
        }
    }

    @Test func theLongestTextsAboveTheTerminalFitTheSmallestWindow() async throws {
        try await withModel { model in
            let store = model.store
            // The longest path macOS allows.
            let path = "/Users/me/" + (0..<4).map { String(repeating: "folder-\($0)-", count: 28) }.joined(separator: "/")
            var failed = try #require(store.session("s7"))
            failed.failureReason = String(repeating: "Could not make \(path). ", count: 5)
            store.apply(.sessionChanged(failed)); store.open(agent: "s7")
            #expect(try await height(of: model) == Self.smallest.height, "failure")
        }
    }

    @Test func theNewAgentSheetFitsTheSmallestWindow() async throws {
        try await withModel { model in
            let sheet = NSHostingView(rootView: NewAgentSheet().environment(model.store).environment(model))
            #expect(sheet.fittingSize.height <= Self.smallest.height, "the sheet is \(sheet.fittingSize.height) high")
        }
    }

    /// The sheets that 0.1.10 adds or makes longer.
    @Test func theSheetsOfTemplatesAndSeveralAgentsFitTheSmallestWindow() async throws {
        try await withModel { model in
            let store = model.store
            let long = AgentTemplate(name: "Fix", firstPrompt: (1...8).map { "Step \($0): look at {blank \($0)} and say what you find there." }.joined(separator: "\n\n"))
            let save = NSHostingView(rootView: SaveTemplateSheet(template: long).environment(store).environment(model))
            #expect(save.fittingSize.height <= Self.smallest.height, "save as template is \(save.fittingSize.height) high")
            let plan = store.makeStartPlan(store.inbox.map(\.id))
            plan.use(long)
            let start = NSHostingView(rootView: StartAgentsSheet(plan: plan).environment(store).environment(model))
            #expect(start.fittingSize.height <= Self.smallest.height, "start agents is \(start.fittingSize.height) high")
            #expect(await store.templates.write(long) != nil)
            store.newAgentTemplate = store.templates.list.last?.id
            let new = NSHostingView(rootView: NewAgentSheet().environment(store).environment(model))
            #expect(new.fittingSize.height <= Self.smallest.height, "new agent from a long template is \(new.fittingSize.height) high")
        }
    }

    @Test func theLongestCredentialFormFitsTheSmallestWindow() async throws {
        try await withModel { model in
            // AWS Secrets Manager shows the most fields.
            let form = CredentialForm(binding: CredentialBinding(name: "docdb", kind: .awsSecretsManager, reference: "dev/docdb"))
            let sheet = NSHostingView(rootView: CredentialEditor(form: form, isNew: true).environment(model.store).environment(model))
            let height = sheet.fittingSize.height
            #expect(height > 300 && height <= Self.smallest.height, "the sheet is \(height) high")
        }
    }

    @Test func theInboxIsNoWiderThanTheSmallestWindow() async throws {
        try await withModel { model in
            model.store.route = .inbox
            let root = RootView().environment(model.store).environment(model).frame(minWidth: Self.smallest.width, minHeight: Self.smallest.height)
            let view = NSHostingView(rootView: root)
            view.sizingOptions = []
            view.frame = NSRect(origin: .zero, size: Self.smallest)
            // SwiftUI sizes what scrolls only in a window: a wide table or code block of the open ticket. This one is never shown.
            let window = NSWindow(contentRect: view.frame, styleMask: .borderless, backing: .buffered, defer: true)
            window.isReleasedWhenClosed = false
            window.contentView = view
            for _ in 0..<8 { try await Task.sleep(for: .milliseconds(50)); view.layoutSubtreeIfNeeded() }
            // What a scroll view cuts off takes no width of the window.
            func right(_ v: NSView) -> CGFloat {
                v.subviews.map { max($0.convert($0.bounds, to: view).maxX, $0 is NSClipView ? 0 : right($0)) }.max() ?? 0
            }
            #expect(right(view) <= Self.smallest.width, "something ends at \(right(view))")
        }
    }

    /// Laying out every block of a very long ticket at once took seconds.
    @Test func aVeryLongTicketIsOnScreenQuickly() {
        var text = ""
        while text.utf8.count < 100_000 {
            text += "## Heading\n\nSome **bold** text with `code` and a [link](https://a.example) that is long enough to wrap once.\n\n- one\n- two\n\n| a | b |\n|---|---|\n| 1 | 2 |\n\n"
        }
        _ = MarkdownCache.shared.document(text)   // the reading has its own test; this one is about drawing
        let began = Date()
        let view = NSHostingView(rootView: ScrollView { MarkdownView(text: text) })
        view.sizingOptions = []
        view.frame = NSRect(x: 0, y: 0, width: 700, height: 800)
        let window = NSWindow(contentRect: view.frame, styleMask: .borderless, backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = view
        view.layoutSubtreeIfNeeded()
        #expect(Date().timeIntervalSince(began) < 2, "it took \(Date().timeIntervalSince(began)) s")
    }

    /// Drawn whole, 3,000 rows or 5,000 items stopped the app for a quarter of a minute.
    @Test func aVeryLongListAndTableAreOnScreenQuickly() {
        let table = "| a | b | c |\n|---|---|---|\n" + String(repeating: "| row | some words | ok |\n", count: 3_000)
        // On macOS 26 each list inside a list took three times as long as the one in it: 9 s for these twelve.
        let nested = String(repeating: "- ", count: 12) + "x"
        // Callouts inside each other took ten times as long with every two of them.
        let callouts = (1...6).map { depth in
            ["**Note**", "", "words", ""].map { String(repeating: "> ", count: depth) + $0 + "\n" }.joined()
        }.joined()
        for text in [table, String(repeating: "- an item of the list\n", count: 5_000), String(repeating: "> - ", count: 20_000) + "x", nested, callouts] {
            _ = MarkdownCache.shared.document(text)
            let began = Date()
            _ = onScreen(MarkdownView(text: text))
            #expect(Date().timeIntervalSince(began) < 4, "it took \(Date().timeIntervalSince(began)) s")
        }
    }

    /// Reading a megabyte takes seconds: the screen does not wait for it.
    @Test func aLongTextIsReadAwayFromTheMainThread() async throws {
        let text = "Long. " + String(repeating: "**b** *i* `c` ~~s~~ [l](https://a.example) ", count: 24_000)
        let began = Date()
        let view = onScreen(MarkdownView(text: text))
        #expect(Date().timeIntervalSince(began) < 3, "it took \(Date().timeIntervalSince(began)) s")
        for _ in 0..<600 where MarkdownCache.shared.known(MarkdownSource(text)) == nil {
            try await Task.sleep(for: .milliseconds(100)); view.layoutSubtreeIfNeeded()
        }
        #expect(MarkdownCache.shared.known(MarkdownSource(text)) != nil)
    }

    @Test func aChecklistItemWithNoWordsIsStillALineHigh() {
        func height(_ text: String) -> CGFloat {
            _ = MarkdownCache.shared.document(text)
            return NSHostingView(rootView: MarkdownView(text: text).frame(width: 300)).fittingSize.height
        }
        #expect(height("- [ ]\n- [ ]\n- [ ]") == height("- [ ] a\n- [ ] a\n- [ ] a"))
        #expect(height("- [ ]\n  - a") == height("- [ ] a\n  - a"), "its marker is not over the nested list")
    }

    /// The marker is drawn over the room beside its item: VoiceOver still has to say it first.
    @Test func voiceOverSaysTheMarkerBeforeItsItem() async throws {
        // SwiftUI makes its accessibility tree only for who asks, as VoiceOver does, and in a window that is shown.
        for attribute in ["AXEnhancedUserInterface", "AXManualAccessibility"] {
            NSApplication.shared.perform(NSSelectorFromString("accessibilitySetValue:forAttribute:"), with: NSNumber(value: true), with: attribute)
        }
        let text = "- [x] done words\n  - nested words\n\n9. nine words\n\n> **Warning**\n>\n> callout words"
        _ = MarkdownCache.shared.document(text)
        let view = NSHostingView(rootView: MarkdownView(text: text).frame(width: 400))
        view.frame = NSRect(x: 0, y: 0, width: 400, height: 400)
        let window = NSWindow(contentRect: view.frame, styleMask: .borderless, backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        window.orderFrontRegardless()
        // Far outside every screen: the owner must not see it.
        window.setFrameOrigin(NSPoint(x: -30_000, y: -30_000))
        defer { window.orderOut(nil) }
        func spoken(_ element: Any) -> [String] {
            guard let object = element as? NSObject else { return [] }
            func get(_ key: String) -> Any? { object.responds(to: NSSelectorFromString(key)) ? object.value(forKey: key) : nil }
            let own = [get("accessibilityLabel"), get("accessibilityValue")].compactMap { $0 as? String }.filter { !$0.isEmpty }
            return own + ((get("accessibilityChildren") as? [Any]) ?? []).flatMap(spoken)
        }
        for _ in 0..<40 where spoken(view).count < 9 { try await Task.sleep(for: .milliseconds(50)); view.layoutSubtreeIfNeeded() }
        #expect(spoken(view) == ["Done", "done words", "•", "nested words", "9.", "nine words", "Warning", "Warning", "callout words"])
    }

    private func onScreen(_ content: some View) -> NSView {
        let view = NSHostingView(rootView: ScrollView { content })
        view.sizingOptions = []
        view.frame = NSRect(x: 0, y: 0, width: 760, height: 800)
        // SwiftUI sizes what scrolls only in a window. This one is never shown.
        let window = NSWindow(contentRect: view.frame, styleMask: .borderless, backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = view
        view.layoutSubtreeIfNeeded()
        return view
    }

    /// "Open in GitHub" broke into two lines in the inbox at the smallest window (the item column is 340 wide at least).
    @Test func theInboxItemHeaderStaysOnOneLineInTheNarrowestColumn() async throws {
        let item = SourceItem(id: "g1", source: .github, externalId: "rcss-labs/switchyard#1234", url: "https://github.com/rcss-labs/switchyard/pull/1234",
                              title: "t", body: "", status: "Open")
        let oneLine = NSHostingView(rootView: Label("Open in GitHub", systemImage: "arrow.up.right.square").lineLimit(1).fixedSize()).fittingSize.height
        let header = NSHostingView(rootView: InboxDetailHeader(item: item, jiraBaseUrl: "").frame(width: 360))
        let size = header.fittingSize
        #expect(size.height <= oneLine + 8, "the header is \(size.height) high, one line is \(oneLine)")
    }

    @Test func aCardThatDoesNotFitScrollsToItsButton() async throws {
        let text = String(repeating: "Every word of this can be read. ", count: 40)
        let view = NSHostingView(rootView: PaneCard(icon: "hourglass", text: text, button: "Start", action: {}))
        view.sizingOptions = []
        // SwiftUI sizes the content of a scroll view only in a window. This one is never shown.
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 300, height: 150), styleMask: .borderless, backing: .buffered, defer: true)
        window.isReleasedWhenClosed = false
        window.contentView = view
        for _ in 0..<4 { try await Task.sleep(for: .milliseconds(50)); view.layoutSubtreeIfNeeded() }
        func scrollView(in view: NSView) -> NSScrollView? { view as? NSScrollView ?? view.subviews.lazy.compactMap(scrollView).first }
        let page = try #require(scrollView(in: view)?.documentView)
        let words = NSHostingView(rootView: Text(text).font(.headline).frame(width: 220)).fittingSize.height
        #expect(page.frame.height > words)
    }
}

private struct NoNotifier: Notifying { func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {} }

extension PageHeightTests {
    /// 0.1.15: the branches, what was left running (also while the graphs still collect), and each new panel.
    @Test func theInstrumentsFitTheSmallestWindow() async throws {
        try await withModel(prepare: { $0.enableInstruments() }) { model in
            let store = model.store
            for _ in 0..<100 where !store.instrumentsKnown { try await Task.sleep(for: .milliseconds(50)) }
            for route in [Route.branches, .machine] {
                store.route = route
                #expect(try await height(of: model) == Self.smallest.height, "\(route)")
            }
            for panel in [AgentPanel.files, .environment, .bundles] {
                store.open(agent: "s1", panel: panel)
                #expect(try await height(of: model) == Self.smallest.height, "\(panel)")
            }
        }
    }
}

extension PageHeightTests {
    /// With the account lines the sheet for several tickets still fits.
    @Test func startingSeveralTicketsFitsTheSmallestWindow() async throws {
        try await withModel(prepare: { $0.enableInstruments(); $0.attachmentsEnabled = true }) { model in
            let store = model.store
            for _ in 0..<100 where store.inbox.isEmpty || !store.accounts.supported { try await Task.sleep(for: .milliseconds(50)) }
            let plan = store.makeStartPlan(store.inbox.prefix(8).map(\.id))
            for line in plan.lines { plan.setIncluded(true, for: line.id) }
            for (n, line) in plan.lines.enumerated() { plan.setHost("box\(n % 4)", for: line.id) }
            let view = NSHostingView(rootView: StartAgentsSheet(plan: plan).environment(store).environment(model))
            #expect(view.fittingSize.height <= Self.smallest.height, "the sheet is \(view.fittingSize.height) high")
        }
    }
}

extension PageHeightTests {
    /// A window that cannot be seen keeps its views: they stop asking.
    @Test func nothingIsReadForAWindowThatCannotBeSeen() async throws {
        try await withModel(prepare: { $0.enableInstruments() }) { model in
            let store = model.store
            for _ in 0..<100 where !store.branches.supported || store.sessions.isEmpty { try await Task.sleep(for: .milliseconds(50)) }
            var windows: [NSWindow] = []
            @MainActor func never(_ view: some View) {
                // Never ordered in: nobody can see it.
                let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 900, height: 600), styleMask: .borderless, backing: .buffered, defer: true)
                window.isReleasedWhenClosed = false
                window.contentView = NSHostingView(rootView: view.environment(store).environment(model))
                window.contentView?.layoutSubtreeIfNeeded()
                windows.append(window)
            }
            never(BranchesView())
            never(EnvironmentTab(session: try #require(store.sessions.first)))
            try await Task.sleep(for: .milliseconds(600))
            #expect(store.branches.view == nil)
            #expect(store.toolbox.of(store.sessions[0].id) == nil)
        }
    }
}

extension PageHeightTests {
    /// The servers of an agent, with a key to accept and with none, take no height of their own.
    @Test func theServersPanelFitsTheSmallestWindow() async throws {
        try await withModel(prepare: { $0.enableServers() }) { model in
            let store = model.store
            for _ in 0..<100 where !store.servers.supported { try await Task.sleep(for: .milliseconds(50)) }
            for agent in ["s1", "s3", "s4", "s6"] {
                store.open(agent: agent, panel: .servers)
                #expect(try await height(of: model) == Self.smallest.height, "\(agent)")
            }
        }
    }
}
