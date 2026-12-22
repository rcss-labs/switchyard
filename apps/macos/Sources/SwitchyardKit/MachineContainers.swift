import Foundation

public enum ContainerFilter: String, CaseIterable, Sendable { case all = "All", agents = "From agents", others = "Others" }

extension MachineContainer {
    /// What the owner reads: the name, or the id when Docker gave no name.
    public var title: String { name.isEmpty ? id : name }
    /// The agent this container belongs to, when this app knows that agent. A session id it does not know counts as no agent.
    public func agentId(knownAgents: Set<String>) -> String? {
        guard relation != .none, let sessionId, knownAgents.contains(sessionId) else { return nil }
        return sessionId
    }
}

/// The containers under the agent each belongs to, and the ones that belong to none.
public struct ContainerGroup: Identifiable, Equatable, Sendable {
    public static let noAgentTitle = "Not from an agent"
    /// The agent's id; empty for "Not from an agent".
    public let id: String
    public var agentId: String? { id.isEmpty ? nil : id }
    public let items: [MachineContainer]

    /// Agents' groups in the order their first container appears, "Not from an agent" last; the busiest container first in each.
    public static func make(_ containers: [MachineContainer], filter: ContainerFilter, knownAgents: Set<String>) -> [ContainerGroup] {
        let shown = containers.filter {
            switch filter {
            case .all: return true
            case .agents: return $0.agentId(knownAgents: knownAgents) != nil
            case .others: return $0.agentId(knownAgents: knownAgents) == nil
            }
        }
        var order: [String] = []
        for c in shown { let key = c.agentId(knownAgents: knownAgents) ?? ""; if !order.contains(key) { order.append(key) } }
        order.sort { ($0.isEmpty ? 1 : 0) < ($1.isEmpty ? 1 : 0) }   // stable: agents keep their order
        return order.map { key in
            let items = shown.filter { ($0.agentId(knownAgents: knownAgents) ?? "") == key }
                .sorted { ($0.load.cpuPercent ?? -1, $1.title) > ($1.load.cpuPercent ?? -1, $0.title) }
            return ContainerGroup(id: key, items: items)
        }
    }

    /// "2 containers · 7% · 1.2 GB"; a figure Core did not report is "–" and is never counted as zero.
    public static func summary(_ items: [MachineContainer]) -> String {
        let cpu = items.compactMap(\.load.cpuPercent), memory = items.compactMap(\.load.memoryBytes)
        let count = "\(items.count) container\(items.count == 1 ? "" : "s")"
        return [count, cpu.isEmpty ? "–" : Figures.percent(cpu.reduce(0, +)),
                memory.isEmpty ? "–" : Figures.binary(Double(memory.reduce(0, +)))].joined(separator: " · ")
    }
}

public enum ContainerText {
    /// "42 min", "5 h", "3 days"; "–" when Docker gave no start time.
    public static func upFor(_ start: Date?, now: Date = Date()) -> String {
        guard let start else { return "–" }
        let minutes = max(0, Int(now.timeIntervalSince(start) / 60))
        return minutes < 60 ? "\(minutes) min" : minutes < 48 * 60 ? "\(minutes / 60) h" : "\(minutes / 1440) days"
    }
    /// The host side of each port ("8081 -> 8080" is "8081"); "–" when nothing is published.
    public static func publishedPorts(_ c: MachineContainer) -> String {
        let hosts = c.ports.map { String($0.prefix { $0 != " " }) }
        return hosts.isEmpty ? "–" : hosts.joined(separator: ", ")
    }
    public static func memoryText(_ c: MachineContainer) -> String {
        guard let used = c.load.memoryBytes else { return Figures.notAvailable }
        return Figures.binary(Double(used)) + (c.memoryLimitBytes.map { " of \(Figures.binary(Double($0)))" } ?? ", no limit")
    }
}
