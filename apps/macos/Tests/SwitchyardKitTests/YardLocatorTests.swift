import Foundation
import Testing
@testable import SwitchyardKit

@Suite struct YardLocatorTests {
    private func makeExecutable(in dir: URL, named name: String) throws -> String {
        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
        let url = dir.appendingPathComponent(name)
        try "#!/bin/sh\n".write(to: url, atomically: true, encoding: .utf8)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: url.path)
        return url.path
    }
    private func tmp() -> URL { URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("yl-\(UUID().uuidString)") }

    @Test func prefersBundledHelperOverPath() throws {
        let root = tmp(); defer { try? FileManager.default.removeItem(at: root) }
        let helpers = root.appendingPathComponent("Helpers")
        let bundled = try makeExecutable(in: helpers, named: "yard")
        _ = try makeExecutable(in: root.appendingPathComponent("bin"), named: "yard")
        let found = YardLocator.locate(helpersDirectory: helpers.path, environment: ["PATH": root.appendingPathComponent("bin").path])
        #expect(found == bundled)
    }

    @Test func fallsBackToPathWhenHelpersMissing() throws {
        let root = tmp(); defer { try? FileManager.default.removeItem(at: root) }
        let onPath = try makeExecutable(in: root.appendingPathComponent("bin"), named: "yard")
        let found = YardLocator.locate(helpersDirectory: root.appendingPathComponent("NoSuchHelpers").path,
                                       environment: ["PATH": "/nonexistent:" + root.appendingPathComponent("bin").path])
        #expect(found == onPath)
    }

    @Test func explicitOverrideWinsAndMissingReturnsNil() throws {
        let root = tmp(); defer { try? FileManager.default.removeItem(at: root) }
        let fake = try makeExecutable(in: root, named: "fake-yard")
        #expect(YardLocator.locate(helpersDirectory: nil, environment: ["SWITCHYARD_YARD": fake, "PATH": ""]) == fake)
        #expect(YardLocator.locate(helpersDirectory: nil, environment: ["PATH": "/nonexistent"]) == nil)
    }
}
