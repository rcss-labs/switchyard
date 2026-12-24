import Foundation
import Observation

// The reader for big logs. Core reads the file; here are only the lines on screen and a screen above and below.
// Positions count from 1: line numbers, or with a filter the numbers of the matches.

@MainActor @Observable public final class LogTab: Identifiable {
    public internal(set) var file: LogFile
    public nonisolated let key = UUID()
    public nonisolated var id: UUID { key }
    /// What is asked for now, and what Core said about it.
    public internal(set) var query = LogQuery()
    public internal(set) var filter: LogFilter?
    /// The position at the top of the screen.
    public internal(set) var top = 1
    public internal(set) var follow = false
    public internal(set) var selection: ClosedRange<Int>?
    /// The position that was clicked last: its whole text is shown.
    public internal(set) var clicked: Int?
    public internal(set) var lines: [Int: LogLine] = [:]
    public internal(set) var problem: String?
    @ObservationIgnored var anchor: Int?
    /// The line number, in the file, of the position that was clicked.
    @ObservationIgnored var clickedNumber: Int?
    @ObservationIgnored var rows = 0
    /// Grows when what a position stands for changes: an answer of before is dropped.
    @ObservationIgnored var generation = 0
    @ObservationIgnored var asked = 0
    @ObservationIgnored var filling = false
    @ObservationIgnored var early: LogFilter?

    init(_ file: LogFile) { self.file = file }

    public var total: Int { filter?.matches ?? file.lines }
    var end: Int { max(1, total - rows + 1) }

    /// A span of time in the words of a chip: with the day when the log has more than one.
    public func spanWords(_ from: Date, _ to: Date) -> String {
        let days = coversDays
        func words(_ date: Date) -> String { days ? LogClock.line(date, withDay: true) : String(LogClock.full(date).suffix(8)) }
        return "\(words(from)) to \(words(to))"
    }

    public var coversDays: Bool {
        guard let from = file.from, let to = file.to else { return false }
        return LogClock.full(from).prefix(10) != LogClock.full(to).prefix(10)
    }

    public var matchWords: String? {
        guard let filter else { return nil }
        let count = filter.matches == 1 ? "1 match" : "\(filter.matches.formatted()) matches"
        return switch filter.state {
        case .searching: "\(count), searching \(CopyFigures.size(filter.searchedBytes))…"
        case .tooMany: "The first \(filter.matches.formatted()) matches are kept."
        case .ready, .unknown: count
        }
    }
}

@MainActor @Observable public final class LogReaderModel {
    /// What `logs.give` writes at most.
    static let givenAtMost = 25 * 1024 * 1024
    static let copiedAtMost = 1024 * 1024
    static let openAtMost = 4

    @ObservationIgnored weak var store: AppStore?
    public internal(set) var supported = false
    public private(set) var tabs: [LogTab] = []
    public private(set) var current: LogTab?
    public private(set) var opening = false
    /// The reader is on screen: else no line is read.
    @ObservationIgnored public private(set) var shown = false

    public func setShown(_ on: Bool) {
        let again = on && !shown
        shown = on
        // What changed, or was forgotten, while nothing was read.
        if again { Task { await refresh(); if let current { await fill(current) } } }
    }

    public func show(_ tab: LogTab) {
        current = tab
        // The one looked at longest ago stands first.
        if let i = tabs.firstIndex(where: { $0 === tab }) { tabs.append(tabs.remove(at: i)) }
        Task { await fill(tab) }
    }

    /// The tabs in the order they were opened in, which does not move under the pointer.
    public var listed: [LogTab] { tabs.sorted { $0.file.id.localizedStandardCompare($1.file.id) == .orderedAscending } }

    /// nil when it is open, else why not.
    @discardableResult
    public func open(_ path: String, host: String? = nil) async -> String? {
        guard supported, let store else { return nil }
        let host = host == localHostName ? nil : host
        if let there = tabs.first(where: { $0.file.path == path && $0.file.host == host }) { show(there); return nil }
        opening = true
        defer { opening = false }
        // Core would close one itself, and that tab would ask for its file again.
        while tabs.count >= Self.openAtMost { await close(tabs[0]) }
        do {
            let tab = LogTab(try await store.client.openLog(path, host: host))
            tabs.append(tab)
            show(tab)
            return nil
        } catch CoreError.rpc(_, let message) {
            return message
        } catch {
            return error.localizedDescription
        }
    }

    public func close(_ tab: LogTab) async {
        tabs.removeAll { $0 === tab }
        if current === tab { current = tabs.last }
        try? await store?.client.closeLog(tab.file.id)
    }

    // MARK: What Core tells

