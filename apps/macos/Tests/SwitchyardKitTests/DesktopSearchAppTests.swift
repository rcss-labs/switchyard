import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

// What the app does with the desktop's search: feeding the index, the two switches, opening a place and the
// text a link brings into the New agent form.

private actor Recorder: SearchIndexWriting {
    private(set) var log: [String] = []
    private(set) var held: Set<String> = []
    private var failing = false
    /// What the app showed when the last delete of everything arrived.
    private var onDeleteAll: (@Sendable () async -> Void)?

    func fail(_ on: Bool) { failing = on }
    func watchDeletes(_ watch: @escaping @Sendable () async -> Void) { onDeleteAll = watch }

    func put(_ items: [SearchItem]) async throws {
        if failing { throw IndexFailure() }
        log.append("put \(items.map(\.id).sorted().joined(separator: ","))")
        held.formUnion(items.map(\.id))
    }
    func delete(ids: [String]) async throws {
        if failing { throw IndexFailure() }
        log.append("delete \(ids.sorted().joined(separator: ","))")
        held.subtract(ids)
    }
    func deleteAll() async throws {
        if failing { throw IndexFailure() }
        await onDeleteAll?()
        log.append("deleteAll")
        held = []
    }
}

private struct Quiet: Notifying {
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) {}
    func ask(_ notice: AskNotice) {}
    func withdraw(_ id: String) {}
    func tell(_ id: String, title: String, body: String, sessionId: String) {}
}

@MainActor private func holds(_ recorder: Recorder, _ condition: @escaping (Set<String>) -> Bool) async -> Bool {
    for _ in 0..<250 {
        if condition(await recorder.held) { return true }
        try? await Task.sleep(for: .milliseconds(20))
    }
    return condition(await recorder.held)
}

@MainActor private func withCore(start: Bool = true, prepare: (FakeCoreServer) -> Void = { _ in },
                                 _ body: (FakeCoreServer, AppStore) async throws -> Void) async throws {
    let server = FakeCoreServer(socketPath: tempSocketPath())
    prepare(server)
    try server.start(); defer { server.stop() }
    let store = AppStore(client: CoreClient(socketPath: server.socketPath, policy: fastPolicy), notifier: Quiet())
    defer { store.stop() }
    if start {
        store.start()
        #expect(await waitUntil { store.hasLoaded })
    }
    try await body(server, store)
}

@MainActor @Suite(.serialized) struct DesktopSearchAppTests {
    // MARK: Which app feeds the index

    @Test func onlyTheInstalledAppWithItsOwnCoreIndexes() {
        let app = "com.rcsslabs.switchyard"
        #expect(SearchIndexFeed.mayIndex(environment: [:], bundleId: app))
        #expect(SearchIndexFeed.mayIndex(environment: ["SWITCHYARD_SOCKET": ""], bundleId: app))
        // make run-fake, a scenario, a snapshot tour and a test process: made-up agents.
        #expect(!SearchIndexFeed.mayIndex(environment: ["SWITCHYARD_SOCKET": "/tmp/f.sock"], bundleId: app))
        #expect(!SearchIndexFeed.mayIndex(environment: ["SWITCHYARD_SNAPSHOT_DIR": "/tmp/s"], bundleId: app))
        #expect(!SearchIndexFeed.mayIndex(environment: ["SWITCHYARD_DEFAULTS_SUITE": "x"], bundleId: app))
        #expect(!SearchIndexFeed.mayIndex(environment: [:], bundleId: "com.apple.dt.xctest.tool"))
        #expect(!SearchIndexFeed.mayIndex(environment: [:], bundleId: nil))
    }

    // MARK: The keeper

    @Test func theKeeperIsFedOnEveryChange() async throws {
        let recorder = Recorder()
        try await withCore(start: false) { server, store in
            let feed = SearchIndexFeed(store: store, keeper: SearchIndexKeeper(writer: recorder))
            defer { feed.stop() }
            try await Task.sleep(for: .milliseconds(200))
            // Nothing before the lists: it would empty the whole index at every start.
            #expect(await recorder.log.isEmpty)
            store.start()
            #expect(await holds(recorder) { $0.contains("agent:s1") && $0.contains("agent:s2") })
            #expect(await recorder.log.first == "deleteAll")

            var session = try #require(store.session("s1"))
            session.name = "renamed"
            store.apply(.sessionChanged(session))
            #expect(await waitUntilLog(recorder) { $0.last == "put agent:s1" })
            store.apply(.sessionRemoved(id: "s2"))
            #expect(await holds(recorder) { !$0.contains("agent:s2") })

            #expect(await store.saveSettings(changed(store.settings) { $0.launcher.inbox = true }))
            #expect(await holds(recorder) { $0.contains { $0.hasPrefix("item:") } })
            let item = try #require(store.inbox.first { !$0.dismissed })
            await store.dismiss(item)
            #expect(await holds(recorder) { !$0.contains("item:\(item.id)") })
        }
    }

