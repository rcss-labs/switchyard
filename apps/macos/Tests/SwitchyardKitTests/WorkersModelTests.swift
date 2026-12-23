import Foundation
import Observation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

private final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var value = false
    var isSet: Bool { lock.withLock { value } }
    func set() { lock.withLock { value = true } }
}

@MainActor @Suite struct WorkersModelTests {
    private func withModel(_ state: FakeCoreState = .sample(), _ body: (FakeCoreServer, WorkersModel) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: state)
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: server.socketPath, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        let model = WorkersModel(client: client)
        model.interval = .milliseconds(50)
        #expect(await client.states.first { $0 == .connected } != nil)
        try await body(server, model)
    }

    private func asked(_ server: FakeCoreServer, _ method: String = "sessions.workers") -> Int {
        server.receivedMethods.filter { $0 == method }.count
    }

    @Test func asksOnlyWhileOpen() async throws {
        try await withModel { server, model in
            try await Task.sleep(for: .milliseconds(150))
            #expect(asked(server) == 0)
            let open = Task { await model.watch("s1") }
            #expect(await waitUntil { asked(server) >= 3 })
            #expect(model.phase == .loaded && model.workers.first?.id == "main")
            open.cancel()
            await open.value
            let after = asked(server)
            try await Task.sleep(for: .milliseconds(200))
            #expect(asked(server) == after)
        }
    }

    /// An answer every two seconds must not redraw a picture of hundreds of boxes that has not changed.
    @Test func anUnchangedAnswerChangesNothing() async throws {
        try await withModel(.sample(moreCases: true)) { server, model in
            let open = Task { await model.watch("s15") }
            #expect(await waitUntil { model.phase == .loaded })
            model.select("w3")
            #expect(await waitUntil { model.detail != nil })
            let layouts = model.layoutsMade
            let changed = Flag()
            withObservationTracking {
                _ = (model.phase, model.agent, model.workers, model.layout, model.selected, model.detail)
            } onChange: { changed.set() }
            let seen = asked(server)
            #expect(await waitUntil { asked(server) >= seen + 4 })
            #expect(!changed.isSet && model.layoutsMade == layouts)
            #expect(model.workers.count == 1000 && model.layout.boxes.count <= 30)
            open.cancel()
        }
    }

    @Test func anAnswerForAnotherAgentIsDropped() async throws {
        try await withModel { server, model in
            server.override = { method, params in
                guard method == "sessions.workers", let id = params["id"]?.stringValue else { return nil }
                if id == "s1" { Thread.sleep(forTimeInterval: 0.4) }
                return .success(["supported": true, "workers": [["id": "main", "parent": nil, "kind": "main", "title": .string(id), "state": "running"]]])
            }
            let first = Task { await model.watch("s1") }
            #expect(await waitUntil { asked(server) == 1 })
            first.cancel()
            let second = Task { await model.watch("s2") }
            #expect(await waitUntil { model.workers.first?.title == "s2" })
            try await Task.sleep(for: .milliseconds(600))
            #expect(model.workers.map(\.title) == ["s2"] && model.agent == "s2")
            second.cancel()
        }
    }

    @Test func aCoreWithoutTheCallSaysSo() async throws {
        try await withModel { server, model in
            server.state.workersEnabled = false
            let open = Task { await model.watch("s1") }
            #expect(await waitUntil { model.phase == .coreTooOld })
            try await Task.sleep(for: .milliseconds(200))
            #expect(asked(server) == 1, "and it does not ask again")
            open.cancel()
        }
    }

    @Test func logsThatWereNotUnderstoodSaySo() async throws {
        try await withModel { _, model in
            let open = Task { await model.watch("s2") }
            #expect(await waitUntil { model.phase == .unsupported })
            #expect(model.workers.isEmpty)
            open.cancel()
        }
    }

    @Test func aClickedBoxShowsItsTaskAndSteps() async throws {
        try await withModel { server, model in
            let open = Task { await model.watch("s1") }
            #expect(await waitUntil { model.phase == .loaded })
            model.select("a1")
            #expect(await waitUntil { model.detail != nil })
            #expect(model.detail?.task?.isEmpty == false && model.detail?.steps.isEmpty == false)
            // It is kept up to date while open.
            let seen = asked(server, "sessions.worker")
            #expect(await waitUntil { asked(server, "sessions.worker") > seen + 1 })
            model.select(nil)
            #expect(model.detail == nil && model.selected == nil)
            open.cancel()
        }
    }

    @Test func detailsOfTheBoxBeforeAreDropped() async throws {
        try await withModel { server, model in
            server.override = { method, params in
                guard method == "sessions.worker", let id = params["worker"]?.stringValue else { return nil }
                if id == "a1" { Thread.sleep(forTimeInterval: 0.3) }
                return .success(["task": .string(id), "steps": []])
            }
            let open = Task { await model.watch("s1") }
            #expect(await waitUntil { model.phase == .loaded })
            model.select("a1")
            model.select("a2")
            #expect(await waitUntil { model.detail?.task == "a2" })
            try await Task.sleep(for: .milliseconds(450))
            #expect(model.detail?.task == "a2")
            open.cancel()
        }
    }

    /// The names of the contract (docs/superpowers/specs/2026-12-23-workers-diagram-design.md), as Core writes them.
    @Test func decodesTheContract() throws {
        let json = """
        {"supported":true,"workers":[
          {"id":"main","parent":null,"kind":"main","title":"Main agent","role":null,"model":"claude-opus-5-6","state":"waiting","started_at":"2026-12-23T10:00:00Z","ended_at":null,"activity":null},
          {"id":"x","parent":"main","kind":"command","title":"CI","role":null,"model":null,"state":"done","started_at":"2026-12-23T10:00:00.5Z","ended_at":"2026-12-23T10:02:00Z","activity":"Exit 0"},
          {"id":"y","parent":"main","kind":"something-new","title":"?","role":null,"model":null,"state":"done","started_at":null,"ended_at":null,"activity":null}]}
        """
        let answer = try CoreJSON.decoder.decode(WorkersAnswer.self, from: Data(json.utf8))
        #expect(answer.supported && answer.workers.map(\.id) == ["main", "x"])
        #expect(answer.workers[0].parent == nil && answer.workers[0].state == .waiting)
        #expect(answer.workers[1].endedAt != nil && answer.workers[1].kind == .command)
        let detail = try CoreJSON.decoder.decode(WorkerDetail.self, from: Data(#"{"task":null,"steps":[{"at":"2026-12-23T10:00:00Z","text":"Read a file"}]}"#.utf8))
        #expect(detail.task == nil && detail.steps.first?.text == "Read a file")
    }
}
