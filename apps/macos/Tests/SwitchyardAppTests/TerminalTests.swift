import AppKit
import SwiftUI
import Testing
import SwitchyardKit
@testable import Switchyard

private let fakeYard: String = {
    // .../apps/macos/Tests/SwitchyardAppTests/TerminalTests.swift -> .../apps/macos/fake/yard
    URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()
        .appendingPathComponent("fake/yard").path
}()

/// Hosts a terminal in an offscreen window the way the app does and checks that it is live and
/// sized to its area.
@MainActor @Suite(.serialized) struct TerminalTests {
    @Test func aTerminalShowsOutputAndFillsItsArea() async throws {
        let terminal = AgentTerminal(agentId: "s1", program: { .run(session: "s1", yard: fakeYard, clientId: "c") })
        defer { terminal.terminate() }
        let size = NSSize(width: 900, height: 500)
        let host = NSHostingView(rootView: TerminalHost(terminal: terminal, focus: false).frame(width: size.width, height: size.height))
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        host.layoutSubtreeIfNeeded()

        var text = ""
        for _ in 0..<100 {
            try await Task.sleep(for: .milliseconds(50))
            text = terminal.view.screenText
            if text.contains("Switchyard fake agent") { break }
        }
        #expect(text.contains("Switchyard fake agent"), "terminal buffer was: \(text.prefix(200))")
        #expect(terminal.failure == nil)

        let container = try #require(terminal.view.superview)
        #expect(container.bounds.size == size)
        #expect(terminal.view.frame == container.bounds, "terminal frame \(terminal.view.frame) vs area \(container.bounds)")
    }

    @Test func terminalPaneFillsTheSpaceBelowTheRowsAboveIt() async throws {
        let terminal = AgentTerminal(agentId: "s2", program: { .run(session: "s2", yard: fakeYard, clientId: "c") })
        defer { terminal.terminate() }
        let session = Session(id: "s2", name: "x",)
        let size = NSSize(width: 900, height: 500)
        let root = VStack(spacing: 0) {
            Color.gray.frame(height: 100)
            TerminalPane(terminal: terminal, session: session).frame(maxWidth: .infinity, maxHeight: .infinity)
        }.frame(width: size.width, height: size.height)
        let host = NSHostingView(rootView: root)
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(300))
        host.layoutSubtreeIfNeeded()

        let frame = terminal.view.convert(terminal.view.bounds, to: host)
        #expect(abs(frame.width - 900) < 1, "terminal width \(frame.width)")
        #expect(abs(frame.height - 400) < 1, "terminal height \(frame.height), expected 400")
    }
}

/// Direct terminals (docs/direct-terminal.md): the app starts `yard run` for a launch Core offers,
/// whether or not the terminal is on screen, and the window may be closed.
@MainActor @Suite(.serialized) struct DirectTerminalTests {
    @Test func aNeverShownTerminalRunsAndItsOutputIsReadWithoutDrawing() async throws {
        let log = NSTemporaryDirectory() + "sy-run-log-\(getpid())"
        defer { try? FileManager.default.removeItem(atPath: log) }
        var program = TerminalProgram.run(session: "s1", yard: fakeYard, clientId: "client-1")
        program.environment["SWITCHYARD_FAKE_YARD_LOG"] = log
        let terminal = AgentTerminal(agentId: "s1", program: { program })
        defer { terminal.terminate() }
        // Never put in a window.
        #expect(terminal.view.window == nil)
        var text = ""
        for _ in 0..<100 {
            try await Task.sleep(for: .milliseconds(50))
            text = terminal.view.screenText
            if text.contains("Switchyard fake agent") { break }
        }
        #expect(text.contains("Switchyard fake agent"), "buffer was: \(text.prefix(200))")
        #expect(!terminal.view.isDrawing, "a terminal that is not shown costs no drawing")
        #expect(!terminal.exited)
        let record = try String(contentsOfFile: log, encoding: .utf8)
        #expect(record.hasPrefix("run s1 ") && record.contains("client client-1"))
    }

    @Test func bringingItHereAsksYardToTakeOver() async throws {
        let log = NSTemporaryDirectory() + "sy-run-log2-\(getpid())"
        defer { try? FileManager.default.removeItem(atPath: log) }
        var program = TerminalProgram.run(session: "s2", yard: fakeYard, clientId: "c", takeOver: true)
        #expect(program.arguments == [fakeYard, "run", "--take-over", "s2"])
        program.environment["SWITCHYARD_FAKE_YARD_LOG"] = log
        let terminal = AgentTerminal(agentId: "s2", program: { program })
        defer { terminal.terminate() }
        for _ in 0..<100 where !FileManager.default.fileExists(atPath: log) { try await Task.sleep(for: .milliseconds(50)) }
        #expect(try String(contentsOfFile: log, encoding: .utf8).hasPrefix("run --take-over s2 "))
    }

    @Test func aDirectTerminalThatEndedIsNotStartedAgainByItselfAndTellsTheApp() async throws {
        let failing = NSTemporaryDirectory() + "sy-failing-run-\(getpid())"
        try "#!/bin/sh\nexit 3\n".write(toFile: failing, atomically: true, encoding: .utf8)
        chmod(failing, 0o755)
        defer { try? FileManager.default.removeItem(atPath: failing) }
        let terminal = AgentTerminal(agentId: "s3", program: { .run(session: "s3", yard: failing, clientId: "c") })
        defer { terminal.terminate() }
        var ended = 0
        terminal.onEnded = { ended += 1 }
        for _ in 0..<100 where !terminal.exited { try await Task.sleep(for: .milliseconds(50)) }
        try await Task.sleep(for: .milliseconds(2500))
        #expect(terminal.exited && terminal.exitCode == 3)
        #expect(ended == 1, "no quick retry")
    }

    @Test func theRegistryStartsOneTerminalPerOfferAndCountsTheLiveOnes() async throws {
        let registry = TerminalRegistry()
        registry.clientId = "c"
        registry.locateYard = { fakeYard }
        var counts: [Int] = []
        registry.onLiveChange = { counts.append($0) }
        registry.start("a")
        registry.start("a")
        #expect(registry.liveCount == 1, "a running terminal is left alone")
        await registry.endAll(limit: .seconds(2))
        #expect(registry.liveCount == 0)
        #expect(counts == [1, 0])
    }
}

@MainActor struct RunEnvironmentTests {
    /// The Dock starts an app without a language. The agent's CLI then takes the terminal for one without UTF-8
    /// and shows an underscore for every line, arrow and accent.
    @Test func runningSaysThatTheTerminalShowsUTF8() {
        func env(_ environment: [String: String]) -> [String: String] { TerminalProgram.run(session: "s1", yard: "yard", clientId: "c", environment: environment).environment }
        #expect(env([:])["LANG"] == "en_US.UTF-8")
        #expect(env(["LANG": "de_DE.UTF-8"])["LANG"] == "de_DE.UTF-8")
        let own = env(["LC_ALL": "fr_FR.UTF-8"])
        #expect(own["LANG"] == nil && own["LC_ALL"] == "fr_FR.UTF-8")
        #expect(env([:])["SWITCHYARD_CLIENT_ID"] == "c")
    }
}
