import AppKit
import os
import SwiftUI
import Testing
import SwitchyardKit
@testable import Switchyard

/// The terminal does what Terminal.app or Ghostty do by default for the same program.
@MainActor @Suite(.serialized) struct TerminalBehaviourTests {
    let dir: String
    init() throws {
        dir = NSTemporaryDirectory() + "sy-terminal-\(UUID().uuidString)"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        // Never the owner's clipboard or browser.
        GhosttyRuntime.shared.pasteboard = NSPasteboard(name: .init("switchyard-tests-\(getpid())"))
        GhosttyRuntime.shared.pasteboard.clearContents()
        GhosttyRuntime.shared.openLink = { _ in Issue.record("a link was opened") }
    }

    private func terminal(_ script: String) throws -> AgentTerminal {
        let path = dir + "/yard"
        try "#!/bin/sh\n\(script)\n".write(toFile: path, atomically: true, encoding: .utf8)
        chmod(path, 0o755)
        let dir = dir
        return AgentTerminal(agentId: "s1") { TerminalProgram(arguments: [path], environment: ["PATH": "/usr/bin:/bin", "TERM": "xterm-256color", "MARK": "a 'quoted' $HOME"], folder: dir) }
    }

    private func shows(_ text: String, _ terminal: AgentTerminal) async throws -> Bool {
        for _ in 0..<100 {
            if terminal.view.screenText.contains(text) { return true }
            try await Task.sleep(for: .milliseconds(50))
        }
        return false
    }

    private func window(_ view: NSView) -> NSWindow {
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = view
        return window
    }

    @Test func aProgramCannotReadTheClipboard() async throws {
        GhosttyRuntime.shared.pasteboard.setString("owner's secret", forType: .string)
        let terminal = try terminal("""
        stty raw -echo min 0 time 10
        printf '\\033]52;c;?\\007'
        answer=$(dd bs=1 count=60 2>/dev/null | od -An -c | tr -d ' \\n')
        stty sane; echo "answer=[$answer]"; sleep 30
        """)
        defer { terminal.terminate() }
        #expect(try await shows("answer=[", terminal))
        #expect(!terminal.view.screenText.contains("b3duZXI"), "\(terminal.view.screenText)")
        #expect(GhosttyRuntime.shared.pasteboard.string(forType: .string) == "owner's secret")
    }

    @Test func printedLinksAndNotificationsOpenNothingByThemselves() async throws {
        let terminal = try terminal("""
        printf '\\033]8;;file:///etc/hosts\\007hidden link\\033]8;;\\007 https://example.invalid\\n'
        printf '\\033]9;notify\\007\\033]777;notify;a;b\\007'
        echo finished; sleep 30
        """)
        defer { terminal.terminate() }
        #expect(try await shows("finished", terminal))
        try await Task.sleep(for: .milliseconds(300))
    }