    @Test func aCoreWithoutTheSearchGetsAnEmptyIndex() async throws {
        let recorder = Recorder()
        try await withCore(start: false, prepare: { $0.state.launcherEnabled = false }) { _, store in
            let feed = SearchIndexFeed(store: store, keeper: SearchIndexKeeper(writer: recorder))
            defer { feed.stop() }
            store.start()
            #expect(await waitUntil { store.hasLoaded })
            try await Task.sleep(for: .milliseconds(200))
            #expect(!store.launcherSupported)
            // Such a Core has no switch to turn the search off: nothing of an earlier run stays.
            #expect(await recorder.log == ["deleteAll"])
        }
    }

    @Test func aNewerCoreAfterAReconnectFillsTheIndexAgain() async throws {
        let recorder = Recorder()
        try await withCore(start: false, prepare: { $0.state.launcherEnabled = false }) { server, store in
            let feed = SearchIndexFeed(store: store, keeper: SearchIndexKeeper(writer: recorder))
            defer { feed.stop() }
            store.start()
            #expect(await waitUntilLog(recorder) { !$0.isEmpty })
            server.state.launcherEnabled = true
            server.dropClients()
            #expect(await holds(recorder) { $0.contains("agent:s1") })
        }
    }

    @Test func aListThatCouldNotBeReadEmptiesNothing() async throws {
        let recorder = Recorder()
        try await withCore(start: false, prepare: { server in
            server.override = { method, _ in method == "settings.get" ? .failure(RPCFailure(-32000, "no")) : nil }
        }) { _, store in
            let feed = SearchIndexFeed(store: store, keeper: SearchIndexKeeper(writer: recorder))
            defer { feed.stop() }
            store.start()
            #expect(await waitUntil { store.hasLoaded })
            try await Task.sleep(for: .milliseconds(200))
            // Settings that were never read say "names on": the owner may have switched them off.
            #expect(!store.listsLoaded)
            #expect(await recorder.log.isEmpty)
        }
    }

    // MARK: The switches

    @Test func offShowsOffOnlyAfterTheDelete() async throws {
        let recorder = Recorder()
        try await withCore { _, store in
            let keeper = SearchIndexKeeper(writer: recorder)
            store.searchKeeper = keeper
            let feed = SearchIndexFeed(store: store, keeper: keeper)
            defer { feed.stop() }
            #expect(await holds(recorder) { !$0.isEmpty })
            let shownAtDelete = Shown()
            await recorder.watchDeletes { await shownAtDelete.note(MainActor.run { store.settings.launcher.agents }) }
            await store.setSearchNames(false)
            #expect(await shownAtDelete.values.first == true)
            #expect(!store.settings.launcher.agents)
            #expect(await recorder.held.isEmpty)
            #expect(store.launcherProblem == nil)
            await store.setSearchNames(true)
            #expect(await holds(recorder) { !$0.isEmpty })
        }
    }

    @Test func aFailedDeleteLeavesTheSwitchOnAndSaysSo() async throws {
        let recorder = Recorder()
        try await withCore { server, store in
            store.searchKeeper = SearchIndexKeeper(writer: recorder)
            await recorder.fail(true)
            await store.setSearchNames(false)
            #expect(store.settings.launcher.agents)
            #expect(store.launcherProblem == "Could not clear the search index. Try again.")
            #expect(!server.receivedMethods.contains("settings.save"))
        }
    }

    @Test func aSettingThatCouldNotBeSavedPutsTheNamesBack() async throws {
        let recorder = Recorder()
        try await withCore { server, store in
            let keeper = SearchIndexKeeper(writer: recorder)
            store.searchKeeper = keeper
            let feed = SearchIndexFeed(store: store, keeper: keeper)
            defer { feed.stop() }
            #expect(await holds(recorder) { $0.contains("agent:s1") })
            server.override = { method, _ in method == "settings.save" ? .failure(RPCFailure(-32000, "disk full")) : nil }
            await store.setSearchNames(false)
            #expect(store.settings.launcher.agents)
            #expect(store.launcherProblem?.contains("disk full") == true)
            #expect(store.settingsError == nil)
            #expect(await holds(recorder) { $0.contains("agent:s1") })
        }
    }

