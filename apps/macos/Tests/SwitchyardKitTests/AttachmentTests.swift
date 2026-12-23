import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Attachments".
@MainActor @Suite(.serialized) struct AttachmentTests {
    private let folder = FileManager.default.temporaryDirectory.appendingPathComponent("att-\(UUID().uuidString)")

    private func file(_ name: String, _ text: String = "one\ntwo\n", bytes: Int? = nil) throws -> String {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let url = folder.appendingPathComponent(name)
        try Data(text.utf8).write(to: url)
        if let bytes { let handle = try FileHandle(forWritingTo: url); try handle.truncate(atOffset: UInt64(bytes)); try handle.close() }
        return url.path
    }

    private func loaded(_ enabled: Bool = true) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.attachmentsEnabled = enabled
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    private func count(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }
    private var request: CreateSession { CreateSession(name: "a", workspace: .scratch) }

    @Test func aPasteOfTextStaysTheTerminalsOwn() {
        let picture = Data([1, 2])
        #expect(PasteContent.of(files: [URL(fileURLWithPath: "/a/b.png")], text: "b.png", picture: { picture }) == .files(["/a/b.png"]))
        #expect(PasteContent.of(files: [], text: "some words", picture: { picture }) == .text)
        #expect(PasteContent.of(files: [], text: nil, picture: { picture }) == .picture(picture))
        #expect(PasteContent.of(files: [], text: nil, picture: { nil }) == .nothing)
    }

    @Test func inADropAPictureWinsOverItsAddress() {
        let picture = Data([1, 2])
        for address in ["https://example.com/a.png", "data:image/png;base64,AQI="] {
            #expect(PasteContent.of(files: [], text: address, dropped: true, picture: { picture }) == .picture(picture))
            #expect(PasteContent.of(files: [], text: address, picture: { picture }) == .text)
            #expect(PasteContent.of(files: [], text: address, dropped: true, picture: { nil }) == .text)
        }
        #expect(PasteContent.of(files: [], text: "see https://example.com", dropped: true, picture: { picture }) == .text)
    }

    @Test func whatIsOverALimitSaysSoAndIsNotSent() throws {
        let files = AttachedFiles(cache: folder)
        let small = try file("notes.txt")
        let big = try file("big.bin", bytes: AttachedFiles.maxFileBytes + 1)
        files.add([small, small, big, folder.path])
        #expect(files.chips.map(\.name) == ["notes.txt", "big.bin", folder.lastPathComponent])
        #expect(files.chips[0].detail == "2 lines")
        #expect(files.chips[1].problem != nil && files.chips[2].problem != nil)
        #expect(files.paths == [small])
        files.add(try (1...25).map { try file("f\($0)") })
        #expect(files.paths.count == AttachedFiles.maxFiles)
        let total = AttachedFiles(cache: folder)
        total.add(try (1...9).map { try file("t\($0)", bytes: 24 * 1_048_576) })
        #expect(total.paths.count == 8)
        files.remove(small)
        #expect(!files.paths.contains(small))
    }

