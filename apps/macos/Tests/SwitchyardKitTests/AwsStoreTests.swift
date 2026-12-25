import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The AWS card and rows against the fake Core.
@MainActor @Suite(.serialized) struct AwsStoreTests {
    private func loaded(_ setUp: (FakeCoreState) -> Void = { _ in }) async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        setUp(server.state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }
    private func sent(_ server: FakeCoreServer, _ method: String) -> Int { server.receivedMethods.filter { $0 == method }.count }

    @Test func aCoreWithoutTheCapabilityIsNotAsked() async throws {
        let (server, store) = try await loaded()
        defer { store.stop(); server.stop() }
        await store.aws.load()
        #expect(!store.aws.supported && sent(server, "aws.profiles") == 0)
        #expect(store.connector("aws") == nil && store.settings.aws == nil)
        var new = store.settings
        new.pollIntervalSeconds = 60
        #expect(await store.saveSettings(new))
        #expect(server.state.savedSettingsKeys.last == ["poll_interval_seconds"])
    }

    @Test func connectingTakesNoToken() async throws {
        let (server, store) = try await loaded { $0.offerAws() }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        #expect(store.aws.profiles?.profiles.map(\.name) == ["production", "staging", "production-admin", "sandbox"])
        #expect(store.connector("aws")?.state == .notSet)
        await store.aws.connect()
        #expect(store.connector("aws")?.state == .connected && store.aws.failure == nil)
        #expect(store.settings.enabledSources.contains(.aws))
        await store.disconnectConnector(.aws)
        #expect(store.connector("aws")?.state == .notSet && !store.settings.enabledSources.contains(.aws))
    }

    @Test func anExpiredLoginSaysTheCommand() async throws {
        let (server, store) = try await loaded { $0.offerAws(expired: ["production", "staging"]) }
        defer { store.stop(); server.stop() }
        await store.aws.connect()
        #expect(store.aws.failure == AwsFailure(words: "The SSO login is expired.", command: "aws sso login --profile production"))
        #expect(store.connector("aws")?.state == .notSet)
    }

    @Test func aConnectedSourceShowsARowForEachExpiredLogin() async throws {
        let (server, store) = try await loaded { $0.offerAws(connected: true, expired: ["production", "staging"]) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.expiredAwsLogins.count == 2 })
        #expect(store.expiredAwsLogins.map(\.command) == ["aws sso login --profile production", "aws sso login --profile staging"])
    }

    @Test func aRefusedSourceWithARowIsNotListedTwice() async throws {
        let (server, store) = try await loaded { $0.offerAws(connected: true, expired: ["production", "staging", "production-admin", "sandbox"], state: .refused) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { !store.expiredAwsLogins.isEmpty })
        #expect(!store.sourceProblems.contains { $0.service == .aws })
    }

    @Test func aSaveSendsTheWholeObjectAndReadsTheProfilesAgain() async throws {
        let (server, store) = try await loaded { $0.offerAws(connected: true) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        var draft = store.settings
        draft.aws?.turn("sandbox", on: true, among: store.aws.profiles!.profiles)
        let asked = sent(server, "aws.profiles")
        #expect(await store.saveSettings(draft))
        #expect(server.state.savedSettingsKeys.last == ["aws"])
        #expect(store.settings.aws?.tagKey == "switchyard" && store.settings.aws?.choices == ["sandbox": true])
        #expect(await waitUntil { sent(server, "aws.profiles") > asked && store.aws.profiles?.profiles.last?.on == true })
    }

    @Test func aChangeOfTheConnectorsReadsTheProfilesAgain() async throws {
        let (server, store) = try await loaded { $0.offerAws(connected: true) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        let asked = sent(server, "aws.profiles")
        server.state.expireAws(["staging"])
        #expect(await waitUntil { sent(server, "aws.profiles") > asked && store.expiredAwsLogins.count == 1 })
    }
}

/// The sample of the fake Core, which the pictures are taken of.
@MainActor @Suite(.serialized) struct AwsSampleTests {
    @Test func anAwsItemIsListedUnderItsSourceAndRefusesAComment() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(moreCases: true))
        try server.start()
        let store = makeStore(server: server)
        store.start()
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded && store.aws.profiles != nil })
        store.inboxSource = .aws
        #expect(store.shownInbox.map(\.title) == ["orders-5xx-rate", "Amazon EC2 costs more than usual"])
        #expect(store.filterSources.contains(.aws) && store.expiredAwsLogins.isEmpty)
        await #expect(throws: (any Error).self) { _ = try await store.client.call("inbox.draft_comment", params: ["id": "i14"]) }
        let session = Session(id: "s", name: "alarm - orders", sourceItemId: "i14", agent: .claude, workspaceKind: .scratch, path: "/tmp/x",
                              repoPath: nil, branch: nil, baseBranch: nil, state: .running)
        #expect(store.title(for: session) == "alarm - orders" && store.key(for: session) == "Alarm")
    }
}
