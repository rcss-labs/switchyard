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
    /// What the shown list was searched for, which is not what is typed during a pause.
    @ObservationIgnored var shownQuery: SearchQuery?
    /// One more with every new list: a further page belongs to the list it was asked for.
    @ObservationIgnored var list = 0
    public private(set) var paging = false
    /// The index was empty or is built again: once it is filled, the list is searched again.
    @ObservationIgnored var awaitingFill = false
    @ObservationIgnored var due = false
    /// One more with every match that was chosen without reading a page.
    @ObservationIgnored var chosen = 0
    /// Into `matches`: what is on screen, to go back to when a page cannot be read.
    @ObservationIgnored var shownMatch: Int?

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
        search.due = false
        // What is still on its way is for other words.
        let asked = search.next()
        guard !search.query.words.isEmpty else { search.show(nil); return }
        let pause = search.pause
        search.pending = Task { [weak self] in
            do { try await Task.sleep(for: pause) } catch { return }
            await self?.runSearch(asked)
        }
    }

    private func runSearch(_ asked: Int) async {
        guard asked == search.asked else { return }
        search.busy(true)
        defer { if asked == search.asked { search.busy(false) } }
        let query = search.query
        do {
            let found = try await client.search(query, offset: 0)
            // A late answer never replaces a newer one.
            guard asked == search.asked else { return }
            search.show(found, for: query)
        } catch {
            if asked == search.asked { search.problem = sentence(error) }
        }
    }

    public func moreResults() async {
        guard let shown = search.results, shown.more == true, let query = search.shownQuery, !search.paging else { return }
        let list = search.list
        search.page(true)
        defer { search.page(false) }
        do {
            let found = try await client.search(query, offset: shown.hits.count)
            if list == search.list { search.append(found) }
        } catch {
            if list == search.list { search.problem = sentence(error) }
        }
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
        if search.awaitingFill, !status.indexing, status.conversations > 0 {
            search.awaitingFill = false
            search.due = true
        }
        if ended, route == .search { Task { await loadSearchStatus() } }
        refreshSearchIfDue()
    }

    /// Searches again after a filling of the index, once the list is on screen. Else the list is left as it is:
    /// a new search would drop the further pages that were read.
    public func refreshSearchIfDue() {
        guard search.due, route == .search, search.conversation == nil, search.openingKey == nil else { return }
        search.due = false
        if !search.words.isEmpty { searchChanged() }
    }

    /// Deletes the index and builds it again. The conversations themselves are not touched.
    public func rebuildSearchIndex() async {
        do {
            // Before the call: the new index may be filled before its answer is here.
            search.awaitingFill = true
            search.take(try await client.rebuildSearchIndex())
            searchChanged()
        } catch { search.problem = sentence(error) }
    }

    /// Opens a conversation at a match.
    public func readConversation(_ key: String, at message: UInt32) async {
        let opened = search.opening(key), chosen = search.chosen
        search.problem = nil
        let query = search.shownQuery ?? search.query
        do {
            let view = try await client.conversation(key, words: query.words, inOutput: query.inOutput, around: message, from: nil, count: Self.conversationPage)
            guard opened == search.opened, chosen == search.chosen else { return }
            search.read(view, at: message)
        } catch {
            guard opened == search.opened, chosen == search.chosen else { return }
            search.stopOpening()
            search.problem = sentence(error)
        }
    }

    public func closeConversation() {
        search.close()
        refreshSearchIfDue()
    }

    /// Next (+1) or previous (-1) message with a searched word; its page is read when it is not there yet.
    public func stepMatch(_ by: Int) async {
        guard let view = search.conversation, let matches = view.matches, let match = search.match, matches.indices.contains(match + by) else { return }
        let n = matches[match + by]
        if view.messages.contains(where: { $0.n == n }) { search.go(to: match + by, n) }
        else {
            // Counted at once, so that two quick steps are two.
            search.count(match + by)
            await readConversation(view.key, at: n)
        }
    }

    public func loadEarlier() async { await loadPage(earlier: true) }
    public func loadLater() async { await loadPage(earlier: false) }

    private func loadPage(earlier: Bool) async {
        guard let view = search.conversation, let edge = earlier ? view.messages.first?.n : view.messages.last?.n else { return }
        let opened = search.opened, query = search.shownQuery ?? search.query
        do {
            // Around the first message: `from` counts hidden messages too, and could give nothing new.
            let page = try await client.conversation(view.key, words: query.words, inOutput: query.inOutput,
                                                     around: earlier ? edge : nil, from: earlier ? nil : edge + 1, count: Self.conversationPage)
            // Not when another part of the conversation has taken its place.
            let now = search.conversation?.messages
            guard opened == search.opened, (earlier ? now?.first?.n : now?.last?.n) == edge else { return }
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
        let from = route, shown = search.opened
        do {
            let session = try await client.continueConversation(key, folder: folder)
            take(session)
            search.taken(key, by: session.id)
            if route == from, search.opened == shown { open(agent: session.id) }
            else { showToast("\(title(for: session)) was continued.", isError: false) }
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
    func show(_ found: SearchResults?, for query: SearchQuery? = nil) {
        list += 1
        shownQuery = query
        results = found
        if let found { take(found.status) }
    }
    func page(_ on: Bool) { paging = on }
    func append(_ found: SearchResults) {
        guard var shown = results else { return }
        shown.hits += found.hits.filter { hit in !shown.hits.contains { $0.key == hit.key } }
        shown.more = found.more
        results = shown
        take(found.status)
    }
    /// An agent has this conversation now.
    func taken(_ key: String, by session: String) {
        if let i = results?.hits.firstIndex(where: { $0.key == key }) { results?.hits[i].sessionId = session }
        if conversation?.key == key { conversation?.sessionId = session }
    }
    func take(_ new: SearchStatus) {
        // Empty, or being filled when it was first heard of: the list that is shown then lacks some.
        if new.conversations == 0 || (status == nil && new.indexing) { awaitingFill = true }
        status = new
        if let projects = new.projects { self.projects = projects }
    }
    func setContinuing(_ on: Bool) { continuing = on }

    func opening(_ key: String) -> Int { opened += 1; openingKey = key; return opened }
    func stopOpening() { openingKey = nil; match = shownMatch }
    func count(_ index: Int) { match = index }
    func read(_ view: ConversationView, at message: UInt32) {
        openingKey = nil
        conversation = view
        let matches = view.matches ?? []
        match = matches.isEmpty ? nil : matches.firstIndex { $0 >= message } ?? matches.count - 1
        shownMatch = match
        scroll = (match.map { matches[$0] } ?? message, scroll.count + 1)
    }
    func go(to index: Int, _ n: UInt32) {
        // A page that is still on its way no longer moves the view.
        chosen += 1
        openingKey = nil
        match = index
        shownMatch = index
        scroll = (n, scroll.count + 1)
    }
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
