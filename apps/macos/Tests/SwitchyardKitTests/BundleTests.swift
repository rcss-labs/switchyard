import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Log bundles".
@MainActor @Suite(.serialized) struct BundleTests {
    private func ready(_ id: String = "b1", state: String = "ready") -> JSONValue {
        FakeInstruments.json(#"{"id":"\#(id)","name":"logs","path":".switchyard/bundles/logs","state":"\#(state)","files":3,"bytes":10}"#)
    }

    private func file(_ name: String, bytes: Int = 10) throws -> String {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent(name)
        try Data(count: bytes).write(to: url)
        return url.path
    }

    @Test func whatACardSays() throws {
        let bundles: [LogBundle] = try contract("bundles")
        #expect(bundles[0].stateWords == "ready · 1,240 files · \(CopyFigures.size(318_767_104))")
        #expect(bundles[0].countedWords == "errors counted in 1,900 of 3,000 files")
        #expect(bundles[0].leftOut?.map(\.words) == ["1 entry would leave the folder", "2 links"])
        #expect(bundles[1].stateWords == "unpacking · 1,240 of about 3,000 files")
        #expect(bundles[2].stateWords == "given to the agent as it is")
        #expect(bundles[3].stateWords == "failed")
        #expect(["a.zip", "A.TAR.GZ", "x.tgz", "x.tar", "app.log", "dump.gz", "core.7z", "y.tar.xz"].allSatisfy(LogBundle.takes))
        #expect(!["notes.txt", "shot.png", "zip", "changelog.md"].contains(where: LogBundle.takes))
    }

    @Test func anArchiveGoesAsABundleAndOnlyWithTheCapability() async throws {
        let archive = try file("logs.zip", bytes: AttachedFiles.maxFileBytes + 1), note = try file("notes.txt")
        let (server, store) = try await insightStore { $0.state.attachmentsEnabled = true }
        defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.attachmentsSupported })
        let files = store.newFiles()
        files.add([archive, note])
        #expect(files.paths == [note])
        #expect(files.bundlePaths == [archive])
        #expect(await store.startAgent(CreateSession(workspace: .scratch), with: files))
        #expect(server.state.lastCreateParams?["bundles"] == .array([.string(archive)]))
        #expect(server.state.lastCreateParams?["attachments"] == .array([.string(note)]))

        let (old, plain) = try await insightStore([]) { $0.state.attachmentsEnabled = true }
        defer { old.stop(); plain.stop() }
        let before = plain.newFiles()
        before.add([archive])
        #expect(before.bundlePaths.isEmpty)
        #expect(before.chips.first?.problem == "Larger than 25 MB.")
    }

    @Test func anArchiveDroppedBeforeCoreSaidWhatItCanStillGoesAsABundle() async throws {
        let archive = try file("logs.zip", bytes: AttachedFiles.maxFileBytes + 1)
        let (server, store) = try await insightStore { $0.state.attachmentsEnabled = true }
        defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.attachmentsSupported })
        let files = AttachedFiles()
        files.add([archive])
        #expect(await store.startAgent(CreateSession(workspace: .scratch), with: files))
        #expect(server.state.createdBundles == [[archive]])
        #expect(server.state.createdAttachments == [[]])
    }

    @Test func anEventThatIsQuickerThanTheAnswerIsStillToldOnce() async throws {
        let (server, store) = try await insightStore(); defer { server.stop(); store.stop() }
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        server.lateDelays = ["bundles.add": .milliseconds(300)]
        let adding = Task { await store.bundles.add([try file("logs.zip")], to: "s1") }
        #expect(await waitUntil { server.calls("bundles.add").count == 1 })
        server.state.setBundle("s1", ready())
        store.bundles.take("s1", try CoreJSON.decoder.decode(LogBundle.self, from: CoreJSON.encoder.encode(ready())))
        _ = await adding.result
        #expect(await waitUntil { !terminal.typed.isEmpty })
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.calls("bundles.told").count == 1)
        #expect(store.bundles.list("s1").map(\.state) == [.ready])
    }

    @Test func ticketsStartedTogetherEachGetTheBundle() async throws {
        let archive = try file("logs.zip")
        let (server, store) = try await insightStore { $0.state.attachmentsEnabled = true }
        defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.attachmentsSupported && !store.repos.isEmpty && !store.inbox.isEmpty })
        let plan = store.makeStartPlan(["i1", "i2"])
        plan.setIncluded(true, for: "i1")
        plan.setIncluded(true, for: "i2")
        plan.files.add([archive])
        #expect(plan.files.bundlePaths == [archive])
        await plan.start()
        #expect(server.state.createdBundles == [[archive], [archive]])
    }

    @Test func aDropOnARunningAgentIsUnpackedAndToldOnce() async throws {
        let archive = try file("logs.zip")
        let (server, store) = try await insightStore { $0.state.attachmentsEnabled = true }
        defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.attachmentsSupported })
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        await store.give(.files([archive]), to: "s1")
        #expect(server.calls("bundles.add") == ["bundles.add session_id=s1 path=\(archive)"])
        #expect(store.bundles.list("s1").map(\.state) == [.unpacking])
        #expect(store.panel == .bundles || store.onScreenAgent != "s1")
        #expect(terminal.typed.isEmpty)
        for _ in 0..<3 { server.broadcast(.bundleChanged(sessionId: "s1", bundle: try CoreJSON.decoder.decode(LogBundle.self, from: CoreJSON.encoder.encode(ready())))) }
        #expect(await waitUntil { !terminal.typed.isEmpty })
        try await Task.sleep(for: .milliseconds(300))
        #expect(server.calls("bundles.told").count == 1)
        #expect(terminal.typed == [.paste("A log bundle is in .switchyard/bundles/logs, with SUMMARY.md.")])
    }

    @Test func whatCouldNotBePastedIsStillOffered() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.bundles["s1"] = [] } }
        defer { server.stop(); store.stop() }
        await store.bundles.add([try file("logs.zip")], to: "s1")
        server.state.setBundle("s1", ready())
        store.bundles.take("s1", try CoreJSON.decoder.decode(LogBundle.self, from: CoreJSON.encoder.encode(ready())))
        #expect(await waitUntil { store.bundles.problems["b1"] != nil })
        #expect(store.bundles.canTell("s1", "b1"))
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        await store.bundles.tell("s1", "b1")
        #expect(terminal.typed.count == 1)
        #expect(store.bundles.problems["b1"] == nil)
    }

    @Test func anOldListDoesNotUndoWhatAnEventSaid() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.bundles["s1"] = [self.ready("b1", state: "unpacking")] } }
        defer { server.stop(); store.stop() }
        server.lateDelays = ["bundles.list": .milliseconds(300)]
        let slow = Task { await store.bundles.load("s1") }
        #expect(await waitUntil { server.calls("bundles.list").count == 1 })
        server.state.setBundle("s1", ready())
        store.bundles.take("s1", try CoreJSON.decoder.decode(LogBundle.self, from: CoreJSON.encoder.encode(ready())))
        await slow.value
        #expect(store.bundles.list("s1").map(\.state) == [.ready])
    }
}