    @Test func theSwitchesSaveOnlyTheirKey() async throws {
        try await withCore { server, store in
            let sent = Shown()
            server.override = { method, params in
                if method == "settings.save", case .object(let keys)? = params["settings"] { Task { await sent.note(Array(keys.keys) == ["launcher"]) } }
                return nil
            }
            await store.setSearchItems(true)
            #expect(store.settings.launcher == LauncherSettings(agents: true, inbox: true))
            #expect(await waitUntilShown(sent) == [true])
        }
    }

    @Test func aFailedDeleteOfTheInboxTitlesIsSaid() async throws {
        let recorder = Recorder()
        try await withCore { _, store in
            let keeper = SearchIndexKeeper(writer: recorder)
            store.searchKeeper = keeper
            let feed = SearchIndexFeed(store: store, keeper: keeper)
            defer { feed.stop() }
            await store.setSearchItems(true)
            let indexed = await holds(recorder) { $0.contains { $0.hasPrefix("item:") } }
            #expect(indexed)
            #expect(store.launcherProblem == nil)
            await recorder.fail(true)
            await store.setSearchItems(false)
            #expect(!store.settings.launcher.inbox)
            #expect(store.launcherProblem == "Could not clear the search index. Try again.")
        }
    }

    @Test func aServiceThatNeverAnswersCountsAsAFailure() async throws {
        try await answered(within: .seconds(5)) { end in end(nil) }
        await #expect(throws: IndexFailure.self) { try await answered(within: .milliseconds(50)) { _ in } }
        await #expect(throws: CancellationError.self) { try await answered(within: .seconds(5)) { end in end(CancellationError()) } }
    }

    // MARK: Opening a place

    @Test func aPlaceDoesNotReplaceAScreenWithATypedForm() async throws {
        try await withCore { _, store in
            var shown = 0
            store.onShowMainWindow = { shown += 1 }
            let opener = PlaceOpener(store: store, writer: nil)
            store.keepTyped("An agent for a ticket is not started.", of: UUID())
            let item = try #require(store.inbox.first)
            for place in [OpenPlace.agent("s2"), .ask("s1"), .item(item.id), .item("gone"), .questions] {
                store.toast = nil
                shown = 0
                opener.open(place)
                #expect(store.route == .inbox && store.inboxSelection != item.id, "\(place)")
                #expect(store.toast?.message == "Close the open form first.", "\(place)")
                #expect(shown > 0, "\(place)")
            }
            // The New agent form replaces nothing: it keeps its own draft.
            opener.open(.new(text: "fix it"))
            #expect(store.showNewAgent && store.newAgentLinkText == "fix it")
        }
    }

    @Test func aPlaceOpensWhatItNames() async throws {
        try await withCore { server, store in
            var shown = 0
            store.onShowMainWindow = { shown += 1 }
            let opener = PlaceOpener(store: store, writer: nil)
            opener.open(.agent("s2"))
            #expect(store.route == .agent("s2"))
            opener.open(.questions)
            #expect(store.route == .questions)
            opener.open(.ask("s1"))
            #expect(store.route == .agent("s1"))
            let item = try #require(store.inbox.first)
            opener.open(.item(item.id))
            #expect(store.route == .inbox)
            opener.open(.new(text: "fix the login"))
            #expect(store.showNewAgent && store.newAgentLinkText == "fix the login")
            #expect(shown >= 5)
            #expect(!server.receivedMethods.contains("sessions.create"))
            // The store asks Core at its start what it can do, with an empty answer: nothing of it is the opener's.
            #expect(server.receivedMethods.filter { $0 == "sessions.answer" }.count == 1)
            #expect(!server.receivedMethods.contains("workspace.suggest"))
        }
    }

    /// A web page can send an address: it must not read the item, mark it seen or have it checked.
    @Test func anItemsPlaceOnlyShowsTheInbox() async throws {
        try await withCore(prepare: { $0.state.readyEnabled = true }) { server, store in
            #expect(await waitUntil { store.ticketChecks.supported })
            let item = try #require(store.inbox.first { !$0.seen })
            PlaceOpener(store: store, writer: nil).open(.item(item.id))
            #expect(store.route == .inbox)
            // What the Inbox does with a selection, once it is on screen.
            await store.showSelectedItem()
            if let id = store.inboxSelection { await store.ticketChecks.load(id) }
            try await Task.sleep(for: .milliseconds(200))
            #expect(!server.receivedMethods.contains("inbox.open"))
            #expect(!server.receivedMethods.contains("inbox.ready"))
            #expect(store.sourceItem(item.id)?.seen == false)
        }
    }