    func take(_ file: LogFile) {
        guard let tab = tabs.first(where: { $0.file.id == file.id }) else { return }
        let replaced = file.lines < tab.file.lines || file.readBytes < tab.file.readBytes || (file.notes ?? []).count > (tab.file.notes ?? []).count
        if replaced { forget(tab) }
        tab.file = file
        settle(tab)
        Task { await fill(tab) }
    }

    func take(_ filter: LogFilter, of id: String) {
        guard let tab = tabs.first(where: { $0.file.id == id }) else { return }
        // Its answer may still be on the way.
        guard tab.filter?.filterId == filter.filterId else { tab.early = filter; return }
        // Fewer matches than before: the file was searched anew.
        if filter.matches < tab.filter?.matches ?? 0 { forget(tab) }
        tab.filter = filter
        settle(tab)
        Task { await fill(tab) }
    }

    /// After a new connection: what was missed is read again.
    public func refresh() async {
        // A forgotten file is opened again, and so read: not while the reader is away.
        guard shown else { return }
        for tab in tabs {
            guard let store else { return }
            do {
                let now = try await store.client.log(tab.file.id, filter: tab.filter?.filterId)
                if let filter = now.filter { tab.filter = filter }
                take(now.file)
            } catch CoreError.rpc(let code, _) where code == CoreError.notFoundCode {
                await reopen(tab)
            } catch {}
        }
    }

    /// Core forgot it (it or a Runner started again): the file is opened again, at the same place.
    private func reopen(_ tab: LogTab) async {
        guard let store else { return }
        do {
            tab.file = try await store.client.openLog(tab.file.path, host: tab.file.host)
            let top = tab.top
            forget(tab)
            tab.filter = nil
            if !tab.query.isEmpty { await apply(tab.query, to: tab) }
            tab.top = top
            settle(tab)
            tab.problem = nil
            await fill(tab)
        } catch {
            tab.problem = error.localizedDescription
        }
    }

    /// At the end while following; never so far down that rows of the screen stay empty.
    private func settle(_ tab: LogTab) { tab.top = tab.follow ? tab.end : min(tab.top, tab.end) }

    private func forget(_ tab: LogTab) {
        tab.generation += 1
        tab.lines = [:]
        tab.selection = nil
        tab.clicked = nil
        tab.clickedNumber = nil
        tab.anchor = nil
    }

    // MARK: The lines

    /// How many lines the screen holds.
    public func setRows(_ rows: Int, of tab: LogTab) {
        guard rows != tab.rows else { return }
        tab.rows = rows
        settle(tab)
        Task { await fill(tab) }
    }

    /// The owner scrolls: following ends when they leave the end.
    public func scroll(to position: Int, of tab: LogTab) {
        let top = min(max(1, position), tab.end)
        if top < tab.end { tab.follow = false }
        guard top != tab.top else { return }
        tab.top = top
        Task { await fill(tab) }
    }

    /// Reads what the screen and a screen around it need, and lets go of the rest.
    func fill(_ tab: LogTab) async {
        guard !tab.filling else { return }
        tab.filling = true
        defer { tab.filling = false }
        while shown, let store, tab.rows > 0 {
            let low = max(1, tab.top - tab.rows), high = min(tab.total, tab.top + 2 * tab.rows - 1)
            guard low <= high else { return }
            if tab.lines.keys.contains(where: { $0 < low || $0 > high }) { tab.lines = tab.lines.filter { $0.key >= low && $0.key <= high } }
            guard let first = (low...high).first(where: { tab.lines[$0] == nil }),
                  let last = (low...high).last(where: { tab.lines[$0] == nil }) else { return }
            let generation = tab.generation
            do {
                let answer = try await store.client.logLines(tab.file.id, from: first, count: min(500, last - first + 1), filter: tab.filter?.filterId)
                guard generation == tab.generation else { continue }
                for (i, line) in answer.lines.enumerated() { tab.lines[answer.first + i] = line }
                if let total = answer.total { grew(tab, to: total) }
                tab.problem = nil
                // Nothing for the first one asked: asking again would give the same.
                if tab.lines[first] == nil, generation == tab.generation, first >= tab.top - tab.rows { return }
            } catch CoreError.rpc(let code, let message) {
                guard generation == tab.generation else { continue }
                if code == CoreError.notFoundCode { tab.filling = false; await reopen(tab) }
                else { tab.problem = message }
                return
            } catch {
                return
            }
        }
    }

    private func grew(_ tab: LogTab, to total: Int) {
        if tab.filter != nil { tab.filter?.matches = total }
        else if total > tab.file.lines { tab.file.lines = total }
        if tab.follow { tab.top = tab.end }
    }

    public func setFollow(_ on: Bool, of tab: LogTab) {
        tab.follow = on
        if on { tab.top = tab.end; Task { await fill(tab) } }
    }

