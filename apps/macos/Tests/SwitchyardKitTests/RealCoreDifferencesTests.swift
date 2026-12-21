import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// Things the real Core does that the first fake did not: UUID agent ids and commit hashes as diff bases.
@Suite struct RealCoreDifferencesTests {
    @Test func diffBaseReadsAsWordsOrAShortHash() {
        #expect(DiffBase.display("main") == "main")
        #expect(DiffBase.display("4b825dc642cb6eb9a060e54bf8d69288fbee4904") == "the empty start")
        #expect(DiffBase.display("0123456789abcdef0123456789abcdef01234567") == "01234567")
        #expect(DiffBase.display("release/1.2") == "release/1.2")
    }

    @Test func shortKeyForAgentsWithoutASourceItem() {
        #expect(AgentKey.fallback(forId: "s4") == "S4")
        #expect(AgentKey.fallback(forId: "5ad6d6c1-0112-4762-ac47-5115c70ab1cd") == "5AD6D6C1")
    }

    @MainActor @Test func agentsCreatedInTheFakeGetUuidIds() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let made = try #require(await store.createAgent(CreateSession(name: "x", workspace: .scratch)))
        #expect(UUID(uuidString: made.id) != nil)
        #expect(store.key(for: made).count == 8)
    }
}
