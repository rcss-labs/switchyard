import Foundation

/// What the terminal tab of an agent shows when terminals run in the app (docs/direct-terminal.md).
public enum DirectPaneState: Equatable, Sendable {
    /// The terminal itself.
    case terminal
    /// Another window or client holds the run: "Bring it here".
    case elsewhere
    /// Stopped while working: Continue.
    case interrupted
    /// Not used for three days: Start.
    case asleep
    /// Other agents start first.
    case waiting
    /// A launch is on its way.
    case starting
    /// Nothing runs and nothing is expected (finished agents).
    case idle
    /// Core is older than this app: it still runs agents some other way, which this app no longer does.
    case coreTooOld

    public static func of(_ session: Session, terminalLive: Bool, terminalExited: Bool, queued: Bool, asleep: Bool, coreOffers: Bool = true) -> DirectPaneState {
        if !coreOffers { return .coreTooOld }
        if terminalLive { return .terminal }
        if session.waitingReason == .interrupted { return .interrupted }
        if asleep { return .asleep }
        if session.terminal == .elsewhere || session.terminal == .live { return .elsewhere }
        if terminalExited { return .terminal }
        if queued { return .waiting }
        if session.terminal == .wanted || [.preparing, .running, .planning].contains(session.state) { return .starting }
        return .idle
    }
}

/// The words of the states, the same in the macOS, GNOME and KDE apps.
public enum DirectWording {
    public static let starting = "Starting…"
    public static let waiting = "Waiting to start. Other agents are starting first."
    public static let elsewhere = "This agent is open in another window."
    public static let bringHere = "Bring it here"
    public static let interrupted = "This agent was stopped while it was working. A step may be half done."
    public static let continueLabel = "Continue"
    public static let asleep = "Not used for 3 days."
    public static let start = "Start"
    public static let coreTooOld = "This Switchyard Core is too old to run agents in this app. Update Switchyard, then open the app again."
    public static func answerInTerminal(_ agent: String) -> String { "\(agent) is asking something. Answer it in the terminal." }
}