    /// While following: Core looks for new lines only while the reader asks.
    public func poll() async {
        guard shown, let store, let tab = current, tab.follow, tab.rows > 0 else { return }
        let generation = tab.generation
        guard let answer = try? await store.client.logLines(tab.file.id, from: max(1, tab.total), count: min(500, tab.rows), filter: tab.filter?.filterId),
              generation == tab.generation, let total = answer.total, total > tab.total else { return }
        grew(tab, to: total)
        await fill(tab)
    }

    // MARK: Finding

    public func apply(_ query: LogQuery, to tab: LogTab) async {
        guard let store else { return }
        tab.asked += 1
        let number = tab.asked
        if query.isEmpty {
            // Back to all lines: at the selected match, else at the line that was on top.
            let picked = tab.filter == nil ? nil : tab.clickedNumber
            let line = tab.filter == nil ? tab.top : picked ?? tab.lines[tab.top]?.n ?? 1
            forget(tab)
            tab.query = query
            tab.filter = nil
            tab.problem = nil
            tab.top = min(max(1, line), tab.end)
            if let picked { mark(picked, in: tab) }
            // A filter with nothing set ends the search that may still run.
            if number > 1 { _ = try? await store.client.filterLog(tab.file.id, query) }
            return await fill(tab)
        }
        do {
            var filter = try await store.client.filterLog(tab.file.id, query)
            guard number == tab.asked else { return }
            if let early = tab.early, early.filterId == filter.filterId { filter = early }
            tab.early = nil
            forget(tab)
            tab.query = query
            tab.filter = filter
            tab.follow = false
            tab.problem = nil
            tab.top = 1
            await fill(tab)
        } catch CoreError.rpc(_, let message) {
            if number == tab.asked { tab.problem = message }
        } catch {
            if number == tab.asked { tab.problem = error.localizedDescription }
        }
    }

    /// The first line, or match, at or after this time.
    public func jump(to time: Date, in tab: LogTab) async {
        guard let store else { return }
        let generation = tab.generation
        do {
            let place = try await store.client.logPlace(tab.file.id, at: time, filter: tab.filter?.filterId)
            guard generation == tab.generation else { return }
            await go(to: place, in: tab)
        } catch {
            tab.problem = error.localizedDescription
        }
    }

    /// The time or the line number written by the owner; a time is on the day that is on screen.
    public func jump(to text: String, in tab: LogTab) async {
        if let line = Int(text.trimmingCharacters(in: .whitespaces)), line > 0 { return await jump(toLine: line, in: tab) }
        guard let time = LogClock.parse(text, near: tab.lines[tab.top]?.at ?? tab.file.from ?? Date()) else {
            tab.problem = "Write a time as 14:02 or 2026-12-23 14:02, or a line number."
            return
        }
        await jump(to: time, in: tab)
    }

    private func jump(toLine line: Int, in tab: LogTab) async {
        let line = min(line, max(1, tab.file.lines))
        guard tab.filter != nil else { return await go(to: line, in: tab) }
        // Matches are found by time: the one of that line.
        guard let store, let answer = try? await store.client.logLines(tab.file.id, from: line, count: 1, filter: nil) else { return }
        guard let time = answer.lines.first?.at else {
            tab.problem = "Line \(line) has no time: take the filter away to go to it."
            return
        }
        await jump(to: time, in: tab)
    }

    private func go(to place: Int, in tab: LogTab) async {
        tab.follow = false
        mark(place, in: tab)
        tab.top = min(max(1, place), tab.end)
        await fill(tab)
        if tab.clicked == place { tab.clickedNumber = tab.lines[place]?.n }
        tab.problem = nil
    }

    private func mark(_ position: Int, in tab: LogTab) {
        tab.clicked = position
        tab.anchor = position
        tab.selection = position...position
        tab.clickedNumber = tab.filter == nil ? position : tab.lines[position]?.n
    }

    // MARK: Taking lines away

    public func select(_ position: Int, extending: Bool, in tab: LogTab) {
        guard position >= 1, position <= tab.total else { return }
        if !extending || tab.anchor == nil { tab.anchor = position }
        let anchor = tab.anchor!
        tab.selection = min(anchor, position)...max(anchor, position)
        tab.clicked = position
        tab.clickedNumber = tab.lines[position]?.n
    }

    public func giveTitle(_ tab: LogTab) -> String? {
        if let selection = tab.selection { return selection.count == 1 ? "Give 1 line to" : "Give \(selection.count) lines to" }
        guard let filter = tab.filter, filter.matches > 0 else { return nil }
        guard let bytes = filter.matchedBytes else { return "Give everything that matches to" }
        if bytes > Self.givenAtMost { return "Give the first 25 MB of \(CopyFigures.size(bytes)) to" }
        return "Give everything that matches (\(CopyFigures.size(bytes))) to"
    }