    /// Keys and pastes are remembered, so that nothing is typed after a limit reset over the owner's words.
    @Test func whatGoesIntoThePromptLineIsRemembered() async throws {
        let terminal = try terminal("echo ready; sleep 30")
        defer { terminal.terminate() }
        #expect(try await shows("ready", terminal))
        let window = window(terminal.view)
        defer { window.contentView = nil }
        #expect(terminal.inputAt == nil)
        // The app's own keys of an answer leave no words behind.
        terminal.press(.enter)
        #expect(terminal.inputAt == nil)
        func since(_ input: () -> Void) async throws -> Bool {
            let before = Date()
            try await Task.sleep(for: .milliseconds(5))
            input()
            return terminal.inputAt.map { $0 > before } ?? false
        }
        let key = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: 1, windowNumber: window.windowNumber,
                                                context: nil, characters: "a", charactersIgnoringModifiers: "a", isARepeat: false, keyCode: 0))
        #expect(try await since { terminal.view.keyDown(with: key) })
        GhosttyRuntime.shared.pasteboard.setString("words", forType: .string)
        #expect(try await since { terminal.view.paste(nil) })
        #expect(try await since { terminal.view.insertText("é", replacementRange: NSRange(location: NSNotFound, length: 0)) })
        #expect(try await since { terminal.paste("from the app") })
    }

    /// Only a Return leaves the prompt line empty.
    @Test func onlyAReturnLeavesThePromptLineEmpty() async throws {
        let before = Date()
        let terminal = try terminal("echo ready; sleep 30")
        defer { terminal.terminate() }
        #expect(try await shows("ready", terminal))
        let window = window(terminal.view)
        defer { window.contentView = nil }
        #expect(terminal.lineClear)
        #expect(terminal.startedAt.map { $0 >= before && $0 <= Date() } == true)
        func key(_ characters: String, _ code: UInt16, _ flags: NSEvent.ModifierFlags = []) throws {
            terminal.view.keyDown(with: try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 1, windowNumber: window.windowNumber,
                                                                     context: nil, characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code)))
        }
        try key("a", 0)
        #expect(!terminal.lineClear)
        try key("\r", 36)
        #expect(terminal.lineClear)
        // A new line, not the end of the message.
        try key("\r", 36, .shift)
        #expect(!terminal.lineClear)
        try key("\u{3}", 76, .numericPad)
        #expect(terminal.lineClear)
        GhosttyRuntime.shared.pasteboard.setString("words", forType: .string)
        terminal.view.paste(nil)
        #expect(!terminal.lineClear)
        // A dialog's Return leaves the line as it is.
        terminal.press(.enter)
        #expect(!terminal.lineClear)
        terminal.press(.enter, intoDialog: false)
        #expect(terminal.lineClear)
        terminal.paste("from the app")
        #expect(!terminal.lineClear)
        terminal.press(.enter, intoDialog: false)
        #expect(terminal.lineClear)
        terminal.press(.y, intoDialog: false)
        #expect(!terminal.lineClear)
        // A backslash and Return is a new line.
        try key("\\", 42)
        try key("\r", 36)
        #expect(!terminal.lineClear)
        try key("\r", 36)
        #expect(terminal.lineClear)
        GhosttyRuntime.shared.pasteboard.setString("a path\\", forType: .string)
        terminal.view.paste(nil)
        try key("\r", 36)
        #expect(!terminal.lineClear)
    }

    @Test func aClickedLinkOpensWhateverItsScheme() {
        for link in ["https://example.com/a", "mailto:a@example.com", "file:///etc/hosts", "ssh://host", "x-apple.systempreferences:x"] {
            #expect(GhosttyRuntime.linkURL(link)?.absoluteString == link)
        }
        #expect(GhosttyRuntime.linkURL("/etc/hosts") == URL(fileURLWithPath: "/etc/hosts"))
        #expect(GhosttyRuntime.linkURL("~/notes.txt") == URL(fileURLWithPath: NSHomeDirectory() + "/notes.txt"))
        #expect(GhosttyRuntime.linkURL("") == nil)
    }

    /// Ghostty answers a question about its image protocol when it keeps images.
    @Test func aProgramMayShowImages() async throws {
        let terminal = try terminal("""
        stty raw -echo min 0 time 15
        printf '\\033_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\\033\\\\'
        answer=$(dd bs=1 count=12 2>/dev/null | tr -cd 'A-Za-z0-9=;')
        stty sane; echo "answer=[$answer]"; sleep 30
        """)
        defer { terminal.terminate() }
        #expect(try await shows("answer=[", terminal))
        #expect(terminal.view.screenText.contains("answer=[Gi=31;OK]"), "\(terminal.view.screenText)")
    }

    /// The program ends with its newest copy on the clipboard, however many it made, and not each one is written.
    @Test func ofManyCopiesTheNewestStays() async throws {
        let before = GhosttyRuntime.shared.pasteboard.changeCount
        let terminal = try terminal("""
        i=0; while [ $i -lt 2000 ]; do printf '\\033]52;c;b2xk\\007'; i=$((i+1)); done
        printf '\\033]52;c;bmV3ZXN0\\007'; echo finished; sleep 30
        """)
        defer { terminal.terminate() }
        #expect(try await shows("finished", terminal))
        for _ in 0..<100 where GhosttyRuntime.shared.pasteboard.string(forType: .string) != "newest" {
            try await Task.sleep(for: .milliseconds(20))
        }
        #expect(GhosttyRuntime.shared.pasteboard.string(forType: .string) == "newest")
        #expect(GhosttyRuntime.shared.pasteboard.changeCount - before < 1500)
    }

    @Test func selectingCopiesAndPastingReachesTheProgram() async throws {
        let terminal = try terminal("echo copy-me; read line; echo \"got <$line>\"; sleep 30")
        defer { terminal.terminate() }
        #expect(try await shows("copy-me", terminal))
        terminal.view.selectAll(nil)
        terminal.view.copy(nil)
        #expect(GhosttyRuntime.shared.pasteboard.string(forType: .string)?.contains("copy-me") == true)

        GhosttyRuntime.shared.pasteboard.clearContents()
        GhosttyRuntime.shared.pasteboard.setString("pasted text", forType: .string)
        terminal.view.paste(nil)
        terminal.view.keyDown(with: key("\r", code: 36))
        #expect(try await shows("got <", terminal))
        #expect(terminal.view.screenText.contains("pasted text"))
    }

    private func key(_ characters: String, code: UInt16, _ flags: NSEvent.ModifierFlags = [], held: Bool = false) -> NSEvent {
        NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: 0,
                         context: nil, characters: characters, charactersIgnoringModifiers: characters, isARepeat: held, keyCode: code)!
    }

    /// Typed keys, an input method's text and Shift-Return arrive as Terminal.app would send them.
    @Test func keysReachTheProgram() async throws {
        let terminal = try terminal("""
        stty raw -echo; echo ready
        bytes=$(dd bs=1 count=6 2>/dev/null | od -An -tx1 | tr -d ' \\n')
        stty sane; echo "bytes=[$bytes]"; sleep 30
        """)
        defer { terminal.terminate() }
        let window = window(terminal.view)
        window.makeFirstResponder(terminal.view)
        #expect(try await shows("ready", terminal))
        terminal.view.keyDown(with: key("a", code: 0))
        terminal.view.keyDown(with: key("\u{3}", code: 8, .control))
        terminal.view.setMarkedText("´", selectedRange: NSRange(location: 1, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(terminal.view.hasMarkedText())
        terminal.view.insertText("é", replacementRange: NSRange(location: NSNotFound, length: 0))
        #expect(!terminal.view.hasMarkedText())
        terminal.view.keyDown(with: key("\r", code: 36, .shift))
        #expect(try await shows("bytes=[", terminal))
        #expect(terminal.view.screenText.contains("6103c3a91b0d"), "\(terminal.view.screenText)")
    }

    @Test func theProgramGetsExactlyItsEnvironmentAndFolder() async throws {
        let terminal = try terminal("env | sort > env.txt; pwd > pwd.txt; echo written; sleep 30")
        defer { terminal.terminate() }
        #expect(try await shows("written", terminal))
        let names = try String(contentsOfFile: dir + "/env.txt", encoding: .utf8).split(separator: "\n").map { $0.prefix { $0 != "=" } }
        // PWD, SHLVL and _ are the shell's own.
        #expect(Set(names).subtracting(["PWD", "SHLVL", "_"]) == ["PATH", "TERM", "MARK"])
        let text = try String(contentsOfFile: dir + "/env.txt", encoding: .utf8)
        #expect(text.contains("MARK=a 'quoted' $HOME\n"))
        let folder = try String(contentsOfFile: dir + "/pwd.txt", encoding: .utf8).trimmingCharacters(in: .newlines)
        #expect(URL(fileURLWithPath: folder).resolvingSymlinksInPath() == URL(fileURLWithPath: dir).resolvingSymlinksInPath())
    }

    @Test func endingLetsTheProgramFinishItsWork() async throws {
        let terminal = try terminal("trap 'sleep 0.3; echo saved > saved.txt; exit 0' HUP; echo ready; while :; do sleep 0.1; done")
        #expect(try await shows("ready", terminal))
        let id = try #require(terminal.processId)
        #expect(kill(id, 0) == 0)
        await terminal.end()
        #expect(FileManager.default.fileExists(atPath: dir + "/saved.txt"))
        #expect(TerminalProcesses.members(of: id).isEmpty)
        #expect(terminal.processId == nil)
    }

    /// `yard run` may need up to 8 seconds to stop its agent.
    @Test func endingWaitsAsLongAsStoppingAnAgentMayTake() async throws {
        let terminal = try terminal("trap 'sleep 7; echo saved > saved.txt; exit 0' HUP; echo ready; while :; do sleep 0.1; done")
        #expect(try await shows("ready", terminal))
        await terminal.end()
        #expect(FileManager.default.fileExists(atPath: dir + "/saved.txt"))
    }

    @Test func aProgramThatIgnoresTheSignalIsEndedWithItsChildren() async throws {
        let terminal = try terminal("trap '' HUP TERM; sleep 60 & echo ready; while :; do sleep 0.1; done")
        #expect(try await shows("ready", terminal))
        let id = try #require(terminal.processId)
        #expect(TerminalProcesses.members(of: id).count >= 2)
        let begin = ContinuousClock.now
        await terminal.end(limit: .milliseconds(500))
        #expect(ContinuousClock.now - begin < .seconds(3))
        #expect(TerminalProcesses.members(of: id).isEmpty)
    }

    /// Far more than a pty holds: a terminal that stopped reading would stop the program.
    @Test func aHiddenTerminalKeepsReading() async throws {
        let terminal = try terminal("i=0; while [ $i -lt 40 ]; do head -c 100000 /dev/zero | tr '\\0' x; i=$((i+1)); done; echo; echo all-written; exit 0")
        for _ in 0..<200 where !terminal.exited { try await Task.sleep(for: .milliseconds(50)) }
        #expect(terminal.exited && terminal.exitCode == 0)
        #expect(!terminal.view.isDrawing)
        #expect(terminal.view.screenText.contains("all-written"))
        await terminal.end()
    }

    /// Ghostty reads the command on a thread of its own, often after the start has returned. With every
    /// processor busy that thread comes late, and must still find the command as it was given.
    /// Freeing a terminal waits for its threads, on the main thread, which also empties their messages.
    private func givesUpAfter(_ seconds: Double, _ work: () async throws -> Void) async rethrows {
        let done = OSAllocatedUnfairLock(initialState: false)
        DispatchQueue.global().asyncAfter(deadline: .now() + seconds) {
            if !done.withLock({ $0 }) { fatalError("the app hangs while a terminal closes") }
        }
        defer { done.withLock { $0 = true } }
        try await work()
    }

    /// Each makes Ghostty's threads send messages: a bell, a title, a folder, a pointer, colours, questions.
    @Test(arguments: ["\\a", "\\033]2;title\\007", "\\033]7;file:///tmp\\007", "\\033]22;pointer\\007", "\\033]11;#101010\\007",
                      "\\033[c", "\\033[6n", "\\033[18t", "\\033]52;c;YQ==\\007"])
    func aTerminalClosesWhileItsProgramFloodsIt(_ output: String) async throws {
        let flood = "text=$(printf '\(output)%.0s' $(seq 200)); while :; do printf %s \"$text\"; done"
        try await givesUpAfter(60) {
            // Removed.
            let one = try terminal(flood)
            try await Task.sleep(for: .milliseconds(400))
            await one.end(limit: .milliseconds(300))
            // Quit, with several open.
            let path = dir + "/yard"
            let registry = TerminalRegistry()
            registry.locateYard = { path }
            for number in 0..<4 { registry.start("s\(number)") }
            try await Task.sleep(for: .milliseconds(400))
            await registry.endAll()
            // Restarted, after a program that left much to read behind.
            let restarted = try terminal("text=$(printf '\(output)%.0s' $(seq 5000)); for i in 1 2 3 4 5 6; do printf %s \"$text\"; done")
            for _ in 0..<5 {
                for _ in 0..<200 where !restarted.exited { try await Task.sleep(for: .milliseconds(10)) }
                restarted.launch()
            }
            await restarted.end(limit: .milliseconds(300))
        }
    }

    /// What an ended terminal still had to say is not taken for a report of the next one.
    @Test func aNewTerminalHearsNothingOfTheLastOne() async throws {
        let path = dir + "/yard"
        for _ in 0..<20 {
            let old = try terminal("sleep 30")
            try await Task.sleep(for: .milliseconds(100))
            await old.end()
            try "#!/bin/sh\nsleep 30\n".write(toFile: path, atomically: true, encoding: .utf8)
            let new = try terminal("sleep 30")
            try await Task.sleep(for: .milliseconds(50))
            #expect(!new.exited)
            await new.end()
        }
    }

    /// Ghostty's tmux mode would type commands, with Enter, into the program.
    @Test func printedTextNeverTypesIntoTheProgram() async throws {
        let terminal = try terminal("""
        stty raw -echo min 0 time 15
        printf '\\033P1000p%%begin 1 1 0\\n%%end 1 1 0\\n%%session-changed $1 x\\n'
        typed=$(dd bs=1 count=200 2>/dev/null | od -An -c | tr -d ' \\n')
        printf '\\033\\\\'
        stty sane; echo; echo "typed=[$typed]"; sleep 30
        """)
        defer { terminal.terminate() }
        #expect(try await shows("typed=[", terminal))
        #expect(terminal.view.screenText.contains("typed=[]"), "\(terminal.view.screenText)")
    }

    /// A window that has the keyboard, which a test's own window never gets.
    private final class ActiveWindow: NSWindow {
        var active = true
        override var isKeyWindow: Bool { active }
    }

    private func clipboard(after wait: String, focused: Bool = true, active: Bool = true, press: Bool = true) async throws -> String? {
        GhosttyRuntime.shared.pasteboard.clearContents()
        GhosttyRuntime.shared.pasteboard.setString("owner's text", forType: .string)
        let terminal = try terminal("""
        stty raw -echo min 0 time 20; echo ready
        dd bs=1 count=1 of=/dev/null 2>/dev/null
        \(wait)
        printf '\\033]52;c;ZnJvbSBhZ2VudA==\\007sent'; sleep 30
        """)
        defer { terminal.terminate() }
        let window = ActiveWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.active = active
        window.contentView = terminal.view
        window.makeFirstResponder(focused ? terminal.view : nil)
        #expect(try await shows("ready", terminal))
        if press { terminal.view.keyDown(with: key("c", code: 8)) }
        #expect(try await shows("sent", terminal))
        try await Task.sleep(for: .milliseconds(200))
        return GhosttyRuntime.shared.pasteboard.string(forType: .string)
    }

    /// As in Terminal.app and Ghostty, also while nobody touches the terminal; on another computer this is the
    /// agent's only way to this clipboard.
    @Test func aProgramMayAlwaysPutTextOnTheClipboard() async throws {
        GhosttyRuntime.shared.pasteboard.setString("owner's text", forType: .string)
        let terminal = try terminal("printf '\\033]52;c;ZnJvbSBhZ2VudA==\\007sent'; sleep 30")
        defer { terminal.terminate() }
        #expect(try await shows("sent", terminal))
        for _ in 0..<40 where GhosttyRuntime.shared.pasteboard.string(forType: .string) != "from agent" { try await Task.sleep(for: .milliseconds(50)) }
        #expect(GhosttyRuntime.shared.pasteboard.string(forType: .string) == "from agent")
    }

    /// As in Terminal.app, and without the accents that text fields offer.
    @Test func aHeldKeyRepeats() async throws {
        let terminal = try terminal("""
        stty raw -echo; echo ready
        bytes=$(dd bs=1 count=6 2>/dev/null); stty sane; echo "bytes=[$bytes]"; sleep 30
        """)
        defer { terminal.terminate() }
        let window = window(terminal.view)
        window.makeFirstResponder(terminal.view)
        #expect(try await shows("ready", terminal))
        terminal.view.keyDown(with: key("e", code: 14))
        for _ in 0..<5 { terminal.view.keyDown(with: key("e", code: 14, held: true)) }
        #expect(try await shows("bytes=[eeeeee]", terminal), "\(terminal.view.screenText)")
    }

    @Test func aClosedTerminalDoesNotStartAgain() async throws {
        let terminal = try terminal("echo run >> runs; exit 1")
        for _ in 0..<100 where !terminal.exited { try await Task.sleep(for: .milliseconds(20)) }
        // A new start is now due in a second.
        await terminal.end()
        try await Task.sleep(for: .milliseconds(1500))
        terminal.launch()
        #expect(terminal.processId == nil)
        #expect(try String(contentsOfFile: dir + "/runs", encoding: .utf8) == "run\n")
    }

    @Test func theCommandIsIntactWhenItIsReadLate() async throws {
        let stop = OSAllocatedUnfairLock(initialState: false)
        for _ in 0..<(ProcessInfo.processInfo.activeProcessorCount * 3) {
            let busy = Thread { while !stop.withLock({ $0 }) { for _ in 0..<10_000 { _ = getpid() } } }
            busy.qualityOfService = .userInteractive
            busy.start()
        }
        defer { stop.withLock { $0 = true } }
        for round in 0..<3 {
            let terminals = (0..<30).map { number in
                let program = TerminalProgram(arguments: ["/usr/bin/touch", "\(dir)/ran-\(round)-\(number)"], environment: ["PATH": "/usr/bin:/bin"])
                return AgentTerminal(agentId: "s\(number)") { program }
            }
            for _ in 0..<400 where terminals.contains(where: { !$0.exited }) { try await Task.sleep(for: .milliseconds(50)) }
            let missing = terminals.indices.filter { !FileManager.default.fileExists(atPath: "\(dir)/ran-\(round)-\($0)") }
            #expect(missing.isEmpty, "round \(round)")
            #expect(terminals.allSatisfy { $0.exitCode == 0 }, "\(terminals.map { $0.exitCode ?? -1 })")
            for terminal in terminals { await terminal.end() }
        }
    }

    @Test func theExitStatusIsTheProgramsOwn() async throws {
        let terminal = try terminal("sleep 0.2; exit 7")
        defer { terminal.terminate() }
        for _ in 0..<100 where !terminal.exited { try await Task.sleep(for: .milliseconds(50)) }
        #expect(terminal.exitCode == 7)
    }

    @Test func aTerminalThatCannotBeSeenDoesNotDraw() async throws {
        let terminal = try terminal("sleep 30")
        defer { terminal.terminate() }
        #expect(!terminal.view.isDrawing, "not in a window")
        let window = window(terminal.view)
        #expect(!terminal.view.isDrawing, "the window is not on screen")
        window.contentView = nil
        #expect(!terminal.view.isDrawing)
    }

    @Test func theTerminalFollowsLightAndDark() async throws {
        let terminal = try terminal("sleep 30")
        defer { terminal.terminate() }
        let window = window(terminal.view)
        window.appearance = NSAppearance(named: .aqua)
        #expect(terminal.view.look == TerminalLook.current(dark: false))
        window.appearance = NSAppearance(named: .darkAqua)
        #expect(terminal.view.look == TerminalLook.current(dark: true))
        let look = try #require(terminal.view.look), scale = window.backingScaleFactor
        #expect(terminal.view.grid.cell == CGSize(width: look.cell.width * scale, height: look.cell.height * scale))
    }
}

/// What a drop gives an agent, from a pasteboard of the test's own.
@MainActor @Suite struct AgentDropTests {
    @Test func aPictureFromABrowserIsTakenInADropAndItsAddressInAPaste() {
        let pasteboard = NSPasteboard.withUniqueName(); defer { pasteboard.releaseGlobally() }
        let image = NSImage(size: NSSize(width: 4, height: 4), flipped: false) { rect in NSColor.red.setFill(); rect.fill(); return true }
        pasteboard.declareTypes([.tiff, .string], owner: nil)
        pasteboard.setData(image.tiffRepresentation, forType: .tiff)
        pasteboard.setString("https://example.com/a.png", forType: .string)
        if case .picture = pasteboard.dropContent {} else { Issue.record("a drop took \(pasteboard.dropContent)") }
        #expect(pasteboard.takesDrop)
        #expect(pasteboard.agentContent == .text)

        pasteboard.declareTypes([.string], owner: nil)
        pasteboard.setString("some words", forType: .string)
        #expect(!pasteboard.takesDrop)
    }
}
