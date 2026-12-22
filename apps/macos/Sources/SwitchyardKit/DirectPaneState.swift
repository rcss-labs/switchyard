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

    public static func of(_ session: Session, terminalLive: Bool, terminalExited: Bool, terminalFailed: Bool = false, queued: Bool, now: Date = Date(), coreOffers: Bool = true) -> DirectPaneState {
        if !coreOffers { return .coreTooOld }
        if terminalLive { return .terminal }
        if session.waitingReason == .interrupted { return .interrupted }
        if session.terminal == .elsewhere || session.terminal == .live { return .elsewhere }
        if terminalFailed { return .terminal } // it says why it could not be opened
        if session.terminal == .none && isAsleep(session, now: now) { return .asleep }
        if terminalExited { return .terminal }
        if queued { return .waiting }
        if session.terminal == .wanted || [.preparing, .running, .planning].contains(session.state) { return .starting }
        return .idle
    }

    /// Whether the banner above the tabs offers Continue: always, unless the pane below shows the card with the same
    /// button. `pane` is what the terminal tab shows, nil on another tab.
    public static func bannerOffersContinue(_ session: Session, pane: DirectPaneState?) -> Bool {
        guard session.state == .waitingOnMe, session.waitingReason == .interrupted else { return false }
        return pane != .interrupted
    }

    /// Core does not bring back an agent that nobody used for three days; its terminal starts with Start.
    static func isAsleep(_ session: Session, now: Date) -> Bool {
        guard [.planning, .running, .waitingOnMe].contains(session.state) else { return false }
        return now.timeIntervalSince(max(session.lastEventAt ?? session.createdAt, session.createdAt)) > 3 * 86_400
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
