import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite struct ConsentAndPlanGateModelTests {
    private let base = #""id":"s","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","tmux_target":"t","policy":"balanced","state":"failed","created_at":"2026-01-01T00:00:00Z""#
    private func decode(_ extra: String) throws -> Session {
        try CoreJSON.decoder.decode(Session.self, from: Data("{\(base)\(extra)}".utf8))
    }

    @Test func newFieldsDefaultAndDecode() throws {
        let none = try decode("")
        #expect(none.unreviewableFiles.isEmpty && !none.planFirst && !none.planApproved)
        let s = try decode(#","unreviewable_files":[".claude/settings.json: symlink"],"plan_first":true,"plan_approved":false"#)
        #expect(s.unreviewableFiles == [".claude/settings.json: symlink"] && s.planFirst && !s.planApproved)
        let bad = try decode(#","unreviewable_files":"x","plan_first":"yes","plan_approved":4"#)
        #expect(bad.unreviewableFiles.isEmpty && !bad.planFirst && !bad.planApproved)
    }

    @Test func trustIsOfferedOnlyWhenEveryFileCouldBeShown() throws {
        #expect(try decode(#","needs_project_consent":true"#).canTrustProjectSettings)
        #expect(try !decode(#","needs_project_consent":true,"unreviewable_files":["a: too large"]"#).canTrustProjectSettings)
    }

    @Test func planGateAppliesUntilApprovedInEveryState() throws {
        for state in SessionState.allCases {
            var s = try decode(#","plan_first":true"#)
            s.state = state
            #expect(s.planNeedsApproval == (state != .done && state != .review))
            s.planApproved = true
            #expect(!s.planNeedsApproval)
        }
        #expect(try !decode("").planNeedsApproval)
    }

    @Test func outsidePolicyEntriesGetReadableKinds() {
        #expect(OutsidePolicyEntry(raw: "Hook PreToolUse: ./x.sh").kind == "Hook")
        #expect(OutsidePolicyEntry(raw: "MCP server: search (npx s)").kind == "MCP server")
        #expect(OutsidePolicyEntry(raw: ".claude/settings.json: statusLine = {\"type\":\"command\"}").kind == "Setting")
        #expect(OutsidePolicyEntry(raw: ".claude/settings.json: statusLine = {\"type\":\"command\"}").text.contains("statusLine"))
    }
}

@MainActor @Suite(.serialized) struct ConsentAndPlanGateStoreTests {
    @Test func trustingUnreviewableSettingsIsRefusedAndStaysFailed() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(gatedCases: true))
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let s = try #require(store.sessions.first { !$0.unreviewableFiles.isEmpty })
        await store.retry(s.id, trustProjectHooks: true)
        #expect(store.toast?.isError == true)
        #expect(store.session(s.id)?.needsProjectConsent == true)
        await store.retry(s.id, isolateProject: true)
        #expect(store.session(s.id)?.needsProjectConsent == false)
        #expect(store.session(s.id)?.state == .running)
    }

    @Test func approvingThePlanOpensTheGateInAnyState() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(gatedCases: true))
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server, viewState: nil)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded })
        let gated = try #require(store.sessions.first { $0.planNeedsApproval && $0.state == .running })
        await store.approvePlan(gated.id)
        #expect(store.session(gated.id)?.planApproved == true)
        #expect(store.session(gated.id)?.planNeedsApproval == false)
    }
}
