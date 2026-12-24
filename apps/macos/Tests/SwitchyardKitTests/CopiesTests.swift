import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Copies": the one screen from which the owner deletes folders.
@MainActor @Suite(.serialized) struct CopiesTests {
    private let gb = 1_000_000_000
    private var sample: [WorkCopy] {
        [WorkCopy("a", project: "/p/shop", path: "/w/shop/a", branch: "fix-a", bytes: 3 * gb),
         WorkCopy("b", project: "/p/shop", path: "/w/shop/b", branch: "fix-b", session: "s1", bytes: 5 * gb, finishesAgent: true),
         WorkCopy("c", project: "/p/shop", path: "/w/shop/c", branch: "fix-c"),
         WorkCopy("k", project: "/p/shop", path: "/w/shop/k", branch: "keep", bytes: 9 * gb, merged: .notMerged,
                  onlyHere: [CopyReason("commits", count: 2)], removable: false)]
    }

    @Test func sumsCountOnlyWhatIsMeasured() {
        #expect(CopyFigures.total(sample) == "\(CopyFigures.size(17 * gb)) in 4 copies, 1 not measured")
        #expect(CopyFigures.button(Array(sample.prefix(3))) == "Free \(CopyFigures.size(8 * gb)) and 1 not measured")
        #expect(CopyFigures.button([sample[2]]) == "Free 1 copy")
        var cut = sample[0]; cut.atLeast = true
        #expect(cut.sizeText == "more than \(CopyFigures.size(3 * gb))")
        #expect(CopyFigures.button([cut]) == "Free more than \(CopyFigures.size(3 * gb))")
        #expect(sample[2].sizeText == "not measured")
    }

    @Test func aKeptRowSaysWhy() {
        let now = Date()
        #expect(sample[3].summary(now: now) == "not merged · 2 commits only here")
        #expect(sample[1].summary(now: now) == "merged · nothing unsaved · its agent will be finished")
        var copy = sample[0]
        copy.mergedAt = now.addingTimeInterval(-9 * 86_400)
        #expect(copy.summary(now: now) == "merged 9 days ago · nothing unsaved")
        #expect(copy.label == "shop · fix-a")
        copy.removable = false; copy.merged = .unknown
        #expect(copy.summary(now: now) == "not known to be merged")
        copy.merged = .merged
        #expect(copy.summary(now: now) == "merged 9 days ago · its agent has not finished")
        #expect(CopyReason("ignored", count: 1, names: [".env"]).words == "1 file git ignores: .env")
        #expect(CopyReason("in_progress", names: ["merge"]).words == "a merge is not finished")
        #expect(CopyReason("something new").words == "could not be checked")
    }

    private func loaded(_ copies: [WorkCopy]? = nil, enabled: Bool = true, removed: [RemovedCopy] = []) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.copiesEnabled = enabled
        server.state.copies = Copies(copies ?? sample, removed: removed)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        if enabled { #expect(await waitUntil { store.copies.supported }) }
        await store.copies.load()
        return (server, store)
    }

