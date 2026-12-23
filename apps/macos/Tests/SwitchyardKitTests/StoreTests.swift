import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

final class RecordingNotifier: Notifying, @unchecked Sendable {
    private let lock = NSLock()
    private var _posted: [(NoticeKind, String, String?)] = []
    var posted: [(NoticeKind, String, String?)] { lock.withLock { _posted } }
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, connector: String?) { lock.withLock { _posted.append((kind, title, sessionId)) } }
}

@MainActor
func makeStore(server: FakeCoreServer, notifier: RecordingNotifier = RecordingNotifier(), policy: ReconnectPolicy = fastPolicy) -> AppStore {
    let client = CoreClient(socketPath: server.socketPath, policy: policy)
    return AppStore(client: client, notifier: notifier)
}

@MainActor @Suite(.serialized) struct StoreTests {
    @Test func loadsEverythingOnConnect() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }

        #expect(await waitUntil { store.hasLoaded })
        #expect(store.connection == .connected)
        #expect(store.sessions.count == 8)
        #expect(store.inbox.count == 8)  // dismissed item hidden
        #expect(store.hosts.count == 3)
        #expect(store.settings.enabledSources.count == 3)
        #expect(store.unseenCount == 3)
    }

    @Test func dismissAllSendsExactlyTheShownIds() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })

        store.inboxSource = .jira
        let shown = store.shownInbox.map(\.id)
        let question = try #require(store.dismissAllQuestion())
        // Arrives, and the filter changes, while the question is open.
        server.state.addInboxItem(SourceItem(id: "late", source: .jira, externalId: "DO-1", url: "", title: "late", body: "", status: "To Do"))
        #expect(await waitUntil { store.inbox.contains { $0.id == "late" } })
        store.inboxSource = nil
        question.resolve(.button(0))

        #expect(await waitUntil { !store.inbox.contains { shown.contains($0.id) } })
        #expect(server.state.dismissManyRequests == [shown])
        #expect(store.inbox.contains { $0.id == "late" })
    }

    @Test func groupsAgentsAndCountsWaiting() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })

        #expect(store.agents(in: .waitingOnMe).map(\.id) == ["s1", "s2"])
        #expect(store.agents(in: .running).map(\.id) == ["s3", "s4"])
        #expect(store.agents(in: .review).map(\.id) == ["s5"])
        #expect(store.agents(in: .done).map(\.id) == ["s6"])
        #expect(store.agents(in: .failed).map(\.id).sorted() == ["s7", "s8"])
        #expect(store.waitingCount == 2)
    }

    @Test func sessionEventsUpdateTheListLive() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })

        var s3 = try #require(store.sessions.first { $0.id == "s3" })
        s3.state = .waitingOnMe; s3.waitingReason = .question
        server.broadcast(.sessionChanged(s3))
        #expect(await waitUntil { store.waitingCount == 3 })

        server.broadcast(.sessionRemoved(id: "s4"))
        #expect(await waitUntil { store.sessions.count == 7 })
    }

    @Test func reportsDisconnectedAndReloadsAfterReconnect() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })

        server.stop()
        #expect(await waitUntil { if case .disconnected = store.connection { return true }; return false })
        server.state.upsert(Session(id: "s99", name: "New while away", state: .running))
        try server.start(); defer { server.stop() }
        #expect(await waitUntil { store.connection == .connected && store.sessions.contains { $0.id == "s99" } })
    }

    @Test func noticeEventsReachTheNotifier() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let notifier = RecordingNotifier()
        let store = makeStore(server: server, notifier: notifier)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        server.broadcast(.notice(kind: .agentFinished, title: "Done", body: "b", sessionId: "s5"))
        #expect(await waitUntil { notifier.posted.count == 1 })
        #expect(notifier.posted.first?.2 == "s5")
    }

    @Test func creatingAnAgentSelectsIt() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })

        let created = await store.createAgent(CreateSession(name: "Scratchpad", workspace: .scratch))
        let id = try #require(created?.id)
        #expect(store.route == .agent(id))
        #expect(store.sessions.contains { $0.id == id })
    }

    @Test func searchFiltersAgentsByNameBranchOrKey() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        store.searchText = "jenkins"
        #expect(store.agents(in: .waitingOnMe).map(\.id) == ["s2"])
        #expect(store.agents(in: .running).isEmpty)
    }

    /// Listing plugins starts the claude and codex programs, which can take long or never answer.
    @Test func slowPluginListsDoNotHoldUpTheStart() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        server.delays = ["extensions.list": .seconds(30)]
        let store = makeStore(server: server)
        let started = ContinuousClock.now
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && !store.sessions.isEmpty })
        #expect(started.duration(to: .now) < .seconds(2))
        #expect(store.extensions.isEmpty)
    }
}
