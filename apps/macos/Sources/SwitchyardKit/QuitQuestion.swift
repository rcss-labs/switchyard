import Foundation

public enum QuitReason: Sendable { case quit, update }

/// The one question asked before the app goes away while agents are working. Wording: docs of the
/// direct terminal, the same in all three apps. Cancel and Quit (or Update) only.
public struct QuitQuestion: Sendable, Equatable {
    public var reason: QuitReason
    public var agents: [String]
    /// Plain terminals that have a shell open. They are not agents, so Core does not stop them.
    public var terminals: Int

    public init(reason: QuitReason, agents: [String], terminals: Int = 0) {
        self.reason = reason; self.agents = agents; self.terminals = terminals
    }

    public var title: String { reason == .quit ? "Quit Switchyard?" : "Update now?" }
    public var confirmTitle: String { reason == .quit ? "Quit" : "Update" }

    public var message: String {
        let verb = reason == .quit ? "Quitting" : "Updating"
        var lines: [String] = []
        if agents.count == 1 {
            lines.append("\u{201C}\(agents[0])\u{201D} is working. \(verb) stops it.")
        } else if agents.count > 1 {
            lines.append("\(agents.count) agents are working. \(verb) stops them.")
            lines.append(agents.prefix(5).joined(separator: ", ") + (agents.count > 5 ? " and \(agents.count - 5) more" : ""))
        }
        if terminals == 1 {
            lines.append("1 terminal is open. \(verb) ends what runs in it.")
        } else if terminals > 1 {
            lines.append("\(terminals) terminals are open. \(verb) ends what runs in them.")
        }
        if !agents.isEmpty {
            lines.append("When you open Switchyard again, they come back with their conversation. Press Continue to let them go on.")
        }
        return lines.joined(separator: "\n\n")
    }
}
