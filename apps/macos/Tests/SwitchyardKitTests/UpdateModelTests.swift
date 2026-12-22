import Foundation
import Testing
@testable import SwitchyardKit

struct UpdateModelTests {
    private func status(_ json: String) throws -> UpdateStatus { try CoreJSON.decoder.decode(UpdateStatus.self, from: Data(json.utf8)) }

    @Test func statusFillsMissingFieldsAndTreatsUnknownPhaseAsIdle() throws {
        let s = try status(#"{"current_version":"0.1.0","phase":"reticulating"}"#)
        #expect(s.phase == .idle)
        #expect(s.available == nil && s.progress == nil && s.error == nil && s.blocker == nil && s.lastChecked == nil)
        #expect(try status("{}").currentVersion == "")
    }

    @Test func statusDecodesAnAvailableUpdate() throws {
        let s = try status(#"""
        {"current_version":"0.1.0","phase":"downloading","progress":42,"last_checked":"2026-12-22T10:00:00Z",
         "available":{"version":"0.2.0","notes":"# New","url":"https://example.com/r","published_at":"2026-12-21T09:00:00Z","size":1048576}}
        """#)
        #expect(s.phase == .downloading && s.progress == 42)
        #expect(s.available?.version == "0.2.0" && s.available?.size == 1_048_576)
        #expect(s.lastChecked != nil && s.available?.publishedAt != nil)
        // An available update without notes, url or size is still usable.
        #expect(try status(#"{"available":{"version":"0.3.0"}}"#).available?.notes == "")
        // One without a version is not an update.
        #expect(try status(#"{"available":{"notes":"x"}}"#).available == nil)
    }

    @Test func eventsDecodeUpdateChangedAndUnknownNoticeKinds() throws {
        func event(_ s: String) throws -> Event { try CoreJSON.decoder.decode(Event.self, from: Data(s.utf8)) }
        guard case .updateChanged(let s) = try event(#"{"type":"update_changed","data":{"current_version":"0.1.0","phase":"installing"}}"#) else {
            Issue.record("not update_changed"); return
        }
        #expect(s.phase == .installing)
        #expect(try event(#"{"type":"notice","data":{"kind":"update_available","title":"t","body":"b","session_id":null}}"#)
            == .notice(kind: .updateAvailable, title: "t", body: "b", sessionId: nil))
        #expect(try event(#"{"type":"notice","data":{"kind":"from_the_future","title":"t","body":"b","session_id":null}}"#)
            == .notice(kind: .unknown, title: "t", body: "b", sessionId: nil))
    }

    @Test func settingsKeepCheckForUpdatesAndSandboxAgentsThroughARoundTrip() throws {
        #expect(try CoreJSON.decoder.decode(CoreSettings.self, from: Data("{}".utf8)).checkForUpdates)
        var s = CoreSettings()
        s.checkForUpdates = false
        s.sandboxAgents = false
        let data = try CoreJSON.encoder.encode(s)
        let obj = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(obj["check_for_updates"] as? Bool == false)
        #expect(obj["sandbox_agents"] as? Bool == false)
        let back = try CoreJSON.decoder.decode(CoreSettings.self, from: data)
        #expect(!back.checkForUpdates && !back.sandboxAgents)
    }

    @Test(arguments: [
        ("0.2.0", "0.1.0", true), ("0.10.0", "0.9.0", true), ("1.0.0", "0.99.9", true),
        ("0.1.0", "0.1.0", false), ("0.1.0", "0.2.0", false), ("v0.2.0", "0.1.0", true),
        ("0.2.0", "0.2.0-beta.1", true), ("0.2.0-beta.1", "0.2.0", false),
        ("0.2", "0.1.9", true), ("0.2.0+build5", "0.2.0", false),
        ("garbage", "0.1.0", false), ("0.2.0", "garbage", false), ("", "0.1.0", false),
    ])
    func comparesVersionsNumerically(newer: String, than older: String, expected: Bool) {
        #expect(AppVersion.isNewer(newer, than: older) == expected)
    }
}
