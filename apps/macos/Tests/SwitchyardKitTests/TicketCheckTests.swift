import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Ticket check".
@MainActor @Suite(.serialized) struct TicketCheckTests {
    private func loaded(_ prepare: (FakeCoreState) -> Void = { $0.readyEnabled = true }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        prepare(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        await store.openItem("i6")
        return (server, store)
    }

    private func count(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    private let missing = TicketCheck(itemId: "i6", state: .ready, found: ["The repository is clear: infra"], missing: ["How full is too full?"],
                                      question: "At how many ports should it alarm?", ask: ReadyAsk(whom: "Dana Levi", action: "comment"))

    @Test func anOpenedTicketIsCheckedAndASlackThreadOnlyWithItsSummary() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let ticket = try #require(store.shownItem("i6"))
        #expect(store.ticketChecks.isShown(for: ticket))
        var slack = try #require(store.shownItem("i8"))
        slack.detail = ItemDetail(typeLabel: "Thread", chips: [])
        slack.detail?.digest = Digest(.working)
        #expect(!store.ticketChecks.isShown(for: slack))
        slack.detail?.digest = Digest(.ready)
        #expect(store.ticketChecks.isShown(for: slack))
        server.state.checks["i6"] = missing
        await store.ticketChecks.load("i6")
        #expect(store.ticketChecks.check("i6")?.headline == "1 thing missing")
        #expect(store.ticketChecks.question("i6") == "At how many ports should it alarm?")
    }

    @Test func theAnswerThatSaysWorkingDoesNotReplaceTheResultThatCameFirst() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.checks["i6"] = TicketCheck(itemId: "i6", state: .working)
        server.delays = ["inbox.ready": .milliseconds(300)]
        async let asking: Void = store.ticketChecks.load("i6")
        try await Task.sleep(for: .milliseconds(50))
        server.broadcast(.ticketCheckChanged(missing))
        #expect(await waitUntil { store.ticketChecks.check("i6")?.state == .ready })
        await asking
        #expect(store.ticketChecks.check("i6")?.state == .ready)
    }

    @Test func theQuestionIsSentOnceAsItWasChangedAndNotOfferedAgain() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.checks["i6"] = missing
        await store.ticketChecks.load("i6")
        store.ticketChecks.setQuestion("At what number should it ring?", for: "i6")
        #expect(store.unsavedWork == ["A question for a ticket is not sent."])
        server.delays = ["inbox.act": .milliseconds(200)]
        async let first: Void = store.ticketChecks.ask("i6")
        #expect(await waitUntil { store.ticketChecks.isSending("i6") })
        await store.ticketChecks.ask("i6")
        await first
        await store.ticketChecks.ask("i6")
        #expect(server.state.actRequests == [FakeAct(id: "i6", action: "comment", value: "At what number should it ring?", asks: true)])
        #expect(store.ticketChecks.check("i6")?.askedAt != nil)
        #expect(!store.ticketChecks.canAsk("i6"))
        #expect(store.unsavedWork.isEmpty)
    }

    @Test func aQuestionThatCanNoLongerBeSentIsNotUnsavedWork() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var asked = missing, complete = missing
        asked.askedAt = Date()
        complete.missing = []
        for later in [asked, complete] {
            store.ticketChecks.take(missing)
            store.ticketChecks.setQuestion("Mine", for: "i6")
            #expect(store.unsavedWork.count == 1)
            // Asked elsewhere, or ready now.
            store.ticketChecks.take(later)
            #expect(store.unsavedWork.isEmpty)
            #expect(store.ticketChecks.question("i6") == later.question)
        }
        // A new connection forgets the checks, never the typed words.
        store.ticketChecks.take(missing)
        store.ticketChecks.setQuestion("Mine", for: "i6")
        store.ticketChecks.reset()
        #expect(store.ticketChecks.question("i6") == "Mine" && store.unsavedWork.count == 1)
        // An item that is gone.
        store.ticketChecks.setQuestion("", for: "i6")
        var gone = missing
        gone.itemId = "gone"
        store.ticketChecks.take(gone)
        store.ticketChecks.setQuestion("Mine", for: "gone")
        #expect(store.unsavedWork.isEmpty)
    }

    @Test func aRefusedQuestionStaysInTheFieldWithTheReason() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.checks["i6"] = missing
        await store.ticketChecks.load("i6")
        store.ticketChecks.setQuestion("Mine", for: "i6")
        server.override = { method, _ in
            method == "inbox.act" ? .failure(RPCFailure(CoreError.refusedCode, "The token may not write comments.", data: ["reason": "x"])) : nil
        }
        await store.ticketChecks.ask("i6")
        #expect(store.ticketChecks.problem("i6") == "The token may not write comments.")
        #expect(store.ticketChecks.question("i6") == "Mine")
        #expect(store.ticketChecks.canAsk("i6"))
        // A newer check takes the note with it, never the typed words.
        server.broadcast(.ticketCheckChanged(missing))
        #expect(await waitUntil { store.ticketChecks.problem("i6") == nil })
        #expect(store.ticketChecks.question("i6") == "Mine")
    }

    @Test func withoutAnActionNothingCanBeSent() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var check = missing
        check.ask = ReadyAsk(whom: "Dana Levi", blocked: "The token may not write.")
        server.state.checks["i6"] = check
        await store.ticketChecks.load("i6")
        #expect(!store.ticketChecks.canAsk("i6"))
        await store.ticketChecks.ask("i6")
        #expect(count(server, "inbox.act") == 0)
    }

    @Test func switchedOffOrAnOlderCoreSendsNothing() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var settings = store.settings
        settings.ticketCheck = false
        #expect(await store.saveSettings(settings))
        let ticket = try #require(store.shownItem("i6"))
        #expect(!store.ticketChecks.isShown(for: ticket))
        await store.ticketChecks.load("i6")
        #expect(count(server, "inbox.ready") == 0)

        let (old, older) = try await loaded { _ in }; defer { old.stop(); older.stop() }
        await older.ticketChecks.load("i6")
        #expect(!older.ticketChecks.isShown(for: ticket))
        #expect(count(old, "inbox.ready") == 0)
    }
}
