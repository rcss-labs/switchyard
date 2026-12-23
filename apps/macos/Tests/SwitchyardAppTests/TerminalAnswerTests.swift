import AppKit
import Testing
import SwitchyardKit
@testable import Switchyard

/// What the orange bar does with a real terminal: types an answer, scrolls to a question, hears the owner answer.
@MainActor @Suite(.serialized) struct TerminalAnswerTests {
    let dir: String
    init() throws {
        dir = NSTemporaryDirectory() + "sy-answer-\(UUID().uuidString)"
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        GhosttyRuntime.shared.pasteboard = NSPasteboard(name: .init("switchyard-tests-\(getpid())"))
    }

    private func terminal(_ script: String) throws -> (AgentTerminal, NSWindow) {
        let path = dir + "/yard"
        try "#!/bin/sh\n\(script)\n".write(toFile: path, atomically: true, encoding: .utf8)
        chmod(path, 0o755)
        let dir = dir
        let terminal = AgentTerminal(agentId: "s1") { TerminalProgram(arguments: [path], environment: ["PATH": "/usr/bin:/bin", "TERM": "xterm-256color"], folder: dir) }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 700, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentView = terminal.view
        return (terminal, window)
    }

    private func shows(_ text: String, _ terminal: AgentTerminal) async throws -> Bool {
        for _ in 0..<100 {
            if terminal.view.screenText.contains(text) { return true }
            try await Task.sleep(for: .milliseconds(50))
        }
        return false
    }

    /// Reads `count` bytes as they arrive, in hex. `modes` turns on what a CLI turns on.
    private func reader(_ count: Int, modes: String = "") -> String {
        """
        stty raw -echo; printf '\(modes)'; echo ready
        bytes=$(dd bs=1 count=\(count) 2>/dev/null | od -An -tx1 -v | tr -d ' \\n')
        stty sane; echo; echo "bytes=[$bytes]"; sleep 30
        """
    }

    private func bytes(_ terminal: AgentTerminal) -> String {
        let screen = terminal.view.screenText.replacingOccurrences(of: "\n", with: "")
        return screen.firstMatch(of: /bytes=\[([0-9a-f]*)\]/).map { String($0.1) } ?? ""
    }

    private func key(_ characters: String, code: UInt16, _ flags: NSEvent.ModifierFlags = []) -> NSEvent {
        NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: 0,
                         context: nil, characters: characters, charactersIgnoringModifiers: characters, isARepeat: false, keyCode: code)!
    }

    /// Bracketed paste: a line break in the text does not send it, and the text cannot end the paste early.
    @Test func aPastedAnswerStaysOnePaste() async throws {
        let (terminal, window) = try terminal(reader(22, modes: "\\033[?2004h"))
        defer { terminal.terminate(); window.contentView = nil }
        #expect(try await shows("ready", terminal))
        terminal.paste("a\nb\u{1b}[201~c")
        #expect(try await shows("bytes=[", terminal))
        #expect(bytes(terminal) == "1b5b3230307e" + "610a62205b3230317e63" + "1b5b3230317e", "\(bytes(terminal))")
    }

    @Test func theKeysOfAStepArriveAndAreNotTheOwners() async throws {
        let (terminal, window) = try terminal(reader(3))
        defer { terminal.terminate(); window.contentView = nil }
        var heard = 0
        terminal.view.onAnswerKey = { heard += 1 }
        #expect(try await shows("ready", terminal))
        terminal.press(.y)
        terminal.press(.enter)
        terminal.press(.escape)
        #expect(try await shows("bytes=[", terminal))
        #expect(bytes(terminal) == "790d1b" && heard == 0)
    }

    @Test func onlyTheOwnersEnterYAndDigitsAreHeard() async throws {
        let (terminal, window) = try terminal("sleep 30")
        defer { terminal.terminate(); window.contentView = nil }
        var heard = 0
        terminal.view.onAnswerKey = { heard += 1 }
        window.makeFirstResponder(terminal.view)
        for event in [key("\r", code: 36), key("\u{3}", code: 76), key("y", code: 16), key("2", code: 19), key("1", code: 83, .numericPad)] { terminal.view.keyDown(with: event) }
        #expect(heard == 5)
        for event in [key("a", code: 0), key("n", code: 45), key("\u{1b}", code: 53), key("\r", code: 36, .shift), key("2", code: 19, .command), key("y", code: 16, .control)] {
            terminal.view.keyDown(with: event)
        }
        // An input method's Return ends the composing and answers nothing.
        terminal.view.setMarkedText("か", selectedRange: NSRange(location: 1, length: 0), replacementRange: NSRange(location: NSNotFound, length: 0))
        terminal.view.keyDown(with: key("\r", code: 36))
        #expect(heard == 5)
    }

    @Test func aQuestionIsScrolledToAndTheBottomAgain() async throws {
        // Far up in the history, wrapped in the middle of a long paragraph and indented as a CLI prints it.
        let (terminal, window) = try terminal("""
        i=0; while [ $i -lt 200 ]; do echo "before $i"; i=$((i+1)); done
        printf '  %s Should I apply the change to dev now, or wait until the maintenance window opens on Friday?\\n' "$(printf 'word %.0s' $(seq 1 60))"
        i=0; while [ $i -lt 200 ]; do echo "after $i"; i=$((i+1)); done
        echo finished; sleep 30
        """)
        defer { terminal.terminate(); window.contentView = nil }
        #expect(try await shows("finished", terminal))
        let question = "Should I apply the change to dev now, or wait until the maintenance window opens on Friday?"
        #expect(terminal.view.scroll(toTextBeginning: question))
        let lines = terminal.view.screenText.split(separator: "\n", omittingEmptySubsequences: false)
        let row = lines.firstIndex { $0.contains("Should") }
        #expect(row != nil && row! <= 2, "\(row as Any) in \(lines.prefix(5))")
        #expect(!terminal.view.screenText.contains("finished"))
        terminal.view.scrollToBottom()
        #expect(terminal.view.screenText.contains("finished"))
        // On the last screen there is nothing to scroll further to.
        #expect(terminal.view.scroll(toTextBeginning: "after 199 finished"))
        #expect(terminal.view.screenText.contains("finished"))
        #expect(!terminal.view.scroll(toTextBeginning: "Which region do you want?"))
        #expect(terminal.view.screenText.contains("finished"), "what is not found leaves the bottom")
    }

    /// A dialog is at the bottom of what the program shows, also while the owner reads further up.
    @Test func theActiveScreenIsTheSameWhereverTheOwnerHasScrolled() async throws {
        let (terminal, window) = try terminal("""
        i=0; while [ $i -lt 200 ]; do echo "line $i"; i=$((i+1)); done
        echo "esc to cancel"; sleep 30
        """)
        defer { terminal.terminate(); window.contentView = nil }
        #expect(try await shows("esc to cancel", terminal))
        #expect(terminal.view.scroll(toTextBeginning: "line 10 line 11"))
        #expect(!terminal.view.screenText.contains("esc to cancel"))
        #expect(DialogText.isOn(terminal.activeScreen, text: "esc to cancel"), "\(terminal.activeScreen.suffix(200))")
    }
}
