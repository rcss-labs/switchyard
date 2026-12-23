import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct InstallWarningTests {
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
        #expect(p.installWarning == "This plugin may run code on this computer. Switchyard can't tell before it's installed.")
        p.runsCode = []
        #expect(p.installWarning == nil)
        p.runsCode = ["hooks", "mcp_servers"]
        #expect(p.installWarning?.contains("hooks, mcp servers") == true)
        #expect(p.installWarning?.contains("with your access") == true)
    }
}
