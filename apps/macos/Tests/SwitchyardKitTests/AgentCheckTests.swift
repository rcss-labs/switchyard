import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The check of an agent's program in Settings and of a host (docs/api.md, "OpenCode" and `hosts.check`).
struct AgentCheckTests {
    private let openCode = AgentKind(rawValue: "opencode")!

    private func cli(_ agent: AgentKind, found: Bool = true, path: String? = "/usr/bin/opencode", version: String? = "2.6.7",
                     problem: String? = nil, providers: [String]? = nil, tooOld: Bool? = nil) -> CliCheck {
        CliCheck(agent: agent, found: found, path: path, version: version, loggedIn: nil, problem: problem, providers: providers, tooOld: tooOld)
    }

    @Test func twoConnectedProvidersAreNamed() {
        let view = AgentCheckView(cli: cli(openCode, providers: ["anthropic", "openrouter"]), name: "OpenCode")
        #expect(view.providers == "2 providers connected: anthropic, openrouter")
        #expect(view.path == "/usr/bin/opencode" && view.version == "2.6.7" && view.command == nil)
    }

    @Test func oneConnectedProviderIsSingular() {
        #expect(AgentCheckView(cli: cli(openCode, providers: ["anthropic"]), name: "OpenCode").providers == "1 provider connected: anthropic")
    }

    @Test func anEmptyListSaysThereIsNoStoredLoginAndOffersTheCommand() {
        let view = AgentCheckView(cli: cli(openCode, providers: []), name: "OpenCode")
        #expect(view.providers == "No stored login. Providers in your OpenCode configuration are not listed.")
        #expect(view.command == "opencode auth login")
    }

    @Test func aListThatIsNotSentSaysNothingAboutProviders() {
        let view = AgentCheckView(cli: cli(openCode), name: "OpenCode")
        #expect(view.providers == nil && view.command == nil)
    }

    @Test func aClaudeCodeCheckOffersNoLoginCommand() {
        let view = AgentCheckView(cli: cli(.claude, providers: []), name: "Claude Code")
        #expect(view.command == nil)
    }

    @Test func aVersionOneIsSaidInCoresTerms() {
        let view = AgentCheckView(cli: cli(openCode, tooOld: true), name: "OpenCode")
        #expect(view.problem == "This is OpenCode 1. Switchyard needs OpenCode 2.")
        #expect(view.providers == nil)
    }

    @Test func aProblemIsShownAsCoreWroteIt() {
        let view = AgentCheckView(cli: cli(openCode, found: false, path: nil, version: nil, problem: "opencode was not found on this host. Install it, then retry."), name: "OpenCode")
        #expect(view.problem == "opencode was not found on this host. Install it, then retry.")
    }

    @Test func aHostHasOneRowForEachKindOfTheTableAndAnUnansweredOneSaysToUpdate() throws {
        let table = try FakeKinds.threeKinds
        let check = HostCheck(host: "dev", connected: true, clis: [cli(.claude), cli(.codex, found: false, path: nil, version: nil)])
        let rows = HostCheckRow.rows(for: check, kinds: table)
        #expect(rows.map(\.name) == ["Claude Code", "Codex", "OpenCode"])
        #expect(rows.map(\.answered) == [true, true, false])
        #expect(rows[2].text == "Update Switchyard on this computer")
        #expect(rows[1].text == "Not found.")
    }

    @Test func aHostThatAnswersAboutOpenCodeShowsItsRow() throws {
        let table = try FakeKinds.threeKinds
        let check = HostCheck(host: "dev", connected: true, clis: [cli(.claude), cli(.codex), cli(openCode, providers: ["anthropic"])])
        let rows = HostCheckRow.rows(for: check, kinds: table)
        #expect(rows.map(\.answered) == [true, true, true])
        #expect(rows[2].text == "/usr/bin/opencode, 2.6.7")
    }
}

struct OpenCodePathSettingTests {
    @Test func theOpenCodePathIsReadAndAnEmptyOneIsLeftOutOfWhatIsSaved() throws {
        let saved = try CoreJSON.decoder.decode(CoreSettings.self, from: Data(#"{"opencode_path": "/opt/homebrew/bin/opencode"}"#.utf8))
        #expect(saved.opencodePath == "/opt/homebrew/bin/opencode")
        let encoded = String(decoding: try CoreJSON.encoder.encode(CoreSettings()), as: UTF8.self)
        #expect(!encoded.contains("opencode_path"))
    }
}

@MainActor @Suite(.serialized) struct AgentCheckStoreTests {
    @Test func theStoreReadsTheCheckOfThisComputer() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start()
        let store = makeStore(server: server)
        store.start()
        defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.checkHost(localHostName)
        let check = try #require(store.hostChecks[localHostName])
        #expect(check.clis.count == 3)
        #expect(AgentCheckView(cli: check.clis[2], name: "OpenCode").providers == "2 providers connected: anthropic, openrouter")
    }
}
