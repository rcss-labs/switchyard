import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct ApprovalAndInstallContractTests {
    private func decode<T: Decodable>(_ type: T.Type, _ json: String) throws -> T {
        try CoreJSON.decoder.decode(type, from: Data(json.utf8))
    }

    @Test func availablePluginRunsCodeDistinguishesUnknownFromEmpty() throws {
        let base = #""agent":"claude","name":"p","marketplace":"m","description":"d","installed":false"#
        #expect(try decode(AvailablePlugin.self, "{\(base)}").runsCode == nil)
        #expect(try decode(AvailablePlugin.self, "{\(base),\"runs_code\":null}").runsCode == nil)
        #expect(try decode(AvailablePlugin.self, "{\(base),\"runs_code\":[]}").runsCode == [])
        #expect(try decode(AvailablePlugin.self, "{\(base),\"runs_code\":[\"hooks\"]}").runsCode == ["hooks"])
    }

    @Test func installWarningWording() {
        var p = AvailablePlugin(agent: .claude, name: "p", marketplace: "m", description: "d")
        #expect(p.installWarning == "This plugin may run code outside the agent's sandbox. Switchyard can't tell before it's installed.")
        p.runsCode = []
        #expect(p.installWarning == nil)
        p.runsCode = ["hooks", "mcp_servers"]
        #expect(p.installWarning?.contains("hooks, mcp servers") == true)
        #expect(p.installWarning?.contains("outside the agent's sandbox") == true)
    }

    @Test func approvalAlsoDefaultsToEmptyAndDecodesLeniently() throws {
        let base = #""id":"a","session_id":"s","capability":"local_commands","detail":"x","requested_at":"2026-01-01T00:00:00Z""#
        #expect(try decode(Approval.self, "{\(base)}").also.isEmpty)
        let a = try decode(Approval.self, "{\(base),\"also\":[{\"capability\":\"network_outside_allowlist\",\"detail\":\"curl x\"},{\"capability\":\"future_thing\"},{\"junk\":1}]}")
        #expect(a.also.count == 2)
        #expect(a.also[0].capability == .networkOutsideAllowlist && a.also[0].detail == "curl x")
        #expect(a.also[1].capability.displayName == "Future thing" && a.also[1].detail == "")
        let b = try decode(Approval.self, "{\(base),\"also\":null}")
        #expect(b.also.isEmpty)
    }

    @Test func policyKeepsMcpAllowlistThroughSave() throws {
        let json = #"{"name":"balanced","rules":{},"mcp_allowlist":["github__get_issue","slack__*"]}"#
        let p = try decode(PolicyProfile.self, json)
        #expect(p.mcpAllowlist == ["github__get_issue", "slack__*"])
        let out = String(decoding: try CoreJSON.encoder.encode(p), as: UTF8.self)
        #expect(out.contains("\"mcp_allowlist\""))
        #expect(try decode(PolicyProfile.self, #"{"name":"x","rules":{}}"#).mcpAllowlist.isEmpty)
    }
}
