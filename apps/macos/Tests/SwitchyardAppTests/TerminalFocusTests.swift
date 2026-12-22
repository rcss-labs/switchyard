import AppKit
import SwiftUI
import Testing
import SwitchyardKit
@testable import Switchyard

/// Opening an agent puts the keyboard in its terminal. After that, a change of state or theme must
/// not take the keyboard away from a field the owner is typing in.
@MainActor @Suite(.serialized) struct TerminalFocusTests {
    @Observable final class Shown {
        var terminal: AgentTerminal
        var updates = 0
        init(_ terminal: AgentTerminal) { self.terminal = terminal }
    }
    struct Root: View {
        let shown: Shown
        let field: NSTextField
        struct Field: NSViewRepresentable {
            let field: NSTextField
            func makeNSView(context: Context) -> NSTextField { field }
            func updateNSView(_ view: NSTextField, context: Context) {}
        }
        var body: some View {
            VStack(spacing: 0) {
                Field(field: field).frame(height: 24)
                TerminalPane(terminal: shown.terminal, session: Session(id: "s", name: "update \(shown.updates)"))
                    .environment(\.colorScheme, shown.updates % 2 == 0 ? .light : .dark)
            }
        }
    }

    private func terminal(_ id: String, _ yard: String) -> AgentTerminal { AgentTerminal(agentId: id, program: { .run(session: id, yard: yard, clientId: "c") }) }

    private func sleepingYard() throws -> String {
        let path = NSTemporaryDirectory() + "sy-sleeping-yard-\(getpid())"
        try "#!/bin/sh\nexec sleep 30\n".write(toFile: path, atomically: true, encoding: .utf8)
        chmod(path, 0o755)
        return path
    }

    @Test func anUpdateLeavesTheKeyboardWhereItIsAndOpeningAnotherAgentMovesIt() async throws {
        let yard = try sleepingYard()
        defer { try? FileManager.default.removeItem(atPath: yard) }
        let first = terminal("s1", yard), second = terminal("s2", yard)
        defer { first.terminate(); second.terminate() }
        let shown = Shown(first), field = NSTextField()
        let size = NSSize(width: 700, height: 400)
        let window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: false)
        let host = NSHostingView(rootView: Root(shown: shown, field: field).frame(width: size.width, height: size.height))
        window.contentView = host
        host.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(200))
        #expect(window.firstResponder === first.view)

        window.makeFirstResponder(field)
        let editor = try #require(field.currentEditor())
        #expect(window.firstResponder === editor)
        for _ in 0..<3 {
            shown.updates += 1
            try await Task.sleep(for: .milliseconds(100))
            host.layoutSubtreeIfNeeded()
        }
        #expect(window.firstResponder === editor)

        shown.terminal = second
        try await Task.sleep(for: .milliseconds(200))
        host.layoutSubtreeIfNeeded()
        try await Task.sleep(for: .milliseconds(100))
        #expect(window.firstResponder === second.view)
    }
}
