import Foundation
import Observation

// Search old work (docs/superpowers/specs/2026-12-23-follow-and-search-design.md, 18).

public enum SearchPeriod: String, CaseIterable, Identifiable, Sendable {
    case any = "Any time", week = "Past week", month = "Past month", year = "Past year"
    public var id: String { rawValue }
    func since(_ now: Date = Date()) -> Date? {
        let days: Double? = switch self { case .any: nil; case .week: 7; case .month: 31; case .year: 365 }
        return days.map { now.addingTimeInterval(-$0 * 86400) }
    }
}

@MainActor @Observable
public final class SearchModel {
    /// Core has `search`.
    public var supported = false
    public var words = ""
    public var project: String?
    public var agent: AgentKind?
    public var host: String?
    public var period = SearchPeriod.any
    public var inOutput = false
    /// nil: nothing was searched for.
    public private(set) var results: SearchResults?
    public private(set) var searching = false
    public private(set) var status: SearchStatus?
    public private(set) var projects: [String] = []
    public var problem: String?

    /// The conversation that is read, over the results.
    public private(set) var conversation: ConversationView?
    public private(set) var openingKey: String?
    /// Into `conversation.matches`; nil: it has none.
    public private(set) var match: Int?
    /// The message to scroll to, and a count, so that the same one is scrolled to again.
    public private(set) var scroll: (n: UInt32, count: Int) = (0, 0)
    public private(set) var continuing = false

    /// Typing pauses this long before a search.
    @ObservationIgnored public var pause = Duration.milliseconds(250)
    @ObservationIgnored var asked = 0
    @ObservationIgnored var opened = 0
    @ObservationIgnored var pending: Task<Void, Never>?

    public init() {}

    var query: SearchQuery {
        SearchQuery(words: words.trimmingCharacters(in: .whitespacesAndNewlines), project: project, agent: agent, host: host, since: period.since(), inOutput: inOutput)
    }
}

extension AppStore {
    static let conversationPage: UInt32 = 100

    /// Words or a filter changed: searches after a short pause.
    public func searchChanged() {
        search.pending?.cancel()
        search.problem = nil
        // What is still on its way is for other words.
        let asked = search.next()
        guard !search.query.words.isEmpty else { search.show(nil); return }
        let pause = search.pause
        search.pending = Task { [weak self] in
            do { try await Task.sleep(for: pause) } catch { return }
            await self?.runSearch(asked)
        }
    }

    private func runSearch(_ asked: Int, offset: Int = 0) async {
        guard asked == search.asked else { return }
        search.busy(true)
        defer { if asked == search.asked { search.busy(false) } }
        do {
            var found = try await client.search(search.query, offset: offset)
            // A late answer never replaces a newer one.
            guard asked == search.asked else { return }
            if offset > 0, let shown = search.results { found.hits = shown.hits + found.hits.filter { hit in !shown.hits.contains { $0.key == hit.key } } }
            search.show(found)
        } catch {
            if asked == search.asked { search.problem = sentence(error) }
        }
    }

    public func moreResults() async {
        guard let shown = search.results, shown.more == true, !search.searching else { return }
        await runSearch(search.asked, offset: shown.hits.count)
    }

    /// What Core says, else what Swift says.
    private func sentence(_ error: any Error) -> String {
        if case CoreError.rpc(_, let message) = error { return message }
        return error.localizedDescription
    }

    public func loadSearchStatus() async {
        guard search.supported else { return }
        if let status = try? await client.searchStatus() { search.take(status) }
    }

    /// `search_index_changed`.
    func searchIndexChanged(_ status: SearchStatus) {
        let ended = search.status?.indexing == true && !status.indexing
        search.take(status)
        guard ended else { return }
        Task { await loadSearchStatus() }
        if !search.words.isEmpty { searchChanged() }
    }

    /// Deletes the index and builds it again. The conversations themselves are not touched.
    public func rebuildSearchIndex() async {
        do {
            search.take(try await client.rebuildSearchIndex())
            searchChanged()
        } catch { search.problem = sentence(error) }
    }

