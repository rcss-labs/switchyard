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

/// Hosts a terminal in an offscreen window the way the app does and checks that it is live,
/// coloured and sized to its area.
@MainActor @Suite(.serialized) struct TerminalTests {
    @Test func attachedTerminalShowsOutputIsCarbonBlackAndFillsItsArea() async throws {
        setenv("SWITCHYARD_YARD", fakeYard, 1)
        let terminal = AgentTerminal(agentId: "s1")
        defer { terminal.terminate() }
        let size = NSSize(width: 900, height: 500)
        let host = NSHostingView(rootView: TerminalHost(terminal: terminal, focus: false).frame(width: size.width, height: size.height))
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        host.layoutSubtreeIfNeeded()

        var text = ""
        for _ in 0..<100 {
            try await Task.sleep(for: .milliseconds(50))
            terminal.view.selectAll()
            text = terminal.view.getSelection() ?? ""
            if text.contains("Switchyard fake agent") { break }
        }
        #expect(text.contains("Switchyard fake agent"), "terminal buffer was: \(text.prefix(200))")
        #expect(terminal.failure == nil)

        let bg = try #require(terminal.view.nativeBackgroundColor.usingColorSpace(.sRGB))
        #expect(abs(bg.redComponent - 0x11 / 255.0) < 0.01 && abs(bg.greenComponent - 0x11 / 255.0) < 0.01)

        let container = try #require(terminal.view.superview)
        #expect(container.bounds.size == size)
        #expect(terminal.view.frame == container.bounds, "terminal frame \(terminal.view.frame) vs area \(container.bounds)")
        #expect(terminal.view.layer?.backgroundColor != nil)
    }

    @Test func terminalPaneFillsTheSpaceBelowTheRowsAboveIt() async throws {
        setenv("SWITCHYARD_YARD", fakeYard, 1)
        let terminal = AgentTerminal(agentId: "s2")
        defer { terminal.terminate() }
        let session = Session(id: "s2", name: "x", tmuxTarget: "t")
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

    @Test func rendersCarbonBlackPixels() async throws {
        setenv("SWITCHYARD_YARD", fakeYard, 1)
        let terminal = AgentTerminal(agentId: "s3")
        defer { terminal.terminate() }
        let host = NSHostingView(rootView: TerminalHost(terminal: terminal, focus: false).frame(width: 600, height: 300))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 600, height: 300), styleMask: [.titled], backing: .buffered, defer: false)
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(800))
        let view = terminal.view
        let rep = try #require(view.bitmapImageRepForCachingDisplay(in: view.bounds))
        view.cacheDisplay(in: view.bounds, to: rep)
        // Bottom-right corner is empty terminal background.
        let px = try #require(rep.colorAt(x: rep.pixelsWide - 5, y: rep.pixelsHigh - 5)?.usingColorSpace(.sRGB))
        #expect(px.redComponent < 0.2, "corner pixel is \(px)")
    }
}

/// Core creates an agent in `preparing` and only then starts its tmux session. A terminal opened in
/// that window exits at once; it has to attach by itself when the agent is ready.
@MainActor @Suite(.serialized) struct TerminalReattachTests {
    @Test func aTerminalThatExitedWhileTheAgentWasPreparingAttachesWhenAskedAgain() async throws {
        let failing = NSTemporaryDirectory() + "sy-failing-yard-\(getpid())"
        try "#!/bin/sh\nexit 1\n".write(toFile: failing, atomically: true, encoding: .utf8)
        chmod(failing, 0o755)
        defer { try? FileManager.default.removeItem(atPath: failing) }
        setenv("SWITCHYARD_YARD", failing, 1)
        let terminal = AgentTerminal(agentId: "s1")
        defer { terminal.terminate() }
        for _ in 0..<100 where !terminal.exited { try await Task.sleep(for: .milliseconds(50)) }
        #expect(terminal.exited && terminal.exitCode == 1)

        setenv("SWITCHYARD_YARD", fakeYard, 1)
        terminal.relaunchIfDetached()
        var text = ""
        for _ in 0..<100 {
            try await Task.sleep(for: .milliseconds(50))
            terminal.view.selectAll()
            text = terminal.view.getSelection() ?? ""
            if text.contains("Switchyard fake agent") { break }
        }
        #expect(text.contains("Switchyard fake agent"))
        #expect(!terminal.exited)
    }

    @Test func aRunningTerminalIsLeftAlone() async throws {
        setenv("SWITCHYARD_YARD", fakeYard, 1)
        let terminal = AgentTerminal(agentId: "s1")
        defer { terminal.terminate() }
        try await Task.sleep(for: .milliseconds(300))
        terminal.relaunchIfDetached()
        #expect(!terminal.exited)
    }
}
