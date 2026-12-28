import Foundation

/// Where an agent from an Inbox item works. What was typed for one place stays when another is chosen, and is not sent.
public struct WorkPlace: Equatable, Sendable {
    public var kind: WorkspaceKind
    /// For an existing folder.
    public var folder: String
    /// The folder the template named, which goes when another template comes.
    private var named: String?

    public init(kind: WorkspaceKind = .worktree, folder: String = "") {
        self.kind = kind
        self.folder = folder
    }

    /// A template brings its own place, and the folder it names; without one it is a repository again.
    public mutating func take(_ template: AgentTemplate?) {
        kind = template?.workspace ?? .worktree
        if folder == named { folder = "" }
        named = nil
        if kind == .folder, let path = template?.repoPath, !path.isEmpty { folder = path; named = path }
    }

    public var hasTypedFolder: Bool { !folder.isEmpty && folder != named }

    /// Everything the chosen place needs is there.
    public func isReady(repo: String, branch: String) -> Bool {
        switch kind {
        case .worktree: return !repo.isEmpty && !branch.isEmpty
        case .folder: return !folder.isEmpty
        case .scratch: return true
        }
    }

    public func request(repo: String, branch: String, baseBranch: String) -> WorkspaceRequest {
        switch kind {
        case .worktree: return .worktree(repoPath: repo, branch: branch.isEmpty ? nil : branch, baseBranch: baseBranch.isEmpty ? nil : baseBranch)
        case .folder: return .folder(path: folder)
        case .scratch: return .scratch
        }
    }

    /// The folder the agent will work in, as far as it is known; nil for a scratch folder, which is not made yet.
    public func path(repo: String) -> String? {
        let path = kind == .worktree ? repo : kind == .folder ? folder : ""
        return path.isEmpty ? nil : path
    }
}

extension WorkspaceKind {
    public var choice: String {
        switch self {
        case .worktree: return "Repo + worktree"
        case .folder: return "Existing folder"
        case .scratch: return "Empty scratch folder"
        }
    }
}
