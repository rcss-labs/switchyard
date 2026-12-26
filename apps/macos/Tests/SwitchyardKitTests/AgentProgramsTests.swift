import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

struct AgentProgramModelTests {
    @Test func settingsKeepTheProgramPathsThroughARoundTrip() throws {
        var s = CoreSettings()
        s.claudePath = "~/.local/bin/claude"
        s.codexPath = "/opt/homebrew/bin/codex"
        let data = try CoreJSON.encoder.encode(s)
        let obj = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(obj["claude_path"] as? String == "~/.local/bin/claude")
        #expect(obj["codex_path"] as? String == "/opt/homebrew/bin/codex")
        #expect(try CoreJSON.decoder.decode(CoreSettings.self, from: data) == s)
    }

    @Test func aCoreWithoutTheSettingsMeansAutomatic() throws {
        let s = try CoreJSON.decoder.decode(CoreSettings.self, from: Data("{}".utf8))
        #expect(s.claudePath == "" && s.codexPath == "")
    }

    @Test func programsDecodeAllThreeSources() throws {
        let json = #"""
        [{"agent":"claude","source":"setting","path":"/a/claude","problem":null},
         {"agent":"codex","source":"found","path":"/b/codex"},
         {"agent":"claude","source":"missing","path":null,"problem":"claude was not found."}]
        """#
        let list = try CoreJSON.decoder.decode([AgentProgram].self, from: Data(json.utf8))
        #expect(list.map(\.source) == [.setting, .found, .missing])
        #expect(list[1].problem == nil && list[2].path == nil && list[2].problem == "claude was not found.")
    }

    @Test func aFailureThatNamesAMissingProgramIsRecognised() {
        func failed(_ reason: String?) -> Session { Session(id: "x", name: "x", agent: .claude, workspaceKind: .scratch, path: "/p", state: .failed, createdAt: Date(), failureReason: reason) }
        #expect(failed("claude was not found. Install it or set its path in Settings.").failedForMissingProgram)
        #expect(failed("codex was not found on this computer").failedForMissingProgram)
        #expect(failed("opencode was not found on this host. Install it, then retry.").failedForMissingProgram)
        #expect(failed("The path set for codex in Settings is not an executable file.").failedForMissingProgram)
        #expect(!failed("The repository has project settings that cannot be shown.").failedForMissingProgram)
        #expect(!failed(nil).failedForMissingProgram)
    }
}

@MainActor @Suite(.serialized) struct AgentProgramStoreTests {
    private func started(_ configure: (FakeCoreServer) -> Void = { _ in }) throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        configure(server)
        try server.start()
        let store = makeStore(server: server)
        store.start()
        return (server, store)
    }

    @Test func loadsWhatIsInUseForBothAgents() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.loadPrograms()
        #expect(store.programs.map(\.agent) == [.claude, .codex, .openCode])
        #expect(store.programs.allSatisfy { $0.source == .found && $0.path != nil })
        #expect(store.programsSupported == true)
        #expect(!store.programsLoading)
    }

    @Test func aMissingProgramComesWithItsProblem() async throws {
        let (server, store) = try started { $0.state.installedPrograms[.codex] = nil }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.loadPrograms()
        let codex = try #require(store.programs.first { $0.agent == .codex })
        #expect(codex.source == .missing && codex.path == nil && codex.problem?.hasPrefix("codex was not found") == true)
    }

    @Test func aCoreThatDoesNotKnowTheMethodHidesOnlyTheStatus() async throws {
        let (server, store) = try started { $0.state.programsEnabled = false }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        await store.loadPrograms()
        #expect(store.programsSupported == false && store.programs.isEmpty)
        #expect(store.toast == nil)
        #expect(!store.settings.enabledSources.isEmpty)
    }

    @Test func savingAPathUsesItAndReloadsTheStatus() async throws {
        let (server, store) = try started { $0.state.executableFiles.insert("/opt/custom/claude") }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var s = store.settings
        s.claudePath = "/opt/custom/claude"
        #expect(await store.saveSettings(s))
        #expect(server.state.settings.claudePath == "/opt/custom/claude")
        #expect(await waitUntil { store.programs.first { $0.agent == .claude }?.source == .setting })
        #expect(store.programs.first { $0.agent == .claude }?.path == "/opt/custom/claude")
        #expect(store.settingsError == nil)
    }

    @Test func aRefusedPathShowsTheServersMessageAndChangesNothing() async throws {
        let (server, store) = try started(); defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var s = store.settings
        s.codexPath = "/no/such/codex"
        #expect(await store.saveSettings(s) == false)
        #expect(store.settingsError?.contains("/no/such/codex") == true)
        #expect(store.toast?.isError == true)
        #expect(store.settings.codexPath == "" && server.state.settings.codexPath == "")
        // The next successful save clears the message.
        s.codexPath = ""
        s.pollIntervalSeconds = 300
        #expect(await store.saveSettings(s))
        #expect(store.settingsError == nil)
    }

    @Test func thePathsSurviveASaveFromAnotherPane() async throws {
        let (server, store) = try started {
            $0.state.executableFiles.formUnion(["/opt/custom/claude", "/opt/custom/codex"])
        }; defer { store.stop(); server.stop() }
        #expect(await waitUntil { store.hasLoaded })
        var s = store.settings
        s.claudePath = "/opt/custom/claude"; s.codexPath = "~/bin/codex"
        server.state.executableFiles.insert("/Users/me/bin/codex")
        #expect(await store.saveSettings(s))
        var other = store.settings          // what the Sources pane edits and saves
        other.jiraEmail = "new@acme.example"
        #expect(await store.saveSettings(other))
        #expect(server.state.settings.claudePath == "/opt/custom/claude" && server.state.settings.codexPath == "~/bin/codex")
        #expect(server.state.settings.jiraEmail == "new@acme.example")
    }
}
