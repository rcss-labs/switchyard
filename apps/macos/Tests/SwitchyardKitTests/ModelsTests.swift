import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct ModelsTests {
    @Test func decodesSessionWithDefaultsAndFractionalDates() throws {
        let json = """
        {"id":"s1","name":"Fix it","agent":"claude","host":"local","workspace_kind":"worktree",
         "path":"/tmp/w","tmux_target":"sy-s1","policy":"balanced","state":"waiting_on_me",
         "waiting_reason":"plan_ready","created_at":"2026-12-21T10:00:00.123456Z"}
        """
        let s = try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8))
        #expect(s.state == .waitingOnMe)
        #expect(s.waitingReason == .planReady)
        #expect(s.overrides.isEmpty)
        #expect(s.usage.estimatedCostUsd == 0)
        #expect(s.branch == nil)
        #expect(s.createdAt.timeIntervalSince1970 > 1_700_000_000)
    }

    @Test func decodesWholeSecondDates() throws {
        let json = #"{"id":"a","session_id":"s","capability":"aws_write_prod","detail":"x","requested_at":"2026-12-21T10:00:00Z"}"#
        let a = try CoreJSON.decoder.decode(Approval.self, from: Data(json.utf8))
        #expect(a.capability == .awsWriteProd)
        #expect(a.decision == nil)
        #expect(a.isPending)
    }

    @Test func capabilityMapsUseJSONObjects() throws {
        let map = CapabilityMap<RuleMode>([.awsWriteProd: .block, .gitPushOwnBranch: .allow])
        let data = try CoreJSON.encoder.encode(map)
        let object = try #require(JSONSerialization.jsonObject(with: data) as? [String: String])
        #expect(object == ["aws_write_prod": "block", "git_push_own_branch": "allow"])
        #expect(try CoreJSON.decoder.decode(CapabilityMap<RuleMode>.self, from: data) == map)
    }

    @Test func unknownCapabilitiesAreIgnoredNotFatal() throws {
        let m = try CoreJSON.decoder.decode(CapabilityMap<RuleMode>.self, from: Data(#"{"aws_read":"allow","future_thing":"ask"}"#.utf8))
        #expect(m.values == [.awsRead: .allow])
    }

    @Test func policyProfileDecodes() throws {
        let json = #"{"name":"balanced","rules":{"terraform_apply":{"mode":"block","approvable":false}}}"#
        let p = try CoreJSON.decoder.decode(PolicyProfile.self, from: Data(json.utf8))
        #expect(p.rules[.terraformApply]?.approvable == false)
        #expect(p.protectedBranches.isEmpty)
    }

    @Test func minimalScratchCreateRequestOmitsNils() throws {
        let data = try CoreJSON.encoder.encode(CreateSession(workspace: .scratch))
        let obj = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(Set(obj.keys) == ["workspace", "overrides"])
        #expect(obj["workspace"] as? [String: String] == ["kind": "scratch"])
    }

    @Test func worktreeWorkspaceEncodesTaggedKind() throws {
        let req = CreateSession(workspace: .worktree(repoPath: "/r", branch: "b", baseBranch: nil), sourceItemId: "i1", planFirst: true)
        let obj = try #require(JSONSerialization.jsonObject(with: try CoreJSON.encoder.encode(req)) as? [String: Any])
        let ws = try #require(obj["workspace"] as? [String: Any])
        #expect(ws["kind"] as? String == "worktree")
        #expect(ws["repo_path"] as? String == "/r")
        #expect(ws["base_branch"] == nil)
        #expect(obj["source_item_id"] as? String == "i1")
        #expect(obj["plan_first"] as? Bool == true)
    }

    @Test func decodesEvents() throws {
        func event(_ s: String) throws -> Event { try CoreJSON.decoder.decode(Event.self, from: Data(s.utf8)) }
        #expect(try event(#"{"type":"inbox_changed","data":{"unseen":3}}"#) == .inboxChanged(unseen: 3))
        #expect(try event(#"{"type":"session_removed","data":{"id":"s9"}}"#) == .sessionRemoved(id: "s9"))
        #expect(try event(#"{"type":"notice","data":{"kind":"plan_ready","title":"t","body":"b","session_id":null}}"#)
            == .notice(kind: .planReady, title: "t", body: "b", sessionId: nil))
    }

    @Test func settingsFillDefaultsForMissingFields() throws {
        let s = try CoreJSON.decoder.decode(CoreSettings.self, from: Data("{}".utf8))
        #expect(s.pollIntervalSeconds == 120)
        #expect(s.defaultPolicy == "balanced")
        #expect(s.finishDefaults.removeWorktree)
        #expect(!s.finishDefaults.exportToObsidian)
    }

    @Test func settingsRoundTripKeepsSnakeCase() throws {
        var s = CoreSettings()
        s.jiraBaseUrl = "https://x.atlassian.net"
        s.enabledSources = [.jira, .github]
        let data = try CoreJSON.encoder.encode(s)
        let obj = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(obj["jira_base_url"] as? String == "https://x.atlassian.net")
        #expect(obj["enabled_sources"] as? [String] == ["jira", "github"])
        #expect(try CoreJSON.decoder.decode(CoreSettings.self, from: data) == s)
    }

    @Test func credentialKindsUseTheWireNames() throws {
        let b = CredentialBinding(name: "x", kind: .onePassword, reference: "op://a/b/c", visibility: .envVisible, envVar: "TOKEN")
        let obj = try #require(JSONSerialization.jsonObject(with: try CoreJSON.encoder.encode(b)) as? [String: Any])
        #expect(obj["kind"] as? String == "one_password")
        #expect(obj["visibility"] as? String == "env_visible")
        #expect(obj["ttl_seconds"] as? Int == 900)
    }

    @Test func jsonValueRoundTrips() throws {
        let v: JSONValue = ["a": [1, "x", nil, true], "b": 2.5]
        #expect(try CoreJSON.decoder.decode(JSONValue.self, from: try CoreJSON.encoder.encode(v)) == v)
    }
}
