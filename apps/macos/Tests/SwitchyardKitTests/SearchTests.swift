import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite(.serialized) struct SearchTests {
    private func setup(_ body: (FakeCoreServer, AppStore) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.search.enabled = true
        server.state.search.addSamples()
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.search.pause = .milliseconds(60)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 && store.search.supported })
        try await body(server, store)
    }

    private func type(_ store: AppStore, _ words: String) {
        store.search.words = words
        store.searchChanged()
    }

    @Test func itSearchesAfterAPauseAndALateAnswerNeverReplacesANewerOne() async throws {
        try await setup { server, store in
            for part in ["p", "pr", "pro", "proxy"] { type(store, part) }
            #expect(await waitUntil { store.search.results?.hits.map(\.key) == ["codex:bb2"] })
            #expect(server.state.search.count("search.query") == 1, "one search for what was typed without a pause")
            // The first answer comes after the second.
            server.delays["search.query"] = .milliseconds(300)
            type(store, "README")
            #expect(await waitUntil { store.search.searching })
            try await Task.sleep(for: .milliseconds(50))
            server.delays["search.query"] = nil
            type(store, "nginx")
            try await Task.sleep(for: .milliseconds(500))
            #expect(store.search.results?.hits.map(\.key) == ["codex:bb2"])
            type(store, " ")
            #expect(store.search.results == nil)
        }
    }

    @Test func theFiltersGoToCore() async throws {
        try await setup { server, store in
            store.search.project = "shop-api"; store.search.agent = .claude; store.search.period = .month; store.search.inOutput = true
            type(store, "multipart")
            #expect(await waitUntil { server.state.search.count("search.query") == 1 && !store.search.searching })
            let sent = try #require(server.state.search.params("search.query").first)
            #expect(sent["project"]?.stringValue == "shop-api" && sent["agent"]?.stringValue == "claude" && sent["in_output"]?.boolValue == true)
            #expect(sent["since"]?.stringValue != nil)
            #expect(store.search.results?.hits.map(\.key) == ["claude:aa1"])
        }
    }

    @Test func aLongConversationOpensAtTheMatchAndGoesToTheNextAndPreviousOne() async throws {
        try await setup { server, store in
            var messages: [(kind: MessageKind, text: String)] = (0..<5000).map { (.agent, "message \($0)") }
            for n in [40, 2000, 4990] { messages[n].text += " needle" }
            server.state.search.conversations = [FakeSearch.Conversation(key: "claude:long", title: "Long", folder: "/tmp/p", messages: messages)]
            type(store, "needle")
            #expect(await waitUntil { store.search.results != nil })
            await store.readConversation("claude:long", at: 40)
            let search = store.search
            #expect(search.conversation?.messages.count == 100 && search.match == 0 && search.scroll.n == 40)
            await store.stepMatch(1)
            #expect(search.match == 1 && search.scroll.n == 2000 && search.conversation?.messages.contains { $0.n == 2000 } == true)
            #expect(search.conversation?.messages.count == 100)
            await store.loadEarlier()
            #expect(search.conversation?.messages.count == 150 && search.conversation?.messages.first?.n == 1900)
            await store.loadLater()
            #expect(search.conversation?.messages.map(\.n) == Array(1900..<2150))
            await store.stepMatch(1); await store.stepMatch(1)
            #expect(search.match == 2 && search.scroll.n == 4990, "there is no match after the last")
            await store.stepMatch(-1)
            #expect(search.match == 1 && search.scroll.n == 2000)
        }
    }

    @Test func continueStartsAnAgentOrSaysWhyNotAndThenOffersToOpenTheOneThatHasIt() async throws {
        try await setup { server, store in
            type(store, "multipart")
            #expect(await waitUntil { store.search.results != nil })
            await store.continueConversation("codex:bb2")
            #expect(store.search.problem == "the original is gone, so it cannot be continued")
            await store.readConversation("claude:aa1", at: 1)
            server.state.search.conversations[0].sessionId = "s1"
            await store.continueConversation("claude:aa1")
            #expect(store.search.problem == "an agent of Switchyard has this conversation: open it")
            #expect(store.search.conversation?.sessionId == "s1")
            await store.continueConversation("claude:cc3")
            #expect(store.route == .agent("found-claude:cc3") && store.session("found-claude:cc3") != nil)
        }
    }

    @Test func itIsInCmdKAndTheSidebarsRouteIsKept() async throws {
        try await setup { _, store in
            let entry = try #require(store.jumpResults("old work").first { $0.action == .searchOldWork })
            store.jump(entry.action)
            #expect(store.route == .search && Route(saved: Route.search.saved) == .search)
        }
    }
}
