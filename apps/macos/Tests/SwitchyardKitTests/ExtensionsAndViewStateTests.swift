import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor
func makeStore(server: FakeCoreServer, viewState: (any ViewStateStoring)?) -> AppStore {
    AppStore(client: CoreClient(socketPath: server.socketPath, policy: fastPolicy),
             notifier: RecordingNotifier(), viewState: viewState)
}

func freshDefaults() -> UserDefaults {
    let name = "sy-test-\(UUID().uuidString)"
    return UserDefaults(suiteName: name)!
}

@Suite struct ExtensionModelTests {
    @Test func decodesExtensionWithOptionalFields() throws {
        let json = #"{"id":"e1","kind":"skill","agent":"claude","scope":"plugin","name":"brainstorming","description":"d","path":"/p","enabled":true,"can_toggle":false,"can_remove":false,"plugin_id":"p1"}"#
        let e = try CoreJSON.decoder.decode(Extension.self, from: Data(json.utf8))
        #expect(e.pluginId == "p1")
        #expect(e.runsCode.isEmpty)
        #expect(e.version == nil)
        #expect(!e.canToggle)
    }
    @Test func decodesExtensionsChangedEvent() throws {
        let e = try CoreJSON.decoder.decode(Event.self, from: Data(#"{"type":"extensions_changed","data":{}}"#.utf8))
        #expect(e == .extensionsChanged)
    }
    @Test func filterMatchesCliKindScopeAndText() {
        let a = Extension(id: "1", kind: .plugin, agent: .claude, scope: .user, name: "superpowers", description: "Workflows")
        let b = Extension(id: "2", kind: .skill, agent: .codex, scope: .project, name: "lint-helper", description: "Runs linters")
        var f = ExtensionFilter()
        #expect([a, b].filter(f.matches).count == 2)
        f.agent = .codex
        #expect([a, b].filter(f.matches).map(\.id) == ["2"])
        f = ExtensionFilter(); f.kind = .plugin
        #expect([a, b].filter(f.matches).map(\.id) == ["1"])
        f = ExtensionFilter(); f.scope = .project
        #expect([a, b].filter(f.matches).map(\.id) == ["2"])
        f = ExtensionFilter(); f.text = "LINTERS"
        #expect([a, b].filter(f.matches).map(\.id) == ["2"])
    }
}

@MainActor @Suite(.serialized) struct ExtensionStoreTests {
    @Test func loadsExtensionsAndMarketplaces() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.extensionsSupported == true && !store.marketplaces.isEmpty })
        #expect(store.extensionsSupported == true)
        #expect(store.extensions.contains { $0.name == "superpowers" && $0.kind == .plugin })
        #expect(!store.marketplaces.isEmpty)
    }

    @Test func togglingUpdatesTheList() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.extensionsSupported == true && !store.marketplaces.isEmpty })
        let ext = try #require(store.extensions.first { $0.canToggle && $0.enabled })
        let ok = await store.setExtensionEnabled(ext, enabled: false)
        #expect(ok)
        #expect(store.extensions.first { $0.id == ext.id }?.enabled == false)
        #expect(store.toast?.message.contains("restart") == true)
    }

    @Test func installRemoveAndMarketplaceChanges() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.extensionsSupported == true && !store.marketplaces.isEmpty })
        let available = try await store.client.availablePlugins(agent: .claude)
        let candidate = try #require(available.first { !$0.installed })
        #expect(await store.installPlugin(candidate))
        #expect(store.extensions.contains { $0.name == candidate.name })
        let installed = try #require(store.extensions.first { $0.name == candidate.name })
        #expect(await store.removeExtension(installed))
        #expect(!store.extensions.contains { $0.name == candidate.name })
        #expect(await store.addMarketplace(agent: .claude, source: "acme/plugins"))
        #expect(store.marketplaces.contains { $0.source == "acme/plugins" })
        let added = try #require(store.marketplaces.first { $0.source == "acme/plugins" })
        #expect(await store.removeMarketplace(added))
        #expect(!store.marketplaces.contains { $0.source == "acme/plugins" })
    }

    @Test func extensionsChangedEventRelists() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.extensionsSupported == true && !store.marketplaces.isEmpty && server.subscriberCount == 1 })
        let before = store.extensions.count
        server.state.addExtension(Extension(id: "x-new", kind: .skill, agent: .claude, scope: .user, name: "added-later", description: "d"))
        server.broadcast(.extensionsChanged)
        #expect(await waitUntil { store.extensions.count == before + 1 })
    }

    @Test func olderCoreWithoutExtensionsDegrades() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(extensions: false))
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.extensionsSupported == false })
        #expect(store.extensionsSupported == false)
        #expect(store.toast == nil)
    }

    @Test func agentScopedListShowsWhatThatAgentSees() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: server.socketPath, policy: fastPolicy)
        await client.start(); defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }
        let forCodex = try await client.listExtensions(sessionId: "s2")  // s2 is a Codex agent
        #expect(!forCodex.isEmpty)
        #expect(forCodex.allSatisfy { $0.agent == .codex })
    }
}