    @Test func aHeldReturnDoesNotReachAWaitingAgent() async throws {
        try await withCore { _, store in
            // As a search result or a link names it: by the agent, not by its question.
            PlaceOpener(store: store, writer: nil).open(.agent("s1"))
            #expect(store.route == .agent("s1") && store.questionOpen)
            let key = try #require(store.ask(for: "s1")).key
            let atOnce = store.questions.accepts("s1", key, now: ProcessInfo.processInfo.systemUptime)
            #expect(!atOnce)
            // Nor the terminal, where the agent's own dialog is.
            let repeated = store.placeKeys.passes(isRepeat: true)
            #expect(!repeated)
        }
    }

    @Test func aKeyHeldFromBeforeAPlaceDoesNotReachTheTerminal() async throws {
        try await withCore { _, store in
            let before = store.placeKeys.passes(isRepeat: true)
            #expect(before)
            PlaceOpener(store: store, writer: nil).open(.agent("s2"))
            // Longer than any repeat delay makes no difference: the key was not pressed here.
            let first = store.placeKeys.passes(isRepeat: true), second = store.placeKeys.passes(isRepeat: true)
            #expect(!first && !second)
            let fresh = store.placeKeys.passes(isRepeat: false), held = store.placeKeys.passes(isRepeat: true)
            #expect(fresh && held)
        }
    }

    @Test func aQuestionOpenedByAPlaceTakesNoKeyAtOnce() async throws {
        try await withCore { _, store in
            PlaceOpener(store: store, writer: nil).open(.ask("s1"))
            #expect(store.questionOpen)
            let key = try #require(store.ask(for: "s1")).key
            let now = ProcessInfo.processInfo.systemUptime
            // As GNOME arms its answer keys: a Return held over from the search sends no draft and no Yes.
            let atOnce = store.questions.accepts("s1", key, now: now), later = store.questions.accepts("s1", key, now: now + 1)
            #expect(!atOnce && later)
            store.questions.held = .init(began: now - 5, isRepeat: false)
            let pressedBefore = store.questions.accepts("s1", key, now: now + 1)
            store.questions.held = .init(began: now + 2, isRepeat: true)
            let repeated = store.questions.accepts("s1", key, now: now + 3)
            #expect(!pressedBefore && !repeated)
        }
    }

    @Test func namesSwitchedOffElsewhereLeaveTheIndex() async throws {
        let recorder = Recorder()
        try await withCore { _, store in
            let feed = SearchIndexFeed(store: store, keeper: SearchIndexKeeper(writer: recorder))
            defer { feed.stop() }
            let indexed = await holds(recorder) { !$0.isEmpty }
            #expect(indexed)
            _ = try await store.client.saveSettings(changes: ["launcher": .object(["agents": .bool(false), "inbox": .bool(false)])])
            store.apply(.connectorsChanged)
            let emptied = await holds(recorder) { $0.isEmpty }
            #expect(emptied)
        }
    }

    @Test func aGoneAgentIsSaidAndItsItemDeleted() async throws {
        let recorder = Recorder()
        try await withCore { _, store in
            store.route = .usage
            var shown = 0
            store.onShowMainWindow = { shown += 1 }
            let opener = PlaceOpener(store: store, writer: recorder)
            opener.open(.agent("gone"))
            #expect(store.route == .usage)
            #expect(shown > 0)
            #expect(store.toast?.message == "That agent is not there any more.")
            #expect(await waitUntilLog(recorder) { $0 == ["delete agent:gone"] })
            opener.open(.ask("gone2"))
            #expect(await waitUntilLog(recorder) { $0.last == "delete ask:gone2" || $0.last == "delete agent:gone2" })
        }
    }

    @Test func aPlaceWaitsForTheListsAndTheLastOneWins() async throws {
        try await withCore(start: false) { _, store in
            let opener = PlaceOpener(store: store, writer: nil)
            opener.open(.agent("s1"))
            opener.open(.agent("s2"))
            #expect(store.route == .inbox)
            store.start()
            #expect(await waitUntil { store.route == .agent("s2") })
            #expect(store.toast == nil)
        }
    }

