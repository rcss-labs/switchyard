import Foundation

// `search.*` (docs/api.md, "Search old work").

/// A piece of a line; `mark` for a searched word.
public struct TextSpan: Codable, Sendable, Equatable {
    public var text: String
    public var mark: Bool?
    public init(_ text: String, mark: Bool? = nil) { self.text = text; self.mark = mark }
}

public struct SearchQuery: Sendable, Equatable {
    public var words: String
    public var project: String?
    public var agent: AgentKind?
    public var host: String?
    public var since: Date?
    public var inOutput: Bool
    public init(words: String = "", project: String? = nil, agent: AgentKind? = nil, host: String? = nil, since: Date? = nil, inOutput: Bool = false) {
        self.words = words; self.project = project; self.agent = agent; self.host = host; self.since = since; self.inOutput = inOutput
    }
}

public struct SearchHit: Codable, Sendable, Equatable, Identifiable {
    public var key: String
    public var agent: AgentKind
    public var host: String
    public var title: String
    public var project: String
    public var folder: String
    public var at: Date
    /// The message of the match, for `around`.
    public var message: UInt32
    public var lines: [[TextSpan]]
    public var gone: Bool?
    public var folderExists: Bool?
    /// The agent of Switchyard that has this conversation.
    public var sessionId: String?
    public var id: String { key }
    enum CodingKeys: String, CodingKey { case key, agent, host, title, project, folder, at, message, lines, gone, folderExists = "folder_exists", sessionId = "session_id" }
    public init(key: String, agent: AgentKind, host: String = "local", title: String, project: String, folder: String, at: Date, message: UInt32, lines: [[TextSpan]],
                gone: Bool? = nil, folderExists: Bool? = true, sessionId: String? = nil) {
        self.key = key; self.agent = agent; self.host = host; self.title = title; self.project = project; self.folder = folder; self.at = at
        self.message = message; self.lines = lines; self.gone = gone; self.folderExists = folderExists; self.sessionId = sessionId
    }
}

public struct SearchStatus: Codable, Sendable, Equatable {
    public var indexing: Bool
    public var filesDone: UInt64
    public var filesTotal: UInt64
    public var bytesDone: UInt64
    public var bytesTotal: UInt64
    public var conversations: UInt64
    public var indexBytes: UInt64
    /// Only from `search.status`.
    public var projects: [String]?
    enum CodingKeys: String, CodingKey {
        case indexing, filesDone = "files_done", filesTotal = "files_total", bytesDone = "bytes_done", bytesTotal = "bytes_total"
        case conversations, indexBytes = "index_bytes", projects
    }
    public init(indexing: Bool = false, filesDone: UInt64 = 0, filesTotal: UInt64 = 0, bytesDone: UInt64 = 0, bytesTotal: UInt64 = 0,
                conversations: UInt64 = 0, indexBytes: UInt64 = 0, projects: [String]? = nil) {
        self.indexing = indexing; self.filesDone = filesDone; self.filesTotal = filesTotal; self.bytesDone = bytesDone; self.bytesTotal = bytesTotal
        self.conversations = conversations; self.indexBytes = indexBytes; self.projects = projects
    }
}

public struct SearchResults: Codable, Sendable, Equatable {
    public var hits: [SearchHit]
    public var more: Bool?
    public var notSearched: [String]?
    public var status: SearchStatus
    enum CodingKeys: String, CodingKey { case hits, more, notSearched = "not_searched", status }
    public init(hits: [SearchHit], more: Bool? = nil, notSearched: [String]? = nil, status: SearchStatus = SearchStatus()) {
        self.hits = hits; self.more = more; self.notSearched = notSearched; self.status = status
    }
}

public enum MessageKind: String, LenientWord, Sendable {
    case owner, agent, command, output
    public static var unknownWord: MessageKind { .output }
}

public struct ConversationMessage: Codable, Sendable, Equatable, Identifiable {
    /// Its place in the conversation, from 0.
    public var n: UInt32
    public var kind: MessageKind
    public var at: Date?
    public var text: [TextSpan]
    public var cut: Bool?
    public var id: UInt32 { n }
    public init(n: UInt32, kind: MessageKind, at: Date? = nil, text: [TextSpan], cut: Bool? = nil) {
        self.n = n; self.kind = kind; self.at = at; self.text = text; self.cut = cut
    }
}

/// A page of a conversation.
public struct ConversationView: Codable, Sendable, Equatable {
    public var key: String
    public var agent: AgentKind
    public var title: String
    public var project: String
    public var folder: String
    public var gone: Bool?
    public var folderExists: Bool?
    public var sessionId: String?
    /// The `n` of every message with a searched word.
    public var matches: [UInt32]?
    public var messages: [ConversationMessage]
    public var earlier: Bool?
    public var later: Bool?
    enum CodingKeys: String, CodingKey {
        case key, agent, title, project, folder, gone, folderExists = "folder_exists", sessionId = "session_id", matches, messages, earlier, later
    }
    public init(key: String, agent: AgentKind, title: String, project: String, folder: String, gone: Bool? = nil, folderExists: Bool? = true, sessionId: String? = nil,
                matches: [UInt32]? = nil, messages: [ConversationMessage], earlier: Bool? = nil, later: Bool? = nil) {
        self.key = key; self.agent = agent; self.title = title; self.project = project; self.folder = folder; self.gone = gone; self.folderExists = folderExists
        self.sessionId = sessionId; self.matches = matches; self.messages = messages; self.earlier = earlier; self.later = later
    }
}
