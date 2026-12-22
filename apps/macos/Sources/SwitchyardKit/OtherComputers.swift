import Foundation

/// What the app says where a function does not cover agents on another computer yet, in one place.
public enum OtherComputers {
    /// On the pages about the files, skills and programs of this computer.
    public static let onlyThisComputer = "For this computer only. Agents on other computers do not use it."
    /// On the Machine page while such an agent runs.
    public static let notMeasured = "Agents on other computers are not measured yet"

    /// Why something is off for an agent; nil for one on this computer.
    public static func notYet(_ host: String) -> String? {
        host == localHostName ? nil : "Not available for agents on \(host) yet"
    }

    /// The line for a page about this computer. Somebody without another host does not need it.
    public static func pageNote(_ hosts: [AgentHost]) -> String? {
        hosts.contains { $0.name != localHostName } ? onlyThisComputer : nil
    }

    /// The line for the Machine page, only while an agent runs on another computer.
    public static func machineNote(_ sessions: [Session]) -> String? {
        let runs = sessions.contains {
            $0.host != localHostName && $0.state != .done && $0.state != .failed && $0.waitingReason != .interrupted
        }
        return runs ? notMeasured : nil
    }
}

extension FinishSteps {
    /// The steps that can be done for an agent on `host`: Core opens no draft pull request for another computer yet.
    public func possible(on host: String) -> FinishSteps {
        var steps = self
        if OtherComputers.notYet(host) != nil { steps.openDraftPr = false }
        return steps
    }
}