    /// Writes them into the agent's attachments and pastes the path into its input, without Return.
    public func give(_ tab: LogTab, to session: String) async {
        guard let store, let agent = store.session(session), tab.selection != nil || tab.filter != nil else { return }
        let name = CopyText.visible(store.title(for: agent))
        // Looked at before anything is written; the paste looks again.
        guard let terminal = store.questions.terminal?(session), terminal.canType else {
            return store.showToast("\(name): its terminal is not open in this app. Nothing was written.", isError: true)
        }
        guard terminal.lineClear else { return store.showToast("\(name): \(AppStore.lineInTheWay)", isError: true) }
        let generation = tab.generation, selection = tab.selection
        guard await stillShows(tab, selection ?? 1...max(1, tab.total)), generation == tab.generation else {
            return store.showToast("The file has changed since these lines were shown. Nothing was written.", isError: true)
        }
        guard let given = await store.run({ try await store.client.giveLog(tab.file.id, to: session, lines: selection, filter: tab.filter?.filterId) }) else { return }
        guard generation == tab.generation else {
            return store.showToast("The file changed while it was written. Nothing was pasted.", isError: true)
        }
        if let why = await store.paste(given.type, into: session) {
            store.showToast("\(name): the lines are in \(given.file.path), but not pasted. \(why)", isError: true, copy: given.file.path)
        } else {
            let cut = given.cut == true ? " Over 25 MB: only the first 25 MB were written." : ""
            store.showToast("Put into the input of \(name). Send it there.\(cut)", isError: false)
        }
    }

    /// Core reads the file as it is now: what is on screen of this range must still say the same.
    private func stillShows(_ tab: LogTab, _ range: ClosedRange<Int>) async -> Bool {
        let held = tab.lines.filter { range.contains($0.key) }
        guard let store, let first = held.keys.min() else { return true }
        guard let now = try? await store.client.logLines(tab.file.id, from: first, count: min(500, held.keys.max()! - first + 1), filter: tab.filter?.filterId) else { return false }
        return held.allSatisfy { position, line in
            let i = position - now.first
            return i >= now.lines.count || (i >= 0 && now.lines[i].n == line.n && now.lines[i].text == line.text)
        } && now.first + now.lines.count > first
    }

    /// The selected lines as one text, up to 1 MB; nil with a word about it above that.
    public func copyText(_ tab: LogTab) async -> String? {
        guard let store, let selection = tab.selection else { return nil }
        var text: [String] = [], size = 0, next = selection.lowerBound
        let generation = tab.generation, held = tab.lines
        while next <= selection.upperBound {
            guard let answer = await store.run({ try await store.client.logLines(tab.file.id, from: next, count: min(500, selection.upperBound - next + 1), filter: tab.filter?.filterId) }),
                  !answer.lines.isEmpty else { return nil }
            guard generation == tab.generation, answer.lines.enumerated().allSatisfy({ i, line in held[next + i].map { $0.n == line.n && $0.text == line.text } ?? true }) else {
                store.showToast("The file has changed since these lines were shown. Nothing was copied.", isError: true)
                return nil
            }
            for line in answer.lines {
                size += line.text.utf8.count + 1
                text.append(line.text)
            }
            guard size <= Self.copiedAtMost else {
                store.showToast("More than 1 MB is not copied. Give it to an agent instead.", isError: true)
                return nil
            }
            next += answer.lines.count
        }
        return text.joined(separator: "\n")
    }
}

extension AppStore {
    /// From a list of files: the reader is shown with this one.
    public func openLog(_ path: String, host: String?) {
        route = .logs
        Task { if let why = await logReader.open(path, host: host) { showToast(why, isError: true) } }
    }
}

extension LogBundle {
    /// Archives, pictures and programs' files: the reader has nothing to show of them. One `.gz` file it unpacks.
    private static let notText: Set<String> = ["zip", "tar", "tgz", "7z", "rar", "xz", "bz2", "zst", "png", "jpg", "jpeg", "gif", "webp", "pdf",
                                               "bin", "so", "dylib", "dll", "exe", "class", "jar", "o", "a", "hprof", "pcap", "pcapng", "db", "sqlite"]

    private static let logExtensions: Set<String> = ["log", "txt", "out", "err", "jsonl", "trace"]

    /// Whether a file of a repository gets its own "Read": the menu has it for every file.
    public static func looksLikeLog(_ path: String) -> Bool {
        let name = (path as NSString).lastPathComponent.lowercased()
        return offersRead(path) && (logExtensions.contains((name as NSString).pathExtension) || name.contains(".log."))
    }

    public static func offersRead(_ path: String) -> Bool {
        let name = (path as NSString).lastPathComponent.lowercased()
        return !notText.contains((name as NSString).pathExtension) && !name.hasSuffix(".tar.gz")
    }
}
