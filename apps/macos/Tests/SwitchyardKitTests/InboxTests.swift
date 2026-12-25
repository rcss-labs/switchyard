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

    // MARK: Yumdrake

    private let run = SourceItem(id: "y1", source: .yumdrake, externalId: "yum.acme.example:8443/7/4812", url: "https://yum.acme.example:8443/runs/4812",
                                 title: "Deploy backends, staging", body: "", status: "Failed")

    @Test func aRunIsNamedByItsNumber() {
        #expect(run.number == "#4812")
        #expect(run.readableId == "#4812")
        #expect(run.numberedTitle(separator: " ") == "#4812 Deploy backends, staging")
        #expect(BranchNaming.suggest(for: run) == "run-4812-deploy-backends-staging")
    }

    /// Only an address of the server that is set is opened.
    @Test func aRunIsOpenedInYumdrake() {
        let server = "https://yum.acme.example:8443"
        #expect(ExternalLinks.link(for: run, jiraBaseUrl: "", yumdrakeUrl: server)?.label == "Open in Yumdrake")
        func opens(_ url: String, _ set: String, _ source: SourceKind = .yumdrake) -> Bool {
            ExternalLinks.safeURL(url, source: source, yumdrakeUrl: set) != nil
        }
        #expect(!opens(server + "/runs/1", ""))
        #expect(!opens("https://evil.example:8443/runs/1", server))
        #expect(!opens("https://yum.acme.example/runs/1", server))
        #expect(!opens("http://yum.acme.example:8443/runs/1", server))
        #expect(opens("https://YUM.acme.example:443/runs/1", "https://yum.acme.example"))
        // A server on this computer is on http; no other is.
        for host in ["localhost", "127.0.0.1", "[::1]"] {
            #expect(opens("http://\(host):18280/runs/1", "http://\(host):18280"), "\(host)")
            #expect(!opens("http://\(host):18280/runs/1", "http://\(host):18280", .github), "\(host)")
        }
        #expect(!opens("http://yum.acme.example/runs/1", "http://yum.acme.example"))
    }

    @Test func theFilterOffersYumdrakeOnlyWithACoreThatKnowsIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var settings = store.settings
        settings.enabledSources = [.jira, .yumdrake]
        #expect(await store.saveSettings(settings))
        #expect(store.filterSources == [.jira, .yumdrake])
        store.previewConnectors([FakeCoreState.entry("jira", .connected)])
        #expect(store.filterSources == [.jira])
    }

    @Test func anAgentIsFoundByTheNumberOfItsRun() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.addInboxItem(run)
        #expect(await waitUntil { store.inbox.contains { $0.id == "y1" } })
        var agent = Session(id: "s9", name: "n", host: localHostName, path: "/tmp/s9")
        agent.sourceItemId = "y1"
        store.searchText = "#4812"
        #expect(store.matchesSearch(agent))
    }

    @Test func theEmptyInboxNamesYumdrakeOnlyWithACoreThatKnowsIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.previewConnectors([FakeCoreState.entry("yumdrake", .notSet)])
        #expect(store.noSourcesWords == "Enable Jira, GitHub, Slack or Yumdrake in Settings to see assigned tickets, review requests, marked Slack messages and your failed runs here.")
        #expect(store.emptyInboxWords.hasPrefix("New tickets, pull requests, marked Slack messages and your failed Yumdrake runs appear here after the next poll (every "))
        store.previewConnectors([FakeCoreState.entry("jira", .connected)])
        #expect(store.noSourcesWords == "Turn on Jira, GitHub or Slack in Settings and the items assigned to you will show up here.")
        #expect(store.emptyInboxWords.hasPrefix("New tickets, pull requests and marked Slack messages appear here after the next poll (every "))
    }

    /// Core sends what failed as plain rows and no body.
    @Test func theSampleRunIsShapedAsCoreSendsIt() throws {
        let sample = InboxSamples.yumdrake(now: Date())
        #expect(sample.body.isEmpty)
        let section = try #require(sample.detail?.sections.first)
        #expect(section.title == "What failed" && section.markdown == nil)
        #expect(section.links.map(\.key) == ["roll-backends / orders", nil])
        #expect(section.links.first?.title == "tasks keep stopping, exit code 1")
        #expect(sample.detail?.chips.map(\.text) == ["Failed, 3 of 4"])
    }

    /// A filter that was saved would leave the list empty, with nothing on screen to take it off.
    @Test func theYumdrakeFilterIsDroppedOnceCoreIsKnownToLackIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.inboxSource = .yumdrake
        store.previewConnectors([FakeCoreState.entry("yumdrake", .connected)])
        #expect(store.inboxSource == .yumdrake)
        await store.reloadConnectors()
        #expect(store.inboxSource == .yumdrake)
        server.override = { method, _ in method == "connectors.list" ? .failure(RPCFailure(-32603, "disk full")) : nil }
        store.previewConnectors([])
        #expect(store.inboxSource == nil)
        store.inboxSource = .yumdrake
        await store.reloadConnectors()
        #expect(store.inboxSource == .yumdrake, "a failed reading says nothing")
        server.override = { method, _ in method == "connectors.list" ? .failure(RPCFailure(-32601, "method not found")) : nil }
        await store.reloadConnectors()
        #expect(store.inboxSource == nil)
        store.inboxSource = .jira
        await store.reloadConnectors()
        #expect(store.inboxSource == .jira)
    }

    @Test func aRunTakesNoCommentAndNoTicketCheck() async throws {
        #expect(!run.takesComments)
        #expect(SourceItem(id: "i", source: .jira, externalId: "DO-1", url: "", title: "t", body: "", status: "").takesComments)
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.ticketChecks.supported = true
        #expect(!store.ticketChecks.isShown(for: run))
    }

    @Test func aRunIsFoundByItsNumberAndFilteredByItsSource() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.addInboxItem(run)
        #expect(await waitUntil { store.inbox.contains { $0.id == "y1" } })
        store.searchText = "#4812"
        #expect(store.shownInbox.map(\.id) == ["y1"])
        store.searchText = ""; store.inboxSource = .yumdrake
        #expect(store.shownInbox.map(\.id) == ["y1"])
    }

    @Test func theNoticeOfAnOpenedAgentOpensIt() async throws {
        #expect(try CoreJSON.decoder.decode([NoticeKind].self, from: Data(#"["agent_opened"]"#.utf8)) == [.agentOpened])
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.openFromNotice(kind: .agentOpened, sessionId: "s2")
        #expect(store.route == .agent("s2"))
    }

    // MARK: The selection

    /// The pauses of the wait before an item that the app selected is read; `at` runs during a pause.
    private final class Dwell {
        var pauses = 0, visible = true
        var at: [Int: () async -> Void] = [:]
        var waited: Double { Double(pauses) / 10 }
    }

    private func dwelling(_ store: AppStore) -> Dwell {
        let dwell = Dwell()
        store.inboxPause = { duration in
            #expect(duration == .milliseconds(100))
            dwell.pauses += 1
            await dwell.at[dwell.pauses]?()
        }
        store.inboxOnScreen = { dwell.visible }
        return dwell
    }

    private func opens(_ server: FakeCoreServer) -> Int { server.receivedMethods.filter { $0 == "inbox.open" }.count }

    /// It is read whole once it has stayed selected where it can be seen; time out of sight does not count.
    @Test(arguments: [0, 10]) func anItemTheAppSelectedIsReadAfterItStayedOnAVisibleScreen(hidden: Int) async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let dwell = dwelling(store)
        dwell.visible = hidden == 0
        dwell.at[hidden] = { dwell.visible = true }
        dwell.at[hidden + 14] = { #expect(self.opens(server) == 0) }
        store.selectInboxItemIfNone()
        let id = try #require(store.inboxSelection)
        await store.showSelectedItem()
        #expect(dwell.pauses == max(15, hidden + 14))
        #expect(opens(server) == 1 && store.sourceItem(id)?.seen == true && !sectionTitles(store, id).isEmpty)
    }

    @Test func aClickReadsAtOnceAndLeavingOrAnotherSelectionCancelsTheWait() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let dwell = dwelling(store)
        store.selectInboxItemIfNone()
        let id = try #require(store.inboxSelection)
        dwell.at[3] = { store.closeItem() }
        await store.showSelectedItem()
        #expect(dwell.pauses == 3 && opens(server) == 0 && store.sourceItem(id)?.seen == false, "the Inbox was left")
        dwell.at[6] = { store.chooseInboxItem(id) }
        await store.showSelectedItem()
        #expect(dwell.pauses == 6, "nothing is left to wait for")
        #expect(await waitUntil { store.sourceItem(id)?.seen == true })
        #expect(opens(server) == 1)
    }

    @Test func dismissingSeveralQuicklyReadsNoneInBetween() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let dwell = dwelling(store)
        store.selectInboxItemIfNone()
        for pause in [3, 6] {
            dwell.at[pause] = {
                guard let item = store.sourceItem(store.inboxSelection) else { return }
                await store.dismiss(item)
            }
        }
        // As the view does: each new selection is shown, and the wait of the one before ends.
        await store.showSelectedItem()
        await store.showSelectedItem()
        #expect(opens(server) == 0)
        await store.showSelectedItem()
        #expect(opens(server) == 1 && dwell.pauses == 6 + 15)
    }

    @Test func dismissingTheSelectedItemSelectsItsNeighbour() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let ids = store.shownInbox.map(\.id)
        try #require(ids.count > 3)
        func dismiss(_ id: String) async throws { await store.dismiss(try #require(store.sourceItem(id))) }
        store.chooseInboxItem(ids[1])
        try await dismiss(ids[1])
        #expect(store.inboxSelection == ids[2], "the next one")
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

    // A list asked for before the dismissal and answered after it still holds the item.
    @Test func aListThatAnswersLateBringsNothingBack() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let old = try JSONValue(encoding: store.inbox)
        let late = Once()
        server.override = { method, _ in
            guard method == "inbox.list", late.take() else { return nil }
            Thread.sleep(forTimeInterval: 0.3)
            return .success(old)
        }
        let reload = Task { await store.reloadInbox() }
        #expect(await waitUntil { server.receivedMethods.filter { $0 == "inbox.list" }.count >= 2 })
        await store.dismiss(try #require(store.sourceItem("i6")))
        await reload.value
        #expect(store.sourceItem("i6") == nil)
    }

    private final class Once: @unchecked Sendable {
        private let lock = NSLock()
        private var taken = false
        func take() -> Bool { lock.withLock { defer { taken = true }; return !taken } }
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
