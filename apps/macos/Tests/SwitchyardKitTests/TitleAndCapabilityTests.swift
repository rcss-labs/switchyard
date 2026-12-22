import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite struct TitleAndCapabilityTests {
    @Test func titleDropsTheKeyItAlreadyStartsWith() {
        #expect(AgentTitle.display(name: "DO-4631 Move dev Mongo", key: "DO-4631") == "Move dev Mongo")
        #expect(AgentTitle.display(name: "DO-4631: Move dev Mongo", key: "DO-4631") == "Move dev Mongo")
        #expect(AgentTitle.display(name: "do-4631 - Move", key: "DO-4631") == "Move")
    }
    @Test func titleKeepsNamesThatDoNotStartWithTheKey() {
        #expect(AgentTitle.display(name: "Try out a Rust CLI idea", key: "S4") == "Try out a Rust CLI idea")
        #expect(AgentTitle.display(name: "DO-46310 other", key: "DO-4631") == "DO-46310 other")
    }
    @Test func titleNeverBecomesEmpty() {
        #expect(AgentTitle.display(name: "DO-4631", key: "DO-4631") == "DO-4631")
    }

    @Test func tamperCapabilityHasItsWireNameAndLabel() throws {
        #expect(Capability.tamperWithGuardrails.rawValue == "tamper_with_guardrails")
        #expect(Capability(rawValue: "tamper_with_guardrails") == .tamperWithGuardrails)
        #expect(Capability.tamperWithGuardrails.displayName == "Tamper with guardrails")
        #expect(Capability.allCases.last == .tamperWithGuardrails)
    }

    @Test func unknownCapabilitiesKeepTheirNameAndRoundTrip() throws {
        let m = try CoreJSON.decoder.decode(CapabilityMap<RuleMode>.self, from: Data(#"{"aws_read":"allow","future_thing":"ask"}"#.utf8))
        #expect(m[.awsRead] == .allow)
        #expect(m[.other("future_thing")] == .ask)
        #expect(Capability.other("future_thing").displayName == "Future thing")
        let back = try CoreJSON.decoder.decode(CapabilityMap<RuleMode>.self, from: try CoreJSON.encoder.encode(m))
        #expect(back == m)
    }

    @Test func approvalWithAnUnknownCapabilityStillDecodes() throws {
        let json = #"{"id":"a","session_id":"s","capability":"brand_new_power","detail":"x","requested_at":"2026-12-21T10:00:00Z"}"#
        let a = try CoreJSON.decoder.decode(Approval.self, from: Data(json.utf8))
        #expect(a.capability == .other("brand_new_power"))
        #expect(a.capability.displayName == "Brand new power")
    }
}