    @Test func aWaitingPlaceExpires() async throws {
        try await withCore(start: false) { _, store in
            let opener = PlaceOpener(store: store, writer: nil, limit: .milliseconds(100))
            opener.open(.agent("s1"))
            try await Task.sleep(for: .milliseconds(400))
            #expect(store.toast?.message == "Switchyard could not open that place in time.")
            store.start()
            #expect(await waitUntil { store.hasLoaded })
            try await Task.sleep(for: .milliseconds(300))
            #expect(store.route == .inbox)
            #expect(PlaceOpener.defaultLimit == .seconds(60))
        }
    }

    // MARK: The text of a link

    @Test func aTextOfALinkIsAskedAboutOnlyOnceEdited() {
        var linked = LinkedPrompt()
        var prompt = ""
        linked.take("fix the login page of the webshop", into: &prompt, hidden: false)
        #expect(prompt == "fix the login page of the webshop")
        #expect(linked.fromLink && linked.isAsGiven && !linked.refused)
        let asGiven = linked.mayAsk(prompt), edited = linked.mayAsk(prompt + "!")
        #expect(!asGiven && edited)
        #expect(linked.fromLink && !linked.isAsGiven)
        // Back to the given words by the owner's own hand: it is the owner's text now.
        let again = linked.mayAsk("fix the login page of the webshop")
        #expect(again)
    }

    @Test func aStrayReturnIsNoEditOfALinkText() {
        var linked = LinkedPrompt()
        var prompt = ""
        linked.take("fix the login page of the webshop", into: &prompt, hidden: false)
        for typed in [prompt + "\n", "\n" + prompt, prompt + "  \n\n"] {
            let ask = linked.mayAsk(typed)
            #expect(!ask && linked.isAsGiven, "\(typed.debugDescription)")
        }
        for typed in ["fix the  login page of the webshop", "fix the\nlogin page of the webshop", "fix the login page of the web shop"] {
            let ask = linked.mayAsk(typed)
            #expect(!ask && linked.isAsGiven, "\(typed.debugDescription)")
        }
        let edited = linked.mayAsk(prompt + "\nand the logout")
        #expect(edited && !linked.isAsGiven)
    }

    @Test func aLinkWithoutATextStillHoldsReturnBack() async throws {
        var linked = LinkedPrompt()
        var prompt = ""
        linked.take("", into: &prompt, hidden: false)
        #expect(linked.isAsGiven && !linked.fromLink && !linked.refused)
        let typed = linked.mayAsk("what I type")
        #expect(typed && !linked.isAsGiven && !linked.fromLink)
        // Nothing to add to a draft, and nothing to say about it.
        var draft = "my own words"
        var other = LinkedPrompt()
        other.take("", into: &draft, hidden: false)
        #expect(draft == "my own words" && !other.isAsGiven && !other.refused)
        try await withCore { _, store in
            PlaceOpener(store: store, writer: nil).open(.new(text: ""))
            #expect(store.showNewAgent && store.newAgentLinkText == "")
        }
    }

    @Test func aDraftInTheFormIsNotThrownAway() {
        var linked = LinkedPrompt()
        var prompt = "what I typed"
        linked.take("from a page", into: &prompt, hidden: false)
        #expect(prompt == "what I typed")
        let typed = linked.mayAsk(prompt)
        #expect(linked.refused && !linked.fromLink && typed)
        // A template hides the field: what went into it would be neither seen nor sent.
        var hidden = ""
        var other = LinkedPrompt()
        other.take("from a page", into: &hidden, hidden: true)
        #expect(hidden.isEmpty && other.refused)
    }
}

private actor Shown {
    private(set) var values: [Bool] = []
    func note(_ value: Bool) { values.append(value) }
}

@MainActor private func waitUntilShown(_ shown: Shown) async -> [Bool] {
    for _ in 0..<100 {
        if await !shown.values.isEmpty { break }
        try? await Task.sleep(for: .milliseconds(20))
    }
    return await shown.values
}

@MainActor private func waitUntilLog(_ recorder: Recorder, _ condition: ([String]) -> Bool) async -> Bool {
    for _ in 0..<250 {
        if condition(await recorder.log) { return true }
        try? await Task.sleep(for: .milliseconds(20))
    }
    return condition(await recorder.log)
}

private func changed(_ settings: CoreSettings, _ change: (inout CoreSettings) -> Void) -> CoreSettings {
    var copy = settings
    change(&copy)
    return copy
}
