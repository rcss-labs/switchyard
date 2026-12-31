import Foundation

/// What the app restores after quit and reopen. Window frame is kept by AppKit's own autosave.
public struct ViewState: Codable, Equatable, Sendable {
    /// `inbox`, `agent:<id>`, `usage`, `machine`, `hosts`, `settings` or `extensions`.
    public var route = "inbox"
    public var inboxSource: String?
    public var inboxUnseenOnly = false
    public var includeDismissed = false
    public var extensionAgent: String?
    public var extensionKind: String?
    public var extensionScope: String?
    public var extensionText = ""
    public var sidebarWidth: Double?
    // Choices on the Usage, Machine and Skills & Plugins screens. Optional, so a state saved by an older version still loads.
    public var usageDays: Int?
    public var usageMetric: String?
    public var usageGrouping: String?
    public var usageSortColumn: String?
    public var usageSortAscending: Bool?
    public var machinePeriod: String?
    public var toolsSection: String?
    public var recentAgents: [String]?
    /// The pick of the Plan screen: `all`, `none` or a session id.
    public var planAgent: String?
    public var agentGrouping: String?
    /// Bundles added to a running agent that it was not told of yet, and those that could not be told.
    public var bundlesToTell: [String]?
    public var bundlesUntold: [String]?
    /// The engines whose sheet has said that the conversation is given to them.
    public var enginesTold: [String]?
    /// Whose tickets each Jira board shows, by board id.
    public var boardAssignees: [String: SavedBoardAssignee]?
    public init() {}
}

public protocol ViewStateStoring: Sendable {
    func load() -> ViewState?
    func save(_ state: ViewState)
}

public struct UserDefaultsViewStateStore: ViewStateStoring, @unchecked Sendable {
    private let defaults: UserDefaults
    private let key: String
    public init(defaults: UserDefaults = .standard, key: String = "switchyard.viewState") {
        self.defaults = defaults; self.key = key
    }
    public func load() -> ViewState? {
        defaults.data(forKey: key).flatMap { try? JSONDecoder().decode(ViewState.self, from: $0) }
    }
    public func save(_ state: ViewState) {
        if let data = try? JSONEncoder().encode(state) { defaults.set(data, forKey: key) }
    }
}

public struct ExtensionFilter: Equatable, Sendable {
    public var agent: AgentKind?
    public var kind: ExtensionKind?
    public var scope: ExtensionScope?
    public var text = ""
    public init() {}

    public func matches(_ e: Extension) -> Bool {
        if let agent, e.agent != agent { return false }
        if let kind, e.kind != kind { return false }
        if let scope, e.scope != scope { return false }
        let q = text.trimmingCharacters(in: .whitespaces).lowercased()
        return q.isEmpty || e.name.lowercased().contains(q) || e.description.lowercased().contains(q)
    }
}
