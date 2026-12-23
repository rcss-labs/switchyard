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

    @Test func settingsFromAnOlderCoreShowEverySlackTypeForSevenDays() throws {
        let s = try CoreJSON.decoder.decode(CoreSettings.self, from: Data("{}".utf8))
        #expect(s.slackMentionDays == 7 && s.slackMentions && s.slackSaved && s.slackReactions)
    }

    @Test func theSlackSettingsGoToCoreAndBack() throws {
        var s = CoreSettings()
        s.slackMentionDays = 0; s.slackMentions = false; s.slackSaved = false; s.slackReactions = false
        let json = try JSONValue(encoding: s)
        #expect(json["slack_mention_days"] != nil && json["slack_mentions"] == .bool(false))
        #expect(json["slack_saved"] == .bool(false) && json["slack_reactions"] == .bool(false))
        #expect(try CoreJSON.decoder.decode(CoreSettings.self, from: CoreJSON.encoder.encode(s)) == s)
    }

    @Test func theDaysFieldTakesOnlyZeroTo365() {
        var s = CoreSettings()
        s.slackMentionDaysText = "30"
        #expect(s.slackMentionDays == 30 && s.slackMentionDaysText == "30")
        s.slackMentionDaysText = "4000"
        #expect(s.slackMentionDays == 365)
        s.slackMentionDaysText = "-12 days"
        #expect(s.slackMentionDays == 12)
        s.slackMentionDaysText = ""
        #expect(s.slackMentionDays == 0)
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
}
