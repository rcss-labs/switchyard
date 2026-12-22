import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

private func status(docker: String?) throws -> MachineStatus {
    let tail = docker.map { #","docker":\#($0)"# } ?? ""
    return try CoreJSON.decoder.decode(MachineStatus.self, from: Data(#"{"cores":4,"memory_total_bytes":1,"interval_seconds":10\#(tail)}"#.utf8))
}

@Suite struct DockerDecodingTests {
    @Test func aCoreWithoutDockerHasNone() throws {
        #expect(try status(docker: nil).docker == nil)
        #expect(try status(docker: "null").docker == nil)
    }

    @Test func aFullAnswerOfTheContractDecodes() throws {
        let json = #"""
        {"state":"running","name":"Docker Desktop","version":"29.3.1","images_bytes":24600000000,"volumes_bytes":8100000000,
         "containers":[{"id":"a81d55e0c9f2","name":"retry-api-1","image":"retry-api:dev","project":"retry","service":"api",
           "session_id":"s1","relation":"own_folder","health":"unhealthy",
           "load":{"cpu_percent":3.0,"memory_bytes":408000000,"disk_bytes_per_second":200000.0,"network_bytes_per_second":400000.0},
           "memory_limit_bytes":1073741824,"cpu_history":[2.5,null,3.0],"ports":["8081 -> 8080"],
           "folder":"/Users/me/x","mounts":["/a -> /b"],"volumes":[],"started_at":"2026-12-22T08:00:00Z","restarts":3}]}
        """#
        let d = try #require(try status(docker: json).docker)
        #expect(d.state == .running && d.engineText == "Docker Desktop 29.3.1" && d.imagesBytes == 24_600_000_000)
        let c = try #require(d.containers.first)
        #expect(c.relation == .ownFolder && c.health == .unhealthy && c.sessionId == "s1" && c.restarts == 3)
        #expect(c.cpuHistory == [2.5, nil, 3.0] && c.load.memoryBytes == 408_000_000 && c.memoryLimitBytes == 1_073_741_824 && c.startedAt != nil)
    }

    @Test func unknownValuesAndMissingFieldsAreTolerated() throws {
        let unknownState = try #require(try status(docker: #"{"state":"on_fire","containers":[{"id":"x1"}]}"#).docker)
        #expect(unknownState.state == .notRunning, "an unknown state counts as not running, as the contract says")
        #expect(unknownState.containers.isEmpty, "nothing is listed unless Docker runs")

        let json = #"{"state":"running","brand_new":1,"containers":[{"id":"c1","relation":"sideways","health":"on_fire","future":true},{"name":"no id at all"},{"id":"c2","name":7,"load":null,"cpu_history":"x","restarts":"many"}]}"#
        let d = try #require(try status(docker: json).docker)
        #expect(d.containers.map(\.id) == ["c1", "c2"], "a container with no id cannot be chosen and is left out; the others stay")
        let c1 = d.containers[0]
        #expect(c1.relation == .none && c1.health == .none && c1.name.isEmpty && c1.title == "c1")
        #expect(c1.load == Load() && c1.cpuHistory.isEmpty && c1.startedAt == nil && c1.memoryLimitBytes == nil)
        #expect(d.containers[1].restarts == 0 && d.containers[1].cpuHistory.isEmpty)
        #expect(d.imagesBytes == nil && d.engineText == nil)
    }

    @Test func textFromDockerCannotMoveOrHideOtherText() throws {
        let json = #"{"state":"running","name":"Docker\u202eDesktop","containers":[{"id":"c1","name":"web\n\u001b[2Jevil","image":"\u202egpj.exe","ports":["80 -> 80\r"],"folder":"\#(String(repeating: "x", count: 5000))"}]}"#
        let d = try #require(try status(docker: json).docker)
        let c = try #require(d.containers.first)
        #expect(c.name == "web \u{FFFD}[2Jevil" && c.image == "\u{FFFD}gpj.exe" && c.ports == ["80 -> 80 "])
        #expect(d.name == "Docker\u{FFFD}Desktop" && c.folder?.count == 400)
    }

    @Test func nothingWrongWithDockerHidesTheGraphs() throws {
        let m = try status(docker: #""a string where an object should be""#)
        #expect(m.docker == nil && m.cores == 4)
    }
}

@Suite struct ContainerGroupingTests {
    private func container(_ id: String, session: String?, _ relation: ContainerRelation = .ownFolder, cpu: Double? = 1, memory: UInt64? = 1_073_741_824) -> MachineContainer {
        MachineContainer(id: id, name: "name-\(id)", sessionId: session, relation: relation, load: Load(cpuPercent: cpu, memoryBytes: memory))
    }

    @Test func aSessionTheAppDoesNotKnowIsNotFromAnAgent() {
        let all = [container("a", session: "s1"), container("b", session: "gone"), container("c", session: nil, .none), container("d", session: "s1", .repository)]
        let groups = ContainerGroup.make(all, filter: .all, knownAgents: ["s1"])
        #expect(groups.map(\.id) == ["s1", ""])
        #expect(groups[0].items.map(\.id).sorted() == ["a", "d"])
        #expect(groups[1].items.map(\.id).sorted() == ["b", "c"] && groups[1].agentId == nil)
        #expect(ContainerGroup.noAgentTitle == "Not from an agent")
    }

    @Test func aSessionIdWithoutARelationDoesNotCount() {
        let c = container("a", session: "s1", .none)
        #expect(c.agentId(knownAgents: ["s1"]) == nil)
    }

    @Test func theFiltersSplitTheSameWay() {
        let all = [container("a", session: "s1"), container("b", session: "gone"), container("c", session: nil, .none)]
        #expect(ContainerGroup.make(all, filter: .agents, knownAgents: ["s1"]).flatMap(\.items).map(\.id) == ["a"])
        #expect(ContainerGroup.make(all, filter: .others, knownAgents: ["s1"]).flatMap(\.items).map(\.id).sorted() == ["b", "c"])
        #expect(ContainerGroup.make([], filter: .all, knownAgents: []).isEmpty)
    }

    @Test func theBusiestContainerComesFirstAndUnknownLoadLast() {
        let all = [container("a", session: nil, .none, cpu: nil), container("b", session: nil, .none, cpu: 5), container("c", session: nil, .none, cpu: 0)]
        #expect(ContainerGroup.make(all, filter: .all, knownAgents: [])[0].items.map(\.id) == ["b", "c", "a"])
    }

    @Test func theSummaryNeverCountsAMissingFigureAsZero() {
        #expect(ContainerGroup.summary([container("a", session: nil), container("b", session: nil)]) == "2 containers · 2% · 2.0 GB")
        #expect(ContainerGroup.summary([container("a", session: nil, cpu: nil, memory: nil)]) == "1 container · – · –")
        #expect(ContainerText.upFor(nil) == "–" && ContainerText.publishedPorts(container("a", session: nil)) == "–")
    }
}

@MainActor
private func loadedStore(_ state: FakeCoreState) async throws -> (FakeCoreServer, AppStore) {
    let server = FakeCoreServer(socketPath: tempSocketPath(), state: state)
    try server.start()
    let store = makeStore(server: server)
    store.start()
    #expect(await waitUntil { store.hasLoaded })
    return (server, store)
}

@MainActor @Suite(.serialized) struct ContainerSelectionTests {
    @Test func theChosenContainerSurvivesARefreshAndGoesWhenItStops() async throws {
        let (server, store) = try await loadedStore(.sample()); defer { store.stop(); server.stop() }
        let m = store.machine
        await m.refresh()
        let docker = try #require(m.docker)
        #expect(docker.state == .running && docker.containers.count == 8)
        m.selectContainer("a81d55e0c9f2")
        #expect(m.selectedContainerId == "a81d55e0c9f2")
        #expect(m.selectedId == "s3", "the agent it belongs to is chosen with it")
        await m.refresh()
        #expect(m.selectedContainerId == "a81d55e0c9f2", "a refresh keeps the choice")
        m.period = .day
        await m.refresh()
        #expect(m.selectedContainerId == "a81d55e0c9f2", "so does another period")
        server.state.stopContainer("a81d55e0c9f2")
        await m.refresh()
        #expect(m.selectedContainerId == nil, "a container that has stopped is not kept")
        #expect(m.docker?.containers.count == 7)
        m.selectContainer("a81d55e0c9f2")
        #expect(m.selectedContainerId == nil, "nor chosen again")
    }

    @Test func choosingAnAgentClosesTheContainer() async throws {
        let (server, store) = try await loadedStore(.sample()); defer { store.stop(); server.stop() }
        await store.machine.refresh()
        store.machine.selectContainer("c2e4471d08b6")
        store.machine.selectAgent("s3")
        #expect(store.machine.selectedContainerId == nil && store.machine.selectedId == "s3")
    }

    @Test func eachDockerStateReachesTheModel() async throws {
        for (scenario, state) in [(FakeCoreState.DockerScenario.notInstalled, DockerState.notInstalled), (.notRunning, .notRunning), (.noAccess, .noAccess), (.empty, .running)] {
            let s = FakeCoreState.sample(); s.dockerScenario = scenario
            let (server, store) = try await loadedStore(s); defer { store.stop(); server.stop() }
            await store.machine.refresh()
            #expect(store.machine.docker?.state == state && store.machine.docker?.containers.isEmpty == true)
        }
    }

    @Test func anOlderCoreShowsNothingAboutDocker() async throws {
        let s = FakeCoreState.sample(); s.dockerScenario = .absent
        let (server, store) = try await loadedStore(s); defer { store.stop(); server.stop() }
        await store.machine.refresh()
        #expect(store.machine.board != nil && store.machine.docker == nil)
    }
}
