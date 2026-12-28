import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct PlainShellTests {
    @Test func accountShellWinsOverEnvironment() {
        #expect(PlainShell.path(account: "/bin/bash", environment: ["SHELL": "/bin/fish"]) == "/bin/bash")
    }

    @Test func environmentShellUsedWhenAccountHasNone() {
        #expect(PlainShell.path(account: nil, environment: ["SHELL": "/bin/fish"]) == "/bin/fish")
    }

    @Test func zshWhenNeitherNamesAShell() {
        #expect(PlainShell.path(account: nil, environment: [:]) == "/bin/zsh")
    }

    @Test func emptyValuesAreSkipped() {
        #expect(PlainShell.path(account: "", environment: ["SHELL": ""]) == "/bin/zsh")
        #expect(PlainShell.path(account: "", environment: ["SHELL": "/bin/fish"]) == "/bin/fish")
    }

    @Test func noArgumentsWithoutAgentVariables() {
        let inherited = ["PATH": "/usr/bin:/bin", "HOME": "/Users/someone"]
        #expect(PlainShell.arguments(shell: "/bin/zsh", inherited: inherited) == ["/bin/zsh", "-l"])
    }

    @Test func removesSwitchyardVariablesExceptSocketInSortedOrder() {
        let inherited = [
            "SWITCHYARD_SESSION_ID": "x",
            "SWITCHYARD_AGENT": "y",
            "SWITCHYARD_SOCKET": "/tmp/core.sock",
            "PATH": "/usr/bin:/bin",
        ]
        #expect(PlainShell.arguments(shell: "/bin/zsh", inherited: inherited)
            == ["/usr/bin/env", "-u", "SWITCHYARD_AGENT", "-u", "SWITCHYARD_SESSION_ID", "/bin/zsh", "-l"])
    }

    @Test func runsShellWithoutAgentVariable() throws {
        let inherited = ["PATH": "/usr/bin:/bin", "SWITCHYARD_SESSION_ID": "x"]
        var arguments = PlainShell.arguments(shell: "/bin/sh", inherited: inherited)
        #expect(arguments.last == "-l")
        arguments[arguments.count - 1] = "-c"
        arguments.append("echo [$SWITCHYARD_SESSION_ID]")

        let process = Process()
        process.executableURL = URL(fileURLWithPath: arguments[0])
        process.arguments = Array(arguments.dropFirst())
        process.environment = inherited
        let output = Pipe()
        process.standardOutput = output
        try process.run()
        process.waitUntilExit()

        let text = String(decoding: output.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self)
        #expect(text.trimmingCharacters(in: .whitespacesAndNewlines) == "[]")
    }

    @Test func existingFolderIsReturned() throws {
        let folder = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("ps-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: folder) }
        #expect(PlainShell.existingFolder(folder.path) == folder.path)
    }

    @Test func missingFolderIsNil() {
        let missing = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("ps-missing-\(UUID().uuidString)")
        #expect(PlainShell.existingFolder(missing.path) == nil)
    }

    @Test func fileIsNotAFolder() throws {
        let file = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("ps-file-\(UUID().uuidString)")
        try "x".write(to: file, atomically: true, encoding: .utf8)
        defer { try? FileManager.default.removeItem(at: file) }
        #expect(PlainShell.existingFolder(file.path) == nil)
    }

    @Test func leadingTildeIsExpanded() {
        let home = FileManager.default.homeDirectoryForCurrentUser.path
        #expect(PlainShell.existingFolder("~") == home)
    }
}
