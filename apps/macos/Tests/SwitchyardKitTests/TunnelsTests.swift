import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@MainActor @Suite struct TunnelsTests {
    private var fixture: Tunnels { FakeReach.fixture("tunnels.json") }

    private final class Pages { var opened: [URL] = [] }

    private func loaded() async throws -> (FakeCoreServer, AppStore, RecordingTerminal, Pages) {
        let (server, store, terminal) = try await reachStore()
        let pages = Pages()
        store.tunnels.openPage = { pages.opened.append($0) }
        store.tunnels.pause = .milliseconds(50)
        return (server, store, terminal, pages)
    }

    private let request = TunnelRequest(host: "build-box", targetHost: "127.0.0.1", targetPort: 3000, name: "vite")

    @Test func aRowSaysWhereItLeadsAndOnlyAnOpenWebPortHasAPage() {
        let open = fixture.open
        #expect(open[0].route == "127.0.0.1:15432 -> db.internal:5432 through build-box")
        // A database: nothing for a browser.
        #expect(open[0].webPage == nil)
        #expect(open[0].told == "orders db is reachable at 127.0.0.1:15432.")
        #expect(open[2].stateWords == "reconnecting, try 2")
        // The host's link is down: nothing is tried or counted.
        var waiting = open[2]
        waiting.tries = nil
        #expect(waiting.stateWords == "waits for the connection to gpu-box")
        // An open tunnel says the last connection the far end did not take.
        var refused = open[0]
        refused.reason = "db.internal:5432 refused the connection at 14:02"
        #expect(refused.facts.hasPrefix("open · since "))
        #expect(refused.facts.hasSuffix(" · db.internal:5432 refused the connection at 14:02"))
        var web = open[2]
        #expect(web.webPage == nil)
        web.state = .open
        #expect(web.webPage == URL(string: "https://127.0.0.1:8443"))
    }

    @Test func aServerOfAHostIsReachedWhereItListens() throws {
        func row(_ address: String, host: String?) throws -> RunningRow {
            let place = host.map { #""host":"\#($0)","# } ?? ""
            let json = #"{"id":"r",\#(place)"kind":"process","name":"vite","by":"tree","chain":[],"ports":[{"address":"\#(address)","port":5173,"open_to_network":false}]}"#
            return try CoreJSON.decoder.decode(RunningRow.self, from: Data(json.utf8))
        }
        func tunnel(_ address: String, host: String?) throws -> TunnelRequest? {
            let row = try row(address, host: host)
            return row.tunnel(to: row.ports[0])
        }
        #expect(try tunnel("0.0.0.0", host: "box") == TunnelRequest(host: "box", targetHost: "127.0.0.1", targetPort: 5173, name: "vite"))
        #expect(try tunnel("::1", host: "box")?.targetHost == "::1")
        #expect(try tunnel("10.0.0.4", host: "box")?.targetHost == "10.0.0.4")
        #expect(try tunnel("0.0.0.0", host: nil) == nil)
    }

    @Test func openHereShowsThePageOnceTheTunnelAnswers() async throws {
        let (server, store, _, pages) = try await loaded(); defer { server.stop(); store.stop() }
        let done = Task { await store.tunnels.openHere(request) }
        #expect(await waitUntil { server.state.reach.called("tunnels.open").count == 1 })
        try await Task.sleep(for: .milliseconds(150))
        #expect(pages.opened.isEmpty)
        server.state.reach.changeTunnels { $0.open[0].state = .open }
        await done.value
        #expect(pages.opened == [URL(string: "http://127.0.0.1:3000")!])
        // It stands already: no second one.
        await store.tunnels.openHere(request)
        #expect(server.state.reach.called("tunnels.open").count == 1)
        #expect(pages.opened.count == 2)
    }

    @Test func aTunnelThatIsLostSaysWhyAndOpensNothing() async throws {
        let (server, store, _, pages) = try await loaded(); defer { server.stop(); store.stop() }
        let done = Task { await store.tunnels.openHere(request) }
        #expect(await waitUntil { server.state.reach.called("tunnels.open").count == 1 })
        server.state.reach.changeTunnels { $0.open[0].state = .lost; $0.open[0].reason = "Permission denied" }
        await done.value
        #expect(pages.opened.isEmpty)
        #expect(store.toast?.message == "vite: the tunnel did not open. Permission denied")
    }

    @Test func aChangeIsReadOnlyWhileTheCardIsShown() async throws {
        let (server, store, _, _) = try await loaded(); defer { server.stop(); store.stop() }
        await store.tunnels.load()
        server.state.reach.changeTunnels { $0 = self.fixture }
        server.broadcast(.tunnelsChanged)
        try await Task.sleep(for: .milliseconds(200))
        #expect(store.tunnels.view?.open.isEmpty == true)
        // The card changes its place: the arriving one is there before the leaving one goes.
        let leaving = UUID(), arriving = UUID()
        store.tunnels.watch(leaving, true)
        store.tunnels.watch(arriving, true)
        store.tunnels.watch(leaving, false)
        server.broadcast(.tunnelsChanged)
        #expect(await waitUntil { store.tunnels.view?.open.count == 4 })
        store.tunnels.watch(arriving, false)
        #expect(!store.tunnels.shown)
    }

    @Test func tellingAnAgentPutsTheWordsInWithoutReturn() async throws {
        let (server, store, terminal, _) = try await loaded(); defer { server.stop(); store.stop() }
        let agent = try #require(store.sessions.first { $0.question == nil })
        await store.tunnels.tell(agent.id, about: fixture.open[0])
        #expect(terminal.typed == [.paste("orders db is reachable at 127.0.0.1:15432.")])
        // The owner's half-typed line stays theirs.
        terminal.typed = []
        terminal.lineClear = false
        await store.tunnels.tell(agent.id, about: fixture.open[0])
        #expect(terminal.typed.isEmpty)
        #expect(store.toast?.message.hasSuffix("There is a line in its terminal. Nothing was sent.") == true)
    }

    @Test func aLongProcessNameIsCutToWhatCoreTakes() throws {
        let long = String(repeating: "n", count: 140)
        let json = #"{"id":"r","host":"box","kind":"process","name":"\#(long)","by":"tree","chain":[],"ports":[{"address":"0.0.0.0","port":5173,"open_to_network":false}]}"#
        let row = try CoreJSON.decoder.decode(RunningRow.self, from: Data(json.utf8))
        #expect(row.tunnel(to: row.ports[0])?.name == String(repeating: "n", count: 100))
    }

    @Test func aTunnelGoesThroughAnotherComputerOnly() async throws {
        // The fake Core lists this computer as a host already, like Core.
        let (server, store, _) = try await reachStore()
        defer { server.stop(); store.stop() }
        // Core lists this computer among the hosts.
        #expect(await store.addHost(name: localHostName, sshTarget: ""))
        #expect(await store.addHost(name: "build-box", sshTarget: "me@box"))
        #expect(await waitUntil { store.hosts.contains { $0.name == localHostName } && store.hosts.contains { $0.name == "build-box" } })
        #expect(!store.tunnels.hosts.contains { $0.name == localHostName })
        #expect(store.tunnels.hosts.contains { $0.name == "build-box" })
    }

    @Test func openAgainThatFailsKeepsTheLostRow() async throws {
        let (server, store, _, _) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.reach.changeTunnels { $0 = self.fixture }
        await store.tunnels.load()
        server.override = { method, _ in method == "tunnels.open" ? .failure(RPCFailure(-32012, "gpu-box is not connected")) : nil }
        await store.tunnels.again(fixture.open[3])
        #expect(store.toast?.message == "gpu-box is not connected")
        #expect(!server.receivedMethods.contains("tunnels.close"))
        #expect(store.tunnels.view?.open.contains { $0.id == "t4" } == true)
    }

    @Test func openHereOnAPortWithoutPagesSaysWhereItIs() async throws {
        let (server, store, _, pages) = try await loaded(); defer { server.stop(); store.stop() }
        server.state.reach.changeTunnels { $0 = self.fixture }
        await store.tunnels.openHere(TunnelRequest(host: "build-box", targetHost: "db.internal", targetPort: 5432))
        #expect(pages.opened.isEmpty)
        #expect(store.toast?.message == "127.0.0.1:15432 is open.")
    }

    /// The sheet closes only for nil: what was typed stays with Core's words.
    @Test func aRefusedTunnelComesBackWithCoresWords() async throws {
        let (server, store, _, _) = try await loaded(); defer { server.stop(); store.stop() }
        server.override = { method, _ in method == "tunnels.open" ? .failure(RPCFailure(-32005, "port 3000 is taken")) : nil }
        #expect(await store.tunnels.open(request) == "port 3000 is taken")
    }
}
