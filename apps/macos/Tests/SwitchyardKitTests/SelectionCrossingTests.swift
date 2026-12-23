import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// Where the rules for the Inbox's selection (0.1.9) meet changing items and picking several (0.1.10).
@MainActor @Suite(.serialized) struct SelectionCrossingTests {
    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        // No test waits out the 1.5 s unless it says so.
        store.inboxPause = { _ in }
        return (server, store)
    }

    private func opens(_ server: FakeCoreServer) -> Int { server.receivedMethods.filter { $0 == "inbox.open" }.count }

    private func action(_ store: AppStore, _ item: String, _ id: String) throws -> ItemAction {
        try #require(store.shownItem(item)?.detail?.actions.first { $0.id == id })
    }

    private func neighbour(_ store: AppStore, of id: String, without gone: Set<String> = []) throws -> String {
        let ids = store.shownInbox.map(\.id)
        let at = try #require(ids.firstIndex(of: id))
        return try #require(ids.dropFirst(at + 1).first { !gone.contains($0) } ?? ids.prefix(at).last { !gone.contains($0) })
    }

    @Test func doneSelectsTheNeighbourAsTheApp() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.chooseInboxItem("i8")
        await store.openItem("i8")
        let next = try neighbour(store, of: "i8")
        let seen = try #require(store.sourceItem(next)).seen
        var waited = 0
        store.inboxPause = { _ in waited += 1; if waited == 1 { store.closeItem() } }
        await store.itemActions.send(try action(store, "i8", "done"), on: "i8")
        #expect(store.inboxSelection == next)
        // Selected by the app: not read before it has stayed.
        await store.showSelectedItem()
        #expect(waited == 1)
        #expect(store.sourceItem(next)?.seen == seen)
    }

    @Test func aDoneThatFailsBringsTheSelectionBack() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.chooseInboxItem("i8")
        await store.openItem("i8")
        server.override = { method, _ in method == "inbox.act" ? .failure(RPCFailure(CoreError.unreachableCode, "No answer.")) : nil }
        await store.itemActions.send(try action(store, "i8", "done"), on: "i8")
        #expect(store.inboxSelection == "i8")
        #expect(store.itemActions.problems["i8"] == "No answer.")
    }

    @Test func aTypedReplyKeepsTheSelectionWhereItIsAfterDone() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.chooseInboxItem("i8")
        await store.openItem("i8")
        store.itemActions.setText("Half a sentence", for: "i8")
        await store.itemActions.send(try action(store, "i8", "done"), on: "i8")
        #expect(store.inboxSelection == "i8")
        #expect(!store.shownInbox.contains { $0.id == "i8" })
        #expect(store.shownItem("i8")?.dismissed == true)
        #expect(store.shownItem("i8")?.detail?.sections.isEmpty == false)
        // The list loading again takes nothing away, and nothing else is selected.
        await store.reloadInbox()
        store.selectInboxItemIfNone()
        #expect(store.inboxSelection == "i8")
        // The reply can still be sent; then the owner moves on and the item is let go.
        await store.itemActions.send(try action(store, "i8", "reply"), on: "i8")
        #expect(store.itemActions.text("i8") == "")
        store.chooseInboxItem("i6")
        #expect(store.sourceItem("i8") == nil)
    }

    @Test func aTypedCommentKeepsTheSelectionWhenTheItemIsDismissedOrLeavesElsewhere() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.chooseInboxItem("i6")
        await store.openItem("i6")
        store.itemActions.setText("Do not lose me", for: "i6")
        await store.dismiss(try #require(store.sourceItem("i6")))
        #expect(store.inboxSelection == "i6")
        #expect(store.shownItem("i6") != nil)

        store.chooseInboxItem("i7")
        await store.openItem("i7")
        store.itemActions.setText("Nor me", for: "i7")
        _ = try await store.client.dismissItem("i7")
        await store.reloadInbox()
        store.selectInboxItemIfNone()
        #expect(store.inboxSelection == "i7")
        #expect(store.shownItem("i7") != nil)
        #expect(store.itemActions.text("i7") == "Nor me")
    }

    @Test func dismissingThePickedRowsSelectsTheNeighbourOfTheShownOne() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let ids = store.shownInbox.map(\.id)
        store.chooseInboxItem("i6")
        let at = try #require(ids.firstIndex(of: "i6"))
        let gone = ["i6", ids[at + 1]]
        let next = try neighbour(store, of: "i6", without: Set(gone))
        store.toggleChecked(gone[0]); store.toggleChecked(gone[1])
        await store.dismissAll(gone)
        #expect(store.inboxSelection == next)
        #expect(store.inboxChecked.isEmpty)
    }

    @Test func dismissedRowsAreNoLongerPickedAlsoWhileTheyStayListed() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.includeDismissed = true
        await store.reloadInbox()
        store.listSelection = ["i6", "i7"]
        await store.dismissAll(["i6", "i7"])
        #expect(store.inboxChecked.isEmpty)
    }

    @Test func aFailedDismissalOfThePickedRowsChangesNothing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.chooseInboxItem("i6")
        store.listSelection = ["i6", "i7"]
        server.state.dismissManyFailure = "the database is busy"
        await store.dismissAll(["i6", "i7"])
        #expect(store.inboxSelection == "i6")
        #expect(store.inboxChecked == ["i6", "i7"])
    }

    @Test func whileSeveralArePickedNoneIsRead() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.selectInboxItemIfNone()
        let first = try #require(store.inboxSelection)
        store.toggleChecked("i6"); store.toggleChecked("i7")
        let before = opens(server)
        await store.showSelectedItem()
        store.ownerClickedSelection()
        try await Task.sleep(for: .milliseconds(100))
        #expect(opens(server) == before)
        #expect(store.sourceItem(first)?.seen == false || first == "i6")
    }

    @Test func aTickedBoxAndAListPickAreNotTheOwnerReading() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.chooseInboxItem("i4")
        var waited = 0
        store.inboxPause = { _ in waited += 1; store.closeItem() }
        store.toggleChecked("i7")
        await store.showSelectedItem()
        #expect(waited == 1 && opens(server) == 0, "one ticked box shows the item, and it waits")
        // With Command, two rows that are not the one shown.
        store.chooseInboxItem("i4")
        store.listSelection = ["i6", "i7"]
        store.listSelection = []
        await store.showSelectedItem()
        #expect(store.sourceItem("i7")?.seen == false)
    }

    @Test func goingToAnItemFromElsewhereEndsThePicking() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.listSelection = ["i6", "i7"]
        store.chooseInboxItem("i8")
        #expect(store.listSelection == ["i8"])
    }

    /// A list asked for before a dismissal must not bring the item back, and with it the selection.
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
}
