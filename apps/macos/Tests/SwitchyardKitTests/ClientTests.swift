import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

@Suite(.serialized) struct ClientTests {
    @Test func connectsSubscribesAndCallsTypedMethods() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }

        #expect(await client.states.first { $0 == .connected } != nil)
        #expect(server.subscriberCount == 1)
        #expect(try await client.ping() == "0.1.0-fake")
        let sessions = try await client.listSessions()
        #expect(sessions.count == 8)
        #expect(sessions.first?.state == .waitingOnMe)
    }

    @Test func rpcErrorsKeepTheirCode() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }

        await #expect(throws: CoreError.self) { _ = try await client.savePolicy(balancedProfile, adminToken: "wrong") }
        do { _ = try await client.savePolicy(balancedProfile, adminToken: "wrong") }
        catch let e as CoreError { #expect(e.isAdminRequired) }
        let grant = try await client.adminUnlock()
        _ = try await client.savePolicy(balancedProfile, adminToken: grant.adminToken)
    }

    @Test func answersMatchRequestsWhenReturnedOutOfOrder() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        server.delays = ["sessions.list": .milliseconds(300)]
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }

        async let slow = client.listSessions()
        async let fast = client.listHosts()
        let hosts = try await fast
        #expect(hosts.contains { $0.name == localHostName })
        #expect(try await slow.count == 8)
    }

    @Test func deliversPushedEventsAfterSubscribe() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }

        server.broadcast(.inboxChanged(unseen: 4))
        let event = await client.events.first { $0 == .inboxChanged(unseen: 4) }
        #expect(event != nil)
    }

    @Test func callsFailFastWhileDisconnected() async throws {
        let client = CoreClient(socketPath: tempSocketPath(), policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        let state = await client.states.first { if case .disconnected = $0 { return true }; return false }
        #expect(state != nil)
        await #expect(throws: CoreError.notConnected) { _ = try await client.listSessions() }
    }

    @Test func reconnectsAfterTheServerRestarts() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        try server.start()
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }

        server.stop()
        let down = await client.states.first { if case .disconnected = $0 { return true }; return false }
        #expect(down != nil)

        try server.start(); defer { server.stop() }
        #expect(await client.states.first { $0 == .connected } != nil)
        #expect(try await client.listSessions().count == 8)
    }

    @Test func inFlightCallFailsWhenConnectionDrops() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        server.delays = ["sessions.list": .seconds(2)]
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start()
        defer { Task { await client.stop() } }
        _ = await client.states.first { $0 == .connected }

        let pending = Task { try await client.listSessions() }
        try await Task.sleep(for: .milliseconds(100))
        server.dropClients()
        await #expect(throws: CoreError.notConnected) { _ = try await pending.value }
    }
}