@MainActor @Suite(.serialized) struct ViewStateTests {
    @Test func viewStateRoundTripsThroughDefaults() {
        let store = UserDefaultsViewStateStore(defaults: freshDefaults())
        var state = ViewState()
        state.route = "agent:s4"; state.inboxSource = "jira"; state.sidebarWidth = 280
        store.save(state)
        #expect(store.load() == state)
    }

    @Test func restoresSelectionAndFiltersAfterRestart() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let defaults = freshDefaults()

        let first = makeStore(server: server, viewState: UserDefaultsViewStateStore(defaults: defaults))
        first.start()
        #expect(await waitUntil { first.hasLoaded })
        first.open(agent: "s2", panel: .rules)
        first.inboxSource = .github
        first.inboxUnseenOnly = true
        first.extensionFilter.agent = .codex
        first.sidebarWidth = 300
        first.stop()

        let second = makeStore(server: server, viewState: UserDefaultsViewStateStore(defaults: defaults))
        #expect(second.route == .agent("s2"))
        #expect(second.panel == nil)  // a new run starts at the terminal
        #expect(second.inboxSource == .github && second.inboxUnseenOnly)
        #expect(second.extensionFilter.agent == .codex)
        #expect(second.sidebarWidth == 300)
        second.start(); defer { second.stop() }
        #expect(await waitUntil { second.hasLoaded })
        #expect(second.route == .agent("s2"))
    }

    /// Earlier versions remembered a tab for each agent.
    @Test func viewStateOfAnEarlierVersionStillLoads() throws {
        let defaults = freshDefaults()
        let saved = #"{"route":"agent:s4","tabs":{"s4":"diff"},"inboxSource":"jira","inboxUnseenOnly":true,"includeDismissed":false,"extensionText":"x","sidebarWidth":280}"#
        defaults.set(Data(saved.utf8), forKey: "switchyard.viewState")
        let store = AppStore(client: CoreClient(socketPath: tempSocketPath()), notifier: RecordingNotifier(),
                             viewState: UserDefaultsViewStateStore(defaults: defaults))
        #expect(store.route == .agent("s4") && store.panel == nil)
        #expect(store.inboxSource == .jira && store.inboxUnseenOnly)
        #expect(store.extensionFilter.text == "x" && store.sidebarWidth == 280)
    }

    @Test func missingSavedAgentFallsBackToTheFirstWaitingOne() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let defaults = freshDefaults()
        var state = ViewState(); state.route = "agent:gone"
        UserDefaultsViewStateStore(defaults: defaults).save(state)
        let store = makeStore(server: server, viewState: UserDefaultsViewStateStore(defaults: defaults))
        #expect(store.route == .agent("gone"))
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(store.route == store.openQuestions.first.map { .agent($0.session.id) })  // one that asks
        #expect(store.openQuestions.first?.session.isFinishedTurn == false)
    }

    @Test func missingAgentWithNoneWaitingFallsBackToInbox() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .empty())
        try server.start(); defer { server.stop() }
        let defaults = freshDefaults()
        var state = ViewState(); state.route = "agent:gone"
        UserDefaultsViewStateStore(defaults: defaults).save(state)
        let store = makeStore(server: server, viewState: UserDefaultsViewStateStore(defaults: defaults))
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(store.route == .inbox)
    }

    @Test func quittingOnlyDetachesAndNeverEndsAnAgent() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: UserDefaultsViewStateStore(defaults: freshDefaults()))
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        store.open(agent: "s1")
        store.stop()  // what quitting does to Core
        try await Task.sleep(for: .milliseconds(300))
        let destructive = ["sessions.finish", "sessions.discard", "sessions.graduate", "sessions.retry"]
        #expect(!server.receivedMethods.contains { destructive.contains($0) })
        #expect(server.state.sessions.count == 8)
        #expect(server.state.sessions.first { $0.id == "s1" }?.state == .waitingOnMe)
    }
}
