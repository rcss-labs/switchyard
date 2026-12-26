import Foundation

/// A link to the original of an item or to a pull request, ready to open.
public struct ExternalLink: Equatable, Sendable {
    public var label: String
    public var url: URL
}

/// Which links to offer and whether an address may be opened. Addresses come from outside
/// (tickets, messages), so they are plain text until they pass `safeURL`.
public enum ExternalLinks {
    /// https with a host, and nothing else. http only for a Jira item whose address is on the
    /// configured Jira base URL, and only when that base URL is itself http. A Yumdrake run opens only on the
    /// configured server, which is on http only when it is this computer.
    public static func safeURL(_ raw: String, source: SourceKind? = nil, jiraBaseUrl: String = "", yumdrakeUrl: String = "") -> URL? {
        let text = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !text.isEmpty, text.rangeOfCharacter(from: .whitespacesAndNewlines) == nil,
              let parts = URLComponents(string: text), let url = parts.url,
              let host = parts.host, !host.isEmpty, parts.user == nil, parts.password == nil else { return nil }
        if source == .yumdrake {
            // `server` answers nil for http to another computer.
            guard let server = ConnectorInput.server(yumdrakeUrl), parts.scheme != nil, ConnectorInput.server(text) == server else { return nil }
            return url
        }
        switch parts.scheme?.lowercased() {
        case "https": return url
        case "http":
            guard source == .jira, let base = URLComponents(string: jiraBaseUrl.trimmingCharacters(in: .whitespaces)),
                  base.scheme?.lowercased() == "http", base.host?.lowercased() == host.lowercased(), base.port == parts.port else { return nil }
            return url
        default: return nil
        }
    }

    public static func openLabel(for source: SourceKind) -> String {
        switch source {
        case .jira: return "Open in Jira"
        case .github: return "Open in GitHub"
        case .slack: return "Open in Slack"
        case .yumdrake: return "Open in Yumdrake"
        case .aws: return "Open in AWS"
        }
    }

    public static func link(for item: SourceItem, jiraBaseUrl: String, yumdrakeUrl: String = "") -> ExternalLink? {
        safeURL(item.url, source: item.source, jiraBaseUrl: jiraBaseUrl, yumdrakeUrl: yumdrakeUrl).map { ExternalLink(label: openLabel(for: item.source), url: $0) }
    }

    /// The agent's source item first, then its pull request.
    public static func links(for session: Session, items: [SourceItem], jiraBaseUrl: String, yumdrakeUrl: String = "") -> [ExternalLink] {
        var result: [ExternalLink] = []
        if let id = session.sourceItemId, let item = items.first(where: { $0.id == id }), let l = link(for: item, jiraBaseUrl: jiraBaseUrl, yumdrakeUrl: yumdrakeUrl) { result.append(l) }
        if let pr = session.prUrl, let url = safeURL(pr) { result.append(ExternalLink(label: "Open pull request", url: url)) }
        return result
    }
}

/// What the "open the agent's folder" button says and does. The app only runs the decision.
public struct WorkspaceAction: Equatable, Sendable {
    public enum Target: Sendable { case vscode, finder }
    public var target: Target
    public var label: String
    public var isEnabled: Bool
    /// Short, in the owner's words; set when the button is disabled.
    public var disabledReason: String?

    public static let vscodeBundleIds = ["com.microsoft.VSCode", "com.microsoft.VSCodeInsiders"]

    public static func folderPath(of session: Session) -> String { (session.path as NSString).expandingTildeInPath }

    public static func decide(session: Session, vscodeInstalled: Bool, folderExists: Bool) -> WorkspaceAction {
        let target: Target = vscodeInstalled ? .vscode : .finder
        let label = vscodeInstalled ? "Open in VS Code" : "Show in Finder"
        func off(_ reason: String) -> WorkspaceAction { WorkspaceAction(target: target, label: label, isEnabled: false, disabledReason: reason) }
        if session.host != localHostName { return off("This agent runs on \(session.host); its folder is not on this Mac.") }
        if session.path.isEmpty || !folderExists { return off("The folder does not exist yet, or was removed.") }
        return WorkspaceAction(target: target, label: label, isEnabled: true, disabledReason: nil)
    }
}
