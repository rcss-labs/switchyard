import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite(.serialized) struct InboxTests {
    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func theFourSlackSettingsOfAnOlderCoreAreNotSentBack() throws {
        let old = Data(#"{"slack_trigger_emoji":"eyes","slack_mention_days":3,"slack_mentions":false,"slack_saved":true,"slack_reactions":true}"#.utf8)
        let settings = try CoreJSON.decoder.decode(CoreSettings.self, from: old)
        #expect(settings.slackTriggerEmoji == "eyes")
        let sent = try JSONValue(encoding: settings)
        for key in ["slack_mention_days", "slack_mentions", "slack_saved", "slack_reactions"] { #expect(sent[key] == nil, "\(key)") }
    }

    @Test func theShownItemsFollowTheSourceUnseenAndSearchFilters() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.inboxSource = .jira; store.inboxUnseenOnly = true
        #expect(store.shownInbox.map(\.id) == ["i6"])
        store.inboxSource = nil; store.searchText = "terraform"
        #expect(store.shownInbox.map(\.id) == ["i7"])
    }

    @Test func theQuestionCountsOnlyShownItemsThatAreNotDismissed() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.includeDismissed = true
        await store.reloadInbox()
        store.inboxSource = .jira
        let shown = store.shownInbox
        #expect(shown.contains { $0.dismissed })
        let question = try #require(store.dismissAllQuestion())
        #expect(question.title == "Dismiss \(shown.count - 1) items?")
        #expect(question.message == "Only the items shown now are dismissed. You can still see them with Show dismissed.")
        #expect(question.buttons.map(\.title) == ["Dismiss", "Cancel"])
        store.inboxSource = .slack
        #expect(store.dismissAllQuestion()?.title == "Dismiss 1 item?")
        store.searchText = "zzzz"
        #expect(store.dismissAllQuestion() == nil)
    }

    @Test func cancellingDismissesNothing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        try #require(store.dismissAllQuestion()).resolve(.button(1))
        try await Task.sleep(for: .milliseconds(150))
        #expect(!server.receivedMethods.contains("inbox.dismiss_many"))
    }

    @Test func dismissedItemsStayListedWithShowDismissed() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.includeDismissed = true
        await store.reloadInbox()
        await store.dismissAll(["i6", "i7"])
        #expect(store.inbox.filter { ["i6", "i7"].contains($0.id) }.map(\.dismissed) == [true, true])
    }

    @Test func aFailedDismissAllSaysSoAndKeepsTheItems() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.dismissManyFailure = "the database is busy"
        await store.dismissAll(["i6"])
        #expect(store.toast != nil)
        #expect(store.inbox.contains { $0.id == "i6" })
    }

    // MARK: The selection

    /// The owner has not looked at what the app selected for them.
    @Test func anItemTheAppSelectedIsNotSeenUntilTheOwnerChoosesIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.selectInboxItemIfNone()
        let id = try #require(store.inboxSelection)
        #expect(store.sourceItem(id)?.seen == false)
        await store.showSelectedItem()
        #expect(store.sourceItem(id)?.seen == false && !server.receivedMethods.contains("inbox.open"))
        store.chooseInboxItem(id)
        #expect(await waitUntil { store.sourceItem(id)?.seen == true && server.receivedMethods.contains("inbox.open") })
    }

    @Test func dismissingTheSelectedItemSelectsItsNeighbour() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let ids = store.shownInbox.map(\.id)
        try #require(ids.count > 3)
        func dismiss(_ id: String) async throws { await store.dismiss(try #require(store.sourceItem(id))) }
        store.chooseInboxItem(ids[1])
        try await dismiss(ids[1])
        #expect(store.inboxSelection == ids[2], "the next one")
        let seen = store.sourceItem(ids[2])?.seen
        await store.showSelectedItem()
        #expect(store.sourceItem(ids[2])?.seen == seen)
        // Another one that is dismissed moves nothing.
        try await dismiss(ids[0])
        #expect(store.inboxSelection == ids[2])
        store.chooseInboxItem(try #require(ids.last))
        try await dismiss(try #require(ids.last))
        #expect(store.inboxSelection == ids[ids.count - 2], "none after it: the one before")
        for id in store.shownInbox.map(\.id) where id != store.inboxSelection { try await dismiss(id) }
        try await dismiss(try #require(store.inboxSelection))
        #expect(store.inboxSelection == nil)
    }

    // MARK: Opening an item

    private func sectionTitles(_ store: AppStore, _ id: String) -> [String] {
        store.shownItem(id)?.detail?.sections.map(\.title) ?? []
    }

    @Test func openingReadsTheWholeItemAndAListReloadKeepsIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.shownItem("i6")?.detail?.typeLabel == "Task")
        #expect(sectionTitles(store, "i6") == [])
        await store.openItem("i6")
        #expect(sectionTitles(store, "i6").first == "Description")
        #expect(store.shownItem("i6")?.seen == true)
        // Opening marks it seen and Core forgets what had changed; the owner still reads it.
        #expect(store.openedChanges["i6"] == ["status: Backlog to To Do"])
        await store.reloadInbox()
        #expect(sectionTitles(store, "i6").first == "Description")
        #expect(store.openingItems.isEmpty)
        // Looked at once more, after another item: there is nothing new any more.
        await store.openItem("i7")
        await store.openItem("i6")
        #expect(store.openedChanges["i6"] == nil)
    }

    @Test func whatIsThereIsShownWhileTheSourceIsAskedAndALateAnswerStaysWithItsItem() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.delays = ["inbox.open": .milliseconds(400)]
        store.inboxSelection = "i6"
        let first = Task { await store.openItem("i6") }
        #expect(await waitUntil { store.openingItems.contains("i6") })
        #expect(store.shownItem("i6")?.title == "Add alarm for NAT gateway port exhaustion")
        #expect(store.shownItem("i6")?.seen == true)
        server.delays = [:]
        store.inboxSelection = "i7"
        await store.openItem("i7")
        await first.value
        #expect(store.shownItem(store.inboxSelection)?.id == "i7")
        #expect(sectionTitles(store, "i7").first == "Checks")
        #expect(sectionTitles(store, "i6").first == "Description")
    }

    @Test func aSourceThatDoesNotAnswerIsSaidAndCanBeTriedAgain() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.openProblems["i6"] = "Jira did not answer in 15 seconds."
        await store.openItem("i6")
        #expect(store.openErrors["i6"] == "Jira did not answer in 15 seconds.")
        #expect(sectionTitles(store, "i6").first == "Description")
        server.state.openProblems = [:]
        await store.openItem("i6")
        #expect(store.openErrors["i6"] == nil)
        #expect(store.toast == nil)
    }

    @Test func aCoreThatCannotOpenItemsOnlyMarksThemSeen() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.openSupported = false
        try server.start()
        let store = makeStore(server: server)
        store.start(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.openItem("i6")
        #expect(server.receivedMethods.contains("inbox.mark_seen"))
        #expect(store.shownItem("i6")?.seen == true)
        #expect(store.openErrors.isEmpty && store.toast == nil)
    }

    /// An item dismissed while its source was still being asked stays dismissed.
    @Test func aLateAnswerDoesNotBringADismissedItemBack() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.delays = ["inbox.open": .milliseconds(300)]
        let opening = Task { await store.openItem("i6") }
        #expect(await waitUntil { store.openingItems.contains("i6") })
        await store.dismiss(try #require(store.sourceItem("i6")))
        await opening.value
        #expect(store.sourceItem("i6") == nil)
    }

    @Test func aSummaryTriedAgainIsReadWhenItIsReady() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(moreCases: true))
        try server.start()
        let store = makeStore(server: server)
        store.start(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.openItem("i12")
        #expect(store.shownItem("i12")?.detail?.digest?.state == .failed)
        await store.retrySummary("i12")
        #expect(store.shownItem("i12")?.detail?.digest?.state == .working)
        #expect(await waitUntil { sectionTitles(store, "i12").first == "What is asked" })
        #expect(store.shownItem("i12")?.title == "Renew the staging certificate before Monday")
    }

    @Test func aSummaryThatArrivesAfterTheOwnerLeftIsNotStillShownAsRunning() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(moreCases: true))
        try server.start()
        let store = makeStore(server: server)
        store.start(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.openItem("i12")
        store.closeItem()
        server.state.editInboxItem("i12") { $0.detail?.digest = Digest(.ready) }
        #expect(await waitUntil { store.sourceItem("i12")?.detail?.digest?.state == .ready })
        #expect(store.shownItem("i12")?.detail?.digest?.state == .ready)
    }

    @Test func anItemThatChangesWhileItIsOpenIsReadAgainAndOtherListReloadsDoNotAsk() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i6")
        func opens() -> Int { server.receivedMethods.filter { $0 == "inbox.open" }.count }
        await store.reloadInbox()
        await store.reloadInbox()
        #expect(opens() == 1)
        server.state.editInboxItem("i6") { $0.title = "Add alarms for every NAT gateway"; $0.updatedAt = Date() }
        #expect(await waitUntil { opens() == 2 })
        store.closeItem()
        server.state.editInboxItem("i6") { $0.title = "Changed again" }
        #expect(await waitUntil { store.sourceItem("i6")?.title == "Changed again" })
        #expect(opens() == 2)
    }
}
