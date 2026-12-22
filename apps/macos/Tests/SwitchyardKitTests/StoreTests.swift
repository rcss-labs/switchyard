import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

final class CountingAuthenticator: AdminAuthenticating, @unchecked Sendable {
    private let lock = NSLock()
    private var _count = 0
    var shouldFail = false
    var count: Int { lock.withLock { _count } }
    func authenticate(reason: String) async throws {
        lock.withLock { _count += 1 }
        if shouldFail { throw CoreError.cancelledByUser }
    }
}

final class RecordingNotifier: Notifying, @unchecked Sendable {
    private let lock = NSLock()
    private var _posted: [(NoticeKind, String, String?)] = []
    var posted: [(NoticeKind, String, String?)] { lock.withLock { _posted } }
    private var _allowsOnce: [Bool] = []
    var allowsOnce: [Bool] { lock.withLock { _allowsOnce } }
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?) { lock.withLock { _posted.append((kind, title, sessionId)) } }
    func post(kind: NoticeKind, title: String, body: String, sessionId: String?, allowsOnce: Bool) {
        lock.withLock { _allowsOnce.append(allowsOnce) }
        post(kind: kind, title: title, body: body, sessionId: sessionId)
    }
}

@MainActor
func makeStore(server: FakeCoreServer, auth: CountingAuthenticator = CountingAuthenticator(), notifier: RecordingNotifier = RecordingNotifier()) -> AppStore {
    let client = CoreClient(socketPath: server.socketPath, policy: fastPolicy)
    return AppStore(client: client, authenticator: auth, notifier: notifier)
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
        #expect(store.policies.map(\.name) == ["balanced"])
        #expect(store.hosts.count == 3)
        #expect(store.settings.enabledSources.count == 3)
        #expect(store.unseenCount == 3)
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
        #expect(store.pendingApprovals.map(\.id) == ["a1"])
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

    @Test func decidingAnApprovalUpdatesStateAndUnblocksTheAgent() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })

        await store.decide(approvalId: "a1", decision: .once)
        #expect(store.pendingApprovals.isEmpty)
        #expect(await waitUntil { store.sessions.first { $0.id == "s1" }?.state == .running })
        #expect(store.toast == nil)
    }

    @Test func decidingTwiceSurfacesAConflictToast() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.decide(approvalId: "a0", decision: .once)  // already decided in sample data
        #expect(store.toast?.isError == true)
    }

    @Test func alwaysNeedsAdminUnlockAndTheGrantIsReused() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let auth = CountingAuthenticator()
        let store = makeStore(server: server, auth: auth)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })

        await store.decide(approvalId: "a1", decision: .always)
        #expect(auth.count == 1)
        let saved = await store.savePolicy(balancedProfile)
        #expect(saved)
        #expect(auth.count == 1)  // cached grant, no second prompt
    }

    @Test func cancelledAdminUnlockChangesNothing() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let auth = CountingAuthenticator(); auth.shouldFail = true
        let store = makeStore(server: server, auth: auth)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })

        let saved = await store.saveSettings(CoreSettings())
        #expect(!saved)
        #expect(store.toast == nil)  // cancel is silent
    }

    @Test func reportsDisconnectedAndReloadsAfterReconnect() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })

        server.stop()
        #expect(await waitUntil { if case .disconnected = store.connection { return true }; return false })
        server.state.upsert(Session(id: "s99", name: "New while away", tmuxTarget: "t", state: .running))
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
