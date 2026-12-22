import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite struct RemoteControlWireTests {
    private func sent(_ request: CreateSession) throws -> JSONValue { try JSONValue(encoding: request) }

    @Test func claudeSendsTheChoiceAndAbsentMeansTheSetting() throws {
        #expect(try sent(CreateSession(workspace: .scratch, agent: .claude, remoteControl: false))["remote_control"] == .bool(false))
        #expect(try sent(CreateSession(workspace: .scratch, agent: .claude, remoteControl: true))["remote_control"] == .bool(true))
        #expect(try sent(CreateSession(workspace: .scratch, agent: .claude))["remote_control"] == nil, "nothing chosen: Core uses its setting")
    }

    @Test func codexSendsNothingWhateverTheFormHeld() throws {
        #expect(try sent(CreateSession(workspace: .scratch, agent: .codex, remoteControl: true))["remote_control"] == nil)
        var late = CreateSession(workspace: .scratch, agent: .claude, remoteControl: true)
        late.agent = .codex
        #expect(try sent(late)["remote_control"] == nil, "also when the tool was changed after the choice")
    }

    @Test func theFormShowsAndSendsWhatTheSettingAndTheOwnerSay() {
        #expect(RemoteControlChoice.isShown(setting: true) && RemoteControlChoice.isShown(setting: false) && !RemoteControlChoice.isShown(setting: nil))
        #expect(RemoteControlChoice.isOn(agent: .claude, setting: true, choice: nil) && !RemoteControlChoice.isOn(agent: .claude, setting: false, choice: nil))
        #expect(!RemoteControlChoice.isOn(agent: .claude, setting: true, choice: false) && RemoteControlChoice.isOn(agent: .claude, setting: false, choice: true))
        #expect(!RemoteControlChoice.isOn(agent: .codex, setting: true, choice: true), "greyed out and off for Codex")
        #expect(RemoteControlChoice.toSend(agent: .claude, setting: true, choice: nil) == true, "the shown value is sent, also when it was not touched")
        #expect(RemoteControlChoice.toSend(agent: .claude, setting: true, choice: false) == false)
        #expect(RemoteControlChoice.toSend(agent: .codex, setting: true, choice: true) == nil)
        #expect(RemoteControlChoice.toSend(agent: .claude, setting: nil, choice: true) == nil, "an older Core is sent nothing")
    }

    @Test func theSettingIsAbsentFromAnOlderCoreAndNeverInventedOnSave() throws {
        let old = try CoreJSON.decoder.decode(CoreSettings.self, from: Data(#"{"suggest_workspace":true}"#.utf8))
        #expect(old.remoteControl == nil)
        #expect(try JSONValue(encoding: old)["remote_control"] == nil, "an older Core is not given a setting it does not know")
        let new = try CoreJSON.decoder.decode(CoreSettings.self, from: Data(#"{"remote_control":false}"#.utf8))
        #expect(new.remoteControl == false)
        #expect(try JSONValue(encoding: new)["remote_control"] == .bool(false))
    }

    @Test func anAgentSaysWhetherItIsOnAndOlderOnesAreOff() throws {
        let on = try CoreJSON.decoder.decode(Session.self, from: Data(#"{"id":"a","name":"A","agent":"claude","host":"h","workspace_kind":"scratch","path":"/p","policy":"balanced","state":"running","created_at":"2026-12-22T08:00:00Z","remote_control":true}"#.utf8))
        #expect(on.remoteControl)
        let old = try CoreJSON.decoder.decode(Session.self, from: Data(#"{"id":"a","name":"A","agent":"claude","host":"h","workspace_kind":"scratch","path":"/p","policy":"balanced","state":"running","created_at":"2026-12-22T08:00:00Z"}"#.utf8))
        #expect(!old.remoteControl)
    }
}

@MainActor @Suite(.serialized) struct RemoteControlStoreTests {
    private func run(_ state: FakeCoreState, _ body: (FakeCoreServer, AppStore) async throws -> Void) async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: state)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        defer { store.stop(); server.stop() }
        try await body(server, store)
    }

    @Test func theDefaultComesFromTheSettingOfCore() async throws {
        let state = FakeCoreState.sample(); state.setRemoteControlSetting(false)
        try await run(state) { _, store in #expect(store.settings.remoteControl == false) }
        let on = FakeCoreState.sample()
        try await run(on) { _, store in #expect(store.settings.remoteControl == true) }
    }

    @Test func anOlderCoreHasNoSettingSoThereIsNoSwitch() async throws {
        let state = FakeCoreState.sample(); state.setRemoteControlSetting(nil)
        try await run(state) { _, store in #expect(store.settings.remoteControl == nil) }
    }

    @Test func theChoiceReachesCoreAndTheAgentSaysSo() async throws {
        try await run(.sample()) { server, store in
            let off = try #require(await store.createAgent(CreateSession(workspace: .scratch, agent: .claude, remoteControl: false)))
            #expect(server.state.lastCreateParams?["remote_control"] == .bool(false) && !off.remoteControl)
            let on = try #require(await store.createAgent(CreateSession(workspace: .scratch, agent: .claude, remoteControl: true)))
            #expect(on.remoteControl)
            let setting = try #require(await store.createAgent(CreateSession(workspace: .scratch, agent: .claude)))
            #expect(server.state.lastCreateParams?["remote_control"] == nil && setting.remoteControl, "nothing sent: Core's setting, which is on")
            let codex = try #require(await store.createAgent(CreateSession(workspace: .scratch, agent: .codex, remoteControl: true)))
            #expect(server.state.lastCreateParams?["remote_control"] == nil && !codex.remoteControl)
        }
    }
}
