import Foundation

/// One line of `Session.outside_policy`: a hook, an MCP server, or any other risky project setting
/// as the scan gave it (for example `.claude/settings.json: statusLine = {...}`).
public struct OutsidePolicyEntry: Equatable, Sendable {
    public let raw: String
    public init(raw: String) { self.raw = raw }

    /// A short word for what kind of entry this is.
    public var kind: String {
        let lower = raw.lowercased()
        if lower.hasPrefix("hook") { return "Hook" }
        if lower.hasPrefix("mcp") { return "MCP server" }
        return "Setting"
    }
    /// The entry in full.
    public var text: String { raw }
}
