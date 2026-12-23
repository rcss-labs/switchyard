import Foundation
import SwitchyardKit

/// `search.*` of the fake Core, over invented conversations.
public final class FakeSearch: @unchecked Sendable {
    public struct Conversation: Sendable {
        public var key: String, agent: AgentKind, title: String, folder: String, at: Date
        public var messages: [(kind: MessageKind, text: String)]
        public var gone = false, folderExists = true
        public var sessionId: String?
        public init(key: String, agent: AgentKind = .claude, title: String, folder: String, at: Date = Date(), messages: [(kind: MessageKind, text: String)]) {
            self.key = key; self.agent = agent; self.title = title; self.folder = folder; self.at = at; self.messages = messages
        }
        var project: String { (folder as NSString).lastPathComponent }
    }

    private let lock = NSLock()
    public var enabled = false
    public var conversations: [Conversation] = []
    public var notSearched: [String] = []
    /// Results of one answer of `search.query`.
    public var pageSize = 30
    /// What the next `search.*` call fails with.
    public var failure: RPCFailure?
    public var status = SearchStatus(filesDone: 3, filesTotal: 3, conversations: 3, indexBytes: 40_000)
    public private(set) var calls: [(method: String, params: JSONValue)] = []

    public func count(_ method: String) -> Int { lock.withLock { calls.filter { $0.method == method }.count } }
    public func params(_ method: String) -> [JSONValue] { lock.withLock { calls.filter { $0.method == method }.map(\.params) } }

    /// The pieces of a text, the searched words marked.
    static func spans(_ text: String, _ words: [String]) -> [TextSpan] {
        var spans: [TextSpan] = [], rest = Substring(text)
        while let range = words.compactMap({ rest.range(of: $0, options: .caseInsensitive) }).min(by: { $0.lowerBound < $1.lowerBound }) {
            if range.lowerBound > rest.startIndex { spans.append(TextSpan(String(rest[..<range.lowerBound]))) }
            spans.append(TextSpan(String(rest[range]), mark: true))
            rest = rest[range.upperBound...]
        }
        if !rest.isEmpty { spans.append(TextSpan(String(rest))) }
        return spans
    }

    /// `agentHas`: a session that has the conversation now.
    func handle(method: String, params: JSONValue, continued: (Conversation, String) -> Session) throws -> JSONValue {
        lock.lock(); defer { lock.unlock() }
        calls.append((method, params))
        if let failing = failure { failure = nil; throw failing }
        let words = (params["words"]?.stringValue ?? "").split(separator: " ").map(String.init)
        func has(_ text: String) -> Bool { words.contains { text.range(of: $0, options: .caseInsensitive) != nil } }
        let key = params["key"]?.stringValue
        switch method {
        case "search.query":
            var hits: [SearchHit] = []
            for c in conversations.sorted(by: { $0.at > $1.at }) {
                if let p = params["project"]?.stringValue, p != c.project { continue }
                if let a = params["agent"]?.stringValue, a != c.agent.rawValue { continue }
                guard words.allSatisfy({ w in c.messages.contains { $0.text.range(of: w, options: .caseInsensitive) != nil } }),
                      let n = c.messages.firstIndex(where: { has($0.text) }) else { continue }
                let lines = c.messages[n...].prefix(2).map { Self.spans($0.text, words) }
                hits.append(SearchHit(key: c.key, agent: c.agent, title: c.title, project: c.project, folder: c.folder, at: c.at, message: UInt32(n),
                                      lines: lines, gone: c.gone, folderExists: c.folderExists, sessionId: c.sessionId))
            }
            let offset = params["offset"]?.intValue ?? 0
            let more = hits.count > offset + pageSize
            hits = Array(hits.dropFirst(offset).prefix(pageSize))
            return try JSONValue(encoding: SearchResults(hits: hits, more: more, notSearched: notSearched.isEmpty ? nil : notSearched, status: status))
        case "search.conversation":
            guard let c = conversations.first(where: { $0.key == key }) else { throw RPCFailure(-32001, "no such conversation") }
            let count = params["count"]?.intValue ?? 60
            let around = params["around"]?.intValue, from = params["from"]?.intValue ?? 0
            let start = around.map { max(0, min($0 - count / 2, c.messages.count - count)) } ?? min(from, c.messages.count)
            let end = min(c.messages.count, start + count)
            let messages = (start..<end).map { ConversationMessage(n: UInt32($0), kind: c.messages[$0].kind, text: Self.spans(c.messages[$0].text, words)) }
            return try JSONValue(encoding: ConversationView(key: c.key, agent: c.agent, title: c.title, project: c.project, folder: c.folder, gone: c.gone,
                                                            folderExists: c.folderExists, sessionId: c.sessionId,
                                                            matches: c.messages.indices.filter { has(c.messages[$0].text) }.map(UInt32.init),
                                                            messages: messages, earlier: start > 0, later: end < c.messages.count))
        case "search.continue":
            guard let i = conversations.firstIndex(where: { $0.key == key }) else { throw RPCFailure(-32001, "no such conversation") }
            let c = conversations[i]
            if c.sessionId != nil { throw RPCFailure(-32005, "an agent of Switchyard has this conversation: open it") }
            if c.gone { throw RPCFailure(-32005, "the original is gone, so it cannot be continued") }
            let folder = params["folder"]?.stringValue ?? c.folder
            if params["folder"]?.stringValue == nil, !c.folderExists { throw RPCFailure(-32005, "the folder \(folder) is gone; choose another") }
            let session = continued(c, folder)
            conversations[i].sessionId = session.id
            return try JSONValue(encoding: session)
        case "search.rebuild":
            status.indexing = true; status.filesDone = 0
            return try JSONValue(encoding: status)
        default:
            var all = status
            all.projects = Array(Set(conversations.map(\.project))).sorted()
            return try JSONValue(encoding: all)
        }
    }

    /// Three invented conversations for tests and pictures.
    public func addSamples() {
        let day = 86400.0
        var parts = Conversation(key: "claude:aa1", title: "Send large files in parts", folder: "/Users/dev/code/shop-api", at: Date(timeIntervalSinceNow: -41 * day), messages: [
            (.owner, "Uploads over 100 MB fail. Send large files in parts."),
            (.agent, "I will use multipart upload with parts of 8 MB."),
            (.command, "cargo test -p shop-api upload"),
            (.agent, "A part that fails is sent again, at most three times. The multipart upload is aborted after the third."),
            (.owner, "Good. Also write it in the README."),
            (.agent, "Done: the README says how multipart upload is retried."),
        ])
        parts.folderExists = true
        var proxy = Conversation(key: "codex:bb2", agent: .codex, title: "Timeouts behind the proxy", folder: "/Users/dev/code/infra", at: Date(timeIntervalSinceNow: -3 * day), messages: [
            (.owner, "The multipart upload times out behind nginx."),
            (.agent, "proxy_read_timeout is 60 s. I raised it to 300 s."),
        ])
        proxy.gone = true
        let hebrew = Conversation(key: "claude:cc3", title: "תיקון העלאת קבצים", folder: "/Users/dev/code/shop-web", at: Date(timeIntervalSinceNow: -9 * day), messages: [
            (.owner, "העלאת קבצים גדולים נכשלת בדפדפן. תקן את ה־multipart."),
            (.agent, "תיקנתי את multipart: כל חלק נשלח שוב אחרי כישלון."),
        ])
        lock.withLock { conversations += [parts, proxy, hebrew] }
    }
}