    @Test func aPastedPictureGoesWithTheAgentAndIsRemovedAfterTheCall() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let files = AttachedFiles(cache: folder)
        files.addPicture(Data([137, 80, 78, 71]))
        let path = try #require(files.paths.first)
        server.override = { method, _ in method == "sessions.create" ? .failure(RPCFailure(-32000, "no room")) : nil }
        #expect(await store.startAgent(request, with: files) == false)
        // The owner tries again: the picture is still there.
        #expect(FileManager.default.fileExists(atPath: path))
        server.override = nil
        server.delays = ["sessions.create": .milliseconds(200)]
        async let started = store.startAgent(request, with: files)
        try await Task.sleep(for: .milliseconds(50))
        // The sheet closed while the call runs.
        files.discard()
        #expect(FileManager.default.fileExists(atPath: path))
        #expect(await started)
        #expect(server.state.createdAttachments == [[path]])
        #expect(!FileManager.default.fileExists(atPath: path))
    }

    @Test func anOlderCoreOnTheOtherComputerAsksBeforeItStartsWithoutTheFiles() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let files = AttachedFiles(cache: folder)
        files.add([try file("a.txt")])
        server.override = { method, params in
            method == "sessions.create" && params["attachments"] != nil ? .failure(RPCFailure(CoreError.conflictCode, "Update Switchyard on mini")) : nil
        }
        #expect(await store.startAgent(request, with: files) == false)
        #expect(files.askWithoutFiles == "Update Switchyard on mini")
        #expect(server.state.createdAttachments.isEmpty)
        #expect(await store.startAgent(request, with: files, withoutThem: true))
        #expect(server.state.createdAttachments == [[]])
    }

    @Test func aRefusedFileIsMarkedAndNothingStarts() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let files = AttachedFiles(cache: folder)
        let path = try file("a.txt")
        files.add([path])
        server.override = { method, _ in
            method == "sessions.create" ? .failure(RPCFailure(-32602, "bad file", data: ["path": .string(path), "reason": "It cannot be read."])) : nil
        }
        #expect(await store.startAgent(request, with: files) == false)
        #expect(files.chips.first?.problem == "It cannot be read.")
        #expect(files.paths.isEmpty)
    }

    @Test func filesForARunningAgentArePastedOnceAndNotSent() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        let path = try file("a.txt")
        server.delays = ["sessions.attach": .milliseconds(200)]
        async let first: Void = store.attach([path], to: "s1")
        #expect(await waitUntil { store.attaching.contains("s1") })
        await store.attach([path], to: "s1")
        await first
        #expect(count(server, "sessions.attach") == 1)
        #expect(terminal.typed == [.paste("'/agent/a.txt'")])
        #expect(store.attaching.isEmpty)
    }

    @Test func whatCannotGoToARunningAgentIsSaidAndAPastedPictureIsRemovedAfterTheCall() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.questions.terminal = { _ in RecordingTerminal() }
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        await store.give(.files([folder.path]), to: "s1", cache: folder)
        #expect(store.toast?.message == "\(folder.lastPathComponent): A folder cannot be attached.")
        #expect(count(server, "sessions.attach") == 0)
        await store.give(.picture(Data([137, 80, 78, 71])), to: "s1", cache: folder)
        #expect(count(server, "sessions.attach") == 1)
        let left = FileManager.default.enumerator(atPath: folder.path)?.compactMap { $0 as? String }.filter { $0.hasSuffix(".png") }
        #expect(left == [])
    }

    @Test func filesCopiedWhileADialogOpenedAreSaidSoAndNotCopiedAgain() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let terminal = RecordingTerminal()
        store.questions.terminal = { _ in terminal }
        let path = try file("a.txt")
        let picture = PasteContent.picture(Data([137, 80, 78, 71]))
        for (content, name) in [(PasteContent.files([path]), "a.txt"), (picture, "Picture 1.png")] {
            server.delays = ["sessions.attach": .milliseconds(200)]
            let before = count(server, "sessions.attach")
            let first = Task { await store.give(content, to: "s1", cache: folder) }
            #expect(await waitUntil { count(server, "sessions.attach") == before + 1 })
            server.state.ask("s1", Question(id: "p-\(name)", kind: .permission, title: "Wants to run a command", text: "t", detail: "ls", yesNo: true))
            #expect(await waitUntil { store.session("s1")?.question != nil })
            await first.value
            #expect(store.toast?.message.contains("copied to the agent") == true)
            #expect(store.toast?.copy == "'/agent/\(name)'")
            // Dropped again while the dialog is still there, and after it.
            await store.give(content, to: "s1", cache: folder)
            #expect(store.toast?.copy == "'/agent/\(name)'")
            server.state.finishTurn("s1", saying: "done")
            #expect(await waitUntil { store.session("s1")?.question?.kind.isDialog != true })
            terminal.typed = []
            await store.give(content, to: "s1", cache: folder)
            #expect(terminal.typed == [.paste("'/agent/\(name)'")])
            #expect(count(server, "sessions.attach") == before + 1)
        }
    }

    @Test func theFolderOfADiscardedPictureGoesAndLaunchEmptiesOnlyThePastedFolder() throws {
        let manager = FileManager.default
        let root = folder.appendingPathComponent("Switchyard-pasted")
        let files = AttachedFiles(cache: folder)
        files.addPicture(Data([137, 80, 78, 71]))
        files.remove(try #require(files.paths.first))
        files.discard()
        #expect(try manager.contentsOfDirectory(atPath: root.path) == [])

        let kept = try file("kept.txt")
        let outside = folder.appendingPathComponent("outside")
        try manager.createDirectory(at: outside, withIntermediateDirectories: true)
        try Data("x".utf8).write(to: outside.appendingPathComponent("mine.txt"))
        try manager.createDirectory(at: root.appendingPathComponent("left"), withIntermediateDirectories: true)
        try manager.createSymbolicLink(at: root.appendingPathComponent("link"), withDestinationURL: outside)
        try manager.createSymbolicLink(at: root.appendingPathComponent("left/link"), withDestinationURL: outside)
        AttachedFiles.emptyPasted(cache: folder)
        #expect(try manager.contentsOfDirectory(atPath: root.path) == [])
        #expect(manager.fileExists(atPath: kept) && manager.fileExists(atPath: outside.appendingPathComponent("mine.txt").path))

        try manager.removeItem(at: root)
        try manager.createSymbolicLink(at: root, withDestinationURL: outside)
        AttachedFiles.emptyPasted(cache: folder)
        #expect(manager.fileExists(atPath: outside.appendingPathComponent("mine.txt").path))
    }

    @Test func nothingIsCopiedWhileADialogIsOpenOrForAnOlderCore() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        store.questions.terminal = { _ in RecordingTerminal() }
        server.state.ask("s1", Question(id: "p1", kind: .permission, title: "Wants to run a command", text: "Lists files", detail: "ls", yesNo: true))
        #expect(await waitUntil { store.session("s1")?.question != nil })
        await store.attach([try file("a.txt")], to: "s1")
        #expect(count(server, "sessions.attach") == 0)

        let (old, older) = try await loaded(false); defer { old.stop(); older.stop() }
        older.questions.terminal = { _ in RecordingTerminal() }
        #expect(!older.attachmentsSupported)
        await older.attach(["/a"], to: "s1")
        #expect(count(old, "sessions.attach") == 0)
    }

    @Test func severalStartsGiveTheFilesToEveryAgent() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plan = store.makeStartPlan(["i6", "i7"])
        let path = try file("a.txt")
        plan.files.add([path])
        for id in ["i6", "i7"] { plan.setRepo("/Users/me/IdeaProjects/infra", for: id) }
        await plan.start()
        #expect(server.state.createdAttachments == [[path], [path]])
    }
}