    /// Opens a conversation at a match.
    public func readConversation(_ key: String, at message: UInt32) async {
        let opened = search.opening(key)
        search.problem = nil
        do {
            let view = try await client.conversation(key, words: search.query.words, inOutput: search.inOutput, around: message, from: nil, count: Self.conversationPage)
            guard opened == search.opened else { return }
            search.read(view, at: message)
        } catch {
            guard opened == search.opened else { return }
            search.stopOpening()
            search.problem = sentence(error)
        }
    }

    public func closeConversation() { search.close() }

    /// Next (+1) or previous (-1) message with a searched word; its page is read when it is not there yet.
    public func stepMatch(_ by: Int) async {
        guard let view = search.conversation, let matches = view.matches, let match = search.match, matches.indices.contains(match + by) else { return }
        let n = matches[match + by]
        search.go(to: match + by, n)
        if !view.messages.contains(where: { $0.n == n }) { await readConversation(view.key, at: n) }
    }

    public func loadEarlier() async { await loadPage(earlier: true) }
    public func loadLater() async { await loadPage(earlier: false) }

    private func loadPage(earlier: Bool) async {
        guard let view = search.conversation, let edge = earlier ? view.messages.first?.n : view.messages.last?.n else { return }
        let opened = search.opened
        do {
            // Around the first message: `from` counts hidden messages too, and could give nothing new.
            let page = try await client.conversation(view.key, words: search.query.words, inOutput: search.inOutput,
                                                     around: earlier ? edge : nil, from: earlier ? nil : edge + 1, count: Self.conversationPage)
            guard opened == search.opened else { return }
            search.add(page, earlier: earlier)
        } catch {
            if opened == search.opened { search.problem = sentence(error) }
        }
    }

    /// "Continue from here". `folder`: another one, when the old one is gone.
    public func continueConversation(_ key: String, folder: String? = nil) async {
        guard !search.continuing else { return }
        search.setContinuing(true)
        defer { search.setContinuing(false) }
        search.problem = nil
        do {
            let session = try await client.continueConversation(key, folder: folder)
            take(session)
            open(agent: session.id)
        } catch {
            search.problem = sentence(error)
            // An agent may have it by now: the screen then offers to open it.
            if let view = search.conversation, view.key == key { await readConversation(key, at: view.messages.first?.n ?? 0) }
            else { searchChanged() }
            search.problem = sentence(error)
        }
    }
}

extension SearchModel {
    func next() -> Int { asked += 1; searching = false; return asked }
    func busy(_ on: Bool) { searching = on }
    func show(_ found: SearchResults?) { results = found; if let found { take(found.status) } }
    func take(_ new: SearchStatus) {
        status = new
        if let projects = new.projects { self.projects = projects }
    }
    func setContinuing(_ on: Bool) { continuing = on }

    func opening(_ key: String) -> Int { opened += 1; openingKey = key; return opened }
    func stopOpening() { openingKey = nil }
    func read(_ view: ConversationView, at message: UInt32) {
        openingKey = nil
        conversation = view
        let matches = view.matches ?? []
        match = matches.isEmpty ? nil : matches.firstIndex { $0 >= message } ?? matches.count - 1
        scroll = (match.map { matches[$0] } ?? message, scroll.count + 1)
    }
    func go(to index: Int, _ n: UInt32) { match = index; scroll = (n, scroll.count + 1) }
    func add(_ page: ConversationView, earlier: Bool) {
        guard var view = conversation, view.key == page.key, let first = view.messages.first?.n, let last = view.messages.last?.n else { return }
        if earlier {
            view.messages = page.messages.filter { $0.n < first } + view.messages
            view.earlier = page.earlier
        } else {
            view.messages += page.messages.filter { $0.n > last }
            view.later = page.later
        }
        view.matches = page.matches
        conversation = view
    }
    func close() { opened += 1; conversation = nil; openingKey = nil; match = nil; problem = nil }
}
