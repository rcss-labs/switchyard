import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// docs/api.md, "Environment".
@MainActor @Suite(.serialized) struct ToolboxTests {
    private func box(_ state: String, version: String = "v1") -> JSONValue {
        FakeInstruments.json(#"{"state":"\#(state)","tools":[{"name":"node","agent":{"path":"/a/node","version":"\#(version)"}}],"path":{"agent":["/a"],"terminal":["/b","/a"]},"variables":[{"name":"AWS_PROFILE","value":"secret-value"}]}"#)
    }

    @Test func aRowSaysHowTheTwoDiffer() throws {
        let box: Toolbox = try contract("toolbox")
        #expect(box.tools.map(\.verdict) == [nil, "other version", "the agent does not find it", "only the agent finds it"])
        #expect(box.tools[3].agent?.versionWords == "no answer in 5 seconds")
        #expect(box.path.onlyAgent.isEmpty)
        #expect(box.path.onlyTerminal == ["/home/sam/.nvm/v22/bin"])
        #expect(box.pathDiffers)
        #expect(box.variables.map(\.words) == ["from your shell · differs from your terminal", "credential github · only the agent has it", ""])
    }

    @Test func theToolsThatDifferComeFirst() throws {
        let box: Toolbox = try contract("toolbox")
        #expect(box.shownTools.map(\.name) == ["node", "terraform", "helm", "git"])
    }

    @Test func aProblemLineGoesOnASwitch() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.toolbox["s1"] = self.box("ready") } }
        defer { server.stop(); store.stop() }
        store.open(agent: "s1", panel: .environment)
        server.override = { method, _ in ["sessions.toolbox", "sessions.account", "sessions.files", "branches.fetch"].contains(method) ? .failure(RPCFailure(-32005, "no")) : nil }
        await store.toolbox.load("s1")
        await store.accounts.read("s1")
        await store.seen.load("s1")
        #expect(store.toolbox.errors["s1"] != nil && store.accounts.errors["s1"] != nil && store.seen.errors["s1"] != nil)
        store.closePanel()
        #expect(store.toolbox.errors.isEmpty && store.accounts.errors.isEmpty && store.seen.errors.isEmpty)
    }

    @Test func noValueOfAVariableIsKept() throws {
        let read = try CoreJSON.decoder.decode(Toolbox.self, from: CoreJSON.encoder.encode(box("ready")))
        #expect(!String(describing: read).contains("secret-value"))
    }

    @Test func theEventReadsAgainOnlyForAnAgentThatWasAsked() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.toolbox["s1"] = self.box("reading"); $0.toolbox["s2"] = self.box("ready") } }
        defer { server.stop(); store.stop() }
        await store.toolbox.load("s1")
        #expect(store.toolbox.of("s1")?.state == .reading)
        server.state.editInstruments { $0.toolbox["s1"] = self.box("ready", version: "v2") }
        server.broadcast(.toolboxChanged(sessionId: "s2"))
        server.broadcast(.toolboxChanged(sessionId: "s1"))
        #expect(await waitUntil { store.toolbox.of("s1")?.tools.first?.agent?.version == "v2" })
        #expect(!server.calls("sessions.toolbox").contains { $0.contains("id=s2") })
        await store.toolbox.load("s1", refresh: true)
        #expect(server.calls("sessions.toolbox").last == "sessions.toolbox id=s1 refresh=true")
    }

    @Test func useMyTerminalsPathAsksOnceAndSaysWhatItDoesNotChange() async throws {
        let (server, store) = try await insightStore { $0.state.editInstruments { $0.toolbox["s1"] = self.box("ready") } }
        defer { server.stop(); store.stop() }
        server.delays = ["agents.refresh_path": .milliseconds(200)]
        async let one: Void = store.toolbox.useTerminalPath("s1", host: nil)
        async let two: Void = store.toolbox.useTerminalPath("s1", host: nil)
        _ = await (one, two)
        #expect(server.calls("agents.refresh_path").count == 1)
        #expect(store.toolbox.notes["s1"] == "Kept for agents started from now on. This one keeps what it has.")
    }
}
