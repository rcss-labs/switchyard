import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Log bundles".
@MainActor @Suite(.serialized) struct BundleTests {
    @Test func everyListedTextFileCanBeReadAndNoArchiveOrPicture() {
        for text in ["var/log/api.log", "var/log/api.log.1", "etc/hosts", "logs/api.log.gz", "dump.json", "Messages"] {
            #expect(LogBundle.offersRead(text), "\(text)")
        }
        for other in ["a.zip", "b.tar.gz", "c.TGZ", "shot.png", "heap.hprof", "net.pcap", "data.sqlite", "app.jar", "x.so", "core.7z"] {
            #expect(!LogBundle.offersRead(other), "\(other)")
        }
    }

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

    @Test func aBundleWhoseReadyEventWasMissedIsToldWhenTheListShowsItAndOnlyOnce() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.bundles["s1"] = [] } }
        defer { server.stop(); store.stop() }
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        await store.bundles.add([try file("logs.zip")], to: "s1")
        // The connection was away: nothing was broadcast.
        server.state.setBundle("s1", ready())
        await store.bundles.load("s1")
        #expect(await waitUntil { !terminal.typed.isEmpty })
        await store.bundles.load("s1")
        try await Task.sleep(for: .milliseconds(200))
        #expect(server.calls("bundles.told").count == 1)
    }

    @Test func whatIsStillOwedIsKeptOverAStartOfTheApp() async throws {
        let archive = try file("logs.zip")
        let saved = UserDefaultsViewStateStore(defaults: freshDefaults())
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.editInstruments { $0.offered = FakeInstruments.all }
        server.state.directTerminalEnabled = true
        try server.start(); defer { server.stop() }
        func app() async -> AppStore {
            let store = makeStore(server: server, viewState: saved)
            store.start()
            #expect(await waitUntil { store.hasLoaded && store.instrumentsKnown })
            return store
        }
        let first = await app()
        await first.bundles.add([archive], to: "s1")
        first.stop()
        server.state.setBundle("s1", ready())
        // No terminal yet after the start: it is offered, not lost.
        let second = await app()
        await second.bundles.load("s1")
        #expect(await waitUntil { second.bundles.canTell("s1", "b1") })
        second.stop()
        let third = await app()
        let terminal = RecordingTerminal()
        third.questions.terminal = { _ in terminal }
        await third.bundles.load("s1")
        #expect(third.bundles.canTell("s1", "b1"))
        await third.bundles.tell("s1", "b1")
        #expect(terminal.typed.count == 1)
        third.stop()
        let fourth = await app(); defer { fourth.stop() }
        fourth.questions.terminal = { _ in terminal }
        await fourth.bundles.load("s1")
        try await Task.sleep(for: .milliseconds(200))
        #expect(!fourth.bundles.canTell("s1", "b1"))
        #expect(terminal.typed.count == 1)
    }

    @Test func everyKindOfArchiveAndRotatedLogsGoAsBundles() async throws {
        #expect(["a.rar", "a.tbz", "a.txz", "a.bz2", "a.xz", "a.zst", "a.7z", "app.log.1", "App.LOG.12", "app.log.2.gz"].allSatisfy(LogBundle.takes))
        #expect(!["notes.1", "app.log.old.txt", "v1.2"].contains(where: LogBundle.takes))
        let marks: [[UInt8]] = [[0x50, 0x4B, 3, 4], [0x1F, 0x8B], [0x37, 0x7A, 0xBC, 0xAF, 0x27, 0x1C], Array("Rar!".utf8) + [0x1A, 7],
                                [0xFD, 0x37, 0x7A, 0x58, 0x5A, 0], [0x28, 0xB5, 0x2F, 0xFD], Array("BZh9".utf8)]
        let files = AttachedFiles()
        files.takesBundles = true
        for mark in marks + [[]] {
            let path = try file("dump", bytes: 0)
            try Data(mark).write(to: URL(fileURLWithPath: path))
            let handle = try FileHandle(forWritingTo: URL(fileURLWithPath: path))
            try handle.truncate(atOffset: UInt64(AttachedFiles.maxFileBytes + 1))
            // A tar names itself further in.
            if mark.isEmpty { try handle.seek(toOffset: 257); try handle.write(contentsOf: Data("ustar".utf8)) }
            try handle.close()
            files.add([path])
        }
        #expect(files.bundlePaths.count == marks.count + 1, "\(files.chips.map { $0.problem ?? "taken" })")
        let plain = try file("dump.bin", bytes: AttachedFiles.maxFileBytes + 1)
        files.add([plain])
        #expect(files.chips.last?.problem == "Larger than 25 MB.")
    }

    @Test func timesNotRecognisedNoErrorLinesAndNotCountedAreSaidApart() throws {
        var bundle = try CoreJSON.decoder.decode(LogBundle.self, from: CoreJSON.encoder.encode(ready()))
        bundle.notes = ["The agent can read everything in this bundle.", "No times were recognised in the files."]
        #expect(bundle.timeWords == "Times not recognised.")
        #expect(bundle.errorWords == "No error or warning lines.")
        #expect(bundle.shownNotes == ["The agent can read everything in this bundle."])
        bundle.counted = BundleCounted(done: 0, total: 4)
        #expect(bundle.errorWords == "Error lines not counted.")
        bundle.counted = BundleCounted(done: 2, total: 4)
        #expect(bundle.errorWords == "errors counted in 2 of 4 files")
        bundle.state = .givenAsIs
        #expect(bundle.timeWords == nil)
        bundle.counted = nil
        #expect(bundle.errorWords == nil)
    }

    @Test func aReadyBundleCanBeToldAgainAndTwoClicksSendOnce() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.bundles["s1"] = [self.ready()] } }
        defer { server.stop(); store.stop() }
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        server.lateDelays = ["bundles.told": .milliseconds(200)]
        async let one: Void = store.bundles.tell("s1", "b1")
        async let two: Void = store.bundles.tell("s1", "b1")
        _ = await (one, two)
        #expect(server.calls("bundles.told").count == 1)
        server.lateDelays = [:]
        await store.bundles.tell("s1", "b1")
        #expect(server.calls("bundles.told").count == 2)
    }

    @Test func aFolderNamedLikeAnArchiveIsNoBundle() throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("\(UUID().uuidString)/x.zip")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let files = AttachedFiles()
        files.takesBundles = true
        files.add([folder.path])
        #expect(files.bundlePaths.isEmpty && files.paths.isEmpty)
        #expect(files.chips.first?.problem == "A folder cannot be attached.")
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
