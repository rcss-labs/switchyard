import Foundation

// Group, pin and colour (docs/superpowers/specs/2026-12-23-answer-and-find-design.md, section 6).

public enum AgentGrouping: String, CaseIterable, Sendable, Identifiable {
    case state, project, computer
    public var id: String { rawValue }
    public var title: String { self == .state ? "State" : self == .project ? "Project" : "Computer" }
}

public struct SidebarSection: Identifiable, Equatable, Sendable {
    public enum Kind: Equatable, Sendable {
        case pinned
        case state(AgentGroup)
        /// By `repo_path`; "" is Scratch.
        case project(String)
        case computer(String)
    }
    public var kind: Kind
    public var title: String
    public var agents: [Session]
    public var id: String { "\(kind)" }
}

extension Session {
    public var projectPath: String { repoPath ?? "" }
}

extension AppStore {
    /// The sidebar's agents, group by group.
    public var sidebarSections: [SidebarSection] { sections(of: sessions.filter(matchesSearch)) }

    func sections(of list: [Session]) -> [SidebarSection] {
        let pinned = list.filter(\.pinned), others = list.filter { !$0.pinned }
        func section(_ kind: SidebarSection.Kind, _ title: String, _ agents: [Session]) -> SidebarSection {
            SidebarSection(kind: kind, title: title, agents: inOrder(agents))
        }
        var sections = [section(.pinned, "Pinned", pinned)]
        switch agentGrouping {
        case .state:
            sections += AgentGroup.allCases.map { group in section(.state(group), group.title, others.filter { AgentGroup($0.state) == group }) }
        case .project:
            let paths = Set(others.map(\.projectPath))
            let titles = Dictionary(uniqueKeysWithValues: paths.map { ($0, projectTitle($0)) })
            // Scratch is last.
            let sorted = paths.sorted { a, b in
                if a.isEmpty != b.isEmpty { return b.isEmpty }
                let order = titles[a]!.localizedStandardCompare(titles[b]!)
                return order == .orderedSame ? a < b : order == .orderedAscending
            }
            sections += sorted.map { path in section(.project(path), titles[path]!, others.filter { $0.projectPath == path }) }
        case .computer:
            let hosts = Set(others.map(\.host)).sorted {
                if ($0 == localHostName) != ($1 == localHostName) { return $0 == localHostName }
                return $0.localizedStandardCompare($1) == .orderedAscending
            }
            sections += hosts.map { host in section(.computer(host), host == localHostName ? "This Mac" : host, others.filter { $0.host == host }) }
        }
        return sections.filter { !$0.agents.isEmpty }
    }

    /// What asks, then finished turns, then what runs, then the rest.
    private func inOrder(_ list: [Session]) -> [Session] {
        func rank(_ s: Session) -> Int {
            switch s.state {
            case .waitingOnMe: s.isFinishedTurn ? 1 : 0
            case .preparing, .running: 2
            case .review, .done, .failed: 3
            }
        }
        return (0...3).flatMap { wanted in list.filter { rank($0) == wanted } }
    }

    /// The folder's name; with its parent where two projects have the same one.
    public func projectTitle(_ path: String) -> String {
        if path.isEmpty { return "Scratch" }
        let name = (path as NSString).lastPathComponent
        let shared = Set(sessions.map(\.projectPath)).contains { $0 != path && ($0 as NSString).lastPathComponent == name }
        return shared ? "\(((path as NSString).deletingLastPathComponent as NSString).lastPathComponent)/\(name)" : name
    }
}
