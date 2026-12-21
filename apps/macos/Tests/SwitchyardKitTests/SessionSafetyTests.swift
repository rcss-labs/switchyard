import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite struct SessionSafetyModelTests {
    private let base = #""id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","tmux_target":"t","policy":"balanced","state":"failed","created_at":"2026-01-01T00:00:00Z""#
    private func decode(_ extra: String) throws -> Session {
        try CoreJSON.decoder.decode(Session.self, from: Data("{\(base)\(extra)}".utf8))
    }

    @Test func newSessionFieldsDefaultWhenAbsent() throws {
        let s = try decode("")
        #expect(s.knownGaps.isEmpty && s.outsidePolicy.isEmpty)
        #expect(!s.usesLfs && !s.needsProjectConsent)
        #expect(s.failureReason == nil)
    }

    @Test func newSessionFieldsDecode() throws {
        let s = try decode(#","known_gaps":["a"],"outside_policy":["hook: make"],"uses_lfs":true,"failure_reason":"no tmux","needs_project_consent":true"#)
        #expect(s.knownGaps == ["a"] && s.outsidePolicy == ["hook: make"])
        #expect(s.usesLfs && s.needsProjectConsent && s.failureReason == "no tmux")
    }

    @Test func wrongTypesAreIgnoredNotFatal() throws {
        let s = try decode(#","known_gaps":"oops","outside_policy":null,"uses_lfs":"yes","needs_project_consent":3,"failure_reason":5"#)
        #expect(s.knownGaps.isEmpty && s.outsidePolicy.isEmpty && !s.usesLfs && !s.needsProjectConsent && s.failureReason == nil)
    }
}

@MainActor @Suite(.serialized) struct SessionSafetyStoreTests {
    @Test func knownGapsForCodexOnMacAreLoadedForTheChosenAgent() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let codex = await store.knownGaps(agent: .codex, host: nil)
        #expect(codex.contains { $0.contains("security") })
        #expect(await store.knownGaps(agent: .claude, host: nil) != codex)
    }

    @Test func missingKnownGapsMethodMeansNoGaps() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(knownGaps: false))
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(await store.knownGaps(agent: .codex, host: nil).isEmpty)
        #expect(store.toast == nil)
    }

    @Test func consentChoicesSendTheRightRetryParameters() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let needing = try #require(store.sessions.first { $0.needsProjectConsent })
        // A plain retry is not consent: the session still needs it.
        await store.retry(needing.id)
        #expect(store.session(needing.id)?.needsProjectConsent == true)
        await store.retry(needing.id, trustProjectHooks: true)
        #expect(server.lastRetryParams["trust_project_hooks"] == .bool(true))
        #expect(server.lastRetryParams["isolate_project"] == nil)
        #expect(store.session(needing.id)?.needsProjectConsent == false)
        #expect(store.session(needing.id)?.state == .running)
    }

    @Test func isolatingTheProjectSendsIsolateOnly() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let needing = try #require(store.sessions.first { $0.needsProjectConsent })
        await store.retry(needing.id, isolateProject: true)
        #expect(server.lastRetryParams["isolate_project"] == .bool(true))
        #expect(server.lastRetryParams["trust_project_hooks"] == nil)
    }
}
