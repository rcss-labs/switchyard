import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Branches".
@MainActor @Suite(.serialized) struct BranchesTests {
    private func rows(_ text: String) -> JSONValue {
        FakeInstruments.json(#"{"repos":[{"repo":"/p/shop","name":"shop","base":"main","rows":[\#(text)]}]}"#)
    }

    @Test func whatCannotBeToldReadsNotKnownAndNeverNothing() throws {
        let branches: Branches = try contract("branches")
        let silent = try #require(branches.repos[0].rows.first { $0.sessionId == "s-slow" })
        #expect(silent.branchWords == "branch not known")
        #expect(silent.baseWords("main") == "against main: not known")
        #expect(silent.remoteWords == "not known")
        #expect(silent.changesWords == "not known")
        let busy = branches.repos[0].rows[0]
        #expect(busy.baseWords("main") == "4 ahead, 12 behind main")
        #expect(busy.remoteWords == "2 not pushed")
        #expect(busy.changesWords == "3 changed, 1 new")
        #expect(busy.baseWords(nil) == nil)
        let rebasing = branches.repos[0].rows[1]
        #expect(rebasing.remoteWords == "not pushed at all")
        #expect(rebasing.changesWords == "nothing uncommitted")
        #expect(rebasing.notes { $0 == "s-checkout" ? "Checkout" : nil }
                == ["a rebase is not finished", "Checkout is on this branch too", "already merged by the pull request of Checkout"])
        #expect(branches.repos[0].fetchedLine(now: try #require(branches.repos[0].fetchedAt).addingTimeInterval(3 * 3600)) == "Remote as of the last fetch, 3 hours ago.")
        #expect(branches.repos[1].fetchedLine(now: Date()) == "Remote: when it was last fetched is not known.")
    }

    @Test func whileNothingWasReadYetItIsBeingLookedAt() throws {
        func decoded(_ text: String) throws -> Branches { try CoreJSON.decoder.decode(Branches.self, from: Data(text.utf8)) }
        #expect(try decoded(#"{"repos":[],"reading":true}"#).isLooking)
        #expect(try !decoded(#"{"repos":[]}"#).isLooking)
    }

    @Test func nothingIsAskedWithoutTheCapability() async throws {
        let (server, store) = try await insightStore([]); defer { server.stop(); store.stop() }
        #expect(!store.branches.supported)
        store.branches.watch(true)
        await store.branches.load()
        #expect(server.state.instrumentCalls.isEmpty)
    }

    @Test func whatNeedsTheOwnerIsFirstAndAHeadingSorts() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.branches = self.rows(
            #"{"session_id":"a","branch":"calm","has_remote":true,"ahead":1,"behind":0,"unpushed":0},"#
            + #"{"session_id":"b","branch":"z-late","has_remote":true,"ahead":9,"behind":3,"unpushed":0},"#
            + #"{"session_id":"c","branch":"mine","has_remote":false,"head":"abc"},"#
            + #"{"session_id":"d","has_remote":false}"#) } }
        defer { server.stop(); store.stop() }
        await store.branches.load()
        let repo = try #require(store.branches.view?.repos.first)
        func order() -> [String] { store.branches.rows(repo).map(\.sessionId) }
        #expect(order() == ["b", "c", "a", "d"])
        store.branches.sort(by: .branch)
        #expect(order() == ["a", "c", "b", "d"])
        store.branches.sort(by: .branch)
        // Turned round, but what is not known stays at the end.
        #expect(order() == ["b", "c", "a", "d"])
        store.branches.sort(by: .base)
        #expect(order() == ["b", "a", "c", "d"])
    }

    @Test func anOlderAnswerDoesNotReplaceANewerAndAnEventReadsOnlyWhileShown() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.branches = self.rows(#"{"session_id":"old","has_remote":false}"#) } }
        defer { server.stop(); store.stop() }
        server.broadcast(.branchesChanged)
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.calls("branches.list").isEmpty)
        server.lateDelays = ["branches.list": .milliseconds(400)]
        let slow = Task { await store.branches.load() }
        #expect(await waitUntil { server.calls("branches.list").count == 1 })
        server.lateDelays = [:]
        server.state.editInstruments { $0.branches = self.rows(#"{"session_id":"new","has_remote":false}"#) }
        store.branches.watch(true)
        server.broadcast(.branchesChanged)
        #expect(await waitUntil { store.branches.view?.repos.first?.rows.first?.sessionId == "new" })
        await slow.value
        #expect(store.branches.view?.repos.first?.rows.first?.sessionId == "new")
    }

    /// It stands until the row goes or the button is pressed again.
    @Test func whyFetchDidNotWorkStaysOverASwitch() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.branches = self.rows("") } }
        defer { server.stop(); store.stop() }
        store.route = .branches
        await store.branches.load()
        let repo = try #require(store.branches.view?.repos.first)
        server.override = { method, _ in method == "branches.fetch" ? .failure(RPCFailure(-32005, "no remote")) : nil }
        await store.branches.fetch(repo)
        store.route = .inbox
        store.route = .branches
        await store.branches.load()
        #expect(store.branches.problems[repo.id] == "no remote")
        server.override = nil
        await store.branches.fetch(repo)
        #expect(store.branches.problems.isEmpty)
    }

    @Test func aPullRequestNumberHasNoSeparator() {
        #expect(BranchPull(number: 1412, state: "open", url: "https://example.com").words == "#1412 open")
    }

    @Test func fetchIsSentOnceAndARefusalIsSaidOnItsRepository() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.branches = self.rows("") } }
        defer { server.stop(); store.stop() }
        await store.branches.load()
        let repo = try #require(store.branches.view?.repos.first)
        server.delays = ["branches.fetch": .milliseconds(200)]
        async let one: Void = store.branches.fetch(repo)
        async let two: Void = store.branches.fetch(repo)
        _ = await (one, two)
        #expect(server.calls("branches.fetch") == ["branches.fetch repo=/p/shop"])
        server.delays = [:]
        server.override = { method, _ in method == "branches.fetch" ? .failure(RPCFailure(-32005, "a fetch already runs")) : nil }
        await store.branches.fetch(repo)
        #expect(store.branches.problems[repo.id] == "a fetch already runs")
    }
}
