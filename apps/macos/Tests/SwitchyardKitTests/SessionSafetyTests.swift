import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct SessionSafetyModelTests {
    private let base = #""id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","state":"failed","created_at":"2026-01-01T00:00:00Z""#
    private func decode(_ extra: String) throws -> Session {
        try CoreJSON.decoder.decode(Session.self, from: Data("{\(base)\(extra)}".utf8))
    }

    @Test func optionalSessionFieldsDefaultWhenAbsent() throws {
        let s = try decode("")
        #expect(!s.usesLfs && s.failureReason == nil)
    }

    @Test func optionalSessionFieldsDecode() throws {
        let s = try decode(#","uses_lfs":true,"failure_reason":"no git""#)
        #expect(s.usesLfs && s.failureReason == "no git")
    }

    @Test func wrongTypesAreIgnoredNotFatal() throws {
        let s = try decode(#","uses_lfs":"yes","failure_reason":5"#)
        #expect(!s.usesLfs && s.failureReason == nil)
    }
}
