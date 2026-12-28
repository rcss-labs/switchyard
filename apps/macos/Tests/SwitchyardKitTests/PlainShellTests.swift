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

    /// An app that was itself opened from an agent's terminal must not hand that agent's identity on.
    @Test func theVariablesOfAnAgentAreLeftOut() {
        let inherited = ["SWITCHYARD_SESSION_ID": "x", "SWITCHYARD_CLIENT_ID": "y", "SWITCHYARD_SOCKET": "/tmp/core.sock", "PATH": "/bin",
                         "AWS_CONFIG_FILE": "/private/aws-config", "MY_TOKEN": "secret"]
        #expect(PlainShell.environment(inherited: inherited) == ["SWITCHYARD_SOCKET": "/tmp/core.sock", "PATH": "/bin"])
    }

    @Test func theOwnersOwnVariablesStay() {
        let inherited = ["PATH": "/bin", "MY_TOKEN": "mine", "SWITCHYARD_CLIENT_ID": "y"]
        #expect(PlainShell.environment(inherited: inherited) == ["PATH": "/bin", "MY_TOKEN": "mine"])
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
