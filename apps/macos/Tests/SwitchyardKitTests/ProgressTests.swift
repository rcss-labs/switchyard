import Foundation
import Observation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Progress".
@MainActor @Suite(.serialized) struct ProgressTests {
    private func loaded(_ prepare: (FakeCoreState) -> Void = { $0.progressEnabled = true }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        prepare(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func aRowShowsTheStepElseTheLastActionAndACountOnlyWithAList() throws {
        let json = #"{"done":4,"total":7,"current":"Writing the tests","activity":"Runs: cargo test","has_list":true}"#
        let with = try CoreJSON.decoder.decode(RunProgress.self, from: Data(json.utf8))
        #expect(with.line == "Writing the tests")
        #expect(with.count == "4 of 7")
        let without = RunProgress(activity: "Edits src/client.rs")
        #expect(without.line == "Edits src/client.rs")
        #expect(without.count == nil)
        #expect(RunProgress(hasList: true).count == nil)
        let start = Date(timeIntervalSince1970: 1000)
        #expect(RunProgress(workingSince: start).elapsed(now: start.addingTimeInterval(18 * 60 + 5)) == "18 min")
        #expect(RunProgress(workingSince: start).elapsed(now: start.addingTimeInterval(3 * 3600 + 120)) == "3 h 2 min")
        #expect(RunProgress(workingSince: start).elapsed(now: start.addingTimeInterval(-5)) == "<1 min")
    }

    @Test func aLongListFoldsWhatIsDoneAndSaysWhatWasNotSent() {
        let steps = (0..<100).map { ProgressStep("step \($0)", $0 < 40 ? .done : $0 == 40 ? .inProgress : .pending) }
        let list = ProgressList(worker: "main", steps: steps)
        #expect(list.rows(unfolded: false).first == .folded(40))
        #expect(list.rows(unfolded: false).count == 61)
        #expect(list.rows(unfolded: true).count == 100)
        #expect(list.more(total: 300) == 200)
        #expect(list.heading == nil)
        let short = ProgressList(worker: "a1", role: "explorer", steps: Array(steps.prefix(12)))
        #expect(short.rows(unfolded: false).count == 12)
        #expect(short.heading == "explorer")
        #expect(short.more(total: 300) == 0)
    }

    private final class Count: @unchecked Sendable { var n = 0 }

    @Test func anAgentThatReportsChangesItsOwnProgressAndNotTheListOfAgents() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var session = try #require(store.sessions.first { $0.state == .running })
        let other = try #require(store.sessions.first { $0.id != session.id })
        let mine = store.progress(of: session.id), theirs = store.progress(of: other.id)
        let list = Count(), neighbour = Count()
        withObservationTracking { _ = store.sessions } onChange: { list.n += 1 }
        withObservationTracking { _ = theirs.now } onChange: { neighbour.n += 1 }
        session.progress = RunProgress(done: 1, total: 3, current: "Reading", hasList: true)
        server.broadcast(.sessionChanged(session))
        #expect(await waitUntil { mine.now?.count == "1 of 3" })
        #expect(list.n == 0)
        #expect(neighbour.n == 0)
    }

    @Test func aLateListDoesNotReplaceANewerOneAndAFailureKeepsIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let box = store.progress(of: "s1")
        let old = SessionProgress(lists: [ProgressList(worker: "main", steps: [ProgressStep("old", .pending)])])
        let new = SessionProgress(lists: [ProgressList(worker: "main", steps: [ProgressStep("new", .done)])])
        await box.read {
            await box.read { new }
            return old
        }
        #expect(box.lists == new.lists)
        await box.read { throw CoreError.timeout }
        #expect(box.lists == new.lists)
        server.state.lists["s1"] = old
        await store.readSteps(of: "s1")
        #expect(box.lists == old.lists)
    }

    @Test func thatListsAreOffIsSaidOnlyWhileNoRunningAgentHasOne() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(!store.saysStepListsAreOff)
        var settings = store.settings
        settings.stepLists = false
        #expect(await store.saveSettings(settings))
        #expect(store.saysStepListsAreOff)
        var session = try #require(store.sessions.first { $0.state == .running })
        session.progress = RunProgress(total: 2, hasList: true)
        server.broadcast(.sessionChanged(session))
        #expect(await waitUntil { !store.saysStepListsAreOff })
        session.progress = nil
        server.broadcast(.sessionChanged(session))
        #expect(await waitUntil { store.saysStepListsAreOff })
    }

    @Test func anOlderCoreShowsNothingOfIt() async throws {
        let (server, store) = try await loaded { _ in }; defer { server.stop(); store.stop() }
        #expect(!store.progressSupported)
        await store.readSteps(of: "s1")
        #expect(!server.receivedMethods.contains("sessions.progress"))
    }
}
