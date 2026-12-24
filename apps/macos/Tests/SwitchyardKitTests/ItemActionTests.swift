import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Changing an item".
@MainActor @Suite(.serialized) struct ItemActionTests {
    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    private func action(_ store: AppStore, _ item: String, _ id: String) throws -> ItemAction {
        try #require(store.shownItem(item)?.detail?.actions.first { $0.id == id })
    }

    private func count(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    @Test func anActionWithAnInputThisAppDoesNotKnowIsLeftOut() throws {
        let json = #"{"type_label":"Task","actions":[{"id":"status","label":"Status","input":"choice","options":[{"value":"31","label":"Done"},{"value":"41","label":"Released","url":"https://acme.atlassian.net/browse/DO-1"}]},{"id":"log","label":"Log time","input":"duration"},{"id":"comment","label":"Comment","input":"text","blocked":"The token may not write."}]}"#
        let detail = try CoreJSON.decoder.decode(ItemDetail.self, from: Data(json.utf8))
        #expect(detail.actions.map(\.id) == ["status", "comment"])
        #expect(detail.actions[0].options.map(\.url) == [nil, "https://acme.atlassian.net/browse/DO-1"])
        #expect(detail.actions[1].blocked == "The token may not write.")
        #expect(try CoreJSON.decoder.decode(ItemDetail.self, from: Data(#"{"type_label":"Task"}"#.utf8)).actions.isEmpty)
    }

    @Test func twoClicksSendOnceAndTheItemIsShownAsTheServiceReturnsIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i6")
        let status = try action(store, "i6", "status")
        server.delays = ["inbox.act": .milliseconds(300)]
        async let first: Void = store.itemActions.send(status, value: "21", on: "i6")
        #expect(await waitUntil { store.itemActions.sending["i6"] == "status" })
        await store.itemActions.send(status, value: "21", on: "i6")
        await first
        #expect(count(server, "inbox.act") == 1)
        #expect(store.shownItem("i6")?.detail?.chips.first?.text == "In Progress")
        #expect(store.itemActions.sending.isEmpty)
        #expect(store.itemActions.problems["i6"] == nil)
    }

    @Test func aTypedCommentSurvivesAnotherItemAReloadAndARefusal() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i6")
        let comment = try action(store, "i6", "comment")
        store.itemActions.setText("I take it on Monday {soon}", for: "i6")
        await store.openItem("i7")
        await store.reloadInbox()
        #expect(store.itemActions.text("i6") == "I take it on Monday {soon}")
        #expect(store.itemActions.text("i7") == "")

        server.override = { method, _ in
            method == "inbox.act" ? .failure(RPCFailure(CoreError.refusedCode, "The token may not write comments.", data: ["reason": "The token may not write comments."])) : nil
        }
        let reads = count(server, "inbox.open")
        await store.itemActions.send(comment, on: "i6")
        #expect(store.itemActions.problems["i6"] == "The token may not write comments.")
        #expect(store.itemActions.text("i6") == "I take it on Monday {soon}")
        #expect(count(server, "inbox.open") == reads + 1)

