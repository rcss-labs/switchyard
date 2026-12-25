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

    @Test func connectSavesWhatTheCardShowsFirst() async throws {
        let (server, store) = try await loaded { $0.offerAws() }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        var draft = try #require(store.settings.aws)
        draft.turn("production", on: false, among: store.aws.profiles!.profiles)
        await store.aws.connect(saving: draft)
        let calls = server.receivedMethods.filter { $0 == "settings.save" || $0 == "connectors.connect" }
        // Saving asks an older Core first whether it can connect, with an empty call.
        #expect(Array(calls.suffix(2)) == ["settings.save", "connectors.connect"])
        #expect(store.settings.aws?.choices == ["production": false])
        #expect(store.connector("aws")?.state == .connected)
    }

    @Test func connectDoesNothingWhenTheChoicesCannotBeSaved() async throws {
        let (server, store) = try await loaded { $0.offerAws() }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        var draft = try #require(store.settings.aws)
        draft.costMinUsd = -1
        await store.aws.connect(saving: draft)
        // The save is the last call: nothing was asked after it was refused.
        #expect(server.receivedMethods.last { $0 == "settings.save" || $0 == "connectors.connect" } == "settings.save")
        #expect(store.connector("aws")?.state == .notSet)
        #expect(store.aws.failure != nil && !store.aws.connecting)
    }

    @Test func aReadThatFailsKeepsTheLastListAndSaysSo() async throws {
        let (server, store) = try await loaded { $0.offerAws(connected: true, expired: ["staging"]) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        server.state.failAwsProfiles(true)
        await store.aws.load()
        #expect(store.aws.unanswered && store.aws.profiles?.profiles.count == 4 && store.expiredAwsLogins.count == 1)
        server.state.failAwsProfiles(false)
        await store.aws.load()
        #expect(!store.aws.unanswered)
    }

    @Test func aFilterForAwsFallsBackToAllWhenAwsIsNoSource() async throws {
        let (server, store) = try await loaded { $0.offerAws(connected: true) }
        defer { store.stop(); server.stop() }
        store.inboxSource = .aws
        await store.disconnectConnector(.aws)
        #expect(store.inboxSource == nil)
    }

    @Test func aSwitchKeepsTheSavedChoiceUntilCoreAnswersAgain() async throws {
        let (server, store) = try await loaded { $0.offerAws(connected: true) }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        var draft = store.settings
        draft.aws?.turn("sandbox", on: true, among: store.aws.profiles!.profiles)
        server.state.failAwsProfiles(true)
        #expect(await store.saveSettings(draft))
        #expect(await waitUntil { store.aws.unanswered })
        let shown = store.settings.aws!.shown(store.aws.profiles!.profiles, saved: store.settings.aws!)
        #expect(shown.map(\.on) == [true, true, false, true])
    }

    @Test func theFailureOfAConnectGoesWithItsCause() async throws {
        let (server, store) = try await loaded { $0.offerAws(expired: ["production", "staging"]) }
        defer { store.stop(); server.stop() }
        await store.aws.connect()
        #expect(store.aws.failure != nil)
        // The entry says connected: nothing is left to say.
        server.state.offerAws(connected: true)
        server.state.expireAws([])
        #expect(await waitUntil { store.connector("aws")?.state == .connected })
        #expect(store.aws.failure == nil)
    }

    @Test func aCorrectedAmountTakesTheRefusedSaveAway() async throws {
        let (server, store) = try await loaded { $0.offerAws() }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.profiles != nil })
        var draft = try #require(store.settings.aws)
        draft.costMinUsd = -1
        await store.aws.connect(saving: draft)
        #expect(store.aws.failure != nil && store.settingsError != nil)
        store.aws.clearFailure()
        #expect(store.aws.failure == nil && store.settingsError == nil)
    }

    @Test func askingAwsMayTakeLongerThanOtherCalls() async throws {
        #expect(ReconnectPolicy().awsTimeout == .seconds(90))
        let server = FakeCoreServer(socketPath: tempSocketPath())
        server.state.offerAws()
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, policy: ReconnectPolicy(initialDelay: .milliseconds(20), maxDelay: .milliseconds(100), requestTimeout: .milliseconds(400)))
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && store.aws.profiles != nil })
        server.delays = ["connectors.connect": .milliseconds(900), "connectors.check": .milliseconds(900)]
        await store.aws.connect()
        #expect(store.aws.failure == nil && store.connector("aws")?.state == .connected)
        let checked = try await store.client.checkService("aws")
        #expect(checked.state == .connected)
    }

    @Test func theEmptyInboxNamesAws() async throws {
        let (server, store) = try await loaded { $0.offerAws() }
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.aws.supported })
        #expect(store.noSourcesWords.contains("AWS") && store.emptyInboxWords.contains("AWS"))
        #expect(store.noSourcesWords.hasSuffix("your failed runs, alarms and unusual costs here.") || store.noSourcesWords.hasSuffix("marked Slack messages, alarms and unusual costs here."))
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
