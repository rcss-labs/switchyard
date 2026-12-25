import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct ModelsTests {
    /// A timeline of 200 agents holds hundreds of thousands of times: each is read without a formatter.
    @Test func manyTimesAreReadQuicklyAndExactly() {
        let formatter = ISO8601DateFormatter()
        for text in ["2026-12-24T07:40:00Z", "2024-02-29T23:59:59Z", "1999-01-01T00:00:00Z", "2026-12-24T09:40:00+02:00", "2026-02-30T00:00:00Z"] {
            #expect(CoreJSON.parseDate(text) == formatter.date(from: text), "\(text)")
        }
        let fraction = CoreJSON.parseDate("2026-12-24T07:40:00.250Z")!.timeIntervalSince(CoreJSON.parseDate("2026-12-24T07:40:00Z")!)
        #expect(abs(fraction - 0.25) < 0.001)
        for wrong in ["yesterday", "2026-12-24", "2026-12-24T07:40:00"] {
            #expect(CoreJSON.parseDate(wrong) == nil, "\(wrong)")
        }
        let began = ContinuousClock.now
        for i in 0..<100_000 { _ = CoreJSON.parseDate(i % 2 == 0 ? "2026-12-24T07:40:00Z" : "2026-12-23T23:59:59.123Z") }
        #expect(ContinuousClock.now - began < .seconds(1.5))
    }

    @Test func decodesSessionWithDefaultsAndFractionalDates() throws {
        let json = """
        {"id":"s1","name":"Fix it","agent":"claude","host":"local","workspace_kind":"worktree",
         "path":"/tmp/w","state":"waiting_on_me",
         "waiting_reason":"question","created_at":"2026-12-21T10:00:00.123456Z"}
        """
        let s = try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8))
        #expect(s.state == .waitingOnMe)
        #expect(s.waitingReason == .question)
        #expect(s.usage.estimatedCostUsd == 0)
        #expect(s.branch == nil)
        #expect(s.createdAt.timeIntervalSince1970 > 1_700_000_000)
    }

    @Test func decodesWholeSecondDates() throws {
        let date = try CoreJSON.decoder.decode([Date].self, from: Data(#"["2026-12-21T10:00:00Z"]"#.utf8))[0]
        #expect(date.timeIntervalSince1970 > 1_700_000_000)
    }

    @Test func minimalScratchCreateRequestOmitsNils() throws {
        let data = try CoreJSON.encoder.encode(CreateSession(workspace: .scratch))
        let obj = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(Set(obj.keys) == ["workspace"])
        #expect(obj["workspace"] as? [String: String] == ["kind": "scratch"])
    }

    @Test func worktreeWorkspaceEncodesTaggedKind() throws {
        let req = CreateSession(workspace: .worktree(repoPath: "/r", branch: "b", baseBranch: nil), sourceItemId: "i1")
        let obj = try #require(JSONSerialization.jsonObject(with: try CoreJSON.encoder.encode(req)) as? [String: Any])
        let ws = try #require(obj["workspace"] as? [String: Any])
        #expect(ws["kind"] as? String == "worktree")
        #expect(ws["repo_path"] as? String == "/r")
        #expect(ws["base_branch"] == nil)
        #expect(obj["source_item_id"] as? String == "i1")
    }

    @Test func decodesEvents() throws {
        func event(_ s: String) throws -> Event { try CoreJSON.decoder.decode(Event.self, from: Data(s.utf8)) }
        #expect(try event(#"{"type":"inbox_changed","data":{"unseen":3}}"#) == .inboxChanged(unseen: 3))
        #expect(try event(#"{"type":"session_removed","data":{"id":"s9"}}"#) == .sessionRemoved(id: "s9"))
        #expect(try event(#"{"type":"notice","data":{"kind":"agent_finished","title":"t","body":"b","session_id":null}}"#)
            == .notice(kind: .agentFinished, title: "t", body: "b", sessionId: nil))
    }

    @Test func settingsFillDefaultsForMissingFields() throws {
        let s = try CoreJSON.decoder.decode(CoreSettings.self, from: Data("{}".utf8))
        #expect(s.pollIntervalSeconds == 120)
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
        let b = CredentialBinding(name: "x", kind: .onePassword, reference: "op://a/b/c", envVar: "TOKEN")
        let obj = try #require(JSONSerialization.jsonObject(with: try CoreJSON.encoder.encode(b)) as? [String: Any])
        #expect(obj["kind"] as? String == "one_password")
        #expect(obj["env_var"] as? String == "TOKEN")
        #expect(obj["ttl_seconds"] as? Int == 900)
    }

    @Test func jsonValueRoundTrips() throws {
        let v: JSONValue = ["a": [1, "x", nil, true], "b": 2.5]
        #expect(try CoreJSON.decoder.decode(JSONValue.self, from: try CoreJSON.encoder.encode(v)) == v)
    }

    /// As crates/proto sends an opened item, with a tone and a field this app does not know.
    @Test func decodesAnOpenedItemAndSkipsWhatItDoesNotKnow() throws {
        let json = """
        {"id":"jira:DO-1","source":"jira","external_id":"DO-1","url":"https://x.atlassian.net/browse/DO-1","title":"T","body":"b",
         "status":"To Do","seen":true,"dismissed":false,"updated_at":"2026-12-21T10:00:00Z","detail_error":"Jira did not answer.",
         "detail":{"type_label":"Task","fetched_at":"2026-12-21T10:00:00Z","later":1,
                   "chips":[{"text":"To Do","tone":"neutral"},{"text":"New","tone":"purple"}],
                   "sections":[{"title":"Comments","collapsed":false,"comments":[{"author":"Dana","markdown":"hi","marked":false,"at":"2026-12-20T08:00:00Z"}]},
                               {"title":"Links","links":[{"title":"DO-2","key":"blocks"}]}],
                   "digest":{"state":"failed","problem":"No answer."}}}
        """
        let opened = try CoreJSON.decoder.decode(OpenedItem.self, from: Data(json.utf8))
        let detail = try #require(opened.item.detail)
        #expect(opened.detailError == "Jira did not answer.")
        #expect(detail.typeLabel == "Task" && detail.facts.isEmpty && detail.subtitle == nil)
        #expect(detail.chips.map(\.tone) == [.neutral, .neutral])
        #expect(detail.sections.map(\.title) == ["Comments", "Links"])
        #expect(detail.sections[0].comments.first?.author == "Dana")
        #expect(detail.sections[1].links.first?.key == "blocks")
        #expect(detail.digest == Digest(.failed, problem: "No answer."))
    }
}

/// Core lists the other computers only; this one is always a place to run an agent.
@Suite struct HostChoiceTests {
    private func host(_ name: String) -> AgentHost { AgentHost(name: name, sshTarget: name, status: .connected) }

    @Test func thisMacIsAlwaysAChoiceAndComesFirst() {
        #expect(AgentHost.choices([]) == ["local"])
        #expect(AgentHost.choices([host("box"), host("attic")]) == ["local", "box", "attic"])
        #expect(AgentHost.choices([host("box"), host("local")]) == ["local", "box"])
        #expect(AgentHost.label("local") == "This Mac")
        #expect(AgentHost.label("box") == "box")
    }
}
