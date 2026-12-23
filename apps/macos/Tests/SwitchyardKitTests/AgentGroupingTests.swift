import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite(.serialized) struct AgentGroupingTests {
    private func agent(_ id: String, _ repo: String?, _ state: SessionState = .running, reason: WaitingReason? = nil, host: String = "local", pinned: Bool = false) -> Session {
        var session = Session(id: id, name: id, host: host, repoPath: repo, state: state, waitingReason: reason)
        session.pinned = pinned
        return session
    }

    private func rows(_ store: AppStore) -> [String] {
        store.sidebarSections.map { "\($0.title): \($0.agents.map(\.id).joined(separator: " "))" }
    }

    @Test func pinnedAgentsAreOnTopAndAProjectListsWhatAsksFirst() {
        let store = makeStore(server: FakeCoreServer(socketPath: tempSocketPath()))
        store.sessions = [
            agent("run", "/a/infra"), agent("done", "/a/infra", .done), agent("finished", "/a/infra", .waitingOnMe, reason: .question),
            agent("asks", "/a/infra", .waitingOnMe, reason: .terminal), agent("other", "/b/infra", host: "buildbox"),
            agent("scratch", nil), agent("kept", "/a/infra", pinned: true), agent("web", "/a/web"),
        ]
        store.agentGrouping = .project
        #expect(rows(store) == ["Pinned: kept", "a/infra: asks finished run done", "b/infra: other", "web: web", "Scratch: scratch"])
        store.agentGrouping = .computer
        #expect(rows(store) == ["Pinned: kept", "This Mac: asks finished run scratch web done", "buildbox: other"])
        store.agentGrouping = .state
        #expect(rows(store) == ["Pinned: kept", "Waiting for you: asks finished", "Running: run other scratch web", "Done: done"])
    }

    @Test func coloursAndPinsAreKeptByCoreAndNotOfferedByAnOlderOne() async throws {
        let server = FakeCoreServer(socketPath: tempSocketPath())
        try server.start(); defer { server.stop() }
        let store = makeStore(server: server)
        store.start(); defer { store.stop() }
        #expect(await waitUntil { store.hasLoaded && server.subscriberCount == 1 })
        #expect(store.projectsSupported == true)
        await store.setColor(.purple, project: "/a/infra")
        #expect(store.projectColors == ["/a/infra": .purple])
        await store.setPinned("s1", true)
        #expect(store.session("s1")?.pinned == true)
        // Another app changes it.
        _ = try await store.client.setProjectColor("/a/infra", nil)
        #expect(await waitUntil { store.projectColors.isEmpty })

        server.state.projectsEnabled = false
        await store.reloadProjects()
        #expect(store.projectsSupported == false)
    }
}
