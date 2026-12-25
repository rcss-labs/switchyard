import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite(.serialized) struct ContractAdditionsTests {
    @Test func secretServiceCredentialKindDecodesAndEncodes() throws {
        let json = #"{"name":"x","kind":"secret_service","reference":"r","ttl_seconds":60}"#
        let b = try CoreJSON.decoder.decode(CredentialBinding.self, from: Data(json.utf8))
        #expect(b.kind == .secretService)
        let obj = try #require(JSONSerialization.jsonObject(with: try CoreJSON.encoder.encode(b)) as? [String: Any])
        #expect(obj["kind"] as? String == "secret_service")
    }

    @Test func unknownCredentialKindDoesNotBreakDecoding() throws {
        let json = #"{"name":"x","kind":"carrier_pigeon","reference":"r","ttl_seconds":60}"#
        let b = try CoreJSON.decoder.decode(CredentialBinding.self, from: Data(json.utf8))
        #expect(b.kind == .unknown)
        #expect(!CredentialForm.offeredKinds.contains(.unknown))
    }

    @Test func usageSummaryReadsUnpricedModelsAndDefaultsToEmpty() throws {
        let with = try CoreJSON.decoder.decode(UsageSummary.self, from: Data(#"{"total":{},"by_session":{},"unpriced_models":["new-model"]}"#.utf8))
        #expect(with.unpricedModels == ["new-model"])
        let without = try CoreJSON.decoder.decode(UsageSummary.self, from: Data(#"{"total":{},"by_session":{}}"#.utf8))
        #expect(without.unpricedModels.isEmpty)
    }

    @Test func listsSkipElementsThatDoNotDecodeInsteadOfFailing() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        server.override = { method, _ in
            guard method == "hosts.list" else { return nil }
            return .success([
                ["name": "a", "ssh_target": "x", "status": "connected"],
                ["name": "b", "status": "connected"],
            ])
        }
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start(); defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }
        #expect(try await client.listHosts().map(\.name) == ["a"])
    }

    @Test func theProgramsOfAHostAreSavedAndAnOlderCoreHasNone() async throws {
        let old = try CoreJSON.decoder.decode(AgentHost.self, from: Data(#"{"name":"h","ssh_target":"u@h","status":"connected"}"#.utf8))
        #expect(old.claudePath == nil)

        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start(); defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }
        var host = try await client.addHost(name: "far", sshTarget: "u@far")
        host.claudePath = "~/mine/claude"
        _ = try await client.saveHostPrograms(host)
        let listed = try await client.listHosts().filter { $0.name == "far" }
        #expect(listed.map(\.claudePath) == ["~/mine/claude"] && listed.map(\.codexPath) == [""])
    }

    @Test func connectorsListAndSetTokenRoundTrip() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start(); defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }

        let before = try await client.listConnectors()
        #expect(before.map(\.name) == ["jira", "github", "slack", "onepassword", "yumdrake", "yumdrake_agents"])
        #expect(before.first { $0.name == "github" }?.configured == false)
        try await client.setConnectorToken("github", token: "t")
        #expect(try await client.listConnectors().first { $0.name == "github" }?.configured == true)
    }

    /// As Core writes it (docs/api.md, `connectors.list`).
    @Test func aConnectorDecodesWhatCoreSends() throws {
        let sent = Data(#"[{"name":"slack","is_set":true},{"name":"onepassword","is_set":false}]"#.utf8)
        let read = try JSONDecoder().decode([ConnectorStatus].self, from: sent)
        #expect(read.map(\.configured) == [true, false])
    }

    @Test func methodNotFoundIsRecognised() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path, state: .sample(connectors: false))
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start(); defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }
        do { _ = try await client.listConnectors(); Issue.record("expected failure") }
        catch let e as CoreError { #expect(e.isMethodNotFound) }
    }

    @MainActor @Test func storeDegradesWhenConnectorsAreNotSupported() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(connectors: false))
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(store.connectorsSupported == false)
        #expect(store.connectors.isEmpty)
        #expect(store.toast == nil)
    }

    @MainActor @Test func storeSavesConnectorTokenAndMarksItConfigured() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        #expect(store.connectorsSupported == true)
        let ok = await store.setConnectorToken("slack", token: "xoxb-not-real")
        #expect(ok)
        #expect(store.connectors.first { $0.name == "slack" }?.configured == true)
    }
}
