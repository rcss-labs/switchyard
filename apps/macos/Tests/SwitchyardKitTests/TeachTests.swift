import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Say it once".
@MainActor @Suite(.serialized) struct TeachTests {
    private let infra = "/Users/me/IdeaProjects/infra"
    private let entry = TeachEntry(id: "e1", said: "Use pnpm, not npm", conversations: 4, line: "Use pnpm for every package command.")

    private func loaded(_ enabled: Bool = true) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.teachEnabled = enabled
        server.state.teach[infra] = TeachList(project: infra, entries: [entry])
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    private func count(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    @Test func theOpenPanelIsListedAgainOnItsChangesAndOthersOnlyCount() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(store.teachProjects.contains(infra))
        #expect(store.jumpResults("should know").contains { $0.title == "What agents should know: infra" })
        await store.teach.open(infra)
        #expect(store.teach.shown == infra)
        #expect(store.teach.list(infra)?.entries == [entry])
        server.broadcast(.teachChanged(project: "/elsewhere", open: 2))
        #expect(await waitUntil { store.teach.count("/elsewhere") == 2 })
        #expect(count(server, "teach.list") == 1)
        server.broadcast(.teachChanged(project: infra, open: 1))
        #expect(await waitUntil { count(server, "teach.list") == 2 })
        await store.teach.look(infra)
        #expect(count(server, "teach.look") == 1)
    }

    @Test func aLineIsAddedOnceAsTheOwnerChangedIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.teach.open(infra)
        store.teach.setLine("Use pnpm.", for: entry)
        #expect(store.unsavedWork == ["A line for your agents is not added."])
        server.delays = ["teach.add": .milliseconds(200)]
        async let first: Void = store.teach.add(entry, in: infra)
        #expect(await waitUntil { store.teach.isBusy("e1") })
        await store.teach.add(entry, in: infra)
        await first
        #expect(server.state.teachAdds == ["Use pnpm."])
        let added = try #require(store.teach.list(infra)?.entries.first)
        #expect(added.whereItIs == "On branch switchyard/agents-know: merge it")
        #expect(store.unsavedWork.isEmpty)
    }

    @Test func theLineOfAnEntryThatIsGoneIsNotUnsavedWork() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.teach.open(infra)
        for panelOpen in [true, false] {
            server.state.teach[infra] = TeachList(project: infra, entries: [entry])
            await store.teach.open(infra)
            store.teach.setLine("Mine", for: entry)
            if !panelOpen { store.teach.shown = nil }
            server.state.teach[infra] = TeachList(project: infra, entries: [])
            server.broadcast(.teachChanged(project: infra, open: 0))
            #expect(await waitUntil { store.unsavedWork.isEmpty }, "panel open: \(panelOpen)")
        }
    }

    @Test func aRefusedCommitSaysWhyAndKeepsTheLine() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.teach.open(infra)
        store.teach.setLine("Mine", for: entry)
        server.override = { method, _ in
            method == "teach.add" ? .failure(RPCFailure(CoreError.conflictCode, "The commit was refused: lint failed")) : nil
        }
        await store.teach.add(entry, in: infra)
        #expect(store.teach.problem("e1") == "The commit was refused: lint failed")
        #expect(store.teach.line(entry) == "Mine")
        server.override = nil
        await store.teach.add(entry, in: infra)
        #expect(store.teach.problem("e1") == nil)
    }

    @Test func aListAskedForEarlierDoesNotBringBackAnEntryThatWasRefused() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        await store.teach.open(infra)
        // The answer is made before the refusal and arrives after it. The list that the refusal's own event asks for
        // is made later, so it is not old.
        server.lateDelays = ["teach.list": .milliseconds(300)]
        let before = count(server, "teach.list")
        async let late: Void = store.teach.open(infra)
        #expect(await waitUntil { count(server, "teach.list") > before })
        await store.teach.refuse(entry, in: infra)
        await late
        #expect(store.teach.list(infra)?.entries.first?.state == .refused)
    }

    @Test func aLineIsOneLineOfAtMost200Characters() {
        #expect(TeachModel.lineProblem("Use pnpm.") == nil)
        #expect(TeachModel.lineProblem("  ") != nil)
        #expect(TeachModel.lineProblem("a\nb") != nil)
        #expect(TeachModel.lineProblem(String(repeating: "a", count: 201)) != nil)
        #expect(TeachEntry(id: "a", said: "", conversations: 2, line: "", state: .pullRequest, pullUrl: "https://github.com/acme/infra/pull/41").whereItIs == "In pull request #41")
    }

    @Test func anOlderCoreHasNoPanel() async throws {
        let (server, store) = try await loaded(false); defer { server.stop(); store.stop() }
        #expect(store.teachProjects.isEmpty)
        await store.teach.open(infra)
        #expect(store.teach.shown == nil)
        #expect(count(server, "teach.list") == 0)
    }
}
