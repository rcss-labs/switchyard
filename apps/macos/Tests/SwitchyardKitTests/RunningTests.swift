import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Left running".
@MainActor @Suite(.serialized) struct RunningTests {
    private func rows() throws -> JSONValue {
        let running: JSONValue = try contract("running")
        return running
    }

    @Test func whoseARowIsAndWhereItListens() throws {
        let running: Running = try contract("running")
        let mine = running.rows[0], left = running.rows[1], box = running.rows[2]
        #expect(mine.owner { _ in nil } == "Checkout timeout · Running")
        #expect(mine.belowWords == "2 processes below it will go on")
        #expect(mine.portWords == ["127.0.0.1:5173"])
        #expect(left.portWords == ["all addresses, port 8000: reachable from the network"])
        #expect(left.addresses.map(\.copy) == ["build-box:8000"])
        #expect(left.addresses.first?.open == nil)
        #expect(mine.addresses.first?.open?.absoluteString == "http://localhost:5173")
        #expect(box.name == "shop-db")
        // Each port at its own address.
        var two = mine; two.ports.append(ListeningPort(port: 9000, address: "127.0.0.2", openToNetwork: false))
        #expect(two.addresses.map { $0.open?.absoluteString } == ["http://localhost:5173", "http://127.0.0.2:9000"])
        var folder = mine; folder.by = "folder"
        #expect(folder.owner { _ in nil } == "stands in the folder of Checkout timeout")
        var ended = left; ended.sessionName = "Search"
        #expect(ended.owner { _ in nil }.hasPrefix("Search, ended on "))
        #expect(left.owner { _ in nil }.hasPrefix("an agent that was removed, ended on "))
        // Core did not say when: the app knows it from the agent.
        var over = mine; over.sessionState = .done
        #expect(over.owner({ _ in "Checkout" }, ended: { _ in Date() }).hasPrefix("Checkout, ended on "))
    }

    @Test func rowsDoNotMoveWhileThePointerIsOverThem() async throws {
        let answer = try rows()
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.running = answer } }
        defer { server.stop(); store.stop() }
        await store.running.load()
        func shown() -> [String] { store.running.shownRows.map(\.id) }
        let before = shown()
        store.running.hold(true)
        // Another order, the first one gone and a new one at the top.
        guard case .object(var object) = answer, case .array(let list)? = object["rows"], case .object(var new) = list[0] else { return }
        new["id"] = "new"
        object["rows"] = .array([.object(new), list[2], list[1]])
        server.state.editInstruments { [object] in $0.running = .object(object) }
        await store.running.load()
        #expect(shown() == before + ["new"])
        #expect(store.running.isOver(before[0]) && !store.running.isOver(before[1]))
        store.running.hold(false)
        #expect(shown() == ["new", before[2], before[1]])
    }

    @Test func aHostThatAnswersLaterIsSaidAndReadAgainOnlyWhileShown() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.running = FakeInstruments.json(#"{"rows":[],"notes":["build-box has not answered."]}"#) } }
        defer { server.stop(); store.stop() }
        await store.running.load()
        #expect(store.running.view?.notes == ["build-box has not answered."])
        server.broadcast(.runningChanged)
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.calls("running.list").count == 1)
        store.running.watch(true)
        server.state.editInstruments { $0.running = FakeInstruments.json(#"{"rows":[]}"#) }
        server.broadcast(.runningChanged)
        #expect(await waitUntil { store.running.view?.notes.isEmpty == true })
    }

    @Test func stopActsAtOnceOnThatRowOnlyAndOnce() async throws {
        let answer = try rows()
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.running = answer } }
        defer { server.stop(); store.stop() }
        await store.running.load()
        let row = try #require(store.running.view?.rows.first)
        server.delays = ["running.stop": .milliseconds(200)]
        async let one: Void = store.running.stop(row)
        async let two: Void = store.running.stop(row)
        _ = await (one, two)
        #expect(server.calls("running.stop") == ["running.stop id=local:4021:1735030000 force=false"])
        #expect(store.running.view?.rows.map(\.id) == ["build-box:881:1735020000", "container:5be21c"])
    }

    @Test func aRowThatIsGoneSaysSoAndARefusalStandsOnItsRow() async throws {
        let answer = try rows()
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.running = answer; $0.stopRefusal = (-32001, "It already ended.") } }
        defer { server.stop(); store.stop() }
        await store.running.load()
        let row = try #require(store.running.view?.rows.first)
        await store.running.stop(row)
        #expect(store.running.ended == [row.id])
        #expect(store.running.problems[row.id] == "It already ended.")
        server.state.editInstruments { $0.stopRefusal = (-32005, "Operation not permitted") }
        let other = try #require(store.running.view?.rows.last)
        await store.running.stop(other)
        #expect(store.running.problems[other.id] == "Operation not permitted")
        #expect(!store.running.ended.contains(other.id))
        store.route = .machine
        store.route = .inbox
        #expect(store.running.problems[other.id] == "Operation not permitted")
        // The note goes with its row.
        server.state.editInstruments { $0.running = FakeInstruments.json(#"{"rows":[]}"#) }
        await store.running.load()
        #expect(store.running.problems.isEmpty && store.running.ended.isEmpty)
    }
}
