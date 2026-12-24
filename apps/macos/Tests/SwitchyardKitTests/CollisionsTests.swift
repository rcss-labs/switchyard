import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Collisions".
@MainActor @Suite(.serialized) struct CollisionsTests {
    private func card(_ id: String = "c1", lines: CollisionLines = .collide, quiet: Bool = false, generated: Bool = false) -> Collision {
        Collision(id: id, project: "/infra", path: "src/client.rs", lines: lines,
                  sides: [CollisionSide("s5", name: "Fix uploads", state: .review, branch: "fix-uploads", ranges: [[40, 62]], pullUrl: "https://github.com/acme/infra/pull/198"),
                          CollisionSide("s3", name: "Split payments", branch: "split", ranges: [[55, 71], [90, 90]])],
                  second: "s3", quiet: quiet, generated: generated)
    }

    private func loaded(_ enabled: Bool = true) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.collisionsEnabled = enabled
        server.state.collisionCards = [card(), card("c2", generated: true)]
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func aCardSaysTheLinesAndTheWordsForTheSecondNameTheOther() {
        let card = card()
        #expect(card.sides[0].lines == "Lines 40 to 62")
        #expect(card.sides[1].lines == "Lines 55 to 71, line 90")
        #expect(card.sides[0].stateText == "Pull request open")
        #expect(card.headline == "src/client.rs is changed by two agents")
        #expect(card.verdict == "They will collide when the second one is merged.")
        #expect(self.card(lines: .apart).verdict == "Different places of the file: git can merge them.")
        #expect(self.card(lines: .unknown).verdict == "The lines could not be compared.")
        #expect(card.wordsForTheSecond == "Another agent, \"Fix uploads\" (branch fix-uploads, pull request https://github.com/acme/infra/pull/198), also changes src/client.rs, lines 40 to 62. Keep your change of this file clear of those lines, or tell me how the two fit together.")
    }

    @Test func theListFollowsCoreAndQuietCardsStopSpeaking() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.collisions.cards.count == 2 })
        // A lock file is listed, greyed, and is not one of the notices.
        #expect(store.collisions.loud.map(\.id) == ["c1"])
        #expect(store.collisions.cards(of: "s3").map(\.id) == ["c1"])
        await store.collisions.quiet("c1", .pair)
        #expect(store.collisions.loud.isEmpty)
        #expect(store.collisions.cards(of: "s3").isEmpty)
        await store.collisions.quiet("c1", .undo)
        #expect(store.collisions.loud.map(\.id) == ["c1"])
        server.state.collisionCards = []
        server.broadcast(.collisionsChanged)
        #expect(await waitUntil { store.collisions.cards.isEmpty })
    }

    /// Core may come to name the other agent as the second one.
    @Test func editedWordsStayWithTheAgentTheyWereWrittenFor() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.collisions.cards.count == 2 })
        let was = card()
        store.tells.set("For Split payments only.", for: was.tellKey)
        var turned = was; turned.second = "s5"
        server.state.collisionCards = [turned]
        server.broadcast(.collisionsChanged)
        #expect(await waitUntil { store.collisions.cards.first?.second == "s5" })
        let now = try #require(store.collisions.cards.first)
        #expect(store.tells.text(now.tellKey, prefill: now.wordsForTheSecond) == now.wordsForTheSecond)
        #expect(store.tells.text(now.tellKey(to: "s3")) == "For Split payments only.")
        // The card goes, and every word of it with it.
        server.state.collisionCards = []
        server.broadcast(.collisionsChanged)
        #expect(await waitUntil { store.collisions.cards.isEmpty })
        #expect(store.unsavedWork.isEmpty)
    }

    @Test func aListAskedForEarlierDoesNotUndoItIsFine() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.collisions.cards.count == 2 })
        let old = try JSONValue(encoding: [card(), card("c2", generated: true)])
        server.override = { method, _ in method == "collisions.list" ? .success(old) : nil }
        server.delays = ["collisions.list": .milliseconds(300)]
        async let late: Void = store.collisions.load()
        try await Task.sleep(for: .milliseconds(50))
        await store.collisions.quiet("c1", .file)
        await late
        #expect(store.collisions.loud.isEmpty)
    }

    @Test func wordsForACardThatIsGoneGoWithIt() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        #expect(await waitUntil { store.collisions.cards.count == 2 })
        store.tells.set("Mine", for: card().tellKey, prefill: card().wordsForTheSecond)
        #expect(!store.unsavedWork.isEmpty)
        server.state.collisionCards = []
        server.broadcast(.collisionsChanged)
        #expect(await waitUntil { store.collisions.cards.isEmpty })
        #expect(store.unsavedWork.isEmpty)
    }

    @Test func anOlderCoreIsNotAsked() async throws {
        let (server, store) = try await loaded(false); defer { server.stop(); store.stop() }
        await store.collisions.load()
        #expect(store.collisions.cards.isEmpty)
        #expect(!server.receivedMethods.contains("collisions.list"))
    }
}