        server.override = nil
        await store.itemActions.send(comment, on: "i6")
        #expect(store.itemActions.text("i6") == "")
        #expect(store.itemActions.problems["i6"] == nil)
        let comments = store.shownItem("i6")?.detail?.sections.first { $0.title == "Comments" }?.comments
        #expect(comments?.last?.markdown == "I take it on Monday {soon}")
    }

    @Test func anUnclearAnswerReadsTheItemAgainAndNeverSendsAgain() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i7")
        let approve = try action(store, "i7", "approve")
        store.itemActions.setText("Looks right", for: "i7")
        server.override = { method, _ in
            method == "inbox.act" ? .failure(RPCFailure(CoreError.unreachableCode, "GitHub did not answer. Look before you try again.")) : nil
        }
        let reads = count(server, "inbox.open")
        await store.itemActions.send(approve, on: "i7")
        #expect(count(server, "inbox.act") == 1)
        #expect(count(server, "inbox.open") == reads + 1)
        #expect(store.itemActions.problems["i7"] == "GitHub did not answer. Look before you try again.")
        #expect(store.itemActions.text("i7") == "Looks right")
    }

    @Test func aTextActionNeedsWordsAndAnOptionalOneDoesNot() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i7")
        store.itemActions.setText("  \n ", for: "i7")
        await store.itemActions.send(try action(store, "i7", "request_changes"), on: "i7")
        #expect(count(server, "inbox.act") == 0)
        await store.itemActions.send(try action(store, "i7", "approve"), on: "i7")
        #expect(server.state.actRequests.map(\.action) == ["approve"])
        #expect(server.state.actRequests.first?.value == nil)
    }

    @Test func aChangeThatCouldNotBeReadBackSaysSo() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i6")
        server.state.actDetailError = "The change was made, but Jira did not answer."
        store.itemActions.setText("Done by hand", for: "i6")
        await store.itemActions.send(try action(store, "i6", "comment"), on: "i6")
        #expect(store.openErrors["i6"] == "The change was made, but Jira did not answer.")
        #expect(store.itemActions.text("i6") == "")
        #expect(store.shownItem("i6")?.detail?.sections.isEmpty == false)
    }

    @Test func doneTakesAMessageOffTheList() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i8")
        await store.itemActions.send(try action(store, "i8", "done"), on: "i8")
        #expect(!store.inbox.contains { $0.id == "i8" })
    }

    @Test func aDraftIsWrittenIntoTheFieldAfterWhatIsTypedAndSendsNothing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i6")
        await store.itemActions.draft("i6")
        let draft = store.itemActions.text("i6")
        #expect(!draft.isEmpty)
        await store.itemActions.draft("i6")
        #expect(store.itemActions.text("i6") == draft + "\n\n" + draft)
        #expect(count(server, "inbox.act") == 0)
        #expect(store.itemActions.drafting.isEmpty)

        server.override = { method, _ in
            method == "inbox.draft_comment" ? .failure(RPCFailure(CoreError.unreachableCode, "Claude Code is not installed.")) : nil
        }
        await store.itemActions.draft("i6")
        #expect(store.itemActions.problems["i6"] == "Claude Code is not installed.")
        #expect(store.itemActions.text("i6") == draft + "\n\n" + draft)
    }

    @Test func peopleAreFoundByName() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await store.itemActions.people("i6", query: "dana").map(\.name) == ["Dana Levi"])
    }

    @Test func anOlderCoreOffersNothing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.actionsSupported = false
        await store.openItem("i6")
        #expect(store.shownItem("i6")?.detail?.actions.isEmpty == true)
    }

    private func impatient(_ server: FakeCoreServer, draft: Duration = .seconds(5)) async -> AppStore {
        var policy = ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(100), requestTimeout: .milliseconds(300))
        policy.draftTimeout = draft
        let store = makeStore(server: server, policy: policy)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return store
    }

    @Test func aDraftMayTakeLongerThanOtherCallsAndTimesOutInItsOwnWords() async throws {
        #expect(ReconnectPolicy().draftTimeout > .seconds(90))
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = await impatient(server, draft: .seconds(1)); defer { store.stop() }
        await store.openItem("i6")
        server.delays = ["inbox.draft_comment": .milliseconds(500)]
        await store.itemActions.draft("i6")
        #expect(!store.itemActions.text("i6").isEmpty)
        server.delays = ["inbox.draft_comment": .seconds(2)]
        await store.itemActions.draft("i6")
        #expect(store.itemActions.problems["i6"] == "No draft came in time. Try again.")
        server.delays = ["inbox.people": .milliseconds(600)]
        _ = await store.itemActions.people("i6", query: "dana")
        #expect(store.itemActions.problems["i6"] == "The search for people got no answer. Try again.")
    }

    @Test func aDraftAndASendExcludeEachOther() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.openItem("i6")
        let comment = try action(store, "i6", "comment")
        store.itemActions.setText("Mine", for: "i6")
        server.delays = ["inbox.draft_comment": .milliseconds(300), "inbox.act": .milliseconds(300)]
        async let drafting: Void = store.itemActions.draft("i6")
        #expect(await waitUntil { store.itemActions.drafting.contains("i6") })
        #expect(!store.itemActions.canSend(comment, on: "i6"))
        await store.itemActions.send(comment, on: "i6")
        await drafting
        #expect(count(server, "inbox.act") == 0)
        async let sending: Void = store.itemActions.send(comment, on: "i6")
        #expect(await waitUntil { store.itemActions.sending["i6"] != nil })
        await store.itemActions.draft("i6")
        await sending
        #expect(count(server, "inbox.draft_comment") == 1)
    }

    @Test func peopleOfAnEarlierSearchAreNeverOnesToPick() async throws {
        let search = PeopleSearch()
        let dana = Person("1", "Dana Levi"), noa = Person("2", "Noa Cohen")
        search.query = "dana"
        await search.search { _ in [dana] }
        #expect(search.first == dana)
        search.query = "noa"
        #expect(search.shown.isEmpty)
        #expect(search.first == nil)
        // An answer that comes after the query changed replaces nothing.
        await search.search { _ in
            search.query = "no"
            await search.search { _ in [noa] }
            return [dana]
        }
        #expect(search.shown == [noa])
        search.query = "  "
        #expect(search.shown.isEmpty)
    }

    @Test func aChangeThatCouldNotBeReadBackIsReadAgainByItself() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.inboxPause = { _ in }
        await store.openItem("i6")
        server.state.actDetailError = "The change was made, but Jira did not answer."
        await store.itemActions.send(try action(store, "i6", "status"), value: "21", on: "i6")
        #expect(await waitUntil { store.openErrors["i6"] == nil })
        #expect(store.shownItem("i6")?.detail?.chips.first?.text == "In Progress")
    }
}
