import Foundation
import Testing
import FakeCoreKit
@testable import SwitchyardKit

/// The contract of docs/api.md, "Direct terminal": what the app reads and sends.
@Suite(.serialized) struct DirectTerminalModelsTests {
    private func session(_ extra: String = "") throws -> Session {
        let json = #"{"id":"s1","name":"n","agent":"claude","host":"local","workspace_kind":"scratch","path":"/p","policy":"balanced","state":"waiting_on_me","created_at":"2026-03-04T10:00:00Z"\#(extra)}"#
        return try CoreJSON.decoder.decode(Session.self, from: Data(json.utf8))
    }

    @Test func aSessionFromAnOlderCoreHasNoTerminalState() throws {
        let s = try session()
        #expect(s.terminal == .none)
        #expect(s.interruption == nil && s.lastMessage == nil && s.lastEventAt == nil)
    }

    @Test func theNewSessionFieldsAreRead() throws {
        let s = try session(#","waiting_reason":"interrupted","terminal":"elsewhere","interruption":{"cause":"core_lost","was_working":true,"at":"2026-03-04T10:05:00Z"},"last_message":"done","last_event_at":"2026-03-04T10:04:00Z""#)
        #expect(s.waitingReason == .interrupted)
        #expect(s.terminal == .elsewhere)
        #expect(s.interruption?.cause == .coreLost)
        #expect(s.interruption?.wasWorking == true)
        #expect(s.lastMessage == "done")
        #expect(s.lastEventAt != nil)
        let terminal = try session(#","waiting_reason":"terminal""#)
        #expect(terminal.waitingReason == .terminal)
    }

    @Test func unknownValuesNeverBreakDecoding() throws {
        let s = try session(#","waiting_reason":"from_the_future","terminal":"in_orbit","interruption":{"cause":"solar_flare","was_working":false,"at":"2026-03-04T10:05:00Z"}"#)
        #expect(s.waitingReason == .unknown)
        #expect(s.terminal == .unknown)
        #expect(s.interruption?.cause == .unknown)
    }

    @Test func aSessionWithoutTheNewFieldsIsWrittenWithoutThem() throws {
        let data = try CoreJSON.encoder.encode(try session())
        let object = try #require(JSONSerialization.jsonObject(with: data) as? [String: Any])
        for key in ["terminal", "interruption", "last_message", "last_event_at"] { #expect(object[key] == nil, "\(key)") }
    }

    @Test func aHostWhoseRunnerIsTooOldIsReadAndAnUnknownStateIsKept() throws {
        func host(_ status: String) throws -> AgentHost {
            try CoreJSON.decoder.decode(AgentHost.self, from: Data(#"{"name":"h","ssh_target":"u@h","status":"\#(status)"}"#.utf8))
        }
        #expect(try host("needs_update").status == .needsUpdate)
        #expect(HostStatus.needsUpdate.label == "Update Switchyard on this computer")
        #expect(try host("from_the_future").status == .unknown, "one new value does not hide the host")
        // Core sends the command for the owner to copy; connected hosts have none.
        let old = try CoreJSON.decoder.decode(AgentHost.self, from: Data(#"{"name":"h","ssh_target":"u@h","status":"needs_update","update_command":"yard host add h u@h"}"#.utf8))
        #expect(old.updateCommand == "yard host add h u@h")
        #expect(try host("connected").updateCommand == nil)
    }

    @Test func terminalWantedIsAnEvent() throws {
        let json = #"{"type":"terminal_wanted","data":{"session_id":"s9"}}"#
        #expect(try CoreJSON.decoder.decode(Event.self, from: Data(json.utf8)) == .terminalWanted(sessionId: "s9"))
    }

    @Test func pingReportsTheCapabilitiesOfCore() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        server.override = { method, _ in method == "system.ping" ? .success(["version": "0.1.2", "capabilities": ["direct_terminal", "future_thing"]]) : nil }
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start(); defer { Task { await client.stop() } }
        #expect(await client.states.first(where: { $0 == .connected }) != nil)
        let caps = try await client.capabilities()
        #expect(caps.contains(Capabilities.directTerminal))
        // an older Core answers with a version only
        server.override = { method, _ in method == "system.ping" ? .success(["version": "0.1.1"]) : nil }
        #expect(try await client.capabilities().isEmpty)
    }

    @Test func theRunMethodsSendWhatTheContractSays() async throws {
        let path = tempSocketPath()
        let server = FakeCoreServer(socketPath: path)
        let seen = Box<[(String, JSONValue)]>([])
        server.override = { method, params in
            seen.mutate { $0.append((method, params)) }
            switch method {
            case "terminals.register": return .success([:])
            case "runs.stop_all": return .success(["stopped": 3, "remaining": 1])
            case "sessions.continue": return .failure(RPCFailure(-32005, "not interrupted"))
            default: return nil
            }
        }
        try server.start(); defer { server.stop() }
        let client = CoreClient(socketPath: path, policy: fastPolicy)
        await client.start(); defer { Task { await client.stop() } }
        #expect(await client.states.first(where: { $0 == .connected }) != nil)
        try await client.registerTerminal(clientId: "c1", onScreen: "s2")
        let done = try await client.stopAllRuns(reason: .appQuit)
        #expect(done.stopped == 3 && done.remaining == 1)
        await #expect(throws: CoreError.self) { _ = try await client.continueSession("s1") }
        let calls = seen.value
        #expect(calls.first { $0.0 == "terminals.register" }?.1["client_id"]?.stringValue == "c1")
        #expect(calls.first { $0.0 == "terminals.register" }?.1["on_screen"]?.stringValue == "s2")
        #expect(calls.first { $0.0 == "runs.stop_all" }?.1["reason"]?.stringValue == "app_quit")
        #expect(calls.first { $0.0 == "sessions.continue" }?.1["id"]?.stringValue == "s1")
    }
}

final class Box<T>: @unchecked Sendable {
    private let lock = NSLock()
    private var stored: T
    init(_ value: T) { stored = value }
    var value: T { lock.withLock { stored } }
    func mutate(_ change: (inout T) -> Void) { lock.withLock { change(&stored) } }
}
