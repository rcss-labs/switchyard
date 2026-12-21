import Foundation

public enum AgentKey {
    /// Shown for an agent with no source item. Core's ids are UUIDs, far too long for a header.
    public static func fallback(forId id: String) -> String {
        UUID(uuidString: id) != nil ? String(id.prefix(8)).uppercased() : id.uppercased()
    }
}

public enum DiffBase {
    private static let emptyTree = "4b825dc642cb6eb9a060e54bf8d69288fbee4904"

    /// The base of a diff in words: a branch name stays, a commit hash is shortened, and the
    /// empty tree (a scratch folder's start) reads as "the empty start".
    public static func display(_ base: String) -> String {
        guard base.count == 40, base.allSatisfy(\.isHexDigit) else { return base }
        return base == emptyTree ? "the empty start" : String(base.prefix(8))
    }
}
