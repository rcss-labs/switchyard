import Foundation
import Testing
import SwitchyardKit
@testable import Switchyard

/// The owner's own terminals (docs/superpowers/specs/2026-12-28-terminals-and-places-design.md, section 2).
@MainActor @Suite(.serialized) struct PlainTerminalTests {
    private func registry() -> PlainTerminalRegistry {
        let registry = PlainTerminalRegistry(store: nil)
        registry.shell = { "/bin/sh" }
        return registry
    }

    private func wait(_ what: () -> Bool) async throws -> Bool {
        for _ in 0..<100 { if what() { return true }; try await Task.sleep(for: .milliseconds(50)) }
        return what()
    }

    @Test func aShellRunsInItsFolderAndSaysWhenSomethingWouldBeLost() async throws {
        let folder = FileManager.default.temporaryDirectory.appendingPathComponent("plain-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        let registry = registry()
        var live = 0
        registry.onLiveChange = { live = $0 }
        let id = registry.list.add(folder: folder.path).id
        // Listed, but nothing runs before it is opened.
        #expect(registry.existing(id) == nil && live == 0)

        registry.open(id)
        let terminal = try #require(registry.existing(id))
        #expect(live == 1)
        registry.open(id)
        #expect(registry.existing(id) === terminal)
        try await Task.sleep(for: .milliseconds(300))
        terminal.send("touch here; sleep 60\r")
        #expect(try await wait { FileManager.default.fileExists(atPath: folder.appendingPathComponent("here").path) })
        #expect(try await wait { registry.mayLoseWork(id) })

        let leader = try #require(terminal.processId)
        registry.close(id)
        #expect(registry.list.all.isEmpty && live == 0)
        #expect(try await wait { TerminalProcesses.members(of: leader).isEmpty })
    }

    @Test func aShellThatEndedStaysListedAndStartsAgain() async throws {
        let registry = registry()
        let id = registry.list.add(folder: NSTemporaryDirectory()).id
        registry.open(id)
        let first = try #require(registry.existing(id))
        try await Task.sleep(for: .milliseconds(300))
        #expect(!registry.mayLoseWork(id))
        // It runs as root, so it is not among the owner's own processes.
        first.send("top\r")
        #expect(try await wait { registry.mayLoseWork(id) })
        first.send("q")
        #expect(try await wait { !registry.mayLoseWork(id) })
        first.send("exit\r")
        #expect(try await wait { first.exited })
        #expect(registry.list.terminal(id) != nil)
        #expect(!registry.mayLoseWork(id))
        registry.startAgain(id)
        let second = try #require(registry.existing(id))
        #expect(second !== first && !second.exited)
        await registry.endAll()
    }

    @Test func aMissingFolderStartsNothing() {
        let registry = registry()
        let id = registry.list.add(folder: "/nowhere/\(UUID().uuidString)").id
        registry.open(id)
        #expect(registry.existing(id) == nil)
    }

    @Test func anAgentsVariablesDoNotReachTheShell() {
        let program = TerminalProgram.shell("/bin/zsh", folder: "/", environment: ["SWITCHYARD_SESSION_ID": "s1", "PATH": "/bin"])
        #expect(program.arguments == ["/bin/zsh", "-l"])
        #expect(program.environment["SWITCHYARD_SESSION_ID"] == nil)
        #expect(program.environment["PATH"] == "/bin")
    }
}