    @Test func theConfirmationNamesAgentsThatWillBeFinishedAndOnlyWhatStaysChosenIsAskedFor() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.copies.askFree()
        let confirmation = try #require(store.copies.confirmation)
        #expect(Set(confirmation.rows.map(\.id)) == ["a", "b", "c"])
        #expect(confirmation.excluded.isEmpty)
        #expect(CopyFigures.finishing(confirmation.chosen) == "1 agent will be finished")
        store.copies.toggle("b")
        #expect(CopyFigures.finishing(store.copies.confirmation?.chosen ?? []) == nil)
        async let one: Void = store.copies.confirm()
        async let two: Void = store.copies.confirm()
        _ = await (one, two)
        #expect(store.copies.confirmation == nil)
        #expect(server.state.copyCalls.count == 1)
        #expect(Set(server.state.copyCalls[0].dropFirst(5).split(separator: ",").map(String.init)) == ["a", "c"])
        // While it runs nothing else can be asked.
        store.copies.askFree()
        #expect(store.copies.confirmation == nil)
    }

    @Test func aListThatChangedUnderTheConfirmationIsShownAgainNotFreed() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.copies.askFree()
        store.copies.toggle("a")
        // Only a size arrives: nothing the owner agreed to has changed.
        var new = sample; new[2].bytes = gb
        store.copies.take(Copies(new))
        #expect(!store.copies.confirmationChanged)
        new[1].removable = false; new[1].onlyHere = [CopyReason("changed", count: 1)]; new[1].finishesAgent = false
        store.copies.take(Copies(new))
        #expect(store.copies.confirmationChanged)
        await store.copies.confirm()
        #expect(server.state.copyCalls.isEmpty)
        store.copies.showNewList()
        #expect(!store.copies.confirmationChanged)
        #expect(Set(store.copies.confirmation?.chosen.map(\.id) ?? []) == ["c"])
        // One copy from its own menu.
        store.copies.cancel()
        store.copies.askFree("k")
        #expect(store.copies.confirmation == nil)
        store.copies.askFree("c")
        #expect(store.copies.confirmation?.rows.map(\.id) == ["c"])
    }

    @Test func rowsKeepTheirPlacesWhileSizesArriveAndALateAnswerChangesNothing() async throws {
        let (server, store) = try await loaded([]); defer { server.stop(); store.stop() }
        var two = [WorkCopy("a", project: "/p/x", path: "/w/a"), WorkCopy("b", project: "/p/x", path: "/w/b")]
        store.copies.take(Copies(two, state: "measuring"))
        #expect(store.copies.rows.map(\.id) == ["a", "b"])
        two[1].bytes = 9 * gb
        server.state.copies = Copies([two[0]])
        server.delays = ["copies.list": .milliseconds(300)]
        async let late: Void = store.copies.load()
        try await Task.sleep(for: .milliseconds(60))
        server.broadcast(.copiesChanged(Copies(two, state: "measuring")))
        #expect(await waitUntil { store.copies.rows.last?.bytes == 9 * gb })
        #expect(store.copies.rows.map(\.id) == ["a", "b"])
        await late
        #expect(store.copies.rows.count == 2)
        // An event of the job alone leaves the list as it was.
        store.copies.take(Copies(nil, job: FreeJob(total: 1, current: "a")))
        #expect(store.copies.rows.count == 2)
        two[0].bytes = gb
        store.copies.take(Copies(two))
        #expect(store.copies.rows.map(\.id) == ["b", "a"])
    }

    @Test func eachRowSaysWhatHappensToItAndWhatWasKeptAtTheLastMoment() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.copies.askFree()
        await store.copies.confirm()
        let ids = store.copies.job.map { _ in server.state.copyCalls[0].dropFirst(5).split(separator: ",").map(String.init) } ?? []
        #expect(ids.count == 3)
        // Not only the three largest: whatever is being freed is on screen.
        #expect(Set(store.copies.shownRows(all: false).map(\.id)).isSuperset(of: ids))
        server.broadcast(.copiesChanged(Copies(nil, job: FreeJob(total: 3, done: 1, current: ids[1], freed: 3 * gb,
                                                                 results: [FreeResult(ids[0], removed: true)]))))
        #expect(await waitUntil { store.copies.rowState(ids[1]) == .removing })
        #expect(store.copies.rowState(ids[2]) == .waiting)
        #expect(!store.copies.rows.contains { $0.id == ids[0] })
        await store.copies.stop()
        #expect(store.copies.job?.stopping == true)
        let results = [FreeResult(ids[0], removed: true), FreeResult(ids[1], removed: false, reason: "1 new file")]
        let label = try #require(store.copies.rows.first { $0.id == ids[1] }?.label)
        server.state.copies = Copies(sample.filter { $0.id != ids[0] }, job: FreeJob(total: 3, done: 2, freed: 3 * gb, results: results, stopping: true))
        server.broadcast(.copiesChanged(server.state.copies))
        #expect(await waitUntil { store.copies.rowState(ids[1]) == .kept("1 new file") })
        #expect(store.copies.resultText == "Freed \(CopyFigures.size(3 * gb)). 1 copy was kept: \(label), 1 new file. Stopped before the other 1.")
        store.copies.dismissResult()
        #expect(store.copies.resultText == nil && store.copies.rowState(ids[1]) == nil)
    }

    @Test func anOutcomeThatIsNotKnownIsNeitherDoneNorKept() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.copies.askFree()
        await store.copies.confirm()
        server.stop()
        #expect(await waitUntil { store.copies.rowState("a") == .unknown })
        #expect(store.copies.rows.contains { $0.id == "a" })
        #expect(store.copies.notice?.contains("not known") == true)
        #expect(store.copies.resultText == nil)
        store.copies.askFree()
        #expect(store.copies.confirmation == nil)
        // Core is back, and was restarted: "a" is gone, the others are still there.
        server.state.copies = Copies(sample.filter { $0.id != "a" })
        try server.start()
        #expect(await waitUntil(timeout: .seconds(10)) { store.connection == .connected })
        await store.copies.load()
        #expect(store.copies.rowState("b") == nil)
        #expect(!store.copies.rows.contains { $0.id == "a" })
        #expect(store.copies.notice?.contains("was on the disk") == true)
    }

    @Test func anAnswerThatDoesNotComeLeavesTheOutcomeOpenAlsoWhenTheConnectionThenDrops() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.copiesEnabled = true
        server.state.copies = Copies(sample)
        try server.start(); defer { server.stop() }
        var policy = fastPolicy
        policy.copiesTimeout = .milliseconds(300)
        let store = makeStore(server: server, policy: policy)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.copies.supported })
        await store.copies.load()
        server.delays = ["copies.free": .seconds(2), "copies.list": .milliseconds(200)]
        store.copies.askFree()
        let freeing = Task { await store.copies.confirm() }
        #expect(await waitUntil { store.copies.rowState("a") == .unknown })
        store.copies.connectionLost()
        #expect(store.copies.rowState("a") == .unknown)
        await freeing.value
    }

    @Test func aRemovalThatIsNotKnownIsNeitherKeptNorBroughtBack() async throws {
        var entry = RemovedCopy("a", project: "/p/shop", path: "/w/shop/a", branch: "fix-a")
        entry.notKnown = true
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let results = [FreeResult("a", removed: false, reason: "not known yet: no answer", state: .notKnown),
                       FreeResult("b", removed: false, reason: "1 new file")]
        store.copies.take(Copies(sample, removed: [entry], job: FreeJob(total: 2, done: 2, results: results, finished: Date())))
        #expect(store.copies.rowState("a") == .unknown)
        #expect(!store.copies.freeable.contains { $0.id == "a" })
        let text = try #require(store.copies.resultText)
        #expect(text == "1 copy was kept: shop · fix-b, 1 new file. 1 copy: not known yet whether it was removed (shop · fix-a).")
        store.copies.dismissResult()
        #expect(store.copies.rowState("a") == .unknown)
        await store.copies.restore("a")
        #expect(server.state.copyCalls.isEmpty)
    }

    @Test func whatEndedBeforeTheAppStartedIsNotReported() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.copies.take(Copies(sample, job: FreeJob(total: 1, done: 1, results: [FreeResult("a", removed: false, reason: "1 new file")],
                                                      finished: Date(timeIntervalSinceNow: -3600))))
        #expect(store.copies.resultText == nil && store.copies.rowState("a") == nil)
    }

    @Test func aProgramInTheFolderAChangedBranchAndAScratchFolderAreSaidAsTheyAre() async throws {
        #expect(CopyReason("agent").words == "an agent is working here")
        #expect(CopyReason("agent", count: 1).words == "a program is working in this folder")
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.copies.askFree()
        #expect(store.copies.confirmation?.warning.contains("A worktree can be brought back for 7 days.") == true)
        #expect(store.copies.confirmation?.warning.contains("scratch") == false)
        var new = sample; new[0].branch = "another"
        store.copies.take(Copies(new))
        #expect(store.copies.confirmationChanged)
        let scratch = WorkCopy("s", project: "", path: "/s/1", kind: .scratch, merged: .empty)
        store.copies.cancel()
        store.copies.take(Copies([scratch]))
        store.copies.askFree()
        #expect(store.copies.confirmation?.warning.contains("A scratch folder cannot be brought back.") == true)
        #expect(store.copies.confirmation?.warning.contains("7 days") == false)
    }

    @Test func whatHadAResultKeepsItWhenTheConnectionDrops() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.copies.askFree()
        await store.copies.confirm()
        store.copies.take(Copies(nil, job: FreeJob(total: 3, done: 2, current: "c",
                                                   results: [FreeResult("a", removed: true), FreeResult("b", removed: false, reason: "1 new file")])))
        store.copies.connectionLost()
        #expect(store.copies.rowState("c") == .unknown)
        #expect(store.copies.rowState("b") == .kept("1 new file"))
        #expect(!store.copies.rows.contains { $0.id == "a" })
    }

    @Test func aRemovedCopyIsBroughtBackOnceAlsoFromTheAgentsPage() async throws {
        let gone = [RemovedCopy("r", project: "/p/shop", path: "/w/shop/r", branch: "done", session: "s1")]
        let (server, store) = try await loaded(removed: gone); defer { server.stop(); store.stop() }
        server.state.restoreRefusal = "the branch done is gone"
        await store.copies.restore("r")
        #expect(store.copies.problems["r"] == "the branch done is gone")
        #expect(store.copies.removed.count == 1)
        server.state.restoreRefusal = nil
        var session = try #require(store.session("s1"))
        session.copyRemovedAt = Date()
        let agent = session
        async let one: Void = store.copies.restoreCopy(of: agent)
        async let two: Void = store.copies.restoreCopy(of: agent)
        _ = await (one, two)
        #expect(server.state.copyCalls.filter { $0 == "restore r" }.count == 2)
        #expect(store.copies.removed.isEmpty && store.copies.problems["r"] == nil)
    }

    /// Core replaces a project's names with what it is sent: the ones it has are sent again.
    @Test func aBuildNameIsAddedToTheOnesCoreHas() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.copies.buildNames = ["/p/shop": [".cache"], "/p/other": ["tmp"]]
        await store.copies.load()
        await store.copies.countAsBuild(".idea/", project: "/p/shop")
        #expect(server.state.copyCalls == ["build_names /p/shop .cache,.idea"])
        // A second name before the first is answered must not drop it.
        server.delays = ["copies.build_names": .milliseconds(200)]
        async let one: Void = store.copies.countAsBuild("a", project: "/p/shop")
        async let two: Void = store.copies.countAsBuild("b", project: "/p/shop")
        _ = await (one, two)
        #expect(store.copies.buildNames["/p/shop"] == [".cache", ".idea", "a", "b"])
    }

    @Test func theCardAndTheJumpNeedTheCapability() async throws {
        let (server, store) = try await loaded(enabled: false); defer { server.stop(); store.stop() }
        #expect(!server.receivedMethods.contains("copies.list"))
        #expect(!store.jumpResults("free disk").contains { $0.title == "Free disk space" })
        let (other, with) = try await loaded(); defer { other.stop(); with.stop() }
        #expect(with.jumpResults("free disk").contains { $0.title == "Free disk space" && $0.action == .settings(pane: "Disk") })
    }
}
