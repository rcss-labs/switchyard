import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite struct ApprovalWarningModelTests {
    private let base = #""id":"a","session_id":"s","capability":"network_outside_allowlist","detail":"curl x","requested_at":"2026-01-01T00:00:00Z""#

    @Test func warningDecodesAndIsAbsentByDefault() throws {
        let with = try CoreJSON.decoder.decode(Approval.self, from: Data("{\(base),\"warning\":\"Opens the host.\"}".utf8))
        #expect(with.warning == "Opens the host.")
        #expect(try CoreJSON.decoder.decode(Approval.self, from: Data("{\(base)}".utf8)).warning == nil)
        #expect(try CoreJSON.decoder.decode(Approval.self, from: Data("{\(base),\"warning\":7}".utf8)).warning == nil)
    }
}

@MainActor @Suite(.serialized) struct ApprovalWarningStoreTests {
    private func loaded() async throws -> (FakeCoreServer, AppStore) {
        let server = FakeCoreServer(socketPath: tempSocketPath(), state: .sample(warnedApproval: true))
        try server.start()
        let store = makeStore(server: server, viewState: nil)
        store.start()
        #expect(await waitUntil { store.hasLoaded })
        return (server, store)
    }

    @Test func aNotificationNeverApprovesAWarnedApprovalButOpensTheApp() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let warned = try #require(store.approvals.first { $0.isPending && $0.warning != nil })
        let answered = await store.answerFromNotification(sessionId: warned.sessionId, decision: .once)
        #expect(!answered)
        #expect(store.approvals.first { $0.id == warned.id }?.isPending == true)
        #expect(store.route == .agent(warned.sessionId) && store.tab == .approvals)
    }

    @Test func aNotificationMayStillDenyAWarnedApproval() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let warned = try #require(store.approvals.first { $0.isPending && $0.warning != nil })
        #expect(await store.answerFromNotification(sessionId: warned.sessionId, decision: .deny))
        #expect(store.approvals.first { $0.id == warned.id }?.decision == .deny)
    }

    @Test func aNotificationApprovesAnOrdinaryApproval() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        let plain = try #require(store.approvals.first { $0.isPending && $0.warning == nil })
        #expect(await store.answerFromNotification(sessionId: plain.sessionId, decision: .once))
        #expect(store.approvals.first { $0.id == plain.id }?.decision == .once)
    }

    @Test func approvingAWarnedApprovalAnnouncesTheAgentRestart() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var restarted: [String] = []
        store.onAgentRestart = { restarted.append($0) }
        let warned = try #require(store.approvals.first { $0.isPending && $0.warning != nil })
        await store.decide(approvalId: warned.id, decision: .once)
        #expect(restarted == [warned.sessionId])
    }

    @Test func denyingOrApprovingAnOrdinaryApprovalDoesNotAnnounceARestart() async throws {
        let (server, store) = try await loaded(); defer { server.stop(); store.stop() }
        var restarted: [String] = []
        store.onAgentRestart = { restarted.append($0) }
        let plain = try #require(store.approvals.first { $0.isPending && $0.warning == nil })
        await store.decide(approvalId: plain.id, decision: .once)
        #expect(restarted.isEmpty)
    }
}
